// SPDX-License-Identifier: Apache-2.0
//! A bundle builder, so every refusal of the verification order can be provoked (spec F03).
//!
//! It writes what the knowledge base's compiler writes — a deterministic ustar archive in a zstd
//! frame, a canonical manifest, and a minisign file with one block per role — and it can tamper
//! with any one of them on the way out. The feature is off by default and `fire-cli` never
//! enables it, so the signer below is never in a shipped binary.
//!
//! The real knowledge-base tools are exercised too, by `tests/real_tools.rs`; this builder exists
//! because `cargo test --workspace` must prove every refusal without a second repository.

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use blake2::{Blake2b512, Digest};
use ed25519_dalek::{Signer, SigningKey};
use fire_types::Channel;
use fire_types::kb::{BundleManifest, IndexName, SignaturePolicy, SignerRole};
use serde_json::{Value, json};

use crate::keys::TrustedKeys;
use crate::verify::sha256_hex;

/// 2026-11-12T09:00:00Z, the fixed creation time of a built bundle.
pub const CREATED: i64 = 1_794_474_000;

/// A day after [`CREATED`]: a sensible "now" for a test.
pub const NOW: i64 = CREATED + 86_400;

/// Fourteen days after [`CREATED`], the `edge` expiry window.
pub const EXPIRES: i64 = CREATED + 14 * 86_400;

/// A throw-away signing key.
pub struct TestKey {
    signing: SigningKey,
    key_id: [u8; 8],
}

impl TestKey {
    /// A key from a fixed seed, so a test is reproducible.
    pub fn from_seed(seed: u8) -> Self {
        Self {
            signing: SigningKey::from_bytes(&[seed; 32]),
            key_id: [seed, 2, 3, 4, 5, 6, 7, 8],
        }
    }

    /// The public key file, in minisign format.
    pub fn public_file(&self) -> String {
        let mut binary = Vec::with_capacity(42);
        binary.extend_from_slice(b"Ed");
        binary.extend_from_slice(&self.key_id);
        binary.extend_from_slice(&self.signing.verifying_key().to_bytes());
        format!(
            "untrusted comment: minisign public key {}\n{}\n",
            crate::minisign::key_id_hex(&self.key_id),
            BASE64.encode(&binary)
        )
    }

    /// One four-line signature block over `data`.
    pub fn sign_block(&self, data: &[u8], trusted_comment: &str) -> String {
        let digest = Blake2b512::digest(data);
        let signature = self.signing.sign(&digest).to_bytes();
        let mut global_message = signature.to_vec();
        global_message.extend_from_slice(trusted_comment.as_bytes());
        let global = self.signing.sign(&global_message).to_bytes();
        let mut first = Vec::with_capacity(74);
        first.extend_from_slice(b"ED");
        first.extend_from_slice(&self.key_id);
        first.extend_from_slice(&signature);
        format!(
            "untrusted comment: fire-kb test signature, key {}\n{}\ntrusted comment: {trusted_comment}\n{}\n",
            crate::minisign::key_id_hex(&self.key_id),
            BASE64.encode(&first),
            BASE64.encode(global)
        )
    }
}

/// The trusted comment the knowledge base's signer writes.
pub fn trusted_comment(created: i64, channel: Channel, release: u64, role: SignerRole) -> String {
    format!(
        "timestamp:{created}\tfile:manifest.json\tchannel:{}\trelease:{release}\trole:{}",
        channel.as_str(),
        role.as_str()
    )
}

/// What a built bundle is made of.
pub struct Bundle {
    /// The archive, as the release asset carries it.
    pub archive: Vec<u8>,
    /// `manifest.json`, exactly as it was signed.
    pub manifest_bytes: Vec<u8>,
    /// `manifest.json.minisig`.
    pub signature_text: String,
    /// `latest.json`.
    pub latest_bytes: Vec<u8>,
    /// The keys that verify it, at built-in trust.
    pub keys: TrustedKeys,
    /// The archive's asset name.
    pub bundle_name: String,
    /// The manifest's own SHA-256.
    pub manifest_sha256: String,
    /// The archive of the release's model candidates, by its asset name, when it has a tier.
    pub candidates: Option<(String, Vec<u8>)>,
    /// The archive of its folder lines, by its asset name, when the tier has any (spec F03,
    /// D-F03-62).
    pub folders: Option<(String, Vec<u8>)>,
}

impl Bundle {
    /// Writes the four assets into `dir`, as a compiled output directory, and the candidates
    /// archive beside them when the release has one.
    pub fn write_to(&self, dir: &std::path::Path) -> std::io::Result<()> {
        std::fs::create_dir_all(dir)?;
        for (name, archive) in self.candidates.iter().chain(&self.folders) {
            std::fs::write(dir.join(name), archive)?;
        }
        std::fs::write(dir.join(&self.bundle_name), &self.archive)?;
        std::fs::write(dir.join("manifest.json"), &self.manifest_bytes)?;
        std::fs::write(dir.join("manifest.json.minisig"), &self.signature_text)?;
        std::fs::write(dir.join("latest.json"), &self.latest_bytes)?;
        Ok(())
    }
}

/// Writes the release in `release` to `out` with the tier of model candidates in `tier` in place
/// of its own: `candidates.json`, the block a manifest names a tier with, and the one archive that
/// block names.
///
/// A published tier is megabytes, and a test needs a few candidates. The bundle is copied byte
/// for byte and every other block of the manifest is the one that was published. The archive
/// takes the name this release gives its tier, and the manifest is signed again here, by a test
/// key whose public half is in `out/keys`.
pub fn write_with_tier(release: &Path, tier: &Path, out: &Path) -> std::io::Result<()> {
    let document = |path: &Path| -> std::io::Result<Value> {
        Ok(serde_json::from_slice(&std::fs::read(path)?)?)
    };
    let mut manifest = document(&release.join("manifest.json"))?;
    let published: BundleManifest = serde_json::from_value(manifest.clone())?;
    let mut block = document(&tier.join("candidates.json"))?;
    let kept_as = block["archives"][0]["name"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let tag = fire_types::kb::release_tag(1, published.channel, published.release);
    let named = format!("{tag}-candidates.tar.zst");
    block["archives"][0]["name"] = json!(named);
    manifest["candidates"] = block;
    let manifest_bytes = canonical_pretty(&manifest).into_bytes();

    let key = TestKey::from_seed(11);
    let comment = trusted_comment(
        published.created.unix_seconds(),
        published.channel,
        published.release,
        SignerRole::Dev,
    );
    let keys = out.join("keys");
    std::fs::create_dir_all(&keys)?;
    std::fs::write(keys.join("dev-test.pub"), key.public_file())?;
    std::fs::write(
        out.join("manifest.json.minisig"),
        key.sign_block(&manifest_bytes, &comment),
    )?;
    std::fs::write(out.join("manifest.json"), manifest_bytes)?;
    let bundle = published.bundle_name();
    std::fs::copy(release.join(bundle), out.join(bundle))?;
    std::fs::copy(tier.join(kept_as), out.join(named))?;
    Ok(())
}

/// What to break on the way out, so a refusal can be provoked.
///
/// It is a set of independent switches, one per case of the verification order, so a test reads
/// as the name of the check it provokes.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Tamper {
    /// Flip a byte in the middle of the archive.
    pub archive_byte: bool,
    /// Flip a byte inside one unpacked file, leaving the archive's own hash correct.
    pub file_byte: bool,
    /// Flip a byte of the manifest after it was signed.
    pub manifest_byte: bool,
    /// Put a file in the archive that the manifest does not list.
    pub unlisted_file: bool,
    /// Drop a file the manifest lists.
    pub missing_file: bool,
    /// Record a hash for `index/artifacts.json` that does not match the listed one.
    pub artifacts_index: bool,
    /// Leave one of the fourteen indices out.
    pub missing_index: bool,
    /// Write an index whose envelope names another index.
    pub wrong_index_envelope: bool,
    /// Sign the trusted comment for another release number.
    pub comment_release: bool,
    /// Claim another role in the trusted comment.
    pub comment_role: bool,
    /// Write a schema this Fire does not read.
    pub schema_major: bool,
    /// Record a signature policy that is not the channel's.
    pub recorded_policy: bool,
    /// Add an entry whose path leaves the release.
    pub traversing_path: bool,
    /// Add a symbolic-link entry.
    pub symbolic_link: bool,
    /// Add the same path twice.
    pub duplicate_entry: bool,
    /// Require a Fire version nothing has.
    pub min_fire_version: bool,
}

/// Builds a bundle, with its fourteen indices and a small corpus.
pub struct BundleBuilder {
    /// The channel the release is for.
    pub channel: Channel,
    /// The release number.
    pub release: u64,
    /// When it was made.
    pub created: i64,
    /// When it expires.
    pub expires: i64,
    /// Which roles sign it.
    pub roles: Vec<SignerRole>,
    /// The files of the bundle, path → bytes.
    pub files: BTreeMap<String, Vec<u8>>,
    /// The download host allowlist in the manifest.
    pub hosts: Vec<String>,
    /// What to break.
    pub tamper: Tamper,
    /// The oldest Fire the release asks for. `None`: `0.1.0`, which every Fire is.
    pub needs_fire: Option<String>,
    /// The lines of the release's tier of model candidates. Empty: it has none.
    pub candidates: Vec<Value>,
    /// What to break of the tier's archive.
    pub tier_tamper: TierTamper,
}

/// What to break of a tier's archive, after the manifest names it as it should be.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TierTamper {
    /// Put an entry in the archive that is no shard.
    pub stray_entry: bool,
    /// Say in the manifest that the archive holds the shard `00` alone.
    pub narrow_range: bool,
    /// Say in the manifest that the shards unpack to one byte more than they do.
    pub unpacked_bytes: bool,
    /// Write a line that is not a candidate into the first shard.
    pub unreadable_line: bool,
}

impl Default for BundleBuilder {
    fn default() -> Self {
        Self::new()
    }
}

/// An asset beside the bundle: its name and its bytes.
type Asset = (String, Vec<u8>);

impl BundleBuilder {
    /// An `edge` release 7 with the sample corpus, signed by a development key.
    pub fn new() -> Self {
        Self {
            channel: Channel::Edge,
            release: 7,
            created: CREATED,
            expires: EXPIRES,
            roles: vec![SignerRole::Dev],
            files: sample_files(),
            hosts: vec!["example.org".to_owned(), "objects.example.org".to_owned()],
            tamper: Tamper::default(),
            candidates: Vec::new(),
            tier_tamper: TierTamper::default(),
            needs_fire: None,
        }
    }

    /// Gives the release a tier of model candidates: these lines, in an archive beside it, and
    /// the lines whose build is a folder in an archive of the kind `folder` (spec F03,
    /// D-F03-62).
    #[must_use]
    pub fn with_candidates(mut self, lines: Vec<Value>) -> Self {
        self.candidates = lines;
        self
    }

    /// Sets what to break of the tier's archive.
    #[must_use]
    pub const fn tier_tamper(mut self, tamper: TierTamper) -> Self {
        self.tier_tamper = tamper;
        self
    }

    /// One archive of the tier: these lines, by shard, under `candidates/<folder>/`, with what
    /// its manifest entry says. The tampering applies to the archive of single files alone.
    fn tier_archive(&self, lines: &[&Value], kind: &str) -> (String, Vec<u8>, Value) {
        let tampered = kind == "file";
        let mut shards: BTreeMap<String, Vec<(String, String)>> = BTreeMap::new();
        for line in lines {
            let repo = line["repo"].as_str().unwrap_or_default().to_owned();
            let shard = sha256_hex(repo.to_ascii_lowercase().as_bytes())[..2].to_owned();
            shards
                .entry(shard)
                .or_default()
                .push((repo, canonical(line)));
        }
        let folder = if tampered { "hub" } else { "folders" };
        let mut entries: Vec<(String, Vec<u8>, EntryKind)> = Vec::new();
        let mut unpacked = 0_u64;
        for (n, (shard, mut lines)) in shards.into_iter().enumerate() {
            lines.sort();
            let mut text: String = lines.into_iter().map(|(_, line)| line + "\n").collect();
            if tampered && n == 0 && self.tier_tamper.unreadable_line {
                text.push_str("{\"repo\":\"not/a-candidate\"}\n");
            }
            unpacked += text.len() as u64;
            entries.push((
                format!("candidates/{folder}/{shard}.jsonl"),
                text.into_bytes(),
                EntryKind::Regular,
            ));
        }
        if tampered && self.tier_tamper.stray_entry {
            entries.push((
                "candidates/readme.txt".to_owned(),
                Vec::new(),
                EntryKind::Regular,
            ));
        }
        let tar = write_tar(&entries, u64::try_from(self.created).unwrap_or(0));
        let archive = ruzstd::encoding::compress_to_vec(
            tar.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let name = format!(
            "{}-candidates{}.tar.zst",
            fire_types::kb::release_tag(1, self.channel, self.release),
            if tampered { "" } else { "-folders" }
        );
        let mut entry = json!({
            "name": name,
            "sha256": sha256_hex(&archive),
            "bytes": archive.len(),
            "unpacked_bytes": unpacked
                + if tampered { u64::from(self.tier_tamper.unpacked_bytes) } else { 0 },
            "from": "00",
            "to": if tampered && self.tier_tamper.narrow_range { "00" } else { "ff" }
        });
        if !tampered {
            entry["kind"] = json!("folder");
        }
        (name, archive, entry)
    }

    /// The tier's archives — the single files', and the folders' when it has folder lines —
    /// and the block the manifest names them with, when the release has a tier.
    fn tier(&self) -> Option<(Vec<Asset>, Value)> {
        if self.candidates.is_empty() {
            return None;
        }
        let is_folder = |line: &Value| {
            line["builds"]
                .as_array()
                .is_some_and(|builds| builds.iter().any(|build| build.get("folder").is_some()))
        };
        let (folders, files): (Vec<&Value>, Vec<&Value>) =
            self.candidates.iter().partition(|line| is_folder(line));
        let builds: usize = self
            .candidates
            .iter()
            .map(|line| line["builds"].as_array().map_or(0, Vec::len))
            .sum();
        let mut assets = Vec::new();
        let mut archives = Vec::new();
        for (lines, kind) in [(files, "file"), (folders, "folder")] {
            if lines.is_empty() {
                continue;
            }
            let (name, archive, entry) = self.tier_archive(&lines, kind);
            assets.push((name, archive));
            archives.push(entry);
        }
        let block = json!({
            "schema": "ever-fire/candidates@1",
            "read": "2026-11-20",
            "count": self.candidates.len(),
            "builds": builds,
            "url": "https://example.org/{repo}/resolve/{revision}/{file}",
            "claim": "The licence is what the uploader of the conversion tagged; it was not checked.",
            "archives": archives
        });
        Some((assets, block))
    }

    /// The same release, made an hour ago and expiring tomorrow by the machine's own clock.
    ///
    /// For a test that runs the real `fire` binary. The binary reads the real clock, so a bundle
    /// with the fixed window of [`CREATED`] and [`EXPIRES`] is in date only until a day in
    /// November 2026, and every such test would start failing that morning for a reason nothing
    /// in the change under test had touched. A test that calls the library and passes its own
    /// `now` keeps [`Self::new`], whose fixed window is what makes it reproducible.
    pub fn in_date() -> Self {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
            .unwrap_or(NOW);
        Self::new().window(now - 3_600, now + 86_400)
    }

    /// Sets the channel.
    #[must_use]
    pub fn channel(mut self, channel: Channel) -> Self {
        self.channel = channel;
        self
    }

    /// Sets the release number.
    #[must_use]
    pub const fn release(mut self, release: u64) -> Self {
        self.release = release;
        self
    }

    /// Sets which roles sign the release.
    #[must_use]
    pub fn roles(mut self, roles: &[SignerRole]) -> Self {
        self.roles = roles.to_vec();
        self
    }

    /// Sets when the release was made and when it expires.
    #[must_use]
    pub const fn window(mut self, created: i64, expires: i64) -> Self {
        self.created = created;
        self.expires = expires;
        self
    }

    /// Sets what to break.
    #[must_use]
    pub const fn tamper(mut self, tamper: Tamper) -> Self {
        self.tamper = tamper;
        self
    }

    /// Sets the oldest Fire the release asks for, as its manifest's `min_fire_version`.
    #[must_use]
    pub fn needing_fire(mut self, version: &str) -> Self {
        self.needs_fire = Some(version.to_owned());
        self
    }

    /// Replaces one file of the bundle.
    #[must_use]
    pub fn with_file(mut self, path: &str, bytes: Vec<u8>) -> Self {
        self.files.insert(path.to_owned(), bytes);
        self
    }

    /// Replaces one index with a JSON document of the caller's.
    #[must_use]
    pub fn with_index(self, name: IndexName, value: &Value) -> Self {
        let bytes = canonical(value).into_bytes();
        self.with_file(&name.bundle_path(), bytes)
    }

    /// Builds the archive, the manifest, the signatures and the pointer.
    #[allow(clippy::too_many_lines)]
    pub fn build(self) -> Bundle {
        let mut packed = self.files.clone();
        if self.tamper.missing_index {
            packed.remove(&IndexName::Scan.bundle_path());
        }
        if self.tamper.wrong_index_envelope {
            packed.insert(
                IndexName::Scan.bundle_path(),
                canonical(
                    &json!({ "schema": fire_types::kb::KB_SCHEMA, "index": "bench", "items": [] }),
                )
                .into_bytes(),
            );
        }

        // The manifest lists what is in the archive, so each tamper decides which of the two to
        // change — that is what makes one refusal different from another.
        let mut listed = packed.clone();
        if self.tamper.unlisted_file {
            packed.insert("files/extra.txt".to_owned(), b"not listed\n".to_vec());
        }
        if self.tamper.missing_file {
            listed.insert(
                "files/absent.txt".to_owned(),
                b"listed, not there\n".to_vec(),
            );
        }
        if self.tamper.file_byte {
            // The manifest lists the original bytes; the archive carries a changed one.
            let path = IndexName::Articles.bundle_path();
            let mut data = packed[&path].clone();
            flip(&mut data);
            packed.insert(path, data);
        }

        let mut entries: Vec<(String, Vec<u8>, EntryKind)> = packed
            .iter()
            .map(|(path, data)| (path.clone(), data.clone(), EntryKind::Regular))
            .collect();
        if self.tamper.traversing_path {
            entries.push((
                "../outside.txt".to_owned(),
                b"escaped\n".to_vec(),
                EntryKind::Regular,
            ));
        }
        if self.tamper.symbolic_link {
            entries.push(("files/link".to_owned(), Vec::new(), EntryKind::SymbolicLink));
        }
        if self.tamper.duplicate_entry {
            let path = IndexName::Articles.bundle_path();
            entries.push((path.clone(), packed[&path].clone(), EntryKind::Regular));
        }

        let tar = write_tar(&entries, u64::try_from(self.created).unwrap_or(0));
        let mut archive = ruzstd::encoding::compress_to_vec(
            tar.as_slice(),
            ruzstd::encoding::CompressionLevel::Fastest,
        );
        let unpacked_bytes: u64 = packed.values().map(|data| data.len() as u64).sum();
        let bundle_name = fire_types::kb::bundle_name(1, self.channel, self.release);

        let archive_sha = sha256_hex(&archive);
        let archive_len = archive.len() as u64;
        if self.tamper.archive_byte {
            flip(&mut archive);
        }

        let file_list: Vec<Value> = listed
            .iter()
            .map(|(path, data)| {
                json!({ "path": path, "sha256": sha256_hex(data), "bytes": data.len() })
            })
            .collect();
        let artifacts_path = IndexName::Artifacts.bundle_path();
        let artifacts_sha = if self.tamper.artifacts_index {
            "0".repeat(64)
        } else {
            sha256_hex(listed.get(&artifacts_path).map_or(&Vec::new(), |data| data))
        };
        let schema = if self.tamper.schema_major {
            "ever-fire/kb@2".to_owned()
        } else {
            fire_types::kb::KB_SCHEMA.to_owned()
        };
        let policy = if self.tamper.recorded_policy {
            match SignaturePolicy::for_channel(self.channel) {
                SignaturePolicy::DevOrMaintainerAndCi => SignaturePolicy::MaintainerAndCi,
                SignaturePolicy::MaintainerAndCi => SignaturePolicy::DevOrMaintainerAndCi,
            }
        } else {
            SignaturePolicy::for_channel(self.channel)
        };
        let min_fire_version = if self.tamper.min_fire_version {
            "99.0.0"
        } else {
            self.needs_fire.as_deref().unwrap_or("0.1.0")
        };

        let tier = self.tier();
        let mut manifest = json!({
            "schema": schema,
            "channel": self.channel.as_str(),
            "release": self.release,
            "created": stamp(self.created),
            "expires": stamp(self.expires),
            "min_fire_version": min_fire_version,
            "source": {
                "repo": "ever-co/fire-kb",
                "commit": "0123456789abcdef0123456789abcdef01234567"
            },
            "hosts": self.hosts,
            "bundle": {
                "name": bundle_name,
                "sha256": archive_sha,
                "bytes": archive_len,
                "unpacked_bytes": unpacked_bytes
            },
            "files": file_list,
            "artifacts_index": { "path": artifacts_path, "sha256": artifacts_sha },
            "keys": { "next": [] },
            "signatures": { "policy": policy.as_str() }
        });
        if let Some((_, block)) = &tier {
            manifest["candidates"] = block.clone();
        }
        let mut manifest_bytes = canonical_pretty(&manifest).into_bytes();

        let comment_release = if self.tamper.comment_release {
            self.release + 1
        } else {
            self.release
        };
        let mut signature_text = String::new();
        let mut key_texts = Vec::new();
        for (n, role) in self.roles.iter().enumerate() {
            let key = TestKey::from_seed(u8::try_from(n).unwrap_or(0) + 11);
            let claimed = if self.tamper.comment_role {
                other_role(*role)
            } else {
                *role
            };
            let comment = trusted_comment(self.created, self.channel, comment_release, claimed);
            signature_text.push_str(&key.sign_block(&manifest_bytes, &comment));
            key_texts.push((*role, key.public_file()));
        }
        if self.tamper.manifest_byte {
            // Change one character of the recorded commit *after* it was signed. The document
            // stays valid JSON, so the refusal is the signature and not the parser — which is the
            // case worth proving.
            let edited = String::from_utf8_lossy(&manifest_bytes).replacen(
                "0123456789abcdef",
                "1123456789abcdef",
                1,
            );
            manifest_bytes = edited.into_bytes();
        }

        let keys =
            TrustedKeys::from_texts(key_texts.iter().map(|(role, text)| (*role, text.as_str())))
                .unwrap_or_else(|error| panic!("the test keys parse: {error}"))
                .trusted_as_built_in();

        let manifest_sha256 = sha256_hex(&manifest_bytes);
        let latest = json!({
            "schema": fire_types::kb::LATEST_SCHEMA_1,
            "major": 1,
            "channel": self.channel.as_str(),
            "release": self.release,
            "tag": fire_types::kb::release_tag(1, self.channel, self.release),
            "bundle": fire_types::kb::bundle_name(1, self.channel, self.release),
            "manifest": "manifest.json",
            "signature": "manifest.json.minisig",
            "manifest_sha256": manifest_sha256,
            "created": stamp(self.created),
            "expires": stamp(self.expires)
        });

        Bundle {
            archive,
            manifest_bytes,
            signature_text,
            latest_bytes: canonical_pretty(&latest).into_bytes(),
            keys,
            bundle_name: fire_types::kb::bundle_name(1, self.channel, self.release),
            manifest_sha256,
            candidates: tier.as_ref().and_then(|(assets, _)| {
                assets
                    .iter()
                    .find(|(name, _)| !name.contains("-candidates-folders"))
                    .cloned()
            }),
            folders: tier.as_ref().and_then(|(assets, _)| {
                assets
                    .iter()
                    .find(|(name, _)| name.contains("-candidates-folders"))
                    .cloned()
            }),
        }
    }
}

fn other_role(role: SignerRole) -> SignerRole {
    match role {
        SignerRole::Dev => SignerRole::Ci,
        SignerRole::Maintainer | SignerRole::Ci => SignerRole::Dev,
    }
}

fn flip(bytes: &mut [u8]) {
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x01;
}

fn stamp(seconds: i64) -> String {
    fire_types::kb::KbTimestamp::from_unix_seconds(seconds)
        .map(|at| at.to_string())
        .unwrap_or_default()
}

/// Canonical JSON: sorted keys (`serde_json`'s map is ordered), compact, one final newline.
pub fn canonical(value: &Value) -> String {
    let mut text = value.to_string();
    text.push('\n');
    text
}

/// Canonical JSON with two-space indentation, as the manifest and the pointer are written.
pub fn canonical_pretty(value: &Value) -> String {
    let mut text = serde_json::to_string_pretty(value).unwrap_or_default();
    text.push('\n');
    text
}

/// What kind of tar entry to write.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryKind {
    Regular,
    SymbolicLink,
}

/// A deterministic ustar archive: sorted entries, mode 0644, uid and gid 0, mtime fixed.
fn write_tar(entries: &[(String, Vec<u8>, EntryKind)], mtime: u64) -> Vec<u8> {
    let mut out = Vec::new();
    for (path, data, kind) in entries {
        let mut header = [0u8; 512];
        let name = path.as_bytes();
        header[..name.len().min(100)].copy_from_slice(&name[..name.len().min(100)]);
        write_octal(&mut header[100..108], 0o644);
        write_octal(&mut header[108..116], 0);
        write_octal(&mut header[116..124], 0);
        write_octal(&mut header[124..136], data.len() as u64);
        write_octal(&mut header[136..148], mtime);
        header[156] = match kind {
            EntryKind::Regular => b'0',
            EntryKind::SymbolicLink => b'2',
        };
        header[257..263].copy_from_slice(b"ustar\0");
        header[263..265].copy_from_slice(b"00");
        // The checksum is computed with its own field read as spaces.
        header[148..156].copy_from_slice(b"        ");
        let sum: u32 = header.iter().map(|byte| u32::from(*byte)).sum();
        let checksum = format!("{sum:06o}\0 ");
        header[148..156].copy_from_slice(checksum.as_bytes());

        out.extend_from_slice(&header);
        out.extend_from_slice(data);
        let padding = data.len().next_multiple_of(512) - data.len();
        out.extend(std::iter::repeat_n(0u8, padding));
    }
    // Two zero blocks end the archive.
    out.extend(std::iter::repeat_n(0u8, 1024));
    out
}

fn write_octal(field: &mut [u8], value: u64) {
    let text = format!("{:0width$o}\0", value, width = field.len() - 1);
    field.copy_from_slice(text.as_bytes());
}

/// The fourteen indices and the files a small corpus needs.
///
/// Nothing here is knowledge: the articles, the recipe and the pin are invented, they name an
/// engine called `example` on a host called `example.org`, and they exist to exercise the
/// verifier and the retrieval stages.
pub fn sample_files() -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut put = |name: IndexName, value: &Value| {
        files.insert(name.bundle_path(), canonical(value).into_bytes());
    };
    let envelope =
        |name: IndexName| json!({ "schema": fire_types::kb::KB_SCHEMA, "index": name.as_str() });
    let with = |name: IndexName, extra: Value| {
        let mut value = envelope(name);
        if let (Some(object), Some(extra)) = (value.as_object_mut(), extra.as_object()) {
            for (key, item) in extra {
                object.insert(key.clone(), item.clone());
            }
        }
        value
    };

    put(
        IndexName::Articles,
        &with(
            IndexName::Articles,
            json!({ "token_estimator": "chars-div-4", "items": sample_articles() }),
        ),
    );
    put(
        IndexName::Recipes,
        &with(IndexName::Recipes, json!({ "items": sample_recipes() })),
    );
    put(
        IndexName::Models,
        &with(IndexName::Models, json!({ "families": [], "models": [] })),
    );
    put(
        IndexName::Artifacts,
        &with(IndexName::Artifacts, json!({ "items": sample_artifacts() })),
    );
    put(
        IndexName::Classes,
        &with(
            IndexName::Classes,
            json!({ "rules": sample_class_rules(), "classes": [] }),
        ),
    );
    put(
        IndexName::Policy,
        &with(
            IndexName::Policy,
            json!({
                "intents": null,
                "residency": null,
                "licences": null,
                "thresholds": { "large_download_bytes": 2_147_483_648_u64 },
                "hosts": sample_hosts()
            }),
        ),
    );
    for name in [
        IndexName::Services,
        IndexName::Adapters,
        IndexName::Bench,
        IndexName::Scan,
        IndexName::Providers,
        IndexName::Brains,
    ] {
        put(name, &with(name, json!({ "items": [] })));
    }
    put(
        IndexName::Prompts,
        &with(
            IndexName::Prompts,
            json!({ "prompts": [], "questions": [], "reasons": [] }),
        ),
    );
    put(
        IndexName::Results,
        &with(
            IndexName::Results,
            json!({ "rows_total": 0, "priors": [], "exact": [] }),
        ),
    );
    files.insert(
        "files/engines/example/proof/one-token.json".to_owned(),
        b"{\"prompt\":\"one\"}\n".to_vec(),
    );
    files
}

/// The small corpus the retrieval tests read: two engines for different systems, a
/// troubleshooting article with signals, a decision guide, and one article nobody is offered.
fn sample_articles() -> Value {
    json!([
        article_example_engine(),
        article_other_engine(),
        article_fix(),
        article_guide(),
        article_retired_engine(),
    ])
}

fn article_example_engine() -> Value {
    json!({
        "id": "engine.example",
        "type": "engine",
        "path": "engines/example/article.md",
        "meta": {
            "id": "engine.example",
            "type": "engine",
            "title": "Example engine",
            "brief": "A synthetic engine that serves text on Linux.",
            "slots": ["text"],
            "status": "active",
            "applies_to": { "fact": "os.family", "eq": "linux" },
            "aliases": ["example-server"],
            "platforms": [{ "os": "linux", "arch": "x86_64", "backends": ["cpu", "vulkan"] }],
            "known_bad": ["fix.example-problem"]
        },
        "brief_tokens": 12,
        "sections": [
            { "heading": "When to use", "anchor": "when-to-use",
              "text": "Use the example engine when the machine has no graphics card and the model is small.",
              "tokens": 21 },
            { "heading": "Limits", "anchor": "limits",
              "text": "It runs nowhere; its archives are invented and its throughput is not measured.",
              "tokens": 20 }
        ]
    })
}

fn article_other_engine() -> Value {
    json!({
        "id": "engine.other",
        "type": "engine",
        "path": "engines/other/article.md",
        "meta": {
            "id": "engine.other",
            "type": "engine",
            "title": "Other engine",
            "brief": "A synthetic engine that serves text on Windows only.",
            "slots": ["text"],
            "status": "active",
            "applies_to": { "fact": "os.family", "eq": "windows" }
        },
        "brief_tokens": 13,
        "sections": [
            { "heading": "When to use", "anchor": "when-to-use",
              "text": "Use the other engine on a machine with a graphics card and plenty of memory.",
              "tokens": 19 }
        ]
    })
}

fn article_fix() -> Value {
    json!({
        "id": "fix.example-problem",
        "type": "fix",
        "path": "fixes/example-problem.md",
        "meta": {
            "id": "fix.example-problem",
            "type": "fix",
            "title": "Example failure",
            "brief": "A synthetic failure of the example engine and the reinstall that fixes it.",
            "status": "active",
            "signals": [
                { "warning": "EXAMPLE_WARNING" },
                { "log_matches": "example failure" },
                { "exit_code": 3, "step_kind": "run" }
            ],
            "actions": [{ "alt": "reinstall", "recipe": "engine.example/install", "safety": "S1" }]
        },
        "brief_tokens": 19,
        "sections": [
            { "heading": "Symptoms", "anchor": "symptoms",
              "text": "The server prints the example failure and stops before the first token.",
              "tokens": 18 },
            { "heading": "Fix", "anchor": "fix",
              "text": "Reinstall the engine and run the proof again.", "tokens": 11 }
        ]
    })
}

fn article_guide() -> Value {
    json!({
        "id": "guide.example-guide",
        "type": "guide",
        "path": "guides/example-guide.md",
        "meta": {
            "id": "guide.example-guide",
            "type": "guide",
            "title": "Choosing an engine",
            "brief": "How to choose between the example engines.",
            "status": "active",
            "decides": "engine"
        },
        "brief_tokens": 11,
        "sections": [
            { "heading": "How to choose", "anchor": "how-to-choose",
              "text": "Prefer the engine whose article applies to this machine and whose priority is highest.",
              "tokens": 21 }
        ]
    })
}

fn article_retired_engine() -> Value {
    json!({
        "id": "engine.retired",
        "type": "engine",
        "path": "engines/retired/article.md",
        "meta": {
            "id": "engine.retired",
            "type": "engine",
            "title": "Retired engine",
            "brief": "A synthetic engine nobody should be offered any more.",
            "slots": ["text"],
            "status": "deprecated"
        },
        "brief_tokens": 13,
        "sections": [
            { "heading": "When to use", "anchor": "when-to-use", "text": "Never.", "tokens": 2 }
        ]
    })
}

fn sample_recipes() -> Value {
    json!([{
        "path": "engines/example/recipes/install.yaml",
        "recipe": {
            "id": "engine.example/install",
            "variants": [{ "id": "linux-x64", "priority": 50 }]
        },
        "safety": "S1",
        "consent": ["metered_network"],
        "variants": [{
            "id": "linux-x64",
            "safety": "S1",
            "consent": ["metered_network"],
            "second_reviewer": false,
            "downloads": [{ "artifact": "example.linux-x64", "bytes": 1024 }],
            "download_bytes": 1024
        }]
    }])
}

fn sample_artifacts() -> Value {
    json!([{
        "group": "example",
        "pin": {
            "id": "example.linux-x64",
            "kind": "engine-archive",
            "urls": ["https://example.org/releases/download/b100/example.tar.zst"],
            "bytes": 1024,
            "sha256": "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef",
            "licence": "MIT",
            "supply_chain": "hashed-archive"
        },
        "bundle_path": null
    }])
}

fn sample_class_rules() -> Value {
    json!({
        "rules_version": 1,
        "best_device": {
            "fallback": "cpu",
            "prefer": [{
                "id": "card",
                "when": { "fact": "gpus[candidate].vram_bytes", "gte": 2_147_483_648.0 },
                "rank_by": { "fact": "gpus[candidate].vram_bytes", "order": "largest" }
            }]
        },
        "usable_model_memory": [
            {
                "id": "graphics",
                "when": { "fact": "summary.best_device_id", "ne": "cpu" },
                "value": { "from": "gpus[best].vram_bytes", "minus_gib": 1.0 }
            },
            {
                "id": "cpu",
                "when": { "fact": "summary.best_device_id", "eq": "cpu" },
                "value": { "from": "memory.available_bytes", "minus_max": { "gib": 4.0, "percent": 15.0 } }
            }
        ],
        "tiers": [{ "id": "s", "below": 12.0 }, { "id": "m", "below": 24.0 }, { "id": "l" }],
        "families": [
            { "id": "example", "when": { "fact": "cpu.vendor", "eq": "other" } },
            { "id": "cpu" }
        ],
        "tags": [
            { "id": "slow-disk", "when": { "fact": "storage[model_store].seq_read_mbps", "lt": 500.0 } },
            { "id": "container", "when": { "fact": "os.container", "eq": true } }
        ],
        "sources": [{ "url": "https://example.org/classes", "read": "2026-11-01" }],
        "reviewed": "2026-11-01"
    })
}

fn sample_hosts() -> Value {
    json!({
        "hosts": [
            {
                "host": "example.org",
                "role": "download",
                "immutable_paths": [
                    "^/releases/download/[^/]+/[^/]+$",
                    "^/models/[^/]+/resolve/[0-9a-f]{40}/[^/]+$",
                    "^/[A-Za-z0-9][-A-Za-z0-9._]*/[A-Za-z0-9][-A-Za-z0-9._]*/resolve/[0-9a-f]{40}/[A-Za-z0-9][-A-Za-z0-9._/]*$"
                ]
            },
            { "host": "objects.example.org", "role": "redirect", "note": "release asset storage" },
            { "host": "registry.example.org", "role": "registry" }
        ],
        "sources": [{ "url": "https://example.org/hosts", "read": "2026-11-01" }],
        "reviewed": "2026-11-01"
    })
}

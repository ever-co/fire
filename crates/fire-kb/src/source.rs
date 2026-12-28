// SPDX-License-Identifier: Apache-2.0
//! Where a release comes from (spec F03, D-F03-11 … D-F03-14).
//!
//! A source answers two questions: which release is newest on this channel and major, and give me
//! this asset's bytes. The verifier only ever sees bytes, so nothing in the trust boundary
//! depends on how they arrived, and every test runs without a network.
//!
//! Two sources exist. [`DirSource`] reads a directory, which is `--kb-source` and the way a
//! contributor works. [`ReleaseAssetSource`] holds every rule about the knowledge base's release
//! assets — their names, the size caps, the token header for a repository that needs one, the
//! cross-check against `latest.json` — over an [`HttpTransport`] trait.
//!
//! The transport is [`NetTransport`](crate::transport::NetTransport), behind the `net` feature
//! and on by default (Q-F03-1, D-F03-14). The trait stays, for three reasons that
//! have nothing to do with whether a transport exists: the tests drive the whole fetch path from
//! a recorded table and never open a connection, `fire-brain` and `fire-auth` fetch over the same
//! client without this crate knowing, and a target that one day cannot link the TLS stack can
//! fall back to [`NoTransport`] by turning the feature off rather than by losing the crate.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fire_types::Channel;
use fire_types::kb::LatestPointer;

use crate::error::{KbError, RejectReason, Result};
use crate::verify::sha256_hex;

/// The most `latest.json` may be.
pub const MAX_LATEST_BYTES: u64 = 64 * 1024;
/// The most `manifest.json` may be.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;
/// The most `manifest.json.minisig` may be.
pub const MAX_SIGNATURE_BYTES: u64 = 64 * 1024;

/// What a source hands over: the bytes of one release, not yet trusted in any way.
#[derive(Debug)]
pub struct FetchedRelease {
    /// The release number, as the source believes it.
    pub release: u64,
    /// `manifest.json`.
    pub manifest_bytes: Vec<u8>,
    /// `manifest.json.minisig`, when there is one.
    pub signature_text: Option<String>,
    /// The archive, or the already unpacked files when the source is a directory of them.
    pub content: FetchedContent,
}

/// Either an archive or the files of an unpacked release.
#[derive(Debug)]
pub enum FetchedContent {
    /// The archive's bytes.
    Archive(Vec<u8>),
    /// Files read from a directory. The archive checks are not applicable; every file hash is.
    Files(BTreeMap<String, Vec<u8>>),
}

/// Where a release can be fetched from.
pub trait BundleSource {
    /// A one-line description for the journal and for `fire kb status`.
    fn describe(&self) -> String;

    /// The newest release on this channel and major, if the source can say.
    ///
    /// A directory source answers from the manifest it holds; a release-asset source reads
    /// `latest.json`. `None` means "there is nothing here", not "I could not tell".
    fn latest(&self, channel: Channel, major: u32) -> Result<Option<u64>>;

    /// The bytes of one release.
    fn fetch(&self, channel: Channel, major: u32, release: u64) -> Result<FetchedRelease>;

    /// One more asset of a release, beside its bundle, by its name: an archive of the release's
    /// model candidates (spec F03, D-F03-57). The answer is not trusted in any way; the caller
    /// compares it with the signed manifest. More than `max_bytes` is an error, not a cut.
    ///
    /// The default fetches nothing: a source that cannot give such a file says so.
    fn asset(
        &self,
        channel: Channel,
        major: u32,
        release: u64,
        name: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        let _ = (channel, major, release, max_bytes);
        Err(KbError::Unavailable {
            reason: format!(
                "{} gives no file beside a release, so `{name}` cannot be fetched from it",
                self.describe()
            ),
        })
    }
}

/// Whether an asset's name may be asked for: one plain file name, which no path can be made of.
fn plain_name(name: &str) -> Result<()> {
    if crate::archive::safe_path(name) && !name.contains('/') {
        Ok(())
    } else {
        Err(RejectReason::UnsafePath(format!("the asset name `{name}`")).into())
    }
}

// ── a directory: `--kb-source` ───────────────────────────────────────────────

/// What a directory given to `--kb-source` turned out to be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirShape {
    /// The output of the knowledge base's compiler: a manifest and the archive it names.
    Compiled,
    /// An already unpacked release: a manifest, a signature and `index/`.
    Unpacked,
}

/// A release read from a directory (spec F03, D-F03-12).
///
/// The verification is exactly the one the network path gets: the signature, the policy, the
/// expiry and the hashes all apply. The override skips the network, not the trust.
#[derive(Debug, Clone)]
pub struct DirSource {
    path: PathBuf,
    shape: DirShape,
}

impl DirSource {
    /// Works out what the directory is, and refuses a knowledge-base checkout with a message that
    /// says what to do about it.
    pub fn open(path: impl Into<PathBuf>) -> Result<Self> {
        let path = path.into();
        if !path.is_dir() {
            return Err(KbError::Usage(format!(
                "{} is not a folder",
                path.display()
            )));
        }
        let manifest = path.join("manifest.json");
        if !manifest.is_file() {
            let looks_like_a_checkout = path.join("schema").is_dir() && path.join("tools").is_dir();
            return Err(if looks_like_a_checkout {
                RejectReason::SourceNotCompiled(format!(
                    "{} is a knowledge-base checkout, not a compiled bundle: run the knowledge \
                     base's own `kb compile --channel <c> --out <dir>` first and point \
                     --kb-source at <dir>",
                    path.display()
                ))
                .into()
            } else {
                KbError::Usage(format!(
                    "{} holds no manifest.json: point --kb-source at the output of the knowledge \
                     base's compiler, or at an unpacked release",
                    path.display()
                ))
            });
        }
        let shape = if path.join("index").is_dir() {
            DirShape::Unpacked
        } else {
            DirShape::Compiled
        };
        Ok(Self { path, shape })
    }

    /// What the directory turned out to be.
    pub const fn shape(&self) -> DirShape {
        self.shape
    }

    /// The directory.
    pub fn path(&self) -> &Path {
        &self.path
    }

    fn read(&self, name: &str) -> Result<Vec<u8>> {
        let path = self.path.join(name);
        std::fs::read(&path).map_err(|error| KbError::io("read", &path, error))
    }

    fn manifest_release(&self) -> Result<(u64, String, Vec<u8>)> {
        let bytes = self.read("manifest.json")?;
        let value: serde_json::Value = serde_json::from_slice(&bytes)
            .map_err(|error| RejectReason::ManifestInvalid(error.to_string()))?;
        let release = value
            .get("release")
            .and_then(serde_json::Value::as_u64)
            .ok_or_else(|| {
                RejectReason::ManifestInvalid("the manifest has no release number".to_owned())
            })?;
        let channel = value
            .get("channel")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Ok((release, channel, bytes))
    }
}

impl BundleSource for DirSource {
    /// The file of that name in the directory, beside the manifest: where the knowledge base's
    /// compiler writes a release's candidates archive.
    fn asset(
        &self,
        _channel: Channel,
        _major: u32,
        _release: u64,
        name: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        plain_name(name)?;
        let path = self.path.join(name);
        let meta = std::fs::metadata(&path).map_err(|_| KbError::Unavailable {
            reason: format!("{name} is not in {}", self.path.display()),
        })?;
        if meta.len() > max_bytes {
            return Err(RejectReason::TooLarge(name.to_owned()).into());
        }
        std::fs::read(&path).map_err(|error| KbError::io("read", path, error))
    }

    fn describe(&self) -> String {
        match self.shape {
            DirShape::Compiled => format!("the compiled bundle in {}", self.path.display()),
            DirShape::Unpacked => format!("the unpacked release in {}", self.path.display()),
        }
    }

    fn latest(&self, channel: Channel, _major: u32) -> Result<Option<u64>> {
        let (release, found, _) = self.manifest_release()?;
        // The channel is checked properly by the verifier; here it only decides whether this
        // directory has anything for the channel that was asked for.
        if found == channel.as_str() {
            Ok(Some(release))
        } else {
            Ok(None)
        }
    }

    fn fetch(&self, _channel: Channel, _major: u32, _release: u64) -> Result<FetchedRelease> {
        let (release, _, manifest_bytes) = self.manifest_release()?;
        let signature_text = match std::fs::read_to_string(self.path.join("manifest.json.minisig"))
        {
            Ok(text) => Some(text),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => {
                return Err(KbError::io(
                    "read",
                    self.path.join("manifest.json.minisig"),
                    error,
                ));
            }
        };
        let content = match self.shape {
            DirShape::Compiled => {
                let name = serde_json::from_slice::<serde_json::Value>(&manifest_bytes)
                    .ok()
                    .and_then(|value| {
                        value
                            .pointer("/bundle/name")
                            .and_then(serde_json::Value::as_str)
                            .map(str::to_owned)
                    })
                    .ok_or_else(|| {
                        RejectReason::ManifestInvalid("the manifest names no archive".to_owned())
                    })?;
                let path = self.path.join(&name);
                let bytes = std::fs::read(&path)
                    .map_err(|_| RejectReason::BundleMissing(path.display().to_string()))?;
                FetchedContent::Archive(bytes)
            }
            DirShape::Unpacked => {
                let mut files = BTreeMap::new();
                read_release_files(&self.path, &self.path, &mut files)?;
                files.remove("manifest.json");
                files.remove("manifest.json.minisig");
                files.remove("latest.json");
                FetchedContent::Files(files)
            }
        };
        Ok(FetchedRelease {
            release,
            manifest_bytes,
            signature_text,
            content,
        })
    }
}

/// Reads an unpacked release directory, refusing a link.
fn read_release_files(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let entries = std::fs::read_dir(dir).map_err(|error| KbError::io("read", dir, error))?;
    for entry in entries {
        let entry = entry.map_err(|error| KbError::io("read", dir, error))?;
        let path = entry.path();
        let meta =
            std::fs::symlink_metadata(&path).map_err(|error| KbError::io("read", &path, error))?;
        let relative = path
            .strip_prefix(root)
            .map(|rest| rest.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if meta.file_type().is_symlink() {
            return Err(RejectReason::UnsafeEntry(relative).into());
        }
        if meta.is_dir() {
            read_release_files(root, &path, out)?;
        } else if meta.is_file() {
            let data = std::fs::read(&path).map_err(|error| KbError::io("read", &path, error))?;
            out.insert(relative, data);
        } else {
            return Err(RejectReason::UnsafeEntry(relative).into());
        }
    }
    Ok(())
}

// ── the release assets ───────────────────────────────────────────────────────

/// One request a transport makes.
pub struct HttpRequest<'a> {
    /// The address.
    pub url: &'a str,
    /// The most the answer may be, in bytes. More than that is an error, not a truncation.
    pub max_bytes: u64,
    /// A token, for a repository that needs one. A transport puts it in a header and never in the
    /// address (the privacy rule: no credential in a URL).
    pub token: Option<&'a str>,
}

/// How bytes are fetched (D-F03-14).
///
/// A trait rather than a concrete client, so that the fetch path can be tested from a recorded
/// table without a network and so that the client itself lives in one crate the whole workspace
/// shares.
pub trait HttpTransport {
    /// A one-line description for the journal.
    fn describe(&self) -> String;

    /// Fetches one address, or says why it could not.
    fn get(&self, request: &HttpRequest<'_>) -> Result<Vec<u8>>;
}

/// A transport that fetches nothing, for a build without one.
///
/// Fire builds with [`NetTransport`](crate::transport::NetTransport) on all six targets, so this
/// is not what a released binary uses. It stays for the build whose target cannot link the TLS
/// stack — turning off the `net` feature leaves this one — and so the failure such a build gives
/// names the `--kb-source` override instead of looking like a fault somewhere in the server.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTransport;

impl HttpTransport for NoTransport {
    fn describe(&self) -> String {
        "no transport is built into this Fire".to_owned()
    }

    fn get(&self, _request: &HttpRequest<'_>) -> Result<Vec<u8>> {
        Err(RejectReason::TransportUnavailable(
            "this build of Fire has no network transport; compile a bundle with the knowledge \
             base's own tools and pass `--kb-source <dir>`"
                .to_owned(),
        )
        .into())
    }
}

/// The knowledge base's release assets, over any transport (spec F03, §3.1).
pub struct ReleaseAssetSource<T: HttpTransport> {
    transport: T,
    base: String,
    token: Option<String>,
}

impl<T: HttpTransport> ReleaseAssetSource<T> {
    /// A source over `transport`, reading the release assets under `base`.
    ///
    /// `base` is the address a release's assets hang off, without a trailing slash; an asset of
    /// release tag `t` is at `<base>/<t>/<asset>`.
    pub fn new(transport: T, base: impl Into<String>) -> Self {
        Self {
            transport,
            base: into_base(&base.into()),
            token: None,
        }
    }

    /// The token for a repository that needs one. It is sent as a header, never in an address.
    #[must_use]
    pub fn with_token(mut self, token: Option<String>) -> Self {
        self.token = token;
        self
    }

    /// The address of one asset of one release tag.
    pub fn asset_url(&self, tag: &str, asset: &str) -> String {
        format!("{}/{tag}/{asset}", self.base)
    }

    fn get(&self, url: &str, max_bytes: u64) -> Result<Vec<u8>> {
        self.transport.get(&HttpRequest {
            url,
            max_bytes,
            token: self.token.as_deref(),
        })
    }

    /// Reads a channel's `latest.json` and checks that it is for this channel and major.
    pub fn pointer(&self, channel: Channel, major: u32) -> Result<LatestPointer> {
        let tag = fire_types::kb::channel_tag(major, channel);
        let bytes = self.get(&self.asset_url(&tag, "latest.json"), MAX_LATEST_BYTES)?;
        let pointer: LatestPointer = serde_json::from_slice(&bytes)
            .map_err(|error| RejectReason::LatestInvalid(error.to_string()))?;
        if pointer.channel != channel || pointer.major != major {
            return Err(RejectReason::LatestInvalid(format!(
                "{tag}/latest.json is for {} major {}, not {} major {major}",
                pointer.channel.as_str(),
                pointer.major,
                channel.as_str()
            ))
            .into());
        }
        Ok(pointer)
    }
}

fn into_base(base: &str) -> String {
    base.trim_end_matches('/').to_owned()
}

impl<T: HttpTransport> BundleSource for ReleaseAssetSource<T> {
    /// The asset of that name of the release's tag, under the same cap and the same token as
    /// the release's own.
    fn asset(
        &self,
        channel: Channel,
        major: u32,
        release: u64,
        name: &str,
        max_bytes: u64,
    ) -> Result<Vec<u8>> {
        plain_name(name)?;
        let tag = fire_types::kb::release_tag(major, channel, release);
        self.get(&self.asset_url(&tag, name), max_bytes)
    }

    fn describe(&self) -> String {
        format!("{} ({})", self.base, self.transport.describe())
    }

    fn latest(&self, channel: Channel, major: u32) -> Result<Option<u64>> {
        Ok(Some(self.pointer(channel, major)?.release))
    }

    fn fetch(&self, channel: Channel, major: u32, release: u64) -> Result<FetchedRelease> {
        let tag = fire_types::kb::release_tag(major, channel, release);
        let manifest_bytes =
            self.get(&self.asset_url(&tag, "manifest.json"), MAX_MANIFEST_BYTES)?;
        // The pointer carries no trust, but a mismatch means the assets of this tag are not the
        // set the channel claims, which is worth stopping for before anything is verified.
        if let Ok(pointer) = self.pointer(channel, major)
            && pointer.release == release
        {
            let found = sha256_hex(&manifest_bytes);
            if found != pointer.manifest_sha256.as_str() {
                return Err(RejectReason::LatestMismatch {
                    expected: pointer.manifest_sha256.as_str().to_owned(),
                    found,
                }
                .into());
            }
        }
        let signature_text = String::from_utf8(self.get(
            &self.asset_url(&tag, "manifest.json.minisig"),
            MAX_SIGNATURE_BYTES,
        )?)
        .map_err(|_| {
            RejectReason::SignatureMalformed("the signature file is not text".to_owned())
        })?;
        let archive_name = fire_types::kb::bundle_name(major, channel, release);
        let archive = self.get(
            &self.asset_url(&tag, &archive_name),
            crate::Limits::default().max_archive_bytes,
        )?;
        Ok(FetchedRelease {
            release,
            manifest_bytes,
            signature_text: Some(signature_text),
            content: FetchedContent::Archive(archive),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::BundleBuilder;
    use std::cell::RefCell;

    /// A transport that answers from a table, so the whole fetch path is tested without a network.
    struct RecordedTransport {
        answers: BTreeMap<String, Vec<u8>>,
        asked: RefCell<Vec<String>>,
    }

    impl RecordedTransport {
        fn new(answers: BTreeMap<String, Vec<u8>>) -> Self {
            Self {
                answers,
                asked: RefCell::new(Vec::new()),
            }
        }
    }

    impl HttpTransport for RecordedTransport {
        fn describe(&self) -> String {
            "a recorded transport".to_owned()
        }

        fn get(&self, request: &HttpRequest<'_>) -> Result<Vec<u8>> {
            self.asked.borrow_mut().push(request.url.to_owned());
            let bytes =
                self.answers
                    .get(request.url)
                    .cloned()
                    .ok_or_else(|| KbError::Unavailable {
                        reason: format!("nothing recorded for {}", request.url),
                    })?;
            if bytes.len() as u64 > request.max_bytes {
                return Err(RejectReason::TooLarge(request.url.to_owned()).into());
            }
            Ok(bytes)
        }
    }

    const BASE: &str = "https://example.org/releases/download";

    fn recorded(swap_manifest_hash: bool) -> (RecordedTransport, crate::test_support::Bundle) {
        let bundle = BundleBuilder::new().build();
        let mut answers = BTreeMap::new();
        let latest = if swap_manifest_hash {
            let text = String::from_utf8_lossy(&bundle.latest_bytes)
                .replace(&bundle.manifest_sha256, &"b".repeat(64));
            text.into_bytes()
        } else {
            bundle.latest_bytes.clone()
        };
        answers.insert(format!("{BASE}/kb-1-edge/latest.json"), latest);
        answers.insert(
            format!("{BASE}/kb-1-edge-7/manifest.json"),
            bundle.manifest_bytes.clone(),
        );
        answers.insert(
            format!("{BASE}/kb-1-edge-7/manifest.json.minisig"),
            bundle.signature_text.clone().into_bytes(),
        );
        answers.insert(
            format!("{BASE}/kb-1-edge-7/kb-1-edge-7.tar.zst"),
            bundle.archive.clone(),
        );
        (RecordedTransport::new(answers), bundle)
    }

    #[test]
    fn the_asset_names_are_the_ones_the_knowledge_base_publishes() {
        let (transport, _) = recorded(false);
        let source = ReleaseAssetSource::new(transport, format!("{BASE}/"));
        assert_eq!(
            source.asset_url("kb-1-edge-7", "manifest.json"),
            format!("{BASE}/kb-1-edge-7/manifest.json")
        );
        assert_eq!(source.latest(Channel::Edge, 1).unwrap(), Some(7));

        let fetched = source.fetch(Channel::Edge, 1, 7).unwrap();
        assert_eq!(fetched.release, 7);
        assert!(fetched.signature_text.is_some());
        assert!(matches!(fetched.content, FetchedContent::Archive(_)));
        let asked = source.transport.asked.borrow().clone();
        assert!(asked.iter().any(|url| url.ends_with("/latest.json")));
        assert!(
            asked
                .iter()
                .any(|url| url.ends_with("/kb-1-edge-7.tar.zst"))
        );
    }

    #[test]
    fn a_pointer_that_does_not_match_the_manifest_is_refused() {
        let (transport, _) = recorded(true);
        let source = ReleaseAssetSource::new(transport, BASE);
        let error = source.fetch(Channel::Edge, 1, 7).unwrap_err();
        assert_eq!(error.reason_code(), Some("LATEST_MISMATCH"));
    }

    #[test]
    fn a_pointer_for_another_channel_is_refused() {
        let bundle = BundleBuilder::new().build();
        let mut answers = BTreeMap::new();
        answers.insert(
            format!("{BASE}/kb-1-beta/latest.json"),
            bundle.latest_bytes.clone(),
        );
        let source = ReleaseAssetSource::new(RecordedTransport::new(answers), BASE);
        let error = source.latest(Channel::Beta, 1).unwrap_err();
        assert_eq!(error.reason_code(), Some("LATEST_INVALID"));
    }

    #[test]
    fn a_build_without_a_transport_says_so_and_names_the_override() {
        let source = ReleaseAssetSource::new(NoTransport, BASE);
        let error = source.latest(Channel::Edge, 1).unwrap_err();
        assert_eq!(error.reason_code(), Some("TRANSPORT_UNAVAILABLE"));
        assert!(error.to_string().contains("--kb-source"));
    }

    #[test]
    fn a_compiled_directory_is_recognised_and_read() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bundle = BundleBuilder::new().build();
        bundle
            .write_to(dir.path())
            .unwrap_or_else(|e| panic!("{e}"));

        let source = DirSource::open(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(source.shape(), DirShape::Compiled);
        assert_eq!(source.latest(Channel::Edge, 1).unwrap(), Some(7));
        assert_eq!(source.latest(Channel::Beta, 1).unwrap(), None);

        let fetched = source.fetch(Channel::Edge, 1, 7).unwrap();
        assert_eq!(fetched.release, 7);
        assert_eq!(fetched.manifest_bytes, bundle.manifest_bytes);
        assert!(matches!(fetched.content, FetchedContent::Archive(_)));
    }

    #[test]
    fn an_unpacked_directory_is_recognised_and_read() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let bundle = BundleBuilder::new().build();
        let files = crate::archive::unpack(&bundle.archive, crate::Limits::default())
            .unwrap_or_else(|e| panic!("{e}"));
        for (path, data) in &files {
            let full = dir.path().join(path);
            std::fs::create_dir_all(full.parent().unwrap_or(dir.path()))
                .unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(&full, data).unwrap_or_else(|e| panic!("{e}"));
        }
        std::fs::write(dir.path().join("manifest.json"), &bundle.manifest_bytes)
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(
            dir.path().join("manifest.json.minisig"),
            &bundle.signature_text,
        )
        .unwrap_or_else(|e| panic!("{e}"));

        let source = DirSource::open(dir.path()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(source.shape(), DirShape::Unpacked);
        let fetched = source.fetch(Channel::Edge, 1, 7).unwrap();
        match fetched.content {
            FetchedContent::Files(read) => assert_eq!(read, files),
            FetchedContent::Archive(_) => panic!("an unpacked release gives files"),
        }
    }

    #[test]
    fn a_knowledge_base_checkout_is_refused_with_what_to_do_about_it() {
        let dir = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(dir.path().join("schema").join("1"))
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::create_dir_all(dir.path().join("tools").join("src"))
            .unwrap_or_else(|e| panic!("{e}"));

        let error = DirSource::open(dir.path()).unwrap_err();
        assert_eq!(error.reason_code(), Some("SOURCE_NOT_COMPILED"));
        assert!(error.to_string().contains("kb compile"));

        let empty = tempfile::tempdir().unwrap_or_else(|e| panic!("{e}"));
        let error = DirSource::open(empty.path()).unwrap_err();
        assert_eq!(
            error.reason_code(),
            None,
            "an empty folder is a usage error"
        );
    }
}

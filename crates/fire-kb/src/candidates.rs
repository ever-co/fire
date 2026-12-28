// SPDX-License-Identifier: Apache-2.0
//! The unverified tier of a release, on this machine (spec F03, §12.4: D-F03-50, D-F03-56 …
//! D-F03-59).
//!
//! A release may name, in its signed manifest, an archive of model candidates beside its bundle:
//! one line per hub repository, which the knowledge base's own generator pinned and nobody has
//! run. Nothing here is read by a sync, an update or a default plan. The archive is fetched only
//! when a person asks for a model outside the curated set or for the untested ones, and then:
//!
//! 1. its size and its SHA-256 are compared with the signed manifest before a byte of it is read;
//! 2. it is unpacked with the bundle's own reader, every entry a shard the manifest says it holds;
//! 3. it is written whole, under its hash, beside the releases, and renamed into place last.
//!
//! ```text
//! <state root>/kb/
//!   candidates/<archive sha256>/hub/<xx>.jsonl   the shards, as the archive held them
//!   candidates/<archive sha256>/bases.json       which repositories say they were made from which
//!   candidates/taken.json                        the lines a person named on this machine
//! ```
//!
//! A line is found by reading one shard: the shard of a repository is the first byte of the
//! SHA-256 of its name in lower case. A list reads every shard, one after another.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{RelPath, StateLock};
use fire_types::candidate::{TakenCandidate, TakenCandidates};
use fire_types::kb::candidate::ArchiveKind;
use fire_types::kb::{
    BundleManifest, CandidateLine, CandidatesArchive, CandidatesBlock, Sha256Hex,
};

use crate::archive::{Limits, unpack};
use crate::error::{KbError, RejectReason, Result};
use crate::source::BundleSource;
use crate::store::{KB_DIR, KbStore};
use crate::verify::sha256_hex;

/// The folder under `kb/` the tier is kept in.
pub const CANDIDATES_DIR: &str = "candidates";

/// The most an archive of the tier may be: the knowledge base's own ceiling for it (its
/// D-K13-16). A larger tier is cut by shard range into several archives.
pub const MAX_ARCHIVE_BYTES: u64 = 64 * 1024 * 1024;

/// The most one shard may be: the knowledge base's tools' limit for a file.
pub const MAX_SHARD_BYTES: u64 = 16 * 1024 * 1024;

/// How many shards there are at most: one per first byte of a digest.
const SHARDS: usize = 256;

/// Which repositories say they were made from which, per archive.
const BASES: &str = "bases.json";

/// The lines a person named.
const TAKEN: &str = "taken.json";

/// The code of a release that has no tier.
pub const NONE: &str = "CANDIDATES_NONE";
/// The code of a tier this Fire cannot use.
pub const UNREADABLE: &str = "CANDIDATES_UNREADABLE";
/// The code of a tier that is not on this machine.
pub const NOT_FETCHED: &str = "CANDIDATES_NOT_FETCHED";

/// The tier of a release, as its signed manifest names it: the block, or why it cannot be used.
///
/// # Errors
///
/// [`KbError::Tier`]: the release has none (`CANDIDATES_NONE`), or names one this Fire cannot
/// use (`CANDIDATES_UNREADABLE`), with why.
pub fn block_of(manifest: &BundleManifest) -> Result<CandidatesBlock> {
    match manifest.candidates() {
        None => Err(KbError::Tier {
            code: NONE,
            reason: format!(
                "release {} of the knowledge base holds no model candidates",
                manifest.release
            ),
        }),
        Some(Err(why)) => Err(KbError::Tier {
            code: UNREADABLE,
            reason: format!(
                "release {} of the knowledge base names model candidates this Fire cannot read: \
                 {why}",
                manifest.release
            ),
        }),
        Some(Ok(block)) => Ok(block),
    }
}

/// A path under `kb/candidates/`.
fn rel(name: &str) -> Result<RelPath> {
    Ok(RelPath::new(KB_DIR)?.join(&format!("{CANDIDATES_DIR}/{name}"))?)
}

/// Where the shards of one archive are kept.
fn folder_of(store: &KbStore, archive: &Sha256Hex) -> Result<PathBuf> {
    Ok(store.dir().path(&rel(archive.as_str())?))
}

/// Whether an archive is on the disk, whole: its folder exists only once it was written whole.
fn on_disk(store: &KbStore, archive: &CandidatesArchive) -> Result<bool> {
    Ok(folder_of(store, &archive.sha256)?.join(BASES).is_file())
}

/// Where the tier of a release stands on this machine, for `fire kb status` and the local API.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct TierStatus {
    /// The day the tier was read from the hub.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<String>,
    /// How many candidates the tier holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    /// How many builds they name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub builds: Option<u64>,
    /// What fetching the tier's single-file lines costs, in bytes: every such archive together.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes: Option<u64>,
    /// Whether every archive of its single-file lines is on this machine.
    pub on_disk: bool,
    /// What fetching its folder lines costs, in bytes, when the release has any (spec F03,
    /// D-F03-62): they are fetched only when asked, `fire kb sync --candidates folders`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder_bytes: Option<u64>,
    /// Whether every archive of its folder lines is on this machine, when it has any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folders_on_disk: Option<bool>,
    /// How many candidates a person named on this machine.
    pub taken: usize,
    /// How many of those are of an archive the release in use does not name: they give
    /// nothing until they are named again.
    pub stale: usize,
    /// Why the tier cannot be used, when it cannot: its code.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

/// Where the tier of `manifest` stands on this machine. `None`: the release has none and
/// nothing was ever taken.
pub fn status(store: &KbStore, manifest: &BundleManifest) -> Result<Option<TierStatus>> {
    let taken = taken(store)?;
    let block = match block_of(manifest) {
        Ok(block) => block,
        Err(KbError::Tier { code, .. }) if code == NONE && taken.taken.is_empty() => {
            return Ok(None);
        }
        Err(KbError::Tier { code, .. }) => {
            return Ok(Some(TierStatus {
                read: None,
                count: None,
                builds: None,
                bytes: None,
                on_disk: false,
                folder_bytes: None,
                folders_on_disk: None,
                taken: taken.taken.len(),
                stale: taken.taken.len(),
                problem: Some(code.to_owned()),
            }));
        }
        Err(other) => return Err(other),
    };
    // The two kinds apart: what each costs and whether each is here (D-F03-62).
    let mut whole = true;
    let mut folders_whole = true;
    let (mut bytes, mut folder_bytes) = (0_u64, None::<u64>);
    for archive in &block.archives {
        let here = on_disk(store, archive)?;
        match archive.kind() {
            ArchiveKind::File => {
                whole &= here;
                bytes += archive.bytes;
            }
            ArchiveKind::Folder => {
                folders_whole &= here;
                *folder_bytes.get_or_insert(0) += archive.bytes;
            }
        }
    }
    let named: Vec<&Sha256Hex> = block
        .archives
        .iter()
        .map(|archive| &archive.sha256)
        .collect();
    let stale = taken
        .taken
        .iter()
        .filter(|held| !named.contains(&&held.archive_sha256))
        .count();
    Ok(Some(TierStatus {
        read: Some(block.read.to_string()),
        count: Some(block.count),
        builds: Some(block.builds),
        bytes: Some(bytes),
        on_disk: whole,
        folders_on_disk: folder_bytes.map(|_| folders_whole),
        folder_bytes,
        taken: taken.taken.len(),
        stale,
        problem: None,
    }))
}

/// Which archives of the tier a fetch asks for (spec F03, D-F03-62).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Kinds {
    /// The archives of single-file lines: what `fire kb sync --candidates` fetches.
    #[default]
    Files,
    /// Those and the archives of folder lines: `fire kb sync --candidates folders`.
    FilesAndFolders,
}

impl Kinds {
    /// Whether an archive of `kind` is asked for.
    pub const fn asks(self, kind: ArchiveKind) -> bool {
        matches!(
            (self, kind),
            (Self::FilesAndFolders, _) | (Self::Files, ArchiveKind::File)
        )
    }
}

/// What a fetch of the tier did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// How many archives of the kinds asked for the tier has.
    pub archives: usize,
    /// How many of them were asked of the source: the others were on the disk already.
    pub asked: usize,
    /// How many bytes arrived.
    pub bytes: u64,
}

/// Fetches the tier of `manifest` from `source`, checks it against the signed manifest, and
/// keeps it under its hash (spec F03, D-F03-57).
///
/// An archive already on the disk is not asked for again. Nothing is written until an archive
/// has the size and the SHA-256 the manifest signed and unpacks to exactly the shards it says.
///
/// # Errors
///
/// The release has no tier this Fire can use ([`KbError::Tier`]); the source could not give an
/// archive; an archive is not the one the manifest signed (`CANDIDATES_MISMATCH`), is over a
/// limit, does not decode, or holds an entry that is not one of its shards (`UNSAFE_PATH`); or
/// the disk refused a write.
pub fn fetch(
    store: &KbStore,
    lock: &StateLock,
    manifest: &BundleManifest,
    major: u32,
    source: &dyn BundleSource,
    kinds: Kinds,
) -> Result<Fetched> {
    locked(store, lock)?;
    let block = block_of(manifest)?;
    let asked: Vec<&CandidatesArchive> = block
        .archives
        .iter()
        .filter(|archive| kinds.asks(archive.kind()))
        .collect();
    let mut fetched = Fetched {
        archives: asked.len(),
        asked: 0,
        bytes: 0,
    };
    for archive in asked {
        if on_disk(store, archive)? {
            continue;
        }
        if archive.bytes > MAX_ARCHIVE_BYTES {
            return Err(RejectReason::TooLarge(format!(
                "the candidates archive {} ({} bytes)",
                archive.name, archive.bytes
            ))
            .into());
        }
        let bytes = source
            .asset(
                manifest.channel,
                major,
                manifest.release,
                &archive.name,
                archive.bytes,
            )
            .map_err(|error| {
                // The source stops reading at the signed length: a longer archive is one the
                // manifest did not sign, which is what is said (spec F03, D-F03-57).
                if error.reason_code() == Some("TOO_LARGE") {
                    RejectReason::CandidatesMismatch(format!(
                        "{} is longer than the {} bytes the manifest signed",
                        archive.name, archive.bytes
                    ))
                    .into()
                } else {
                    error
                }
            })?;
        fetched.asked += 1;
        fetched.bytes += bytes.len() as u64;
        let shards = check(&bytes, archive)?;
        keep(store, archive, &shards)?;
    }
    Ok(fetched)
}

/// The shards of an archive, once it is the archive the manifest signed.
fn check(bytes: &[u8], archive: &CandidatesArchive) -> Result<BTreeMap<String, Vec<u8>>> {
    if bytes.len() as u64 != archive.bytes {
        return Err(RejectReason::CandidatesMismatch(format!(
            "{} is {} bytes and the manifest signed {}",
            archive.name,
            bytes.len(),
            archive.bytes
        ))
        .into());
    }
    if sha256_hex(bytes) != archive.sha256.as_str() {
        return Err(RejectReason::CandidatesMismatch(format!(
            "{} does not match the hash the manifest signed",
            archive.name
        ))
        .into());
    }
    let limits = Limits {
        max_archive_bytes: MAX_ARCHIVE_BYTES,
        max_unpacked_bytes: archive.unpacked_bytes,
        max_file_bytes: MAX_SHARD_BYTES,
        max_entries: SHARDS,
    };
    let files = unpack(bytes, limits)?;
    let mut shards = BTreeMap::new();
    let mut total = 0_u64;
    // An archive of folder lines holds `candidates/folders/<xx>.jsonl`, and only that (D-F03-62).
    let prefix = format!("candidates/{}/", archive.kind().shards());
    for (path, data) in files {
        let shard = path
            .strip_prefix(prefix.as_str())
            .and_then(|rest| rest.strip_suffix(".jsonl"))
            .filter(|shard| archive.holds(shard))
            .ok_or_else(|| {
                RejectReason::UnsafePath(format!(
                    "{path} is not a shard of the candidates archive {}",
                    archive.name
                ))
            })?
            .to_owned();
        total += data.len() as u64;
        shards.insert(shard, data);
    }
    if total != archive.unpacked_bytes {
        return Err(RejectReason::CandidatesMismatch(format!(
            "{} unpacks to {total} bytes and the manifest signed {}",
            archive.name, archive.unpacked_bytes
        ))
        .into());
    }
    Ok(shards)
}

/// Writes one archive's shards and its index of bases under its hash: into a folder beside its
/// place, renamed into place last.
fn keep(
    store: &KbStore,
    archive: &CandidatesArchive,
    shards: &BTreeMap<String, Vec<u8>>,
) -> Result<()> {
    let place = folder_of(store, &archive.sha256)?;
    let temporary = store.dir().path(&rel(&format!(
        ".{}.{}.tmp",
        archive.sha256,
        std::process::id()
    ))?);
    remove(&temporary)?;
    let hub = temporary.join("hub");
    std::fs::create_dir_all(&hub).map_err(|error| KbError::io("create", &hub, error))?;
    let mut bases: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (shard, data) in shards {
        let path = hub.join(format!("{shard}.jsonl"));
        std::fs::write(&path, data).map_err(|error| KbError::io("write", &path, error))?;
        for line in lines(data).filter_map(std::result::Result::ok) {
            if let Some(base) = &line.base {
                bases
                    .entry(base.to_ascii_lowercase())
                    .or_default()
                    .push(line.repo.clone());
            }
        }
    }
    let index = serde_json::to_vec(&bases).map_err(|error| KbError::Usage(error.to_string()))?;
    let path = temporary.join(BASES);
    std::fs::write(&path, index).map_err(|error| KbError::io("write", &path, error))?;
    remove(&place)?;
    std::fs::rename(&temporary, &place).map_err(|error| KbError::io("rename", &place, error))?;
    Ok(())
}

fn remove(path: &Path) -> Result<()> {
    fire_state::atomic::remove_folder(path).map_err(|error| KbError::io("remove", path, error))
}

/// Refuses a lock that is another state root's.
fn locked(store: &KbStore, lock: &StateLock) -> Result<()> {
    if lock.root() == store.dir().root() {
        Ok(())
    } else {
        Err(KbError::Usage(
            "the lock that was lent is another state root's".to_owned(),
        ))
    }
}

/// The lines of one shard, each read: a line that does not read, or whose words are not of the
/// form the schema states, is that line's error and not the shard's.
fn lines(data: &[u8]) -> impl Iterator<Item = std::result::Result<CandidateLine, String>> + '_ {
    data.split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            let read: CandidateLine =
                serde_json::from_slice(line).map_err(|error| error.to_string())?;
            read.check()?;
            Ok(read)
        })
}

/// How many lines a reading went through, and how many of them did not read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Read {
    /// Lines read.
    pub lines: u64,
    /// Lines that did not read and were passed over.
    pub unreadable: u64,
}

/// How many lines a listing of the tier gives when it is not told another number (spec F15,
/// D-F15-61).
pub const LISTED: usize = 20;

/// The tier listed, as `fire models --untested` prints it and `GET /fire/v1/catalog/untested`
/// answers (spec F15, D-F15-61; F12, D-F12-145). Nothing is ranked: every line is a model
/// nobody here has run, not yet tested, and is shown with its licence as the tier states it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct Listing {
    /// How many lines of the tier hold every word searched for: every line that reads, when
    /// nothing was searched for.
    pub matched: u64,
    /// How many lines of the tier did not read and were passed over.
    pub unreadable: u64,
    /// The first of them, the most downloaded first on the tier's own scale of 0 to 9, then by
    /// repository: at most the number asked for.
    pub lines: Vec<CandidateLine>,
}

/// The order of a listing: the most downloaded first, then by repository.
fn listed_order(left: &CandidateLine, right: &CandidateLine) -> std::cmp::Ordering {
    right
        .popularity
        .cmp(&left.popularity)
        .then_with(|| left.repo.cmp(&right.repo))
}

/// The tier of the release in use, on the disk: read one shard at a time (spec F03, D-F03-58).
/// Its archives of folder lines are read where they are on the disk, and are not needed to open
/// it (D-F03-62).
#[derive(Debug, Clone)]
pub struct Tier {
    block: CandidatesBlock,
    folders: Vec<(CandidatesArchive, PathBuf)>,
    /// What the archives of folder lines that are not on the disk would cost, in bytes.
    folders_missing: u64,
}

impl Tier {
    /// The tier of `manifest`, when it is on the disk.
    ///
    /// # Errors
    ///
    /// [`KbError::Tier`]: the release has none, has one this Fire cannot use, or its archives
    /// are not all on the disk (`CANDIDATES_NOT_FETCHED`, with what fetching them costs).
    pub fn open(store: &KbStore, manifest: &BundleManifest) -> Result<Self> {
        let block = block_of(manifest)?;
        let mut folders = Vec::new();
        let mut missing = 0_u64;
        let mut folders_missing = 0_u64;
        for archive in &block.archives {
            if on_disk(store, archive)? {
                folders.push((archive.clone(), folder_of(store, &archive.sha256)?));
            } else if archive.kind() == ArchiveKind::Folder {
                folders_missing += archive.bytes;
            } else {
                missing += archive.bytes;
            }
        }
        if missing > 0 {
            return Err(KbError::Tier {
                code: NOT_FETCHED,
                reason: format!(
                    "the model candidates of release {} are not on this machine: `fire kb sync \
                     --candidates` fetches them ({missing} bytes)",
                    manifest.release
                ),
            });
        }
        Ok(Self {
            block,
            folders,
            folders_missing,
        })
    }

    /// What fetching the release's folder lines would cost, in bytes, when some of them are
    /// not on this machine (D-F03-62): a name may be one of them.
    pub fn folders_not_fetched(&self) -> Option<u64> {
        (self.folders_missing > 0).then_some(self.folders_missing)
    }

    /// The block of the signed manifest the tier was checked against.
    pub const fn block(&self) -> &CandidatesBlock {
        &self.block
    }

    /// The archives on the disk that hold a shard, with their folders: one of each kind at most.
    fn holding(&self, shard: &str) -> impl Iterator<Item = &(CandidatesArchive, PathBuf)> {
        self.folders
            .iter()
            .filter(move |(archive, _)| archive.holds(shard))
    }

    /// The lines of one shard, read from every archive on the disk that holds it. An absent
    /// shard has none. A line in an archive of the other kind than its builds is passed over
    /// and counted: a folder line is read from an archive of folder lines only.
    fn shard(&self, shard: &str, read: &mut Read) -> Result<Vec<CandidateLine>> {
        let mut out = Vec::new();
        for (archive, folder) in self.holding(shard) {
            let path = folder.join("hub").join(format!("{shard}.jsonl"));
            let data = match std::fs::read(&path) {
                Ok(data) => data,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => continue,
                Err(error) => return Err(KbError::io("read", &path, error)),
            };
            for line in lines(&data) {
                read.lines += 1;
                match line {
                    Ok(line) if kind_of(&line) == archive.kind() => out.push(line),
                    Ok(_) | Err(_) => read.unreadable += 1,
                }
            }
        }
        Ok(out)
    }

    /// The line of a hub repository, whatever its letter case: one shard is read.
    ///
    /// # Errors
    ///
    /// The shard could not be read from the disk.
    pub fn find(&self, repo: &str) -> Result<Option<CandidateLine>> {
        let shard = shard_of(repo);
        let mut read = Read::default();
        Ok(self
            .shard(&shard, &mut read)?
            .into_iter()
            .find(|line| line.repo.eq_ignore_ascii_case(repo)))
    }

    /// The lines of the repositories that say they were made from `base`, whatever its letter
    /// case, in the order of the tier's listing: the most downloaded first.
    ///
    /// # Errors
    ///
    /// An index or a shard could not be read from the disk.
    pub fn made_from(&self, base: &str) -> Result<Vec<CandidateLine>> {
        let wanted = base.to_ascii_lowercase();
        let mut found = Vec::new();
        for (_, folder) in &self.folders {
            let path = folder.join(BASES);
            let data = std::fs::read(&path).map_err(|error| KbError::io("read", &path, error))?;
            let bases: BTreeMap<String, Vec<String>> =
                serde_json::from_slice(&data).map_err(|error| KbError::Tier {
                    code: UNREADABLE,
                    reason: format!("{} does not read: {error}", path.display()),
                })?;
            for repo in bases.get(&wanted).into_iter().flatten() {
                if let Some(line) = self.find(repo)? {
                    found.push(line);
                }
            }
        }
        found.sort_by(|left, right| {
            right
                .popularity
                .cmp(&left.popularity)
                .then_with(|| left.repo.cmp(&right.repo))
        });
        found.dedup_by(|left, right| left.repo == right.repo);
        Ok(found)
    }

    /// Hands every line of the tier to `visit`, shard by shard, until it answers `false`.
    ///
    /// # Errors
    ///
    /// A shard could not be read from the disk.
    pub fn each(&self, mut visit: impl FnMut(&CandidateLine) -> bool) -> Result<Read> {
        let mut read = Read::default();
        for first in 0..=255_u8 {
            let shard = format!("{first:02x}");
            for line in self.shard(&shard, &mut read)? {
                if !visit(&line) {
                    return Ok(read);
                }
            }
        }
        Ok(read)
    }

    /// The tier listed (spec F15, D-F15-61): the lines whose repository or base holds every
    /// word of `search`, without regard to letter case, the most downloaded first, then by
    /// repository; at most `limit` of them. Every shard is read; nothing is fetched.
    ///
    /// # Errors
    ///
    /// A shard could not be read from the disk.
    pub fn list(&self, search: &str, limit: usize) -> Result<Listing> {
        let words: Vec<String> = search.split_whitespace().map(str::to_lowercase).collect();
        let mut kept: Vec<CandidateLine> = Vec::new();
        let mut matched = 0_u64;
        // The lines kept are cut back to `limit` whenever they hold twice as many: a list of the
        // whole tier never holds every line at once.
        let room = limit.saturating_mul(2).max(64);
        let read = self.each(|line| {
            let names = format!("{} {}", line.repo, line.base.as_deref().unwrap_or_default())
                .to_lowercase();
            if words.iter().all(|word| names.contains(word.as_str())) {
                matched += 1;
                kept.push(line.clone());
                if kept.len() >= room {
                    kept.sort_by(listed_order);
                    kept.truncate(limit);
                }
            }
            true
        })?;
        kept.sort_by(listed_order);
        kept.truncate(limit);
        Ok(Listing {
            matched,
            unreadable: read.unreadable,
            lines: kept,
        })
    }

    /// The archive a line was read from: the one of its kind that holds its shard.
    pub fn archive_of(&self, line: &CandidateLine) -> Option<&CandidatesArchive> {
        let kind = kind_of(line);
        self.holding(&shard_of(&line.repo))
            .map(|(archive, _)| archive)
            .find(|archive| archive.kind() == kind)
    }
}

/// The kind of archive a line belongs in: folder lines in an archive of folder lines.
fn kind_of(line: &CandidateLine) -> ArchiveKind {
    if line
        .builds
        .iter()
        .any(fire_types::kb::candidate::CandidateBuild::is_folder)
    {
        ArchiveKind::Folder
    } else {
        ArchiveKind::File
    }
}

/// The shard of a hub repository: the first byte, in hexadecimal, of the SHA-256 of its name in
/// lower case (the knowledge base's D-K13-3).
pub fn shard_of(repo: &str) -> String {
    sha256_hex(repo.to_ascii_lowercase().as_bytes())[..2].to_owned()
}

/// The SHA-256 of a hub repository's name in lower case: what its shard and its model id are
/// made from.
pub fn repo_digest(repo: &str) -> Sha256Hex {
    sha256_hex(repo.to_ascii_lowercase().as_bytes())
        .parse()
        .unwrap_or_else(|_| unreachable!("a SHA-256 in hexadecimal is 64 lower-case digits"))
}

/// The group a candidate's pin is written in: no file of `artifacts/` holds it.
pub const PIN_GROUP: &str = "candidates";

/// The pins of a candidate's builds, as Fire writes them from its line (spec F05, D-F05-40).
///
/// Each is a `model-file` whose id is `candidate.<repo8>.<sha256>`, with one address — the manifest
/// block's form filled with the line's repository, commit and file — and the size and digest
/// the hub published. A build whose address the release's host policy does not allow gives no
/// pin; nor does a form that does not name each of its places once. Whether its licence must be
/// accepted is the release's licences policy's answer for the line's class, and is not stated
/// when the policy has no row for it that this Fire reads.
pub fn pins_of(
    line: &CandidateLine,
    block: &CandidatesBlock,
    release: &crate::Release,
) -> Vec<fire_types::kb::ArtifactEntry> {
    let licences = release
        .policy()
        .licences
        .as_ref()
        .and_then(|policy| fire_types::kb::LicencesPolicy::from_open(policy).ok());
    let row = licences.as_ref().and_then(|policy| {
        policy
            .classes
            .iter()
            .find(|class| class.id == line.licence.class)
    });
    let repo = repo_digest(&line.repo);
    // One pin per file: a single-file build's file, or every file of a folder build (spec F05,
    // D-F05-44). A file whose address the release's hosts do not allow costs its whole build.
    let pin_of = |path: &str, bytes: u64, sha256: &Sha256Hex, format: Option<&str>| {
        let url = block.address(&line.repo, &line.revision, path)?;
        let allowed =
            crate::host_allowed(&url, release.allowed_hosts(), release.host_policy(), false);
        if !allowed.is_allowed() {
            return None;
        }
        let mut pin = serde_json::json!({
            "id": fire_types::untested_pin_id(&repo, sha256),
            "kind": "model-file",
            "urls": [url],
            "bytes": bytes,
            "sha256": sha256.as_str(),
            "licence": line.licence.spdx,
            "supply_chain": "hashed-archive",
            "restricted": line.licence.restricted.as_str(),
            "gated": line.gated.is_gated()
        });
        if let Some(format) = format {
            pin["format"] = serde_json::Value::from(format);
        }
        // The four things a curated pin is written from, from the taken line and never from an
        // address: a step that fetches the file names it by them (spec F18, D-F18-54).
        pin["hub"] = serde_json::json!({
            "repo": line.repo,
            "revision": line.revision,
            "file": path,
            "sha256": sha256.as_str()
        });
        if let Some(row) = row {
            pin["requires_acceptance"] = serde_json::Value::Bool(
                row.consent.contains(&fire_types::kb::ConsentFlag::Licence),
            );
        }
        let pin = serde_json::from_value(pin).ok()?;
        Some(fire_types::kb::ArtifactEntry {
            group: PIN_GROUP.to_owned(),
            pin,
            bundle_path: None,
        })
    };
    let mut pins = Vec::new();
    for build in &line.builds {
        let format = Some(build.format.as_str());
        if build.folder.is_empty() {
            pins.extend(pin_of(&build.file, build.bytes, &build.sha256, format));
            continue;
        }
        // The build's own pin is its file's, which carries the format; the folder's other files
        // are its files, and a file named twice is one pin.
        let files: Option<Vec<_>> = build
            .folder
            .iter()
            .map(|file| {
                pin_of(
                    &file.path,
                    file.bytes,
                    &file.sha256,
                    (file.path == build.file).then_some(build.format.as_str()),
                )
            })
            .collect();
        for pin in files.into_iter().flatten() {
            if !pins
                .iter()
                .any(|held: &fire_types::kb::ArtifactEntry| held.pin.id == pin.pin.id)
            {
                pins.push(pin);
            }
        }
    }
    pins
}

/// What a person took, of the tier of `release`: each line whose archive the release names, and
/// the pins of its builds. A line of another archive is stale and gives nothing.
pub(crate) fn carried(
    store: &KbStore,
    release: &crate::Release,
) -> Result<(Vec<fire_types::kb::ArtifactEntry>, Vec<TakenCandidate>)> {
    let Some(Ok(block)) = release.manifest().candidates() else {
        return Ok((Vec::new(), Vec::new()));
    };
    let mut pins = Vec::new();
    let mut lines = Vec::new();
    for held in taken(store)?.taken {
        // A record of what was taken is the machine's own file: it is read again as a line, held to
        // its repository's digest, and to the text slot, the one slot the tier is planned for,
        // before the release carries anything from it.
        let sound = held.line.check().is_ok()
            && held.repo_sha256 == repo_digest(&held.line.repo)
            && held.line.slot == fire_types::kb::Slot::Text;
        if sound
            && block
                .archives
                .iter()
                .any(|archive| archive.sha256 == held.archive_sha256)
        {
            pins.extend(pins_of(&held.line, &block, release));
            lines.push(held);
        }
    }
    Ok((pins, lines))
}

/// `kb/candidates/taken.json`, or the empty record when there is none.
///
/// # Errors
///
/// The record is there and does not read.
pub fn taken(store: &KbStore) -> Result<TakenCandidates> {
    let path = store.dir().path(&rel(TAKEN)?);
    match std::fs::read(&path) {
        Ok(data) => serde_json::from_slice(&data).map_err(|error| KbError::Tier {
            code: UNREADABLE,
            reason: format!("{} does not read: {error}", path.display()),
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            Ok(TakenCandidates::default())
        }
        Err(error) => Err(KbError::io("read", &path, error)),
    }
}

/// Takes a line a person named into the record (spec F03, D-F03-59), in place of the one taken
/// before for its repository.
///
/// The record holds digests and a hub's names, nothing a redactor may change, so it is written
/// as it is, atomically.
///
/// # Errors
///
/// The lock is another root's, the record does not read, or the disk refused the write.
pub fn take(
    store: &KbStore,
    lock: &StateLock,
    line: CandidateLine,
    tier: &Tier,
) -> Result<TakenCandidate> {
    locked(store, lock)?;
    let archive = tier.archive_of(&line).ok_or_else(|| KbError::Tier {
        code: NOT_FETCHED,
        reason: format!("no archive of the tier holds the shard of {}", line.repo),
    })?;
    let taken_line = TakenCandidate {
        repo_sha256: repo_digest(&line.repo),
        archive_sha256: archive.sha256.clone(),
        line,
        taken_at: fire_types::Timestamp::now(),
    };
    let mut record = taken(store)?;
    record.schema_version = fire_types::SCHEMA_VERSION;
    record.take(taken_line.clone());
    let path = store.dir().path(&rel(TAKEN)?);
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(|error| KbError::io("create", folder, error))?;
    }
    let mut bytes =
        serde_json::to_vec_pretty(&record).map_err(|error| KbError::Usage(error.to_string()))?;
    bytes.push(b'\n');
    write_atomic(&path, &bytes, AtomicOptions::default())?;
    Ok(taken_line)
}

/// Removes the folder of every archive no release on the disk names, and a temporary folder a
/// fetch left behind. What a person took is kept: a line whose archive is gone is stale, and
/// says so.
pub(crate) fn prune(store: &KbStore) -> Result<()> {
    let root = store
        .dir()
        .path(&RelPath::new(KB_DIR)?.join(CANDIDATES_DIR)?);
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Ok(());
    };
    let mut named: Vec<String> = Vec::new();
    for release in store.releases_on_disk()? {
        let Ok(bytes) = store.read_manifest(release) else {
            continue;
        };
        let Ok(manifest) = serde_json::from_slice::<BundleManifest>(&bytes) else {
            continue;
        };
        if let Some(Ok(block)) = manifest.candidates() {
            named.extend(
                block
                    .archives
                    .iter()
                    .map(|archive| archive.sha256.to_string()),
            );
        }
    }
    for entry in entries.filter_map(std::result::Result::ok) {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if !named.contains(&name) {
            let _ = fire_state::atomic::remove_folder(&path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{BundleBuilder, NOW, TierTamper};
    use crate::{DirSource, Kb, SyncOptions};
    use fire_types::Channel;
    use serde_json::{Value, json};
    use std::cell::Cell;

    /// A line of the tier, as the knowledge base's generator writes one.
    fn line(repo: &str, base: Option<&str>, popularity: u8, digest: char) -> Value {
        let mut line = json!({
            "repo": repo,
            "revision": "0123456789abcdef0123456789abcdef01234567",
            "slot": "text",
            "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                         "commercial": "yes", "restricted": "none" },
            "gated": false,
            "popularity": popularity,
            "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                         "bytes": 4_000_000_000_u64, "sha256": digest.to_string().repeat(64) }],
            "params": 7_000_000_000_u64,
            "context": 8192
        });
        if let Some(base) = base {
            line["base"] = json!(base);
        }
        line
    }

    fn lines() -> Vec<Value> {
        vec![
            line("Maker/Seven-B-GGUF", Some("Origin/Seven-B"), 5, 'a'),
            line("Other/Seven-B-q-GGUF", Some("Origin/Seven-B"), 3, 'b'),
            line("Solo/Eight-B-GGUF", None, 4, 'c'),
        ]
    }

    /// A source that answers from a compiled directory and counts what it was asked for.
    struct Counting {
        dir: DirSource,
        assets: Cell<usize>,
    }

    impl BundleSource for Counting {
        fn describe(&self) -> String {
            self.dir.describe()
        }
        fn latest(&self, channel: Channel, major: u32) -> Result<Option<u64>> {
            self.dir.latest(channel, major)
        }
        fn fetch(
            &self,
            channel: Channel,
            major: u32,
            release: u64,
        ) -> Result<crate::source::FetchedRelease> {
            self.dir.fetch(channel, major, release)
        }
        fn asset(
            &self,
            channel: Channel,
            major: u32,
            release: u64,
            name: &str,
            max_bytes: u64,
        ) -> Result<Vec<u8>> {
            self.assets.set(self.assets.get() + 1);
            self.dir.asset(channel, major, release, name, max_bytes)
        }
    }

    /// A state root with `builder`'s release synced from a compiled directory.
    struct Synced {
        root: tempfile::TempDir,
        out: tempfile::TempDir,
        kb: Kb,
        source: Counting,
    }

    fn synced(builder: BundleBuilder) -> Synced {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let out = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let bundle = builder.build();
        bundle
            .write_to(out.path())
            .unwrap_or_else(|error| panic!("{error}"));
        let source = Counting {
            dir: DirSource::open(out.path()).unwrap_or_else(|error| panic!("{error}")),
            assets: Cell::new(0),
        };
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let mut kb = Kb::open(root.path()).unwrap_or_else(|error| panic!("{error}"));
        let keys = bundle.keys.clone();
        kb.sync(&lock, &source, &SyncOptions::new(Channel::Edge, NOW, &keys))
            .unwrap_or_else(|error| panic!("{error}"));
        drop(lock);
        Synced {
            root,
            out,
            kb,
            source,
        }
    }

    fn fetched(synced: &Synced) -> Result<Fetched> {
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        synced.kb.fetch_candidates(&lock, &synced.source)
    }

    fn code(result: Result<impl std::fmt::Debug>) -> Option<&'static str> {
        result.err().and_then(|error| error.reason_code())
    }

    /// A-F03-37: nothing but the act fetches the tier, and the act checks and keeps it.
    #[test]
    fn a_sync_fetches_no_tier_and_the_act_checks_it_and_keeps_it_by_its_hash() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        assert_eq!(synced.source.assets.get(), 0, "a sync asks for no tier");
        assert_eq!(code(synced.kb.candidates()), Some(NOT_FETCHED));
        let status = synced
            .kb
            .status(NOW)
            .candidates
            .unwrap_or_else(|| panic!("a tier"));
        assert!(!status.on_disk);
        assert_eq!((status.count, status.builds), (Some(3), Some(3)));

        let first = fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((first.archives, first.asked), (1, 1));
        assert!(first.bytes > 0);
        assert_eq!(synced.source.assets.get(), 1);
        let again = fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            again.asked, 0,
            "an archive on the disk is not asked for again"
        );
        assert_eq!(synced.source.assets.get(), 1);

        let status = synced
            .kb
            .status(NOW)
            .candidates
            .unwrap_or_else(|| panic!("a tier"));
        assert!(status.on_disk);
        assert_eq!(status.problem, None);

        // Kept under the hash the manifest signed, and nothing else beside it.
        let block = synced
            .kb
            .candidates()
            .unwrap_or_else(|e| panic!("{e}"))
            .block()
            .clone();
        let folder = synced
            .root
            .path()
            .join("kb")
            .join("candidates")
            .join(block.archives[0].sha256.as_str());
        assert!(folder.join("bases.json").is_file());
        assert!(folder.join("hub").is_dir());
    }

    /// A-F03-38: one shard for a name, whatever its letter case; the index for a base; all of
    /// them for a list.
    #[test]
    fn a_name_is_found_in_its_shard_a_base_by_its_index_and_a_list_reads_them_all() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));

        let found = tier
            .find("maker/seven-b-gguf")
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(
            found.map(|line| line.repo).as_deref(),
            Some("Maker/Seven-B-GGUF")
        );
        assert!(
            tier.find("Nobody/Nothing")
                .unwrap_or_else(|e| panic!("{e}"))
                .is_none()
        );
        assert_eq!(
            shard_of("Maker/Seven-B-GGUF"),
            shard_of("MAKER/SEVEN-B-GGUF")
        );

        let made: Vec<String> = tier
            .made_from("ORIGIN/seven-b")
            .unwrap_or_else(|error| panic!("{error}"))
            .into_iter()
            .map(|line| line.repo)
            .collect();
        assert_eq!(
            made,
            ["Maker/Seven-B-GGUF", "Other/Seven-B-q-GGUF"],
            "most downloaded first"
        );
        assert!(
            tier.made_from("Solo/Eight-B")
                .unwrap_or_default()
                .is_empty(),
            "a base no candidate names finds none"
        );

        let mut seen = Vec::new();
        let read = tier
            .each(|line| {
                seen.push(line.repo.clone());
                true
            })
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((read.lines, read.unreadable), (3, 0));
        seen.sort();
        assert_eq!(seen.len(), 3);
        let mut first = 0;
        tier.each(|_| {
            first += 1;
            false
        })
        .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(first, 1, "a visit that answers no stops the reading");
    }

    /// Spec F15 D-F15-61: the list keeps the lines whose repository or base holds every word,
    /// whatever its letter case, the most downloaded first, then by repository, at most the
    /// number asked for, and says how many matched.
    #[test]
    fn a_list_keeps_every_word_in_the_repository_or_its_base_most_downloaded_first() {
        let mut all = lines();
        all.push(line(
            "Maker/Seven-B-alt-GGUF",
            Some("Origin/Seven-B"),
            5,
            'd',
        ));
        let synced = synced(BundleBuilder::new().with_candidates(all));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let repos = |listing: &Listing| -> Vec<String> {
            listing.lines.iter().map(|line| line.repo.clone()).collect()
        };

        let everything = tier.list("", LISTED).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(everything.matched, 4);
        assert_eq!(
            repos(&everything),
            [
                "Maker/Seven-B-GGUF",
                "Maker/Seven-B-alt-GGUF",
                "Solo/Eight-B-GGUF",
                "Other/Seven-B-q-GGUF"
            ],
            "the most downloaded first, then by repository"
        );

        // A word of the base finds the conversions of it; every word must be held.
        let origin = tier
            .list("  ORIGIN  gguf ", LISTED)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(origin.matched, 3);
        let solo = tier
            .list("solo seven", LISTED)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!((solo.matched, solo.lines.len()), (0, 0));

        // A limit keeps the first lines and still counts every match.
        let two = tier.list("seven", 2).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(two.matched, 3);
        assert_eq!(
            repos(&two),
            ["Maker/Seven-B-GGUF", "Maker/Seven-B-alt-GGUF"]
        );
    }

    #[test]
    fn a_line_that_does_not_read_is_passed_over_and_counted() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()).tier_tamper(
            TierTamper {
                unreadable_line: true,
                ..TierTamper::default()
            },
        ));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let read = tier
            .each(|_| true)
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((read.lines, read.unreadable), (4, 1));
        assert!(tier.find("Solo/Eight-B-GGUF").unwrap_or_default().is_some());
    }

    /// A-F03-37: an archive that is not the one the manifest signed is refused before it is
    /// opened, and nothing of it is left on the disk.
    #[test]
    fn an_archive_that_is_not_the_signed_one_is_refused_and_leaves_nothing() {
        let refused = |change: &dyn Fn(&Path)| -> Option<&'static str> {
            let synced = synced(BundleBuilder::new().with_candidates(lines()));
            let block = synced
                .kb
                .release()
                .unwrap_or_else(|e| panic!("{e}"))
                .manifest()
                .clone();
            let name = block_of(&block).unwrap_or_else(|e| panic!("{e}")).archives[0]
                .name
                .clone();
            change(&synced.out.path().join(name));
            let answer = code(fetched(&synced));
            let folder = synced.root.path().join("kb").join("candidates");
            let left: Vec<_> = std::fs::read_dir(&folder)
                .map(|entries| entries.filter_map(std::result::Result::ok).collect())
                .unwrap_or_default();
            assert!(left.is_empty(), "{left:?}");
            assert_eq!(code(synced.kb.candidates()), Some(NOT_FETCHED));
            answer
        };
        let flip = |path: &Path| {
            let mut bytes = std::fs::read(path).unwrap_or_default();
            let middle = bytes.len() / 2;
            bytes[middle] ^= 1;
            std::fs::write(path, bytes).unwrap_or_else(|error| panic!("{error}"));
        };
        let longer = |path: &Path| {
            let mut bytes = std::fs::read(path).unwrap_or_default();
            bytes.push(0);
            std::fs::write(path, bytes).unwrap_or_else(|error| panic!("{error}"));
        };
        let gone = |path: &Path| std::fs::remove_file(path).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(refused(&flip), Some("CANDIDATES_MISMATCH"));
        // Longer than the manifest signed is not the archive it signed (F03 D-F03-57).
        assert_eq!(refused(&longer), Some("CANDIDATES_MISMATCH"));
        assert_eq!(
            refused(&gone),
            None,
            "a missing archive is unavailable, not refused"
        );
    }

    #[test]
    fn an_archive_that_holds_what_its_block_does_not_say_is_refused() {
        for (tamper, expected) in [
            (
                TierTamper {
                    stray_entry: true,
                    ..TierTamper::default()
                },
                "UNSAFE_PATH",
            ),
            (
                TierTamper {
                    narrow_range: true,
                    ..TierTamper::default()
                },
                "UNSAFE_PATH",
            ),
            (
                TierTamper {
                    unpacked_bytes: true,
                    ..TierTamper::default()
                },
                "CANDIDATES_MISMATCH",
            ),
        ] {
            let synced = synced(
                BundleBuilder::new()
                    .with_candidates(lines())
                    .tier_tamper(tamper),
            );
            assert_eq!(code(fetched(&synced)), Some(expected), "{tamper:?}");
            assert_eq!(
                code(synced.kb.candidates()),
                Some(NOT_FETCHED),
                "{tamper:?}"
            );
        }
    }

    #[test]
    fn a_release_without_a_tier_has_none_and_says_so() {
        let synced = synced(BundleBuilder::new());
        assert_eq!(code(synced.kb.candidates()), Some(NONE));
        assert_eq!(code(fetched(&synced)), Some(NONE));
        assert_eq!(synced.source.assets.get(), 0);
        assert!(synced.kb.status(NOW).candidates.is_none());
    }

    /// A-F03-38: a line a person named is taken, once for its repository, and stays taken; a
    /// tier that names another archive makes it stale.
    #[test]
    fn a_line_a_person_named_is_taken_once_and_is_stale_under_another_tier() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let store = synced.kb.store();
        for repo in ["Solo/Eight-B-GGUF", "solo/eight-b-gguf"] {
            let line = tier
                .find(repo)
                .unwrap_or_default()
                .unwrap_or_else(|| panic!("{repo}"));
            let held = take(store, &lock, line, &tier).unwrap_or_else(|e| panic!("{e}"));
            assert_eq!(held.archive_sha256, tier.block().archives[0].sha256);
            assert_eq!(held.repo_sha256, repo_digest("SOLO/Eight-B-GGUF"));
        }
        drop(lock);
        let record = taken(store).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(record.taken.len(), 1);
        let status = synced
            .kb
            .status(NOW)
            .candidates
            .unwrap_or_else(|| panic!("a tier"));
        assert_eq!((status.taken, status.stale), (1, 0));

        // The record is the person's: it is written as it is, and reads back the same.
        let path = synced
            .root
            .path()
            .join("kb")
            .join("candidates")
            .join("taken.json");
        let written: Value = serde_json::from_slice(&std::fs::read(&path).unwrap_or_default())
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(written["taken"][0]["line"]["repo"], "Solo/Eight-B-GGUF");

        // Under a release whose tier is another archive, it is stale.
        let mut other = lines();
        other.push(line("New/Nine-B-GGUF", None, 2, 'd'));
        let bundle = BundleBuilder::new()
            .release(8)
            .with_candidates(other)
            .build();
        let out = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        bundle
            .write_to(out.path())
            .unwrap_or_else(|error| panic!("{error}"));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let mut kb = Kb::open(synced.root.path()).unwrap_or_else(|error| panic!("{error}"));
        let keys = bundle.keys.clone();
        let source = DirSource::open(out.path()).unwrap_or_else(|error| panic!("{error}"));
        kb.sync(&lock, &source, &SyncOptions::new(Channel::Edge, NOW, &keys))
            .unwrap_or_else(|error| panic!("{error}"));
        drop(lock);
        let status = kb
            .status(NOW)
            .candidates
            .unwrap_or_else(|| panic!("a tier"));
        assert_eq!((status.taken, status.stale), (1, 1));
    }

    /// What was taken is read again before the release carries its pins. A record whose
    /// repository's digest is not its own, or whose line no longer reads, gives nothing.
    #[test]
    fn a_record_of_what_was_taken_that_does_not_hold_together_gives_no_pin() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let found = tier
            .find("Solo/Eight-B-GGUF")
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("the line"));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        take(synced.kb.store(), &lock, found, &tier).unwrap_or_else(|e| panic!("{e}"));
        drop(lock);
        let path = synced
            .root
            .path()
            .join("kb")
            .join("candidates")
            .join("taken.json");
        let written = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{e}"));
        let changes: [fn(&mut Value); 2] = [
            |record| record["taken"][0]["repo_sha256"] = json!("0".repeat(64)),
            |record| record["taken"][0]["line"]["revision"] = json!("not-a-commit"),
        ];
        for change in changes {
            let mut record: Value =
                serde_json::from_str(&written).unwrap_or_else(|e| panic!("{e}"));
            change(&mut record);
            std::fs::write(&path, record.to_string()).unwrap_or_else(|e| panic!("{e}"));
            let kb = Kb::open(synced.root.path()).unwrap_or_else(|error| panic!("{error}"));
            let release = kb.release().unwrap_or_else(|error| panic!("{error}"));
            assert!(release.taken().is_empty(), "{record}");
            assert!(release.untested_pins().is_empty(), "{record}");
        }
    }

    /// Two repositories that hold the same file under two licences are two pins, each with its own
    /// repository's licence, so neither can stand for the other in a plan, its download or its
    /// consent.
    #[test]
    fn one_file_in_two_repositories_is_two_pins_each_with_its_own_licence() {
        let mut open = line("Mirror/Same-GGUF", None, 5, 'd');
        let mut strict = line("Other/Same-GGUF", None, 4, 'd');
        strict["licence"] = json!({
            "tag": "llama3.1", "spdx": "LicenseRef-Llama-3.1", "class": "use-policy",
            "commercial": "yes", "restricted": "use-policy",
            "says": "Invented for the test: what the policy forbids."
        });
        open["builds"][0]["file"] = json!("same-Q4_K_M.gguf");
        strict["builds"][0]["file"] = json!("same-Q4_K_M.gguf");
        let synced = synced(BundleBuilder::new().with_candidates(vec![open, strict]));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let mut ids = Vec::new();
        for repo in ["Mirror/Same-GGUF", "Other/Same-GGUF"] {
            let found = tier
                .find(repo)
                .unwrap_or_default()
                .unwrap_or_else(|| panic!("{repo}"));
            ids.push(fire_types::untested_pin_id(
                &repo_digest(repo),
                &found.builds[0].sha256,
            ));
            take(synced.kb.store(), &lock, found, &tier).unwrap_or_else(|e| panic!("{e}"));
        }
        drop(lock);
        assert_ne!(ids[0], ids[1], "one file, two repositories, two ids");

        let kb = Kb::open(synced.root.path()).unwrap_or_else(|error| panic!("{error}"));
        let release = kb.release().unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(release.taken().len(), 2);
        assert_eq!(release.untested_pins().len(), 2);
        let open = release
            .artifact(&ids[0])
            .unwrap_or_else(|| panic!("the mirror's pin"));
        let strict = release
            .artifact(&ids[1])
            .unwrap_or_else(|| panic!("the other's pin"));
        assert_eq!(open.pin.sha256, strict.pin.sha256, "the same file");
        assert_eq!(open.pin.licence, "Apache-2.0");
        assert_eq!(open.pin.restricted.as_deref(), Some("none"));
        assert_eq!(strict.pin.licence, "LicenseRef-Llama-3.1");
        assert_eq!(strict.pin.restricted.as_deref(), Some("use-policy"));
        assert!(
            open.pin.urls[0].contains("/Mirror/Same-GGUF/"),
            "{:?}",
            open.pin.urls
        );
        assert!(
            strict.pin.urls[0].contains("/Other/Same-GGUF/"),
            "{:?}",
            strict.pin.urls
        );
    }

    /// A-F03-38, F05 A-F05-22: what a person took is a pin of the release in use wherever the
    /// root is opened, and gives none once the release names another tier.
    #[test]
    fn a_taken_line_is_a_pin_of_the_release_in_use_and_no_list_holds_it() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        fetched(&synced).unwrap_or_else(|error| panic!("{error}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let line = tier
            .find("Solo/Eight-B-GGUF")
            .unwrap_or_default()
            .unwrap_or_else(|| panic!("the line"));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        take(synced.kb.store(), &lock, line.clone(), &tier).unwrap_or_else(|e| panic!("{e}"));
        drop(lock);

        let kb = Kb::open(synced.root.path()).unwrap_or_else(|error| panic!("{error}"));
        let release = kb.release().unwrap_or_else(|error| panic!("{error}"));
        let id = fire_types::untested_pin_id(&repo_digest(&line.repo), &line.builds[0].sha256);
        let entry = release
            .artifact(&id)
            .unwrap_or_else(|| panic!("{id} is a pin"));
        // Not one the release signed: what decides whether a row is shared never sees it (spec
        // F18, D-F18-54).
        assert!(release.signed_artifact(&id).is_none());
        assert_eq!(entry.group, PIN_GROUP);
        assert_eq!(entry.pin.kind, fire_types::kb::PinKind::ModelFile);
        assert_eq!(entry.pin.bytes, line.builds[0].bytes);
        assert_eq!(entry.pin.sha256, line.builds[0].sha256.as_str());
        assert_eq!(
            entry.pin.urls,
            [format!(
                "https://example.org/Solo/Eight-B-GGUF/resolve/{}/model-Q4_K_M.gguf",
                line.revision
            )]
        );
        assert_eq!(entry.pin.restricted.as_deref(), Some("none"));
        assert_eq!(entry.pin.gated, Some(false));
        assert_eq!(release.taken().len(), 1);
        assert!(
            release.artifacts().iter().all(|pin| pin.pin.id != id),
            "the release's own list holds no candidate"
        );
    }

    #[test]
    fn a_build_whose_address_the_host_policy_refuses_gives_no_pin() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        let release = synced
            .kb
            .release()
            .unwrap_or_else(|error| panic!("{error}"));
        let mut block = block_of(release.manifest()).unwrap_or_else(|error| panic!("{error}"));
        let line: CandidateLine =
            serde_json::from_value(lines()[2].clone()).unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(pins_of(&line, &block, release).len(), 1);
        block.url = "https://elsewhere.example/{repo}/resolve/{revision}/{file}".to_owned();
        assert!(
            pins_of(&line, &block, release).is_empty(),
            "a host the release's policy does not allow"
        );
        block.url = "https://example.org/{repo}/resolve/{revision}".to_owned();
        assert!(
            pins_of(&line, &block, release).is_empty(),
            "a form without {{file}}"
        );
    }

    /// A folder line of the tier, as the knowledge base's K17 generator writes one: the
    /// configuration, the weights and the tokenizer, the build's own file the weights.
    fn folder_line(repo: &str, digit: char) -> Value {
        let file = |path: &str, bytes: u64, digit: char| json!({ "path": path, "bytes": bytes, "sha256": digit.to_string().repeat(64) });
        let mut folder = line(repo, None, 4, digit);
        folder["builds"] = json!([{
            "format": "safetensors", "quant": "BF16", "file": "model.safetensors",
            "bytes": 4_000_000_000_u64, "sha256": digit.to_string().repeat(64),
            "folder": [
                file("config.json", 1_000, '1'),
                file("model.safetensors", 4_000_000_000, digit),
                file("tokenizer.json", 7_000_000, '2')
            ]
        }]);
        folder
    }

    /// Spec F03 D-F03-62 (A-F03-41): the folder lines are an archive of their own. A sync with
    /// `--candidates` fetches the single files' archive alone, the status says the folders'
    /// apart with their size, and a name only the folders hold is not found and the size is
    /// known; with `--candidates folders` both are here and the folder line is found.
    #[test]
    fn the_folder_lines_are_an_archive_of_their_own_fetched_only_when_asked() {
        let synced = synced(BundleBuilder::new().with_candidates(vec![
            line("Maker/Seven-B-GGUF", Some("Origin/Seven-B"), 5, 'a'),
            folder_line("Maker/Seven-B", 'f'),
        ]));
        let lock =
            StateLock::acquire(synced.root.path(), "test", "0").unwrap_or_else(|e| panic!("{e}"));
        let files = synced
            .kb
            .fetch_candidates(&lock, &synced.source)
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!((files.archives, files.asked), (1, 1));
        let status = synced
            .kb
            .status(NOW)
            .candidates
            .unwrap_or_else(|| panic!("the release has a tier"));
        assert!(status.on_disk);
        assert_eq!(status.folders_on_disk, Some(false));
        let folder_bytes = status.folder_bytes.unwrap_or_else(|| panic!("{status:?}"));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(
            tier.find("Maker/Seven-B-GGUF")
                .unwrap_or_else(|e| panic!("{e}"))
                .is_some()
        );
        assert!(
            tier.find("Maker/Seven-B")
                .unwrap_or_else(|e| panic!("{e}"))
                .is_none(),
            "a folder line is read from the folders' archive only"
        );
        assert_eq!(tier.folders_not_fetched(), Some(folder_bytes));

        let both = synced
            .kb
            .fetch_candidates_of(&lock, &synced.source, Kinds::FilesAndFolders)
            .unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(
            (both.archives, both.asked),
            (2, 1),
            "the files' archive was here"
        );
        drop(lock);
        let status = synced.kb.status(NOW).candidates.unwrap_or_else(|| panic!());
        assert_eq!(status.folders_on_disk, Some(true));
        let tier = synced
            .kb
            .candidates()
            .unwrap_or_else(|error| panic!("{error}"));
        let found = tier
            .find("maker/seven-b")
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("the folder line is found once its archive is here"));
        assert!(found.builds[0].is_folder());
        assert_eq!(tier.folders_not_fetched(), None);
        assert_eq!(
            tier.archive_of(&found).map(CandidatesArchive::kind),
            Some(ArchiveKind::Folder)
        );
    }

    /// Spec F05 D-F05-44 (A-F05-24 in part): a folder line gives one pin per file, the build's
    /// own pin the one with the format; a file whose address the release's hosts refuse costs
    /// the build.
    #[test]
    fn a_folder_build_is_pinned_file_by_file_and_a_refused_file_costs_the_build() {
        let synced = synced(BundleBuilder::new().with_candidates(lines()));
        let release = synced
            .kb
            .release()
            .unwrap_or_else(|error| panic!("{error}"));
        let mut block = block_of(release.manifest()).unwrap_or_else(|error| panic!("{error}"));
        let line: CandidateLine = serde_json::from_value(folder_line("Maker/Seven-B", 'f'))
            .unwrap_or_else(|e| panic!("{e}"));
        let pins = pins_of(&line, &block, release);
        assert_eq!(pins.len(), 3);
        let repo = repo_digest(&line.repo);
        let own = fire_types::untested_pin_id(&repo, &line.builds[0].sha256);
        for pin in &pins {
            assert!(fire_types::is_untested_pin(&pin.pin.id), "{}", pin.pin.id);
            assert_eq!(
                pin.pin.format.as_deref(),
                (pin.pin.id == own).then_some("safetensors"),
                "{}",
                pin.pin.id
            );
        }
        block.url = "https://elsewhere.example/{repo}/resolve/{revision}/{file}".to_owned();
        assert_eq!(pins_of(&line, &block, release).len(), 0);
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The store and its downloads (spec F05, A-F05-11 … A-F05-19).
//!
//! **No test here contacts a host.** A pin's address is `https://example.org/…`, a made-up
//! host under a made-up policy. Most tests answer it from a script; the streamed, ranged,
//! redirecting and killed cases answer it from a server inside the test, bound to the
//! loopback address, through a transport that maps the pin's address to that server.

// A test reads top to bottom as one account of one rule; splitting it would hide the rule.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)]

use std::collections::{BTreeMap, VecDeque};
use std::io::{Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_kb::verify::sha256_hex;
use fire_net::NetError;
use fire_net::download::{HttpsTransport, Opened, Request, Transport};
use fire_net::test_support::{Route, Server};
use fire_state::{StateDir, StateLock};
use fire_store::{
    Consent, FetchOptions, Limits, Progress, Store, StoreError, Stored, Via, Watch, Wrap,
    development_source, files_of, path_of,
};
use fire_types::action::{DownloadFacts, Grants};
use fire_types::kb::{BundleManifest, ConsentFlag, IndexName, Restriction, TrustLevel};
use fire_types::{ActionCode, ArtifactSource, KbRef, PartialRecord, StoreRef, UndoRecord};
use serde_json::{Value, json};

// ── the made-up release ──────────────────────────────────────────────────────

const ARCHIVE: &str = "example.archive";
const MIRROR: &str = "example.mirror";
const MODEL: &str = "example.model";
const ELSEWHERE: &str = "example.elsewhere";
const MUTABLE: &str = "example.mutable";
const GATED: &str = "example.gated";
const IMAGE: &str = "example.image";

const ARCHIVE_URL: &str = "https://example.org/files/archive.bin";
const MODEL_URL: &str = "https://example.org/files/model.bin";

fn archive() -> Vec<u8> {
    (0..5000_u32).map(|at| (at % 251) as u8).collect()
}

fn model() -> Vec<u8> {
    (0..65_536_u32).map(|at| (at * 31 % 253) as u8).collect()
}

fn pin(id: &str, kind: &str, url: Option<&str>, bytes: &[u8], more: Value) -> Value {
    let mut pin = json!({
        "id": id, "kind": kind, "bytes": bytes.len(), "sha256": sha256_hex(bytes),
        "licence": "MIT", "supply_chain": "hashed-archive",
        "restricted": "none", "requires_acceptance": false, "gated": false
    });
    if let Some(url) = url {
        pin["urls"] = json!([url]);
    }
    for (key, value) in more.as_object().unwrap() {
        pin[key] = value.clone();
    }
    json!({ "group": "example", "pin": pin, "bundle_path": null })
}

/// A release whose pins and host policy are made up, and whose other indices are a compiled
/// release's own.
fn release() -> Arc<Release> {
    let index =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb/edge-66/index");
    let mut files: BTreeMap<String, Vec<u8>> = BTreeMap::new();
    for entry in std::fs::read_dir(&index).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            files.insert(format!("index/{name}"), std::fs::read(&path).unwrap());
        }
    }
    let pins = json!([
        pin(
            ARCHIVE,
            "engine-archive",
            Some(ARCHIVE_URL),
            &archive(),
            json!({ "format": "zip" })
        ),
        pin(
            MIRROR,
            "engine-archive",
            Some("https://example.org/files/mirror.bin"),
            &archive(),
            json!({ "format": "zip" })
        ),
        pin(MODEL, "model-file", Some(MODEL_URL), &model(), json!({})),
        pin(
            ELSEWHERE,
            "model-file",
            Some("https://other.example.net/files/x.bin"),
            &archive(),
            json!({})
        ),
        pin(
            MUTABLE,
            "model-file",
            Some("https://example.org/latest/x.bin"),
            &archive(),
            json!({})
        ),
        pin(
            GATED,
            "model-file",
            Some("https://example.org/files/gated.bin"),
            &archive(),
            json!({ "gated": true })
        ),
        pin(
            IMAGE,
            "container-image",
            None,
            &archive(),
            json!({ "image": "registry.example.org/example@sha256:0" })
        ),
    ]);
    files.insert(
        IndexName::Artifacts.bundle_path(),
        serde_json::to_vec(
            &json!({ "schema": "ever-fire/kb@1", "index": "artifacts", "items": pins }),
        )
        .unwrap(),
    );
    let path = IndexName::Policy.bundle_path();
    let mut policy: Value = serde_json::from_slice(&files[&path]).unwrap();
    policy["hosts"] = json!({
        "hosts": [
            { "host": "example.org", "role": "download", "immutable_paths": ["^/files/[^/]+$"] },
            { "host": "objects.example.org", "role": "redirect" }
        ],
        "reviewed": "2026-11-14"
    });
    files.insert(path, serde_json::to_vec(&policy).unwrap());

    let bundle = BundleBuilder::new().build();
    let mut manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    manifest.hosts = vec!["example.org".to_owned(), "objects.example.org".to_owned()];
    Release::load(manifest, bundle.manifest_sha256, &files).unwrap()
}

// ── a state root, and what is under it ───────────────────────────────────────

struct Root {
    _folder: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
}

fn root() -> Root {
    let folder = tempfile::tempdir().unwrap();
    let dir = StateDir::new(folder.path());
    let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
    Root {
        _folder: folder,
        dir,
        lock,
    }
}

/// Every file of the store's two folders, relative to the state root, sorted.
fn listing(dir: &StateDir) -> Vec<String> {
    fn walk(root: &Path, folder: &Path, out: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(folder) else {
            return;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.push(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    let mut out = Vec::new();
    for folder in ["store", "downloads"] {
        walk(dir.root(), &dir.root().join(folder), &mut out);
    }
    out.sort();
    out
}

const STAGING: &str = if cfg!(feature = "live-usb") {
    "store/downloads"
} else {
    "downloads"
};

fn options() -> FetchOptions {
    FetchOptions {
        limits: Limits {
            idle: Duration::from_secs(3),
            block_bytes: 256,
            ..Limits::default()
        },
        ..FetchOptions::default()
    }
}

fn facts(artifact: &str) -> DownloadFacts {
    DownloadFacts {
        artifact: KbRef::from(artifact),
        bytes: 0,
        flags: Vec::new(),
        requires_acceptance: Some(false),
        gated: Some(false),
        restricted: Some(Restriction::None),
        notes: Vec::new(),
        found: None,
    }
}

fn approved() -> Grants {
    serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-14T10:00:00.000Z" },
        "consent": [], "max_class": "S1"
    }))
    .unwrap()
}

/// One fetch with a consent that covers it.
fn fetch(
    store: &Store<'_>,
    release: &Release,
    artifact: &str,
    via: &Via<'_>,
    options: &FetchOptions,
) -> Result<Stored, StoreError> {
    let cancel = AtomicBool::new(false);
    fetch_until(store, release, artifact, via, options, &cancel)
}

fn fetch_until(
    store: &Store<'_>,
    release: &Release,
    artifact: &str,
    via: &Via<'_>,
    options: &FetchOptions,
    cancel: &AtomicBool,
) -> Result<Stored, StoreError> {
    fetch_watched(store, release, artifact, via, options, cancel, &mut |_| {})
}

/// The same, with every block written told to `progress`.
fn fetch_watched(
    store: &Store<'_>,
    release: &Release,
    artifact: &str,
    via: &Via<'_>,
    options: &FetchOptions,
    cancel: &AtomicBool,
    progress: &mut dyn FnMut(Progress<'_>),
) -> Result<Stored, StoreError> {
    let (facts, grants) = (facts(artifact), approved());
    store.fetch(
        &KbRef::from(artifact),
        release,
        &Consent {
            facts: &facts,
            grants: &grants,
        },
        via,
        options,
        &mut Watch { progress, cancel },
    )
}

// ── a scripted transport ─────────────────────────────────────────────────────

/// What follows the bytes of a scripted body.
enum After {
    /// The body ends.
    End,
    /// The line goes away.
    Break,
    /// Nothing more arrives until the script is dropped. The second flag is set once the
    /// reader is waiting: the line is silent.
    Stall(Arc<AtomicBool>, Arc<AtomicBool>),
}

struct Body {
    bytes: Cursor<Vec<u8>>,
    after: After,
}

impl Read for Body {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = self.bytes.read(into)?;
        if read > 0 {
            return Ok(read);
        }
        match &self.after {
            After::End => Ok(0),
            After::Break => Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset)),
            After::Stall(released, silent) => {
                silent.store(true, Ordering::SeqCst);
                while !released.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(0)
            }
        }
    }
}

enum Answer {
    /// A body: the byte it begins at, its bytes, the total the server declares, its validator,
    /// and what follows the bytes.
    Body(
        u64,
        Vec<u8>,
        Option<u64>,
        Option<&'static str>,
        fn(&Script) -> After,
    ),
    Redirect(&'static str),
    Fails(fn() -> NetError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Asked {
    url: String,
    offset: u64,
    if_range: Option<String>,
}

#[derive(Default)]
struct Script {
    answers: Mutex<VecDeque<Answer>>,
    asked: Mutex<Vec<Asked>>,
    released: Arc<AtomicBool>,
    /// Set when a stalled body's reader began to wait.
    silent: Arc<AtomicBool>,
}

impl Script {
    fn of(answers: Vec<Answer>) -> Self {
        let script = Self::default();
        *script.answers.lock().unwrap() = answers.into();
        script
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }
}

impl Drop for Script {
    fn drop(&mut self) {
        self.released.store(true, Ordering::SeqCst);
    }
}

impl Transport for Script {
    fn open(&self, request: &Request<'_>) -> fire_net::Result<Opened> {
        self.asked.lock().unwrap().push(Asked {
            url: request.url.to_owned(),
            offset: request.offset,
            if_range: request.if_range.map(str::to_owned),
        });
        let answer = self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("the script has an answer for every request that is made");
        match answer {
            Answer::Body(from, bytes, total, validator, after) => Ok(Opened::Body {
                from,
                total,
                validator: validator.map(str::to_owned),
                body: Box::new(Body {
                    bytes: Cursor::new(bytes),
                    after: after(self),
                }),
            }),
            Answer::Redirect(to) => Ok(Opened::Redirect { to: to.to_owned() }),
            Answer::Fails(error) => Err(error()),
        }
    }
}

fn ends(_: &Script) -> After {
    After::End
}

fn breaks(_: &Script) -> After {
    After::Break
}

fn stalls(script: &Script) -> After {
    After::Stall(script.released.clone(), script.silent.clone())
}

/// The whole file, as a server that declares its length and a validator sends it.
fn whole(bytes: Vec<u8>) -> Answer {
    let total = bytes.len() as u64;
    Answer::Body(0, bytes, Some(total), Some("\"v1\""), ends)
}

// ── A-F05-11 ─────────────────────────────────────────────────────────────────

#[test]
fn live_fetch_verifies_overlay_or_preload_before_any_request() {
    let release = release();
    let script = Script::of(vec![]);
    let image = tempfile::tempdir().unwrap();
    let media = fire_store::LiveMedia::new(image.path(), None).unwrap();
    let via = Via::network(&script).with_media(Some(&media));
    let (facts, grants) = (facts(ARCHIVE), approved());
    let digest = sha256_hex(&archive());
    let preload = image.path().join("blobs").join(&digest);
    std::fs::create_dir_all(preload.parent().unwrap()).unwrap();
    for overlay in [false, true] {
        let state = root();
        let store = Store::new(&state.dir, &state.lock);
        let dest = state.dir.root().join("store/blobs").join(&digest);
        let source = if overlay { &dest } else { &preload };
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        let fetch = |grants: &Grants| {
            store.fetch(
                &KbRef::from(ARCHIVE),
                &release,
                &Consent {
                    facts: &facts,
                    grants,
                },
                &via,
                &options(),
                &mut Watch {
                    progress: &mut |_| {},
                    cancel: &AtomicBool::new(false),
                },
            )
        };
        let mut corrupt = archive();
        corrupt[0] ^= 1;
        std::fs::write(source, &corrupt).unwrap();
        let mut missing = approved();
        missing.approval = None;
        assert_eq!(
            fetch(&missing).unwrap_err().code,
            ActionCode::ConsentMissing
        );
        assert_eq!(fetch(&grants).unwrap_err().code, ActionCode::DigestMismatch);
        assert_eq!(std::fs::read(source).unwrap(), corrupt);
        std::fs::write(source, archive()).unwrap();
        let stored = fetch(&grants).unwrap();
        assert!(!stored.fetched);
        assert_eq!(stored.source, ArtifactSource::Found);
        assert_eq!(std::fs::read(&dest).unwrap(), archive());
        assert!(!fetch(&grants).unwrap().fetched);
    }
    assert_eq!(
        script.asked(),
        Vec::new(),
        "live files never needed a request"
    );
}

#[test]
fn a_fetch_stores_the_pins_bytes_and_a_second_asks_for_nothing() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![whole(archive())]);
    let pin = &release.artifact(ARCHIVE).unwrap().pin;
    assert_eq!(
        path_of(&root.dir, pin),
        None,
        "nothing is answered for what is not stored"
    );

    let mut seen = Vec::new();
    let (facts, grants) = (facts(ARCHIVE), approved());
    let stored = store
        .fetch(
            &KbRef::from(ARCHIVE),
            &release,
            &Consent {
                facts: &facts,
                grants: &grants,
            },
            &Via::network(&script),
            &options(),
            &mut Watch {
                progress: &mut |progress: Progress<'_>| seen.push((progress.done, progress.total)),
                cancel: &AtomicBool::new(false),
            },
        )
        .unwrap();
    let digest = sha256_hex(&archive());
    assert_eq!(stored.artifact.as_str(), ARCHIVE);
    assert_eq!(stored.sha256.as_str(), digest);
    assert_eq!(stored.bytes, 5000);
    assert_eq!(stored.path, format!("store/blobs/{digest}"));
    assert!(stored.fetched);
    assert_eq!(stored.source, ArtifactSource::Network);
    // Exactly the pin's bytes, under the pin's digest; a reference beside it; no partial.
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        archive()
    );
    assert_eq!(
        listing(&root.dir),
        [
            format!("store/blobs/{digest}"),
            format!("store/refs/{digest}.json")
        ]
    );
    assert_eq!(path_of(&root.dir, pin), Some(stored.path.clone()));
    assert_eq!(
        files_of(&root.dir, &KbRef::from(ARCHIVE)),
        listing(&root.dir)
    );
    let reference: StoreRef = serde_json::from_slice(
        &std::fs::read(root.dir.root().join(format!("store/refs/{digest}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(reference.artifacts, [KbRef::from(ARCHIVE)]);
    // Progress was reported after every block, and ended at the pin's size.
    assert_eq!(seen.len(), 20);
    assert_eq!(seen.last(), Some(&(5000, 5000)));
    // One request, for the whole file, to the pin's own address.
    assert_eq!(
        script.asked(),
        [Asked {
            url: ARCHIVE_URL.to_owned(),
            offset: 0,
            if_range: None
        }]
    );

    // A second fetch asks for nothing — the script has no answer left — and verifies.
    let again = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert!(!again.fetched);
    assert_eq!(again.path, stored.path);
    assert_eq!(script.asked().len(), 1);
    assert_eq!(
        store.verify(pin, &AtomicBool::new(false)).unwrap(),
        Some(again)
    );

    // A pin with the same content is the same file: nothing is asked for, and the reference
    // lists both.
    let mirror = fetch(&store, &release, MIRROR, &Via::network(&script), &options()).unwrap();
    assert!(!mirror.fetched);
    assert_eq!(mirror.path, stored.path);
    assert_eq!(script.asked().len(), 1);
    assert_eq!(listing(&root.dir).len(), 2);
}

#[test]
fn a_stored_file_that_no_longer_verifies_is_fetched_again() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![whole(archive()), whole(archive())]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    let pin = &release.artifact(ARCHIVE).unwrap().pin;

    // One byte of the stored file changes; its length does not.
    let blob = root.dir.root().join(&stored.path);
    let mut bytes = std::fs::read(&blob).unwrap();
    bytes[100] ^= 0xff;
    std::fs::write(&blob, &bytes).unwrap();
    // `path_of` does not read the file; `verify` does, and removes nothing.
    assert!(path_of(&root.dir, pin).is_some());
    let wrong = store.verify(pin, &AtomicBool::new(false)).unwrap_err();
    assert_eq!(wrong.code, ActionCode::DigestMismatch);
    assert!(blob.is_file());

    let again = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert!(
        again.fetched,
        "a file that is not the pin's is not 'already in place'"
    );
    assert_eq!(std::fs::read(&blob).unwrap(), archive());
    assert_eq!(script.asked().len(), 2);
}

// ── A-F05-12 ─────────────────────────────────────────────────────────────────

#[test]
fn a_host_outside_the_policy_is_refused_before_a_request() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(Vec::new());
    for artifact in [ELSEWHERE, MUTABLE] {
        let refused = fetch(
            &store,
            &release,
            artifact,
            &Via::network(&script),
            &options(),
        )
        .unwrap_err();
        assert_eq!(refused.code, ActionCode::HostNotAllowed, "{artifact}");
        assert_eq!(refused.partial_bytes, None);
    }
    assert_eq!(script.asked(), Vec::new(), "no request was made");
    assert_eq!(
        listing(&root.dir),
        Vec::<String>::new(),
        "not a byte was written"
    );

    // An artifact the release does not pin, and a pin that is not a download.
    let unknown = fetch(
        &store,
        &release,
        "example.absent",
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    assert_eq!(unknown.code, ActionCode::RecipeInvalid);
    let image = fetch(&store, &release, IMAGE, &Via::network(&script), &options()).unwrap_err();
    assert_eq!(image.code, ActionCode::StepKindNotBuilt);
    assert_eq!(script.asked(), Vec::new());
}

#[test]
fn a_redirect_that_leaves_the_list_is_refused() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);

    // To a host that is not on the list; to plain http; to a download host's mutable path.
    for to in [
        "https://other.example.net/blob",
        "http://objects.example.org/blob",
        "https://example.org/latest/x.bin",
    ] {
        let script = Script::of(vec![Answer::Redirect(to)]);
        let refused = fetch(
            &store,
            &release,
            ARCHIVE,
            &Via::network(&script),
            &options(),
        )
        .unwrap_err();
        assert_eq!(refused.code, ActionCode::RedirectNotAllowed, "{to}");
        // Only the pin's own address was asked: the refused one never was.
        assert_eq!(script.asked().len(), 1, "{to}");
        assert_eq!(script.asked()[0].url, ARCHIVE_URL);
        assert_eq!(
            listing(&root.dir),
            Vec::<String>::new(),
            "not a byte was written"
        );
        // The address a redirect named is not repeated: it may carry a signature.
        assert!(!refused.detail.contains("example"), "{}", refused.detail);
    }

    // A chain longer than the limit is refused where it passes it.
    let hop = || Answer::Redirect("https://objects.example.org/blob?signature=secret");
    let script = Script::of(vec![hop(), hop(), hop(), hop(), hop(), hop()]);
    let refused = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    assert_eq!(refused.code, ActionCode::RedirectNotAllowed);
    assert_eq!(
        script.asked().len(),
        6,
        "the first address and five redirects"
    );

    // A redirect the policy allows is followed, and what it named is written nowhere.
    let script = Script::of(vec![hop(), whole(archive())]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert!(stored.fetched);
    assert_eq!(
        script.asked()[1].url,
        "https://objects.example.org/blob?signature=secret"
    );
    for file in listing(&root.dir) {
        let bytes = std::fs::read(root.dir.root().join(&file)).unwrap();
        assert!(
            !String::from_utf8_lossy(&bytes).contains("signature"),
            "{file} holds the address of a redirect"
        );
    }
}

// ── A-F05-13 ─────────────────────────────────────────────────────────────────

#[test]
fn wrong_bytes_leave_nothing() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let mut other = archive();
    other[4999] ^= 1;
    let mut longer = archive();
    longer.push(0);
    let shorter = archive()[..4000].to_vec();

    let cases: Vec<(&str, Answer, ActionCode)> = vec![
        // The pin's length, another content.
        ("another digest", whole(other), ActionCode::DigestMismatch),
        // One byte more, and the server says so: refused before the body is read.
        (
            "declared longer",
            whole(longer.clone()),
            ActionCode::SizeMismatch,
        ),
        // One byte more, and the server declares nothing: refused the moment it arrives.
        (
            "undeclared longer",
            Answer::Body(0, longer, None, Some("\"v1\""), ends),
            ActionCode::SizeMismatch,
        ),
        // The server declares nothing and ends early: it said this was the whole file.
        (
            "undeclared shorter",
            Answer::Body(0, shorter, None, Some("\"v1\""), ends),
            ActionCode::SizeMismatch,
        ),
    ];
    for (what, answer, code) in cases {
        let script = Script::of(vec![answer]);
        let refused = fetch(
            &store,
            &release,
            ARCHIVE,
            &Via::network(&script),
            &options(),
        )
        .unwrap_err();
        assert_eq!(refused.code, code, "{what}");
        assert_eq!(refused.partial_bytes, None, "{what}");
        assert_eq!(
            listing(&root.dir),
            Vec::<String>::new(),
            "{what}: something was left"
        );
        assert_eq!(
            path_of(&root.dir, &release.artifact(ARCHIVE).unwrap().pin),
            None
        );
    }
}

// ── A-F05-14, A-F05-15 ───────────────────────────────────────────────────────

#[test]
fn a_dropped_line_keeps_the_partial_and_the_next_fetch_asks_for_the_rest() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let bytes = archive();
    let digest = sha256_hex(&bytes);

    // Two thousand bytes arrive, then the line goes away.
    let script = Script::of(vec![Answer::Body(
        0,
        bytes[..2000].to_vec(),
        Some(5000),
        Some("\"v1\""),
        breaks,
    )]);
    let dropped = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    assert_eq!(dropped.code, ActionCode::Offline);
    assert_eq!(dropped.partial_bytes, Some(2000));
    assert_eq!(
        listing(&root.dir),
        [
            format!("{STAGING}/{digest}.json"),
            format!("{STAGING}/{digest}.part")
        ]
    );
    let part = root.dir.root().join(format!("{STAGING}/{digest}.part"));
    assert_eq!(std::fs::read(&part).unwrap(), bytes[..2000]);
    let record: PartialRecord = serde_json::from_slice(
        &std::fs::read(root.dir.root().join(format!("{STAGING}/{digest}.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(record.artifact.as_str(), ARCHIVE);
    assert_eq!(record.validator.as_deref(), Some("\"v1\""));
    assert_eq!(
        files_of(&root.dir, &KbRef::from(ARCHIVE)),
        listing(&root.dir)
    );
    assert_eq!(
        path_of(&root.dir, &release.artifact(ARCHIVE).unwrap().pin),
        None
    );

    // The body ends early though the server had declared the pin's size: the same, as a
    // download that stopped arriving.
    let script = Script::of(vec![Answer::Body(
        2000,
        bytes[2000..3000].to_vec(),
        Some(5000),
        Some("\"v1\""),
        ends,
    )]);
    let stopped = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    assert_eq!(stopped.code, ActionCode::Timeout);
    assert_eq!(stopped.partial_bytes, Some(3000));
    assert_eq!(
        script.asked(),
        [Asked {
            url: ARCHIVE_URL.to_owned(),
            offset: 2000,
            if_range: Some("\"v1\"".to_owned())
        }]
    );

    // The next fetch asks only for the rest, on the condition that it is still that file.
    let script = Script::of(vec![Answer::Body(
        3000,
        bytes[3000..].to_vec(),
        Some(5000),
        Some("\"v1\""),
        ends,
    )]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert!(stored.fetched);
    assert_eq!(script.asked()[0].offset, 3000);
    assert_eq!(script.asked()[0].if_range.as_deref(), Some("\"v1\""));
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        bytes
    );
    assert_eq!(
        listing(&root.dir).len(),
        2,
        "the partial and its record are gone"
    );
}

#[test]
fn a_file_that_changed_is_fetched_again_from_its_first_byte() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let bytes = archive();

    // The first attempt gets two thousand bytes of what the server had then.
    let stale = vec![9_u8; 2000];
    let script = Script::of(vec![Answer::Body(
        0,
        stale,
        Some(5000),
        Some("\"old\""),
        breaks,
    )]);
    fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();

    // The server has another file now. Asked for the rest of the old one, it sends the whole
    // of the new one — and the store starts again instead of joining the two.
    let script = Script::of(vec![Answer::Body(
        0,
        bytes.clone(),
        Some(5000),
        Some("\"new\""),
        ends,
    )]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert_eq!(script.asked()[0].offset, 2000);
    assert_eq!(script.asked()[0].if_range.as_deref(), Some("\"old\""));
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        bytes
    );

    // A server that gave nothing to resume against: the next attempt starts from nothing.
    let root = self::root();
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![Answer::Body(
        0,
        bytes[..2000].to_vec(),
        Some(5000),
        None,
        breaks,
    )]);
    let dropped = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    assert_eq!(dropped.partial_bytes, Some(2000));
    let script = Script::of(vec![whole(bytes.clone())]);
    fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert_eq!(
        script.asked(),
        [Asked {
            url: ARCHIVE_URL.to_owned(),
            offset: 0,
            if_range: None
        }]
    );

    // A server that refuses the range of a partial is asked once for the whole file.
    let root = self::root();
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![Answer::Body(
        0,
        bytes[..2000].to_vec(),
        Some(5000),
        Some("\"v1\""),
        breaks,
    )]);
    fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap_err();
    let script = Script::of(vec![
        Answer::Fails(|| NetError::Status {
            url: String::new(),
            status: 416,
        }),
        whole(bytes),
    ]);
    fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    let offsets: Vec<u64> = script.asked().iter().map(|asked| asked.offset).collect();
    assert_eq!(offsets, [2000, 0]);
}

#[test]
fn a_cancel_keeps_the_partial() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let bytes = archive();

    // Set before the fetch: nothing is asked for.
    let script = Script::of(Vec::new());
    let stopped = fetch_until(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
        &AtomicBool::new(true),
    )
    .unwrap_err();
    assert_eq!(stopped.code, ActionCode::Cancelled);
    assert_eq!(script.asked(), Vec::new());

    // Set while the line is silent: the fetch ends at once, not when the line gives up.
    let script = Script::of(vec![Answer::Body(
        0,
        bytes[..1024].to_vec(),
        Some(5000),
        Some("\"v1\""),
        stalls,
    )]);
    // The events: the four blocks are on the disk, and the reader waits on a silent line. The
    // fetch has nothing left to write then, and is waiting for the line when it is cancelled.
    let cancel = Arc::new(AtomicBool::new(false));
    let on_disk = Arc::new(AtomicU64::new(0));
    let setter = {
        let (cancel, on_disk, silent) = (cancel.clone(), on_disk.clone(), script.silent.clone());
        std::thread::spawn(move || {
            while on_disk.load(Ordering::SeqCst) < 1024 || !silent.load(Ordering::SeqCst) {
                std::thread::yield_now();
            }
            cancel.store(true, Ordering::SeqCst);
        })
    };
    let slow = FetchOptions {
        limits: Limits {
            idle: Duration::from_secs(60),
            block_bytes: 256,
            ..Limits::default()
        },
        ..FetchOptions::default()
    };
    let started = Instant::now();
    let stopped = fetch_watched(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &slow,
        &cancel,
        &mut |progress| on_disk.store(progress.done, Ordering::SeqCst),
    )
    .unwrap_err();
    setter.join().unwrap();
    assert_eq!(stopped.code, ActionCode::Cancelled);
    assert_eq!(stopped.partial_bytes, Some(1024));
    assert!(
        started.elapsed() < Duration::from_secs(10),
        "{:?}",
        started.elapsed()
    );

    // And the next fetch continues from it.
    let script = Script::of(vec![Answer::Body(
        1024,
        bytes[1024..].to_vec(),
        Some(5000),
        Some("\"v1\""),
        ends,
    )]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    assert_eq!(script.asked()[0].offset, 1024);
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        bytes
    );
}

/// An artifact, how its request fails, and the code that is.
type Failing = (&'static str, fn() -> NetError, ActionCode);

#[test]
fn a_line_that_stalls_or_answers_badly_is_its_code_and_keeps_what_arrived() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let quick = FetchOptions {
        limits: Limits {
            idle: Duration::from_millis(400),
            block_bytes: 256,
            ..Limits::default()
        },
        ..FetchOptions::default()
    };
    let script = Script::of(vec![Answer::Body(
        0,
        archive()[..512].to_vec(),
        Some(5000),
        Some("\"v1\""),
        stalls,
    )]);
    let stalled = fetch(&store, &release, ARCHIVE, &Via::network(&script), &quick).unwrap_err();
    assert_eq!(stalled.code, ActionCode::Timeout);
    assert_eq!(stalled.partial_bytes, Some(512));

    let cases: [Failing; 8] = [
        (
            GATED,
            || NetError::Status {
                url: String::new(),
                status: 403,
            },
            ActionCode::Gated,
        ),
        (
            GATED,
            || NetError::Status {
                url: String::new(),
                status: 401,
            },
            ActionCode::Gated,
        ),
        // The same answer for a pin that is not gated is only a status.
        (
            MODEL,
            || NetError::Status {
                url: String::new(),
                status: 403,
            },
            ActionCode::HttpStatus,
        ),
        (
            MODEL,
            || NetError::Status {
                url: String::new(),
                status: 404,
            },
            ActionCode::HttpStatus,
        ),
        (
            MODEL,
            || NetError::Status {
                url: String::new(),
                status: 503,
            },
            ActionCode::HttpStatus,
        ),
        (
            MODEL,
            || NetError::Timeout { url: String::new() },
            ActionCode::Timeout,
        ),
        (
            MODEL,
            || NetError::Unreachable {
                url: String::new(),
                detail: "https://objects.example.org/blob?signature=secret failed".to_owned(),
            },
            ActionCode::Offline,
        ),
        // A connection that could not be secured is not "no connection".
        (
            MODEL,
            || NetError::Tls {
                url: String::new(),
                detail: "the certificate is not trusted".to_owned(),
            },
            ActionCode::ConnectionNotSecured,
        ),
    ];
    for (artifact, error, code) in cases {
        let script = Script::of(vec![Answer::Fails(error)]);
        let failed = fetch(
            &store,
            &release,
            artifact,
            &Via::network(&script),
            &options(),
        )
        .unwrap_err();
        assert_eq!(failed.code, code, "{artifact}");
        // What the transport said is not repeated: it may hold the address of a redirect.
        assert!(!failed.detail.contains("signature"), "{}", failed.detail);
        // Each is a failure a run can be resumed after.
        assert_eq!(code.exit_code(), 24);
    }
    // The partial of the first attempt was not touched by any of them.
    assert_eq!(files_of(&root.dir, &KbRef::from(ARCHIVE)).len(), 2);
}

// ── A-F05-16 ─────────────────────────────────────────────────────────────────

/// A file that takes some bytes and then refuses.
struct Refuses {
    inner: Box<dyn Write>,
    room: usize,
    with: std::io::ErrorKind,
}

impl Write for Refuses {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if self.room == 0 {
            return Err(std::io::Error::from(self.with));
        }
        let take = bytes.len().min(self.room);
        let written = self.inner.write(&bytes[..take])?;
        self.room -= written;
        Ok(written)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.inner.flush()
    }
}

fn a_disk_that_fills(inner: Box<dyn Write>) -> Box<dyn Write> {
    Box::new(Refuses {
        inner,
        room: 300,
        with: std::io::ErrorKind::StorageFull,
    })
}

fn a_file_that_is_refused(inner: Box<dyn Write>) -> Box<dyn Write> {
    Box::new(Refuses {
        inner,
        room: 300,
        with: std::io::ErrorKind::PermissionDenied,
    })
}

#[test]
fn a_full_disk_keeps_the_partial() {
    let release = release();
    let bytes = archive();

    // Less free space than is still to arrive: refused before a request is made.
    let root = root();
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(Vec::new());
    let tight = FetchOptions {
        free_bytes: Some(4999),
        ..options()
    };
    let full = fetch(&store, &release, ARCHIVE, &Via::network(&script), &tight).unwrap_err();
    assert_eq!(full.code, ActionCode::DiskFull);
    assert_eq!(script.asked(), Vec::new());
    assert_eq!(listing(&root.dir), Vec::<String>::new());
    // Exactly enough is enough: no margin is invented.
    let script = Script::of(vec![whole(bytes.clone())]);
    let exact = FetchOptions {
        free_bytes: Some(5000),
        ..options()
    };
    fetch(&store, &release, ARCHIVE, &Via::network(&script), &exact).unwrap();

    // The disk fills while the file is written: what was written is kept.
    let cases: [(Wrap, ActionCode); 2] = [
        (a_disk_that_fills, ActionCode::DiskFull),
        (a_file_that_is_refused, ActionCode::WriteFailed),
    ];
    for (wrap, code) in cases {
        let root = self::root();
        let store = Store::new(&root.dir, &root.lock).writing_through(wrap);
        let script = Script::of(vec![whole(bytes.clone())]);
        let failed = fetch(
            &store,
            &release,
            ARCHIVE,
            &Via::network(&script),
            &options(),
        )
        .unwrap_err();
        assert_eq!(failed.code, code);
        assert_eq!(failed.partial_bytes, Some(300));
        assert_eq!(code.exit_code(), 14);
        assert_eq!(listing(&root.dir).len(), 2, "the partial and its record");

        // With room again, the rest is asked for, and counted against what is already there.
        let store = Store::new(&root.dir, &root.lock);
        let script = Script::of(vec![Answer::Body(
            300,
            bytes[300..].to_vec(),
            Some(5000),
            Some("\"v1\""),
            ends,
        )]);
        let needs = FetchOptions {
            free_bytes: Some(4700),
            ..options()
        };
        let stored = fetch(&store, &release, ARCHIVE, &Via::network(&script), &needs).unwrap();
        assert_eq!(script.asked()[0].offset, 300);
        assert_eq!(
            std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
            bytes
        );
    }
}

// ── A-F05-17 ─────────────────────────────────────────────────────────────────

#[test]
fn a_consent_that_was_not_given_fetches_nothing() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(Vec::new());
    let attempt = |facts: &DownloadFacts, grants: &Grants| {
        store
            .fetch(
                &KbRef::from(MODEL),
                &release,
                &Consent { facts, grants },
                &Via::network(&script),
                &options(),
                &mut Watch {
                    progress: &mut |_: Progress<'_>| {},
                    cancel: &AtomicBool::new(false),
                },
            )
            .unwrap_err()
    };

    // The plan is not approved. An absent approval is not an approval.
    let mut unapproved = approved();
    unapproved.approval = None;
    assert_eq!(
        attempt(&facts(MODEL), &unapproved).code,
        ActionCode::ConsentMissing
    );

    // The consent is another artifact's.
    assert_eq!(
        attempt(&facts(ARCHIVE), &approved()).code,
        ActionCode::ConsentMissing
    );

    // The download needs a flag that was not given; given another, it still does.
    let mut large = facts(MODEL);
    large.flags = vec![ConsentFlag::LargeDownload];
    let refused = attempt(&large, &approved());
    assert_eq!(refused.code, ActionCode::ConsentMissing);
    assert!(
        refused.detail.contains("large_download"),
        "{}",
        refused.detail
    );
    let mut other = approved();
    other.consent = vec![ConsentFlag::MeteredNetwork];
    assert_eq!(attempt(&large, &other).code, ActionCode::ConsentMissing);

    // What was approved allows no write at all.
    let mut reads_only = approved();
    reads_only.max_class = fire_types::SafetyClass::S0;
    assert_eq!(
        attempt(&facts(MODEL), &reads_only).code,
        ActionCode::ClassNotAllowed
    );

    assert_eq!(script.asked(), Vec::new(), "no request was made");
    assert_eq!(
        listing(&root.dir),
        Vec::<String>::new(),
        "nothing was written"
    );

    // With the flag given, it is fetched.
    let script = Script::of(vec![whole(model())]);
    let mut given = approved();
    given.consent = vec![ConsentFlag::LargeDownload];
    let stored = store
        .fetch(
            &KbRef::from(MODEL),
            &release,
            &Consent {
                facts: &large,
                grants: &given,
            },
            &Via::network(&script),
            &options(),
            &mut Watch {
                progress: &mut |_: Progress<'_>| {},
                cancel: &AtomicBool::new(false),
            },
        )
        .unwrap();
    assert!(stored.fetched);
}

// ── A-F05-18 ─────────────────────────────────────────────────────────────────

fn undo_record(action: Value) -> UndoRecord {
    serde_json::from_value(json!({
        "seq": 1, "at": "2026-11-14T10:00:00.000Z", "run_id": "run_01JD3W5N8Q0000000000000002",
        "journal_seq": 1, "safety": "S1", "action": action
    }))
    .unwrap()
}

fn removes(artifact: &str) -> UndoRecord {
    undo_record(json!({ "op": "remove_artifact", "artifact": artifact }))
}

#[test]
fn remove_needs_its_record_and_leaves_nothing() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![whole(archive())]);
    let stored = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    let archive_ref = KbRef::from(ARCHIVE);
    let held = listing(&root.dir);

    // A record that removes something else, or that is no removal of an artifact, proves
    // nothing: the store removes only what the run's own record names.
    for record in [
        removes(MODEL),
        undo_record(json!({ "op": "remove_path", "path": stored.path, "kind": "file" })),
    ] {
        let refused = store.remove(&archive_ref, &record).unwrap_err();
        assert_eq!(refused.code, ActionCode::UndoFailed);
        assert_eq!(listing(&root.dir), held);
    }

    let removed = store.remove(&archive_ref, &removes(ARCHIVE)).unwrap();
    assert_eq!(removed, held);
    assert_eq!(listing(&root.dir), Vec::<String>::new());
    assert_eq!(files_of(&root.dir, &archive_ref), Vec::<String>::new());
    assert_eq!(
        path_of(&root.dir, &release.artifact(ARCHIVE).unwrap().pin),
        None
    );
    // A second time there is nothing, and that is a success.
    assert_eq!(
        store.remove(&archive_ref, &removes(ARCHIVE)).unwrap(),
        Vec::<String>::new()
    );

    // An unfinished download goes too: an undo leaves no partial behind.
    let script = Script::of(vec![Answer::Body(
        0,
        model()[..4096].to_vec(),
        Some(65_536),
        Some("\"v1\""),
        breaks,
    )]);
    fetch(&store, &release, MODEL, &Via::network(&script), &options()).unwrap_err();
    assert_eq!(files_of(&root.dir, &KbRef::from(MODEL)).len(), 2);
    let removed = store.remove(&KbRef::from(MODEL), &removes(MODEL)).unwrap();
    assert_eq!(removed.len(), 2);
    assert_eq!(listing(&root.dir), Vec::<String>::new());
}

#[test]
fn a_blob_two_artifacts_name_stays_until_the_second_goes() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let script = Script::of(vec![whole(archive())]);
    fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&script),
        &options(),
    )
    .unwrap();
    fetch(&store, &release, MIRROR, &Via::network(&script), &options()).unwrap();
    let held = listing(&root.dir);
    assert_eq!(held.len(), 2);
    assert_eq!(files_of(&root.dir, &KbRef::from(MIRROR)), held);

    // The first goes: the file stays, because another artifact is that file too.
    let removed = store
        .remove(&KbRef::from(ARCHIVE), &removes(ARCHIVE))
        .unwrap();
    assert_eq!(removed, Vec::<String>::new());
    assert_eq!(listing(&root.dir), held);
    assert_eq!(
        path_of(&root.dir, &release.artifact(ARCHIVE).unwrap().pin),
        None
    );
    assert!(path_of(&root.dir, &release.artifact(MIRROR).unwrap().pin).is_some());
    assert_eq!(
        files_of(&root.dir, &KbRef::from(ARCHIVE)),
        Vec::<String>::new()
    );

    let removed = store
        .remove(&KbRef::from(MIRROR), &removes(MIRROR))
        .unwrap();
    assert_eq!(removed, held);
    assert_eq!(listing(&root.dir), Vec::<String>::new());
}

// ── A-F05-19 ─────────────────────────────────────────────────────────────────

#[test]
fn a_development_source_needs_a_development_release() {
    let folder = tempfile::tempdir().unwrap();
    let refused = development_source(folder.path(), TrustLevel::BuiltIn).unwrap_err();
    assert_eq!(refused.code, ActionCode::HostNotAllowed);
    assert!(development_source(folder.path(), TrustLevel::Development).is_ok());
}

#[test]
fn a_folder_is_held_to_the_pin() {
    let release = release();
    let folder = tempfile::tempdir().unwrap();
    let source = development_source(folder.path(), TrustLevel::Development).unwrap();

    // The file is not in the folder.
    let root = root();
    let store = Store::new(&root.dir, &root.lock);
    let missing = fetch(&store, &release, ARCHIVE, &source.via(), &options()).unwrap_err();
    assert_eq!(missing.code, ActionCode::HttpStatus);

    // The right length and another content; then another length. Neither is stored.
    let mut other = archive();
    other[0] ^= 1;
    std::fs::write(folder.path().join("archive.bin"), &other).unwrap();
    let wrong = fetch(&store, &release, ARCHIVE, &source.via(), &options()).unwrap_err();
    assert_eq!(wrong.code, ActionCode::DigestMismatch);
    std::fs::write(folder.path().join("archive.bin"), &archive()[..4000]).unwrap();
    let short = fetch(&store, &release, ARCHIVE, &source.via(), &options()).unwrap_err();
    assert_eq!(short.code, ActionCode::SizeMismatch);
    assert_eq!(listing(&root.dir), Vec::<String>::new());

    // The host policy is asked all the same: a folder does not make a host allowed.
    std::fs::write(folder.path().join("x.bin"), archive()).unwrap();
    let elsewhere = fetch(&store, &release, ELSEWHERE, &source.via(), &options()).unwrap_err();
    assert_eq!(elsewhere.code, ActionCode::HostNotAllowed);

    // The pin's file: stored under the same checks, and it says where it came from.
    std::fs::write(folder.path().join("archive.bin"), archive()).unwrap();
    let stored = fetch(&store, &release, ARCHIVE, &source.via(), &options()).unwrap();
    assert!(stored.fetched);
    assert_eq!(stored.source, ArtifactSource::Development);
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        archive()
    );
    let again = fetch(&store, &release, ARCHIVE, &source.via(), &options()).unwrap();
    assert_eq!(
        (again.fetched, again.source),
        (false, ArtifactSource::Development)
    );

    // A download from the folder that was stopped is resumed against the file's own
    // validator, and one whose file was replaced meanwhile starts again.
    std::fs::write(folder.path().join("model.bin"), model()).unwrap();
    // Stopped once some of it is on the disk: the event, and not a length of time, which a
    // crowded machine can spend before the first block or after the last.
    let cancel = AtomicBool::new(false);
    let capped = FetchOptions {
        rate: Some(8192),
        ..options()
    };
    let stopped = fetch_watched(
        &store,
        &release,
        MODEL,
        &source.via(),
        &capped,
        &cancel,
        &mut |progress| {
            if progress.done > 0 {
                cancel.store(true, Ordering::SeqCst);
            }
        },
    )
    .unwrap_err();
    assert_eq!(stopped.code, ActionCode::Cancelled);
    let arrived = stopped.partial_bytes.unwrap();
    assert!(arrived > 0 && arrived < 65_536, "{arrived}");
    let stored = fetch(&store, &release, MODEL, &source.via(), &options()).unwrap();
    assert_eq!(stored.source, ArtifactSource::Development);
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        model()
    );
}

// ── the loopback server: real sockets, and a process that is killed ──────────

/// A transport that answers a pin's `https` address from the server inside the test:
/// `https://<host>/<path>` is asked as `http://127.0.0.1:<port>/<host>/<path>`, and a
/// redirect the server sends is read back the same way.
struct Loopback {
    inner: HttpsTransport,
    port: u16,
}

impl Loopback {
    fn to(port: u16) -> Self {
        Self {
            inner: HttpsTransport::plain_loopback(
                "fire-store-test/0",
                Duration::from_secs(5),
                Duration::from_secs(5),
            ),
            port,
        }
    }
}

impl Transport for Loopback {
    fn open(&self, request: &Request<'_>) -> fire_net::Result<Opened> {
        let local = format!("http://127.0.0.1:{}/", self.port);
        let rest = request
            .url
            .strip_prefix("https://")
            .ok_or_else(|| NetError::NotHttps(request.url.to_owned()))?;
        let opened = self.inner.open(&Request {
            url: &format!("{local}{rest}"),
            ..*request
        })?;
        Ok(match opened {
            Opened::Redirect { to } => Opened::Redirect {
                to: format!("https://{}", to.strip_prefix(&local).unwrap_or(&to)),
            },
            body @ Opened::Body { .. } => body,
        })
    }
}

#[test]
fn a_fetch_goes_through_a_redirect_over_real_sockets() {
    let (root, release) = (root(), release());
    let store = Store::new(&root.dir, &root.lock);
    let server = Server::start();
    server.route(
        "/example.org/files/model.bin",
        Route {
            redirect: Some("/objects.example.org/blob?signature=secret".to_owned()),
            ..Route::default()
        },
    );
    server.route(
        "/objects.example.org/blob?signature=secret",
        Route {
            body: model(),
            etag: Some("\"m1\"".to_owned()),
            pieces: Some((4096, Duration::ZERO)),
            ..Route::default()
        },
    );
    let stored = fetch(
        &store,
        &release,
        MODEL,
        &Via::network(&Loopback::to(server.port())),
        &options(),
    )
    .unwrap();
    assert!(stored.fetched);
    assert_eq!(
        std::fs::read(root.dir.root().join(&stored.path)).unwrap(),
        model()
    );
    let paths: Vec<String> = server.seen().into_iter().map(|seen| seen.path).collect();
    assert_eq!(
        paths,
        [
            "/example.org/files/model.bin",
            "/objects.example.org/blob?signature=secret"
        ]
    );

    // A redirect to a host the policy does not list is not asked, over sockets either.
    let root = self::root();
    let store = Store::new(&root.dir, &root.lock);
    server.route(
        "/example.org/files/archive.bin",
        Route {
            redirect: Some("/other.example.net/blob".to_owned()),
            ..Route::default()
        },
    );
    let before = server.seen().len();
    let refused = fetch(
        &store,
        &release,
        ARCHIVE,
        &Via::network(&Loopback::to(server.port())),
        &options(),
    )
    .unwrap_err();
    assert_eq!(refused.code, ActionCode::RedirectNotAllowed);
    assert_eq!(server.seen().len(), before + 1);
    assert_eq!(listing(&root.dir), Vec::<String>::new());
}

const HELPER_ROOT: &str = "FIRE_STORE_TEST_HELPER_ROOT";
const HELPER_PORT: &str = "FIRE_STORE_TEST_HELPER_PORT";

/// Not a test of its own: the process `a_fetch_resumes_after_its_process_was_killed` starts
/// and kills. Run without its two variables it does nothing.
#[test]
fn helper_fetches_slowly() {
    let (Ok(folder), Ok(port)) = (std::env::var(HELPER_ROOT), std::env::var(HELPER_PORT)) else {
        return;
    };
    let dir = StateDir::new(&folder);
    let lock = StateLock::acquire(Path::new(&folder), "test", "0").unwrap();
    let store = Store::new(&dir, &lock);
    // Slow enough that it is still downloading when it is killed.
    let slow = FetchOptions {
        rate: Some(4096),
        limits: Limits {
            block_bytes: 512,
            ..Limits::default()
        },
        ..FetchOptions::default()
    };
    let _ = fetch(
        &store,
        &release(),
        MODEL,
        &Via::network(&Loopback::to(port.parse().unwrap())),
        &slow,
    );
}

#[test]
fn a_fetch_resumes_after_its_process_was_killed() {
    let release = release();
    let folder = tempfile::tempdir().unwrap();
    let server = Server::start();
    server.route(
        "/example.org/files/model.bin",
        Route {
            body: model(),
            etag: Some("\"m1\"".to_owned()),
            ..Route::default()
        },
    );
    let digest = sha256_hex(&model());
    let part = folder.path().join(format!("{STAGING}/{digest}.part"));

    // A second process of this test's own binary fetches the file, slowly.
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_fetches_slowly", "--test-threads=1"])
        .env(HELPER_ROOT, folder.path())
        .env(HELPER_PORT, server.port().to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // It is killed half-way: by its own process id, and waited for, so that none is left.
    let started = Instant::now();
    let killed_at = loop {
        let arrived = std::fs::metadata(&part).map_or(0, |found| found.len());
        if arrived >= 2048 {
            helper.kill().unwrap();
            helper.wait().unwrap();
            break std::fs::metadata(&part).unwrap().len();
        }
        if let Some(ended) = helper.try_wait().unwrap() {
            panic!("the helper ended by itself ({ended}) with {arrived} bytes on the disk");
        }
        assert!(
            started.elapsed() < Duration::from_secs(60),
            "the helper wrote nothing"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!((2048..65_536).contains(&killed_at), "{killed_at}");
    assert!(!folder.path().join(format!("store/blobs/{digest}")).exists());

    // The lock is free again, and the next fetch asks only for the rest.
    let dir = StateDir::new(folder.path());
    let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
    let store = Store::new(&dir, &lock);
    let stored = fetch(
        &store,
        &release,
        MODEL,
        &Via::network(&Loopback::to(server.port())),
        &options(),
    )
    .unwrap();
    assert!(stored.fetched);
    assert_eq!(
        std::fs::read(folder.path().join(&stored.path)).unwrap(),
        model()
    );
    assert_eq!(
        listing(&dir),
        [
            format!("store/blobs/{digest}"),
            format!("store/refs/{digest}.json")
        ]
    );

    let seen = server.seen();
    assert_eq!(
        seen.len(),
        2,
        "one request by the process that was killed, one after"
    );
    assert_eq!(
        (seen[0].range.as_deref(), seen[0].if_range.as_deref()),
        (None, None)
    );
    assert_eq!(
        seen[1].range.as_deref(),
        Some(format!("bytes={killed_at}-").as_str())
    );
    assert_eq!(seen[1].if_range.as_deref(), Some("\"m1\""));
}

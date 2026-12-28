// SPDX-License-Identifier: Apache-2.0
//! Releases a controller hands to Fire, made in the test's own folders (spec F19, D-F19-57,
//! D-F19-58): the built `fire` placed as an installer places it, the release document it came
//! with, and a newer release signed with a key the test makes. Nothing here is Fire's code: the
//! documents are the published types, and the payload is the published canonical form.

// The test's own folders: a file that cannot be written there is the test's failure, said at once.
#![allow(clippy::unwrap_used)]

use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{Machine, fire_program};

/// What a built `fire` says it is (`fire version --json`).
#[derive(Debug, Clone)]
pub struct Built {
    /// Its version.
    pub version: String,
    /// The commit it was built from.
    pub commit: String,
    /// The target it was built for.
    pub target: String,
}

/// `ETXTBSY`, on Linux and macOS: the program is open for writing somewhere.
#[cfg(unix)]
const TEXT_FILE_BUSY: i32 = 26;

/// What `program` says it is.
///
/// A program the test has just copied may be refused for a moment with "text file busy" on Linux
/// and macOS: another test of this process may have started a child between the copy's open and
/// its close, and that child holds the copy's handle until it runs its own program. That ends by
/// itself, so the run is tried again until it starts — the first run that starts proves no handle
/// is left, and every later run of the copy starts too.
pub fn built(program: &Path) -> Built {
    let run = || {
        std::process::Command::new(program)
            .args(["version", "--json"])
            .stdin(std::process::Stdio::null())
            .output()
    };
    let ran = run();
    #[cfg(unix)]
    let ran = again_while_busy(ran, &run);
    let output = ran.unwrap_or_else(|error| panic!("{} cannot be run: {error}", program.display()));
    let said: Value = serde_json::from_slice(&output.stdout).unwrap_or(Value::Null);
    let field = |name: &str| said[name].as_str().unwrap_or_default().to_owned();
    Built {
        version: field("version"),
        commit: field("commit"),
        target: field("target"),
    }
}

/// Runs `run` again while the program is refused as busy, for at most 30 seconds.
#[cfg(unix)]
fn again_while_busy(
    first: std::io::Result<std::process::Output>,
    run: &dyn Fn() -> std::io::Result<std::process::Output>,
) -> std::io::Result<std::process::Output> {
    let begun = std::time::Instant::now();
    let mut ran = first;
    while matches!(&ran, Err(error) if error.raw_os_error() == Some(TEXT_FILE_BUSY))
        && begun.elapsed() < std::time::Duration::from_secs(30)
    {
        std::thread::sleep(std::time::Duration::from_millis(20));
        ran = run();
    }
    ran
}

/// The SHA-256 of a file, hexadecimal.
pub fn sha256_file(path: &Path) -> String {
    let bytes = std::fs::read(path)
        .unwrap_or_else(|error| panic!("{} cannot be read: {error}", path.display()));
    hex(&Sha256::digest(&bytes))
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// A release document (`release.json`, the published `ReleaseManifest`) that lists `program`
/// as the `fire` of `built.target`, at `sequence` on `edge`, unsigned.
pub fn document(program: &Path, built: &Built, sequence: u64) -> Value {
    let (os, arch) = os_and_arch(&built.target);
    let document = json!({
        "schema_version": 1,
        "product": "ever-fire",
        "version": built.version,
        "channel": "edge",
        "sequence": sequence,
        "commit": built.commit,
        "built_at": "2026-11-18T10:00:00.000Z",
        "signed": false,
        "minimum_os": { "windows": "10.0.0", "macos": "10.0", "linux_glibc": "2.0" },
        "artifacts": [{
            "kind": "cli",
            "target": built.target,
            "os": os,
            "arch": arch,
            "file": program_file(&built.target),
            "bytes": std::fs::metadata(program).map_or(0, |meta| meta.len()),
            "sha256": sha256_file(program),
        }],
        "signatures": [],
    });
    // The document reads as the published type, or the test is wrong, not Fire.
    let typed: fire_types::ReleaseManifest = serde_json::from_value(document.clone())
        .unwrap_or_else(|error| panic!("the test wrote a release the schema refuses: {error}"));
    serde_json::to_value(typed).unwrap_or(document)
}

/// The file name of the `fire` of `target` in a release folder.
pub fn program_file(target: &str) -> String {
    if target.contains("windows") {
        format!("fire-{target}.exe")
    } else {
        format!("fire-{target}")
    }
}

fn os_and_arch(target: &str) -> (&'static str, &'static str) {
    let os = if target.contains("windows") {
        "windows"
    } else if target.contains("apple") {
        "macos"
    } else {
        "linux"
    };
    let arch = if target.starts_with("aarch64") {
        "aarch64"
    } else {
        "x86_64"
    };
    (os, arch)
}

/// Writes `release.json` and its payload, the canonical form a signature covers, into `dir`.
pub fn write(dir: &Path, document: &Value) -> PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let path = dir.join("release.json");
    std::fs::write(&path, serde_json::to_vec_pretty(document).unwrap()).unwrap();
    std::fs::write(dir.join("release.payload.json"), payload(document)).unwrap();
    path
}

/// The bytes a signature covers: the document without its signatures, canonical.
pub fn payload(document: &Value) -> Vec<u8> {
    fire_types::release::signed_bytes(document).unwrap()
}

/// An Ed25519 key the test makes, standing for a release key Fire is told to trust with
/// `--update-keys` (development trust, spec F17 D-F17-26).
pub struct TestKey {
    key: ed25519_dalek::SigningKey,
}

/// The fixed start of an Ed25519 `SubjectPublicKeyInfo`, before its 32 bytes.
const SPKI_PREFIX: [u8; 12] = [
    0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
];

impl TestKey {
    /// A key made from `seed`.
    pub fn new(seed: u8) -> Self {
        Self {
            key: ed25519_dalek::SigningKey::from_bytes(&[seed; 32]),
        }
    }

    /// Writes its public half as `dev-test.pub`, the PEM a key folder holds, into `dir`.
    pub fn write_public(&self, dir: &Path) {
        std::fs::create_dir_all(dir).unwrap();
        let mut der = SPKI_PREFIX.to_vec();
        der.extend_from_slice(&self.key.verifying_key().to_bytes());
        let pem = format!(
            "-----BEGIN PUBLIC KEY-----\n{}\n-----END PUBLIC KEY-----\n",
            base64::engine::general_purpose::STANDARD.encode(der)
        );
        std::fs::write(dir.join("dev-test.pub"), pem).unwrap();
    }

    /// Signs `document`: `signed` set, one signature over its payload.
    pub fn sign(&self, document: &mut Value) {
        use ed25519_dalek::Signer as _;
        document["signed"] = Value::Bool(true);
        let signature = self.key.sign(&payload(document));
        let public = self.key.verifying_key().to_bytes();
        document["signatures"] = json!([{
            "key_id": hex(&Sha256::digest(public))[..16],
            "algorithm": "ed25519",
            "value": base64::engine::general_purpose::STANDARD.encode(signature.to_bytes()),
        }]);
    }
}

/// The built `fire-launch.exe`: beside the `fire` the scenarios run, else in the folder the
/// test program runs from (`target/<profile>/`), which `cargo test --workspace` fills — the
/// launcher's own integration test makes cargo build it there.
fn launcher_program(fire: &Path) -> PathBuf {
    let beside = fire.with_file_name("fire-launch.exe");
    if beside.is_file() {
        return beside;
    }
    let profile = std::env::current_exe()
        .ok()
        .and_then(|test| test.parent().and_then(Path::parent).map(Path::to_path_buf))
        .unwrap_or_default()
        .join("fire-launch.exe");
    assert!(
        profile.is_file(),
        "the scenarios place fire-launch.exe beside fire on Windows, and neither {} nor {} is \
         there: run them through `cargo test --workspace`, or build it first (`cargo build -p \
         fire-launch`, with --release for a FIRE_BIN of a release build)",
        beside.display(),
        profile.display()
    );
    profile
}

/// The built `fire` placed as an installer places it, with the release it came with.
pub struct Placed {
    /// The folder the program is in.
    pub bin: PathBuf,
    /// The placed program.
    pub program: PathBuf,
    /// The `release.json` placed with it.
    pub release: PathBuf,
    /// What the program says it is.
    pub built: Built,
}

impl Placed {
    /// Copies the built `fire` into `<prefix>/bin/` and writes the release it came with at
    /// `sequence`, unsigned: `<prefix>/share/ever-fire/release.json`, or beside the program on
    /// Windows. On Windows the launcher is placed beside it too, as the installers place it: the
    /// service is registered through it (spec F17, D-F17-34, D-F17-68).
    pub fn new(prefix: &Path, sequence: u64) -> Self {
        Self::place(prefix, sequence, &fire_program())
    }

    /// Place the sibling build for system scenarios that require the machine's stand-in.
    pub fn for_standin(prefix: &Path, sequence: u64) -> Self {
        Self::place(prefix, sequence, &super::test_program())
    }

    fn place(prefix: &Path, sequence: u64, built_program: &Path) -> Self {
        let bin = prefix.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join(format!("fire{}", std::env::consts::EXE_SUFFIX));
        std::fs::copy(built_program, &program).unwrap();
        if cfg!(windows) {
            std::fs::copy(launcher_program(built_program), bin.join("fire-launch.exe")).unwrap();
        }
        let built = built(&program);
        let share = if cfg!(windows) {
            bin.clone()
        } else {
            prefix.join("share").join("ever-fire")
        };
        let release = write(&share, &document(&program, &built, sequence));
        Self {
            bin,
            program,
            release,
            built,
        }
    }

    /// A machine whose state root is `root`, run through the placed program.
    pub fn machine(&self, root: &Path) -> Machine {
        Machine {
            program: self.program.clone(),
            root: root.to_path_buf(),
            standin: None,
        }
    }

    /// A release folder at `sequence` holding the placed program as its `fire`, signed by
    /// `key`, as `fire update --from` reads it.
    pub fn release_folder(&self, dir: &Path, sequence: u64, key: &TestKey) -> PathBuf {
        release_folder(&self.program, dir, sequence, key)
    }
}

/// A release folder at `sequence` holding `program` as its `fire`, signed by `key`, as `fire
/// update --from` reads it (D-F19-57).
pub fn release_folder(program: &Path, dir: &Path, sequence: u64, key: &TestKey) -> PathBuf {
    let built = built(program);
    std::fs::create_dir_all(dir).unwrap();
    std::fs::copy(program, dir.join(program_file(&built.target))).unwrap();
    let mut document = document(program, &built, sequence);
    key.sign(&mut document);
    write(dir, &document);
    dir.to_path_buf()
}

/// The install manifest beside a placed program (spec F17, D-F17-29).
pub fn manifest_of(placed: &Placed) -> Value {
    let path = if cfg!(windows) {
        placed.bin.join("install.json")
    } else {
        placed
            .bin
            .parent()
            .unwrap()
            .join("share")
            .join("ever-fire")
            .join("install.json")
    };
    serde_json::from_slice(&std::fs::read(&path).unwrap_or_default()).unwrap_or(Value::Null)
}

/// The last line of the state root's update history.
pub fn last_history(machine: &Machine) -> Value {
    std::fs::read_to_string(machine.root().join("update").join("history.jsonl"))
        .unwrap_or_default()
        .lines()
        .last()
        .and_then(|line| serde_json::from_str(line).ok())
        .unwrap_or(Value::Null)
}

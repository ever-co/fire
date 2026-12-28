// SPDX-License-Identifier: Apache-2.0
//! What the tests of the launcher share: a state root holding an unpacked stand-in engine with
//! its manifest, and a listener through which a test sees a process live and end.
//!
//! **How a test knows a process is gone.** Each stand-in process is told to connect to a
//! listener of the test on the loopback address and to keep the connection open. The system
//! closes the connection when the process ends, however it ends. So a test watches handles it
//! created itself, and never looks a process up by name or by id.

// Shared by several test programs: each uses a part of it, and none exports it.
#![allow(
    dead_code,
    unreachable_pub,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::unused_self
)]

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fire_engines::{
    Capture, Child, Confine, LaunchSpec, Limits, VerifiedProgram, VerifyError, launch,
};
use fire_state::{Redactor, RedactorConfig, RelPath, StateDir, StateLock};
use fire_types::action::{UnpackManifest, UnpackedFile};
use fire_types::ids::KbRef;
use sha2::{Digest, Sha256};

/// The home folder the fixture's redactor knows: a made-up one, so that no test depends on,
/// or prints, the real one.
pub const HOME: &str = if cfg!(windows) {
    r"C:\Users\someone"
} else {
    "/home/someone"
};

/// How long a test waits for something that should happen at once.
pub const SOON: Duration = Duration::from_secs(20);

pub fn sha256_hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut hex = String::new();
    for byte in &Sha256::digest(bytes) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// A state root with the stand-in engine unpacked in it.
pub struct Fixture {
    pub dir: StateDir,
    pub lock: StateLock,
    /// The unpacked folder, relative to the state root.
    pub folder: RelPath,
    /// The account of the unpacked folder.
    pub manifest: UnpackManifest,
    /// The stand-in engine's program, relative to the unpacked folder.
    pub program: String,
}

impl Fixture {
    /// A fixture in a folder of its own, removed when the returned guard is dropped.
    pub fn new() -> (tempfile::TempDir, Self) {
        let root = tempfile::tempdir().unwrap();
        let fixture = Self::at(root.path());
        (root, fixture)
    }

    /// A fixture in `root`, which exists and is empty.
    pub fn at(root: &Path) -> Self {
        let lock = StateLock::acquire(root, "test", "0.0.0").unwrap();
        let redactor = Redactor::new(RedactorConfig {
            home: Some(HOME.to_owned()),
            ignore_case_paths: cfg!(windows),
            ..RedactorConfig::default()
        });
        let dir = StateDir::with_redactor(root, redactor);
        let folder = RelPath::new("engines/standin").unwrap();
        let program = format!("bin/standin{}", std::env::consts::EXE_SUFFIX);
        dir.ensure_dir(&lock, &folder.join("bin").unwrap()).unwrap();
        std::fs::copy(
            fire_standin_engine::binary(),
            dir.path(&folder.join(&program).unwrap()),
        )
        .unwrap();
        std::fs::write(
            dir.path(&folder.join("notes.txt").unwrap()),
            "a second file of the artifact\n",
        )
        .unwrap();
        let mut fixture = Self {
            dir,
            lock,
            folder,
            manifest: UnpackManifest::of_one(
                KbRef::from("artifact.standin"),
                sha256_hex(b"the archive").parse().unwrap(),
                Vec::new(),
            ),
            program,
        };
        fixture.manifest.files = vec![
            fixture.entry(&fixture.program, true),
            fixture.entry("notes.txt", false),
        ];
        fixture
    }

    /// The manifest's line for a file as it is on disk now.
    pub fn entry(&self, file: &str, executable: bool) -> UnpackedFile {
        let bytes = std::fs::read(self.unpacked(file)).unwrap();
        UnpackedFile {
            path: file.to_owned(),
            bytes: bytes.len() as u64,
            sha256: sha256_hex(&bytes).parse().unwrap(),
            executable,
        }
    }

    /// The full path of a file of the unpacked folder.
    pub fn unpacked(&self, file: &str) -> PathBuf {
        self.dir.path(&self.folder.join(file).unwrap())
    }

    /// The full path of something under the state root.
    pub fn path(&self, rel: &str) -> PathBuf {
        self.dir.path(&RelPath::new(rel).unwrap())
    }

    pub fn verify(&self) -> Result<VerifiedProgram, VerifyError> {
        VerifiedProgram::verify(&self.dir, &self.folder, &self.manifest, &self.program)
    }

    /// How the stand-in engine is started for the test called `name`: in a folder of its own.
    pub fn spec(&self, name: &str, args: &[&str]) -> LaunchSpec {
        LaunchSpec {
            args: args.iter().map(|argument| (*argument).to_owned()).collect(),
            env: BTreeMap::new(),
            interpreter: BTreeMap::new(),
            folder: RelPath::new(&format!("runs/{name}")).unwrap(),
            log: RelPath::new(&format!("runs/{name}/logs/output.log")).unwrap(),
            capture: Capture::Bounded {
                keep_bytes: 1 << 20,
            },
            confine: Confine::Nothing,
            run_as: None,
        }
    }

    pub fn launch(&self, spec: &LaunchSpec) -> Child {
        launch(
            &self.dir,
            &self.lock,
            self.verify().unwrap(),
            spec,
            &Limits::default(),
        )
        .unwrap()
    }

    /// The captured output of the test called `name`.
    pub fn log(&self, name: &str) -> String {
        std::fs::read_to_string(self.path(&format!("runs/{name}/logs/output.log"))).unwrap()
    }
}

/// A listener of the test, on the loopback address, that stand-in processes connect to.
pub struct Watch {
    listener: TcpListener,
}

impl Watch {
    pub fn new() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        listener.set_nonblocking(true).unwrap();
        Self { listener }
    }

    /// The address a stand-in process is told to hold.
    pub fn address(&self) -> String {
        self.listener.local_addr().unwrap().to_string()
    }

    /// Waits for one process to connect, whoever it says it is. For a process that may
    /// have ended already: what it wrote is lost with it, and the connection is still the
    /// thing to watch.
    pub fn accept_any(&self) -> TcpStream {
        let deadline = Instant::now() + SOON;
        loop {
            if let Ok((stream, _)) = self.listener.accept() {
                stream.set_nonblocking(false).unwrap();
                return stream;
            }
            assert!(Instant::now() < deadline, "no process connected");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Waits for the process `pid` to connect, and answers its connection. Whoever else
    /// connects first is let go: a start is made again on another port when the first was taken
    /// in between, and the engine of that first attempt held this address too, for a moment.
    /// The first to connect is therefore not always the engine that is running.
    pub fn accept_process(&self, pid: u32) -> TcpStream {
        let deadline = Instant::now() + SOON;
        loop {
            if let Ok((stream, _)) = self.listener.accept() {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(SOON)).unwrap();
                let mut line = String::new();
                // One that ended before it said who it was is not the one waited for.
                let said = BufReader::new(&stream).read_line(&mut line).is_ok();
                let stated = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|id| id.parse().ok());
                if said && stated == Some(pid) {
                    return stream;
                }
            } else {
                assert!(
                    Instant::now() < deadline,
                    "the process {pid} did not connect"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
    }

    /// Waits for `count` processes to connect and say who they are. The role each one states
    /// — `engine`, or `child` for one the engine started — is the key.
    pub fn accept(&self, count: usize) -> BTreeMap<String, TcpStream> {
        let deadline = Instant::now() + SOON;
        let mut held = BTreeMap::new();
        while held.len() < count {
            if let Ok((stream, _)) = self.listener.accept() {
                stream.set_nonblocking(false).unwrap();
                stream.set_read_timeout(Some(SOON)).unwrap();
                let mut line = String::new();
                BufReader::new(&stream).read_line(&mut line).unwrap();
                let role = line.split_whitespace().next().unwrap().to_owned();
                held.insert(role, stream);
            } else {
                assert!(
                    Instant::now() < deadline,
                    "only {} of {count} processes connected",
                    held.len()
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        held
    }
}

/// Whether the process holding the other end of `stream` is gone within `within`.
pub fn gone(stream: &TcpStream, within: Duration) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_millis(20)))
        .unwrap();
    let deadline = Instant::now() + within;
    let mut buffer = [0_u8; 16];
    let mut stream = stream;
    loop {
        match stream.read(&mut buffer) {
            // The end of the stream, or a reset: the system closed the other end.
            Ok(0) => return true,
            Ok(_) => {}
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => return true,
        }
        if Instant::now() >= deadline {
            return false;
        }
    }
}

/// What the process holding the other end of `stream` answers to `line`, written to it now.
/// `None`: it did not answer — it is gone, or it does not run.
fn asked_of(stream: &TcpStream, line: &str) -> Option<String> {
    let mut stream = stream;
    stream.set_read_timeout(Some(SOON)).ok()?;
    writeln!(stream, "{line}").ok()?;
    let mut answer = Vec::new();
    let mut byte = [0_u8; 1];
    loop {
        match stream.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) => answer.push(byte[0]),
            _ => return None,
        }
    }
    String::from_utf8(answer).ok()
}

/// Whether the process holding the other end of `stream` is there and runs: it answers a line
/// written to it now. Something that happens — where "still there after a while" is a length of
/// time in which nothing did, and says nothing of a process that was slow to end.
pub fn answers(stream: &TcpStream) -> bool {
    asked_of(stream, "there").as_deref() == Some("there")
}

/// Whether the process holding the other end of `stream` says it was asked to end and
/// swallowed the asking: asked until it says so, since an asking arrives when the system
/// delivers it. `false`: it never said so, or it is gone.
pub fn swallowed_an_asking(stream: &TcpStream) -> bool {
    let deadline = Instant::now() + SOON;
    loop {
        let Some(said) = asked_of(stream, fire_standin_engine::ASKED) else {
            return false;
        };
        let swallowed = said
            .strip_prefix(fire_standin_engine::ASKED)
            .and_then(|count| count.trim().parse::<u32>().ok());
        if swallowed.is_some_and(|count| count > 0) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

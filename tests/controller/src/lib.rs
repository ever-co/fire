// SPDX-License-Identifier: Apache-2.0
//! The fake controller (spec F19, D-F19-30): a program that manages Fire the way any controller
//! would — through the command line and the local API, and nothing else — so that every
//! managed-mode setting is proven without a real controller.
//!
//! It runs the built `fire` against a state root of its own, writes attachment requests as a
//! controller's agent writes them, keeps the controller token in the file it named, and reads the
//! answers through the published types. It never links a crate of Fire's but `fire-types`.
//!
//! Where the built program is: `FIRE_BIN` when set, otherwise `fire` beside the folder the test
//! program runs from (`target/<profile>/`), which `cargo test --workspace` builds before any test
//! runs. System tests using the stand-in always take that sibling build (D-F17-73).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use serde_json::Value;
use sha2::{Digest, Sha256};

/// The built `fire`.
pub fn fire_program() -> PathBuf {
    if let Some(given) = std::env::var_os("FIRE_BIN") {
        return PathBuf::from(given);
    }
    test_program()
}

/// The test build beside the controller. A supplied release cannot host a stand-in.
fn test_program() -> PathBuf {
    let name = format!("fire{}", std::env::consts::EXE_SUFFIX);
    let test = std::env::current_exe().unwrap_or_default();
    // target/<profile>/deps/<test> → target/<profile>/fire
    let beside = test
        .parent()
        .and_then(Path::parent)
        .map(|profile| profile.join(&name))
        .unwrap_or_default();
    assert!(
        beside.is_file(),
        "the fake controller runs the built `fire`, and {} is not there: run it through `cargo \
         test --workspace`, or build `fire-cli` and `fire-launch` first",
        beside.display()
    );
    beside
}

/// One state root the fake controller manages, and the `fire` it runs there.
pub struct Machine {
    program: PathBuf,
    root: PathBuf,
    /// The machine's stand-in (spec F17, D-F17-73), when the scenario runs at system scope:
    /// every `fire` it runs is told the folder through `FIRE_TEST_MACHINE`.
    standin: Option<PathBuf>,
}

/// What one `fire` command did.
pub struct Ran {
    /// Its exit code.
    pub code: i32,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl Ran {
    fn of(output: &Output) -> Self {
        Self {
            code: output.status.code().unwrap_or(-1),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        }
    }

    /// The one JSON document a `--json` command printed.
    pub fn json(&self) -> Value {
        serde_json::from_str(self.stdout.trim_end()).unwrap_or(Value::Null)
    }

    /// Everything it printed.
    pub fn printed(&self) -> String {
        format!("{}{}", self.stdout, self.stderr)
    }
}

impl Machine {
    /// A machine whose state root is `root`, made by `fire state init` at user scope.
    pub fn init(root: &Path) -> Self {
        let machine = Self {
            program: fire_program(),
            root: root.to_path_buf(),
            standin: None,
        };
        let ran = machine.fire(&["state", "init"]);
        assert_eq!(ran.code, 0, "fire state init: {}", ran.printed());
        machine
    }

    /// A machine whose state root is `root`, run through `program` — an installed `fire`, not
    /// the built one: what the Linux exit demo's phases run as root (spec F19, D-F19-60).
    pub fn at(program: &Path, root: &Path) -> Self {
        Self {
            program: program.to_path_buf(),
            root: root.to_path_buf(),
            standin: None,
        }
    }

    /// The state root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The same machine with its machine-wide acts sent to the stand-in kept in `folder`
    /// (spec F17, D-F17-73): what lets a scenario run at system scope on any machine.
    #[must_use]
    pub fn with_standin(mut self, folder: &Path) -> Self {
        self.standin = Some(folder.to_path_buf());
        self
    }

    /// Every act the machine's stand-in recorded, in order.
    pub fn acts(&self) -> Vec<Value> {
        self.standin
            .as_ref()
            .and_then(|folder| std::fs::read_to_string(folder.join("acts.jsonl")).ok())
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The command for `fire <args>`, with nothing on standard input, no variable that could
    /// point at another root, and the stand-in when there is one.
    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command
            .env_remove("FIRE_STATE_DIR")
            .env_remove("FIRE_SCOPE")
            .env_remove("FIRE_TEST_MACHINE")
            .stdin(Stdio::null());
        if let Some(folder) = &self.standin {
            // A release or older binary ignores the variable. Require it to understand
            // the guard as well, so it stops at argument parsing before dispatch (D-F17-73).
            command
                .arg("--require-test-machine")
                .env("FIRE_TEST_MACHINE", folder);
        }
        command
    }

    /// Runs `fire <args> --state-dir <root>` with nothing on standard input and with no variable
    /// that could point at another root.
    pub fn fire(&self, args: &[&str]) -> Ran {
        if let Some(folder) = &self.standin {
            return self.fire_into_files(folder, args);
        }
        let output = self
            .command()
            .args(args)
            .arg("--state-dir")
            .arg(&self.root)
            .output()
            .unwrap_or_else(|error| panic!("{} cannot be run: {error}", self.program.display()));
        Ran::of(&output)
    }

    /// `fire <args>` with its output written to files of the stand-in's folder, not pipes: a
    /// server the stand-in starts inherits the handles of the command that started it on
    /// Windows, and a read of a pipe to its end would then wait for that server.
    fn fire_into_files(&self, folder: &Path, args: &[&str]) -> Ran {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let number = NEXT.fetch_add(1, Ordering::SeqCst);
        let outputs = folder.join("outputs");
        let file = |path: &Path| {
            std::fs::create_dir_all(&outputs)
                .and_then(|()| std::fs::File::create(path))
                .unwrap_or_else(|error| panic!("{} cannot be made: {error}", path.display()))
        };
        let out = outputs.join(format!("{number}.out"));
        let err = outputs.join(format!("{number}.err"));
        let status = self
            .command()
            .args(args)
            .arg("--state-dir")
            .arg(&self.root)
            .stdout(file(&out))
            .stderr(file(&err))
            .status()
            .unwrap_or_else(|error| panic!("{} cannot be run: {error}", self.program.display()));
        let read = |path: &Path| {
            String::from_utf8_lossy(&std::fs::read(path).unwrap_or_default()).into_owned()
        };
        Ran {
            code: status.code().unwrap_or(-1),
            stdout: read(&out),
            stderr: read(&err),
        }
    }

    /// Whether any file under the state root holds `text`.
    pub fn holds(&self, text: &str) -> bool {
        held_under(&self.root, text)
    }
}

#[test]
fn only_a_standin_command_requires_the_test_machine() {
    let machine = Machine::at(Path::new("program"), Path::new("root"));
    let requires_standin = |machine: &Machine| {
        machine.command().get_args().next() == Some(std::ffi::OsStr::new("--require-test-machine"))
    };
    assert!(!requires_standin(&machine));
    assert!(requires_standin(&machine.with_standin(Path::new("test"))));
}

/// Whether any file under `folder` holds `text`.
pub fn held_under(folder: &Path, text: &str) -> bool {
    std::fs::read_dir(folder).is_ok_and(|entries| {
        entries.filter_map(Result::ok).any(|entry| {
            let path = entry.path();
            if path.is_dir() {
                held_under(&path, text)
            } else {
                std::fs::read(&path)
                    .is_ok_and(|bytes| String::from_utf8_lossy(&bytes).contains(text))
            }
        })
    })
}

/// The SHA-256 of a token, hexadecimal: what the attachment keeps of it.
pub fn digest(token: &str) -> String {
    Sha256::digest(token.as_bytes())
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        })
}

/// The attachment request a controller's agent writes (D-F19-20): the published type, so that
/// the fake controller writes what the schema says and nothing Fire's code adds.
pub fn request(name: &str, policy: &Value) -> Value {
    let request = serde_json::json!({
        "controller": { "name": name },
        "labels": { "site": "lab-1", "pool": "fake" },
        "policy": policy,
    });
    // The document reads as the published type, or the scenario is wrong, not Fire.
    let typed: fire_types::AttachmentRequest = serde_json::from_value(request.clone())
        .unwrap_or_else(|error| {
            panic!("the fake controller wrote a request the schema refuses: {error}")
        });
    serde_json::to_value(typed).unwrap_or(request)
}

/// A `fire serve` the fake controller started, stopped when dropped — or one it did not start
/// (a service's), which it only talks to.
pub struct Serving {
    child: Option<std::process::Child>,
    /// The loopback port it serves the local API on.
    pub port: u16,
}

impl Machine {
    /// Starts `fire serve --port 0 --json` and reads the port from its first line.
    pub fn serve(&self) -> Serving {
        self.serve_with(&[])
    }

    /// `fire serve --port 0 --json` with `more` — `--scope system`, for one — as a service would
    /// start it, and the port from its first line.
    pub fn serve_with(&self, more: &[&str]) -> Serving {
        use std::io::BufRead;
        let mut child = self
            .command()
            .args(["serve", "--port", "0", "--json"])
            .args(more)
            .arg("--state-dir")
            .arg(&self.root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap_or_else(|error| panic!("fire serve cannot be started: {error}"));
        let mut first = String::new();
        if let Some(out) = child.stdout.as_mut() {
            let _ = std::io::BufReader::new(out).read_line(&mut first);
        }
        let line: Value = serde_json::from_str(&first).unwrap_or(Value::Null);
        let port = line["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .unwrap_or_else(|| {
                let _ = child.kill();
                panic!("`fire serve --json` printed no port: {first:?}")
            });
        Serving {
            child: Some(child),
            port,
        }
    }

    /// The admin token of the state root: what the controller's agent holds in system scope.
    pub fn admin_token(&self) -> String {
        std::fs::read_to_string(self.root.join("admin.token"))
            .unwrap_or_default()
            .trim()
            .to_owned()
    }
}

impl Serving {
    /// The server that answers on `port`, which the fake controller did not start: a service's.
    pub const fn at(port: u16) -> Self {
        Self { child: None, port }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// One answer of the local API: the status and the body.
pub struct Answer {
    /// The HTTP status.
    pub status: u16,
    /// The body as text.
    pub body: String,
}

impl Answer {
    /// The body as JSON, or `null`.
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

/// One request of the fake controller's own HTTP/1.1 client, over `std::net` only: the API as a
/// stranger's client sees it.
pub struct Ask<'a> {
    /// `GET` or `POST`.
    pub method: &'a str,
    /// The path.
    pub path: &'a str,
    /// The bearer token, if any.
    pub token: Option<&'a str>,
    /// A JSON body, if any.
    pub body: Option<&'a Value>,
    /// An `Idempotency-Key`, if any.
    pub key: Option<&'a str>,
    /// More headers.
    pub headers: &'a [(&'a str, &'a str)],
}

/// The bytes of one request, with `host` in its `Host` header.
fn request_bytes(ask: &Ask<'_>, host: &str) -> Vec<u8> {
    let body = ask.body.map(Value::to_string).unwrap_or_default();
    let mut head = format!("{} {} HTTP/1.1\r\nHost: {host}\r\n", ask.method, ask.path);
    if let Some(token) = ask.token {
        let _ = write!(head, "Authorization: Bearer {token}\r\n");
    }
    if let Some(key) = ask.key {
        let _ = write!(head, "Idempotency-Key: {key}\r\n");
    }
    for (name, value) in ask.headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    if ask.method == "POST" {
        if ask.body.is_some() {
            head.push_str("Content-Type: application/json\r\n");
        }
        let _ = write!(head, "Content-Length: {}\r\n", body.len());
    }
    head.push_str("Connection: close\r\n\r\n");
    let mut bytes = head.into_bytes();
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

/// The answer in what a connection carried back.
fn answer_of(bytes: &[u8]) -> Answer {
    let text = String::from_utf8_lossy(bytes);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    let status = head
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    Answer {
        status,
        body: body.to_owned(),
    }
}

impl Serving {
    /// Sends one request and reads the answer to its end.
    pub fn ask(&self, ask: &Ask<'_>) -> Answer {
        use std::io::Read as _;
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", self.port))
            .unwrap_or_else(|error| panic!("the server does not answer: {error}"));
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(60)));
        let host = format!("127.0.0.1:{}", self.port);
        let _ = std::io::Write::write_all(&mut stream, &request_bytes(ask, &host));
        let mut bytes = Vec::new();
        let _ = stream.read_to_end(&mut bytes);
        answer_of(&bytes)
    }

    /// `GET path` with `token`.
    pub fn get(&self, path: &str, token: &str) -> Answer {
        self.ask(&Ask {
            method: "GET",
            path,
            token: Some(token),
            body: None,
            key: None,
            headers: &[],
        })
    }

    /// `POST path` with `token`, a body and a key when given.
    pub fn post(&self, path: &str, token: &str, body: Option<&Value>, key: Option<&str>) -> Answer {
        self.ask(&Ask {
            method: "POST",
            path,
            token: Some(token),
            body,
            key,
            headers: &[],
        })
    }
}

pub mod pin;
pub mod release;

/// One request over an attached machine's extra listener (D-F19-22, D-F19-23): TLS with exactly
/// the pinned key, in the protocol versions given, then HTTP/1.1 with `host` in `Host`. `Err`:
/// the connection or the handshake failed — a pin that is not the listener's, a version it does
/// not speak, or no listener there.
pub fn ask_tls(
    address: std::net::SocketAddr,
    host: &str,
    pin: &str,
    versions: &[&'static rustls::SupportedProtocolVersion],
    ask: &Ask<'_>,
) -> Result<Answer, String> {
    use std::io::{Read as _, Write as _};
    use std::sync::Arc;

    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let mut config = rustls::ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(versions)
        .map_err(|error| error.to_string())?
        .dangerous()
        .with_custom_certificate_verifier(Arc::new(pin::Pinned::new(pin)))
        .with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    let name = rustls::pki_types::ServerName::IpAddress(address.ip().into());
    let connection =
        rustls::ClientConnection::new(Arc::new(config), name).map_err(|error| error.to_string())?;
    let socket = std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(10))
        .map_err(|error| error.to_string())?;
    let _ = socket.set_read_timeout(Some(std::time::Duration::from_secs(60)));
    let mut tls = rustls::StreamOwned::new(connection, socket);
    tls.write_all(&request_bytes(ask, host))
        .map_err(|error| error.to_string())?;
    let mut bytes = Vec::new();
    match tls.read_to_end(&mut bytes) {
        Ok(_) => {}
        // A peer that closes without TLS's own end leaves what it sent readable.
        Err(error) if error.kind() == std::io::ErrorKind::UnexpectedEof && !bytes.is_empty() => {}
        Err(error) => return Err(error.to_string()),
    }
    Ok(answer_of(&bytes))
}

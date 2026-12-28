// SPDX-License-Identifier: Apache-2.0
//! `fire open` and `fire serve --open`, through the built binary (spec F15, A-F15-21; spec F12,
//! A-F12-32 and A-F12-41).
//!
//! No browser is started: a debug build hands the address to the file `FIRE_TEST_OPENER` names
//! (D-F12-76). A squatter is a listener of this test's own on the port the settings name; it
//! records every request it is sent, and answers `/health` without the proof, with a wrong one,
//! or with the real server's proof for another port (a relay).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::Value;

fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .env_remove("FIRE_TEST_OPENER")
        .stdin(Stdio::null());
    command
}

fn run(command: &mut Command, args: &[&str], root: &Path) -> Output {
    command
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

fn json(output: &Output) -> Value {
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    serde_json::from_str(text.lines().next().unwrap_or_default())
        .unwrap_or_else(|error| panic!("not JSON ({error}): {text:?}"))
}

/// A free port of the loopback address, for the settings to name.
fn free_port() -> u16 {
    TcpListener::bind(("127.0.0.1", 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A state root `fire state init` made, whose settings name `port`.
struct Root {
    _temp: tempfile::TempDir,
    path: PathBuf,
    port: u16,
}

impl Root {
    fn new(port: u16) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state");
        assert_eq!(code(&run(&mut fire(), &["state", "init"], &path)), 0);
        let file = path.join("config.json");
        let mut config: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        config["listen"] = Value::String(format!("127.0.0.1:{port}"));
        std::fs::write(&file, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        Self {
            _temp: temp,
            path,
            port,
        }
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.path.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// Points the settings at another free port.
    fn move_to_a_free_port(&mut self) {
        let port = free_port();
        let file = self.path.join("config.json");
        let mut config: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        config["listen"] = Value::String(format!("127.0.0.1:{port}"));
        std::fs::write(&file, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
        self.port = port;
    }
}

/// A running `fire serve` on the settings' port.
struct Serving(Child);

impl Serving {
    /// `fire serve` of `root`, on its settings' port. That port was free when it was chosen, and
    /// on a busy machine another program can take it before the server binds it: the server then
    /// says so (`ADDRESS_IN_USE`) and exits, and the settings are moved to another free port. The
    /// event is the server's own answer, never a length of time.
    fn on(root: &mut Root, extra: &[&str], opener: Option<&Path>) -> Self {
        for _ in 0..5 {
            match Self::try_start(&root.path, extra, opener) {
                Ok(serving) => return serving,
                Err(first) if first.contains("ADDRESS_IN_USE") => root.move_to_a_free_port(),
                Err(first) => panic!("{first:?}"),
            }
        }
        panic!("five free ports were each taken before the server could bind them");
    }

    fn start(root: &Path, extra: &[&str], opener: Option<&Path>) -> Self {
        Self::try_start(root, extra, opener).unwrap_or_else(|first| panic!("{first:?}"))
    }

    /// The server once it says it listens; otherwise, once it has ended, the line it said.
    fn try_start(root: &Path, extra: &[&str], opener: Option<&Path>) -> Result<Self, String> {
        let mut command = fire();
        if let Some(file) = opener {
            command.env("FIRE_TEST_OPENER", file);
        }
        let mut child = command
            .args(["serve", "--json"])
            .args(extra)
            .arg("--state-dir")
            .arg(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        if first.contains("\"listening\":true") {
            Ok(Self(child))
        } else {
            let _ = child.wait();
            Err(first)
        }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// One request with a bearer token; the status.
fn post(port: u16, path: &str, token: &str) -> u16 {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\n\r\n"
    )
    .unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    text.split_whitespace().nth(1).unwrap().parse().unwrap()
}

/// The launch token in an address's fragment.
fn launch_of(address: &str) -> String {
    address.split_once("#launch=").unwrap().1.to_owned()
}

/// A program on the port that is not this root's server.
struct Squatter {
    port: u16,
    seen: Arc<Mutex<Vec<String>>>,
}

#[derive(Clone, Copy)]
enum Lie {
    /// `/health` with no proof.
    Silent,
    /// A proof of 64 hexadecimal characters that is not the proof.
    Wrong,
    /// The real server's proof for the challenge, made for another port: a relay.
    Relayed,
}

impl Squatter {
    fn start(lie: Lie, admin: String) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let record = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut raw = Vec::new();
                let mut buffer = [0_u8; 4096];
                while !raw.windows(4).any(|window| window == b"\r\n\r\n") {
                    match stream.read(&mut buffer) {
                        Ok(0) | Err(_) => break,
                        Ok(read) => raw.extend_from_slice(&buffer[..read]),
                    }
                }
                let text = String::from_utf8_lossy(&raw).into_owned();
                let challenge = text
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        name.eq_ignore_ascii_case("fire-challenge")
                            .then(|| value.trim().to_owned())
                    })
                    .unwrap_or_default();
                record.lock().unwrap().push(text);
                let proof = match lie {
                    Lie::Silent => None,
                    Lie::Wrong => Some("ab".repeat(32)),
                    Lie::Relayed => Some(fire_server::identity::proof(
                        &admin,
                        port.wrapping_add(1),
                        &challenge,
                    )),
                };
                let head =
                    proof.map_or_else(String::new, |proof| format!("Fire-Proof: {proof}\r\n"));
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\n{head}Content-Length: 0\r\nConnection: close\r\n\r\n"
                );
            }
        });
        Self { port, seen }
    }
}

/// A-F12-41, A-F15-21: a program on the port that cannot prove it holds this root's admin token
/// is never sent it, and `fire open` exits 40 `NOT_THIS_ROOTS_SERVER`.
#[test]
fn a_squatter_on_the_port_is_never_sent_the_admin_token() {
    for lie in [Lie::Silent, Lie::Wrong, Lie::Relayed] {
        let placeholder = Root::new(free_port());
        let squatter = Squatter::start(lie, placeholder.token());
        // The root whose settings name the squatter's port, with the token the squatter knows
        // nothing of — but for the relay, which is handed the real server's proof for another port.
        let file = placeholder.path.join("config.json");
        let mut config: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
        config["listen"] = Value::String(format!("127.0.0.1:{}", squatter.port));
        std::fs::write(&file, serde_json::to_vec_pretty(&config).unwrap()).unwrap();

        let output = run(
            &mut fire(),
            &["open", "--no-browser", "--json"],
            &placeholder.path,
        );
        assert_eq!(code(&output), 40);
        let document = json(&output);
        assert_eq!(document["error"]["code"], "server_unreachable");
        assert_eq!(document["error"]["reason"], "NOT_THIS_ROOTS_SERVER");
        let seen = squatter.seen.lock().unwrap().clone();
        assert_eq!(seen.len(), 1, "{seen:?}");
        for request in &seen {
            assert!(request.starts_with("GET /health "), "{request}");
            assert!(!request.to_ascii_lowercase().contains("authorization"));
            assert!(!request.contains(&placeholder.token()));
            assert!(!request.contains("launch-tokens"));
        }
        assert!(!String::from_utf8_lossy(&output.stdout).contains(&placeholder.token()));
    }
}

/// A-F15-21: nothing on the port is exit 40 `SERVER_NOT_ANSWERING`; no root is exit 3.
#[test]
fn no_server_is_40_and_no_root_is_3() {
    let root = Root::new(free_port());
    let output = run(&mut fire(), &["open", "--json"], &root.path);
    assert_eq!(code(&output), 40);
    assert_eq!(json(&output)["error"]["reason"], "SERVER_NOT_ANSWERING");

    let missing = tempfile::tempdir().unwrap();
    let output = run(&mut fire(), &["open"], &missing.path().join("none"));
    assert_eq!(code(&output), 3);
}

/// A-F12-32, A-F15-21: against this root's server, `fire open` hands the opener one address whose
/// token opens exactly one session; `--no-browser` prints it; with no opener it is printed once.
#[test]
fn fire_open_hands_one_launch_address_to_the_opener() {
    let mut root = Root::new(free_port());
    let _serving = Serving::on(&mut root, &[], None);
    let opened = tempfile::tempdir().unwrap();
    let file = opened.path().join("opened");

    let output = run(
        fire().env("FIRE_TEST_OPENER", &file),
        &["open", "--json"],
        &root.path,
    );
    assert_eq!(code(&output), 0, "{output:?}");
    let document = json(&output);
    assert_eq!(document["opened"], true);
    assert!(document.get("address").is_none());
    assert!(!String::from_utf8_lossy(&output.stdout).contains("#launch="));
    let addresses = std::fs::read_to_string(&file).unwrap();
    let lines: Vec<&str> = addresses.lines().collect();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].starts_with(&format!("http://127.0.0.1:{}/#launch=", root.port)));
    let launch = launch_of(lines[0]);
    assert_eq!(post(root.port, "/fire/v1/sessions", &launch), 201);
    assert_eq!(post(root.port, "/fire/v1/sessions", &launch), 401);

    let output = run(&mut fire(), &["open", "--no-browser", "--json"], &root.path);
    assert_eq!(code(&output), 0);
    let document = json(&output);
    let address = document["address"].as_str().unwrap();
    assert_eq!(document["expires_in_s"], 60);
    assert_eq!(
        post(root.port, "/fire/v1/sessions", &launch_of(address)),
        201
    );

    let output = run(
        fire().env("FIRE_TEST_OPENER", "fail"),
        &["open"],
        &root.path,
    );
    assert_eq!(code(&output), 0);
    let text = String::from_utf8(output.stdout).unwrap();
    assert_eq!(text.matches("#launch=").count(), 1, "{text}");
    assert!(text.contains("works"));
}

/// One request with a bearer token and no body: the status and the body.
fn ask(method: &str, port: u16, path: &str, token: &str) -> (u16, String) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let status = text.split_whitespace().nth(1).unwrap().parse().unwrap();
    let body = text
        .split_once("\r\n\r\n")
        .map_or("", |(_, body)| body)
        .to_owned();
    (status, body)
}

/// Spec F15 `AR-F15-F16-1`, spec F12 `AR-F12-F16-1` and `AR-F12-F16-2` (spec F16, D-F16-5,
/// D-F16-19): `fire open --no-browser --json` names the server it minted on, the status names
/// the same one, a page's session cannot end it, and the admin token's holder ends it in order:
/// the process exits by itself.
#[test]
fn fire_open_names_its_server_and_the_admin_token_ends_it() {
    let mut root = Root::new(free_port());
    let mut serving = Serving::on(&mut root, &[], None);
    let output = run(&mut fire(), &["open", "--no-browser", "--json"], &root.path);
    assert_eq!(code(&output), 0, "{output:?}");
    let document = json(&output);
    let id = document["server_id"].as_str().unwrap().to_owned();
    assert!(id.starts_with("srv_"), "{id}");
    let admin = root.token();
    let (status, body) = ask("GET", root.port, "/fire/v1/status", &admin);
    assert_eq!(status, 200);
    let status: Value = serde_json::from_str(&body).unwrap();
    assert_eq!(status["server_id"], id.as_str());

    let launch = launch_of(document["address"].as_str().unwrap());
    let (opened, body) = ask("POST", root.port, "/fire/v1/sessions", &launch);
    assert_eq!(opened, 201);
    let session: Value = serde_json::from_str(&body).unwrap();
    let opened = session["session_token"].as_str().unwrap().to_owned();
    assert_eq!(post(root.port, "/fire/v1/shutdown", &opened), 401);
    assert_eq!(post(root.port, "/fire/v1/shutdown", &admin), 202);
    // The process ends by itself, in order: waited for, never killed.
    let exit = serving.0.wait().unwrap();
    assert!(exit.success(), "{exit:?}");
}

/// Spec F12 A-F12-49 (D-F12-95): a server started with `--port 0` that has changed nothing holds
/// no lock, so nothing names its port and `fire open` looks at the settings' port; `--port` names
/// it, and it is proven before it is sent anything. A port another program answers on is sent the
/// challenge alone, and is exit 40.
#[test]
fn fire_open_takes_the_port_a_server_printed() {
    let root = Root::new(free_port());
    let mut child = fire()
        .args(["serve", "--json", "--port", "0", "--state-dir"])
        .arg(&root.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut first)
        .unwrap();
    let serving = Serving(child);
    let said: Value = serde_json::from_str(&first).unwrap();
    let port = u16::try_from(said["port"].as_u64().unwrap()).unwrap();
    assert_ne!(port, root.port);

    let unnamed = run(&mut fire(), &["open", "--no-browser", "--json"], &root.path);
    assert_eq!(code(&unnamed), 40, "{unnamed:?}");

    let named = port.to_string();
    let output = run(
        &mut fire(),
        &["open", "--no-browser", "--json", "--port", &named],
        &root.path,
    );
    assert_eq!(code(&output), 0, "{output:?}");
    let address = json(&output)["address"].as_str().unwrap().to_owned();
    assert!(
        address.starts_with(&format!("http://127.0.0.1:{port}/#launch=")),
        "{address}"
    );
    assert_eq!(post(port, "/fire/v1/sessions", &launch_of(&address)), 201);

    let squatter = Squatter::start(Lie::Silent, root.token());
    let another = squatter.port.to_string();
    let output = run(
        &mut fire(),
        &["open", "--no-browser", "--json", "--port", &another],
        &root.path,
    );
    assert_eq!(code(&output), 40);
    assert_eq!(json(&output)["error"]["reason"], "NOT_THIS_ROOTS_SERVER");
    let seen = squatter.seen.lock().unwrap().clone();
    assert_eq!(seen.len(), 1, "{seen:?}");
    assert!(seen[0].starts_with("GET /health "), "{}", seen[0]);
    assert!(!seen[0].contains(&root.token()));
    drop(serving);
}

/// A-F12-32: `fire serve --open` on a root that does not exist makes it, serves, and hands the
/// opener one address; without `--open` a missing root is still exit 3.
#[test]
fn serve_open_makes_the_root_and_opens_the_page() {
    let temp = tempfile::tempdir().unwrap();
    let missing = temp.path().join("state");
    let output = run(&mut fire(), &["serve", "--port", "0"], &missing);
    assert_eq!(code(&output), 3);
    assert!(!missing.join("fire.json").exists());

    let file = temp.path().join("opened");
    let serving = Serving::start(&missing, &["--open", "--port", "0"], Some(&file));
    assert!(missing.join("fire.json").exists());
    // The opener is handed the address once the first line is printed. The file is there a
    // moment before the line is in it: what is waited for is the whole line.
    let mut waited = Duration::ZERO;
    while !std::fs::read_to_string(&file).is_ok_and(|text| text.contains('\n')) {
        assert!(
            waited < Duration::from_secs(120),
            "the opener was never handed an address"
        );
        std::thread::sleep(Duration::from_millis(50));
        waited += Duration::from_millis(50);
    }
    let addresses = std::fs::read_to_string(&file).unwrap();
    let address = addresses.lines().next().unwrap();
    let port: u16 = address
        .trim_start_matches("http://127.0.0.1:")
        .split('/')
        .next()
        .unwrap()
        .parse()
        .unwrap();
    let launch = launch_of(address);
    assert_eq!(post(port, "/fire/v1/sessions", &launch), 201);
    assert_eq!(post(port, "/fire/v1/sessions", &launch), 401);
    drop(serving);
}

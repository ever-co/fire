// SPDX-License-Identifier: Apache-2.0
//! The fake controller's scenarios FC-1 … FC-12 (spec F19, D-F19-30; acceptance A-F19-22).
//!
//! Each scenario is one test. A scenario, or the half of one, that needs a piece a later pull
//! request of the plan builds is an ignored test that names the task owing it: never skipped
//! silently, and listed as ignored in every run until that task lands.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_fake_controller::release::{Placed, TestKey, last_history, manifest_of};
use fire_fake_controller::{Machine, digest, request};
use serde_json::{Value, json};

/// A machine attached by the fake controller with `policy`, and the token file it holds.
fn attached(folder: &std::path::Path, policy: &Value) -> (Machine, std::path::PathBuf) {
    let machine = Machine::init(&folder.join("root"));
    let file = folder.join("request.json");
    std::fs::write(&file, request("Fake controller", policy).to_string()).unwrap();
    let token_file = folder.join("controller.token");
    let ran = machine.fire(&[
        "attach",
        "--request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--headless",
        "--yes",
        "--json",
    ]);
    assert_eq!(ran.code, 0, "attach: {}", ran.printed());
    (machine, token_file)
}

fn token_in(file: &std::path::Path) -> String {
    std::fs::read_to_string(file).unwrap().trim().to_owned()
}

/// FC-1, user scope with the state root elsewhere: the request and the token file a controller's
/// agent uses; the token in that file only, never printed (D-F19-5, A-F19-4, A-F19-7).
#[test]
fn fc_1_attach_headless_with_a_request_and_a_token_file() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({ "risky_steps": "auto" }));
    let token = token_in(&token_file);
    assert!(token.starts_with("fire_ctl_") && token.len() == 9 + 64);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&token_file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600, "the token file is its owner's alone");
    }
    // The state root keeps the digest, never the token.
    assert!(
        !machine.holds(&token),
        "the token is in a file of the state root"
    );
    let stored: Value = serde_json::from_str(
        &std::fs::read_to_string(machine.root().join("attachment.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(stored["controller_token_sha256"], digest(&token));

    // A token file that exists already changes nothing, and so does --headless without --yes.
    let second = folder.path().join("again.json");
    std::fs::write(&second, request("Another", &json!({})).to_string()).unwrap();
    let exists = machine.fire(&[
        "attach",
        "--request",
        second.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--yes",
    ]);
    assert_eq!(exists.code, 2, "{}", exists.printed());
    assert_eq!(token_in(&token_file), token);
    let nobody = machine.fire(&[
        "attach",
        "--request",
        second.to_str().unwrap(),
        "--headless",
    ]);
    assert_eq!(nobody.code, 2, "{}", nobody.printed());
    // Without a terminal and without --yes nobody agreed: nothing is attached.
    let unasked = machine.fire(&["attach", "--name", "x"]);
    assert_eq!(unasked.code, 2, "{}", unasked.printed());
    // A second attach is refused on purpose.
    let twice = machine.fire(&[
        "attach",
        "--request",
        second.to_str().unwrap(),
        "--yes",
        "--json",
    ]);
    assert_eq!(twice.code, 47);
    assert_eq!(twice.json()["error"]["reason"], "ALREADY_ATTACHED");
    assert!(!twice.printed().contains("fire_ctl_"));
}

/// FC-1 through the installer, its refusals (D-F19-20, A-F19-15): headless with an attachment
/// request and no token file, or with a token file that exists, installs nothing — not even a
/// state root — and leaves the file as it was.
#[test]
fn fc_1_install_refuses_before_it_changes_anything() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("root");
    let file = folder.path().join("request.json");
    std::fs::write(&file, request("Fake controller", &json!({})).to_string()).unwrap();
    let release = folder.path().join("release.json");
    let install = |args: &[&str]| {
        std::process::Command::new(fire_fake_controller::fire_program())
            .env_remove("FIRE_STATE_DIR")
            .env_remove("FIRE_SCOPE")
            .stdin(std::process::Stdio::null())
            .args([
                "install",
                "--method",
                "script",
                "--no-service",
                "--headless",
                "--release",
            ])
            .arg(&release)
            .args(args)
            .arg("--state-dir")
            .arg(&root)
            .output()
            .unwrap()
    };
    let no_file = install(&["--attach-request", file.to_str().unwrap()]);
    assert_eq!(no_file.status.code(), Some(2), "{no_file:?}");
    let taken = folder.path().join("taken.token");
    std::fs::write(&taken, "the controller's own").unwrap();
    let exists = install(&[
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        taken.to_str().unwrap(),
    ]);
    assert_eq!(exists.status.code(), Some(2), "{exists:?}");
    assert_eq!(
        std::fs::read_to_string(&taken).unwrap(),
        "the controller's own"
    );
    assert!(!root.exists(), "a refusal made a state root");
}

/// FC-1 through the installer, from a placed release (D-F19-58): the built program copied where an
/// installer puts it, with the release document it came with, installs itself headless and
/// attached; the manifest is beside it; a second run changes nothing.
#[test]
fn fc_1_install_from_a_placed_release() {
    let folder = tempfile::tempdir().unwrap();
    let placed = Placed::new(&folder.path().join("prefix"), 10);
    let machine = placed.machine(&folder.path().join("root"));
    let file = folder.path().join("request.json");
    std::fs::write(
        &file,
        request("Fake controller", &json!({ "updates": "managed" })).to_string(),
    )
    .unwrap();
    let token_file = folder.path().join("controller.token");
    let release = placed.release.to_str().unwrap();
    let installed = machine.fire(&[
        "install",
        "--method",
        "script",
        "--release",
        release,
        "--unsigned",
        "--no-service",
        "--headless",
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(installed.code, 0, "{}", installed.printed());
    let said = installed.json();
    assert_eq!(said["installed"], true);
    assert_eq!(said["unchanged"], false);
    assert_eq!(said["trust"], "unsigned");
    assert_eq!(said["sequence"], 10);
    assert!(said["attached"].is_object(), "{said}");
    let manifest = manifest_of(&placed);
    assert_eq!(manifest["method"], "script", "{manifest}");
    assert_eq!(manifest["scope"], "user");
    assert_eq!(manifest["version"], placed.built.version.as_str());
    assert_eq!(manifest["files"][0]["kind"], "cli");
    let token = token_in(&token_file);
    assert!(token.starts_with("fire_ctl_"));
    assert!(!installed.printed().contains(&token));

    // Run again, as an installer run twice does: nothing changes.
    let again = machine.fire(&[
        "install",
        "--method",
        "script",
        "--release",
        release,
        "--unsigned",
        "--no-service",
        "--headless",
        "--json",
    ]);
    assert_eq!(again.code, 0, "{}", again.printed());
    assert_eq!(again.json()["unchanged"], true);
}

/// Stops the service the machine's stand-in started, when a scenario ends early: the stand-in
/// ends the process it started, as a service manager would.
struct Stops<'a>(&'a Machine);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        let _ = self.0.fire(&["service", "stop", "--scope", "system"]);
    }
}

/// FC-1 at system scope (D-F19-56): over the machine's stand-in, so on any machine and as nobody
/// in particular. The headless install registers this system's system service with the
/// stand-in, which starts the server; the controller reads the status with its token; the
/// uninstall detaches first, then stops and unregisters the service, and purges the root.
#[test]
#[allow(clippy::too_many_lines)]
fn fc_1_install_headless_at_system_scope() {
    let folder = tempfile::tempdir().unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let standin = folder.path().join("machine");
    let root = folder.path().join("root");
    let machine = placed.machine(&root).with_standin(&standin);
    let _stops = Stops(&machine);

    // The root first, so the controller can give the service a port of its own.
    let init = machine.fire(&["state", "init", "--scope", "system", "--json"]);
    assert_eq!(init.code, 0, "{}", init.printed());
    assert_eq!(init.json()["scope"], "system");
    let port = free_port("127.0.0.1");
    let config_path = root.join("config.json");
    let mut config: Value =
        serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    config["listen"] = json!(format!("127.0.0.1:{port}"));
    std::fs::write(&config_path, config.to_string()).unwrap();

    let file = folder.path().join("request.json");
    std::fs::write(
        &file,
        request(
            "Fake controller",
            &json!({ "risky_steps": "auto", "updates": "managed", "reboot": "delegate" }),
        )
        .to_string(),
    )
    .unwrap();
    let token_file = folder.path().join("controller.token");
    let installed = machine.fire(&[
        "install",
        "--scope",
        "system",
        "--method",
        "script",
        "--release",
        placed.release.to_str().unwrap(),
        "--unsigned",
        "--headless",
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(installed.code, 0, "{}", installed.printed());
    let said = installed.json();
    let kind = said["service"]["kind"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert!(
        ["systemd_system", "launchd_daemon", "windows_service"].contains(&kind.as_str()),
        "{said}"
    );
    assert_eq!(said["service"]["registered"], true);
    let manifest = manifest_of(&placed);
    assert_eq!(manifest["scope"], "system", "{manifest}");
    assert_eq!(manifest["service"]["kind"], kind.as_str());
    // The install record says this install made the engines' account (spec F19, D-F19-73).
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("fire.json")).unwrap()).unwrap();
    assert_eq!(record["engine_account"]["made"], true, "{record}");

    // What the real manager of this system would have been given: the unit, the property list
    // or the service control manager's arguments, serving the system root.
    let acts = machine.acts();
    let register = acts
        .iter()
        .find(|act| act["act"] == "register")
        .unwrap_or_else(|| panic!("{acts:?}"));
    assert_eq!(register["kind"], kind.as_str());
    let args: Vec<&str> = register["args"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    assert!(
        args.windows(4)
            .any(|four| four == ["serve", "--service", "--scope", "system"]),
        "{args:?}"
    );
    let unit = std::fs::read_to_string(
        standin
            .join("service")
            .join(register["file"].as_str().unwrap()),
    )
    .unwrap();
    assert!(unit.contains("--scope"), "{unit}");

    // The controller reads the machine with its token, on the port it gave.
    let token = token_in(&token_file);
    let status = get_on(port, "/fire/v1/status", &token);
    assert_eq!(status.status, 200, "{}", status.body);
    let view = status.json();
    assert_eq!(view["attachment"]["attached"], true, "{view}");
    assert_eq!(
        view["attachment"]["policy"]["risky_steps"]["value"], "auto",
        "{view}"
    );

    // `fire service status --scope system` says the system service runs.
    let service = machine.fire(&["service", "status", "--scope", "system", "--json"]);
    assert_eq!(service.code, 0, "{}", service.printed());
    assert_eq!(service.json()["registered"], true);
    assert_eq!(service.json()["running"], true, "{}", service.printed());
    let pid = service.json()["pid"].as_u64().unwrap();

    let uninstalled = machine.fire(&[
        "uninstall",
        "--scope",
        "system",
        "--headless",
        "--purge",
        "--yes",
        "--json",
    ]);
    assert_eq!(uninstalled.code, 0, "{}", uninstalled.printed());
    let report = uninstalled.json();
    assert_eq!(report["detached_from"], "Fake controller", "{report}");
    assert_eq!(report["service_stopped"], true);
    assert_eq!(report["service_unregistered"], true);
    assert_eq!(report["purged"], true);
    assert!(!root.join("fire.json").exists());
    // The server the service ran has ended: nothing of the scenario is left running.
    let after = machine.fire(&["service", "status", "--scope", "system", "--json"]);
    assert_eq!(after.json()["running"], false, "{}", after.printed());
    assert_ne!(after.json()["pid"].as_u64(), Some(pid));
    // The token file is the controller's: left as it was.
    assert_eq!(token_in(&token_file), token);
    let order: Vec<String> = machine
        .acts()
        .iter()
        .filter_map(|act| act["act"].as_str())
        .filter(|act| {
            [
                "make_engine_account",
                "register",
                "start",
                "stop",
                "unregister",
                "give_back",
                "remove_engine_account",
            ]
            .contains(act)
        })
        .map(str::to_owned)
        .collect();
    // The engines' account is made before the service and removed after it, on every system
    // (spec F19, D-F19-61, D-F19-66).
    assert_eq!(
        order,
        [
            "make_engine_account",
            "register",
            "start",
            "stop",
            "unregister",
            "give_back",
            "remove_engine_account"
        ]
    );
    assert_eq!(said["engine_account"]["made"], true, "{said}");
    assert_eq!(said["engine_account"]["built"], true, "{said}");
    // On Linux it is in the card's device groups (spec F19, D-F19-74); nowhere else.
    let groups: Vec<&str> = if cfg!(target_os = "linux") {
        vec!["render", "video"]
    } else {
        Vec::new()
    };
    assert_eq!(
        said["engine_account"]["device_groups"],
        json!(groups),
        "{said}"
    );
    assert!(report["engine_account_removed"].is_string(), "{report}");
}

/// An account of the engines' name already on the machine (spec F19, D-F19-73), over the
/// machine's stand-in: an ordinary one is adopted, recorded as not made, given back its share at
/// uninstall and kept; one that may do more than an engine — privileged on every system — is
/// refused with exit 48 before anything else of the account is done.
#[test]
fn fc_1_an_engines_account_already_there_is_checked_and_kept() {
    let folder = tempfile::tempdir().unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let standin = folder.path().join("machine");
    let account_file = standin.join("engine-account");
    std::fs::create_dir_all(&standin).unwrap();
    let install = |root: &std::path::Path| {
        let machine = placed.machine(root).with_standin(&standin);
        let installed = machine.fire(&[
            "install",
            "--scope",
            "system",
            "--method",
            "script",
            "--release",
            placed.release.to_str().unwrap(),
            "--unsigned",
            "--headless",
            "--no-service",
            "--json",
        ]);
        (machine, installed)
    };

    // Privileged on every system: refused, nothing made.
    std::fs::write(
        &account_file,
        json!({ "uid": 0, "groups": ["root"], "shell": "/bin/bash", "administrator": true })
            .to_string(),
    )
    .unwrap();
    let (machine, refused) = install(&folder.path().join("refused"));
    assert_eq!(refused.code, 48, "{}", refused.printed());
    assert!(
        refused.printed().contains("engines may not run as it"),
        "{}",
        refused.printed()
    );
    assert!(
        !machine
            .acts()
            .iter()
            .any(|act| act["act"] == "make_engine_account"),
        "{:?}",
        machine.acts()
    );

    // Ordinary: adopted, recorded as not made, kept at uninstall.
    std::fs::write(
        &account_file,
        json!({ "uid": 990, "groups": ["engines"], "shell": "/usr/sbin/nologin" }).to_string(),
    )
    .unwrap();
    let root = folder.path().join("root");
    let (machine, installed) = install(&root);
    assert_eq!(installed.code, 0, "{}", installed.printed());
    assert_eq!(installed.json()["engine_account"]["made"], false);
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("fire.json")).unwrap()).unwrap();
    assert_eq!(record["engine_account"]["made"], false, "{record}");
    let uninstalled = machine.fire(&["uninstall", "--scope", "system", "--headless", "--json"]);
    assert_eq!(uninstalled.code, 0, "{}", uninstalled.printed());
    let report = uninstalled.json();
    assert!(report["engine_account_kept"].is_string(), "{report}");
    assert!(report.get("engine_account_removed").is_none(), "{report}");
    let words: Vec<String> = machine
        .acts()
        .iter()
        .filter_map(|act| act["act"].as_str().map(str::to_owned))
        .filter(|act| act.contains("engine_account") || act == "give_back")
        .collect();
    assert_eq!(words, ["give_back"]);
    assert!(
        account_file.is_file(),
        "the account is the machine's to keep"
    );
}

/// A machine refuses a system-scope install from a process that is no administrator, before
/// anything is made — the token file included (spec F17, D-F17-70). Exercise that refusal
/// even when the person running the tests is an administrator.
#[test]
fn fc_1_a_system_install_needs_an_administrator() {
    let folder = tempfile::tempdir().unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let root = folder.path().join("root");
    let standin = folder.path().join("machine");
    std::fs::create_dir(&standin).unwrap();
    std::fs::write(standin.join("not-administrator"), "").unwrap();
    let machine = placed.machine(&root).with_standin(&standin);
    let file = folder.path().join("request.json");
    std::fs::write(&file, request("Fake controller", &json!({})).to_string()).unwrap();
    let token_file = folder.path().join("controller.token");
    let refused = machine.fire(&[
        "install",
        "--scope",
        "system",
        "--method",
        "script",
        "--release",
        placed.release.to_str().unwrap(),
        "--unsigned",
        "--no-service",
        "--headless",
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(refused.code, 6, "{}", refused.printed());
    assert_eq!(
        refused.json()["error"]["reason"],
        "SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR"
    );
    assert!(!token_file.exists(), "a refusal made the token file");
    assert!(!root.exists(), "a refusal made a state root");
}

/// A service of the whole machine starts its program as the administrator account: one that
/// somebody else could replace is refused before anything changes (spec F17, D-F17-88).
#[test]
fn a_program_others_could_replace_does_not_become_the_machines_service() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("root");
    let standin = folder.path().join("machine");
    std::fs::create_dir_all(&standin).unwrap();
    std::fs::write(standin.join("program-replaceable"), "").unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let machine = Machine::at(&placed.program, &root).with_standin(&standin);
    let release = placed.release.to_str().unwrap();
    let install = ["install", "--scope", "system", "--method", "script"];
    let install = [
        &install[..],
        &["--release", release, "--unsigned", "--json"],
    ]
    .concat();
    for command in [
        &install[..],
        &["service", "install", "--scope", "system", "--json"],
    ] {
        let refused = machine.fire(command);
        assert_eq!(refused.code, 6, "{}", refused.printed());
        assert_eq!(
            refused.json()["error"]["reason"],
            "SYSTEM_SERVICE_PROGRAM_REPLACEABLE"
        );
    }
    assert!(!root.exists(), "a refusal made a state root");
    let acts = machine.acts();
    assert!(
        acts.iter().all(|act| act["act"] == "check_program"),
        "{acts:?}"
    );
}

/// `GET path` on a server's loopback port.
fn get_on(port: u16, path: &str, token: &str) -> fire_fake_controller::Answer {
    use std::io::{Read as _, Write as _};
    let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(60)));
    let _ = write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
         Connection: close\r\n\r\n"
    );
    let mut bytes = Vec::new();
    let _ = stream.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
    fire_fake_controller::Answer {
        status: head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or(0),
        body: body.to_owned(),
    }
}

/// FC-2, the files half: the attachment, the policy in force with each part's source, never the
/// digest (D-F19-8).
#[test]
fn fc_2_the_view_says_the_attachment_and_the_policy_in_force() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, _) = attached(
        folder.path(),
        &json!({ "risky_steps": "auto", "reboot": "delegate", "share_results": false }),
    );
    let ran = machine.fire(&["attachment", "--json"]);
    assert_eq!(ran.code, 0, "{}", ran.printed());
    let view = ran.json();
    assert_eq!(view["attached"], true);
    assert_eq!(view["controller"]["name"], "Fake controller");
    assert_eq!(view["labels"]["site"], "lab-1");
    assert_eq!(view["revision"], 1);
    assert_eq!(view["changed_by"], "admin");
    assert_eq!(
        view["policy"]["risky_steps"],
        json!({ "value": "auto", "source": "attachment" })
    );
    assert_eq!(
        view["policy"]["reboot"],
        json!({ "value": "delegate", "source": "attachment" })
    );
    assert_eq!(
        view["policy"]["share_results"],
        json!({ "value": false, "source": "attachment" })
    );
    assert_eq!(view["policy"]["updates"]["source"], "settings");
    assert_eq!(
        view["policy"]["licences"]["value"],
        json!({ "accept": false, "restrictions": [] })
    );
    assert!(view.get("controller_token_sha256").is_none());
    let typed: fire_types::AttachmentView = serde_json::from_value(view).unwrap();
    assert!(typed.attached);
}

/// FC-3: approval by policy, and a plan needing an unlisted licence stopping at 16.
#[test]
#[ignore = "approval by policy is proven through the built binary over the path's development \
            release (fire-cli/tests/path.rs, an_attached_machine_whose_policy_says_auto_is_set_up_\
            without_a_click); this crate's own release fixture is not built yet"]
fn fc_3_risky_steps_auto_is_an_approval_by_policy() {}

/// FC-4: a delegated restart, carried on by the server started again.
#[test]
#[ignore = "a delegated restart is proven through the built binary over the path's development \
            release and the stand-in (fire-cli/tests/path.rs, a_restart_the_controller_makes_is_\
            carried_on_by_the_server_at_its_start); this crate's own release fixture is not built \
            yet"]
fn fc_4_reboot_delegate() {}

/// FC-5, the half that is the attachment's: the controller reads the metrics and the telemetry
/// feed with its token, and with `telemetry_to_controller: false` it is refused them — `403
/// TELEMETRY_NOT_SHARED` — while the admin token is not (D-F19-24, A-F19-19).
#[test]
fn fc_5_the_feeds_follow_telemetry_to_controller() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({}));
    let token = token_in(&token_file);
    let serving = machine.serve();
    let admin = machine.admin_token();
    for path in ["/fire/v1/metrics", "/fire/v1/telemetry"] {
        assert_eq!(serving.get(path, &token).status, 200, "{path}");
    }
    let off = serving.post(
        "/fire/v1/attachment/change",
        &token,
        Some(&json!({ "telemetry_to_controller": false })),
        None,
    );
    assert_eq!(off.status, 200, "{}", off.body);
    for path in ["/fire/v1/metrics", "/fire/v1/telemetry"] {
        let refused = serving.get(path, &token);
        assert_eq!(refused.status, 403, "{path}");
        assert_eq!(refused.json()["error"]["reason"], "TELEMETRY_NOT_SHARED");
        assert_eq!(serving.get(path, &admin).status, 200, "{path}");
    }
    // Everything else stays the controller's to read.
    assert_eq!(serving.get("/fire/v1/status", &token).status, 200);
}

/// The events of the cursor feed after `cursor`, read with `token`.
fn feed(serving: &fire_fake_controller::Serving, token: &str, cursor: Option<u64>) -> Vec<Value> {
    let path = cursor.map_or_else(
        || "/fire/v1/telemetry".to_owned(),
        |cursor| format!("/fire/v1/telemetry?cursor={cursor}"),
    );
    let answer = serving.get(&path, token);
    assert_eq!(answer.status, 200, "{}", answer.body);
    answer
        .body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// FC-5, the cursor across a restart of the server (D-F19-24, D-F19-49): the attachment's acts
/// are in F18's cursor feed — the act, who made it, the id and the revision, never a label or
/// the controller's name — and a controller that kept its cursor reads on after the server was
/// started again, missing nothing and reading nothing twice.
#[test]
fn fc_5_the_cursor_across_a_restart() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({}));
    let token = token_in(&token_file);
    let serving = machine.serve();
    let first = feed(&serving, &token, None);
    let attach = first
        .iter()
        .find(|event| event["kind"] == "attachment")
        .unwrap_or_else(|| panic!("no attachment event in {first:?}"));
    assert_eq!(attach["data"]["op"], "attach");
    assert_eq!(attach["data"]["by"], "admin");
    assert_eq!(attach["data"]["revision"], 1);
    assert_eq!(attach["data"]["attached"], true);
    for event in &first {
        let text = event.to_string();
        assert!(
            !text.contains("lab-1") && !text.contains("Fake controller"),
            "{text}"
        );
    }
    let cursor = first
        .iter()
        .filter_map(|event| event["seq"].as_u64())
        .max()
        .unwrap();

    let changed = serving.post(
        "/fire/v1/attachment/change",
        &token,
        Some(&json!({ "labels": { "site": "lab-2" } })),
        None,
    );
    assert_eq!(changed.status, 200, "{}", changed.body);
    drop(serving);

    // The server started again: the cursor reads on from where the controller left it.
    let serving = machine.serve();
    let after = feed(&serving, &token, Some(cursor));
    let change = after
        .iter()
        .find(|event| event["kind"] == "attachment")
        .unwrap_or_else(|| panic!("no attachment event after {cursor} in {after:?}"));
    assert_eq!(change["data"]["op"], "change");
    assert_eq!(change["data"]["by"], "controller");
    assert_eq!(change["data"]["revision"], 2);
    assert!(!change.to_string().contains("lab-2"));
    let seqs: Vec<u64> = after
        .iter()
        .filter_map(|event| event["seq"].as_u64())
        .collect();
    assert!(seqs.iter().all(|seq| *seq > cursor), "{seqs:?}");
    assert!(
        after.iter().all(|event| event["kind"] != "gap"),
        "{after:?}"
    );

    // A detach by the person is in the feed too, for the admin token to read.
    let detached = serving.post(
        "/fire/v1/attachment/detach",
        &machine.admin_token(),
        None,
        None,
    );
    assert_eq!(detached.status, 200, "{}", detached.body);
    let last = feed(&serving, &machine.admin_token(), seqs.iter().max().copied());
    let detach = last
        .iter()
        .find(|event| event["kind"] == "attachment")
        .unwrap_or_else(|| panic!("no detach event in {last:?}"));
    assert_eq!(detach["data"]["op"], "detach");
    assert_eq!(detach["data"]["attached"], false);
}

/// A port nothing listens on at `address` now.
fn free_port(address: &str) -> u16 {
    std::net::TcpListener::bind((address, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// A machine attached with an extra address on `127.0.0.2` and a host name, and its token.
fn attached_with_extra(folder: &std::path::Path, port: u16) -> (Machine, String) {
    let machine = Machine::init(&folder.join("root"));
    let mut document = request("Fake controller", &json!({}));
    document["listen_extra"] =
        json!({ "address": "127.0.0.2", "port": port, "hostnames": ["node.lab"] });
    let file = folder.join("request.json");
    std::fs::write(&file, document.to_string()).unwrap();
    let token_file = folder.join("controller.token");
    let ran = machine.fire(&[
        "attach",
        "--request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--headless",
        "--yes",
    ]);
    assert_eq!(ran.code, 0, "attach: {}", ran.printed());
    (machine, token_in(&token_file))
}

/// The extra listener as the attachment's view says it, once its `state` is `wanted`: read over
/// loopback, as a controller reads it, until the server's watcher has said so.
fn listener_said(serving: &fire_fake_controller::Serving, token: &str, wanted: &str) -> Value {
    let begun = std::time::Instant::now();
    loop {
        let view = serving.get("/fire/v1/attachment", token).json();
        if view["listen_extra"]["state"] == wanted
            || (wanted == "gone" && view["attached"] == false)
        {
            return view["listen_extra"].clone();
        }
        assert!(
            begun.elapsed() < std::time::Duration::from_secs(60),
            "the extra listener never said {wanted}: {view}"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
}

const TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// `GET path`, with `token` when given.
fn get<'a>(path: &'a str, token: Option<&'a str>) -> fire_fake_controller::Ask<'a> {
    fire_fake_controller::Ask {
        method: "GET",
        path,
        token,
        body: None,
        key: None,
        headers: &[],
    }
}

/// FC-6 (D-F19-22, D-F19-23; A-F19-17, A-F19-18): a data-plane key made with an idempotency key —
/// the retry is 409 and shows no key — and the endpoint answering on the extra listener on
/// `127.0.0.2` over TLS 1.3 with the pinned key: the data plane with a key, and nothing without
/// one, nothing for a browser, nothing outside `/v1/`; a wrong pin and TLS 1.2 fail the handshake.
#[test]
// One scenario, read best whole.
#[allow(clippy::too_many_lines)]
fn fc_6_the_extra_listener() {
    let folder = tempfile::tempdir().unwrap();
    let port = free_port("127.0.0.2");
    let (machine, token) = attached_with_extra(folder.path(), port);
    let serving = machine.serve();
    let extra = listener_said(&serving, &token, "listening");
    let pin = extra["tls_spki_sha256"].as_str().unwrap().to_owned();
    assert_eq!(extra["port"], port, "{extra}");

    let made = serving.post(
        "/fire/v1/keys",
        &token,
        Some(&json!({ "name": "consumers" })),
        Some("fc6-key-00000000001"),
    );
    assert_eq!(made.status, 201, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_owned();
    let again = serving.post(
        "/fire/v1/keys",
        &token,
        Some(&json!({ "name": "consumers" })),
        Some("fc6-key-00000000001"),
    );
    assert_eq!(again.status, 409, "{}", again.body);
    assert!(!again.body.contains(&key));

    let address: std::net::SocketAddr = format!("127.0.0.2:{port}").parse().unwrap();
    let host = format!("127.0.0.2:{port}");
    let key = key.as_str();
    // The endpoint answers on loopback and on the extra listener alike.
    assert_eq!(serving.get("/v1/models", key).status, 200);
    let models =
        fire_fake_controller::ask_tls(address, &host, &pin, TLS13, &get("/v1/models", Some(key)))
            .unwrap();
    assert_eq!(models.status, 200, "{}", models.body);
    let named = fire_fake_controller::ask_tls(
        address,
        &format!("node.lab:{port}"),
        &pin,
        TLS13,
        &get("/v1/models", Some(key)),
    )
    .unwrap();
    assert_eq!(named.status, 200, "{}", named.body);
    // No key, the controller's token, and a launch of the page open nothing here.
    let keyless =
        fire_fake_controller::ask_tls(address, &host, &pin, TLS13, &get("/v1/models", None))
            .unwrap();
    assert_eq!(keyless.status, 401);
    let controller = fire_fake_controller::ask_tls(
        address,
        &host,
        &pin,
        TLS13,
        &get("/v1/models", Some(&token)),
    )
    .unwrap();
    assert_eq!(controller.status, 401);
    // A browser is no client here.
    for header in [
        ("Origin", "https://example.invalid"),
        ("Sec-Fetch-Site", "same-origin"),
    ] {
        let headers = [header];
        let browser = fire_fake_controller::ask_tls(
            address,
            &host,
            &pin,
            TLS13,
            &fire_fake_controller::Ask {
                headers: &headers,
                ..get("/v1/models", Some(key))
            },
        )
        .unwrap();
        assert_eq!(browser.status, 403, "{header:?}: {}", browser.body);
        assert_eq!(browser.json()["error"]["reason"], "ORIGIN_NOT_ALLOWED");
    }
    // A `Host` that is not the listener's.
    let elsewhere = fire_fake_controller::ask_tls(
        address,
        &format!("127.0.0.1:{port}"),
        &pin,
        TLS13,
        &get("/v1/models", Some(key)),
    )
    .unwrap();
    assert_eq!(elsewhere.status, 403);
    // The control plane, the page and the health check are not served here.
    for path in ["/fire/v1/status", "/health", "/"] {
        let answer =
            fire_fake_controller::ask_tls(address, &host, &pin, TLS13, &get(path, Some(key)))
                .unwrap();
        assert_eq!(answer.status, 404, "{path}: {}", answer.body);
    }
    // Another pin, and TLS 1.2, fail the handshake.
    let other = "A".repeat(43) + "=";
    assert!(
        fire_fake_controller::ask_tls(address, &host, &other, TLS13, &get("/v1/models", Some(key)))
            .is_err()
    );
    assert!(
        fire_fake_controller::ask_tls(
            address,
            &host,
            &pin,
            &[&rustls::version::TLS12],
            &get("/v1/models", Some(key)),
        )
        .is_err()
    );
    // The pin is the machine key's: the same after the server is started again.
    drop(serving);
    let serving = machine.serve();
    let again = listener_said(&serving, &token, "listening");
    assert_eq!(again["tls_spki_sha256"], pin.as_str());
}

/// FC-7, the gate (D-F19-18, A-F19-13): while the attachment holds updates, `fire update
/// --from` without the controller's token, or with another, is `47 UPDATES_MANAGED`; with it the
/// release is judged by every check a release meets; the routes refuse every token.
#[test]
fn fc_7_only_the_controller_applies_a_release() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({ "updates": "managed" }));
    let release = folder.path().join("release");
    std::fs::create_dir_all(&release).unwrap();
    let from = release.to_str().unwrap();
    let unasked = machine.fire(&["update", "--from", from, "--json"]);
    assert_eq!(unasked.code, 47, "{}", unasked.printed());
    assert_eq!(unasked.json()["error"]["reason"], "UPDATES_MANAGED");
    let wrong = folder.path().join("wrong.token");
    std::fs::write(&wrong, format!("fire_ctl_{}", "0".repeat(64))).unwrap();
    let other = machine.fire(&[
        "update",
        "--from",
        from,
        "--controller-token-file",
        wrong.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(other.code, 47, "{}", other.printed());
    let theirs = machine.fire(&[
        "update",
        "--from",
        from,
        "--controller-token-file",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    // Past the gate: an empty folder is no release, which every check refuses.
    assert_ne!(theirs.code, 47, "{}", theirs.printed());
    assert_ne!(theirs.code, 0, "{}", theirs.printed());

    let serving = machine.serve();
    let document = serving.get("/fire/v1/update", &machine.admin_token());
    assert_eq!(document.status, 200, "{}", document.body);
    assert_eq!(document.json()["mode"], "managed");
    for presented in [machine.admin_token(), token_in(&token_file)] {
        let apply = serving.post(
            "/fire/v1/update/apply",
            &presented,
            Some(&json!({ "sequence": 1 })),
            None,
        );
        assert_eq!(apply.status, 409, "{}", apply.body);
        assert_eq!(apply.json()["error"]["reason"], "UPDATES_MANAGED");
    }
}

/// FC-7, a test release applied and a floor that refuses an older one (D-F19-57): the controller
/// applies release B — the placed program at a higher sequence, signed with a key it made — with
/// its token; the install is B afterwards and the history says so, and no floor rose for a
/// development key. Release C, below the floor a verified install would have left, is refused
/// with the controller's token, `--downgrade` and all.
#[test]
#[allow(clippy::too_many_lines)]
fn fc_7_a_release_applied_and_one_below_the_floor_refused() {
    let folder = tempfile::tempdir().unwrap();
    let placed = Placed::new(&folder.path().join("prefix"), 10);
    let machine = placed.machine(&folder.path().join("root"));
    let file = folder.path().join("request.json");
    std::fs::write(
        &file,
        request("Fake controller", &json!({ "updates": "managed" })).to_string(),
    )
    .unwrap();
    let token_file = folder.path().join("controller.token");
    let installed = machine.fire(&[
        "install",
        "--method",
        "script",
        "--release",
        placed.release.to_str().unwrap(),
        "--unsigned",
        "--no-service",
        "--headless",
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(installed.code, 0, "{}", installed.printed());
    // The floor a verified release at sequence 8 would have left on this machine.
    std::fs::create_dir_all(machine.root().join("update")).unwrap();
    std::fs::write(
        machine.root().join("update").join("trust.json"),
        json!({ "schema_version": 1, "floors": { "edge": 8 } }).to_string(),
    )
    .unwrap();

    let key = TestKey::new(7);
    let keys = folder.path().join("keys");
    key.write_public(&keys);
    let b = placed.release_folder(&folder.path().join("B"), 11, &key);
    let c = placed.release_folder(&folder.path().join("C"), 5, &key);
    let token = token_file.to_str().unwrap();
    let apply = |release: &std::path::Path| {
        machine.fire(&[
            "update",
            "--from",
            release.to_str().unwrap(),
            "--update-keys",
            keys.to_str().unwrap(),
            "--controller-token-file",
            token,
            "--downgrade",
            "--yes",
            "--json",
        ])
    };

    // Without the controller's token the gate holds (and with it, below).
    let unasked = machine.fire(&[
        "update",
        "--from",
        b.to_str().unwrap(),
        "--update-keys",
        keys.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(unasked.code, 47, "{}", unasked.printed());

    let applied = apply(&b);
    assert_eq!(applied.code, 0, "{}", applied.printed());
    let manifest = manifest_of(&placed);
    assert_eq!(manifest["sequence"], 11, "{manifest}");
    assert_eq!(manifest["trust"], "development");
    let last = last_history(&machine);
    assert_eq!(last["outcome"], "committed", "{last}");
    // The swapped program answers.
    let answers = fire_fake_controller::release::built(&placed.program);
    assert_eq!(answers.version, placed.built.version);
    // A development key raises no floor.
    let floors: Value = serde_json::from_str(
        &std::fs::read_to_string(machine.root().join("update").join("trust.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(floors["floors"]["edge"], 8, "{floors}");

    let below = apply(&c);
    assert_eq!(below.code, 25, "{}", below.printed());
    assert_eq!(below.json()["error"]["reason"], "RELEASE_ROLLBACK");
    assert_eq!(manifest_of(&placed)["sequence"], 11);
}

/// FC-9, the files half: a rotation ends the old token at once, and the new one acts as the
/// controller (D-F19-5, D-F19-7).
#[test]
fn fc_9_a_rotation_ends_the_old_token() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, old_file) = attached(folder.path(), &json!({}));
    let new_file = folder.path().join("rotated.token");
    let rotated = machine.fire(&[
        "attach",
        "--rotate-token",
        "--controller-token-file",
        old_file.to_str().unwrap(),
        "--controller-token-out",
        new_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(rotated.code, 0, "{}", rotated.printed());
    assert!(!rotated.printed().contains("fire_ctl_"));
    let old = machine.fire(&[
        "attach",
        "--change",
        "--label",
        "site=lab-2",
        "--controller-token-file",
        old_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(old.code, 41, "{}", old.printed());
    let new = machine.fire(&[
        "attach",
        "--change",
        "--label",
        "site=lab-2",
        "--controller-token-file",
        new_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(new.code, 0, "{}", new.printed());
    assert_eq!(new.json()["changed_by"], "controller");
    assert_eq!(new.json()["revision"], 3);
}

/// FC-10, the key (D-F19-21, A-F19-16): the controller's own compatible endpoint is a `byok`
/// brain with a key the controller hands over in a file. The key is in no file Fire wrote but
/// the secret store, the settings hold its name, and the file is the controller's, untouched;
/// `http` is accepted for the loopback address only.
#[test]
fn fc_10_the_external_brain() {
    const KEY: &str = "fake-controller-brain-key-41c9";
    let folder = tempfile::tempdir().unwrap();
    let (machine, _) = attached(folder.path(), &json!({ "risky_steps": "auto" }));
    let endpoint = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base_url = format!(
        "http://127.0.0.1:{}/v1",
        endpoint.local_addr().unwrap().port()
    );
    let key_file = folder.path().join("brain.key");
    std::fs::write(&key_file, KEY).unwrap();
    let set = machine.fire(&[
        "brain",
        "set",
        "byok",
        "--base-url",
        &base_url,
        "--model",
        "controller-model",
        "--key-file",
        key_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(set.code, 0, "{}", set.printed());
    assert!(!set.printed().contains(KEY));
    assert_eq!(set.json()["brain"]["key_ref"], "brain.key.compatible");
    assert_eq!(std::fs::read_to_string(&key_file).unwrap(), KEY);
    let secrets = machine.root().join("secrets.json");
    assert!(std::fs::read_to_string(&secrets).unwrap().contains(KEY));
    std::fs::remove_file(&secrets).unwrap();
    assert!(!machine.holds(KEY), "the key is in another file Fire wrote");
    let elsewhere = machine.fire(&[
        "brain",
        "set",
        "byok",
        "--base-url",
        "http://192.168.1.20:8000/v1",
        "--model",
        "controller-model",
        "--key-file",
        key_file.to_str().unwrap(),
    ]);
    assert_eq!(elsewhere.code, 2, "{}", elsewhere.printed());
}

/// FC-10, the request: the brain asked through the controller's endpoint, which records the key
/// it was sent; with the endpoint gone, a run nobody attends goes on with the defaults.
#[test]
#[ignore = "owed by F07's transport (D-F07-14, D-F19-51): this build links no HTTP client for a \
            brain, so a byok brain is opened and never sends; the key's half is fc_10_the_\
            external_brain"]
fn fc_10_the_external_brain_is_asked() {}

/// FC-11, the switch (D-F19-19, A-F19-14): while the attachment states `share_results`, the
/// person's switch is the controller's — `fire share on` is 47 and `POST /fire/v1/sharing` is 409
/// `SETTING_MANAGED` for every token — and so is the update mode the attachment holds, which the
/// settings document shows with no control. Detaching gives both back.
#[test]
fn fc_11_the_settings_the_attachment_holds_are_the_controllers() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(
        folder.path(),
        &json!({ "share_results": false, "updates": "managed" }),
    );
    let token = token_in(&token_file);
    let switched = machine.fire(&["share", "on", "--json"]);
    assert_eq!(switched.code, 47, "{}", switched.printed());
    assert_eq!(switched.json()["error"]["reason"], "SETTING_MANAGED");

    let serving = machine.serve();
    let admin = machine.admin_token();
    let settings = serving.get("/fire/v1/settings", &admin);
    assert_eq!(settings.status, 200, "{}", settings.body);
    let mode = &settings.json()["updates_mode"];
    assert_eq!(mode["value"], "managed", "{mode}");
    assert_eq!(mode["managed"], true);
    assert_eq!(mode["writable"], false);
    for presented in [admin.as_str(), token.as_str()] {
        let sharing = serving.post(
            "/fire/v1/sharing",
            presented,
            Some(&json!({ "results": true })),
            None,
        );
        assert_eq!(sharing.status, 409, "{}", sharing.body);
        assert_eq!(sharing.json()["error"]["reason"], "SETTING_MANAGED");
        let changed = serving.post(
            "/fire/v1/settings",
            presented,
            Some(&json!({ "updates_mode": "ask" })),
            None,
        );
        assert_eq!(changed.status, 409, "{}", changed.body);
        assert_eq!(changed.json()["error"]["reason"], "SETTING_MANAGED");
    }
    let detached = serving.post("/fire/v1/attachment/detach", &token, None, None);
    assert_eq!(detached.status, 200, "{}", detached.body);
    let back = serving.post(
        "/fire/v1/settings",
        &admin,
        Some(&json!({ "updates_mode": "ask" })),
        None,
    );
    assert_eq!(back.status, 200, "{}", back.body);
}

/// FC-11, the sender (D-F19-25, D-F19-48): while attached with `share_results: false` the switch
/// in force is the controller's and off, and the sender sends nothing — its recording sink, named
/// as a development build reads an ingest, is never reached; at detach the person's own switch
/// applies again, which nobody showed on this machine, so still nothing is sent. The full send of
/// a queued row under an attachment is `fire-cli`'s `tests/share.rs`.
#[test]
fn fc_11_share_results_false_sends_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({ "share_results": false }));
    let sink = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    sink.set_nonblocking(true).unwrap();
    let port = sink.local_addr().unwrap().port();
    let config_path = machine.root().join("config.json");
    let mut config: Value = std::fs::read(&config_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({}));
    config["sharing"]["endpoint"] = json!(format!("http://127.0.0.1:{port}"));
    std::fs::write(&config_path, config.to_string()).unwrap();

    let status = machine.fire(&["share", "status", "--json"]);
    assert_eq!(status.code, 0, "{}", status.printed());
    let status = status.json();
    assert_eq!(status["results"], false);
    assert_eq!(status["managed"], true);
    assert_eq!(status["decided_by"], "controller");
    assert!(status["shown_at"].is_string(), "{status}");
    assert_eq!(status["offers"], json!([]));
    let send = machine.fire(&["share", "send", "--json"]);
    assert_eq!(send.code, 16, "{}", send.printed());
    assert_eq!(send.json()["error"]["reason"], "SHARING_OFF");
    assert!(sink.accept().is_err(), "the sink was reached");

    let detach = machine.fire(&[
        "detach",
        "--controller-token-file",
        token_file.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(detach.code, 0, "{}", detach.printed());
    let back = machine.fire(&["share", "status", "--json"]).json();
    assert_eq!(back["results"], true, "the person's default: {back}");
    assert!(back.get("managed").is_none(), "{back}");
    assert!(back.get("shown_at").is_none(), "{back}");
    assert!(back.get("decided_by").is_none(), "{back}");
    let send = machine.fire(&["share", "send", "--json"]);
    assert_eq!(send.code, 16, "{}", send.printed());
    assert_eq!(send.json()["error"]["reason"], "SHARING_NOT_SHOWN");
    assert!(sink.accept().is_err(), "the sink was reached");
}

/// FC-12, the files half: the token stops working, Fire still has its root, and the log has its
/// five lines in order (D-F19-9, D-F19-26).
#[test]
fn fc_12_detach_and_the_log() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({ "risky_steps": "auto" }));
    let token_path = token_file.to_str().unwrap();
    let as_controller = machine.fire(&[
        "attach",
        "--change",
        "--reboot",
        "delegate",
        "--controller-token-file",
        token_path,
    ]);
    assert_eq!(as_controller.code, 0, "{}", as_controller.printed());
    let as_admin = machine.fire(&["attach", "--change", "--unset", "risky-steps", "--json"]);
    assert_eq!(as_admin.code, 0, "{}", as_admin.printed());
    assert_eq!(as_admin.json()["changed_by"], "admin");
    assert_eq!(
        as_admin.json()["policy"]["risky_steps"]["source"],
        "settings"
    );
    let rotated = folder.path().join("rotated.token");
    let rotate = machine.fire(&[
        "attach",
        "--rotate-token",
        "--controller-token-out",
        rotated.to_str().unwrap(),
    ]);
    assert_eq!(rotate.code, 0, "{}", rotate.printed());

    let detached = machine.fire(&[
        "detach",
        "--controller-token-file",
        rotated.to_str().unwrap(),
        "--json",
    ]);
    assert_eq!(detached.code, 0, "{}", detached.printed());
    assert_eq!(detached.json()["attached"], false);
    assert!(!machine.root().join("attachment.json").exists());
    // The person's settings are in force again, and were never written.
    assert_eq!(
        detached.json()["policy"]["risky_steps"]["source"],
        "settings"
    );
    // The token is refused from now on: there is nothing it is the token of.
    let after = machine.fire(&[
        "attach",
        "--change",
        "--label",
        "a=b",
        "--controller-token-file",
        token_path,
    ]);
    assert_ne!(after.code, 0);
    // Detaching twice reaches the same state.
    let twice = machine.fire(&["detach", "--json"]);
    assert_eq!(twice.code, 0, "{}", twice.printed());

    let log = machine.fire(&["attachment", "log", "--json"]);
    assert_eq!(log.code, 0, "{}", log.printed());
    let lines = log.json()["lines"].as_array().unwrap().clone();
    let ops: Vec<&str> = lines.iter().map(|l| l["op"].as_str().unwrap()).collect();
    assert_eq!(ops, ["attach", "change", "change", "rotate", "detach"]);
    let by: Vec<&str> = lines.iter().map(|l| l["by"].as_str().unwrap()).collect();
    assert_eq!(by, ["admin", "controller", "admin", "admin", "controller"]);
    for line in &lines {
        let typed: fire_types::AttachmentLogLine = serde_json::from_value(line.clone()).unwrap();
        assert_eq!(typed.controller.name, "Fake controller");
    }
    // No token, and no digest, in the log or anywhere in the root.
    let text = std::fs::read_to_string(machine.root().join("attachments.jsonl")).unwrap();
    assert!(!text.contains(&digest(&token_in(&token_file))));
    assert!(!machine.holds(&token_in(&token_file)));
    assert!(!machine.holds(&token_in(&rotated)));
}

/// FC-2 over the local API: `/status` says the attachment and the policy in force, and names
/// the feature a controller checks before it uses a route (D-F19-8).
#[test]
fn fc_2_status_and_features() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({ "risky_steps": "auto" }));
    let token = token_in(&token_file);
    let serving = machine.serve();
    for presented in [machine.admin_token(), token.clone()] {
        let status = serving.get("/fire/v1/status", &presented);
        assert_eq!(status.status, 200, "{}", status.body);
        let status = status.json();
        assert!(
            status["api_features"]
                .as_array()
                .unwrap()
                .iter()
                .any(|feature| feature == "attachment"),
            "{status}"
        );
        assert_eq!(status["attachment"]["attached"], true);
        assert_eq!(
            status["attachment"]["policy"]["risky_steps"],
            json!({ "value": "auto", "source": "attachment" })
        );
        assert!(!status.to_string().contains(&digest(&token)));
    }
    let view = serving.get("/fire/v1/attachment", &token);
    assert_eq!(view.status, 200);
    let typed: fire_types::AttachmentView = serde_json::from_str(&view.body).unwrap();
    assert_eq!(typed.controller.unwrap().name, "Fake controller");
    // The controller token is no key of the model endpoint, and opens no session.
    let launch = serving.post("/fire/v1/launch-tokens", &token, None, None);
    assert_eq!(launch.status, 401);
}

/// FC-8: a change by the admin is recorded as the admin's and sent as an event; the attachment's
/// writing routes answer a session with the one 401, byte for byte a wrong token's (D-F19-6).
#[test]
// One scenario, read best whole.
#[allow(clippy::too_many_lines)]
fn fc_8_a_change_by_the_admin_over_the_api() {
    let folder = tempfile::tempdir().unwrap();
    let machine = Machine::init(&folder.path().join("root"));
    let serving = machine.serve();
    let admin = machine.admin_token();
    let request = request("Fake controller", &json!({ "reboot": "delegate" }));
    let attached = serving.post(
        "/fire/v1/attachment",
        &admin,
        Some(&request),
        Some("fc8-attach-0000000001"),
    );
    assert_eq!(attached.status, 201, "{}", attached.body);
    let attached = attached.json();
    let token = attached["controller_token"].as_str().unwrap().to_owned();
    assert!(token.starts_with("fire_ctl_"));
    assert_eq!(attached["attachment"]["revision"], 1);
    // A retry with the same key shows no token.
    let retried = serving.post(
        "/fire/v1/attachment",
        &admin,
        Some(&request),
        Some("fc8-attach-0000000001"),
    );
    assert_eq!(retried.status, 409, "{}", retried.body);
    assert!(!retried.body.contains("fire_ctl_"));
    // A second attach is refused on purpose.
    let second = serving.post(
        "/fire/v1/attachment",
        &admin,
        Some(&request),
        Some("fc8-attach-0000000002"),
    );
    assert_eq!(second.status, 409);
    assert_eq!(second.json()["error"]["reason"], "ALREADY_ATTACHED");

    let changed = serving.post(
        "/fire/v1/attachment/change",
        &admin,
        Some(&json!({ "labels": { "site": "lab-2" }, "policy": { "reboot": null } })),
        None,
    );
    assert_eq!(changed.status, 200, "{}", changed.body);
    let changed = changed.json();
    assert_eq!(changed["changed_by"], "admin");
    assert_eq!(changed["revision"], 2);
    assert_eq!(changed["labels"], json!({ "site": "lab-2" }));
    assert_eq!(changed["policy"]["reboot"]["source"], "settings");
    let by_controller = serving.post(
        "/fire/v1/attachment/change",
        &token,
        Some(&json!({ "telemetry_to_controller": false })),
        None,
    );
    assert_eq!(by_controller.status, 200, "{}", by_controller.body);
    assert_eq!(by_controller.json()["changed_by"], "controller");
    let refused = serving.post(
        "/fire/v1/attachment/change",
        &admin,
        Some(&json!({ "listen_extra": { "address": "8.8.8.8" } })),
        None,
    );
    assert_eq!(refused.status, 400);
    assert_eq!(refused.json()["error"]["reason"], "EXTRA_ADDRESS_REFUSED");

    // The page's session: it reads the attachment and changes nothing.
    let launch = serving
        .post("/fire/v1/launch-tokens", &admin, None, None)
        .json();
    let session = serving
        .post(
            "/fire/v1/sessions",
            launch["launch_token"].as_str().unwrap(),
            None,
            None,
        )
        .json();
    let session = session["session_token"].as_str().unwrap().to_owned();
    assert_eq!(serving.get("/fire/v1/attachment", &session).status, 200);
    let wrong = serving.post(
        "/fire/v1/attachment/change",
        "fire_adm_0000000000000000000000000000000000000000000000000000000000000000",
        Some(&json!({ "labels": {} })),
        None,
    );
    assert_eq!(wrong.status, 401);
    for (path, body, key) in [
        (
            "/fire/v1/attachment",
            Some(&request),
            Some("fc8-attach-0000000003"),
        ),
        (
            "/fire/v1/attachment/change",
            Some(&json!({ "labels": {} })),
            None,
        ),
        (
            "/fire/v1/attachment/controller-token",
            None,
            Some("fc8-rotate-000000001"),
        ),
        ("/fire/v1/attachment/detach", None, None),
    ] {
        let answer = serving.post(path, &session, body, key);
        assert_eq!(answer.status, 401, "{path}");
        assert_eq!(answer.body, wrong.body, "{path}: the one 401");
    }
    assert_eq!(
        serving.get("/fire/v1/attachment", &admin).json()["attached"],
        true
    );

    let lines = machine.fire(&["attachment", "log", "--json"]).json();
    let by: Vec<&str> = lines["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["by"].as_str().unwrap())
        .collect();
    assert_eq!(by, ["admin", "admin", "controller"]);
}

/// FC-9 over the local API: the old token is 401 at once, the new one works, and a retried
/// rotation is 409 and shows no token (D-F19-5, D-F19-7).
#[test]
fn fc_9_a_retried_rotation_over_the_api() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({}));
    let old = token_in(&token_file);
    let serving = machine.serve();
    assert_eq!(serving.get("/fire/v1/attachment", &old).status, 200);
    let rotated = serving.post(
        "/fire/v1/attachment/controller-token",
        &old,
        None,
        Some("fc9-rotate-000000001"),
    );
    assert_eq!(rotated.status, 201, "{}", rotated.body);
    let new = rotated.json()["controller_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_ne!(new, old);
    assert_eq!(serving.get("/fire/v1/status", &old).status, 401);
    assert_eq!(serving.get("/fire/v1/status", &new).status, 200);
    let again = serving.post(
        "/fire/v1/attachment/controller-token",
        &new,
        None,
        Some("fc9-rotate-000000001"),
    );
    assert_eq!(again.status, 409, "{}", again.body);
    assert!(!again.body.contains("fire_ctl_"));
    // A controller that lost its token rotates with the admin token.
    let by_admin = serving.post(
        "/fire/v1/attachment/controller-token",
        &machine.admin_token(),
        None,
        Some("fc9-rotate-000000002"),
    );
    assert_eq!(by_admin.status, 201);
    assert_eq!(serving.get("/fire/v1/status", &new).status, 401);
}

/// FC-12 over the local API: the keys the controller made are revoked and the person's are not,
/// the token is 401, and Fire still serves on loopback (D-F19-26).
#[test]
fn fc_12_detach_over_the_api() {
    let folder = tempfile::tempdir().unwrap();
    let (machine, token_file) = attached(folder.path(), &json!({}));
    let token = token_in(&token_file);
    let serving = machine.serve();
    let admin = machine.admin_token();
    let consumers = serving.post(
        "/fire/v1/keys",
        &token,
        Some(&json!({ "name": "consumers" })),
        Some("fc12-key-0000000001"),
    );
    assert_eq!(consumers.status, 201, "{}", consumers.body);
    let consumers = consumers.json()["key_id"].as_str().unwrap().to_owned();
    let person = serving.post(
        "/fire/v1/keys",
        &admin,
        Some(&json!({ "name": "laptop" })),
        Some("fc12-key-0000000002"),
    );
    assert_eq!(person.status, 201, "{}", person.body);
    let person = person.json()["key_id"].as_str().unwrap().to_owned();

    let detached = serving.post("/fire/v1/attachment/detach", &token, None, None);
    assert_eq!(detached.status, 200, "{}", detached.body);
    assert_eq!(detached.json()["attached"], false);
    assert_eq!(serving.get("/fire/v1/status", &token).status, 401);
    let keys = serving.get("/fire/v1/keys", &admin).json();
    let revoked = |id: &str| {
        keys["keys"]
            .as_array()
            .unwrap()
            .iter()
            .find(|k| k["key_id"] == id)
            .map(|k| k.get("revoked").is_some())
            .unwrap()
    };
    assert!(revoked(&consumers), "{keys}");
    assert!(!revoked(&person), "{keys}");
    // Fire keeps serving, and detaching twice reaches the same state.
    let again = serving.post("/fire/v1/attachment/detach", &admin, None, None);
    assert_eq!(again.status, 200);
    assert_eq!(again.json()["attached"], false);
    assert_eq!(serving.get("/fire/v1/status", &admin).status, 200);
    let lines = machine.fire(&["attachment", "log", "--json"]).json();
    let ops: Vec<&str> = lines["lines"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["op"].as_str().unwrap())
        .collect();
    assert_eq!(ops, ["attach", "detach"]);
}

/// FC-12, the extra listener's half (D-F19-26, A-F19-20): a detach closes it, and Fire still
/// serves on loopback.
#[test]
fn fc_12_the_extra_listener_closes_at_detach() {
    let folder = tempfile::tempdir().unwrap();
    let port = free_port("127.0.0.2");
    let (machine, token) = attached_with_extra(folder.path(), port);
    let serving = machine.serve();
    listener_said(&serving, &token, "listening");
    let detached = serving.post("/fire/v1/attachment/detach", &token, None, None);
    assert_eq!(detached.status, 200, "{}", detached.body);
    listener_said(&serving, &machine.admin_token(), "gone");
    // The watcher closes the socket after the file is gone: nothing answers there, soon.
    let address: std::net::SocketAddr = format!("127.0.0.2:{port}").parse().unwrap();
    let begun = std::time::Instant::now();
    while std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(1)).is_ok()
    {
        assert!(
            begun.elapsed() < std::time::Duration::from_secs(60),
            "the extra listener still answers after the detach"
        );
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(
        serving
            .get("/fire/v1/status", &machine.admin_token())
            .status,
        200
    );
}

/// A-F19-49 (D-F19-86): the machine's service registered over a root that `fire state init`
/// made gets the engines' account first, kept in the install record as an install's is.
#[test]
fn the_machines_service_makes_the_engines_account_before_it_registers() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("root");
    let standin = folder.path().join("machine");
    std::fs::create_dir_all(&standin).unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let machine = Machine::at(&placed.program, &root).with_standin(&standin);
    let init = machine.fire(&["state", "init", "--scope", "system", "--json"]);
    assert_eq!(init.code, 0, "{}", init.printed());
    let command = [
        "service",
        "install",
        "--scope",
        "system",
        "--no-start",
        "--json",
    ];
    // A busy root must stop the command before even the first change to the machine.
    let before = std::fs::read(root.join("fire.json")).unwrap();
    {
        let writer = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(root.join("lock"))
            .unwrap();
        writer.try_lock().unwrap();
        let busy = machine.fire(&command);
        assert_eq!(busy.code, 4, "{}", busy.printed());
        assert_eq!(std::fs::read(root.join("fire.json")).unwrap(), before);
        let acts = machine.acts();
        assert!(
            acts.iter()
                .all(|act| act["act"] != "make_engine_account" && act["act"] != "register"),
            "{acts:?}"
        );
    }
    let installed = machine.fire(&command);
    assert_eq!(installed.code, 0, "{}", installed.printed());
    let order: Vec<String> = machine
        .acts()
        .iter()
        .filter_map(|act| act["act"].as_str().map(str::to_owned))
        .filter(|act| ["make_engine_account", "register"].contains(&act.as_str()))
        .collect();
    assert_eq!(order, ["make_engine_account", "register"]);
    let record: Value =
        serde_json::from_str(&std::fs::read_to_string(root.join("fire.json")).unwrap()).unwrap();
    assert_eq!(record["engine_account"]["made"], true, "{record}");
}

/// A-F19-50 (D-F19-87): a root made for one person is not taken over by a command for the whole
/// machine: both refuse with exit 2 before anything changes.
#[test]
fn a_root_made_for_one_person_is_not_installed_for_the_whole_machine() {
    let folder = tempfile::tempdir().unwrap();
    let root = folder.path().join("root");
    let standin = folder.path().join("machine");
    std::fs::create_dir_all(&standin).unwrap();
    let placed = Placed::for_standin(&folder.path().join("prefix"), 10);
    let machine = Machine::at(&placed.program, &root).with_standin(&standin);
    let init = machine.fire(&["state", "init", "--scope", "user", "--json"]);
    assert_eq!(init.code, 0, "{}", init.printed());
    let record = std::fs::read_to_string(root.join("fire.json")).unwrap();
    let release = placed.release.to_str().unwrap();
    let install = ["install", "--scope", "system", "--method", "script"];
    let install = [
        &install[..],
        &["--release", release, "--unsigned", "--json"],
    ]
    .concat();
    for command in [
        &install[..],
        &["service", "install", "--scope", "system", "--json"],
    ] {
        let refused = machine.fire(command);
        assert_eq!(refused.code, 2, "{}", refused.printed());
        assert!(
            refused.printed().contains("was made for user scope"),
            "{}",
            refused.printed()
        );
    }
    assert_eq!(
        std::fs::read_to_string(root.join("fire.json")).unwrap(),
        record
    );
    let acts = machine.acts();
    assert!(
        acts.iter()
            .all(|act| act["act"] != "make_engine_account" && act["act"] != "register"),
        "{acts:?}"
    );
}

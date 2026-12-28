// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources and the workspace's (spec
//! F10, A-F10-2 and A-F10-3; D-F10-5, D-F10-6, D-F10-7).
//!
//! These are the tests that notice a rule being broken by someone who did not read the spec.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

fn workspace() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every `.rs` file under `folder`, with its path relative to `folder`, forward slashes.
fn rust_files(folder: &Path) -> Vec<(String, String)> {
    let mut files = Vec::new();
    let mut queue = vec![folder.to_path_buf()];
    while let Some(next) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(folder)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    files.sort();
    files
}

/// This crate's own sources.
fn sources() -> Vec<(String, String)> {
    let files = rust_files(&PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src"));
    assert!(
        files.len() >= 8,
        "the crate has at least eight source files"
    );
    files
}

/// The part of a file that is shipped: what comes before its unit tests.
fn shipped(text: &str) -> &str {
    text.split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code)
}

/// `text` without its comments: a rule about code is not broken by prose about it.
fn code_only(text: &str) -> String {
    text.lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Every string literal of `code`, without its quotes. Good enough for sources that hold no
/// raw strings with quotes inside, which the shipped part of this crate does not.
fn string_literals(code: &str) -> Vec<String> {
    let mut literals = Vec::new();
    let mut characters = code.chars().peekable();
    while let Some(character) = characters.next() {
        match character {
            // A character literal, so that `'"'` does not open a string.
            '\'' => {
                if characters.peek() == Some(&'\\') {
                    characters.next();
                }
                characters.next();
                if characters.peek() == Some(&'\'') {
                    characters.next();
                }
            }
            '"' => {
                let mut literal = String::new();
                while let Some(inside) = characters.next() {
                    match inside {
                        '"' => break,
                        '\\' => literal.extend(characters.next()),
                        other => literal.push(other),
                    }
                }
                literals.push(literal);
            }
            _ => {}
        }
    }
    literals
}

// ── unsafe code (D-F10-7) ────────────────────────────────────────────────────

/// The files that may call the operating system, per crate root.
fn check_unsafe(crate_folder: &str, allowed: &[&str]) {
    let folder = workspace().join(crate_folder).join("src");
    for (name, text) in rust_files(&folder) {
        let code = code_only(&text);
        if allowed.contains(&name.as_str()) {
            assert!(
                text.contains("#![allow(unsafe_code)]"),
                "{crate_folder}/src/{name} calls the system and must say so at the top"
            );
            let uses = code.matches("unsafe {").count();
            let reasons = text.matches("// SAFETY:").count();
            assert!(
                uses > 0,
                "{crate_folder}/src/{name} allows unsafe code and uses none"
            );
            assert!(
                reasons >= uses,
                "{crate_folder}/src/{name} has {uses} unsafe blocks and {reasons} reasons: \
                 every use says why it is sound"
            );
            continue;
        }
        assert!(
            !code.contains("unsafe"),
            "{crate_folder}/src/{name} uses unsafe code; that belongs in {allowed:?}"
        );
    }
}

#[test]
fn unsafe_is_in_os_only() {
    // `os/landlock.rs`: Linux's Landlock calls have no safe interface either; they are the
    // module's third file (spec F10, D-F10-66).
    check_unsafe(
        "crates/fire-engines",
        &["os/windows.rs", "os/unix.rs", "os/landlock.rs"],
    );
    // The stand-in engine is never shipped, and keeps the same rule: one module, with reasons.
    check_unsafe("crates/fire-standin-engine", &["os.rs"]);
}

// ── no engine knowledge (D-F10-6) ────────────────────────────────────────────

/// The names a real release gives its engines, families and models, read out of the compiled
/// indices rather than written here — writing them here would be the very thing this test
/// forbids.
fn names_of_a_real_release() -> BTreeSet<String> {
    let folder = workspace().join("crates/fire-types/tests/kb/edge-43/index");
    let models: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("models.json")).unwrap())
            .unwrap();
    let mut ids: Vec<&str> = Vec::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap());
        for file in model["artifacts"].as_array().unwrap() {
            for engine in file["engines"].as_array().unwrap() {
                ids.push(engine.as_str().unwrap());
            }
        }
    }
    // An id is `<type>.<slug>`; the slug is the name. A very short slug would match by
    // accident inside an ordinary word.
    let names: BTreeSet<String> = ids
        .iter()
        .filter_map(|id| id.split_once('.'))
        .map(|(_, slug)| slug.to_lowercase())
        .filter(|slug| slug.len() >= 4)
        .collect();
    assert!(
        names.len() >= 10,
        "the release names engines, families and models; found only {names:?}"
    );
    names
}

/// The system paths the crate may name. Each is a fact about an operating system.
const SYSTEM_PATHS: &[&str] = &[
    // macOS's sandbox tool, started by this path (`confine`, spec F10, D-F10-67); the socket
    // of its name resolver, which a confined program is refused; its per-user temporary
    // folders, which a step may write. And the empty device, which a confined step may write on
    // every system (D-F10-66).
    "/usr/bin/sandbox-exec",
    "/private/var/run/mDNSResponder",
    "/private/var/folders",
    "/dev/null",
    // The verified graphics probe's Linux DRM render device (D-F22-5).
    "/dev/dri/renderD{minor}",
    // The two folders every Unix system keeps its own programs in (`env`).
    "/usr/bin:/bin",
    // The process table's line for a child, on Linux (`os::unix`).
    "/proc/{leader}/stat",
    // The same line, what a process holds, and the program it runs, for a process named by
    // its id; and the kernel's table of processor time. All on Linux (`os::unix`).
    "/proc/{id}/stat",
    "/proc/{id}/status",
    "/proc/{id}/exe",
    "/proc/stat",
    // The kernel's two tables of TCP sockets, with each socket's owner, on Linux: who listens
    // on an external instance's port (`sockets`, spec F10, D-F10-130).
    "/proc/net/tcp",
    "/proc/net/tcp6",
];

/// The options of a system program the crate may name: macOS's sandbox tool's (D-F10-67).
const SYSTEM_OPTIONS: &[&str] = &["-p", "-D"];

#[test]
fn sources_hold_no_engine_option_route_or_pattern() {
    let names = names_of_a_real_release();
    let crate_folder = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    // No name of the release, in the sources or in the tests.
    for folder in ["src", "tests"] {
        for (name, text) in rust_files(&crate_folder.join(folder)) {
            let lowered = text.to_lowercase();
            for forbidden in &names {
                assert!(
                    !lowered.contains(forbidden),
                    "{folder}/{name} names `{forbidden}`, which is knowledge-base data"
                );
            }
        }
    }

    for (name, text) in sources() {
        let code = code_only(shipped(&text));
        for literal in string_literals(&code) {
            // An option of a program: a literal that begins with a dash. The macOS sandbox
            // tool's own two are a fact about the system (`confine`, D-F10-67).
            assert!(
                !literal.starts_with('-') || SYSTEM_OPTIONS.contains(&literal.as_str()),
                "src/{name} holds the option string `{literal}`"
            );
            // A route or an address: a literal that is a path or names a scheme or a host.
            assert!(
                !literal.starts_with('/') || SYSTEM_PATHS.contains(&literal.as_str()),
                "src/{name} holds the path `{literal}`; a route is a definition's"
            );
            for address in ["http:", "https:", "localhost", "127.0.0.1", "0.0.0.0"] {
                // The macOS profile language's word for the loopback address, as one literal
                // of `confine` (D-F10-67): what the profile allows, never where an engine is.
                if name == "confine.rs" && literal == "localhost" {
                    continue;
                }
                assert!(
                    !literal.contains(address),
                    "src/{name} holds the address `{literal}`"
                );
            }
        }
        // A port number: a number of two digits or more on a line that speaks of a port.
        for line in code
            .lines()
            .filter(|line| line.to_lowercase().contains("port"))
        {
            let mut before = ' ';
            let mut digits = 0;
            for character in line.chars().chain([' ']) {
                if character.is_ascii_digit() && (digits > 0 || !is_word(before)) {
                    digits += 1;
                } else {
                    assert!(
                        digits < 2 || is_word(character),
                        "src/{name} holds a number beside a port: `{}`",
                        line.trim()
                    );
                    digits = 0;
                }
                before = character;
            }
        }
    }

    // Nothing reads a line of a program's output for its meaning: the module that captures
    // it neither searches nor compares what it copies.
    let (_, log) = sources()
        .into_iter()
        .find(|(name, _)| name == "log.rs")
        .unwrap();
    let code = code_only(shipped(&log));
    for reading in [
        ".contains(",
        ".find(",
        ".starts_with(",
        ".ends_with(",
        "matches",
    ] {
        assert!(
            !code.contains(reading),
            "src/log.rs uses `{reading}` on what a program wrote"
        );
    }
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_'
}

/// The crates this one may depend on. A matcher, a runtime or a client added here is a
/// decision the spec takes first (D-F10-4, D-F10-6).
#[test]
fn the_dependencies_are_the_ones_the_spec_lists() {
    let manifest =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .unwrap();
    let found = dependencies(&manifest);
    let expected: BTreeMap<&str, Vec<&str>> = [
        (
            "dependencies",
            vec![
                "fire-net",
                "fire-probe",
                "fire-state",
                // The event files every state move is written to (D-F10-109).
                "fire-telemetry",
                "fire-types",
                "gethostname",
                "getrandom",
                "serde_json",
                "sha2",
                "thiserror",
            ],
        ),
        ("target.'cfg(windows)'.dependencies", vec!["windows"]),
        // `rustix`: the account's acts through handles opened without following a link (F19
        // D-F19-76), as the helper's held way has them.
        ("target.'cfg(unix)'.dependencies", vec!["libc", "rustix"]),
        ("dev-dependencies", vec!["fire-standin-engine", "tempfile"]),
    ]
    .into_iter()
    .collect();
    let found: BTreeMap<&str, Vec<&str>> = found
        .iter()
        .map(|(section, names)| (section.as_str(), names.iter().map(String::as_str).collect()))
        .collect();
    assert_eq!(found, expected);
}

/// The names in each dependency table of a manifest, sorted.
fn dependencies(manifest: &str) -> BTreeMap<String, Vec<String>> {
    let mut tables: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut section = String::new();
    for line in manifest.lines() {
        let line = line.trim();
        if let Some(name) = line
            .strip_prefix('[')
            .and_then(|rest| rest.strip_suffix(']'))
        {
            name.clone_into(&mut section);
        } else if section.ends_with("dependencies")
            && let Some((name, _)) = line.split_once('=')
            && !line.starts_with('#')
            && !line.starts_with('"')
        {
            tables
                .entry(section.clone())
                .or_default()
                .push(name.trim().to_owned());
        }
    }
    for names in tables.values_mut() {
        names.sort();
    }
    tables
}

/// Available and total memory have one reading, the probe's (D-F10-14, `AR-F02-1`): this
/// crate asks `fire_probe::system_memory` and names no counter of its own for them. And the
/// probes of an engine go through the loopback client and no other (`AR-F03-4`).
#[test]
fn memory_and_the_loopback_have_one_door_each() {
    let mut asks_the_probe = false;
    let mut asks_the_loopback = false;
    for (name, text) in sources() {
        let code = code_only(shipped(&text));
        for other in ["sysinfo", "meminfo", "MemAvailable", "GlobalMemoryStatus"] {
            assert!(
                !code.contains(other),
                "src/{name} reads system memory by `{other}`; the one reading is the probe's"
            );
        }
        asks_the_probe |= code.contains("fire_probe::system_memory");
        for other in ["ureq", "HttpClient", "TcpStream::connect("] {
            assert!(
                !code.contains(other),
                "src/{name} opens a connection by `{other}`; an engine is asked through \
                 `fire_net::loopback`"
            );
        }
        asks_the_loopback |= code.contains("loopback::ask(");
    }
    assert!(asks_the_probe && asks_the_loopback);
}

/// A process id comes from a file in one place: the function of the system-call module that
/// makes the three checks of D-F10-21, called by `reconcile` and by nothing else.
#[test]
fn a_process_id_is_read_from_a_record_in_one_place() {
    for (name, text) in sources() {
        let code = code_only(shipped(&text));
        let calls = code.matches("end_if_started_here(").count();
        match name.as_str() {
            // The definition, once per system, and its one caller.
            "os/windows.rs" | "os/unix.rs" | "reconcile.rs" => {
                assert_eq!(calls, 1, "src/{name}");
            }
            _ => assert_eq!(calls, 0, "src/{name} ends a process named by a record"),
        }
        if name != "reconcile.rs" && name != "record.rs" {
            assert!(
                !code.contains("read_pid("),
                "src/{name} reads a `pid.json`; only the reconciliation does"
            );
        }
    }
}

// ── a path alone is not a program (D-F10-5) ──────────────────────────────────

#[test]
fn a_verified_program_has_one_way_in() {
    let (_, text) = sources()
        .into_iter()
        .find(|(name, _)| name == "program.rs")
        .unwrap();
    let code = code_only(shipped(&text));
    let declared = code.split_once("pub struct VerifiedProgram {").unwrap();
    // Nothing above the type derives a way to make or copy one.
    let attributes = declared
        .0
        .rsplit_once("\n\n")
        .map_or(declared.0, |(_, last)| last);
    for derive in ["Clone", "Default", "Deserialize"] {
        assert!(
            !attributes.contains(derive),
            "a `VerifiedProgram` must not be made by `{derive}`"
        );
    }
    let fields = declared.1.split_once("\n}").unwrap().0;
    assert!(
        !fields.contains("pub "),
        "a `VerifiedProgram` with a public field can be built from a path"
    );
    assert_eq!(
        code.matches("Result<Self, VerifyError>").count(),
        1,
        "there is one function that makes a `VerifiedProgram`: the check"
    );
    assert_eq!(code.matches("Ok(Self {").count(), 1);
    assert!(!code.contains("impl From<") && !code.contains("impl Default"));
}

// ── who may start a program (D-F10-5, A-F10-2) ───────────────────────────────

/// The shipped sources that may name the standard library's process type, each with its
/// reason. The list is closed: a new use anywhere fails
/// `the_process_type_is_named_where_the_list_says_and_nowhere_else`, and so does an entry
/// that no longer uses it — the brain's own, once it has moved to the launcher.
const MAY_START_A_PROGRAM: &[(&str, &str)] = &[
    (
        "crates/fire-engines/src/launch.rs",
        "the one launcher: every program that came from an artifact (D-F10-5)",
    ),
    (
        "crates/fire-probe/src/os/macos.rs",
        "the probe's readers on macOS: the system's battery tool, by its full path",
    ),
    (
        "crates/fire-probe/src/isolate.rs",
        "the probe's Vulkan and Level Zero readers in a child: Fire's own executable, never an \
         artifact, with the person's environment so that the loader finds the same drivers, \
         ended at its deadline (spec F02, D-F02-57)",
    ),
    (
        "crates/fire-probe/src/tool.rs",
        "the probe's command-line fallbacks and the system's registry tool (`nvidia-smi`, \
         `rocminfo`, `ioreg`), each from its fixed place and never the search path, killed when \
         late (spec F02, D-F02-46)",
    ),
    (
        "apps/creator/src/drive.rs",
        "the USB Creator's read-only inventory on Windows using the system PowerShell from \
         the registered Windows directory and a fixed query (spec F23)",
    ),
    (
        "crates/fire-auth/src/loopback.rs",
        "the sign-in opens the system's browser",
    ),
    (
        "crates/fire-brain/src/local.rs",
        "the local brain's sidecar, until it is started through the launcher (AR-F07-1)",
    ),
    (
        "crates/fire-launch/src/main.rs",
        "the Windows launcher the per-user service starts: the `fire.exe` beside it and nothing \
         else, by absolute path, without a window (spec F17, D-F17-34)",
    ),
    (
        "crates/fire-update/src/service/mod.rs",
        "the per-user service's managers: the system's own tool (`systemctl`, `launchctl`, \
         `schtasks.exe`), each from its fixed place and never the search path, with fixed \
         arguments (spec F17, D-F17-34)",
    ),
    (
        "crates/fire-update/src/spawn.rs",
        "an update's preflight: the staged `fire` of a verified release, by absolute path, with \
         fixed arguments, ended at its deadline (spec F17, D-F17-39)",
    ),
    (
        "crates/fire-helper/src/sys/mod.rs",
        "the elevated helper: the system's own tools, an installer from its own checked copy, \
         and the helper itself behind the system's prompt. It may not link the launcher's crate \
         (spec F04, D-F04-72), so it starts them in one function of its own",
    ),
];

/// Crates that are never shipped, and so are outside the rule. The stand-in engine starts a
/// child of its own, which is what the containment tests are about, and asks the build tool
/// for its own program. `xtask` is release tooling (spec F17, D-F17-9): its release checks run
/// `git`, `cargo metadata` and the naming checker (spec F20, D-F20-11, D-F20-16).
const NEVER_SHIPPED: &[&str] = &["crates/fire-standin-engine", "crates/xtask"];

/// Whether `code` names the standard library's process type: `process::Command`, alone or in
/// a list of imports. The traits that extend it for one system are other names.
fn names_the_process_type(code: &str) -> bool {
    const MODULE: &str = "process::";
    let mut rest = code;
    while let Some(at) = rest.find(MODULE) {
        let after = &rest[at + MODULE.len()..];
        let named = if let Some(list) = after.strip_prefix('{') {
            list.split_once('}')
                .map_or(list, |(inside, _)| inside)
                .split(',')
                .any(|item| item.split_whitespace().next() == Some("Command"))
        } else {
            let word: String = after.chars().take_while(|c| is_word(*c)).collect();
            word == "Command"
        };
        if named {
            return true;
        }
        rest = after;
    }
    false
}

#[test]
fn the_process_type_is_named_where_the_list_says_and_nowhere_else() {
    let root = workspace();
    let mut found = BTreeSet::new();
    let mut crates = 0;
    for group in ["crates", "services", "apps"] {
        let Ok(members) = std::fs::read_dir(root.join(group)) else {
            continue;
        };
        for member in members {
            let member = member.unwrap().path();
            let name = format!("{group}/{}", member.file_name().unwrap().to_string_lossy());
            if NEVER_SHIPPED.contains(&name.as_str()) || !member.join("Cargo.toml").is_file() {
                continue;
            }
            crates += 1;
            // Shipped sources are under `src`: tests, examples and build scripts are not.
            for (file, text) in rust_files(&member.join("src")) {
                if names_the_process_type(&code_only(shipped(&text))) {
                    found.insert(format!("{name}/src/{file}"));
                }
            }
        }
    }
    assert!(
        crates >= 15,
        "the workspace has at least fifteen crates; saw {crates}"
    );
    let allowed: BTreeSet<String> = MAY_START_A_PROGRAM
        .iter()
        .map(|(file, _)| (*file).to_owned())
        .collect();
    let new: Vec<&String> = found.difference(&allowed).collect();
    assert!(
        new.is_empty(),
        "{new:?} start a program themselves. Every program from an artifact is started \
         through `fire_engines::launch` (spec F10, D-F10-5); the list of exceptions is closed."
    );
    let stale: Vec<&String> = allowed.difference(&found).collect();
    assert!(
        stale.is_empty(),
        "{stale:?} no longer name the process type: take them off the list, so that it stays \
         the list of what really starts a program"
    );
}

#[test]
fn the_check_for_the_process_type_sees_every_way_of_naming_it() {
    for named in [
        "use std::process::Command;",
        "use std::process::{Child, Command, Stdio};",
        "let c = std::process::Command::new(x);",
        "use std::process;\nprocess::Command::new(x)",
        "use std::{fs, process::{self, Command as Run}};",
    ] {
        assert!(names_the_process_type(named), "{named}");
    }
    for other in [
        "std::process::id()",
        "use std::process::ExitCode;",
        "use std::os::unix::process::CommandExt;",
        "use std::process::{Child, ExitStatus};",
        "fn contain<C: std::os::windows::process::CommandExt>(c: &mut C) {}",
    ] {
        assert!(!names_the_process_type(other), "{other}");
    }
}

// ── the stand-in engine is never shipped ─────────────────────────────────────

#[test]
fn the_stand_in_engine_is_in_no_shipped_crate() {
    const STANDIN: &str = "fire-standin-engine";
    let root = workspace();
    let own =
        std::fs::read_to_string(root.join("crates").join(STANDIN).join("Cargo.toml")).unwrap();
    assert!(
        own.contains("publish = false"),
        "the stand-in engine is never published"
    );

    let mut manifests = 0;
    for group in ["crates", "services", "apps"] {
        let Ok(members) = std::fs::read_dir(root.join(group)) else {
            continue;
        };
        for member in members {
            let member = member.unwrap().path();
            let Ok(manifest) = std::fs::read_to_string(member.join("Cargo.toml")) else {
                continue;
            };
            manifests += 1;
            for (section, names) in dependencies(&manifest) {
                assert!(
                    section == "dev-dependencies" || !names.iter().any(|name| name == STANDIN),
                    "{} depends on the stand-in engine in `[{section}]`: it may be a \
                     dependency of tests only",
                    member.display()
                );
            }
            // Release tooling and the binary's own crate do not so much as mention it in
            // their sources.
            let name = member.file_name().unwrap().to_string_lossy().into_owned();
            if name == "xtask" || name == "fire-cli" {
                for (file, text) in rust_files(&member.join("src")) {
                    // The crate's name, in either spelling, and nothing shorter: a word that
                    // only begins like it ("standing") is not a mention.
                    assert!(
                        !text.contains("fire_standin_engine")
                            && !text.contains("fire-standin-engine"),
                        "{name}/src/{file} mentions the stand-in engine"
                    );
                }
            }
            // Release tooling does not name it at all. The binary's crate names it as a
            // dependency of its tests, which the loop above holds to `[dev-dependencies]`:
            // that `fire serve` starts an engine is proven by running the built binary, and
            // only that crate's tests are given the binary (spec F12, D-F12-39).
            if name == "xtask" {
                assert!(
                    !manifest.contains(STANDIN),
                    "{name} names the stand-in engine"
                );
            }
        }
    }
    assert!(manifests >= 15, "saw only {manifests} manifests");
}

// ── being asked to end (D-F10-21, D-F12-50) ──────────────────────────────────

#[test]
fn the_handler_for_being_asked_to_end_sets_a_flag_and_is_registered_in_os_only() {
    let root = workspace();
    let source = |file: &str| std::fs::read_to_string(root.join(file)).unwrap();

    // The signal handler runs in the middle of whatever the program was doing. Its whole
    // body is one store to an atomic.
    let unix = source("crates/fire-engines/src/os/unix.rs");
    let opening = "extern \"C\" fn on_signal(_signal: libc::c_int) {";
    let body = unix.split(opening).nth(1).expect("the signal handler");
    let body = body.split("\n}").next().unwrap();
    let statements: Vec<&str> = body
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with("//"))
        .collect();
    assert_eq!(
        statements,
        ["crate::interrupt::ASKED.store(true, std::sync::atomic::Ordering::SeqCst);"],
        "the signal handler does more than set the flag"
    );

    // The console's handler is called on a thread of its own and may wait; it touches
    // the two flags, the clock and a sleep, and nothing of the program's work.
    let windows = source("crates/fire-engines/src/os/windows.rs");
    let opening = "extern \"system\" fn console_handler(kind: u32) -> windows::core::BOOL {";
    let body = windows.split(opening).nth(1).expect("the console handler");
    let body = body.split("\n}").next().unwrap();
    assert!(body.contains("ASKED.store(true") && body.contains("FINISHED.load("));
    for name in [
        "Supervisor",
        "shutdown",
        "stop(",
        "lock",
        "std::fs",
        "std::process",
        "print",
        "write",
        "alloc",
        "unwrap",
    ] {
        assert!(!body.contains(name), "the console handler names `{name}`");
    }

    // A handler is registered, and a process asked to end, in `os` and nowhere else of the
    // two crates that could; the module the program calls has no call into the system.
    for member in ["fire-engines", "fire-cli"] {
        for (file, text) in rust_files(&root.join("crates").join(member).join("src")) {
            if member == "fire-engines" && (file == "os/windows.rs" || file == "os/unix.rs") {
                continue;
            }
            for name in [
                "SetConsoleCtrlHandler",
                "sigaction",
                "libc::kill",
                "libc::signal",
            ] {
                assert!(!text.contains(name), "{member}/src/{file} names `{name}`");
            }
        }
    }
}

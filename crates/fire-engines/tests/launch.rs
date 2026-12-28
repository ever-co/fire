// SPDX-License-Identifier: Apache-2.0
//! The launcher, through real child processes (spec F10, A-F10-5, A-F10-6 for the
//! environment, and the launcher's part of D-F04-33): what a program is given, what is
//! refused before anything exists, and what is kept of its output.
//!
//! Every process started here is the stand-in engine, started through `fire_engines::launch`
//! and ended through the handle it returned.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::BTreeSet;
use std::path::Path;
use std::time::Duration;

use fire_engines::env::{EnvError, System};
use fire_engines::{Capture, LaunchError, Limits, Mismatch, VerifiedProgram, VerifyError, launch};
use fire_standin_engine::{REPORT_ENV, read_report};
use fire_types::service::{EndedBy, ExitPhase, StartClock, StartError};
use support::{Fixture, HOME, SOON, Watch, gone};

/// Starts the stand-in engine with `args` and `env`, waits for it to end by itself, and
/// returns what it says it was given.
fn reported(
    fixture: &Fixture,
    name: &str,
    args: &[&str],
    env: &[(&str, &str)],
) -> fire_standin_engine::Report {
    let report = fixture.path(&format!("runs/{name}/report"));
    let mut spec = fixture.spec(name, args);
    spec.env
        .insert(REPORT_ENV.to_owned(), report.to_string_lossy().into_owned());
    for (variable, value) in env {
        spec.env.insert((*variable).to_owned(), (*value).to_owned());
    }
    let mut child = fixture.launch(&spec);
    let exit = child.wait_or_end(SOON).unwrap();
    assert_eq!(
        exit.by,
        EndedBy::Itself,
        "the stand-in engine ends by itself"
    );
    assert_eq!(exit.code, Some(0));
    read_report(&report).expect("the stand-in engine wrote its report")
}

#[test]
fn the_child_gets_the_array_and_nothing_joined() {
    let (_root, fixture) = Fixture::new();
    let arguments = [
        "plain",
        "two words",
        "quote\"inside",
        "-leading-dash",
        "--",
        "%PATH%",
        "%USERPROFILE%",
        "^caret^",
        "a&b",
        "a|b>c<d",
        "trailing\\",
        "back\\\"slash",
        "\\\\",
        "",
        "tab\there",
        "'single'",
        "$HOME",
        "`echo`",
        "(paren)",
        "semi;colon",
        "ünï ✓",
        "\"",
        "\\\"",
        "a\\\\\"b c\" d",
        "last one",
    ];
    let report = reported(&fixture, "array", &arguments, &[]);
    assert_eq!(report.arguments, arguments);
}

#[test]
fn the_child_inherits_no_variable_of_the_test() {
    // This process has plenty of variables of its own: the build tool's, the user's shell's.
    for own in ["CARGO_MANIFEST_DIR", "PATH"] {
        assert!(std::env::var_os(own).is_some(), "{own}");
    }
    let (_root, fixture) = Fixture::new();
    let report = reported(&fixture, "environment", &[], &[("ITS_OWN_SETTING", "1")]);

    // Exactly the three parts of `fire_engines::env`, and what the launch itself stated.
    let host = System::HOST;
    let mut expected: BTreeSet<String> = [REPORT_ENV, "ITS_OWN_SETTING"]
        .iter()
        .map(|name| (*name).to_owned())
        .collect();
    expected.extend(
        host.machine_names()
            .iter()
            .filter(|name| std::env::var_os(name).is_some())
            .map(|name| (*name).to_owned()),
    );
    expected.extend(host.fixed().iter().map(|(name, _)| (*name).to_owned()));
    expected.extend(host.folders().iter().map(|(name, _)| (*name).to_owned()));
    let found: BTreeSet<String> = report.environment.keys().cloned().collect();
    assert_eq!(found, expected);
    assert_eq!(report.environment["ITS_OWN_SETTING"], "1");
}

#[test]
fn home_and_cache_are_inside_the_instance() {
    let (_root, fixture) = Fixture::new();
    let report = reported(&fixture, "folders", &[], &[]);
    let instance = fixture.path("runs/folders");
    for (name, inside) in System::HOST.folders() {
        let mut expected = instance.clone();
        expected.extend(inside.split('/'));
        assert_eq!(Path::new(&report.environment[*name]), expected, "{name}");
        assert!(expected.is_dir(), "{name}: the launcher makes the folder");
    }
    let working = report
        .working_folder
        .expect("the system says where it runs");
    assert_eq!(
        std::fs::canonicalize(working).unwrap(),
        std::fs::canonicalize(&instance).unwrap(),
        "the working folder is the instance's"
    );
}

#[test]
fn a_reserved_name_is_refused_before_anything_exists() {
    let (_root, fixture) = Fixture::new();
    for name in ["PATH", "LD_PRELOAD", "DYLD_LIBRARY_PATH", "home", "Temp"] {
        let mut spec = fixture.spec("reserved", &[]);
        spec.env.insert(name.to_owned(), "x".to_owned());
        let refused = launch(
            &fixture.dir,
            &fixture.lock,
            fixture.verify().unwrap(),
            &spec,
            &Limits::default(),
        )
        .unwrap_err();
        assert!(
            matches!(&refused, LaunchError::Environment(EnvError::Reserved { name: stated }) if stated == name),
            "{name}: {refused:?}"
        );
        assert_eq!(refused.start_error(), Some(StartError::EnvReserved));
    }
    assert!(
        !fixture.path("runs/reserved").exists(),
        "nothing was made for a launch that was refused"
    );

    let mut spec = fixture.spec("reserved", &["fine", "not\0fine"]);
    spec.env.clear();
    let refused = launch(
        &fixture.dir,
        &fixture.lock,
        fixture.verify().unwrap(),
        &spec,
        &Limits::default(),
    )
    .unwrap_err();
    assert!(
        matches!(refused, LaunchError::Argument { index: 1 }),
        "{refused:?}"
    );
    assert!(!fixture.path("runs/reserved").exists());
}

#[test]
fn a_path_alone_is_not_a_program() {
    let (_root, mut fixture) = Fixture::new();
    let verify = |fixture: &Fixture, program: &str| {
        VerifiedProgram::verify(&fixture.dir, &fixture.folder, &fixture.manifest, program)
    };

    // A real program under the state root that no manifest lists.
    let unlisted = format!("bin/unlisted{}", std::env::consts::EXE_SUFFIX);
    std::fs::copy(
        fixture.unpacked(&fixture.program),
        fixture.unpacked(&unlisted),
    )
    .unwrap();
    assert!(matches!(
        verify(&fixture, &unlisted),
        Err(VerifyError::NotListed { .. })
    ));

    // A file the manifest lists, and does not mark as a program.
    assert!(matches!(
        verify(&fixture, "notes.txt"),
        Err(VerifyError::NotExecutable { .. })
    ));

    // A manifest that points outside its folder is not followed there.
    let mut outside = fixture.entry(&fixture.program, true);
    outside.path = "../standin/".to_owned() + &fixture.program;
    fixture.manifest.files.push(outside.clone());
    assert!(matches!(
        verify(&fixture, &outside.path),
        Err(VerifyError::Path(_))
    ));
}

#[test]
fn a_program_changed_after_its_manifest_is_not_started() {
    // One byte of the program, with its size unchanged.
    let (_root, fixture) = Fixture::new();
    let program = fixture.unpacked(&fixture.program);
    let mut bytes = std::fs::read(&program).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&program, bytes).unwrap();
    let refused = fixture.verify().unwrap_err();
    assert!(refused.is_mismatch(), "{refused:?}");
    assert!(matches!(
        refused,
        VerifyError::Mismatch {
            why: Mismatch::Digest,
            ..
        }
    ));

    // Another file of the artifact, grown by a byte.
    let (_root, fixture) = Fixture::new();
    std::fs::write(
        fixture.unpacked("notes.txt"),
        "a second file of the artifact!\n",
    )
    .unwrap();
    assert!(matches!(
        fixture.verify().unwrap_err(),
        VerifyError::Mismatch { file, why: Mismatch::Size { expected: 30, found: 31 } } if file == "notes.txt"
    ));

    // Another file of the artifact, gone.
    let (_root, fixture) = Fixture::new();
    std::fs::remove_file(fixture.unpacked("notes.txt")).unwrap();
    assert!(matches!(
        fixture.verify().unwrap_err(),
        VerifyError::Mismatch {
            why: Mismatch::Missing,
            ..
        }
    ));

    // The program replaced by a folder of the same name.
    let (_root, fixture) = Fixture::new();
    std::fs::remove_file(fixture.unpacked(&fixture.program)).unwrap();
    std::fs::create_dir(fixture.unpacked(&fixture.program)).unwrap();
    assert!(matches!(
        fixture.verify().unwrap_err(),
        VerifyError::Mismatch {
            why: Mismatch::NotAFile,
            ..
        }
    ));
}

/// On Windows the checked file is held from the check until the process exists.
#[cfg(windows)]
#[test]
fn a_checked_program_cannot_be_written_until_it_is_used_or_dropped() {
    let (_root, fixture) = Fixture::new();
    let write = || {
        std::fs::OpenOptions::new()
            .write(true)
            .open(fixture.unpacked(&fixture.program))
    };
    let checked = fixture.verify().unwrap();
    assert!(write().is_err(), "the file is held while the check stands");
    assert!(
        std::fs::remove_file(fixture.unpacked(&fixture.program)).is_err(),
        "and cannot be removed"
    );
    drop(checked);
    assert!(write().is_ok(), "the hold ends with the check");
}

/// On Windows a script would be handed to the command interpreter, which reads arguments as
/// commands.
#[cfg(windows)]
#[test]
fn a_script_file_is_refused_whatever_the_manifest_says() {
    let (_root, mut fixture) = Fixture::new();
    for script in ["bin/run.cmd", "bin/RUN.BAT"] {
        std::fs::write(fixture.unpacked(script), "@echo off\r\n").unwrap();
        let listed = fixture.entry(script, true);
        fixture.manifest.files.push(listed);
        let refused =
            VerifiedProgram::verify(&fixture.dir, &fixture.folder, &fixture.manifest, script)
                .unwrap_err();
        assert!(
            matches!(refused, VerifyError::Interpreted { .. }),
            "{script}: {refused:?}"
        );
    }
}

#[test]
fn output_above_the_cap_is_cut_in_the_middle_and_says_so() {
    const LINE: u64 = 63; // "standin line 00000000 " and forty characters, with the line end
    const LINES: u64 = 1000;
    const KEEP: u64 = 4096;

    let (_root, fixture) = Fixture::new();
    let mut spec = fixture.spec("flood", &["--flood", "1000"]);
    spec.capture = Capture::Bounded { keep_bytes: KEEP };
    let mut child = fixture.launch(&spec);
    let exit = child.wait_or_end(SOON).unwrap();
    assert_eq!(exit.code, Some(0));

    let captured = child.captured().expect("the output was written out");
    assert!(captured.written);
    assert_eq!(captured.bytes, LINE * LINES);
    assert!(captured.dropped_bytes > 0);

    let log = fixture.log("flood");
    let lines: Vec<&str> = log.lines().collect();
    assert!(
        lines[0].starts_with("standin line 00000000 "),
        "{}",
        lines[0]
    );
    assert!(
        lines[lines.len() - 1].starts_with("standin line 00000999 "),
        "{}",
        lines[lines.len() - 1]
    );
    let note = format!(
        "[fire] {} bytes of output were dropped here",
        captured.dropped_bytes
    );
    let notes: Vec<&&str> = lines
        .iter()
        .filter(|line| line.starts_with("[fire]"))
        .collect();
    assert_eq!(notes.len(), 1);
    assert!(notes[0].starts_with(&note), "{}", notes[0]);

    // Half before the note and half after it, in whole lines; what is kept and what is
    // dropped are together what was written.
    let kept = (lines.len() - 1) as u64;
    assert_eq!(kept * LINE + captured.dropped_bytes, LINE * LINES);
    assert_eq!(kept, 2 * (KEEP / 2 / LINE));
    let at = lines
        .iter()
        .position(|line| line.starts_with("[fire]"))
        .unwrap() as u64;
    assert_eq!(at, KEEP / 2 / LINE);
}

#[test]
fn a_timeout_ends_the_wait_and_the_process() {
    let (_root, fixture) = Fixture::new();
    let watch = Watch::new();
    let spec = fixture.spec("timeout", &["--never-ready", "--hold", &watch.address()]);
    let mut child = fixture.launch(&spec);
    let held = watch.accept(1);

    // A wait that runs out does nothing to the process.
    assert_eq!(child.wait(Duration::from_millis(200)).unwrap(), None);
    assert!(
        support::answers(&held["engine"]),
        "the wait that ran out ended the process"
    );

    let exit = child.wait_or_end(Duration::from_millis(200)).unwrap();
    assert_eq!(exit.by, EndedBy::Fire);
    assert_eq!(
        exit.code, None,
        "a process Fire ended has no code, and not nought"
    );
    assert!(gone(&held["engine"], Duration::from_secs(5)));

    // Ending what has ended changes nothing.
    assert_eq!(child.end().unwrap(), exit);
    assert_eq!(child.poll().unwrap(), Some(exit));
}

#[test]
fn an_exit_is_reported_as_the_system_gave_it() {
    let (_root, fixture) = Fixture::new();
    let spec = fixture.spec(
        "exit",
        &["--print", "about to stop", "--exit-while-loading", "7"],
    );
    let mut child = fixture.launch(&spec);

    assert_ne!(child.id(), 0);
    let started = child
        .started()
        .expect("the system says when it was created");
    let clock = if cfg!(windows) {
        StartClock::WindowsFiletime
    } else if cfg!(target_os = "macos") {
        StartClock::UnixMicros
    } else {
        StartClock::LinuxBootTicks
    };
    assert_eq!(started.clock, clock);
    assert!(started.ticks > 0);
    assert_eq!(
        child.started(),
        Some(started),
        "an identity does not change"
    );

    let exit = child.wait(SOON).unwrap().expect("it ends by itself");
    assert_eq!(exit.code, Some(7));
    assert_eq!(exit.signal, None);
    assert_eq!(exit.by, EndedBy::Itself);
    assert!(fixture.log("exit").contains("about to stop"));

    let report = exit.into_report(ExitPhase::Starting, child.log(), Vec::new());
    assert_eq!(report.code, Some(7));
    assert_eq!(report.log, "runs/exit/logs/output.log");
    assert_eq!(report.fixes, Vec::new());
}

#[test]
fn output_goes_through_the_redactor_into_the_log() {
    let (_root, fixture) = Fixture::new();
    let line = format!(
        "reading {HOME}{}models with Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345",
        std::path::MAIN_SEPARATOR
    );
    let spec = fixture.spec("redacted", &["--print", &line, "--print", "a plain line"]);
    let mut child = fixture.launch(&spec);
    child.wait_or_end(SOON).unwrap();

    let log = fixture.log("redacted");
    assert!(log.contains("a plain line"), "{log}");
    assert!(log.contains("models"), "{log}");
    assert!(
        !log.contains("someone"),
        "the home folder is in the log: {log}"
    );
    assert!(
        !log.contains("abcdefghijklmnop"),
        "the token is in the log: {log}"
    );
}

#[test]
fn a_second_launch_adds_to_the_log_and_needs_a_new_check() {
    let (_root, fixture) = Fixture::new();
    for line in ["first", "second"] {
        // `launch` uses the check up: each start is checked again (D-F10-10).
        let mut child = fixture.launch(&fixture.spec("twice", &["--print", line]));
        child.wait_or_end(SOON).unwrap();
    }
    assert_eq!(fixture.log("twice"), "first\nsecond\n");
}

/// What a step started with `args`, confined as a `run` step is, said on its output. Only the
/// systems with a test of a step's confinement below use it.
#[cfg(any(windows, target_os = "linux"))]
fn as_a_step(
    fixture: &Fixture,
    name: &str,
    args: &[&str],
) -> (String, fire_types::confine::Confinement) {
    let mut spec = fixture.spec(name, args);
    spec.confine = fire_engines::Confine::Step;
    let mut child = fixture.launch(&spec);
    let exit = child.wait_or_end(SOON).unwrap();
    assert_eq!((exit.by, exit.code), (EndedBy::Itself, Some(0)));
    let confinement = child.confinement().clone();
    drop(child);
    (fixture.log(name), confinement)
}

/// A-F10-29: on Windows a step runs at low integrity, and writes inside its working folder —
/// in the folders the environment points into it too — and not in a folder beside it.
#[cfg(windows)]
#[test]
fn a_step_at_low_integrity_writes_inside_its_folder_and_not_beside_it() {
    use fire_standin_engine::{NOT_WRITTEN, WROTE};
    use fire_types::confine::{ConfineNote, Sandbox};

    let (_root, fixture) = Fixture::new();
    let inside = fixture.path("runs/low/inside.txt");
    let (_, home) = System::HOST.folders()[0];
    let deeper = fixture.path(&format!("runs/low/{home}/deeper.txt"));
    std::fs::create_dir_all(fixture.path("beside")).unwrap();
    let beside = fixture.path("beside/outside.txt");
    let (inside_text, deeper_text, beside_text) = (
        inside.to_string_lossy().into_owned(),
        deeper.to_string_lossy().into_owned(),
        beside.to_string_lossy().into_owned(),
    );
    let (log, confinement) = as_a_step(
        &fixture,
        "low",
        &[
            "--write",
            "inside",
            &inside_text,
            "--write",
            "deeper",
            &deeper_text,
            "--write",
            "beside",
            &beside_text,
        ],
    );
    assert_eq!(confinement.writes, Sandbox::LowIntegrity);
    assert_eq!(confinement.network, Sandbox::None);
    assert!(
        confinement
            .notes
            .contains(&ConfineNote::NetworkNotOnThisSystem)
    );
    assert!(log.contains(&format!("{WROTE}inside")), "{log}");
    assert!(log.contains(&format!("{WROTE}deeper")), "{log}");
    assert!(log.contains(&format!("{NOT_WRITTEN}beside")), "{log}");
    assert!(inside.is_file() && deeper.is_file());
    assert!(!beside.exists());
}

/// The system's own tool for access lists. The test changes only folders it made itself.
#[cfg(windows)]
fn access_tool() -> std::process::Command {
    let system = std::env::var_os("SystemRoot").expect("Windows names its folder");
    std::process::Command::new(Path::new(&system).join("System32").join("icacls.exe"))
}

/// Gives `folder`, which the test made and so owns, exactly the access `grants`, inherited by
/// what is made below it and nothing from above.
#[cfg(windows)]
fn restrict(folder: &Path, grants: &[&str]) {
    let done = access_tool()
        .arg(folder)
        .args(["/inheritance:r", "/grant:r"])
        .args(grants)
        .arg("/Q")
        .output()
        .unwrap();
    assert!(done.status.success(), "{done:?}");
}

/// What a second volume's root gives every signed-in account by default: modify, and not the
/// right to change the owner, which setting a label needs. SYSTEM and the Administrators group
/// have full control. The account is not named, so it has only what the group gives it — and,
/// as the folder's owner, the right to change the access list.
#[cfg(windows)]
const SECOND_VOLUME: [&str; 3] = [
    "*S-1-5-11:(OI)(CI)M",
    "*S-1-5-18:(OI)(CI)F",
    "*S-1-5-32-544:(OI)(CI)F",
];

/// A-F10-39 (D-F10-86): a state root on which the account may modify and not label — as on a
/// second volume — still runs a step at low integrity, confined. Labelling a folder there as
/// it is, which is all the launcher did before, is refused by the system; the launcher gives
/// the step's folder its own access list first.
#[cfg(windows)]
#[test]
fn a_step_is_confined_where_the_account_may_modify_and_not_label() {
    use fire_standin_engine::{NOT_WRITTEN, WROTE};
    use fire_types::confine::Sandbox;

    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    std::fs::create_dir(&root).unwrap();
    restrict(&root, &SECOND_VOLUME);

    // What failed before: a folder made there cannot be labelled as it is.
    let plain = root.join("plain");
    std::fs::create_dir(&plain).unwrap();
    let labelled = access_tool()
        .arg(&plain)
        .args(["/setintegritylevel", "(OI)(CI)low"])
        .output()
        .unwrap();
    assert!(
        !labelled.status.success(),
        "the account was not to be allowed to label a folder here: {labelled:?}"
    );

    let fixture = Fixture::at(&root);
    let inside = fixture.path("runs/second/inside.txt");
    let beside = fixture.path("plain/outside.txt");
    let (inside_text, beside_text) = (
        inside.to_string_lossy().into_owned(),
        beside.to_string_lossy().into_owned(),
    );
    let (log, confinement) = as_a_step(
        &fixture,
        "second",
        &[
            "--write",
            "inside",
            &inside_text,
            "--write",
            "beside",
            &beside_text,
        ],
    );
    assert_eq!(confinement.writes, Sandbox::LowIntegrity);
    assert!(log.contains(&format!("{WROTE}inside")), "{log}");
    assert!(log.contains(&format!("{NOT_WRITTEN}beside")), "{log}");
    assert!(inside.is_file());
    assert!(!beside.exists());
}

/// A-F10-39 (D-F10-87): a folder whose owner may not change its access list cannot be
/// labelled; the step is refused as `CONFINEMENT_UNAVAILABLE` with what the folder lacks, and
/// the program is never started — not confined, and not unconfined either.
#[cfg(windows)]
#[test]
fn a_folder_that_cannot_be_labelled_refuses_the_step_and_says_what_it_lacks() {
    use fire_engines::confine::FolderLack;

    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    std::fs::create_dir(&root).unwrap();
    // The owner's own entry, which takes the owner's implied right to change the access list
    // away and leaves it only what the entry says: modify.
    let mut grants = vec!["*S-1-3-4:(OI)(CI)M"];
    grants.extend(SECOND_VOLUME);
    restrict(&root, &grants);

    let fixture = Fixture::at(&root);
    let written = fixture.path("runs/refused/written.txt");
    let mut spec = fixture.spec(
        "refused",
        &["--write", "inside", &written.to_string_lossy()],
    );
    spec.confine = fire_engines::Confine::Step;
    let refused = launch(
        &fixture.dir,
        &fixture.lock,
        fixture.verify().unwrap(),
        &spec,
        &Limits::default(),
    )
    .expect_err("the step is not started");
    match &refused {
        LaunchError::Unconfinable {
            folder,
            lack,
            system,
        } => {
            assert_eq!(folder, &spec.folder);
            assert_eq!(*lack, FolderLack::ChangeAccess);
            assert_eq!(*system, Some(5), "the system's own refusal");
        }
        other => panic!("not the folder's lack: {other:?}"),
    }
    assert_eq!(refused.system_code(), Some(5));
    let said = refused.to_string();
    assert!(said.contains(spec.folder.as_str()), "{said}");
    assert!(
        said.contains("WRITE_DAC") && said.contains("--state-dir"),
        "{said}"
    );
    assert!(!written.exists(), "the program ran");
}

/// A-F10-27, the half that applies Landlock (Linux): a step writes inside its working folder
/// and not beside it, and opens no TCP connection — or, on a kernel that cannot say so, the
/// confinement says what it could not do and nothing claims otherwise.
#[cfg(target_os = "linux")]
#[test]
fn a_step_under_landlock_writes_inside_its_folder_and_connects_nowhere() {
    use fire_engines::confine::NETWORK_ABI;
    use fire_standin_engine::{CONNECTED, NOT_CONNECTED, NOT_WRITTEN, WROTE};
    use fire_types::confine::{ConfineNote, Sandbox};

    let (_root, fixture) = Fixture::new();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let out = listener.local_addr().unwrap().to_string();
    let inside = fixture.path("runs/landlock/inside.txt");
    std::fs::create_dir_all(fixture.path("beside")).unwrap();
    let beside = fixture.path("beside/outside.txt");
    let (inside_text, beside_text) = (
        inside.to_string_lossy().into_owned(),
        beside.to_string_lossy().into_owned(),
    );
    let (log, confinement) = as_a_step(
        &fixture,
        "landlock",
        &[
            "--write",
            "inside",
            &inside_text,
            "--write",
            "beside",
            &beside_text,
            "--connect",
            "out",
            &out,
        ],
    );
    let abi = confinement.landlock_abi.expect("Linux reads the version");
    assert!(log.contains(&format!("{WROTE}inside")), "{log}");
    if abi == 0 {
        assert_eq!(confinement.writes, Sandbox::None);
        assert!(
            confinement
                .notes
                .contains(&ConfineNote::LandlockUnavailable)
        );
        return;
    }
    assert_eq!(confinement.writes, Sandbox::Landlock);
    assert!(log.contains(&format!("{NOT_WRITTEN}beside")), "{log}");
    assert!(!beside.exists());
    if abi >= NETWORK_ABI {
        assert_eq!(confinement.network, Sandbox::Landlock);
        assert!(log.contains(&format!("{NOT_CONNECTED}out")), "{log}");
    } else {
        assert!(confinement.notes.contains(&ConfineNote::LandlockNoNetwork));
        assert!(log.contains(&format!("{CONNECTED}out")), "{log}");
    }
}

/// A launch that asks for nothing is confined by nothing, and says that it was not asked.
#[test]
fn a_launch_that_asks_for_nothing_says_so() {
    use fire_types::confine::{ConfineNote, Sandbox};

    let (_root, fixture) = Fixture::new();
    let spec = fixture.spec("nothing", &[]);
    let mut child = fixture.launch(&spec);
    child.wait_or_end(SOON).unwrap();
    let confinement = child.confinement();
    assert_eq!(
        (confinement.network, confinement.writes),
        (Sandbox::None, Sandbox::None)
    );
    assert!(confinement.notes.contains(&ConfineNote::NotAsked));
}

// ── the account a child is started as, and its groups (spec F10, D-F10-113; F19 A-F19-39) ──

/// The test's own user and group, as the system says them.
#[cfg(unix)]
#[allow(unsafe_code)]
fn own_ids() -> (u32, u32) {
    // SAFETY: the two calls take no argument and cannot fail.
    unsafe { (libc::getuid(), libc::getgid()) }
}

/// How the stand-in engine is started as `run_as` for the test called `name`, and where it
/// writes its report when it runs.
#[cfg(unix)]
fn spec_as(
    fixture: &Fixture,
    name: &str,
    run_as: fire_engines::RunAs,
) -> (fire_engines::LaunchSpec, std::path::PathBuf) {
    let report = fixture.path(&format!("runs/{name}/report"));
    let mut spec = fixture.spec(name, &[]);
    spec.env
        .insert(REPORT_ENV.to_owned(), report.to_string_lossy().into_owned());
    spec.run_as = Some(run_as);
    (spec, report)
}

/// A-F19-39 (D-F10-113): a start as the test's own account changes nothing of who the child is,
/// so it goes on where the system lets an ordinary account set no groups; the child keeps its
/// parent's, as it would without the account.
#[cfg(unix)]
#[test]
fn a_start_as_the_tests_own_account_goes_on_where_groups_cannot_be_set() {
    let (_root, fixture) = Fixture::new();
    let (uid, gid) = own_ids();
    let own = fire_engines::RunAs {
        uid,
        gid,
        name: "engines",
        groups: [None; 2],
    };
    let (spec, report) = spec_as(&fixture, "own", own);
    let mut child = fixture.launch(&spec);
    let exit = child.wait_or_end(SOON).unwrap();
    assert_eq!((exit.by, exit.code), (EndedBy::Itself, Some(0)));
    assert!(read_report(&report).is_some(), "the program ran");
}

/// A-F19-39 (D-F10-113): where the system lets the test set no groups, a start that would
/// change who the child is — a group to give, another group, another user — is refused with the
/// system's own code, and the program never runs. As an ordinary account: the administrator may
/// set them, and the pipeline's container phase proves this side against the kernel's refusal
/// (`in_a_container_a_start_whose_groups_the_kernel_refuses_changes_no_user`).
#[cfg(unix)]
#[test]
fn a_start_that_would_change_who_the_child_is_is_refused_where_groups_cannot_be_set() {
    let (uid, gid) = own_ids();
    if uid == 0 {
        println!("the test runs as the administrator, who may set groups: nothing is asserted");
        return;
    }
    let (_root, fixture) = Fixture::new();
    let own = fire_engines::RunAs {
        uid,
        gid,
        name: "engines",
        groups: [None; 2],
    };
    let changes = [
        (
            "a-group-to-give",
            fire_engines::RunAs {
                groups: [Some(gid), None],
                ..own
            },
        ),
        (
            "another-group",
            fire_engines::RunAs {
                gid: gid.wrapping_add(1),
                ..own
            },
        ),
        (
            "another-user",
            fire_engines::RunAs {
                uid: uid.wrapping_add(1),
                ..own
            },
        ),
    ];
    for (name, run_as) in changes {
        let (spec, report) = spec_as(&fixture, name, run_as);
        let refused = launch(
            &fixture.dir,
            &fixture.lock,
            fixture.verify().unwrap(),
            &spec,
            &Limits::default(),
        )
        .err()
        .unwrap_or_else(|| panic!("{name}: the start was not refused"));
        assert_eq!(
            refused.start_error(),
            Some(StartError::SpawnRefused),
            "{name}"
        );
        assert_eq!(refused.system_code(), Some(libc::EPERM), "{name}");
        assert!(!report.exists(), "{name}: the program never ran");
    }
}

/// Takes from the calling thread the right to set groups (`CAP_SETGID`), in effect and for good,
/// and leaves every other right as it is. Linux keeps the rights of each thread apart, and a
/// child is made from the thread that starts it.
#[cfg(target_os = "linux")]
#[allow(unsafe_code)]
fn give_up_setting_groups() {
    /// The header of the two calls: the version of the sets, and the thread (nought: this one).
    #[repr(C)]
    struct Header {
        version: u32,
        pid: libc::c_int,
    }
    /// One half of a thread's rights, 32 of them.
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct Set {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    /// `_LINUX_CAPABILITY_VERSION_3`: two sets of 32 rights each.
    const VERSION: u32 = 0x2008_0522;
    /// `CAP_SETGID`.
    const SET_GROUPS: u32 = 6;

    let mut header = Header {
        version: VERSION,
        pid: 0,
    };
    let mut sets = [Set::default(); 2];
    // SAFETY: `header` and `sets` are live places of the layout this version of the call
    // documents, a header and two sets, which the call fills.
    let read = unsafe { libc::syscall(libc::SYS_capget, &raw mut header, sets.as_mut_ptr()) };
    assert_eq!(read, 0, "{}", std::io::Error::last_os_error());
    sets[0].effective &= !(1 << SET_GROUPS);
    sets[0].permitted &= !(1 << SET_GROUPS);
    // SAFETY: as above; the call reads the two places and changes the calling thread alone.
    let written = unsafe { libc::syscall(libc::SYS_capset, &raw const header, sets.as_ptr()) };
    assert_eq!(written, 0, "{}", std::io::Error::last_os_error());
    // The kernel now refuses this thread what a start as an account asks first. It is asked
    // directly: the C library's own call would ask it of every thread of the process.
    // SAFETY: no list is passed, and the call touches no memory of this process.
    let refused = unsafe {
        libc::syscall(
            libc::SYS_setgroups,
            0_usize,
            std::ptr::null::<libc::gid_t>(),
        )
    };
    let error = std::io::Error::last_os_error();
    assert_eq!((refused, error.raw_os_error()), (-1, Some(libc::EPERM)));
}

/// A-F19-39 (D-F10-113), as root in the pipeline's Linux container (`scripts/demo-m8-linux.sh
/// container`, after `fire install --scope system` made the account): from a thread that has
/// given up the right to set groups and kept the right to set the user — what a user namespace
/// that denies `setgroups` leaves an administrator — a start as root itself goes on; a start as
/// `ever-fire` is refused with `EPERM` and its program never runs, with the account's own group
/// and also in root's own group with no group to give, which is all the kernel would still
/// allow; and a plain change of user from the same thread still succeeds. It is the groups the
/// kernel refused, and no process ran as `ever-fire` in root's groups.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "as root, after the system install made the engines' account: run by scripts/demo-m8-linux.sh container (FIRE_DEMO_PHASE=container)"]
#[allow(unsafe_code)]
fn in_a_container_a_start_whose_groups_the_kernel_refuses_changes_no_user() {
    use std::os::unix::process::CommandExt;

    use fire_engines::EngineAccount;

    if std::env::var("FIRE_DEMO_PHASE").ok().as_deref() != Some("container") {
        println!("FIRE_DEMO_PHASE is not container: nothing is done");
        return;
    }
    let (uid, gid) = own_ids();
    assert_eq!((uid, gid), (0, 0), "this test runs as root");
    let account = fire_engines::SystemAccount
        .find()
        .unwrap()
        .expect("the system install made the engines' account");
    let starts = fire_engines::SystemAccount
        .starts_as(&account)
        .expect("the system's account gives a child its ids");
    println!("the account: {account:?}; a child of it: {starts:?}");
    let (_root, fixture) = Fixture::new();

    give_up_setting_groups();
    println!("this thread may no longer set groups: the kernel says EPERM");

    // As root itself with no group to give, nothing of the child changes: the refusal is let
    // through, and the program runs.
    let itself = fire_engines::RunAs {
        uid,
        gid,
        name: "root",
        groups: [None; 2],
    };
    let (spec, report) = spec_as(&fixture, "as-itself", itself);
    let mut child = fixture.launch(&spec);
    let exit = child.wait_or_end(SOON).unwrap();
    assert_eq!((exit.by, exit.code), (EndedBy::Itself, Some(0)));
    assert!(read_report(&report).is_some(), "the program ran");
    println!("as root itself: started, and ended by itself");

    // As the engines' account the refusal ends the start: as `starts_as` gives it, and with
    // its user alone — root's own group, no group to give — which the kernel would allow.
    let its_user_alone = fire_engines::RunAs {
        gid,
        groups: [None; 2],
        ..starts
    };
    for (name, run_as) in [
        ("as-the-account", starts),
        ("as-its-user-alone", its_user_alone),
    ] {
        let (spec, report) = spec_as(&fixture, name, run_as);
        let refused = launch(
            &fixture.dir,
            &fixture.lock,
            fixture.verify().unwrap(),
            &spec,
            &Limits::default(),
        )
        .err()
        .unwrap_or_else(|| panic!("{name}: the start was not refused"));
        assert_eq!(
            refused.start_error(),
            Some(StartError::SpawnRefused),
            "{name}"
        );
        assert_eq!(refused.system_code(), Some(libc::EPERM), "{name}");
        assert!(!report.exists(), "{name}: the program never ran");
        println!("{name}: refused, {refused}");
    }

    // The same thread may still change a child's user: it is the groups that were refused.
    let user = account.uid;
    let mut plain = std::process::Command::new("/bin/sh");
    plain.args(["-c", "exit 0"]);
    // SAFETY: the closure runs in the new process between the fork and the program. It makes
    // one system call and reads the error number, allocates nothing and takes no lock.
    unsafe {
        plain.pre_exec(move || {
            if libc::setuid(user) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let status = plain.status().unwrap();
    assert!(status.success(), "{status}");
    println!("a plain change of user to {user} from this thread: {status}");
}

// SPDX-License-Identifier: Apache-2.0
//! The helper over a release signed in the test and a system kept in memory (spec F04,
//! A-F04-31 and A-F04-32). Nothing here elevates, installs, changes a setting or restarts the
//! machine the tests run on: every effect goes to [`FakeSystem`], and the ledger is a folder of
//! the test's own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fire_helper::{Call, FakeSystem, Handled, Helper, HelperLimits, Ledger, RESTART_NEEDED};
use fire_kb::TrustedKeys;
use fire_kb::test_support::{BundleBuilder, NOW, TestKey, sample_files};
use fire_recipe::{digest, read, resolve_step};
use fire_types::action::{Binding, Origin, ParamValue};
use fire_types::helper::{HelperOp, HelperRequest, LedgerEvent};
use fire_types::kb::IndexName;
use fire_types::kb::{RecipeEntry, SignerRole};
use fire_types::recipe::{OsSetting, Package, ParamSource, PkgManager, SettingValue};
use fire_types::undo::BeforeState;
use fire_types::{ActionCode, Channel, RunId, StepKind, StepPhase, StepRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const RECIPE: &str = "driver.example/install";
const INSTALLER: &str = "example.installer";
const INSTALLER_BYTES: &[u8] = b"an installer's bytes";
const RELEASE: u64 = 7;

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    bytes.iter().fold(String::new(), |mut out, byte| {
        let _ = write!(out, "{byte:02x}");
        out
    })
}

fn provenance() -> Value {
    json!({ "status": "derived",
            "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }] })
}

/// A made-up recipe with one step of each elevated kind, and one a user may do as themselves.
fn recipe() -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": RECIPE, "subject": "driver.example", "verb": "install",
        "summary": "Install the made-up runtime.",
        "params": {
            "level": { "type": "int", "range": { "min": 1, "max": 3 }, "default": 2, "from": "user" }
        },
        "variants": [{
            "id": "any", "when": { "fact": "os.family", "eq": "linux" },
            "priority": 50, "provenance": provenance(),
            "steps": [
                { "id": "packages", "kind": "pkg", "manager": "apt",
                  "packages": [{ "name": "example-runtime", "version": "1.2-1" }] },
                { "id": "tuning", "kind": "os_setting", "setting": "sysctl",
                  "key": "vm.example", "value": 5 },
                { "id": "own", "kind": "os_setting", "setting": "user_env",
                  "key": "EXAMPLE_HOME", "value": "here" },
                { "id": "setup", "kind": "installer", "artifact": INSTALLER,
                  "args": ["--quiet", "{level}"],
                  "exit_codes": { "ok": [0], "reboot_required": [3010], "retry": [1618] } },
                { "id": "restart", "kind": "reboot", "reason": "reason.example" }
            ],
            "rollback": "auto"
        }]
    })
}

fn index(name: IndexName, items: Value) -> Vec<u8> {
    serde_json::to_vec(
        &json!({ "schema": "ever-fire/kb@1", "index": name.as_str(), "items": items }),
    )
    .unwrap()
}

fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = sample_files();
    let entry = json!({
        "path": "drivers/example/recipes/install.yaml", "recipe": recipe(), "safety": "S4",
        "consent": [],
        "variants": [{ "id": "any", "safety": "S4", "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    });
    files.insert(
        IndexName::Recipes.bundle_path(),
        index(IndexName::Recipes, json!([entry])),
    );
    let pin = json!({
        "id": INSTALLER, "kind": "driver-installer",
        "urls": ["https://example.org/installer.deb"], "format": "deb",
        "bytes": INSTALLER_BYTES.len(), "sha256": hex(&Sha256::digest(INSTALLER_BYTES)),
        "licence": "MIT", "supply_chain": "hashed-archive",
        "restricted": "none", "requires_acceptance": false, "gated": false
    });
    files.insert(
        IndexName::Artifacts.bundle_path(),
        index(
            IndexName::Artifacts,
            json!([{ "group": "example", "pin": pin, "bundle_path": null }]),
        ),
    );
    files
}

/// A state root with the release on disk as the knowledge-base client leaves it, and the
/// stored installer.
struct Root {
    _dir: tempfile::TempDir,
    path: PathBuf,
    keys: TrustedKeys,
}

fn root_with(files: &BTreeMap<String, Vec<u8>>, change: impl Fn(&Path)) -> Root {
    let mut builder = BundleBuilder::new().release(RELEASE);
    builder.files = files.clone();
    let bundle = builder.build();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("root");
    let release = path.join("kb/releases").join(RELEASE.to_string());
    for (name, bytes) in files {
        let at = release.join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    std::fs::write(release.join("manifest.json"), &bundle.manifest_bytes).unwrap();
    std::fs::write(
        release.join("manifest.json.minisig"),
        &bundle.signature_text,
    )
    .unwrap();
    let stored = path.join("store/installer.deb");
    std::fs::create_dir_all(stored.parent().unwrap()).unwrap();
    std::fs::write(stored, INSTALLER_BYTES).unwrap();
    change(&path);
    Root {
        _dir: dir,
        path,
        keys: bundle.keys,
    }
}

fn root() -> Root {
    root_with(&files(), |_| {})
}

fn run_id() -> RunId {
    "run_01JD3W5N8Q0000000000000002".parse().unwrap()
}

fn level(value: i64) -> Binding {
    Binding {
        name: "level".to_owned(),
        value: ParamValue::Int(value),
        from: ParamSource::User,
        origin: Origin::Default,
    }
}

/// The request Fire would write for the step `id`: its own resolution's digest, and what it
/// read of `system` before asking.
fn request(root: &Root, id: &str, journal_seq: u64, system: &FakeSystem) -> HelperRequest {
    let release = {
        let mut builder = BundleBuilder::new().release(RELEASE);
        builder.files = files();
        let bundle = builder.build();
        let manifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
        fire_kb::Release::load(manifest, bundle.manifest_sha256, &files()).unwrap()
    };
    let entry: RecipeEntry = serde_json::from_value(json!({
        "path": "drivers/example/recipes/install.yaml", "recipe": recipe(), "safety": "S4",
        "consent": [], "variants": []
    }))
    .unwrap();
    let typed = read(&entry).unwrap();
    let position = typed.variants[0]
        .steps
        .iter()
        .position(|step| step.id() == id)
        .unwrap();
    let bindings = vec![level(2)];
    let n = u32::try_from(position).unwrap() + 1;
    let action = resolve_step(&typed, "any", StepPhase::Steps, id, &bindings, &release, n)
        .unwrap_or_else(|finding| panic!("{id}: {finding}"));
    let before = fire_helper::before_of(system, action.body(), "1000").unwrap();
    let mut artifacts = BTreeMap::new();
    artifacts.insert(INSTALLER.to_owned(), "store/installer.deb".to_owned());
    HelperRequest {
        protocol: 1,
        op: if action.body().kind() == StepKind::Reboot {
            HelperOp::Restart
        } else {
            HelperOp::Apply
        },
        state_root: root.path.to_string_lossy().into_owned(),
        run_id: run_id(),
        journal_seq,
        n,
        release: RELEASE,
        step: StepRef {
            recipe: RECIPE.into(),
            variant: Some("any".to_owned()),
            n,
            kind: action.body().kind(),
            id: Some(id.to_owned()),
            phase: Some(StepPhase::Steps),
        },
        bindings,
        artifacts,
        action_sha256: digest(std::slice::from_ref(&action)),
        before,
        program: None,
    }
}

/// Runs one request through a helper over `system`, with the ledger in `ledger`.
fn handle(
    root: &Root,
    system: &mut FakeSystem,
    ledger: &Ledger,
    request: &HelperRequest,
) -> Handled {
    handle_with(&root.keys, system, ledger, request)
}

fn handle_with(
    keys: &TrustedKeys,
    system: &mut FakeSystem,
    ledger: &Ledger,
    request: &HelperRequest,
) -> Handled {
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), serde_json::to_vec(request).unwrap()).unwrap();
    let keys = keys.clone();
    let source = move |_: Channel| keys.clone();
    let mut helper = Helper {
        keys: &source,
        system,
        ledger,
        user: "1000".to_owned(),
        now: NOW,
        fire_version: env!("CARGO_PKG_VERSION"),
        limits: HelperLimits::default(),
        accept: fire_types::kb::TrustLevel::BuiltIn,
    };
    helper.handle(file.path())
}

fn last(handled: &Handled) -> (LedgerEvent, Option<ActionCode>) {
    match handled {
        Handled::Written(line) => (line.line, line.code),
        Handled::Unreadable(why) => panic!("the request was not read: {why}"),
    }
}

fn machine() -> FakeSystem {
    let mut system = FakeSystem::new();
    system.dependencies.insert(
        "example-runtime".to_owned(),
        vec![Package {
            name: "example-support".to_owned(),
            version: "0.9".to_owned(),
        }],
    );
    system.with_package(PkgManager::Apt, "unrelated", "3.0")
}

#[test]
fn a_request_that_passes_applies_one_effect_and_its_inverse_puts_the_machine_back() {
    let root = root();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    let untouched = system.packages.clone();

    let apply = request(&root, "packages", 11, &system);
    let handled = handle(&root, &mut system, &ledger, &apply);
    assert_eq!(last(&handled), (LedgerEvent::Done, None));
    let lines = ledger.lines().unwrap();
    assert_eq!(
        lines.iter().map(|line| line.line).collect::<Vec<_>>(),
        [LedgerEvent::Intent, LedgerEvent::Done]
    );
    // What the install added, its dependency included, is what the inverse removes.
    let added: Vec<&str> = lines[1].appeared.iter().map(|p| p.name.as_str()).collect();
    assert_eq!(added, ["example-runtime", "example-support"]);
    // An uninstall would keep the helper now: its ledger holds an effect still on the machine
    // (spec F17, D-F17-18, A-F17-13).
    let open = ledger.open().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!((open[0].journal_seq, open[0].line), (11, LedgerEvent::Done));
    assert_eq!(
        system.version(PkgManager::Apt, "example-runtime"),
        Some("1.2-1")
    );

    let mut inverse = apply.clone();
    inverse.op = HelperOp::Inverse;
    let handled = handle(&root, &mut system, &ledger, &inverse);
    assert_eq!(last(&handled), (LedgerEvent::Undone, None));
    assert_eq!(system.packages, untouched, "the machine is as it was");
    assert!(ledger.open().unwrap().is_empty(), "nothing is left open");

    // Applied twice, the inverse changes nothing the second time.
    let calls = system.calls.len();
    let handled = handle(&root, &mut system, &ledger, &inverse);
    assert_eq!(last(&handled), (LedgerEvent::Undone, None));
    assert_eq!(system.calls.len(), calls);

    // An inverse for an effect the helper never made does nothing and says so.
    let mut never = inverse.clone();
    never.journal_seq = 99;
    let handled = handle(&root, &mut system, &ledger, &never);
    assert_eq!(last(&handled), (LedgerEvent::Undone, None));
    assert_eq!(system.calls.len(), calls);
    assert!(
        ledger.open().unwrap().is_empty(),
        "an inverse alone opens nothing"
    );
}

#[test]
fn an_inverse_for_another_account_or_another_root_changes_nothing() {
    let root = root();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    let apply = request(&root, "packages", 11, &system);
    assert_eq!(
        last(&handle(&root, &mut system, &ledger, &apply)).0,
        LedgerEvent::Done
    );
    let calls = system.calls.len();

    let other = root_with(&files(), |_| {});
    let mut inverse = apply.clone();
    inverse.op = HelperOp::Inverse;
    inverse.state_root = other.path.to_string_lossy().into_owned();
    let handled = handle(&other, &mut system, &ledger, &inverse);
    assert_eq!(
        last(&handled),
        (LedgerEvent::UndoFailed, Some(ActionCode::UndoFailed))
    );
    assert_eq!(system.calls.len(), calls, "nothing was removed");
    // The effect is still open under the root that made it, and the refused inverse opens
    // nothing under the other.
    let open = ledger.open().unwrap();
    assert_eq!(open.len(), 1);
    assert_eq!(open[0].root, apply.state_root);
}

#[test]
fn each_check_refuses_with_its_code_and_changes_nothing() {
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let good = root();
    let system = machine();
    let base = request(&good, "setup", 21, &system);

    // A release with one byte of one file changed after it was signed.
    let changed = root_with(&files(), |path| {
        let file = path
            .join("kb/releases")
            .join(RELEASE.to_string())
            .join(IndexName::Recipes.bundle_path());
        let mut bytes = std::fs::read(&file).unwrap();
        bytes.push(b' ');
        std::fs::write(file, bytes).unwrap();
    });
    // The stored installer is not the pin's.
    let swapped = root_with(&files(), |path| {
        std::fs::write(path.join("store/installer.deb"), b"other bytes of a size").unwrap();
    });

    let mut cases: Vec<(&str, &Root, HelperRequest, ActionCode)> = Vec::new();
    let mut protocol = base.clone();
    protocol.protocol = 2;
    cases.push((
        "another protocol",
        &good,
        protocol,
        ActionCode::RecipeInvalid,
    ));
    let mut relative = base.clone();
    relative.state_root = "root".to_owned();
    cases.push((
        "a root that is not absolute",
        &good,
        relative,
        ActionCode::PathRefused,
    ));
    let mut on_changed = base.clone();
    on_changed.state_root = changed.path.to_string_lossy().into_owned();
    cases.push((
        "a changed release",
        &changed,
        on_changed,
        ActionCode::ReleaseNotVerified,
    ));
    let mut user_class = request(&good, "own", 22, &system);
    user_class.op = HelperOp::Apply;
    cases.push((
        "a step of class S2",
        &good,
        user_class,
        ActionCode::ClassNotAllowed,
    ));
    let mut out_of_range = base.clone();
    out_of_range.bindings = vec![level(9)];
    cases.push((
        "a value outside its range",
        &good,
        out_of_range,
        ActionCode::ParamOutOfRange,
    ));
    let mut other_digest = base.clone();
    other_digest.action_sha256 = "0".repeat(64).parse().unwrap();
    cases.push((
        "another action",
        &good,
        other_digest,
        ActionCode::ActionsChanged,
    ));
    let mut on_swapped = base.clone();
    on_swapped.state_root = swapped.path.to_string_lossy().into_owned();
    cases.push((
        "an installer that is not the pin",
        &swapped,
        on_swapped,
        ActionCode::SizeMismatch,
    ));
    let mut restart_of_a_package = request(&good, "packages", 23, &system);
    restart_of_a_package.op = HelperOp::Restart;
    cases.push((
        "a restart asked for another kind",
        &good,
        restart_of_a_package,
        ActionCode::RecipeInvalid,
    ));
    let mut changed_before = request(&good, "tuning", 24, &system);
    changed_before.before = Some(BeforeState {
        existed: Some(true),
        value: Some(json!(1)),
        ..BeforeState::default()
    });
    cases.push((
        "a machine that changed",
        &good,
        changed_before,
        ActionCode::BeforeChanged,
    ));

    for (what, root, request, code) in cases {
        let mut system = machine();
        let handled = handle(root, &mut system, &ledger, &request);
        assert_eq!(last(&handled), (LedgerEvent::Refused, Some(code)), "{what}");
        assert!(system.calls.is_empty(), "{what}: the machine was changed");
    }

    // A floor above the release, and a release trusted for development only.
    let floor_dir = tempfile::tempdir().unwrap();
    let floored = Ledger::at(floor_dir.path());
    floored.raise(Channel::Edge, RELEASE + 1).unwrap();
    let mut system = machine();
    let handled = handle(&good, &mut system, &floored, &base);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::ReleaseNotVerified))
    );
    let development = TrustedKeys::from_texts([(
        SignerRole::Dev,
        TestKey::from_seed(11).public_file().as_str(),
    )])
    .unwrap();
    let handled = handle_with(&development, &mut system, &ledger, &base);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::ReleaseNotVerified))
    );
    assert!(system.calls.is_empty());

    // The same release, to a helper told it may accept a release trusted for development —
    // the command's stand-in of the operating system, never the binary (D-F04-113,
    // A-F04-53) — is carried out.
    let accepting_dir = tempfile::tempdir().unwrap();
    let accepting = Ledger::at(accepting_dir.path());
    let mut stood = machine();
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), serde_json::to_vec(&base).unwrap()).unwrap();
    let keys = development.clone();
    let source = move |_: Channel| keys.clone();
    let mut helper = Helper {
        keys: &source,
        system: &mut stood,
        ledger: &accepting,
        user: "1000".to_owned(),
        now: NOW,
        fire_version: env!("CARGO_PKG_VERSION"),
        limits: HelperLimits::default(),
        accept: fire_types::kb::TrustLevel::Development,
    };
    let handled = helper.handle(file.path());
    assert_eq!(last(&handled).0, LedgerEvent::Done);
    assert_eq!(stood.calls.len(), 1);

    // A request that does not read is not written down: there is no key to write it under.
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(
        file.path(),
        b"{ \"protocol\": 1, \"command\": \"anything\" }",
    )
    .unwrap();
    let before = ledger.lines().unwrap().len();
    let keys = good.keys.clone();
    let source = move |_: Channel| keys.clone();
    let mut helper = Helper {
        keys: &source,
        system: &mut system,
        ledger: &ledger,
        user: "1000".to_owned(),
        now: NOW,
        fire_version: env!("CARGO_PKG_VERSION"),
        limits: HelperLimits::default(),
        accept: fire_types::kb::TrustLevel::BuiltIn,
    };
    assert!(matches!(helper.handle(file.path()), Handled::Unreadable(_)));
    assert_eq!(ledger.lines().unwrap().len(), before);
}

#[test]
fn an_installer_runs_from_the_helpers_own_copy_and_its_exit_code_is_read_as_declared() {
    let root = root();
    for (exit, line, code, detail) in [
        (0, LedgerEvent::Done, None, None),
        (3010, LedgerEvent::Done, None, Some(RESTART_NEEDED)),
        (
            1618,
            LedgerEvent::Failed,
            Some(ActionCode::ExitUnexpected),
            None,
        ),
        (
            7,
            LedgerEvent::Failed,
            Some(ActionCode::ExitUnexpected),
            None,
        ),
    ] {
        let ledger_dir = tempfile::tempdir().unwrap();
        let ledger = Ledger::at(ledger_dir.path());
        let mut system = machine();
        system.installer_exit = exit;
        let apply = request(&root, "setup", 31, &system);
        let handled = handle(&root, &mut system, &ledger, &apply);
        assert_eq!(last(&handled), (line, code), "exit {exit}");
        let Handled::Written(written) = handled else {
            unreachable!()
        };
        if let Some(detail) = detail {
            assert_eq!(written.detail.as_deref(), Some(detail));
        }
        // It ran the copy the helper checked, with the arguments resolved from the recipe.
        assert!(matches!(
            &system.calls[0],
            Call::Installer(_, args, bytes)
                if args == &["--quiet".to_owned(), "2".to_owned()] && bytes == INSTALLER_BYTES
        ));
        // The copy is gone when the helper ends.
        assert!(
            !ledger_dir
                .path()
                .join("work")
                .join(format!("{}-31", run_id()))
                .exists()
        );
    }
}

#[test]
fn a_setting_is_set_and_put_back_from_what_the_ledger_read() {
    let root = root();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    let reference = fire_helper::SettingRef {
        setting: OsSetting::Sysctl,
        key: "vm.example".to_owned(),
        hive: None,
    };
    system
        .settings
        .push((reference.clone(), SettingValue::Text("60".to_owned())));
    let apply = request(&root, "tuning", 41, &system);
    assert_eq!(
        last(&handle(&root, &mut system, &ledger, &apply)).0,
        LedgerEvent::Done
    );
    assert_eq!(system.settings, [(reference.clone(), SettingValue::Int(5))]);
    let mut inverse = apply.clone();
    inverse.op = HelperOp::Inverse;
    // What the request says was there is not what is put back: the ledger is.
    inverse.before = Some(BeforeState {
        existed: Some(true),
        value: Some(json!("1")),
        ..BeforeState::default()
    });
    assert_eq!(
        last(&handle(&root, &mut system, &ledger, &inverse)).0,
        LedgerEvent::Undone
    );
    assert_eq!(
        system.settings,
        [(reference, SettingValue::Text("60".to_owned()))]
    );
}

#[test]
fn a_restart_is_asked_of_the_system_for_a_reboot_step_only() {
    let root = root();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    let restart = request(&root, "restart", 51, &system);
    assert_eq!(restart.op, HelperOp::Restart);
    assert_eq!(
        last(&handle(&root, &mut system, &ledger, &restart)).0,
        LedgerEvent::Done
    );
    assert_eq!(system.calls, [Call::Restart]);
}

// ── the firewall rule that keeps an engine off the network (spec F10, A-F10-30) ──

/// The engine's program of the made-up state root, relative to it.
const PROGRAM: &str = "engines/example/b1/server.exe";

/// The request Fire would write for the built-in `os/firewall` of `program`, with what it read
/// of `system` before asking.
fn firewall_request(
    root: &Root,
    program: &str,
    journal_seq: u64,
    system: &FakeSystem,
) -> HelperRequest {
    let action = fire_recipe::firewall_rule(program, 4);
    let before = fire_helper::before_of(system, action.body(), "1000").unwrap();
    HelperRequest {
        protocol: 1,
        op: HelperOp::Apply,
        state_root: root.path.to_string_lossy().into_owned(),
        run_id: run_id(),
        journal_seq,
        n: 4,
        release: RELEASE,
        step: action.step().clone(),
        bindings: Vec::new(),
        artifacts: BTreeMap::new(),
        action_sha256: digest(std::slice::from_ref(&action)),
        before,
        program: Some(program.to_owned()),
    }
}

/// A state root with the engine's program in place, and a file beside the engines' folder.
fn root_with_program() -> Root {
    root_with(&files(), |path| {
        for file in [PROGRAM, "store/other.exe", "engines/example/b1/notes.txt"] {
            let at = path.join(file);
            std::fs::create_dir_all(at.parent().unwrap()).unwrap();
            std::fs::write(at, b"a program").unwrap();
        }
    })
}

#[test]
fn a_firewall_rule_is_added_for_an_engines_program_and_taken_away_by_its_inverse() {
    let root = root_with_program();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    let name = fire_types::confine::firewall_rule_name(PROGRAM);

    let apply = firewall_request(&root, PROGRAM, 21, &system);
    assert_eq!(
        apply.before.as_ref().and_then(|before| before.existed),
        Some(false)
    );
    let handled = handle(&root, &mut system, &ledger, &apply);
    assert_eq!(last(&handled), (LedgerEvent::Done, None));
    assert_eq!(
        ledger
            .lines()
            .unwrap()
            .iter()
            .map(|line| line.line)
            .collect::<Vec<_>>(),
        [LedgerEvent::Intent, LedgerEvent::Done]
    );
    // As this machine names it: one component at a time, with its own separator.
    let program = PROGRAM
        .split('/')
        .fold(root.path.clone(), |at, part| at.join(part))
        .to_string_lossy()
        .into_owned();
    assert_eq!(
        system.calls,
        [Call::AddFirewallRule(name.clone(), program.clone())]
    );
    assert_eq!(system.firewall.get(&name), Some(&program));

    // The inverse takes away the rule the helper added, from its own ledger.
    let mut inverse = apply.clone();
    inverse.op = HelperOp::Inverse;
    let handled = handle(&root, &mut system, &ledger, &inverse);
    assert_eq!(last(&handled), (LedgerEvent::Undone, None));
    assert!(system.firewall.is_empty());
    assert_eq!(
        system.calls.last(),
        Some(&Call::RemoveFirewallRule(name.clone()))
    );

    // A rule of that name that was there before is not Fire's to add again, nor to take away.
    system.firewall.insert(name.clone(), program);
    let calls = system.calls.len();
    let again = firewall_request(&root, PROGRAM, 22, &system);
    let handled = handle(&root, &mut system, &ledger, &again);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::DestExists))
    );
    assert_eq!(system.calls.len(), calls);
}

#[test]
fn a_firewall_rule_names_only_a_program_of_the_engines_folder() {
    let root = root_with_program();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();

    // Outside the engines' folder, not a program file, not there, or leaving the state root:
    // refused, and nothing asked of the system.
    for program in [
        "store/other.exe",
        "engines/example/b1/notes.txt",
        "engines/example/b1/absent.exe",
        "engines/../store/other.exe",
    ] {
        let request = firewall_request(&root, program, 31, &system);
        let handled = handle(&root, &mut system, &ledger, &request);
        assert_eq!(
            last(&handled),
            (LedgerEvent::Refused, Some(ActionCode::PathRefused)),
            "{program}"
        );
    }
    // A request whose digest is not the helper's own resolution of the action.
    let mut changed = firewall_request(&root, PROGRAM, 32, &system);
    changed.n = 5;
    let handled = handle(&root, &mut system, &ledger, &changed);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::ActionsChanged))
    );
    // A request that names no program.
    let mut unnamed = firewall_request(&root, PROGRAM, 33, &system);
    unnamed.program = None;
    let handled = handle(&root, &mut system, &ledger, &unnamed);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::RecipeInvalid))
    );
    // A restart asked for it: a restart is for a `reboot` step only.
    let mut restart = firewall_request(&root, PROGRAM, 34, &system);
    restart.op = HelperOp::Restart;
    let handled = handle(&root, &mut system, &ledger, &restart);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::RecipeInvalid))
    );
    assert!(system.calls.is_empty(), "nothing was asked of the system");
}

/// Reached through a link, the program is refused (Unix: a link needs no privilege there).
#[cfg(unix)]
#[test]
fn a_firewall_rule_refuses_a_program_reached_through_a_link() {
    let root = root_with_program();
    let ledger_dir = tempfile::tempdir().unwrap();
    let ledger = Ledger::at(ledger_dir.path());
    let mut system = machine();
    std::os::unix::fs::symlink(root.path.join("store"), root.path.join("engines/linked")).unwrap();
    let request = firewall_request(&root, "engines/linked/other.exe", 41, &system);
    let handled = handle(&root, &mut system, &ledger, &request);
    assert_eq!(
        last(&handled),
        (LedgerEvent::Refused, Some(ActionCode::PathRefused))
    );
    assert!(system.calls.is_empty());
}

/// The request is read once, at most one byte past its bound, through a way held from the
/// volume's root (spec F04, D-F04-169, A-F04-78): a larger file is refused by the read itself,
/// and one at the bound still reads.
#[test]
fn a_request_over_its_bound_is_refused_by_the_read_itself() {
    let root = root();
    let request = request(&root, "packages", 3, &machine());
    let bytes = serde_json::to_vec(&request).unwrap();
    let folder = tempfile::tempdir().unwrap();
    let path = folder.path().join("3.json");
    std::fs::write(&path, &bytes).unwrap();
    let bound = bytes.len() as u64;
    assert_eq!(fire_helper::read_request(&path, bound).unwrap(), request);
    let refused = fire_helper::read_request(&path, bound - 1).unwrap_err();
    assert!(refused.contains("larger than"), "{refused}");
    // A request that is not there is said so, and nothing is read in its place.
    let absent = fire_helper::read_request(&folder.path().join("4.json"), bound).unwrap_err();
    assert!(absent.contains("could not be read"), "{absent}");
}

/// A request reached through a link is not read (Unix: a link needs no privilege there).
#[cfg(unix)]
#[test]
fn a_request_reached_through_a_link_is_not_read() {
    let root = root();
    let request = request(&root, "packages", 3, &machine());
    let folder = tempfile::tempdir().unwrap();
    std::fs::create_dir(folder.path().join("real")).unwrap();
    std::fs::write(
        folder.path().join("real/3.json"),
        serde_json::to_vec(&request).unwrap(),
    )
    .unwrap();
    std::os::unix::fs::symlink(folder.path().join("real"), folder.path().join("linked")).unwrap();
    std::os::unix::fs::symlink(
        folder.path().join("real/3.json"),
        folder.path().join("real/4.json"),
    )
    .unwrap();
    for linked in ["linked/3.json", "real/4.json"] {
        let refused = fire_helper::read_request(&folder.path().join(linked), 1 << 16).unwrap_err();
        assert!(refused.contains("could not be read"), "{linked}: {refused}");
    }
}

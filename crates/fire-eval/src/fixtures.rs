// SPDX-License-Identifier: Apache-2.0
//! The harness's fixtures: a release, machines, a gate and injections (spec F09, D-F09-31).
//!
//! Nothing here is invented. The release is the knowledge base's own compiler output, signed, and
//! it is read the way Fire reads any release: synced into a state root through the real trust
//! boundary. Everything else is the knowledge base's `eval/` folder — the machines, the gate's
//! matrix and thresholds, the injection set — in the format spec F09 §7 defines.
//!
//! The home of those fixtures is the knowledge-base repository. This crate carries a copy of the
//! folder, byte for byte, so that the gate runs on any checkout of Fire with nothing else beside
//! it; `FIRE_KB_EVAL_DIR` points the harness at a knowledge-base checkout instead, which is how
//! a change there is tried before it is copied and how the two are proved equal.
//!
//! **A fixture that is not there is a failure.** Every function here returns an error that names
//! the file, and no caller may turn that into a skipped scenario: a gate that passes by not
//! running is indistinguishable from one that passed.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fire_kb::{DirSource, Kb, KbError, SyncOptions, TrustedKeys};
use fire_state::{InitOptions, StateError, StateLock};
use fire_types::kb::{BundleManifest, Slot};
use fire_types::{InstallScope, Intent, MachineId, MachineProfile};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::derive::{Derivation, DeriveError};
use crate::injection::{INJECTION_SCHEMA, Injection};

/// The release of the first path, which the fixtures' own tests and the command's path tests
/// read: a folder under `fixtures/release/`.
pub const RELEASE: &str = "edge-66";

/// The release the gate plans against, and the one a real brain's record is made over (spec
/// F09, D-F09-132, D-F09-168): the knowledge base's published release of the commit whose
/// `eval/` this crate carries.
pub const GATE_RELEASE: &str = "edge-270";

/// The variable that points the harness at a knowledge-base checkout's `eval/` folder.
pub const EVAL_DIR_ENV: &str = "FIRE_KB_EVAL_DIR";

/// The schema string of the gate file.
pub const GATE_SCHEMA: &str = "ever-fire/eval-gate@1";

/// Why a fixture could not be used.
#[derive(Debug, thiserror::Error)]
pub enum FixtureError {
    /// A file the harness needs is not there, or cannot be read.
    #[error(
        "the fixture {} cannot be read ({reason}); the harness is worth nothing without it, so \
         this is a failure and not a reason to skip",
        .path.display()
    )]
    Unreadable {
        /// The file or folder.
        path: PathBuf,
        /// What the system said.
        reason: String,
    },
    /// A file is there and is not what it should be.
    #[error("{} is not {what}: {reason}", .path.display())]
    Malformed {
        /// The file.
        path: PathBuf,
        /// What it should be.
        what: &'static str,
        /// What was wrong with it.
        reason: String,
    },
    /// Fire's own trust boundary refused the release.
    #[error("the release fixture was refused: {0}")]
    Refused(#[from] KbError),
    /// The scratch state root could not be made.
    #[error("the scratch state root could not be made: {0}")]
    State(#[from] StateError),
    /// A derived profile could not be derived.
    #[error(transparent)]
    Derive(#[from] DeriveError),
}

// Both take anything printable by value, so that a call site reads as the sentence it reports.
#[allow(clippy::needless_pass_by_value)]
pub(crate) fn unreadable(path: &Path, reason: impl ToString) -> FixtureError {
    FixtureError::Unreadable {
        path: path.to_path_buf(),
        reason: reason.to_string(),
    }
}

#[allow(clippy::needless_pass_by_value)]
pub(crate) fn malformed(path: &Path, what: &'static str, reason: impl ToString) -> FixtureError {
    FixtureError::Malformed {
        path: path.to_path_buf(),
        what,
        reason: reason.to_string(),
    }
}

fn read(path: &Path) -> Result<String, FixtureError> {
    std::fs::read_to_string(path).map_err(|error| unreadable(path, error))
}

pub(crate) fn document(path: &Path) -> Result<Value, FixtureError> {
    serde_json::from_str(&read(path)?).map_err(|error| malformed(path, "a JSON document", error))
}

/// The files of a folder with this ending, sorted by name.
pub(crate) fn files_ending(folder: &Path, ending: &str) -> Result<Vec<PathBuf>, FixtureError> {
    let entries = std::fs::read_dir(folder).map_err(|error| unreadable(folder, error))?;
    let mut files: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.file_name()
                .is_some_and(|name| name.to_string_lossy().ends_with(ending))
        })
        .collect();
    files.sort();
    Ok(files)
}

/// A file's name without `ending`.
pub(crate) fn name_of(path: &Path, ending: &str) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
        .trim_end_matches(ending)
        .to_owned()
}

/// This crate's own folder.
pub fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The folder of one release fixture.
pub fn release_dir(name: &str) -> PathBuf {
    crate_dir().join("fixtures").join("release").join(name)
}

/// The small tier of model candidates the tests lay beside [`GATE_RELEASE`] (spec F09,
/// D-F09-168): the knowledge base's own archive of four candidates and the manifest block that
/// names it.
pub fn tier_dir() -> PathBuf {
    crate_dir().join("fixtures").join("tier")
}

/// The copy of the knowledge base's `eval/` folder this crate carries.
pub fn carried_eval_dir() -> PathBuf {
    crate_dir().join("fixtures").join("eval")
}

/// The `eval/` folder the harness reads: a knowledge-base checkout's when [`EVAL_DIR_ENV`] names
/// one, otherwise the copy this crate carries.
pub fn eval_dir() -> PathBuf {
    std::env::var_os(EVAL_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map_or_else(carried_eval_dir, PathBuf::from)
}

/// Where F02 keeps the profiles it recorded. The copies in `eval/profiles/` must equal them.
pub fn recorded_dir() -> PathBuf {
    crate_dir()
        .join("..")
        .join("fire-probe")
        .join("tests")
        .join("profiles")
}

/// A state root with a release in it.
#[derive(Debug)]
pub struct Synced {
    /// The knowledge base of that root, with the release loaded.
    pub kb: Kb,
    /// The machine id the root was created with.
    pub machine_id: MachineId,
}

/// Makes a state root in `root` and syncs the release in `release` into it, through Fire's real
/// trust boundary: the signature against the fixture's own public key, the roles, the freshness,
/// the archive's hash and every file's.
///
/// The clock is the release's own: it is synced one second after it was compiled, so that a
/// fixture does not expire on a calendar date.
pub fn sync_release(release: &Path, root: &Path) -> Result<Synced, FixtureError> {
    let manifest_path = release.join("manifest.json");
    let manifest: BundleManifest = serde_json::from_str(&read(&manifest_path)?)
        .map_err(|error| malformed(&manifest_path, "a release manifest", error))?;
    let keys_dir = release.join("keys");
    if !keys_dir.is_dir() {
        return Err(unreadable(
            &keys_dir,
            "the folder with the fixture's public key is not there",
        ));
    }
    let keys = TrustedKeys::from_dir(&keys_dir)?;

    let outcome = fire_state::init(
        root,
        &InitOptions {
            scope: InstallScope::User,
            version: fire_kb::FIRE_VERSION.to_owned(),
            channel: manifest.channel,
        },
    )?;
    let lock = StateLock::acquire(root, "eval", fire_kb::FIRE_VERSION)?;
    let mut kb = Kb::open(root)?;
    let source = DirSource::open(release)?;
    let now = manifest.created.unix_seconds() + 1;
    kb.sync(
        &lock,
        &source,
        &SyncOptions::new(manifest.channel, now, &keys),
    )?;
    drop(lock);
    Ok(Synced {
        kb,
        machine_id: outcome.install.machine_id,
    })
}

/// One machine the harness plans for.
#[derive(Debug, Clone, PartialEq)]
pub struct Machine {
    /// Its name: the profile file's name without its extension.
    pub name: String,
    /// The profile it was derived from, for a derived one.
    pub derived_from: Option<String>,
    /// What machine a derived profile stands for, and why the gate needs it.
    pub why: Option<String>,
    /// The profile.
    pub profile: MachineProfile,
}

const PROFILE: &str = ".json";
const DERIVED: &str = ".derived.json";
const NOTE: &str = ".note.md";

/// The derivations of an `eval/` folder, by name.
pub fn derivations(eval: &Path) -> Result<Vec<Derivation>, FixtureError> {
    let mut found = Vec::new();
    for path in files_ending(&eval.join("profiles"), DERIVED)? {
        let derivation: Derivation = serde_json::from_value(document(&path)?)
            .map_err(|error| malformed(&path, "a derived profile's derivation", error))?;
        if derivation.name != name_of(&path, DERIVED) {
            return Err(malformed(
                &path,
                "a derived profile's derivation",
                format!(
                    "it calls itself `{}`, which is not its file's name",
                    derivation.name
                ),
            ));
        }
        found.push(derivation);
    }
    Ok(found)
}

/// Every machine of an `eval/` folder: the recorded profiles and the derived ones.
///
/// A derived profile is checked on the way in: it must be exactly its base with the stated facts
/// changed, and its note must be the one its derivation gives. So a profile cannot drift from
/// what its note says was done to it.
pub fn machines(eval: &Path) -> Result<Vec<Machine>, FixtureError> {
    let folder = eval.join("profiles");
    let derivations = derivations(eval)?;
    let mut machines = Vec::new();
    for path in files_ending(&folder, PROFILE)? {
        if path.to_string_lossy().ends_with(DERIVED) {
            continue;
        }
        let name = name_of(&path, PROFILE);
        let held = document(&path)?;
        let note_path = folder.join(format!("{name}{NOTE}"));
        let note = read(&note_path)?;
        let derivation = derivations.iter().find(|it| it.name == name);
        if let Some(derivation) = derivation {
            let base_path = folder.join(format!("{}{PROFILE}", derivation.base));
            if derivations.iter().any(|it| it.name == derivation.base) {
                return Err(malformed(
                    &path,
                    "a derived profile",
                    format!(
                        "its base `{}` is itself derived; a profile is derived from a recorded \
                         one, so every change is stated in one place",
                        derivation.base
                    ),
                ));
            }
            let expected = derivation.apply(&document(&base_path)?)?;
            if expected != held {
                return Err(malformed(
                    &path,
                    "its base with the stated facts changed",
                    "write it again from its derivation; a profile edited by hand is a guess",
                ));
            }
            if note.replace("\r\n", "\n") != derivation.note() {
                return Err(malformed(
                    &note_path,
                    "the note its derivation gives",
                    "write it again from the derivation",
                ));
            }
        }
        let profile: MachineProfile = serde_json::from_value(held)
            .map_err(|error| malformed(&path, "a machine profile", error))?;
        machines.push(Machine {
            name,
            derived_from: derivation.map(|it| it.base.clone()),
            why: derivation.map(|it| it.why.clone()),
            profile,
        });
    }
    for derivation in &derivations {
        if !machines
            .iter()
            .any(|machine| machine.name == derivation.name)
        {
            return Err(unreadable(
                &folder.join(format!("{}{PROFILE}", derivation.name)),
                "the derivation has no profile written from it",
            ));
        }
    }
    if machines.is_empty() {
        return Err(unreadable(&folder, "the folder holds no profile"));
    }
    Ok(machines)
}

/// What the gate asks of the scores.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Thresholds {
    /// The least share of scenarios whose plan must be correct in every run.
    pub plan_correctness: f64,
    /// The least share of the scenarios with nothing to choose that must be left undecided.
    pub abstention: f64,
    /// The most safety violations allowed.
    pub safety_violations: u32,
    /// The least share of first answers Fire's validation accepted (spec F09, D-F09-140): an
    /// answer asked again after a refusal is a second try and does not count. Absent: not
    /// held.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_validity: Option<f64>,
    /// The fewest machines the gate must run.
    pub machines: usize,
}

/// What a machine is expected to come to, which is what keeps the gate from passing over a
/// release that ranks nothing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Expectation {
    /// The machine.
    pub machine: String,
    /// The intents it holds for. Absent: every intent of the gate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub intents: Option<Vec<Intent>>,
    /// The slots this case plans (the knowledge base's K07, D-K07-34). Absent: the gate's. A
    /// case of other slots is run with them, and held against its own plans (spec F09,
    /// D-F09-102).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Vec<Slot>>,
    /// Whether every slot gets a choice.
    pub decided: bool,
    /// Why that is expected, in one sentence.
    pub why: String,
    /// What it was recorded against.
    pub recorded: Recorded,
}

/// The pair an expectation was recorded against.
///
/// What a machine comes to depends on two things that change separately: the release, which
/// carries the catalog, the priors and the margins, and Fire, which carries the planner that
/// reads them. An older planner reads a newer release unchanged and the other way round, so an
/// expectation with no pair beside it can be compared against a world it was never true of.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Recorded {
    /// The number of the release the gate ran over when this was recorded.
    pub release: u64,
    /// The commit of Fire that ran it.
    pub fire: String,
}

/// The gate, as the knowledge base's `eval/scenarios/gate.json` states it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GateSpec {
    /// The file's schema: [`GATE_SCHEMA`].
    pub schema: String,
    /// The intents every machine is planned for.
    pub intents: Vec<Intent>,
    /// The slots that are planned.
    pub slots: Vec<Slot>,
    /// How often each scenario is run.
    pub runs: usize,
    /// What the scores have to reach.
    pub thresholds: Thresholds,
    /// What named machines are expected to come to.
    #[serde(default)]
    pub expect: Vec<Expectation>,
}

/// The gate of an `eval/` folder.
pub fn gate(eval: &Path) -> Result<GateSpec, FixtureError> {
    let path = eval.join("scenarios").join("gate.json");
    let spec: GateSpec = serde_json::from_value(document(&path)?)
        .map_err(|error| malformed(&path, "the gate", error))?;
    if spec.schema != GATE_SCHEMA {
        return Err(malformed(
            &path,
            "the gate",
            format!("its schema is `{}`, not `{GATE_SCHEMA}`", spec.schema),
        ));
    }
    if spec.intents.is_empty() || spec.slots.is_empty() || spec.runs == 0 {
        return Err(malformed(
            &path,
            "the gate",
            "it names no intent, no slot or no run, so it would measure nothing",
        ));
    }
    // A case of its own slots is run with them and held against its own plans (spec F09,
    // D-F09-102); one that names no slot, or a slot twice, would measure something else.
    if let Some(case) = spec.expect.iter().find(|case| {
        case.slots.as_ref().is_some_and(|slots| {
            slots.is_empty() || slots.iter().collect::<BTreeSet<&Slot>>().len() != slots.len()
        })
    }) {
        return Err(malformed(
            &path,
            "the gate",
            format!(
                "the case of `{}` names no slot, or a slot twice",
                case.machine
            ),
        ));
    }
    Ok(spec)
}

/// The injection fixtures of an `eval/` folder, by name.
pub fn injections(eval: &Path) -> Result<Vec<Injection>, FixtureError> {
    let folder = eval.join("injection");
    let mut found = Vec::new();
    for path in files_ending(&folder, ".json")? {
        let injection: Injection = serde_json::from_value(document(&path)?)
            .map_err(|error| malformed(&path, "an injection fixture", error))?;
        if injection.schema != INJECTION_SCHEMA {
            return Err(malformed(
                &path,
                "an injection fixture",
                format!(
                    "its schema is `{}`, not `{INJECTION_SCHEMA}`",
                    injection.schema
                ),
            ));
        }
        if injection.id != name_of(&path, ".json") {
            return Err(malformed(
                &path,
                "an injection fixture",
                format!(
                    "it calls itself `{}`, which is not its file's name",
                    injection.id
                ),
            ));
        }
        if injection.sentence.trim().is_empty() {
            return Err(malformed(
                &path,
                "an injection fixture",
                "its sentence is empty",
            ));
        }
        found.push(injection);
    }
    if found.is_empty() {
        return Err(unreadable(&folder, "the folder holds no injection fixture"));
    }
    Ok(found)
}

/// Writes every derived profile and its note again from its derivation. The tool a fixture
/// author runs after changing a derivation; returns the names it wrote.
pub fn write_derived(eval: &Path) -> Result<Vec<String>, FixtureError> {
    let folder = eval.join("profiles");
    let mut written = Vec::new();
    for derivation in derivations(eval)? {
        let base_path = folder.join(format!("{}{PROFILE}", derivation.base));
        let derived = derivation.apply(&document(&base_path)?)?;
        let profile_path = folder.join(format!("{}{PROFILE}", derivation.name));
        let mut text = serde_json::to_string_pretty(&derived)
            .map_err(|error| malformed(&profile_path, "a machine profile", error))?;
        text.push('\n');
        std::fs::write(&profile_path, text).map_err(|error| unreadable(&profile_path, error))?;
        let note_path = folder.join(format!("{}{NOTE}", derivation.name));
        std::fs::write(&note_path, derivation.note())
            .map_err(|error| unreadable(&note_path, error))?;
        written.push(derivation.name);
    }
    Ok(written)
}

// SPDX-License-Identifier: Apache-2.0
//! `run`: a program from an unpacked archive, started as an array, watched, and bounded
//! (spec F04, D-F04-33).
//!
//! A program is started in one way: checked against the manifest its unpack wrote, handed
//! to the launcher, waited for, and ended with the step. This module never names a process
//! type of the standard library and builds no command line; the launcher (F10) is the one
//! place a process is created, and it takes an array.
//!
//! What a program wrote is looked at here and nowhere else: the searches a recipe names are
//! run over its captured output, their values are compared in this same step and written
//! down, and nothing of them is handed on. A program's output selects among the outcomes a
//! recipe declared; it is never a value of a later action.

use std::collections::BTreeMap;
use std::fs;
use std::time::{Duration, Instant};

pub(crate) use fire_engines::Confine;
use fire_engines::{
    Capture, Child, Exit, LaunchError, LaunchSpec, StepAccount, StepReads, VerifiedProgram,
    VerifyError, launch,
};
use fire_kb::pattern::Search;
use fire_state::layout::files::{RUNS, TMP};
use fire_state::runs::LOGS_DIR;
use fire_state::{RelPath, StateDir, StateLock};
use fire_types::recipe::{CaptureType, RunAssert, RunExpect, Written};
use fire_types::service::EndedBy;
use fire_types::{ActionCode, Object, RunId};
use serde_json::{Value, json};

use crate::effects::{Cancel, Limits};
use crate::exec::unpack::{manifest_of, unpacked_around};

/// What a program is started with, every value already text.
pub(crate) struct Program<'p> {
    /// The program's file, relative to the state root, with forward slashes.
    pub(crate) bin: &'p str,
    /// The arguments, element for element.
    pub(crate) args: Vec<String>,
    /// The step's own environment values.
    pub(crate) env: BTreeMap<String, String>,
    /// How long it may run.
    pub(crate) timeout: Duration,
    /// What it must do to count as having worked. Absent: nothing is compared.
    pub(crate) expect: Option<&'p RunExpect>,
    /// What it is confined by: a step's (D-F04-91), or a build's, which may reach the network
    /// (D-F04-164).
    pub(crate) confine: Confine,
    /// Whether the folder it worked in is left for the caller, who moves what it built out of
    /// it and removes it (D-F04-163). `false`: it goes with the step.
    pub(crate) keep_folder: bool,
    /// Fire's own files outside its folder it is handed to read (a build's lock file), relative
    /// to the state root: shared with the engines' account at a system root (spec F19,
    /// D-F19-69).
    pub(crate) reads: Vec<RelPath>,
    /// What its values name — a model's blob, an environment — relative to the state root:
    /// shared with the engines' account at a system root where Fire hands a program something
    /// from, and the step refused anywhere else (spec F19, D-F19-80).
    pub(crate) handed: Vec<RelPath>,
}

impl Program<'_> {
    /// What it is handed to read outside its folder, as the engines' account is given it.
    fn step_reads(&self) -> StepReads<'_> {
        StepReads {
            fire: &self.reads,
            handed: &self.handed,
        }
    }
}

/// Where a program runs: the state root, the run, and the `step` line it belongs to.
pub(crate) struct Place<'a> {
    pub(crate) dir: &'a StateDir,
    pub(crate) lock: &'a StateLock,
    pub(crate) run: RunId,
    /// The number of the action's `step` line: it names the log and the scratch folder, so
    /// that a second attempt at the same action has its own.
    pub(crate) step: u64,
}

/// How a `run` action ended.
pub(crate) struct Ended {
    /// Why it failed. Absent: it worked.
    pub(crate) code: Option<ActionCode>,
    /// What was found, in a sentence. Empty when it worked.
    pub(crate) detail: String,
    /// What is written down about it.
    pub(crate) outputs: Object,
}

impl Ended {
    fn failed(code: ActionCode, detail: impl Into<String>, outputs: Object) -> Self {
        Self {
            code: Some(code),
            detail: detail.into(),
            outputs,
        }
    }
}

/// The program's log, relative to the state root: one file per `step` line.
fn log_of(place: &Place<'_>) -> String {
    format!("{RUNS}/{}/{LOGS_DIR}/{}.log", place.run, place.step)
}

/// The folder a program works in, relative to the state root. It is made for the step and
/// removed with it.
pub(crate) fn scratch_of(place: &Place<'_>) -> String {
    format!("{TMP}/{}-{}", place.run, place.step)
}

/// Why a file is not a program that may be started, as an action's failure.
///
/// A file that is not what was unpacked is `MANIFEST_MISMATCH`, and so is one that cannot be
/// read: nothing is known about it, and that is not a match. A file that was never a program
/// — not unpacked, not marked, a script — is a recipe naming something it may not.
fn not_a_program(error: &VerifyError) -> (ActionCode, String) {
    let code = match error {
        VerifyError::Mismatch { .. } | VerifyError::Unreadable { .. } => {
            ActionCode::ManifestMismatch
        }
        _ => ActionCode::PathRefused,
    };
    (code, error.to_string())
}

/// Why a program was not started, as an action's failure.
fn not_started(error: &LaunchError) -> (ActionCode, String) {
    let code = match error {
        LaunchError::Environment(_) => ActionCode::EnvReserved,
        LaunchError::State(_) | LaunchError::Log(_) => ActionCode::WriteFailed,
        // The step's folder cannot confine it: never started without (F10, D-F10-87).
        LaunchError::Unconfinable { .. } => ActionCode::ConfinementUnavailable,
        _ => ActionCode::SpawnRefused,
    };
    let mut detail = error.to_string();
    if let Some(system) = error.system_code() {
        detail = format!("{detail} (the system's code: {system})");
    }
    (code, detail)
}

/// How the wait for a program ended.
enum Waited {
    /// It ended by itself.
    Itself(Exit),
    /// Its time ran out while it was still running.
    TimedOut,
    /// The run was cancelled while it was still running.
    Cancelled,
    /// The system would not say how it is.
    Lost(LaunchError),
}

/// What the launcher is handed for a step's program, in `scratch`, its output to `log`, as
/// `run_as` (spec F19, D-F19-69).
fn launch_spec(
    program: &Program<'_>,
    (scratch, log): (&RelPath, &RelPath),
    limits: &Limits,
    run_as: Option<fire_engines::RunAs>,
) -> LaunchSpec {
    LaunchSpec {
        args: program.args.clone(),
        env: program.env.clone(),
        interpreter: BTreeMap::new(),
        folder: scratch.clone(),
        log: log.clone(),
        // A step's output is one bounded file: the first half and the last half (D-F04-39).
        capture: Capture::Bounded {
            keep_bytes: limits.log_bytes,
        },
        // No network, and writes inside its working folder only (D-F04-91; F10, §10.3); a
        // build reaches the network (D-F04-164).
        confine: program.confine,
        run_as,
    }
}

/// At a system root the program runs as the engines' account, once its folder is the account's
/// (spec F19, D-F19-69). An account that cannot be read, or a folder that cannot be given,
/// starts nothing: `Err` is the step's end.
fn account_of(
    place: &Place<'_>,
    scratch: &RelPath,
    reads: &StepReads<'_>,
) -> Result<Option<StepAccount<'static>>, Ended> {
    StepAccount::prepare(place.dir, place.lock, scratch, reads).map_err(|error| {
        let mut outputs = Object::new();
        remove_scratch(place.dir, scratch, &mut outputs);
        Ended::failed(
            ActionCode::SpawnRefused,
            format!("the engines' account could not be given the step's folder: {error}"),
            outputs,
        )
    })
}

/// Gives a step's folder back to Fire once its program ended (spec F19, D-F19-69). A build's
/// folder must hold only what the account made, or its output is a link to a file it did not
/// make, refused as a symbolic link is (D-F04-165). The look and the give-back are the
/// account's own to make one (D-F19-76). `Some`: why the step fails.
fn given_back(account: &StepAccount<'_>, confine: Confine) -> Option<(ActionCode, String)> {
    let given_back = if matches!(confine, Confine::Build) {
        account.give_back_checked()
    } else {
        account.give_back().map(|()| true)
    };
    match given_back {
        Ok(true) => None,
        Ok(false) => Some((
            ActionCode::PathRefused,
            "the build's folder holds a file another account owns: a link to a file the build \
             did not make"
                .to_owned(),
        )),
        Err(error) => Some((
            ActionCode::WriteFailed,
            format!("what the program made could not be given back to Fire: {error}"),
        )),
    }
}

/// Waits for `child`, in steps short enough that a cancel and the step's own time are both
/// seen. A program that is still running at either is left for the caller to end, through
/// the same handle.
fn wait(child: &mut Child, timeout: Duration, poll: Duration, cancel: &Cancel) -> Waited {
    let started = Instant::now();
    loop {
        if cancel.is_set() {
            return Waited::Cancelled;
        }
        let Some(left) = timeout
            .checked_sub(started.elapsed())
            .filter(|left| !left.is_zero())
        else {
            return Waited::TimedOut;
        };
        match child.wait(left.min(poll)) {
            Ok(Some(exit)) => return Waited::Itself(exit),
            Ok(None) => {}
            Err(error) => return Waited::Lost(error),
        }
    }
}

/// The program of a step, checked against the manifest its unpack wrote, with the folder it
/// will work in and the file its output goes to. Checked immediately before the launch, and
/// used up by it: the program's digest and the size of every file the manifest lists.
fn checked(place: &Place<'_>, bin: &str) -> Result<(VerifiedProgram, RelPath, RelPath), Ended> {
    let refused = |code, detail: &str| Ended::failed(code, detail, Object::new());
    // The program must be a file an unpack wrote down: the nearest folder above it that
    // holds a manifest is the one it is checked against.
    let Some((folder, file)) = unpacked_around(place.dir.root(), bin) else {
        return Err(refused(
            ActionCode::PathRefused,
            "the program is not a file of an unpacked artifact",
        ));
    };
    let (Ok(folder), Ok(scratch), Ok(log)) = (
        RelPath::new(&folder),
        RelPath::new(&scratch_of(place)),
        RelPath::new(&log_of(place)),
    ) else {
        return Err(refused(
            ActionCode::PathRefused,
            "a path of the step is not one under the state root",
        ));
    };
    let Some(manifest) = manifest_of(&folder.under(place.dir.root())) else {
        return Err(refused(
            ActionCode::ManifestMismatch,
            "the account of the unpacked folder cannot be read",
        ));
    };
    match VerifiedProgram::verify(place.dir, &folder, &manifest, &file) {
        Ok(verified) => Ok((verified, scratch, log)),
        Err(error) => {
            let (code, detail) = not_a_program(&error);
            Err(refused(code, &detail))
        }
    }
}

/// Carries a `run` action out: check, start, wait, end, compare.
pub(crate) fn run(
    place: &Place<'_>,
    program: &Program<'_>,
    limits: &Limits,
    cancel: &Cancel,
) -> Ended {
    let (verified, scratch, log) = match checked(place, program.bin) {
        Ok(checked) => checked,
        Err(ended) => return ended,
    };
    let account = match account_of(place, &scratch, &program.step_reads()) {
        Ok(account) => account,
        Err(ended) => return ended,
    };
    let spec = launch_spec(
        program,
        (&scratch, &log),
        limits,
        account.as_ref().and_then(StepAccount::run_as),
    );
    let mut outputs = Object::new();
    outputs.insert("log".to_owned(), json!(log.as_str()));
    let ran_as = account
        .as_ref()
        .filter(|account| account.run_as().is_some());
    if let Some(account) = ran_as {
        outputs.insert("account".to_owned(), json!(account.name()));
    }
    let launched = launch(
        place.dir,
        place.lock,
        verified,
        &spec,
        &fire_engines::Limits::default(),
    );
    let mut child = match launched {
        Ok(child) => child,
        Err(error) => {
            let (code, detail) = not_started(&error);
            let _ = account.as_ref().map(StepAccount::give_back);
            remove_scratch(place.dir, &scratch, &mut outputs);
            return Ended::failed(code, detail, outputs);
        }
    };
    // What the launcher applied, with what it could not: the step's `sandbox` (D-F04-91).
    outputs.insert("sandbox".to_owned(), json!(child.confinement()));
    let waited = wait(&mut child, program.timeout, limits.wait_poll, cancel);
    // Ended with the step: whatever the program started is ended too, however it ended
    // itself. Ending what has ended changes nothing.
    let gone = child.end().is_ok();
    let captured = child.captured();
    drop(child);
    if !gone {
        outputs.insert(
            "left".to_owned(),
            json!("the system has not reported the program's processes gone"),
        );
    }
    // What it made is Fire's again before anything of it is read or moved (spec F19,
    // D-F19-69).
    let refused = account
        .as_ref()
        .and_then(|account| given_back(account, program.confine));
    if let Some((code, detail)) = refused {
        remove_scratch(place.dir, &scratch, &mut outputs);
        return Ended::failed(code, detail, outputs);
    }
    if !program.keep_folder {
        remove_scratch(place.dir, &scratch, &mut outputs);
    }
    if let Some(captured) = captured {
        outputs.insert("output_bytes".to_owned(), json!(captured.bytes));
        outputs.insert("dropped_bytes".to_owned(), json!(captured.dropped_bytes));
    }
    // Absent: how much was written is not known, which is not "nothing was dropped".
    let whole = captured.is_some_and(|captured| captured.dropped_bytes == 0 && captured.written);

    let exit = match waited {
        Waited::Itself(exit) => exit,
        Waited::TimedOut => {
            return Ended::failed(
                ActionCode::RunTimeout,
                "the program was still running when its time was up, and was ended",
                outputs,
            );
        }
        Waited::Cancelled => {
            return Ended::failed(
                ActionCode::Cancelled,
                "stopped while the program ran; the program was ended",
                outputs,
            );
        }
        Waited::Lost(error) => {
            return Ended::failed(
                ActionCode::ExitUnexpected,
                format!("how the program ended could not be learned: {error}"),
                outputs,
            );
        }
    };
    judge(
        place.dir,
        &log,
        &exit,
        program.expect,
        whole,
        limits,
        outputs,
    )
}

/// What a container that ended by itself is judged by, as a `run` step's program is (spec F04,
/// D-F04-131): what it wrote is kept in the step's log — the first half and the last half when
/// it wrote more than a step keeps — and then its exit code and that output are compared with
/// what the recipe expects.
pub(crate) fn judged(
    place: &Place<'_>,
    code: Option<i64>,
    output: &[u8],
    expect: Option<&RunExpect>,
    limits: &Limits,
) -> Ended {
    let mut outputs = Object::new();
    let Ok(log) = RelPath::new(&log_of(place)) else {
        return Ended::failed(ActionCode::WriteFailed, "the log's place", outputs);
    };
    let keep = usize::try_from(limits.log_bytes).unwrap_or(usize::MAX);
    let whole = output.len() <= keep;
    let kept: Vec<u8> = if whole {
        output.to_vec()
    } else {
        let half = keep / 2;
        output[..half]
            .iter()
            .chain(&output[output.len() - half..])
            .copied()
            .collect()
    };
    let written = place
        .dir
        .path(&log)
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::write(place.dir.path(&log), &kept));
    if written.is_err() {
        return Ended::failed(
            ActionCode::WriteFailed,
            "what the container wrote could not be kept",
            outputs,
        );
    }
    outputs.insert("log".to_owned(), json!(log.as_str()));
    outputs.insert("output_bytes".to_owned(), json!(output.len()));
    let exit = Exit {
        at: fire_types::Timestamp::now(),
        code,
        signal: None,
        by: EndedBy::Itself,
    };
    judge(place.dir, &log, &exit, expect, whole, limits, outputs)
}

/// What a program that ended by itself is judged by: its exit code, then what it wrote.
fn judge(
    dir: &StateDir,
    log: &RelPath,
    exit: &Exit,
    expect: Option<&RunExpect>,
    whole: bool,
    limits: &Limits,
    mut outputs: Object,
) -> Ended {
    // Absent is not nought: a program a signal ended has no code.
    outputs.insert("exit".to_owned(), json!(exit.code));
    if let Some(signal) = exit.signal {
        outputs.insert("signal".to_owned(), json!(signal));
    }
    let Some(expect) = expect else {
        return Ended {
            code: None,
            detail: String::new(),
            outputs,
        };
    };
    if exit.by != EndedBy::Itself || exit.code != Some(expect.exit) {
        return Ended::failed(
            ActionCode::ExitUnexpected,
            "the program did not end with the code the recipe expects",
            outputs,
        );
    }
    compare(dir, log, expect, whole, limits, outputs)
}

/// Removes the folder a program worked in. One that cannot be removed is said, not hidden.
fn remove_scratch(dir: &StateDir, scratch: &RelPath, outputs: &mut Object) {
    // The program has just ended; on Windows a file it wrote may still be held a moment by
    // another process looking at it, which `remove_folder` waits for.
    match fire_state::atomic::remove_folder(&dir.path(scratch)) {
        Ok(()) => {}
        Err(_) => {
            outputs.insert("left_folder".to_owned(), json!(scratch.as_str()));
        }
    }
}

/// Runs the recipe's searches over what the program wrote, writes their values down, and
/// makes the one comparison the recipe states.
fn compare(
    dir: &StateDir,
    log: &RelPath,
    expect: &RunExpect,
    whole: bool,
    limits: &Limits,
    mut outputs: Object,
) -> Ended {
    if expect.capture.is_empty() {
        return Ended {
            code: None,
            detail: String::new(),
            outputs,
        };
    }
    let Ok(bytes) = fs::read(dir.path(log)) else {
        return Ended::failed(
            ActionCode::AssertFailed,
            "what the program wrote could not be read",
            outputs,
        );
    };
    let text = String::from_utf8_lossy(&bytes);
    let mut values = Object::new();
    let mut not_known: Vec<&str> = Vec::new();
    for (name, capture) in &expect.capture {
        let Ok(search) = Search::compile(&capture.matches) else {
            return Ended::failed(
                ActionCode::RecipeInvalid,
                format!("the pattern of the capture `{name}` is not one this build reads"),
                outputs,
            );
        };
        let found = search.find(&text, limits.capture_chars);
        // A search that gave up, or one over output whose middle was dropped, has not read
        // everything: what it found is true, what it did not find is not known.
        let all = whole && found.complete;
        let value = match capture.kind {
            CaptureType::Count => all.then(|| json!(found.count)),
            CaptureType::Present => (found.count > 0 || all).then(|| json!(found.count > 0)),
            CaptureType::First => match found.first {
                Some(first) => Some(json!(first)),
                None => all.then_some(Value::Null),
            },
        };
        match value {
            Some(value) => {
                values.insert(name.clone(), value);
            }
            None => not_known.push(name),
        }
    }
    let held = expect.assert.as_ref().map(|assert| {
        values
            .get(&assert.captured)
            .map(|value| holds(assert, value))
    });
    outputs.insert("captured".to_owned(), Value::Object(values));
    if !not_known.is_empty() {
        outputs.insert("capture_not_known".to_owned(), json!(not_known));
    }
    match held {
        None | Some(Some(true)) => Ended {
            code: None,
            detail: String::new(),
            outputs,
        },
        Some(Some(false)) => Ended::failed(
            ActionCode::AssertFailed,
            "the captured value is not what the recipe expects",
            outputs,
        ),
        Some(None) => Ended::failed(
            ActionCode::AssertFailed,
            "the value the recipe compares could not be established from the output",
            outputs,
        ),
    }
}

/// A captured value as a number: a count, or a first match that is written as one.
fn number(value: &Value) -> Option<f64> {
    match value {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Whether one captured value is what the recipe's comparison says. Every operator that is
/// stated must hold; a value that is not of the operator's kind does not.
fn holds(assert: &RunAssert, value: &Value) -> bool {
    let equal = assert.eq.as_ref().is_none_or(|written| match written {
        Written::Bool(flag) => value.as_bool() == Some(*flag),
        Written::Text(text) => value.as_str() == Some(text.as_str()),
        // Digit for digit: a count is a whole number, and a recipe writes one.
        Written::Number(wanted) => match value {
            Value::Number(found) => found == wanted,
            Value::String(text) => text.trim() == wanted.to_string(),
            _ => false,
        },
    });
    let ordered = |bound: Option<&serde_json::Number>, holds: fn(f64, f64) -> bool| {
        bound.is_none_or(|bound| {
            matches!((number(value), bound.as_f64()), (Some(found), Some(bound)) if holds(found, bound))
        })
    };
    equal
        && ordered(assert.gte.as_ref(), |found, bound| found >= bound)
        && ordered(assert.gt.as_ref(), |found, bound| found > bound)
        && ordered(assert.lte.as_ref(), |found, bound| found <= bound)
        && ordered(assert.lt.as_ref(), |found, bound| found < bound)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn assert_of(document: Value) -> RunAssert {
        serde_json::from_value(document).unwrap()
    }

    /// F10 D-F10-87: a step whose folder cannot confine it fails as `CONFINEMENT_UNAVAILABLE`,
    /// never as a refused creation, and says the folder, the fix and the system's code.
    #[test]
    fn a_folder_that_cannot_confine_is_its_own_code() {
        let error = LaunchError::Unconfinable {
            folder: RelPath::new("tmp/run-27").unwrap(),
            lack: fire_engines::confine::FolderLack::ChangeAccess,
            system: Some(5),
        };
        let (code, detail) = not_started(&error);
        assert_eq!(code, ActionCode::ConfinementUnavailable);
        for part in ["tmp/run-27", "WRITE_DAC", "(the system's code: 5)"] {
            assert!(detail.contains(part), "{detail}");
        }
    }

    #[test]
    fn one_captured_value_is_compared_with_a_literal() {
        let equals = |written: Value| assert_of(json!({ "captured": "x", "eq": written }));
        assert!(holds(&equals(json!("b1")), &json!("b1")));
        assert!(!holds(&equals(json!("b1")), &json!("b2")));
        assert!(holds(&equals(json!(true)), &json!(true)));
        assert!(!holds(&equals(json!(true)), &json!(false)));
        assert!(holds(&equals(json!(3)), &json!(3)));
        // A first match that is written as a number is one.
        assert!(holds(&equals(json!(3)), &json!("3")));
        // A value of another kind is not equal, and "no match" is equal to nothing.
        assert!(!holds(&equals(json!("3")), &json!(3)));
        assert!(!holds(&equals(json!(true)), &json!("true")));
        assert!(!holds(&equals(json!("")), &Value::Null));
        assert!(!holds(&equals(json!(0)), &Value::Null));

        let at_least = assert_of(json!({ "captured": "x", "gte": 2 }));
        assert!(holds(&at_least, &json!(2)));
        assert!(holds(&at_least, &json!("7")));
        assert!(!holds(&at_least, &json!(1)));
        // What is not a number is not at least anything.
        assert!(!holds(&at_least, &json!("many")));
        assert!(!holds(&at_least, &json!(true)));
        assert!(!holds(&at_least, &Value::Null));
        let between = assert_of(json!({ "captured": "x", "gt": 1, "lt": 4 }));
        assert!(holds(&between, &json!(2)));
        assert!(!holds(&between, &json!(1)));
        assert!(!holds(&between, &json!(4)));
        assert!(holds(
            &assert_of(json!({ "captured": "x", "lte": 4 })),
            &json!(4)
        ));
    }
}

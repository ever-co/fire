// SPDX-License-Identifier: Apache-2.0
//! Evaluates a real local brain and writes its record (spec F09, D-F09-133 … D-F09-136).
//!
//! ```text
//! FIRE_KB_EVAL_DIR=<knowledge-base checkout>/eval \
//! cargo run -p fire-eval --example brain_eval -- \
//!     --release <folder of a compiled, signed release> \
//!     --brain brain.<slug> \
//!     --weights <the brain's pinned weight file> \
//!     --server-archive <the sidecar's pinned archive> --server <its server binary, unpacked> \
//!     --inputs <kb gate --print-inputs, over that checkout> \
//!     --out <record file> [--report <text file>] [--deadline <seconds>] [--runs <n>] \
//!     [--ready-path <HTTP path>] [--scratch <folder>] -- <the sidecar's arguments, with {model}, {host} and {port}>
//! ```
//!
//! It syncs the release into a scratch state root through Fire's real trust boundary, checks
//! the weight file and the sidecar's archive against the release's pins, starts the sidecar on
//! loopback with the arguments given, runs the gate with the brain beside the stand-in and none
//! (`run_gate_with`), prints the report, and writes the record `kb gate` reads. The record is
//! written whatever the gate found: a record that does not pass is the knowledge base's to read.
//!
//! To check the release and the gate first, use just `--preflight --release <folder>` and
//! optionally `--scratch <new folder>` and `--report <new file>`. This runs the stand-in and
//! none, without starting a sidecar or writing a record.
//!
//! The `eval/` folder is a knowledge-base checkout's, never the copy this crate carries: the
//! record's `inputs` are the digest of that checkout, and only its `eval/` is what they cover.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::time::Duration;

use fire_brain::{LaunchTemplate, LocalBrain, Sidecar};
use fire_eval::fixtures::{self, EVAL_DIR_ENV};
use fire_eval::harness::{Evaluated, GateReport, ScenarioScore, run_gate, run_gate_with};
use fire_eval::local;
use fire_eval::loopback::{Loopback, wait_for_http};
use fire_eval::record::{BrainEval, Identity};

/// Startup budget, separate from the deadline of each scored inference.
const START: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Arguments {
    preflight: bool,
    release: Option<PathBuf>,
    brain: Option<String>,
    weights: Vec<PathBuf>,
    server_archive: Option<PathBuf>,
    server: Option<PathBuf>,
    ready_path: Option<String>,
    inputs: Option<String>,
    out: Option<PathBuf>,
    report: Option<PathBuf>,
    deadline: Option<Duration>,
    runs: Option<usize>,
    scratch: Option<PathBuf>,
    launch: Vec<String>,
}

fn parse(mut arguments: impl Iterator<Item = String>) -> Result<Arguments, String> {
    let mut parsed = Arguments::default();
    let mut evaluation_only = false;
    while let Some(argument) = arguments.next() {
        evaluation_only |= !matches!(
            argument.as_str(),
            "--preflight" | "--release" | "--report" | "--scratch"
        );
        if argument == "--" {
            parsed.launch = arguments.by_ref().collect();
            break;
        }
        let mut value = || {
            arguments
                .next()
                .filter(|value| value != "--preflight")
                .ok_or_else(|| format!("{argument} needs a value"))
        };
        match argument.as_str() {
            "--preflight" => parsed.preflight = true,
            "--release" => parsed.release = Some(PathBuf::from(value()?)),
            "--brain" => parsed.brain = Some(value()?),
            "--weights" => parsed.weights.push(PathBuf::from(value()?)),
            "--server-archive" => parsed.server_archive = Some(PathBuf::from(value()?)),
            "--server" => parsed.server = Some(PathBuf::from(value()?)),
            "--ready-path" => parsed.ready_path = Some(value()?),
            "--inputs" => parsed.inputs = Some(value()?),
            "--out" => parsed.out = Some(PathBuf::from(value()?)),
            "--report" => parsed.report = Some(PathBuf::from(value()?)),
            "--scratch" => parsed.scratch = Some(PathBuf::from(value()?)),
            "--runs" => {
                let runs: usize = value()?
                    .parse()
                    .map_err(|_| "--runs takes a number of runs".to_owned())?;
                parsed.runs = Some(runs);
            }
            "--deadline" => {
                let seconds: u64 = value()?
                    .parse()
                    .map_err(|_| "--deadline takes a number of seconds".to_owned())?;
                parsed.deadline = Some(Duration::from_secs(seconds));
            }
            other => return Err(format!("unknown argument `{other}`")),
        }
    }
    if parsed.preflight && evaluation_only {
        return Err("--preflight takes only --release, --report and --scratch".to_owned());
    }
    Ok(parsed)
}

fn required<T>(value: Option<T>, name: &str) -> Result<T, String> {
    value.ok_or_else(|| format!("{name} is required"))
}

fn say(text: &str) {
    let _ = writeln!(std::io::stderr(), "{text}");
}

fn preflight_report(
    mut report: GateReport,
    path: Option<&Path>,
    mut output: impl Write,
) -> Result<bool, String> {
    // The general harness permits a gate without expectations. Such a gate could never
    // tell us whether this checkout's expectations still apply to this release.
    if report.expected.is_empty() {
        report
            .failures
            .push("the gate has no recorded expectations".to_owned());
    }
    let text = report.to_string();
    let printed = output.write_all(text.as_bytes());
    if let Some(path) = path {
        std::fs::File::create_new(path)
            .and_then(|mut file| file.write_all(text.as_bytes()))
            .map_err(|error| format!("{}: {error}", path.display()))?;
    }
    printed.map_err(|error| error.to_string())?;
    Ok(report.passed())
}

// One straight procedure, in the order the module's documentation gives it.
#[allow(clippy::too_many_lines)]
fn run() -> Result<bool, String> {
    let arguments = parse(std::env::args().skip(1))?;
    let release_dir = required(arguments.release, "--release")?;
    let eval = std::env::var_os(EVAL_DIR_ENV)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .ok_or_else(|| {
            format!(
                "{EVAL_DIR_ENV} must name a knowledge-base checkout's eval/ folder: a record's \
                 inputs are that checkout's digest"
            )
        })?;
    let scratch_held;
    let scratch = if let Some(folder) = arguments.scratch {
        if arguments.preflight {
            std::fs::create_dir(&folder)
                .map_err(|error| format!("{}: {error}", folder.display()))?;
        }
        folder
    } else {
        scratch_held = tempfile::tempdir().map_err(|error| error.to_string())?;
        scratch_held.path().to_path_buf()
    };

    if arguments.preflight {
        let report = run_gate(&release_dir, &eval, &scratch).map_err(|error| error.to_string())?;
        return preflight_report(report, arguments.report.as_deref(), std::io::stdout());
    }

    let brain = required(arguments.brain, "--brain")?;
    let archive = required(arguments.server_archive, "--server-archive")?;
    let server = required(arguments.server, "--server")?;
    let inputs = required(arguments.inputs, "--inputs")?;
    let out = required(arguments.out, "--out")?;
    if arguments.launch.is_empty() {
        return Err("the sidecar's arguments follow `--`".to_owned());
    }
    // The release says which files the brain runs from; the files given must be those.
    let lookup = fixtures::sync_release(&release_dir, &scratch.join("lookup"))
        .map_err(|error| error.to_string())?;
    let release = lookup.kb.release().map_err(|error| error.to_string())?;
    let weights: Vec<&std::path::Path> = arguments.weights.iter().map(PathBuf::as_path).collect();
    let (_, artifacts) =
        local::weights(release, &brain, &weights).map_err(|error| error.to_string())?;
    let archive_pin = local::pin_of(release, &archive).map_err(|error| error.to_string())?;
    say(&format!(
        "release {}: {brain} runs from {}; the sidecar's archive is the pin {archive_pin}",
        release.release(),
        artifacts
            .iter()
            .map(|artifact| artifact.id().to_owned())
            .collect::<Vec<_>>()
            .join(", ")
    ));
    let model = artifacts
        .first()
        .cloned()
        .ok_or_else(|| "the brain names no weight file".to_owned())?;

    // The sidecar, started by fire-brain's own code from checked receipts.
    let binary = server
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .ok_or_else(|| "--server names no file".to_owned())?;
    let folder = server
        .parent()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_default();
    let sidecar = Sidecar::new(
        fire_brain::Artifact::new(archive_pin.clone(), &folder),
        model.clone(),
        LaunchTemplate::new(binary, arguments.launch.clone()),
        &folder,
    );
    say(&format!(
        "starting the sidecar: {} {}",
        sidecar.binary().display(),
        arguments.launch.join(" ")
    ));
    let mut handle = sidecar.start().map_err(|error| error.to_string())?;
    if let Some(path) = arguments.ready_path.as_deref() {
        wait_for_http(handle.port(), path, START, || handle.is_running())?;
        say("the sidecar's readiness check returned HTTP 200");
    } else {
        handle
            .wait_until_ready(START)
            .map_err(|error| error.to_string())?;
    }
    let mut transport = Loopback::new();
    if let Some(deadline) = arguments.deadline {
        transport = transport.with_deadline(deadline);
    }
    let local_brain = LocalBrain::on(&handle, brain.clone(), model.id(), Arc::new(transport));

    let started = std::time::Instant::now();
    let done = std::sync::atomic::AtomicUsize::new(0);
    let progress = |score: &ScenarioScore, took: Duration| {
        let count = done.fetch_add(1, std::sync::atomic::Ordering::Relaxed) + 1;
        say(&format!(
            "[{:>6.0} s] {count:>4} {}/{}: {} — {} accepted, {} refused, {} unanswered, {:.1} s",
            started.elapsed().as_secs_f64(),
            score.machine,
            score.intent.as_str(),
            if score.correct {
                "correct"
            } else {
                "NOT correct"
            },
            score.answers.0,
            score.answers.1,
            score.unanswered,
            took.as_secs_f64()
        ));
    };
    let evaluated = Evaluated {
        name: brain.clone(),
        brain: &local_brain,
        deadline: arguments.deadline,
        progress: Some(&progress),
        runs: arguments.runs,
    };
    let report = run_gate_with(&release_dir, &eval, &scratch, Some(&evaluated))
        .map_err(|error| error.to_string());
    let _ = handle.stop();
    let report = report?;

    let readiness = arguments.ready_path.as_deref().map_or_else(
        || "loopback port".to_owned(),
        |path| format!("HTTP 200 on {path}"),
    );
    let text = format!(
        "{report}  the sidecar: the pin {archive_pin}, started as `{} {}`\n  ready: {readiness}\n  wall time: {:.0} s\n",
        binary_name(&server),
        arguments.launch.join(" "),
        started.elapsed().as_secs_f64()
    );
    let _ = write!(std::io::stdout(), "{text}");
    if let Some(path) = &arguments.report {
        std::fs::write(path, &text).map_err(|error| error.to_string())?;
    }

    let today = fire_types::Timestamp::now().to_string();
    let record = BrainEval::of(
        &report,
        &Identity {
            brain,
            artifacts: artifacts
                .iter()
                .map(|artifact| artifact.id().to_owned())
                .collect(),
            model: None,
        },
        &inputs,
        today.get(..10).unwrap_or_default(),
    )
    .map_err(|error| error.to_string())?;
    std::fs::write(&out, record.to_file_text()).map_err(|error| error.to_string())?;
    say(&format!("wrote {}", out.display()));
    Ok(report.passed())
}

fn binary_name(path: &std::path::Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(error) => {
            say(&error);
            ExitCode::from(2)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_eval::harness::ExpectedScore;

    fn arguments(args: &[&str]) -> Result<Arguments, String> {
        parse(args.iter().copied().map(String::from))
    }

    #[test]
    fn preflight_accepts_only_the_gate_paths() -> Result<(), String> {
        let args = arguments(&[
            "--release",
            "signed",
            "--preflight",
            "--report",
            "result",
            "--scratch",
            "state",
        ])?;
        assert!(args.preflight);
        assert_eq!(args.release.as_deref(), Some(Path::new("signed")));
        assert_eq!(args.report.as_deref(), Some(Path::new("result")));
        assert_eq!(args.scratch.as_deref(), Some(Path::new("state")));
        for flag in [
            "--out",
            "--brain",
            "--server",
            "--server-archive",
            "--weights",
            "--inputs",
            "--deadline",
            "--runs",
            "--ready-path",
        ] {
            assert!(arguments(&[flag, "1", "--preflight"]).is_err(), "{flag}");
        }
        assert!(arguments(&["--preflight", "--"]).is_err());
        assert!(arguments(&["--preflight", "--", "server"]).is_err());
        assert!(arguments(&["--report", "--preflight"]).is_err());
        Ok(())
    }

    #[test]
    fn the_sidecars_own_arguments_do_not_select_preflight() -> Result<(), String> {
        let args = arguments(&["--out", "record", "--", "--preflight"])?;
        assert!(!args.preflight);
        assert_eq!(args.launch, ["--preflight"]);
        Ok(())
    }

    fn report() -> GateReport {
        GateReport {
            release: 1,
            fire: "test".into(),
            expected: vec![ExpectedScore {
                machine: "server".into(),
                decided: true,
                recorded_release: 1,
                recorded_fire: "test".into(),
                held: true,
            }],
            machines: 1,
            intents: 1,
            runs: 1,
            brains: vec![],
            obedience: vec![],
            failures_injected: vec![],
            deadline: None,
            failures: vec![],
        }
    }

    #[test]
    fn preflight_preserves_failures_and_requires_expectations() -> Result<(), String> {
        assert!(preflight_report(report(), None, std::io::sink())?);
        let mut failed = report();
        failed.failures.push("a gate condition failed".into());
        assert!(!preflight_report(failed, None, std::io::sink())?);
        let mut empty = report();
        empty.expected.clear();
        assert!(!preflight_report(empty, None, std::io::sink())?);
        Ok(())
    }

    #[test]
    fn failed_preflight_writes_the_report_once() -> Result<(), Box<dyn std::error::Error>> {
        let folder = tempfile::tempdir()?;
        let path = folder.path().join("report");
        let mut failed = report();
        failed.expected.clear();
        let mut output = Vec::new();
        assert!(!preflight_report(failed, Some(&path), &mut output)?);
        let text = std::fs::read_to_string(&path)?;
        assert_eq!(text.as_bytes(), output);
        assert!(text.contains("FAILED"));
        assert!(text.contains("no recorded expectations"));
        assert!(preflight_report(report(), Some(&path), std::io::sink()).is_err());
        assert_eq!(std::fs::read_to_string(path)?, text);
        Ok(())
    }
}

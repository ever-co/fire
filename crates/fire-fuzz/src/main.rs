// SPDX-License-Identifier: Apache-2.0
//! `fire-fuzz [--budget smoke|release] [--target <name>] [--seconds <n>] [--seed <n>] [--jobs <n>]`:
//! runs the targets (spec F20, D-F20-14), saves a failing input under `regressions/<target>/`,
//! and exits non-zero when one is found. `cargo xtask fuzz` runs it. `--jobs` runs that many
//! targets at once, each still for its whole budget (D-F20-39); the lines are printed in the
//! targets' order.

use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;

use fire_fuzz::{Budget, RELEASE_TIME, SMOKE_INPUTS, SMOKE_SEED, run_all};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut out = std::io::stdout().lock();
    let mut budget = Budget::Inputs(SMOKE_INPUTS);
    // A seed given on the line wins, wherever it stands; otherwise the release budget walks a
    // new sequence each time, and the smoke budget always the same one.
    let mut given_seed: Option<u64> = None;
    let mut release = false;
    let mut only: Option<String> = None;
    let mut jobs = 1_usize;
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        let value = rest.next().map(String::as_str);
        match (flag.as_str(), value) {
            ("--budget", Some("smoke")) => {
                budget = Budget::Inputs(SMOKE_INPUTS);
                release = false;
            }
            ("--budget", Some("release")) => {
                budget = Budget::Time(RELEASE_TIME);
                release = true;
            }
            ("--seconds", Some(seconds)) => match seconds.parse() {
                Ok(seconds) => budget = Budget::Time(Duration::from_secs(seconds)),
                Err(_) => return usage(&mut out),
            },
            ("--seed", Some(value)) => match value.parse() {
                Ok(value) => given_seed = Some(value),
                Err(_) => return usage(&mut out),
            },
            ("--jobs", Some(value)) => match value.parse() {
                Ok(value) if value >= 1 => jobs = value,
                _ => return usage(&mut out),
            },
            ("--target", Some(name)) => only = Some(name.to_owned()),
            _ => return usage(&mut out),
        }
    }
    let seed = given_seed.unwrap_or_else(|| if release { clock_seed() } else { SMOKE_SEED });
    let targets: Vec<_> = fire_fuzz::targets()
        .into_iter()
        .filter(|target| only.as_deref().is_none_or(|name| name == target.name))
        .collect();
    if targets.is_empty() {
        return usage(&mut out);
    }
    let _ = writeln!(out, "seed {seed}");
    let outcomes = run_all(&targets, budget, seed, jobs);
    let mut failed = false;
    for (target, outcome) in targets.iter().zip(outcomes) {
        match outcome.failure {
            None => {
                let _ = writeln!(
                    out,
                    "{:<20} ok      {} inputs ({})",
                    target.name, outcome.inputs, target.what
                );
            }
            Some((input, said)) => {
                failed = true;
                let saved = fire_fuzz::save_regression(target.name, &input).map_or_else(
                    |error| format!("not saved: {error}"),
                    |path| path.display().to_string(),
                );
                let _ = writeln!(
                    out,
                    "{:<20} FAILED  after {} inputs: {said}; the input: {saved}; again with \
                     --target {} --seed {seed}",
                    target.name, outcome.inputs, target.name
                );
            }
        }
    }
    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

/// A release run walks a new sequence each time; the seed is printed, so it can be walked again.
fn clock_seed() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(SMOKE_SEED, |since| since.as_secs())
}

fn usage(out: &mut impl Write) -> ExitCode {
    let _ = writeln!(
        out,
        "usage: fire-fuzz [--budget smoke|release] [--target <name>] [--seconds <n>] [--seed <n>] \
         [--jobs <n>]"
    );
    let names: Vec<&str> = fire_fuzz::targets().iter().map(|t| t.name).collect();
    let _ = writeln!(out, "targets: {}", names.join(", "));
    ExitCode::from(2)
}

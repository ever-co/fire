// SPDX-License-Identifier: Apache-2.0
//! The fuzz harness (spec F20, D-F20-14 and D-F20-37): every parser of outside input that Fire
//! has, as a function over bytes, driven from seeds by deterministic mutations — bit flips,
//! truncations, splices, repeated and huge lengths — with every panic caught and the input that
//! caused it kept.
//!
//! It runs on the pinned stable toolchain, with no tool installed beside it. Two budgets: `smoke`,
//! a fixed seed and a few thousand inputs a target, inside `cargo test` on every change; and
//! `release`, ten minutes a target (`cargo xtask fuzz --budget release`, RC-13). A failing input
//! is saved under `regressions/<target>/` by the release run and replayed by a test from then on.
//! The targets are written so that a coverage-guided driver can call the same functions later.
//!
//! Never shipped.

pub mod mutate;
pub mod targets;

use std::fmt::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

pub use mutate::Rng;
pub use targets::{Target, targets};

/// The largest input a mutation makes: a parser is asked about hostile content, not about
/// whether the harness can allocate.
pub const MAX_INPUT: usize = 1024 * 1024;

/// The smoke budget: inputs a target.
pub const SMOKE_INPUTS: usize = 3000;
/// The seed the smoke budget always starts from.
pub const SMOKE_SEED: u64 = 0x00F1_2E5E_ED00;

/// The release budget a target (RC-13).
pub const RELEASE_TIME: Duration = Duration::from_secs(600);

/// How long a run goes on.
#[derive(Debug, Clone, Copy)]
pub enum Budget {
    /// This many inputs.
    Inputs(usize),
    /// Until this much time has passed.
    Time(Duration),
}

/// What a run of one target came to.
#[derive(Debug)]
pub struct Outcome {
    /// The target's name.
    pub target: &'static str,
    /// Inputs tried, seeds included.
    pub inputs: usize,
    /// The first input that made the target panic, and what it said.
    pub failure: Option<(Vec<u8>, String)>,
}

/// This crate's folder: its regressions are kept under it.
pub fn home() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The repository, where some targets find seed files of the tests.
pub fn repository() -> PathBuf {
    home().join("../..")
}

/// Calls a target with one input; `Err` holds what a panic said.
pub fn call(target: &Target, input: &[u8]) -> Result<(), String> {
    catch_unwind(AssertUnwindSafe(|| (target.run)(input))).map_err(|panic| {
        panic
            .downcast_ref::<&str>()
            .map(|said| (*said).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a panic with no message".to_owned())
    })
}

/// Runs a target from its seeds within a budget, stopping at the first panic.
pub fn run(target: &Target, seeds: &[Vec<u8>], budget: Budget, seed: u64) -> Outcome {
    let mut rng = Rng::new(seed ^ fnv(target.name));
    let started = Instant::now();
    let mut inputs = 0;
    let fallback = [Vec::new()];
    let seeds = if seeds.is_empty() {
        &fallback[..]
    } else {
        seeds
    };
    loop {
        let more = match budget {
            Budget::Inputs(most) => inputs < most,
            Budget::Time(time) => started.elapsed() < time,
        };
        if !more {
            break;
        }
        // Every seed as it is first, then mutations of them.
        let input = if inputs < seeds.len() {
            seeds[inputs].clone()
        } else {
            let base = &seeds[rng.below(seeds.len())];
            mutate::mutate(&mut rng, base, seeds)
        };
        inputs += 1;
        if let Err(said) = call(target, &input) {
            return Outcome {
                target: target.name,
                inputs,
                failure: Some((input, said)),
            };
        }
    }
    Outcome {
        target: target.name,
        inputs,
        failure: None,
    }
}

/// Runs every target within `budget`, `jobs` at once (spec F20, D-F20-39), and answers their
/// outcomes in the targets' order. Each target walks its own sequence from `seed`, so the outcome
/// of one does not depend on how many run beside it; with the release budget each still runs its
/// whole time.
pub fn run_all(targets: &[Target], budget: Budget, seed: u64, jobs: usize) -> Vec<Outcome> {
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<Option<Outcome>>> = Mutex::new(
        std::iter::repeat_with(|| None)
            .take(targets.len())
            .collect(),
    );
    std::thread::scope(|scope| {
        for _ in 0..jobs.clamp(1, targets.len().max(1)) {
            scope.spawn(|| {
                loop {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(target) = targets.get(at) else {
                        break;
                    };
                    let seeds = seeds(target);
                    let outcome = run(target, &seeds, budget, seed);
                    if let Ok(mut done) = done.lock() {
                        done[at] = Some(outcome);
                    }
                }
            });
        }
    });
    done.into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .into_iter()
        .zip(targets)
        .map(|(outcome, target)| {
            outcome.unwrap_or_else(|| Outcome {
                target: target.name,
                inputs: 0,
                failure: Some((Vec::new(), "the target's run did not end".to_owned())),
            })
        })
        .collect()
}

/// A target's name as a number, so that each target walks its own sequence from one seed.
fn fnv(name: &str) -> u64 {
    name.bytes().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// The folder of a target's saved failing inputs.
pub fn regressions_dir(target: &str) -> PathBuf {
    home().join("regressions").join(target)
}

/// A target's saved failing inputs, by file.
pub fn regressions(target: &str) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found: Vec<(PathBuf, Vec<u8>)> = std::fs::read_dir(regressions_dir(target))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|entry| entry.path().is_file())
        .filter_map(|entry| Some((entry.path(), std::fs::read(entry.path()).ok()?)))
        .collect();
    found.sort();
    found
}

/// Saves a failing input under its target, named by its hash; returns where.
pub fn save_regression(target: &str, input: &[u8]) -> std::io::Result<PathBuf> {
    use sha2::{Digest, Sha256};
    let dir = regressions_dir(target);
    std::fs::create_dir_all(&dir)?;
    let digest = Sha256::digest(input);
    let name = digest.iter().take(8).fold(String::new(), |mut name, byte| {
        let _ = write!(name, "{byte:02x}");
        name
    });
    let path = dir.join(format!("{name}.bin"));
    std::fs::write(&path, input)?;
    Ok(path)
}

/// The seeds of a target: its own, built in code, and any files under `corpus/<target>/`.
pub fn seeds(target: &Target) -> Vec<Vec<u8>> {
    let mut seeds = (target.seeds)(&repository());
    let dir = home().join("corpus").join(target.name);
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
        .collect();
    files.sort();
    seeds.extend(files.iter().filter_map(|path| std::fs::read(path).ok()));
    seeds
}

/// A path's file, for a seed read from the repository; empty when it is not there.
pub fn file(root: &Path, relative: &str) -> Vec<Vec<u8>> {
    std::fs::read(root.join(relative))
        .map(|bytes| vec![bytes])
        .unwrap_or_default()
}

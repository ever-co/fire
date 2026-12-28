// SPDX-License-Identifier: Apache-2.0
//! `fire probe` — describe this machine (spec F02, D-F02-31).
//!
//! The command builds the probe's options from the flags, calls `fire-probe`, and renders either
//! the document or a short summary. It holds no logic of its own, and every judgement a reader
//! might want — is this machine big enough, is that driver too old — is deliberately absent: the
//! knowledge base decides those over this document.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fire_probe::{ProbeError, ProbeOptions};
use fire_state::{Os, ProcessEnv, RelPath, Resolved, Scrub, StateDir, layout};
use fire_types::{InstallScope, MachineProfile, MeasurementUnit, ProbeDepth};

use crate::build_info;
use crate::cli::GlobalArgs;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// How many captures are kept beside the current one (architecture §12).
const KEEP_PROFILES: usize = 20;
/// Where the current profile is written.
const PROFILE: &str = "machine/profile.json";
/// Where the earlier ones are kept.
const PROFILES: &str = "machine/profiles";

/// What the allocation test does, said before it is asked for (spec F02, D-F02-63).
fn allocation_sentence(percent: u8) -> String {
    format!(
        "This allocates up to {percent} per cent of each graphics card's free memory for about a \
         second; a program using a card may fail meanwhile."
    )
}

/// Whether the graphics allocation test runs, and with what share (spec F02, D-F02-63): only when
/// `--gpu-allocation` was given, and then only after a yes — `--yes`, or a `y` or `yes` typed
/// at the terminal. Without a terminal and without `--yes` it is refused before anything is
/// read, with the sentence that says what it would have done. `ask` puts the question and
/// answers the line typed (`None`: nothing could be read).
pub(crate) fn allocation_consent(
    percent: Option<u8>,
    yes: bool,
    terminal: bool,
    ask: impl FnOnce(&str) -> Option<String>,
) -> Result<Option<fire_probe::measure::gpu_allocation::GpuAllocation>, CliError> {
    let Some(percent) = percent else {
        return Ok(None);
    };
    let request = fire_probe::measure::gpu_allocation::GpuAllocation {
        share_percent: percent,
    };
    let sentence = allocation_sentence(percent);
    if yes {
        return Ok(Some(request));
    }
    if !terminal {
        return Err(CliError::usage(format!(
            "{sentence} Without a terminal to ask on, pass --yes to run it."
        )));
    }
    let answer = ask(&format!("{sentence}\nRun it? [y/N] ")).unwrap_or_default();
    Ok(matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes").then_some(request))
}

/// [`allocation_consent`] at this process's own terminal.
pub(crate) fn consent(
    percent: Option<u8>,
    yes: bool,
) -> Result<Option<fire_probe::measure::gpu_allocation::GpuAllocation>, CliError> {
    allocation_consent(
        percent,
        yes,
        std::io::IsTerminal::is_terminal(&std::io::stdin()),
        ask_on_terminal,
    )
}

/// Puts the question on standard error and reads one line of standard input.
fn ask_on_terminal(question: &str) -> Option<String> {
    use std::io::Write as _;
    let mut error = std::io::stderr().lock();
    let _ = write!(error, "{question}");
    let _ = error.flush();
    let mut line = String::new();
    std::io::stdin().read_line(&mut line).ok()?;
    Some(line)
}

/// `fire probe`.
pub(crate) fn run(
    global: &GlobalArgs,
    full: bool,
    out: Option<&Path>,
    save: bool,
    allocation: Option<fire_probe::measure::gpu_allocation::GpuAllocation>,
) -> Result<Report, CliError> {
    // A probe needs no state root; `--save` is what needs one, and the measurement likes one.
    let resolved = resolve(global).ok();
    let root = resolved.as_ref().map(|resolved| resolved.root.clone());
    if save {
        let root = root.as_deref().ok_or_else(|| {
            CliError::usage("`--save` needs a state root; pass --state-dir or set FIRE_STATE_DIR")
        })?;
        layout::check_writable(root)?;
    }

    let install = root
        .as_deref()
        .and_then(|root| fire_state::inspect(root).ok())
        .and_then(|inspection| inspection.install);
    let models_dir = model_store(root.as_deref());

    let options = ProbeOptions::new(build_info::VERSION)
        .with_depth(if full {
            ProbeDepth::Full
        } else {
            ProbeDepth::Fast
        })
        .with_folders(root.clone(), models_dir)
        .with_machine_id(install.map(|install| install.machine_id))
        // A measurement says what else the machine was doing while it ran.
        .with_load(std::sync::Arc::new(fire_engines::MachineLoad));
    // The synced release's scan in place of the probe's bridge list (spec F02, D-F02-73); the
    // bridge list before a release is synced, or without a state root.
    let options = match root
        .as_deref()
        .and_then(|root| fire_kb::Kb::open(root).ok())
        .and_then(|kb| {
            kb.release()
                .ok()
                .map(|release| fire_probe::scan::beside_the_bridge(release.scan_spec()))
        }) {
        Some(scan) => options.with_scan(scan),
        None => options,
    };
    // The allocation test, only when the person said yes to it (D-F02-63); the probe's own
    // allocator, through Vulkan.
    let options = match allocation {
        Some(request) => options.with_gpu_allocation(request, None),
        None => options,
    };

    let mut profile = fire_probe::probe(&options)?;
    // Each install found is asked once whether it answers, on the loopback address its
    // specification names; the probe asks nothing (spec F02, D-F02-73).
    let liveness = fire_engines::liveness::ask_each(
        &mut profile.engines,
        &mut profile.unknown,
        &options.scan,
        &fire_engines::liveness::LIMITS,
    );
    // Which of the release's installs answered, for a predicate (spec F03, D-F03-51).
    fire_probe::scan::answered(&mut profile.found, &liveness.asked, liveness.answering);

    if let Some(path) = out {
        write_document(&profile, path)?;
    }
    if save {
        let root = root.as_deref().unwrap_or_else(|| Path::new("."));
        store(root, &profile)?;
    }

    let text = summary(&profile, out, save);
    Ok(Report::new(&profile, text))
}

fn resolve(global: &GlobalArgs) -> Result<Resolved, CliError> {
    let scope = global.scope.map(InstallScope::from);
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        scope,
        Os::current(),
        &ProcessEnv,
    )?)
}

/// The model store the settings name, so its volume is the one that is measured.
fn model_store(root: Option<&Path>) -> Option<PathBuf> {
    let root = root?;
    let dir = StateDir::new(root);
    let config: fire_types::Config = dir.read_json(&RelPath::new("config.json").ok()?).ok()??;
    config.models_dir.map(PathBuf::from)
}

/// Writes the document where the caller asked for it.
fn write_document(profile: &MachineProfile, path: &Path) -> Result<(), CliError> {
    let mut text = serde_json::to_string_pretty(profile).map_err(|error| ProbeError::Output {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    text.push('\n');
    std::fs::write(path, text).map_err(|error| ProbeError::Output {
        path: path.display().to_string(),
        reason: error.to_string(),
    })?;
    Ok(())
}

/// Writes the profile into the state root, keeping the last [`KEEP_PROFILES`] captures beside it.
///
/// Every write goes through `fire-state`, under the single-writer lock (spec F02, D-F02-30).
pub(crate) fn store(root: &Path, profile: &MachineProfile) -> Result<(), CliError> {
    let dir = StateDir::new(root);
    let lock = crate::writer::acquire(root, "probe", build_info::VERSION)?;
    let current = RelPath::new(PROFILE)?;
    let folder = RelPath::new(PROFILES)?;
    dir.ensure_dir(&lock, &folder)?;

    // The previous capture moves aside first, so there is never a moment without a profile.
    if let Some(previous) = dir.read_json::<MachineProfile>(&current)? {
        let name = archive_name(&previous.captured_at.to_string());
        dir.write_json(&lock, &folder.join(&name)?, &previous, Scrub::Secrets)?;
    }
    dir.write_json(&lock, &current, profile, Scrub::Secrets)?;
    prune(&dir.path(&folder));
    Ok(())
}

/// The file name a capture is kept under. A colon is not allowed in a Windows path, and F01's
/// path type refuses one, so the timestamp's colons become hyphens.
fn archive_name(captured_at: &str) -> String {
    format!("{}.json", captured_at.replace(':', "-"))
}

/// Deletes the oldest captures beyond the ones that are kept.
fn prune(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    let mut names: Vec<_> = entries
        .flatten()
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| {
            std::path::Path::new(name)
                .extension()
                .is_some_and(|kind| kind == "json")
        })
        .collect();
    if names.len() <= KEEP_PROFILES {
        return;
    }
    // The names are timestamps, so sorting them is sorting by time.
    names.sort_unstable();
    let extra = names.len() - KEEP_PROFILES;
    for name in names.into_iter().take(extra) {
        let _ = std::fs::remove_file(folder.join(name));
    }
}

/// The readable summary. Facts only: nothing here is a verdict.
#[allow(
    clippy::too_many_lines,
    reason = "one block of the document per line of output"
)]
fn summary(profile: &MachineProfile, out: Option<&Path>, saved: bool) -> String {
    let mut text = String::new();
    let os = &profile.os;
    let _ = writeln!(
        text,
        "machine:   {} {} {}{}, {}{}",
        family(profile),
        os.version.as_deref().unwrap_or("?"),
        os.build
            .as_deref()
            .map(|build| format!("(build {build}) "))
            .unwrap_or_default(),
        arch(profile),
        form_factor(profile),
        power(profile),
    );

    let cores = &profile.cpu.cores;
    let kinds = match (cores.performance, cores.efficiency) {
        (Some(performance), Some(efficiency)) if efficiency > 0 => {
            format!("{performance} performance + {efficiency} efficiency cores")
        }
        (Some(performance), _) => format!("{performance} cores"),
        _ => format!("{} logical processors", cores.logical),
    };
    let _ = writeln!(
        text,
        "processor: {} — {kinds}, {} logical{}",
        profile.cpu.model.as_deref().unwrap_or("unknown"),
        cores.logical,
        instruction_sets(profile),
    );

    let memory = &profile.memory;
    let _ = writeln!(
        text,
        "memory:    {} total{}{}{}",
        gib(memory.total_bytes),
        memory
            .available_bytes
            .map(|bytes| format!(", {} available", gib(bytes)))
            .unwrap_or_default(),
        memory
            .kind
            .map(|kind| format!(
                ", {} {} MT/s",
                word(kind),
                memory.configured_mts.unwrap_or(0)
            ))
            .unwrap_or_default(),
        memory
            .theoretical_bandwidth_gbps
            .map(|gbps| format!(" — {gbps:.1} GB/s theoretical"))
            .unwrap_or_default(),
    );

    for (index, gpu) in profile.gpus.iter().enumerate() {
        let label = if index == 0 {
            "graphics:  "
        } else {
            "           "
        };
        let _ = writeln!(
            text,
            "{label}{} {} {}{}{}",
            gpu.id,
            word(gpu.vendor),
            gpu.name.as_deref().unwrap_or("unknown"),
            gpu.vram_total_bytes
                .map(|bytes| format!(" — {} total", gib(bytes)))
                .unwrap_or_default(),
            gpu.driver
                .version
                .as_deref()
                .map(|version| format!(", driver {version}"))
                .unwrap_or_default(),
        );
    }
    if profile.gpus.is_empty() {
        let _ = writeln!(text, "graphics:  none found");
    }

    for volume in &profile.storage {
        if volume.holds.is_empty() {
            continue;
        }
        let roles: Vec<String> = volume.holds.iter().map(|role| word(*role)).collect();
        let _ = writeln!(
            text,
            "storage:   {} {} — {} free of {}, {} ({})",
            volume.mount,
            volume.filesystem.as_deref().unwrap_or("?"),
            volume.free_bytes.map_or_else(|| "?".to_owned(), gib),
            volume.total_bytes.map_or_else(|| "?".to_owned(), gib),
            word(volume.media),
            roles.join(", "),
        );
    }

    let models: usize = profile
        .model_stores
        .iter()
        .map(|store| store.models.len())
        .sum();
    let _ = writeln!(
        text,
        "models:    {} store(s) scanned, {models} model file(s) found; {} engine(s) installed",
        profile.model_stores.len(),
        profile
            .engines
            .iter()
            .filter(|engine| engine.installed)
            .count(),
    );

    if let Some(measurements) = &profile.measurements {
        for entry in &measurements.entries {
            let _ = writeln!(
                text,
                "measured:  {} {} {}",
                word(entry.kind),
                format_value(entry.value),
                unit(entry.unit),
            );
        }
    }

    let _ = writeln!(
        text,
        "unknown:   {} fact(s) could not be read (--json for the list)",
        profile.unknown.len()
    );
    if !profile.warnings.is_empty() {
        let observed: Vec<String> = profile
            .warnings
            .iter()
            .map(|raised| word(raised.code))
            .collect();
        let _ = writeln!(text, "warnings:  {}", observed.join(", "));
    }
    let _ = write!(text, "hash:      {}", profile.profile_hash);
    if let Some(path) = out {
        let _ = write!(text, "\nwritten:   {}", path.display());
    }
    if saved {
        let _ = write!(text, "\nsaved:     {PROFILE}");
    }
    text
}

fn family(profile: &MachineProfile) -> String {
    word(profile.os.family)
}

fn arch(profile: &MachineProfile) -> String {
    word(profile.os.arch)
}

fn form_factor(profile: &MachineProfile) -> String {
    word(profile.power.form_factor)
}

fn power(profile: &MachineProfile) -> &'static str {
    match profile.power.ac_online {
        Some(true) => ", on mains power",
        Some(false) => ", on battery",
        None => "",
    }
}

/// The instruction sets worth naming in one line, in the order a reader looks for them.
fn instruction_sets(profile: &MachineProfile) -> String {
    let isa = &profile.cpu.isa;
    let named = [
        ("avx2", isa.avx2),
        ("avx512f", isa.avx512f),
        ("avx_vnni", isa.avx_vnni),
        ("amx_int8", isa.amx_int8),
        ("neon", isa.neon),
        ("i8mm", isa.i8mm),
        ("sve2", isa.sve2),
    ];
    let present: Vec<&str> = named
        .iter()
        .filter(|(_, value)| *value == Some(true))
        .map(|(name, _)| *name)
        .collect();
    if present.is_empty() {
        String::new()
    } else {
        format!(", {}", present.join(" "))
    }
}

/// A number of bytes in the unit a person reads memory in.
#[allow(
    clippy::cast_precision_loss,
    reason = "a size shown to a person is a real number"
)]
fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
}

fn format_value(value: f64) -> String {
    if value >= 1_000_000.0 {
        format!("{value:.0}")
    } else {
        format!("{value:.1}")
    }
}

fn unit(unit: MeasurementUnit) -> &'static str {
    match unit {
        MeasurementUnit::Gbps => "GB/s",
        MeasurementUnit::Mbps => "MB/s",
        MeasurementUnit::Iops => "reads/s",
        MeasurementUnit::Bytes => "bytes",
    }
}

/// The word an enumeration serialises to, which is what a reader of the profile sees too.
fn word<T: serde::Serialize>(value: T) -> String {
    match serde_json::to_value(value) {
        Ok(serde_json::Value::String(text)) => text,
        _ => "?".to_owned(),
    }
}

impl From<ProbeError> for CliError {
    fn from(error: ProbeError) -> Self {
        let code = match &error {
            ProbeError::InvalidScanSpec { .. } => ExitCode::Usage,
            ProbeError::Translated => ExitCode::UnsupportedPlatform,
            ProbeError::Output { .. } => ExitCode::Failed,
        };
        Self {
            code,
            message: error.to_string(),
            holder_pid: None,
            reason: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The allocation test's consent (spec F02, D-F02-63, A-F02-54). No answer here ever runs
    /// it: the probe is not called by these tests.
    #[test]
    fn the_allocation_test_runs_only_after_a_yes() {
        let never = |_: &str| -> Option<String> { panic!("nobody may be asked") };
        // Not asked for: nothing to consent to.
        assert_eq!(allocation_consent(None, false, true, never).unwrap(), None);
        // `--yes`: granted without a question.
        let granted = allocation_consent(Some(50), true, false, never).unwrap();
        assert_eq!(granted.map(|request| request.share_percent), Some(50));
        // No terminal and no `--yes`: refused before anything is read, saying what it does.
        let refused = allocation_consent(Some(50), false, false, never).unwrap_err();
        assert_eq!(refused.code, ExitCode::Usage);
        assert!(
            refused.message.contains("50 per cent"),
            "{}",
            refused.message
        );
        assert!(refused.message.contains("--yes"), "{}", refused.message);
        // At a terminal: the sentence and the question, and only `y` or `yes` runs it.
        for (typed, runs) in [
            ("y\n", true),
            ("YES\n", true),
            ("n\n", false),
            ("\n", false),
            ("sure\n", false),
        ] {
            let mut asked = String::new();
            let answer = allocation_consent(Some(25), false, true, |question| {
                asked = question.to_owned();
                Some(typed.to_owned())
            })
            .unwrap();
            assert_eq!(answer.is_some(), runs, "{typed:?}");
            assert!(asked.contains("25 per cent"), "{asked}");
            assert!(asked.ends_with("Run it? [y/N] "), "{asked}");
        }
        // Nothing could be read: no.
        assert_eq!(
            allocation_consent(Some(25), false, true, |_| None).unwrap(),
            None
        );
    }

    #[test]
    fn an_archive_name_has_no_character_a_windows_path_refuses() {
        let name = archive_name("2026-11-13T10:04:11.250Z");
        assert_eq!(name, "2026-11-13T10-04-11.250Z.json");
        assert!(RelPath::new(&format!("machine/profiles/{name}")).is_ok());
    }

    #[test]
    fn archive_names_sort_by_the_time_they_were_captured() {
        let mut names = [
            archive_name("2026-11-13T10:04:11.250Z"),
            archive_name("2026-02-01T00:00:00.000Z"),
            archive_name("2027-01-01T23:59:59.999Z"),
        ];
        names.sort_unstable();
        assert!(names[0].starts_with("2026-02"));
        assert!(names[2].starts_with("2027-01"));
    }

    #[test]
    fn the_summary_names_facts_and_never_a_verdict() {
        let profile = fire_probe::probe(&ProbeOptions::new("0.0.0-test")).unwrap();
        let text = summary(&profile, None, false);
        assert!(text.contains("machine:"));
        assert!(text.contains("processor:"));
        assert!(text.contains("memory:"));
        assert!(text.contains("hash:"));
        for verdict in [
            "too old",
            "not enough",
            "too small",
            "recommended",
            "should",
        ] {
            assert!(!text.contains(verdict), "the summary says `{verdict}`");
        }
    }
}

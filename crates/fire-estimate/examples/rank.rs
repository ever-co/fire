// SPDX-License-Identifier: Apache-2.0
//! Runs the catalog, the memory planner, the speed estimator and the ranking over a real synced
//! release and a real machine profile, and prints what they answer (spec F06, A-F06-15).
//!
//! This is a development harness, not a command of Fire: `fire plan` is the agent loop's (F09).
//! It exists so that the estimator can be run against real data before that command does, and so
//! that a knowledge-base author can see what a policy, an entry or a prior table does to a
//! ranking: compile the knowledge base, sync it, and point this at the release.
//!
//! ```text
//! cargo run -p fire-estimate --example rank -- \
//!     --index <state root>/kb/releases/<n>/index \
//!     --profile <the document `fire probe --full --out <file>` wrote> \
//!     [--intent balanced] [--task <task>] [--model model.<slug>] [--backend <backend>] [--json]
//! ```
//!
//! `--backend` states the backend every engine of the catalog would run on, which is what the
//! agent loop knows once it has chosen an engine's variant for the machine. Without it a
//! candidate matches only the prior rows that name no backend.

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use fire_estimate::{Inputs, rank};
use fire_kb::profile_facts;
use fire_store::{catalog, disk_plan};
use fire_types::kb::{
    ArticlesIndex, ArtifactsIndex, Backend, ClassesIndex, ModelsIndex, PolicyIndex, ResultsIndex,
    Slot,
};
use fire_types::{Catalog, Intent, KbRef, MachineProfile, RankRequest, Ranking};
use serde::de::DeserializeOwned;
use serde_json::Value;

struct Options {
    index: PathBuf,
    profile: PathBuf,
    intent: Intent,
    task: Option<String>,
    model: Option<String>,
    backend: Option<Backend>,
    json: bool,
}

/// One of a closed list of words, as its type reads it.
fn word<T: DeserializeOwned>(name: &str, what: &str) -> Result<T, String> {
    serde_json::from_value(Value::from(name)).map_err(|_| format!("`{name}` is not {what}"))
}

fn options() -> Result<Options, String> {
    let mut found: BTreeMap<String, String> = BTreeMap::new();
    let mut json = false;
    let mut arguments = std::env::args().skip(1);
    while let Some(name) = arguments.next() {
        if name == "--json" {
            json = true;
            continue;
        }
        let Some(key) = name.strip_prefix("--") else {
            return Err(format!("`{name}` is not an option"));
        };
        let value = arguments
            .next()
            .ok_or_else(|| format!("`{name}` needs a value"))?;
        found.insert(key.to_owned(), value);
    }
    let options = Options {
        index: found
            .remove("index")
            .map(PathBuf::from)
            .ok_or("`--index <folder>` is needed")?,
        profile: found
            .remove("profile")
            .map(PathBuf::from)
            .ok_or("`--profile <file>` is needed")?,
        intent: found
            .remove("intent")
            .map_or(Ok(Intent::Balanced), |name| word(&name, "an intent"))?,
        task: found.remove("task"),
        model: found.remove("model"),
        backend: found
            .remove("backend")
            .map(|name| word(&name, "a backend"))
            .transpose()?,
        json,
    };
    match found.keys().next() {
        Some(unknown) => Err(format!("`--{unknown}` is not an option")),
        None => Ok(options),
    }
}

fn read<T: DeserializeOwned>(path: &Path) -> Result<T, String> {
    let text =
        std::fs::read_to_string(path).map_err(|error| format!("{}: {error}", path.display()))?;
    serde_json::from_str(&text).map_err(|error| format!("{}: {error}", path.display()))
}

fn gib(bytes: u64) -> String {
    // For display only.
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    format!("{gib:.2} GiB")
}

/// A closed word as it is written in files.
fn written<T: serde::Serialize>(value: T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|word| word.as_str().map(str::to_owned))
        .unwrap_or_default()
}

fn run(out: &mut impl Write) -> Result<(), String> {
    let options = options()?;
    let models: ModelsIndex = read(&options.index.join("models.json"))?;
    let artifacts: ArtifactsIndex = read(&options.index.join("artifacts.json"))?;
    let classes: ClassesIndex = read(&options.index.join("classes.json"))?;
    let policy: PolicyIndex = read(&options.index.join("policy.json"))?;
    let results: ResultsIndex = read(&options.index.join("results.json"))?;
    let articles: ArticlesIndex = read(&options.index.join("articles.json"))?;
    let profile: MachineProfile = read(&options.profile)?;

    let catalog = catalog(&models, &artifacts.items);
    let facts = profile_facts(&profile);
    let inputs = Inputs::from_parts(
        &catalog,
        classes.rules.as_ref(),
        &policy,
        &results,
        &articles.items,
        &facts,
    );
    let mut request = RankRequest::new(options.intent, Slot::Text);
    request.task.clone_from(&options.task);
    request.model = options.model.as_deref().map(KbRef::from);
    if let Some(backend) = options.backend {
        for engine in catalog
            .entries
            .iter()
            .flat_map(|entry| &entry.artifacts)
            .flat_map(|file| &file.engines)
        {
            request.backends.insert(engine.clone(), backend);
        }
    }
    let ranking = rank(&inputs, &request);

    if options.json {
        let text = serde_json::to_string_pretty(&ranking).map_err(|error| error.to_string())?;
        return writeln!(out, "{text}").map_err(|error| error.to_string());
    }
    print(out, &inputs, &catalog, &profile, &ranking).map_err(|error| error.to_string())
}

// One straight run of lines to a console: splitting it would hide the layout, not clarify it.
#[allow(clippy::too_many_lines)]
fn print(
    out: &mut impl Write,
    inputs: &Inputs<'_>,
    catalog: &Catalog,
    profile: &MachineProfile,
    ranking: &Ranking,
) -> std::io::Result<()> {
    writeln!(
        out,
        "intent `{}`, slot `{}`: {} ranked, {} kept out; catalog of {} models, {} prior rows",
        ranking.intent.as_str(),
        ranking.slot,
        ranking.ranked.len(),
        ranking.filtered.len(),
        catalog.entries.len(),
        inputs.priors.len(),
    )?;
    for problem in &catalog.problems {
        writeln!(
            out,
            "catalog: {} — {}",
            written(problem.code),
            problem.detail
        )?;
    }
    for problem in &ranking.problems {
        writeln!(
            out,
            "ranking: {} — {}",
            written(problem.code),
            problem.detail
        )?;
    }

    writeln!(out, "\nRANKED")?;
    for ranked in &ranking.ranked {
        let candidate = &ranked.candidate;
        // This example ranks text, whose figure is its speed.
        let Some(speed) = &ranked.speed else {
            continue;
        };
        writeln!(
            out,
            "{:>2}. {}  {}  on {}{}",
            ranked.rank,
            candidate.model,
            candidate.quant.as_deref().unwrap_or("-"),
            candidate.engine,
            candidate
                .backend
                .map(|backend| format!(" ({})", backend.as_str()))
                .unwrap_or_default(),
        )?;
        writeln!(
            out,
            "    context {} of {} tokens; {} planned; {:.1} to {:.1} tokens/s, middle {:.1}, level `{}`",
            ranked.memory.context.unwrap_or_default(),
            ranked.memory.context_native.unwrap_or_default(),
            gib(ranked.memory.total_bytes),
            speed.tg_tps.low,
            speed.tg_tps.high,
            speed.tg_tps.mid,
            written(speed.level),
        )?;
        for device in &ranked.memory.devices {
            writeln!(
                out,
                "    {} ({}): weights {}, cache {}, state {}, buffers {}; budget {} less margin {}; {} spare",
                device.device,
                device.pool.as_str(),
                gib(device.weights_bytes),
                gib(device.kv_bytes),
                gib(device.state_bytes),
                device
                    .buffers_bytes
                    .map_or_else(|| "not stated".to_owned(), gib),
                gib(device.budget_bytes),
                gib(device.headroom_bytes),
                gib(device.spare_bytes),
            )?;
        }
        for term in &ranked.memory.buffers {
            writeln!(
                out,
                "    buffers rest on `{}`, term `{}`: {}, basis `{}`",
                term.engine,
                term.term,
                gib(term.bytes),
                term.basis.as_str(),
            )?;
        }
        for basis in &speed.basis {
            writeln!(
                out,
                "    speed on {} rests on `{}`: basis `{}`, {} measured rows{}{}",
                basis.device,
                basis.prior,
                basis.basis.as_str(),
                basis.prior_rows,
                basis.of.as_ref().map_or_else(String::new, |of| format!(
                    "; a fraction of `{of}` = {} GB/s",
                    basis
                        .bandwidth_gbps
                        .map_or_else(|| "?".to_owned(), |gbps| format!("{gbps}"))
                )),
                basis
                    .moe_prior
                    .as_ref()
                    .map_or_else(String::new, |factor| format!("; scaled by `{factor}`")),
            )?;
        }
        writeln!(out, "    why: {}", ranked.why)?;
        if let Some(file) = catalog
            .entry(candidate.model.as_str())
            .and_then(|entry| entry.artifact(candidate.artifact.as_str()))
        {
            match disk_plan(file, &profile.storage, inputs.thresholds.as_ref()) {
                Ok(plan) => writeln!(
                    out,
                    "    disk: {} to download; store volume {}; fits {}; large download {}",
                    gib(plan.download_bytes),
                    plan.target.as_deref().unwrap_or("not marked"),
                    plan.fits
                        .map_or("not known".to_owned(), |fits| fits.to_string()),
                    plan.large_download
                        .map_or("not judged".to_owned(), |large| large.to_string()),
                )?,
                Err(problem) => writeln!(
                    out,
                    "    disk: {} — {}",
                    written(problem.code),
                    problem.detail
                )?,
            }
        }
        for note in &ranked.notes {
            writeln!(out, "    note {}: {}", written(note.code), note.detail)?;
        }
    }

    writeln!(out, "\nKEPT OUT")?;
    for filtered in &ranking.filtered {
        let candidate = &filtered.candidate;
        let fit = filtered.memory.as_ref().map_or_else(
            || "no memory plan".to_owned(),
            |plan| {
                format!(
                    "fits at {} tokens, {} planned",
                    plan.context.unwrap_or_default(),
                    gib(plan.total_bytes)
                )
            },
        );
        writeln!(
            out,
            " -  {}  {}  ({}; {})",
            candidate.model,
            candidate.quant.as_deref().unwrap_or("-"),
            candidate
                .weights_bytes
                .map_or("size unknown".to_owned(), gib),
            fit,
        )?;
        for reason in &filtered.reasons {
            writeln!(out, "      {}: {}", written(reason.code), reason.detail)?;
        }
    }
    Ok(())
}

fn main() -> ExitCode {
    let stdout = std::io::stdout();
    let mut out = stdout.lock();
    match run(&mut out) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let mut err = std::io::stderr().lock();
            // Nothing more can be done about a console that cannot be written to.
            let _ = writeln!(err, "{error}");
            ExitCode::FAILURE
        }
    }
}

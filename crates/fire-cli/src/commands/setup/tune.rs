// SPDX-License-Identifier: Apache-2.0
//! The tuning of `TUNE` (spec F06, D-F06-38, D-F06-41; spec F09, D-F09-69).
//!
//! For every instance the run holds, the configurations of the release's tuning data are tried
//! one after another inside the time box, each as a trial over the engines the executor owns:
//! the instance started again from that configuration — its readiness and its proof are the
//! start's — then the benchmark of the slot through the run's own endpoint, its record
//! appended to `bench/results.jsonl`. The loop is `fire_bench::tune`'s; what is here is a
//! trial, the end of one, and what is written down:
//!
//! - the journal says that the tuning begins, what each configuration came to, and how it
//!   ended with the configuration the engine is left in;
//! - `runs/<run_id>/tuning.json` is replaced after every configuration — the run's own record,
//!   with no inverse;
//! - when the configuration the engine is left in is not the one its record holds, the
//!   instance's `service.json` is replaced through the five writes, with `restore_file` as
//!   its inverse, before the engine is started from it again. `PUBLISH` then names it.
//!
//! Each configuration is weighed first against what the plan has to spare (D-F06-108): one
//! that does not fit is not started, and one that does is started with its own claim and, for
//! a knob that may change the answer, that knob's check after the proof (D-F06-109). What a
//! walk kept is remembered in `machine/tuned.json` by its key, and the next tuning with that
//! key tries only what was kept (D-F06-110).
//!
//! Nothing here names a knob, a value or a figure: the knobs and their values are the
//! release's tuning article's (`Knowledge::tuning`), the box is the article's or the policy's,
//! and what is measured is the benchmark profile's.

use std::collections::BTreeMap;

use fire_agent::execute;
use fire_agent::{Retried, TuningSpace};
use fire_bench::{Budget, KnobValues, Monotonic, Plan, Trial, Trials};
use fire_recipe::exec::Engaged;
use fire_recipe::{Cancel, Recorder};
use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::layout::files::TUNED;
use fire_state::{RelPath, Scrub};
use fire_types::action::ParamValue;
use fire_types::bench::Held;
use fire_types::kb::bench::{BenchProfile, TestKind};
use fire_types::service::{ServiceProbe, ServiceSpec};
use fire_types::tuning::{
    Answer, Configuration, TermScale, TrialOutcome, Tuned, TunedEntry, Tuning, TuningKey,
    TuningStatus,
};
use fire_types::{
    JournalKind, JournalRecord, KbRef, Object, RankedCandidate, ServiceId, Timestamp,
};
use serde_json::{Value, json};

use super::bench::{
    ADDED, Benchmark, Measured, counts, figure_text, metric_of, object, profile_for,
};

/// The code of a knob left out because what it does to memory cannot be weighed for this
/// plan (spec F06, D-F06-106).
const MEMORY_NOT_PLANNED: &str = "MEMORY_NOT_PLANNED";
/// The code of a configuration that holds more than the plan has to spare (D-F06-108).
const OVER_BUDGET: &str = "OVER_BUDGET";
/// The code of the note that says whether `machine/tuned.json` remembers a tuning
/// (D-F06-110).
const REMEMBERED: &str = "tuning_remembered";

/// A knob's value as `tuning.json`, the journal and `active.json` write it: the value alone.
fn plain(value: &ParamValue) -> Value {
    serde_json::to_value(value)
        .ok()
        .and_then(|written| written.get("value").cloned())
        .unwrap_or(Value::Null)
}

/// A configuration as a person reads it: `knob value, knob value`.
fn shown(configuration: &Configuration) -> String {
    if configuration.is_empty() {
        return "no knob".to_owned();
    }
    configuration
        .iter()
        .map(|(knob, value)| format!("`{knob}` {value}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// Whether the run's journal says a tuning of `service` ended: a run that is carried on does
/// not tune twice.
fn ended(journal: &[JournalRecord], service: ServiceId) -> bool {
    journal.iter().any(|line| {
        line.kind == JournalKind::Note
            && line.outputs.get("code") == Some(&json!(execute::TUNING_END))
            && line.outputs.get("service_id") == Some(&json!(service))
    })
}

/// What the plan's own configuration measured in `BENCH`, when its figure counts: the slot's
/// figure of the instance's record — generation for text (D-F06-41, D-F06-90) — when the
/// profile's requirement held or it requires nothing. `None`: it was not measured, had no
/// figure, or was measured on a machine that did not meet the requirement.
fn base_value(journal: &[JournalRecord], service: ServiceId) -> Option<f64> {
    let line = journal.iter().rev().find(|line| {
        line.kind == JournalKind::Note
            && line.outputs.get("code") == Some(&json!(ADDED))
            && line.outputs.get("service_id") == Some(&json!(service))
    })?;
    let held: Held = serde_json::from_value(line.outputs.get("require_held")?.clone()).ok()?;
    if !matches!(held, Held::Held | Held::NotRequired) {
        return None;
    }
    // A note written before the slot's own figure was carries generation alone.
    line.outputs
        .get("value")
        .and_then(Value::as_f64)
        .or_else(|| line.outputs.get("tg_tps").and_then(Value::as_f64))
        .filter(|value| value.is_finite())
}

/// The tuning of every instance the run holds, one slot at a time in the order the plan
/// decided them (spec F09, D-F09-128). A slot loaded on demand is started by its trials as a
/// resident is, and unloaded once its tuning has ended.
pub(super) fn tune(
    work: &Benchmark<'_>,
    engines: &mut dyn Engaged,
    recorder: &mut dyn Recorder,
    cancel: &Cancel,
) -> Result<(), String> {
    for (slot, service) in work.ordered(engines) {
        if cancel.is_set() {
            break;
        }
        let journal = work
            .job
            .handle
            .read_journal()
            .map_err(|error| error.to_string())?
            .0;
        if !ended(&journal, service) {
            one(work, (&slot, service), &journal, engines, recorder, cancel)?;
            if work.endpoint.on_demand(service) {
                Benchmark::unload_on_demand(
                    (&slot, service),
                    engines,
                    recorder,
                    "its tuning has ended",
                )?;
            }
        }
    }
    Ok(())
}

/// The tuning of one instance.
#[allow(clippy::too_many_lines)]
fn one(
    work: &Benchmark<'_>,
    (slot, service): (&str, ServiceId),
    journal: &[JournalRecord],
    engines: &mut dyn Engaged,
    recorder: &mut dyn Recorder,
    cancel: &Cancel,
) -> Result<(), String> {
    let job = work.job;
    let not_run = |recorder: &mut dyn Recorder, why: &str| {
        recorder.note(
            object(&[
                ("code", json!(execute::TUNING_NOT_RUN)),
                ("service_id", json!(service)),
                ("why", json!(why)),
            ]),
            &format!("no tuning of `{service}`: {why}"),
        )
    };
    let Some(profile) = profile_for(job.release, slot) else {
        return not_run(
            recorder,
            "the release has no benchmark profile for the slot, so no configuration could be \
             measured",
        );
    };
    // What a configuration is judged by: the slot's own figure (D-F06-90).
    let Some(metric) = metric_of(slot) else {
        return not_run(
            recorder,
            "the slot has no figure a configuration is judged by",
        );
    };
    let retried = execute::retried(journal);
    let Some(mut space) = execute::tuning_space(job.site, job.review, &retried, slot) else {
        return not_run(recorder, "the plan leaves the slot undecided");
    };
    let Some(ranked) = work.ranked(slot) else {
        return not_run(recorder, "the plan leaves the slot undecided");
    };
    let engine = ranked.candidate.engine.clone();
    // A knob whose memory names a term this plan does not hold cannot be weighed (D-F06-106).
    let (weighed, unplanned): (Vec<_>, Vec<_>) = std::mem::take(&mut space.knobs)
        .into_iter()
        .partition(|knob| {
            let base = knob.values.first().map_or(Value::Null, plain);
            fire_bench::weighable(&ranked.memory, &knob.memory, &base).is_ok()
        });
    space.knobs = weighed;
    space.left_out.extend(
        unplanned
            .into_iter()
            .map(|knob| (knob.name, MEMORY_NOT_PLANNED.to_owned())),
    );

    // The time box: the tuning article's, else the policy's. The stop rule likewise.
    let policy = job.site.thresholds().and_then(|held| held.tuning.as_ref());
    let (budget_seconds, box_from) = match (
        space.budget_seconds,
        policy.and_then(|policy| policy.budget_seconds),
    ) {
        (Some(seconds), _) => (Some(seconds), "the tuning article's"),
        (None, Some(seconds)) => (Some(seconds), "the policy's"),
        (None, None) => (None, "none"),
    };
    let stop = space
        .stop_gain_below_percent
        .or_else(|| policy.and_then(|policy| policy.stop_gain_below_percent));
    let walked: Vec<KnobValues> = space
        .knobs
        .iter()
        .map(|knob| KnobValues {
            name: knob.name.clone(),
            values: knob.values.iter().map(plain).collect(),
        })
        .collect();
    let base = fire_bench::base_of(&walked);
    let base_value = base_value(journal, service);

    // What this tuning's result holds for, and what an earlier walk of the same key kept
    // (D-F06-110).
    let key = key_of(job, ranked, slot, &profile, &space, stop);
    let tuned_at = RelPath::new(TUNED).map_err(|error| error.to_string())?;
    // A document this build cannot read is replaced as if there were none; the undo record of
    // the write keeps what it held.
    let remembered: Option<Tuned> = job.dir.read_json(&tuned_at).ok().flatten();
    let reused: Option<TunedEntry> = remembered
        .as_ref()
        .filter(|tuned| tuned.is_for(&job.machine.profile_hash))
        .and_then(|tuned| tuned.entry(&key))
        .cloned();
    // A reuse walks the changes the earlier walk kept, and nothing else.
    let knobs = match &reused {
        None => walked,
        Some(entry) => walked
            .into_iter()
            .filter_map(|knob| {
                let kept = entry.kept.as_ref()?.get(&knob.name)?;
                let from = base.get(&knob.name)?;
                (kept != from).then(|| KnobValues {
                    values: vec![from.clone(), kept.clone()],
                    ..knob
                })
            })
            .collect(),
    };
    let plan = Plan {
        run_id: job.handle.run_id(),
        engine,
        metric,
        base: base.clone(),
        knobs,
        budget_seconds,
        stop_gain_below_percent: stop,
        base_value,
    };

    let left_out: Vec<Value> = space
        .left_out
        .iter()
        .map(|(knob, code)| json!({ "knob": knob, "code": code }))
        .collect();
    let dropped: Vec<Value> = space
        .dropped
        .iter()
        .map(|(knob, value)| json!({ "knob": knob, "value": value }))
        .collect();
    let tried = plan.most();
    let against = base_value.map_or_else(
        || {
            "the plan's own configuration has no figure that counts (none was measured, or not \
             on a machine that met the benchmark's requirement), so the best configuration \
             measured is kept"
                .to_owned()
        },
        |value| format!("the plan's own measured {}", figure_text(metric, value)),
    );
    let walking = plan
        .knobs
        .iter()
        .map(|knob| {
            let others: Vec<String> = knob
                .values
                .iter()
                .filter(|value| base.get(&knob.name) != Some(*value))
                .map(ToString::to_string)
                .collect();
            format!("`{}` {}", knob.name, others.join(", "))
        })
        .collect::<Vec<_>>()
        .join("; ");
    let reuse_text = reused.as_ref().map_or_else(String::new, |entry| {
        format!(
            "reused from run {} (the same machine, engine build, model file and settings to \
             try); ",
            entry.run_id
        )
    });
    let message = match budget_seconds {
        None => format!(
            "tuning of `{service}`: no time is stated for a tuning, by the tuning article or by \
             the policy, so nothing is tuned ({})",
            shown(&base)
        ),
        Some(_) if reused.as_ref().is_some_and(|entry| entry.kept.is_none()) => format!(
            "tuning of `{service}`: {reuse_text}it found nothing better than the plan's own \
             configuration ({}), so nothing is tried",
            shown(&base)
        ),
        Some(_) if tried == 0 => format!(
            "tuning of `{service}`: the release states no other value this machine can try for \
             {} ({} knob{} of the tuning data left out)",
            shown(&base),
            left_out.len(),
            if left_out.len() == 1 { "" } else { "s" }
        ),
        Some(seconds) => format!(
            "tuning of `{service}` begins: {reuse_text}{tried} configuration{} to try besides \
             the plan's ({}) — {walking} — in a box of {seconds} s ({box_from}); {against}",
            if tried == 1 { "" } else { "s" },
            shown(&base)
        ),
    };
    let mut begins = object(&[
        ("code", json!(execute::TUNING)),
        ("service_id", json!(service)),
        ("article", json!(space.article)),
        ("recipe", json!(space.recipe)),
        ("budget_seconds", json!(budget_seconds)),
        ("stop_gain_below_percent", json!(stop)),
        ("base", json!(base)),
        ("base_value", json!(base_value)),
        ("configurations", json!(tried)),
        ("left_out", Value::Array(left_out)),
    ]);
    // Said only when there is something to say, so that a note of a tuning with neither is
    // the note it always was (D-F06-106, D-F06-110).
    if !dropped.is_empty() {
        begins.insert("dropped".to_owned(), Value::Array(dropped));
    }
    if let Some(entry) = &reused {
        begins.insert("reused_from".to_owned(), json!(entry.run_id));
    }
    recorder.note(begins, &message)?;

    let place = job
        .handle
        .rel()
        .join(fire_state::layout::files::TUNING)
        .map_err(|error| error.to_string())?;
    let mut unsaved: Option<String> = None;
    let mut save = |document: &Tuning| {
        if let Err(error) =
            job.dir
                .write_json(job.lock, &place, document, Scrub::SecretsAndIdentity)
        {
            unsaved.get_or_insert(error.to_string());
        }
    };
    let memory: BTreeMap<String, Vec<TermScale>> = space
        .knobs
        .iter()
        .filter(|knob| !knob.memory.is_empty())
        .map(|knob| (knob.name.clone(), knob.memory.clone()))
        .collect();
    let checks: BTreeMap<String, Vec<ServiceProbe>> = space
        .knobs
        .iter()
        .filter(|knob| knob.answer == Answer::MayChange)
        .map(|knob| (knob.name.clone(), knob.check.clone()))
        .collect();
    let mut trying = Trying {
        work,
        slot,
        service,
        metric,
        profile: &profile,
        space: &space,
        ranked,
        base: base.clone(),
        memory,
        checks,
        retried,
        engines,
        recorder,
        cancel,
        tried: 0,
        broken: None,
        left_in: None,
    };
    let mut document = match reused.as_ref() {
        // An earlier walk of this key kept nothing: nothing is tried, the engine is not
        // touched (D-F06-110).
        Some(entry) if entry.kept.is_none() => {
            let document = fire_bench::unchanged(
                &plan,
                &format!(
                    "Reused from run {}: no configuration measured better than the plan's own \
                     there, so nothing was tried and the engine stays as the plan started it.",
                    entry.run_id
                ),
            );
            save(&document);
            document
        }
        _ => fire_bench::tune(&plan, &mut trying, &Monotonic::start(), &mut save),
    };
    if let Some(entry) = &reused
        && !document.why.starts_with("Reused")
    {
        document.why = format!("Reused from run {}: {}", entry.run_id, document.why);
        save(&document);
    }
    let (broken, left_in) = (trying.broken.take(), trying.left_in.take());
    let recorder = trying.recorder;
    let cancelled = cancel.is_set()
        && !matches!(
            document.status,
            TuningStatus::NoBudget | TuningStatus::NothingToTune
        );
    if cancelled {
        document.status = TuningStatus::Cancelled;
        "The run was stopped during the tuning: what was finished stands, and nothing was kept."
            .clone_into(&mut document.why);
        document.kept = None;
        save(&document);
    }
    if let Some(reason) = broken {
        return Err(reason);
    }
    if let Some(reason) = unsaved {
        return Err(format!(
            "runs/{}/{} could not be written: {reason}",
            job.handle.run_id(),
            fire_state::layout::files::TUNING
        ));
    }
    if cancelled {
        return Ok(());
    }

    // The configuration the engine is left in: the one `settle` put in its record, or — when
    // the engine was not touched — the plan's own. `None`: its record could not be replaced,
    // and no knob is named for it.
    let untouched = matches!(
        document.status,
        TuningStatus::NoBudget | TuningStatus::NothingToTune
    ) || document.rows.is_empty();
    let left_in = if untouched { Some(base) } else { left_in };
    let kept_value = document
        .kept
        .and_then(|position| document.rows.iter().find(|row| row.position == position))
        .and_then(|row| row.value);
    let mut outputs = object(&[
        ("code", json!(execute::TUNING_END)),
        ("service_id", json!(service)),
        ("recipe", json!(space.recipe)),
        ("status", json!(document.status)),
        ("kept", json!(document.kept)),
        ("value", json!(kept_value)),
    ]);
    if let Some(knobs) = &left_in {
        outputs.insert("knobs".to_owned(), json!(knobs));
        outputs.insert("params".to_owned(), json!(params_of(&space, knobs)));
    }
    let status = serde_json::to_value(document.status)
        .ok()
        .and_then(|word| word.as_str().map(str::to_owned))
        .unwrap_or_default();
    let left = left_in.as_ref().map_or_else(
        || "Which configuration its record holds is not known.".to_owned(),
        |knobs| format!("The engine is left with {}.", shown(knobs)),
    );
    recorder.note(
        outputs,
        &format!(
            "tuning ended {status}. {} {left} (runs/{}/{})",
            document.why,
            job.handle.run_id(),
            fire_state::layout::files::TUNING
        ),
    )?;
    if reused.is_none() && remembers(&document) {
        remember(
            work,
            service,
            (&tuned_at, remembered.as_ref()),
            key,
            &document,
            recorder,
        )?;
    }
    Ok(())
}

/// What a tuning's result holds for (spec F06, D-F06-110): the engine and its build, the
/// candidate's backend, the model file and its digest, the slot, the serve facts, the
/// benchmark profile and the knob space. The machine is the document's fingerprint.
fn key_of(
    job: &super::Job<'_>,
    ranked: &RankedCandidate,
    slot: &str,
    profile: &BenchProfile,
    space: &TuningSpace,
    stop: Option<f64>,
) -> TuningKey {
    let candidate = &ranked.candidate;
    TuningKey {
        engine: candidate.engine.clone(),
        engine_build: job
            .release
            .article(candidate.engine.as_str())
            .and_then(|article| article.meta.field("pin"))
            .and_then(|pin| pin.get("build"))
            .and_then(Value::as_str)
            .map(str::to_owned),
        backend: candidate.backend.map(|backend| backend.as_str().to_owned()),
        model: candidate.artifact.clone(),
        model_sha256: job
            .release
            .artifact(candidate.artifact.as_str())
            .map(|entry| entry.pin.sha256.clone()),
        slot: slot.to_owned(),
        serve: ranked.memory.serve_facts(),
        profile: profile.id.clone(),
        space: space.digest(stop),
    }
}

/// Whether a tuning is remembered (spec F06, D-F06-110): a walk that went to its end — every
/// knob, or the stop rule — in which every configuration measured counted, and at least one
/// figure did. A box that ended it, a cancel, or a busy machine leaves nothing to reuse.
fn remembers(document: &Tuning) -> bool {
    let walked = matches!(
        document.status,
        TuningStatus::Done | TuningStatus::StoppedNoGain
    );
    let all_counted = document
        .rows
        .iter()
        .all(|row| row.outcome == TrialOutcome::Failed || row.require_held == Some(true));
    let any = document.base_value.is_some()
        || document
            .rows
            .iter()
            .any(|row| row.require_held == Some(true) && row.value.is_some());
    walked && all_counted && any && !document.rows.is_empty()
}

/// Writes what `document` kept into `machine/tuned.json` under `key`, through the five writes
/// with `restore_file` as its inverse (the built-in `tune/remember`).
fn remember(
    work: &Benchmark<'_>,
    service: ServiceId,
    (place, previous): (&RelPath, Option<&Tuned>),
    key: TuningKey,
    document: &Tuning,
    recorder: &mut dyn Recorder,
) -> Result<(), String> {
    let job = work.job;
    let kept = document
        .kept
        .and_then(|position| document.rows.iter().find(|row| row.position == position));
    let entry = TunedEntry {
        key,
        run_id: job.handle.run_id(),
        metric: document.metric.clone(),
        unit: document.unit.clone(),
        base_value: document.base_value,
        kept: kept.map(|row| row.knobs.clone()),
        value: kept.and_then(|row| row.value),
        updated: Timestamp::now(),
    };
    let tuned = Tuned::with(previous, &job.machine.profile_hash, entry);
    let mut bytes = serde_json::to_vec_pretty(&tuned).map_err(|error| error.to_string())?;
    bytes.push(b'\n');
    let path = place.under(job.dir.root());
    let effect = object(&[
        ("service_id", json!(service)),
        ("kept", json!(document.kept)),
    ]);
    let made = recorder.replace(&execute::tune_remember_step(), TUNED, effect, &mut || {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        }
        write_atomic(&path, &bytes, AtomicOptions::default()).map_err(|error| error.to_string())
    })?;
    match made {
        Ok(()) => recorder.note(
            object(&[
                ("code", json!(REMEMBERED)),
                ("service_id", json!(service)),
                ("remembered", json!(true)),
            ]),
            &format!("`{TUNED}` remembers what this tuning kept, for the next one with its key"),
        ),
        Err(why) => recorder.note(
            object(&[
                ("code", json!(REMEMBERED)),
                ("service_id", json!(service)),
                ("remembered", json!(false)),
            ]),
            &format!("`{TUNED}` could not be written, and what was there stands: {why}"),
        ),
    }
}

/// The values of a configuration as the recipe's parameters take them.
fn params_of(space: &TuningSpace, configuration: &Configuration) -> BTreeMap<String, ParamValue> {
    configuration
        .iter()
        .filter_map(|(name, value)| {
            let knob = space.knobs.iter().find(|knob| &knob.name == name)?;
            let held = knob.values.iter().find(|held| plain(held) == *value)?;
            Some((name.clone(), held.clone()))
        })
        .collect()
}

/// The knobs of `configuration` that are not at their base, the first value the space states
/// for each (spec F06, D-F06-111).
fn changed(space: &TuningSpace, configuration: &Configuration) -> Configuration {
    configuration
        .iter()
        .filter(|(name, value)| {
            space
                .knobs
                .iter()
                .find(|knob| &knob.name == *name)
                .and_then(|knob| knob.values.first())
                .is_none_or(|base| plain(base) != **value)
        })
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect()
}

/// The trials of one tuning, over the engines the executor owns.
struct Trying<'w, 'e> {
    work: &'w Benchmark<'w>,
    slot: &'w str,
    service: ServiceId,
    /// What a configuration is judged by.
    metric: TestKind,
    profile: &'w BenchProfile,
    space: &'w TuningSpace,
    /// The chosen candidate: its memory plan is what a configuration is weighed against.
    ranked: &'w RankedCandidate,
    /// The plan's own configuration.
    base: Configuration,
    /// Each knob's terms of the plan's memory, for the knobs that change any.
    memory: BTreeMap<String, Vec<TermScale>>,
    /// Each knob that may change the answer, with its check.
    checks: BTreeMap<String, Vec<ServiceProbe>>,
    retried: Retried,
    engines: &'e mut dyn Engaged,
    recorder: &'e mut dyn Recorder,
    cancel: &'w Cancel,
    /// How many configurations were tried.
    tried: u32,
    /// What stopped the run's memory from being written: nothing more is done.
    broken: Option<String>,
    /// The configuration `settle` left the engine's record in. `None`: it was not asked, or it
    /// could not leave the record in a configuration it knows.
    left_in: Option<Configuration>,
}

impl Trying<'_, '_> {
    /// The specification of the instance in `configuration`, placed: the plan's list resolved
    /// again with the knobs' values, as a declared retry resolves it (D-F09-67).
    fn spec_of(&self, configuration: &Configuration) -> Result<ServiceSpec, (String, String)> {
        let job = self.work.job;
        let recipe: &KbRef = self.space.recipe.as_ref().ok_or_else(|| {
            (
                "PARAM_UNRESOLVED".to_owned(),
                "no recipe of the slot registers an instance".to_owned(),
            )
        })?;
        let mut spec = execute::configured(
            job.site,
            job.review,
            &self.retried,
            self.slot,
            recipe,
            &params_of(self.space, configuration),
        )
        .map_err(|refused| (refused.code.as_str().to_owned(), refused.detail))?;
        // Its own claim: the plan's with what the configuration holds beyond it (D-F06-108).
        let grown = self.growth(configuration);
        if grown.values().any(|bytes| *bytes != 0)
            && let Some(claim) = &spec.claim
        {
            spec.claim = Some(fire_bench::claim_with(claim, &grown));
        }
        // A knob that may change the answer, off its base, is checked after the proof
        // (D-F06-109).
        for (knob, check) in &self.checks {
            if configuration.get(knob) != self.base.get(knob) {
                spec.proof.extend(check.iter().cloned());
            }
        }
        fire_recipe::exec::placed(job.dir, job.release, &spec)
            .map_err(|finding| (finding.code.as_str().to_owned(), finding.detail))
    }

    /// What `configuration` holds beyond the plan on each device (D-F06-108).
    fn growth(&self, configuration: &Configuration) -> BTreeMap<String, i128> {
        fire_bench::growth(&self.ranked.memory, &self.memory, &self.base, configuration)
    }

    /// One note, unless the run's memory could not be written already.
    fn said(&mut self, outputs: Object, message: &str) {
        if self.broken.is_none()
            && let Err(reason) = self.recorder.note(outputs, message)
        {
            self.broken = Some(reason);
        }
    }

    /// The note of one configuration.
    fn noted(
        &mut self,
        position: u32,
        configuration: &Configuration,
        outcome: &str,
        more: &[(&str, Value)],
        what: &str,
    ) {
        let mut outputs = object(&[
            ("code", json!(execute::TUNING_TRIAL)),
            ("service_id", json!(self.service)),
            ("position", json!(position)),
            ("knobs", json!(configuration)),
            ("outcome", json!(outcome)),
        ]);
        outputs.extend(object(more));
        self.said(outputs, &format!("tried {}: {what}", shown(configuration)));
    }
}

impl Trials for Trying<'_, '_> {
    fn fits(&mut self, configuration: &Configuration) -> bool {
        let grown = self.growth(configuration);
        let Err(over) = fire_bench::fits(&self.ranked.memory, &grown) else {
            return true;
        };
        let outputs = object(&[
            ("code", json!(execute::TUNING_TRIAL)),
            ("service_id", json!(self.service)),
            ("knobs", json!(configuration)),
            ("outcome", json!("not_tried")),
            ("failed", json!(OVER_BUDGET)),
            ("device", json!(over.device)),
            ("over_bytes", json!(over.bytes)),
        ]);
        self.said(
            outputs,
            &format!(
                "not tried {}: {OVER_BUDGET} on `{}`, {} bytes more than the plan has to spare",
                shown(configuration),
                over.device,
                over.bytes
            ),
        );
        false
    }

    fn trial(&mut self, configuration: &Configuration, budget: &Budget<'_>) -> Trial {
        let position = self.tried;
        self.tried += 1;
        let cut = |this: &mut Self, load: Option<fire_types::measure::LoadSample>| {
            this.noted(
                position,
                configuration,
                "cut",
                &[("failed", json!("BUDGET_ENDED"))],
                "cut, the time box ended",
            );
            Trial::Cut { value: None, load }
        };
        if self.broken.is_some() || self.cancel.is_set() || budget.over() {
            return cut(self, None);
        }
        let failed = |this: &mut Self, code: String, detail: &str| {
            this.noted(
                position,
                configuration,
                "failed",
                &[("failed", json!(code)), ("detail", json!(detail))],
                &format!("failed ({code}): {detail}"),
            );
            Trial::Failed(code)
        };
        let spec = match self.spec_of(configuration) {
            Ok(spec) => spec,
            Err((code, detail)) => return failed(self, code, &detail),
        };
        // The start, its readiness and its proof: the supervisor's ten steps.
        if let Err((code, detail)) = self.engines.trial(self.service, &spec, self.cancel.flag()) {
            return failed(self, code.as_str().to_owned(), &detail);
        }
        let cancel = self.cancel;
        let stop = || cancel.is_set() || budget.over();
        if stop() {
            return cut(self, None);
        }
        let mut subject = match self.work.subject(self.slot, self.service, &spec) {
            Ok(subject) => subject,
            Err(why) => return failed(self, "BENCH_NOT_RUN".to_owned(), &why),
        };
        // Every knob this configuration has off its base: the record's row says them, so a
        // figure measured with one changed is never read as a plain one (spec F06,
        // D-F06-111; spec F18, `AR-F18-TUNE-1`).
        subject.knobs = Some(changed(self.space, configuration));
        let measured = self.work.bench_once(
            self.profile,
            (self.service, &spec),
            &subject,
            &mut *self.engines,
            (&stop, self.cancel.flag()),
        );
        let record = match measured {
            Err(why) => return failed(self, "BENCH_NOT_RUN".to_owned(), &why),
            Ok(Measured::Stopped(load)) => return cut(self, Some(load)),
            Ok(Measured::Whole(record)) => record,
        };
        let job = self.work.job;
        if let Err(error) = fire_bench::append(job.dir, job.lock, &record) {
            self.broken.get_or_insert(error.to_string());
        }
        crate::commands::share::benchmark_event(job.dir, job.lock, job.release, &record);
        let value = fire_bench::figure(&record, self.metric);
        let require_held = counts(&record);
        let what = format!(
            "{}, requirement {}, record {}",
            value.map_or_else(
                || format!("no {} figure", self.metric.as_str()),
                |value| figure_text(self.metric, value)
            ),
            match require_held {
                Some(true) => "held",
                Some(false) => "not met",
                None => "not judged",
            },
            record.record_id
        );
        self.noted(
            position,
            configuration,
            "measured",
            &[
                ("metric", json!(self.metric)),
                ("value", json!(value)),
                ("require_held", json!(require_held)),
                ("record_id", json!(record.record_id)),
            ],
            &what,
        );
        Trial::Measured {
            value,
            load: record.load.clone(),
            require_held,
            record_id: Some(record.record_id.clone()),
        }
    }

    fn settle(&mut self, configuration: &Configuration) {
        // A run that was stopped is shut down by the executor: nothing more is started.
        if self.broken.is_some() || self.cancel.is_set() {
            return;
        }
        let spec = match self.spec_of(configuration) {
            Ok(spec) => spec,
            Err((code, detail)) => {
                self.left_in = None;
                self.said(
                    object(&[
                        ("code", json!(execute::TUNING_TRIAL)),
                        ("service_id", json!(self.service)),
                        ("settled", json!(false)),
                        ("failed", json!(code)),
                    ]),
                    &format!("the configuration kept cannot be resolved ({code}): {detail}"),
                );
                return;
            }
        };
        let mut left_in = Some(configuration.clone());
        // Its record is replaced first, when it holds another configuration, as an effect
        // with its inverse; then the engine is started from it (D-F10-61).
        if self.engines.spec(self.service).as_ref() != Some(&spec) {
            let service = self.service;
            let relative = format!("services/{service}/service.json");
            let outputs = object(&[
                ("service_id", json!(service)),
                ("knobs", json!(configuration)),
            ]);
            let engines = &mut *self.engines;
            let replaced =
                self.recorder
                    .replace(&execute::tune_keep_step(), &relative, outputs, &mut || {
                        engines.retune(service, spec.clone())
                    });
            match replaced {
                Err(reason) => {
                    self.broken = Some(reason);
                    return;
                }
                Ok(Err(why)) => {
                    left_in = None;
                    self.said(
                        object(&[
                            ("code", json!(execute::TUNING_TRIAL)),
                            ("service_id", json!(service)),
                            ("settled", json!(false)),
                        ]),
                        &format!("the instance's record could not be replaced, and stands: {why}"),
                    );
                }
                Ok(Ok(())) => {}
            }
        }
        self.left_in = left_in;
        if let Err((code, detail)) = self.engines.restart(self.service, self.cancel.flag()) {
            self.said(
                object(&[
                    ("code", json!(execute::TUNING_TRIAL)),
                    ("service_id", json!(self.service)),
                    ("settled", json!(false)),
                    ("failed", json!(code)),
                ]),
                &format!(
                    "the engine could not be started again from its record ({}): {detail}",
                    code.as_str()
                ),
            );
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn row(
        position: u32,
        outcome: TrialOutcome,
        held: Option<bool>,
    ) -> fire_types::tuning::TuningRow {
        fire_types::tuning::TuningRow {
            position,
            knobs: Configuration::new(),
            value: (outcome != TrialOutcome::Failed).then_some(7.0),
            load: None,
            require_held: held,
            outcome,
            code: None,
            record_id: None,
            elapsed_ms: 1,
        }
    }

    fn document(
        status: TuningStatus,
        base: Option<f64>,
        rows: Vec<fire_types::tuning::TuningRow>,
    ) -> Tuning {
        Tuning {
            schema_version: fire_types::SCHEMA_VERSION,
            run_id: fire_types::RunId::generate(),
            engine: KbRef::from("engine.one"),
            metric: "tg".to_owned(),
            unit: "tokens/s".to_owned(),
            budget_seconds: Some(300),
            base: Configuration::new(),
            base_value: base,
            status,
            rows,
            kept: None,
            why: String::new(),
            updated: Timestamp::now(),
        }
    }

    /// Spec F06, D-F06-110: what is remembered is a walk that went to its end on a machine
    /// whose every measurement counted.
    #[test]
    fn a_walk_is_remembered_only_when_it_ended_and_counted() {
        let counted = || {
            vec![
                row(0, TrialOutcome::Kept, Some(true)),
                row(1, TrialOutcome::Failed, None),
            ]
        };
        assert!(remembers(&document(
            TuningStatus::Done,
            Some(6.0),
            counted()
        )));
        assert!(remembers(&document(
            TuningStatus::StoppedNoGain,
            None,
            counted()
        )));
        // Cut by the box, or cancelled: the next setup tunes again.
        assert!(!remembers(&document(
            TuningStatus::BudgetEnded,
            Some(6.0),
            counted()
        )));
        assert!(!remembers(&document(
            TuningStatus::Cancelled,
            Some(6.0),
            counted()
        )));
        // A configuration measured on a busy machine: what is best was not seen.
        let busy = vec![
            row(0, TrialOutcome::Rejected, Some(false)),
            row(1, TrialOutcome::Rejected, Some(true)),
        ];
        assert!(!remembers(&document(TuningStatus::Done, Some(6.0), busy)));
        // Nothing tried, or nothing that counted.
        assert!(!remembers(&document(
            TuningStatus::Done,
            Some(6.0),
            Vec::new()
        )));
        let failed = vec![row(0, TrialOutcome::Failed, None)];
        assert!(!remembers(&document(TuningStatus::Done, None, failed)));
    }
}

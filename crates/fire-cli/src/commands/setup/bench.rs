// SPDX-License-Identifier: Apache-2.0
//! The run's own work in `BENCH`, `TUNE` and `VERIFY` (spec F06, D-F06-28, D-F06-40, D-F06-41;
//! spec F09, D-F09-68, D-F09-69, D-F09-99, D-F09-124 … D-F09-129).
//!
//! When the list is about to leave `BENCH`, the executor hands this the engines it owns. For
//! every instance the run holds whose slot the release has a benchmark profile for, in the order
//! the plan decided its slots, it sends the profile's requests through the run's own endpoint as
//! a client would, over a window of the machine's load with the instance's own share taken out,
//! and appends the record to `bench/results.jsonl`. The file only grows: no undo record names it.
//! Then what the record measured is added to the machine's calibration, and
//! `machine/calibration.json` is replaced as an effect of the run when it changed. A slot the
//! release has no profile for is not measured, and `BENCH` says so as it did before.
//!
//! A plan of several slots measures them as they will be served (D-F09-126): the residents with
//! each other loaded, each slot loaded on demand loaded through the endpoint's residency
//! manager, measured, and unloaded. Every client of the endpoint runs on a thread of its own
//! while the executor's thread carries the loads and unloads the manager asks
//! (`fire_recipe::exec::while_serving`, D-F09-125).
//!
//! `TUNE` is [`super::tune`]'s, over the same engines and the same benchmark. `VERIFY` begins
//! with each on-demand slot asked once by a request that loads it (D-F09-129).

use std::collections::BTreeMap;
use std::sync::atomic::AtomicBool;

use fire_agent::execute;
use fire_agent::ports::Knowledge;
use fire_bench::{Clip, Estimator, Inputs, Sizing, Subject, Through};
use fire_recipe::exec::{Engaged, InState, while_serving};
use fire_recipe::{Cancel, Recorder};
use fire_state::RelPath;
use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::layout::files::CALIBRATION;
use fire_types::action::{Action, ActionBody};
use fire_types::bench::{BenchRecord, Held};
use fire_types::calibration::Calibration;
use fire_types::kb::bench::{BenchProfile, EstimateLevel, RowEstimate, TestKind};
use fire_types::kb::model::ModelEntry;
use fire_types::measure::LoadSample;
use fire_types::service::ServiceSpec;
use fire_types::{EvidenceLevel, JournalKind, Object, RankedCandidate, RunState, ServiceId};
use serde_json::{Value, json};

use super::Job;
use super::endpoint::Endpoint;

/// The code of the note that a benchmark begins.
const BEGINS: &str = "benchmark";
/// The code of the note that its record was added.
pub(super) const ADDED: &str = "bench_record";
/// The code of the note that a slot loaded on demand was loaded through the run's endpoint.
const LOADED: &str = "loaded";
/// The code of the note that it was unloaded.
const UNLOADED: &str = "unloaded";
/// The code of the note that a request through the endpoint loaded it (D-F09-129).
const LOADED_BY_REQUEST: &str = "loaded_by_request";
/// How long the endpoint's own timing of a request answered is waited for: it is recorded as
/// the answer's last byte is written, so it comes at once unless the machine is very busy.
const TIMING_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// The run's work in `BENCH`, `TUNE` and `VERIFY`.
pub(super) struct Benchmark<'a> {
    pub(super) job: &'a Job<'a>,
    pub(super) endpoint: &'a Endpoint<'a>,
}

/// What one benchmark came to.
pub(super) enum Measured {
    /// Every test of the profile was sent: the record.
    Whole(Box<BenchRecord>),
    /// It was stopped between two tests: the load over what was sent.
    Stopped(LoadSample),
}

/// How long the executor's thread waits for an ask of the endpoint at a time, while a client of
/// the endpoint runs (spec F09, D-F09-125): the bound of the mechanism's, as the executor's.
fn ask_slice() -> std::time::Duration {
    fire_recipe::Limits::default().ask_slice
}

/// The release's benchmark profile for a slot. `None`: it has none.
pub(super) fn profile_for(release: &fire_kb::Release, slot: &str) -> Option<BenchProfile> {
    release.bench().items.iter().find_map(|item| {
        let value = Value::Object(item.clone().into_iter().collect());
        let profile: BenchProfile = serde_json::from_value(value).ok()?;
        (serde_json::to_value(profile.slot).ok()? == json!(slot)).then_some(profile)
    })
}

/// The figure a slot is measured, calibrated and tuned by: its first test (spec F06,
/// D-F06-64). `None`: the slot word is none this build knows, or the slot has no figure.
pub(super) fn metric_of(slot: &str) -> Option<TestKind> {
    let slot = serde_json::from_value(json!(slot)).ok()?;
    TestKind::of_slot(slot)
}

pub(super) fn object(pairs: &[(&str, Value)]) -> Object {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

/// A row's part, read from what the run states of it.
fn parse<T: serde::de::DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value).map_err(|error| error.to_string())
}

/// A ratio as a person reads it: two decimals, or the first figures that are not nought when
/// it is that small.
fn ratio_text(ratio: f64) -> String {
    if ratio.abs() >= 0.01 || ratio == 0.0 {
        format!("{ratio:.2}")
    } else {
        format!("{ratio:.2e}")
    }
}

/// A figure of `metric` as a person reads it, with its unit.
pub(super) fn figure_text(metric: TestKind, value: f64) -> String {
    let shown = if value.abs() >= 100.0 {
        format!("{value:.0}")
    } else if value.abs() >= 0.1 {
        format!("{value:.2}")
    } else {
        format!("{value:.2e}")
    };
    format!("{} {shown} {}", metric.as_str(), metric.unit())
}

/// Whether a record's figures count: what the profile requires of the machine held, or it
/// requires nothing (spec F06, D-F06-41). `None`: it could not be judged.
pub(super) fn counts(record: &BenchRecord) -> Option<bool> {
    match record.require.held {
        Held::Held | Held::NotRequired => Some(true),
        Held::NotMet => Some(false),
        Held::Unknown => None,
    }
}

/// What the plan showed for the figures a benchmark measures, as a row states it (spec F06,
/// D-F06-40): the generation speed from an empty context, at the level the plan's estimate
/// had. A figure the plan did not show is not stated.
fn estimate_of(ranked: &RankedCandidate) -> RowEstimate {
    let level = |level: EvidenceLevel| match level {
        EvidenceLevel::Prior => EstimateLevel::Prior,
        EvidenceLevel::Calibrated => EstimateLevel::Calibrated,
        // A figure measured of this very file on this machine or device.
        EvidenceLevel::Measured => EstimateLevel::Exact,
    };
    match (&ranked.speed, &ranked.estimate) {
        (Some(speed), _) => RowEstimate {
            tg_d0: (speed.depth == 0 && speed.tg_tps.mid.is_finite()).then_some(speed.tg_tps.mid),
            level: Some(level(speed.level)),
            // The arithmetic the figure was made with (spec F06, D-F06-91).
            estimator_version: Some(fire_estimate::speed::ESTIMATOR_VERSION),
            ..RowEstimate::default()
        },
        // A row states no figure of another slot's estimate; its level is still the plan's.
        (None, Some(estimate)) => RowEstimate {
            level: Some(level(estimate.level)),
            ..RowEstimate::default()
        },
        (None, None) => RowEstimate::default(),
    }
}

/// What a profile's tests are fed, read from the verified release and the model's entry, owned
/// so that a client on its own thread can borrow it (spec F06, D-F06-83 … D-F06-87).
struct Fed {
    prompt: String,
    /// The clip's file name, its bytes and its length in seconds.
    clip: Option<(String, Vec<u8>, Option<f64>)>,
    request: BTreeMap<String, Value>,
    size: Option<String>,
}

impl Fed {
    fn inputs(&self, estimator: Option<Estimator>) -> Inputs<'_> {
        Inputs {
            sizing: Sizing {
                prompt: &self.prompt,
                estimator,
            },
            clip: self.clip.as_ref().map(|(name, bytes, seconds)| Clip {
                name,
                bytes,
                seconds: *seconds,
            }),
            request: self.request.clone(),
            size: self.size.clone(),
        }
    }
}

/// The profile's first clip, read from the release's bundle and checked against its pin
/// (D-F06-87). `None`: it names none, or the release does not ship it as its pin names it.
fn clip_of(
    release: &fire_kb::Release,
    profile: &BenchProfile,
) -> Option<(String, Vec<u8>, Option<f64>)> {
    let id = profile.inputs.as_ref()?.clips.first()?;
    let entry = release.artifact(id)?;
    let path = entry.bundle_path.as_deref()?;
    let bytes = release.file(path)?;
    if bytes.len() as u64 != entry.pin.bytes
        || !fire_kb::verify::sha256_hex(bytes).eq_ignore_ascii_case(&entry.pin.sha256)
    {
        return None;
    }
    // The file's own name in the bundle: never a path of this machine.
    let name = path.rsplit('/').next().unwrap_or(id).to_owned();
    let seconds = entry.pin.media.and_then(|media| media.seconds);
    Some((name, bytes.to_vec(), seconds))
}

/// What a calibration's speed entry for `ranked` says, for a person: the figure observed against
/// the prior's, and what the estimates are taken by from now (D-F06-88). Empty: no entry.
fn observed_text(calibration: &Calibration, ranked: &RankedCandidate) -> String {
    // The figure observed: generation for text, the slot's own for another.
    let (metric, devices): (TestKind, Vec<String>) = match (&ranked.speed, &ranked.estimate) {
        (Some(speed), _) => (
            TestKind::Tg,
            speed
                .basis
                .iter()
                .map(|basis| basis.device.clone())
                .collect(),
        ),
        (None, Some(estimate)) => (
            estimate.metric,
            estimate
                .basis
                .iter()
                .map(|basis| basis.device.clone())
                .collect(),
        ),
        (None, None) => (TestKind::Tg, Vec::new()),
    };
    calibration
        .speed_of(
            metric,
            &ranked.candidate.engine,
            ranked.candidate.backend,
            &devices,
        )
        .and_then(|entry| Some((entry, entry.observations.last()?)))
        .map_or_else(String::new, |(entry, last)| {
            let count = entry.observations.len();
            format!(
                " (measured {} where the prior gave {}: its estimates on {} are {} by {} from \
                 now, over {count} benchmark{})",
                figure_text(metric, last.measured_tps),
                figure_text(metric, last.prior_tps),
                devices.join(" and "),
                if metric.higher_is_better() {
                    "multiplied"
                } else {
                    "divided"
                },
                ratio_text(entry.ratio),
                if count == 1 { "" } else { "s" }
            )
        })
}

/// The slot an action is of: a service's or a check's. `None`: it names no slot's instance.
fn slot_named(action: &Action) -> Option<&str> {
    match action.body() {
        ActionBody::Service { slot, .. } | ActionBody::HttpCheck { slot, .. } => Some(slot),
        _ => None,
    }
}

impl Benchmark<'_> {
    /// The release's estimator of prompt lengths, as its articles index names it.
    fn estimator(&self) -> Option<Estimator> {
        let index = RelPath::new(&format!(
            "kb/releases/{}/index/articles.json",
            self.job.release.release()
        ))
        .ok()?;
        let read: Option<Value> = self.job.dir.read_json(&index).ok()?;
        Estimator::named(read?.get("token_estimator")?.as_str()?)
    }

    /// Whether the run has a record of a benchmark of `service` already: a run that is
    /// carried on does not measure twice.
    fn measured(&self, service: ServiceId) -> bool {
        self.noted(ADDED, service)
    }

    /// Whether the run's journal has a note of `code` for `service`.
    fn noted(&self, code: &str, service: ServiceId) -> bool {
        self.job.handle.read_journal().is_ok_and(|(journal, _)| {
            journal.iter().any(|line| {
                line.kind == JournalKind::Note
                    && line.outputs.get("code") == Some(&json!(code))
                    && line.outputs.get("service_id") == Some(&json!(service))
            })
        })
    }

    /// The candidate the plan chose for `slot`.
    pub(super) fn ranked(&self, slot: &str) -> Option<&RankedCandidate> {
        self.job
            .review
            .slots
            .iter()
            .find(|held| held.slot == slot)?
            .chosen
            .as_ref()
            .map(|chosen| &chosen.ranked)
    }

    /// The instances the run holds, by their slot, in the order the plan decided the slots
    /// (spec F09, D-F09-96, D-F09-119); an instance of a slot the review does not name comes
    /// after them.
    pub(super) fn ordered(&self, engines: &dyn Engaged) -> Vec<(String, ServiceId)> {
        let held = engines.instances();
        let mut ordered: Vec<(String, ServiceId)> = self
            .job
            .review
            .slots
            .iter()
            .filter_map(|slot| held.iter().find(|(of, _)| *of == slot.slot).cloned())
            .collect();
        for instance in held {
            if !ordered.contains(&instance) {
                ordered.push(instance);
            }
        }
        ordered
    }

    /// What `service` was registered as: the specification its `register` action carried.
    pub(super) fn registered(&self, service: ServiceId) -> Result<ServiceSpec, String> {
        let journal = self
            .job
            .handle
            .read_journal()
            .map_err(|error| error.to_string())?
            .0;
        execute::instances(self.job.actions, &journal)
            .iter()
            .find(|instance| instance.service_id == service)
            .map(|instance| instance.spec.clone())
            .ok_or_else(|| "the instance is not one this run registered".to_owned())
    }

    /// Who was measured, in the row's own shape: the instance `service` of `slot`, started
    /// from `spec`.
    pub(super) fn subject(
        &self,
        slot: &str,
        service: ServiceId,
        spec: &ServiceSpec,
    ) -> Result<Subject, String> {
        let release = self.job.release;
        let build = release
            .article(spec.engine.as_str())
            .and_then(|article| article.meta.field("pin"))
            .and_then(|pin| pin.get("build"))
            .and_then(Value::as_str)
            .ok_or("the engine's article states no build")?;
        let backend = self
            .job
            .site
            .backend(&spec.engine)
            .ok_or("the backend the engine runs on is not known")?;
        let pin = &release
            .artifact(spec.artifact.as_str())
            .ok_or("the model's file is not pinned by the release")?
            .pin;
        let sha256 = pin.sha256.as_str().to_owned();
        // A build of a model nobody has run is named by its file on the hub, the four its pin
        // carries, and by no id only this machine knows (spec F18, D-F18-54; the knowledge
        // base's KR-FCAND-3). A curated model's file by its id and its pin's.
        let model = match pin.extra.get("hub") {
            Some(hub) => json!({ "hub": hub, "sha256": sha256 }),
            None => json!({ "id": spec.model, "artifact": spec.artifact, "sha256": sha256 }),
        };
        Ok(Subject {
            machine_id: self.job.plan.machine_id,
            run_id: Some(self.job.handle.run_id()),
            service_id: service,
            // The machine in the row's shape, from the machine profile and the class the
            // release's rules derive (F06, D-F06-36). What it cannot state, the record names.
            hardware: fire_bench::hardware(
                self.job.machine,
                self.job.review.hardware_class.as_deref(),
            ),
            engine: parse(json!({
                "id": spec.engine, "build": build, "backend": backend,
                "context": spec.serve.context, "sequences": spec.serve.sequences,
            }))?,
            model: parse(model)?,
            placement: None,
            on_ac: serde_json::to_value(self.job.machine)
                .ok()
                .and_then(|machine| machine["power"]["ac_online"].as_bool()),
            thermal_throttle: None,
            // What the plan expected of the slot, so that the row says it beside what was
            // measured (D-F06-40).
            estimate: self.ranked(slot).map(estimate_of),
            // No release states the licence a row of this machine is given under, and a row
            // is not shared without the person's consent: the licence is left for that.
            licence: String::new(),
            // The run's other instances ready while it is measured (D-F09-126).
            engines_beside: Some(self.endpoint.beside(service)),
            // The plan's own configuration: a tuning's trial states the knobs it changed
            // (spec F06, D-F06-111).
            knobs: None,
            // As the instance was started, so a tuning's trial states its own (D-F06-114).
            drafting: spec.drafting.clone(),
            // The release the record is made under, and its trust: what decides whether its
            // row may be shared (spec F18, D-F18-11, `AR-F06-41`).
            kb: Some(fire_types::bench::RecordKb {
                channel: release.manifest().channel,
                release: release.release(),
                trust: self.job.trust,
            }),
        })
    }

    /// The model entry of `spec`'s model in the release. `None`: the release has no readable
    /// entry of it.
    fn entry_of(&self, spec: &ServiceSpec) -> Option<ModelEntry> {
        let meta = self
            .job
            .release
            .models()
            .models
            .iter()
            .find(|meta| meta.id == spec.model.as_str())?;
        ModelEntry::from_meta(meta).ok()
    }

    /// What `profile`'s tests are fed for the model `spec` serves: the prompt file, the clip,
    /// the profile's members then the entry's, and the size the entry was planned at (D-F06-83,
    /// D-F06-84, D-F06-87).
    fn fed(&self, profile: &BenchProfile, spec: &ServiceSpec) -> Fed {
        let release = self.job.release;
        let prompt = profile
            .inputs
            .as_ref()
            .and_then(|inputs| inputs.prompts.first())
            .and_then(|path| release.file(path))
            .map(|bytes| String::from_utf8_lossy(bytes).into_owned())
            .unwrap_or_default();
        let serving = self.entry_of(spec).and_then(|entry| entry.serving);
        let mut request = profile.request.clone();
        let mut size = None;
        if let Some(serving) = serving {
            for (name, value) in serving.request {
                request.entry(name).or_insert(value);
            }
            size = serving
                .width
                .zip(serving.height)
                .map(|(width, height)| format!("{width}x{height}"));
        }
        Fed {
            prompt,
            clip: clip_of(release, profile),
            request,
            size,
        }
    }

    /// One benchmark of `service` through the run's own endpoint: the profile's tests one
    /// after another, over one window of the machine's load, `stop` asked between two of them.
    /// Each test's requests are a client on a thread of its own while this thread carries what
    /// the endpoint asks of the engines (D-F09-125). `Err`: the endpoint is not open, and
    /// nothing was sent.
    pub(super) fn bench_once(
        &self,
        profile: &BenchProfile,
        (service, spec): (ServiceId, &ServiceSpec),
        subject: &Subject,
        engines: &mut dyn Engaged,
        (stop, cancel): (&dyn Fn() -> bool, &AtomicBool),
    ) -> Result<Measured, String> {
        let (port, key, model) = self
            .endpoint
            .through_of(service)
            .ok_or("the run's own endpoint is not open")?;
        let router = self
            .endpoint
            .router()
            .ok_or("the run's own endpoint is not open")?;
        let fed = self.fed(profile, spec);
        let inputs = fed.inputs(self.estimator());
        let through = Through {
            port,
            key: &key,
            model: model.as_str(),
        };
        let mark = engines.load_begin(Some(service));
        let mut tests = Vec::new();
        for test in &profile.tests {
            if stop() {
                return Ok(Measured::Stopped(engines.load_end(&mark, Some(service))));
            }
            let one = BenchProfile {
                tests: vec![*test],
                ..profile.clone()
            };
            let measured = while_serving(engines, (cancel, ask_slice()), || {
                let timings = || router.timings();
                fire_bench::benchmark(
                    &through,
                    &one,
                    &inputs,
                    &timings,
                    &fire_bench::Limits::default(),
                )
            });
            tests.extend(measured);
        }
        let load = engines.load_end(&mark, Some(service));
        Ok(Measured::Whole(Box::new(fire_bench::record(
            profile,
            tests,
            load,
            engines.load_report(service).as_ref(),
            subject,
        ))))
    }

    /// A note that `service` of `slot` was not measured, and why.
    fn not_run(
        recorder: &mut dyn Recorder,
        profile: &BenchProfile,
        service: ServiceId,
        why: &str,
    ) -> Result<(), String> {
        recorder.note(
            object(&[
                ("code", json!("bench_not_run")),
                ("profile", json!(profile.id)),
                ("service_id", json!(service)),
                ("why", json!(why)),
            ]),
            &format!("no benchmark of `{}`: {why}", profile.id),
        )
    }

    fn measure(
        &self,
        slot: &str,
        service: ServiceId,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &AtomicBool,
    ) -> Result<(), String> {
        let Some(profile) = profile_for(self.job.release, slot) else {
            return Ok(());
        };
        if self.endpoint.through_of(service).is_none() {
            return Self::not_run(
                recorder,
                &profile,
                service,
                "the run's own endpoint is not open",
            );
        }
        let registered = self.registered(service);
        let subject = match registered
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|spec| self.subject(slot, service, spec))
        {
            Ok(subject) => subject,
            Err(why) => return Self::not_run(recorder, &profile, service, &why),
        };
        let Ok(spec) = registered else {
            return Ok(());
        };
        recorder.note(
            object(&[
                ("code", json!(BEGINS)),
                ("profile", json!(profile.id)),
                ("service_id", json!(service)),
            ]),
            &format!("benchmark of `{}` begins for `{service}`", profile.id),
        )?;
        let mut record = match self.bench_once(
            &profile,
            (service, &spec),
            &subject,
            engines,
            (&|| false, cancel),
        )? {
            Measured::Whole(record) => record,
            // Nothing asks it to stop: every test is sent.
            Measured::Stopped(_) => {
                return Self::not_run(recorder, &profile, service, "it was stopped");
            }
        };
        // What the row implies for the prior table: the estimator's arithmetic run backwards over
        // the plan's speed basis (spec F18, D-F18-45; F06, D-F06-91). The arithmetic is of an
        // engine that makes each token in turn: of one that drafts, nothing is stated
        // (D-F06-114).
        let drafted = spec
            .drafting
            .as_ref()
            .is_some_and(fire_types::service::Drafting::is_on);
        if let (Some(row), Some(speed), Some(entry)) = (
            record.row.as_mut(),
            self.ranked(slot).and_then(|ranked| ranked.speed.as_ref()),
            self.entry_of(&spec).filter(|_| !drafted),
        ) {
            row.coefficients =
                fire_estimate::speed::coefficients(&row.measurements, speed, entry.params);
        }
        fire_bench::append(self.job.dir, self.job.lock, &record)
            .map_err(|error| error.to_string())?;
        crate::commands::share::benchmark_event(
            self.job.dir,
            self.job.lock,
            self.job.release,
            &record,
        );
        let written = serde_json::to_value(&*record).unwrap_or_default();
        let held = written["require"]["held"].clone();
        let row = written["row"]["row_id"].clone();
        let no_row = written["no_row"]["code"].clone();
        let generation = fire_bench::generation(&record);
        let metric = metric_of(slot);
        let value = metric.and_then(|metric| fire_bench::figure(&record, metric));
        let mut outputs = object(&[
            ("code", json!(ADDED)),
            ("profile", json!(profile.id)),
            ("service_id", json!(service)),
            ("record_id", json!(record.record_id)),
            ("require_held", held.clone()),
            // The figure a tuning compares with, the plan's own configuration's (D-F06-41,
            // D-F06-90): generation for text, as before, and the slot's own beside it.
            ("tg_tps", json!(generation)),
            ("metric", json!(metric)),
            ("value", json!(value)),
        ]);
        let what = if written["row"].is_null() {
            outputs.insert("no_row".to_owned(), no_row.clone());
            format!("no row ({})", no_row.as_str().unwrap_or("not said"))
        } else {
            outputs.insert("row_id".to_owned(), row.clone());
            format!("row {}", row.as_str().unwrap_or_default())
        };
        let figure = match (metric, value) {
            (Some(metric), Some(value)) => figure_text(metric, value),
            (Some(metric), None) => format!("no {} figure", metric.as_str()),
            (None, _) => "no figure".to_owned(),
        };
        recorder.note(
            outputs,
            &format!(
                "record added to bench/results.jsonl: {figure}, requirement {}, {what}",
                held.as_str().unwrap_or("not said")
            ),
        )?;
        self.calibrate(slot, service, &record, engines, recorder)
    }

    /// What `record` measured, added to the machine's calibration (spec F06, D-F06-40,
    /// D-F06-88, D-F06-89): each half's code is journalled, and when any half observed
    /// something, `machine/calibration.json` is replaced whole through the five writes, with
    /// `restore_file` as its inverse. The next plan for this machine reads it.
    fn calibrate(
        &self,
        slot: &str,
        service: ServiceId,
        record: &BenchRecord,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
    ) -> Result<(), String> {
        let Some(ranked) = self.ranked(slot) else {
            return Ok(());
        };
        let place = RelPath::new(CALIBRATION).map_err(|error| error.to_string())?;
        // A document this build cannot read is replaced as if there were none; what it held
        // is kept by the undo record, and an undo puts it back.
        let previous: Option<Calibration> = self.job.dir.read_json(&place).ok().flatten();
        let made = fire_bench::calibrate(
            previous.as_ref(),
            &self.job.machine.profile_hash,
            record,
            ranked,
            engines.load_report(service).as_ref(),
        );
        let code = |half: Result<(), fire_bench::Skipped>| {
            half.map_or_else(fire_bench::Skipped::code, |()| "OK")
        };
        let (speed, buffers, working_set) =
            (code(made.speed), code(made.buffers), code(made.working_set));
        // What the effect's own lines say, and the note beside them with its code.
        let effect = object(&[
            ("service_id", json!(service)),
            ("record_id", json!(record.record_id)),
            ("speed", json!(speed)),
            ("buffers", json!(buffers)),
            ("working_set", json!(working_set)),
        ]);
        let mut outputs = effect.clone();
        outputs.insert("code".to_owned(), json!(execute::CALIBRATION));
        let changed = made.speed.is_ok() || made.buffers.is_ok() || made.working_set.is_ok();
        let observed = if made.speed.is_ok() {
            observed_text(&made.calibration, ranked)
        } else {
            String::new()
        };
        recorder.note(
            outputs,
            &format!(
                "calibration: speed {speed}{observed}, buffers {buffers}, working set \
                 {working_set}; `{CALIBRATION}` {}",
                if changed {
                    "is replaced"
                } else {
                    "is not changed"
                }
            ),
        )?;
        if !changed {
            return Ok(());
        }
        let mut bytes =
            serde_json::to_vec_pretty(&made.calibration).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        let path = place.under(self.job.dir.root());
        let made =
            recorder.replace(&execute::calibrate_step(), CALIBRATION, effect, &mut || {
                if let Some(folder) = path.parent() {
                    std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
                }
                write_atomic(&path, &bytes, AtomicOptions::default())
                    .map_err(|error| error.to_string())
            })?;
        match made {
            Ok(()) => Ok(()),
            Err(why) => recorder.note(
                object(&[
                    ("code", json!(execute::CALIBRATION)),
                    ("service_id", json!(service)),
                    ("written", json!(false)),
                ]),
                &format!("`{CALIBRATION}` could not be written, and what was there stands: {why}"),
            ),
        }
    }

    /// Loads `service` of `slot`, loaded on demand, through the endpoint's residency manager as
    /// the admin's load is (D-F09-126), and says so. `Ok(false)`: the manager did not load it,
    /// and the note says why.
    pub(super) fn load_on_demand(
        &self,
        (slot, service): (&str, ServiceId),
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &AtomicBool,
    ) -> Result<bool, String> {
        if engines.ready(service) {
            return Ok(true);
        }
        let Some(loader) = self.endpoint.load_of(service) else {
            return Ok(false);
        };
        let outcome = while_serving(engines, (cancel, ask_slice()), loader);
        let load_ms = engines.load_report(service).map(|report| report.load_ms);
        let mut outputs = object(&[
            ("code", json!(LOADED)),
            ("slot", json!(slot)),
            ("service_id", json!(service)),
            ("ok", json!(outcome.is_ok())),
        ]);
        let message = match &outcome {
            Ok(()) => {
                outputs.insert("load_ms".to_owned(), json!(load_ms));
                format!(
                    "the {slot} slot, loaded on demand, was loaded through the run's own \
                     endpoint{}",
                    load_ms.map_or_else(String::new, |ms| format!(" in {ms} ms"))
                )
            }
            Err(why) => {
                outputs.insert("why".to_owned(), json!(why));
                format!(
                    "the {slot} slot, loaded on demand, was not loaded by the run's own \
                     endpoint ({why})"
                )
            }
        };
        recorder.note(outputs, &message)?;
        Ok(outcome.is_ok())
    }

    /// Unloads `service` of `slot`, loaded on demand, when it is loaded, and says why.
    pub(super) fn unload_on_demand(
        (slot, service): (&str, ServiceId),
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        why: &str,
    ) -> Result<(), String> {
        if !engines.ready(service) {
            return Ok(());
        }
        let unloaded = engines.unload(service);
        let mut outputs = object(&[
            ("code", json!(UNLOADED)),
            ("slot", json!(slot)),
            ("service_id", json!(service)),
            ("ok", json!(unloaded.is_ok())),
        ]);
        if let Ok(observed) = &unloaded {
            outputs.insert("observed".to_owned(), json!(observed));
        }
        recorder.note(
            outputs,
            &match unloaded {
                Ok(_) => format!("the {slot} slot, loaded on demand, was unloaded: {why}"),
                Err(error) => {
                    format!("the {slot} slot, loaded on demand, could not be unloaded: {error}")
                }
            },
        )
    }

    /// `BENCH` (D-F09-126): the slots loaded on demand unloaded first, then every slot in the
    /// plan's order — a resident with the others loaded and idle, a slot loaded on demand loaded
    /// through the manager, measured and unloaded.
    fn bench(
        &self,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let ordered = self.ordered(engines);
        for (slot, service) in &ordered {
            if self.endpoint.on_demand(*service) {
                Self::unload_on_demand(
                    (slot, *service),
                    engines,
                    recorder,
                    "only the residents are loaded when the benchmarks begin",
                )?;
            }
        }
        for (slot, service) in ordered {
            if cancel.is_set() {
                break;
            }
            if self.measured(service) {
                continue;
            }
            let on_demand = self.endpoint.on_demand(service);
            if on_demand
                && profile_for(self.job.release, &slot).is_some()
                && !self.load_on_demand((&slot, service), engines, recorder, cancel.flag())?
            {
                continue;
            }
            self.measure(&slot, service, engines, recorder, cancel.flag())?;
            if on_demand {
                Self::unload_on_demand((&slot, service), engines, recorder, "it was measured")?;
            }
        }
        Ok(())
    }

    /// The run's own work of `VERIFY` (D-F09-129): each slot loaded on demand, in the plan's
    /// order, asked once by a request through the endpoint while it is not loaded — the first
    /// request of its profile — which loads it; then unloaded again.
    fn reloads(
        &self,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String> {
        for (slot, service) in self.ordered(engines) {
            if cancel.is_set() {
                break;
            }
            if !self.endpoint.on_demand(service) || self.noted(LOADED_BY_REQUEST, service) {
                continue;
            }
            Self::unload_on_demand(
                (&slot, service),
                engines,
                recorder,
                "a request is to load it again",
            )?;
            let asked = self.ask_once(&slot, service, engines, cancel.flag());
            let mut outputs = object(&[
                ("code", json!(LOADED_BY_REQUEST)),
                ("slot", json!(slot)),
                ("service_id", json!(service)),
                ("ok", json!(asked.is_ok())),
            ]);
            let message = match &asked {
                Ok(wait) => {
                    outputs.insert("load_wait_ms".to_owned(), json!(wait));
                    format!(
                        "a request for the {slot} slot through the run's own endpoint loaded \
                         it{}",
                        wait.map_or_else(String::new, |ms| format!(", and waited {ms} ms for it")),
                    )
                }
                Err(why) => {
                    outputs.insert("why".to_owned(), json!(why));
                    format!(
                        "a request for the {slot} slot through the run's own endpoint did not \
                         load it: {why}"
                    )
                }
            };
            recorder.note(outputs, &message)?;
            Self::unload_on_demand((&slot, service), engines, recorder, "it was asked once")?;
        }
        Ok(())
    }

    /// One request for `service` through the endpoint: the first test of its profile, once,
    /// with no warm-up. `Ok`: it was answered, with how long it waited for its model's load.
    fn ask_once(
        &self,
        slot: &str,
        service: ServiceId,
        engines: &mut dyn Engaged,
        cancel: &AtomicBool,
    ) -> Result<Option<u64>, String> {
        let profile = profile_for(self.job.release, slot)
            .ok_or("the release has no benchmark profile for the slot, so no request is known")?;
        let test = profile
            .tests
            .iter()
            .find(|test| test.test != TestKind::Load && test.test.measured_for(profile.slot))
            .copied()
            .ok_or("the slot's profile has no request")?;
        let spec = self.registered(service)?;
        let (port, key, model) = self
            .endpoint
            .through_of(service)
            .ok_or("the run's own endpoint is not open")?;
        let router = self
            .endpoint
            .router()
            .ok_or("the run's own endpoint is not open")?;
        let fed = self.fed(&profile, &spec);
        let inputs = fed.inputs(self.estimator());
        let once = BenchProfile {
            tests: vec![test],
            repetitions: 1,
            warmup: 0,
            ..profile
        };
        let through = Through {
            port,
            key: &key,
            model: model.as_str(),
        };
        // The request's own timing is the first recorded after this mark.
        let mark = router.timings_recorded();
        let tests = while_serving(engines, (cancel, ask_slice()), || {
            let timings = || router.timings();
            fire_bench::benchmark(
                &through,
                &once,
                &inputs,
                &timings,
                &fire_bench::Limits::default(),
            )
        });
        let answered = tests.first().is_some_and(|test| {
            test.samples
                .first()
                .is_some_and(|sample| sample.status == Some(200))
        });
        if !answered {
            let status = tests
                .first()
                .and_then(|test| test.samples.first())
                .and_then(|sample| sample.status);
            return Err(status.map_or_else(
                || "no answer came".to_owned(),
                |status| format!("the endpoint answered {status}"),
            ));
        }
        // Recorded once its answer was written, which its client may see end a moment before:
        // waited for, and read as this request's — never an older request's, and never none
        // because it was read too soon.
        let own = router.timings_after(mark, std::time::Instant::now() + TIMING_WAIT);
        let wait = own
            .iter()
            .find(|timing| timing.model.as_ref() == Some(&model))
            .ok_or("the endpoint recorded no timing of the request")?
            .load_wait_ms;
        Ok(wait)
    }
}

impl InState for Benchmark<'_> {
    fn states(&self) -> &[RunState] {
        &[RunState::Bench, RunState::Tune, RunState::Verify]
    }

    fn entered(
        &self,
        state: RunState,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String> {
        match state {
            RunState::Bench => self.bench(engines, recorder, cancel),
            RunState::Tune => super::tune::tune(self, engines, recorder, cancel),
            RunState::Verify => self.reloads(engines, recorder, cancel),
            _ => Ok(()),
        }
    }

    /// An on-demand slot is unloaded once its own actions of `EXECUTE` are done (D-F09-127), so
    /// that the residents and at most one slot loaded on demand are loaded at once.
    fn after(
        &self,
        action: &Action,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
    ) -> Result<(), String> {
        let on_demand = &self.job.plan.residency.on_demand;
        let Some(slot) = slot_named(action) else {
            return Ok(());
        };
        if !on_demand.iter().any(|held| held == slot)
            || execute::state_of(action) != RunState::Execute
        {
            return Ok(());
        }
        // The last action of `EXECUTE` that names the slot.
        let last = self
            .job
            .actions
            .iter()
            .filter(|later| {
                slot_named(later) == Some(slot) && execute::state_of(later) == RunState::Execute
            })
            .map(Action::n)
            .max();
        if last != Some(action.n()) {
            return Ok(());
        }
        let Some((_, service)) = engines
            .instances()
            .into_iter()
            .find(|(held, _)| held == slot)
        else {
            return Ok(());
        };
        Self::unload_on_demand(
            (slot, service),
            engines,
            recorder,
            "its own actions are done, and it is loaded on demand",
        )
    }
}

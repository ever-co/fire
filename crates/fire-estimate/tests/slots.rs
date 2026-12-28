// SPDX-License-Identifier: Apache-2.0
//! Every model type: what it holds, how fast it is, how it is ranked (spec F06, §16; A-F06-40 …
//! A-F06-44, and the estimator's half of A-F06-46).
//!
//! The knowledge base is a real compiled release (`edge-117`) with the knowledge base's M6 keys
//! added in memory: a model of each slot, its pin, the rows of the five coefficients and an
//! intent's floors per slot. The figures of the added rows are the test's own, so that each
//! expectation is the arithmetic of the spec and nothing else.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::float_cmp)]

use fire_estimate::{Inputs, rank};
use fire_kb::profile_facts;
use fire_store::catalog;
use fire_types::calibration::{
    BufferObservation, Calibration, SpeedCalibration, SpeedObservation, WorkingSetCalibration,
};
use fire_types::kb::bench::TestKind;
use fire_types::kb::{
    ArticlesIndex, ArtifactsIndex, Backend, BufferBasis, ClassesIndex, ModelsIndex, PolicyIndex,
    ResultsIndex, Slot,
};
use fire_types::service::ClaimedMemory;
use fire_types::{
    EvidenceLevel, FilteredCandidate, Intent, KbRef, MachineProfile, MemoryClaim, PlacementKind,
    RAM_DEVICE, RankRequest, RankedCandidate, Ranking, ReasonCode, ScaleOf,
};
use serde_json::{Value, json};

const DIR: &str = "../fire-types/tests/kb/edge-117/index";
const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");

/// The engine the test's models name. No article of the release describes it, so no buffers are
/// planned for it, and every plan says so.
const ENGINE: &str = "engine.test-media";

fn read(name: &str) -> Value {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join(DIR)
        .join(name);
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// One real release, held as JSON so that the M6 keys can be added to it.
struct Kb {
    models: Value,
    artifacts: Value,
    classes: Value,
    policy: Value,
    results: Value,
    articles: Value,
}

impl Kb {
    fn real() -> Self {
        Self {
            models: read("models.json"),
            artifacts: read("artifacts.json"),
            classes: read("classes.json"),
            policy: read("policy.json"),
            results: read("results.json"),
            articles: read("articles.json"),
        }
    }

    /// The family of the release's first model, which every added entry names: a family the
    /// release carries.
    fn family(&self) -> String {
        self.models["models"][0]["family"]
            .as_str()
            .unwrap()
            .to_owned()
    }

    /// A model of `slot`: one file of `bytes` on the test's engine, with what `extra` states
    /// over the entry.
    fn model(&mut self, id: &str, slot: Slot, bytes: u64, extra: &Value) {
        let mut entry = self.models["models"][0].clone();
        let fields = entry.as_object_mut().unwrap();
        for unread in [
            "architecture",
            "context",
            "quality",
            "aliases",
            "capabilities",
        ] {
            fields.remove(unread);
        }
        fields.insert("id".into(), json!(id));
        fields.insert("slot".into(), json!(slot.as_str()));
        fields.insert("family".into(), json!(self.family()));
        fields.insert("intents_hint".into(), json!(["balanced"]));
        fields.insert(
            "params".into(),
            json!({ "active_b": 1.0, "total_b": 1.0, "moe": false }),
        );
        fields.insert(
            "artifacts".into(),
            json!([{ "artifact": format!("{id}.file"), "engines": [ENGINE], "format": "gguf",
                      "quant": "Q8_0", "bpw": 8.5, "trust": "vendor" }]),
        );
        for (key, value) in extra.as_object().unwrap() {
            fields.insert(key.clone(), value.clone());
        }
        self.models["models"].as_array_mut().unwrap().push(entry);
        let mut pin = self.artifacts["items"][0].clone();
        pin["pin"]["id"] = json!(format!("{id}.file"));
        pin["pin"]["bytes"] = json!(bytes);
        self.artifacts["items"].as_array_mut().unwrap().push(pin);
    }

    /// A prior row, put first: the first row that applies is the prior.
    fn prior_first(&mut self, row: Value) {
        self.results["priors"]
            .as_array_mut()
            .unwrap()
            .insert(0, row);
    }

    /// Every intent's floor, cap and task for `slot`.
    fn slot_policy(&mut self, slot: Slot, policy: &Value) {
        for intent in self.policy["intents"]["intents"].as_array_mut().unwrap() {
            intent
                .as_object_mut()
                .unwrap()
                .entry("slots")
                .or_insert_with(|| json!({}))[slot.as_str()] = policy.clone();
        }
    }

    fn rank_with(&self, request: &RankRequest, calibration: Option<Calibration>) -> Ranking {
        let models: ModelsIndex = serde_json::from_value(self.models.clone()).unwrap();
        let artifacts: ArtifactsIndex = serde_json::from_value(self.artifacts.clone()).unwrap();
        let classes: ClassesIndex = serde_json::from_value(self.classes.clone()).unwrap();
        let policy: PolicyIndex = serde_json::from_value(self.policy.clone()).unwrap();
        let results: ResultsIndex = serde_json::from_value(self.results.clone()).unwrap();
        let articles: ArticlesIndex = serde_json::from_value(self.articles.clone()).unwrap();
        let catalog = catalog(&models, &artifacts.items);
        let profile: MachineProfile = serde_json::from_str(THIS_MACHINE).unwrap();
        let facts = profile_facts(&profile);
        let mut inputs = Inputs::from_parts(
            &catalog,
            classes.rules.as_ref(),
            &policy,
            &results,
            &articles.items,
            &facts,
        );
        if let Some(calibration) = calibration {
            inputs = inputs.with_calibration(calibration);
        }
        rank(&inputs, request)
    }

    fn rank(&self, request: &RankRequest) -> Ranking {
        self.rank_with(request, None)
    }
}

/// A request for `slot` on the processor.
fn ask(slot: Slot) -> RankRequest {
    let mut request = RankRequest::new(Intent::Balanced, slot);
    request.backends.insert(KbRef::from(ENGINE), Backend::Cpu);
    request
}

fn ranked<'r>(ranking: &'r Ranking, model: &str) -> &'r RankedCandidate {
    ranking
        .ranked
        .iter()
        .find(|found| found.candidate.model.as_str() == model)
        .unwrap_or_else(|| panic!("{model} is not ranked: {ranking:#?}"))
}

fn filtered<'r>(ranking: &'r Ranking, model: &str) -> &'r FilteredCandidate {
    ranking
        .filtered
        .iter()
        .find(|found| found.candidate.model.as_str() == model)
        .unwrap_or_else(|| panic!("{model} is not kept out: {ranking:#?}"))
}

fn codes(out: &FilteredCandidate) -> Vec<ReasonCode> {
    out.reasons.iter().map(|reason| reason.code).collect()
}

/// A full-attention transformer of 28 layers, eight heads of 128 wide: 114,688 bytes of cache a
/// token at 16 bits.
fn embedding_entry(max_input_tokens: u64) -> Value {
    json!({
        "context": { "native": 32768 },
        "architecture": { "layers": 28, "attention": [
            { "type": "full", "layers": 28, "kv_heads": 8, "head_dim": 128 }
        ] },
        "modalities": { "input": ["text"], "output": ["embedding"] },
        "serving": { "max_input_tokens": max_input_tokens }
    })
}

const KV_PER_TOKEN: u64 = 28 * 2 * 8 * 128 * 2;

fn pp_row() -> Value {
    json!({ "id": "prior.test.pp-cpu", "coefficient": "pp_reference_tps", "backends": ["cpu"],
            "value": 400.0, "low": 300.0, "high": 500.0, "spread": "range", "rows": 0,
            "basis": "proposal", "reference_params_b": 1.5, "note": "The test's own row." })
}

#[test]
fn an_embedding_model_is_planned_at_its_input_length_and_estimated_from_prompt_processing() {
    // A-F06-40.
    let mut kb = Kb::real();
    kb.model(
        "model.test-embed",
        Slot::Embeddings,
        639_150_592,
        &embedding_entry(8192),
    );
    kb.prior_first(pp_row());
    let ranking = kb.rank(&ask(Slot::Embeddings));
    let first = ranked(&ranking, "model.test-embed");
    let memory = &first.memory;
    // At its input length, not grown to its native one, which fits too.
    assert_eq!(memory.context, Some(8192));
    assert_eq!(memory.context_native, Some(32768));
    assert_eq!(memory.placement, PlacementKind::Full);
    assert_eq!(memory.devices[0].kv_bytes, 8192 * KV_PER_TOKEN);
    assert!(
        !memory
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::ContextBelowNative)
    );
    // The figure: the row times the reference over the model's active parameters.
    assert_eq!(first.speed, None);
    let estimate = first.estimate.as_ref().unwrap();
    assert_eq!(estimate.metric, TestKind::EmbTps);
    assert_eq!(estimate.level, EvidenceLevel::Prior);
    for (got, row) in [
        (estimate.figure.low, 300.0),
        (estimate.figure.mid, 400.0),
        (estimate.figure.high, 500.0),
    ] {
        assert!((got - row * 1.5 / 1.0).abs() < 1e-9, "{got}");
    }
    let basis = &estimate.basis[0];
    assert_eq!(basis.prior, "prior.test.pp-cpu");
    assert_eq!(basis.ratios[0].of, ScaleOf::ActiveParams);
    assert_eq!(
        (basis.ratios[0].plan, basis.ratios[0].reference),
        (1.0, 1.5)
    );
    // The plan of the file records the slot's figure under its name.
    let stored = serde_json::to_value(first.to_estimate().unwrap()).unwrap();
    assert_eq!(stored["emb_tps_mid"], json!(600.0));
    assert_eq!(stored["emb_tps"], json!([450.0, 750.0]));

    // One token above what fits is a model that does not fit, and is never split.
    let fits = 8192 + memory.devices[0].spare_bytes / KV_PER_TOKEN;
    let mut kb = Kb::real();
    kb.model(
        "model.test-embed",
        Slot::Embeddings,
        639_150_592,
        &embedding_entry(fits),
    );
    kb.prior_first(pp_row());
    let at_the_edge = kb.rank(&ask(Slot::Embeddings));
    assert_eq!(
        ranked(&at_the_edge, "model.test-embed").memory.context,
        Some(fits)
    );
    let mut kb = Kb::real();
    kb.model(
        "model.test-embed",
        Slot::Embeddings,
        639_150_592,
        &embedding_entry(fits + 1),
    );
    kb.prior_first(pp_row());
    let over = kb.rank(&ask(Slot::Embeddings));
    let out = filtered(&over, "model.test-embed");
    assert_eq!(codes(out), vec![ReasonCode::DoesNotFit]);
    assert!(out.reasons[0].detail.contains("Only a text model is split"));

    // A mixture of experts takes the release's factor row for prompt processing.
    let mut kb = Kb::real();
    let mut moe = embedding_entry(8192);
    moe["params"] = json!({ "active_b": 0.5, "total_b": 3.0, "moe": true });
    // The factor row applies to a model of a mixture-of-experts size class.
    moe["size_class"] = json!("moe");
    kb.model("model.test-embed-moe", Slot::Embeddings, 639_150_592, &moe);
    kb.prior_first(pp_row());
    let ranking = kb.rank(&ask(Slot::Embeddings));
    let estimate = ranked(&ranking, "model.test-embed-moe")
        .estimate
        .clone()
        .unwrap();
    assert_eq!(
        estimate.basis[0].moe_prior.as_deref(),
        Some("prior.moe.pp-factor")
    );
    let factor = kb.results["priors"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["id"] == "prior.moe.pp-factor")
        .unwrap()["value"]
        .as_f64()
        .unwrap();
    assert!((estimate.figure.mid - 400.0 * 1.5 / 0.5 * factor).abs() < 1e-6);
}

/// What a model of a held slot states: its serving block.
fn held(serving: &Value) -> Value {
    json!({
        "modalities": { "input": ["text"], "output": ["image"] },
        "serving": serving
    })
}

#[test]
fn speech_images_and_video_hold_their_weights_their_buffers_and_a_working_set() {
    // A-F06-41.
    let mut kb = Kb::real();
    kb.model(
        "model.test-stt",
        Slot::Stt,
        150_000_000,
        &held(&json!({ "working_set": [
            { "id": "audio", "gib": 0.25, "basis": "published" }
        ] })),
    );
    kb.model(
        "model.test-image",
        Slot::Image,
        3_000_000_000,
        &held(&json!({ "pixels": 262_144, "steps": 8, "working_set": [
            { "id": "latents", "bytes_per_pixel": 4096.0, "basis": "proposal",
              "note": "One step's latents and activations." },
            { "id": "decoder", "gib": 1.0, "basis": "published" }
        ] })),
    );
    kb.model(
        "model.test-video",
        Slot::Video,
        2_000_000_000,
        &held(
            &json!({ "pixels": 1000, "steps": 4, "frames": 9, "working_set": [
            { "id": "latents", "bytes_per_pixel": 100.0, "basis": "proposal", "note": "A guess." }
        ] }),
        ),
    );
    kb.model(
        "model.test-odd",
        Slot::Image,
        1_000_000_000,
        &held(&json!({ "pixels": 1000, "working_set": [
            { "id": "frames", "bytes_per_frame": 1024, "basis": "proposal", "note": "A guess." }
        ] })),
    );
    kb.model(
        "model.test-image-no-pixels",
        Slot::Image,
        1_000_000_000,
        &held(&json!({ "working_set": [
            { "id": "latents", "bytes_per_pixel": 10.0, "basis": "proposal", "note": "A guess." }
        ] })),
    );
    kb.model("model.test-bare", Slot::Stt, 1_000_000, &json!({}));

    let stt = kb.rank(&ask(Slot::Stt));
    // No coefficient row: kept out, its memory plan attached.
    let out = filtered(&stt, "model.test-stt");
    assert_eq!(codes(out), vec![ReasonCode::NoSpeedPrior]);
    let memory = out.memory.as_ref().unwrap();
    assert_eq!(memory.context, None);
    // One request at a time (D-F06-82).
    assert_eq!(memory.sequences, Some(1));
    assert_eq!(memory.working_set.len(), 1);
    assert_eq!(memory.working_set[0].term, "audio");
    assert_eq!(memory.working_set[0].basis, BufferBasis::Published);
    assert_eq!(memory.working_set[0].bytes, 1 << 28);
    let device = &memory.devices[0];
    assert_eq!(device.working_set_bytes, Some(1 << 28));
    assert_eq!(device.planned_bytes, 150_000_000 + (1 << 28));
    assert!(
        memory
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::BuffersNotStated)
    );
    // An entry without `serving` is not planned as its file alone.
    let bare = filtered(&stt, "model.test-bare");
    assert_eq!(codes(bare), vec![ReasonCode::ServingNotStated]);
    assert_eq!(bare.memory, None);

    let image = kb.rank(&ask(Slot::Image));
    let memory = filtered(&image, "model.test-image").memory.clone().unwrap();
    let latents = 4096 * 262_144;
    assert_eq!(memory.working_set[0].bytes, latents);
    assert_eq!(memory.working_set[1].bytes, 1 << 30);
    assert_eq!(
        memory.devices[0].working_set_bytes,
        Some(latents + (1 << 30))
    );
    assert!(
        memory
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::WorkingSetIsAProposal)
    );
    let odd = filtered(&image, "model.test-odd");
    assert_eq!(codes(odd), vec![ReasonCode::WorkingSetUnknown]);
    assert!(odd.reasons[0].detail.contains("bytes_per_frame"));
    let no_pixels = filtered(&image, "model.test-image-no-pixels");
    assert_eq!(codes(no_pixels), vec![ReasonCode::WorkingSetUnknown]);
    assert!(no_pixels.reasons[0].detail.contains("serving.pixels"));

    // A clip's term is per pixel of every frame.
    let video = kb.rank(&ask(Slot::Video));
    let memory = filtered(&video, "model.test-video").memory.clone().unwrap();
    assert_eq!(memory.working_set[0].bytes, 100 * 1000 * 9);
}

fn coefficient_row(id: &str, coefficient: &str, value: f64, references: &Value) -> Value {
    let mut row = json!({ "id": id, "coefficient": coefficient, "backends": ["cpu"],
                          "value": value, "low": value / 2.0, "high": value * 2.0,
                          "spread": "range", "rows": 0, "basis": "proposal",
                          "note": "The test's own row." });
    for (key, figure) in references.as_object().unwrap() {
        row[key] = figure.clone();
    }
    row
}

#[test]
fn each_coefficient_is_its_row_times_exactly_the_ratios_its_references_name() {
    // A-F06-42.
    let mut kb = Kb::real();
    let image = json!({ "pixels": 262_144, "steps": 8, "working_set": [
        { "id": "decoder", "gib": 0.5, "basis": "published" } ] });
    let speech = json!({ "working_set": [ { "id": "audio", "gib": 0.1, "basis": "published" } ] });
    let mut big = held(&speech);
    big["params"] = json!({ "active_b": 2.0, "total_b": 2.0, "moe": false });
    kb.model("model.test-stt", Slot::Stt, 100_000_000, &big);
    kb.model("model.test-tts", Slot::Tts, 100_000_000, &big);
    let mut picture = held(&image);
    picture["params"] = json!({ "active_b": 6.0, "total_b": 6.0, "moe": false });
    kb.model("model.test-image", Slot::Image, 1_000_000_000, &picture);
    let mut no_steps = picture.clone();
    no_steps["serving"].as_object_mut().unwrap().remove("steps");
    kb.model(
        "model.test-image-no-steps",
        Slot::Image,
        1_000_000_000,
        &no_steps,
    );
    let mut clip = held(
        &json!({ "pixels": 1000, "steps": 4, "frames": 9, "working_set": [
        { "id": "decoder", "gib": 0.5, "basis": "published" } ] }),
    );
    clip["params"] = json!({ "active_b": 5.0, "total_b": 5.0, "moe": false });
    kb.model("model.test-video", Slot::Video, 1_000_000_000, &clip);

    // A row whose condition does not hold is passed over for the next; none is borrowed.
    let mut never = coefficient_row(
        "prior.test.asr-never",
        "asr_rtf_reference",
        9.0,
        &json!({ "reference_params_b": 1.0 }),
    );
    never["when"] = json!({ "fact": "cpu.cores.logical", "gte": 100_000 });
    for row in [
        coefficient_row(
            "prior.test.vid",
            "vid_s_reference",
            600.0,
            &json!({ "reference_params_b": 5.0, "reference_pixels": 2000.0,
                     "reference_steps": 8.0, "reference_frames": 18.0 }),
        ),
        coefficient_row(
            "prior.test.img",
            "img_s_reference",
            20.0,
            &json!({ "reference_params_b": 2.0, "reference_pixels": 1_048_576.0,
                     "reference_steps": 20.0 }),
        ),
        coefficient_row(
            "prior.test.ttfa",
            "tts_ttfa_reference_ms",
            300.0,
            &json!({ "reference_params_b": 1.0 }),
        ),
        coefficient_row(
            "prior.test.tts",
            "tts_rtf_reference",
            0.2,
            &json!({ "reference_params_b": 1.0 }),
        ),
        coefficient_row(
            "prior.test.asr",
            "asr_rtf_reference",
            0.1,
            &json!({ "reference_params_b": 1.0 }),
        ),
        never,
    ] {
        kb.prior_first(row);
    }

    let mid = |ranking: &Ranking, model: &str| {
        let estimate = ranked(ranking, model).estimate.clone().unwrap();
        (estimate.figure.mid, estimate)
    };
    let (asr, estimate) = mid(&kb.rank(&ask(Slot::Stt)), "model.test-stt");
    // Twice the parameters, twice the work: 0.1 × 2 / 1.
    assert!((asr - 0.2).abs() < 1e-12);
    assert_eq!(estimate.basis[0].prior, "prior.test.asr");
    assert_eq!(estimate.metric, TestKind::AsrRtf);
    let (tts, estimate) = mid(&kb.rank(&ask(Slot::Tts)), "model.test-tts");
    assert!((tts - 0.4).abs() < 1e-12);
    assert!((estimate.first_audio_ms.unwrap().mid - 600.0).abs() < 1e-9);
    let image = kb.rank(&ask(Slot::Image));
    let (seconds, estimate) = mid(&image, "model.test-image");
    // 20 × (6/2) × (262,144/1,048,576) × (8/20).
    assert!((seconds - 20.0 * 3.0 * 0.25 * 0.4).abs() < 1e-9);
    let ratios: Vec<ScaleOf> = estimate.basis[0].ratios.iter().map(|r| r.of).collect();
    assert_eq!(
        ratios,
        vec![ScaleOf::ActiveParams, ScaleOf::Pixels, ScaleOf::Steps]
    );
    let out = filtered(&image, "model.test-image-no-steps");
    assert_eq!(codes(out), vec![ReasonCode::PlanningFieldsMissing]);
    assert!(out.reasons[0].detail.contains("serving.steps"));
    let (clip, _) = mid(&kb.rank(&ask(Slot::Video)), "model.test-video");
    // 600 × (5/5) × (1000/2000) × (4/8) × (9/18).
    assert!((clip - 600.0 * 0.5 * 0.5 * 0.5).abs() < 1e-9);

    // On a backend no row names there is no figure, and the nearest row is not borrowed.
    let mut vulkan = ask(Slot::Stt);
    vulkan.backends.insert(KbRef::from(ENGINE), Backend::Vulkan);
    let out = kb.rank(&vulkan);
    assert_eq!(
        codes(filtered(&out, "model.test-stt")),
        vec![ReasonCode::NoSpeedPrior]
    );
}

#[test]
fn what_other_slots_hold_is_taken_off_the_budget_and_said() {
    // A-F06-43.
    let mut kb = Kb::real();
    kb.model(
        "model.test-embed",
        Slot::Embeddings,
        639_150_592,
        &embedding_entry(8192),
    );
    kb.prior_first(pp_row());
    let alone = kb.rank(&ask(Slot::Embeddings));
    let before = ranked(&alone, "model.test-embed");
    assert!(
        !before
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::ReservedByOtherSlots)
    );
    let spare = before.memory.devices[0].spare_bytes;

    let claim = |bytes: u64| {
        MemoryClaim(vec![ClaimedMemory {
            device: RAM_DEVICE.to_owned(),
            pool: fire_types::kb::MemoryPool::Ram,
            bytes,
            floor: None,
        }])
    };
    let mut beside = ask(Slot::Embeddings);
    beside.reserved = vec![claim(spare / 2)];
    let reserved = kb.rank(&beside);
    let after = ranked(&reserved, "model.test-embed");
    assert_eq!(after.memory.devices[0].spare_bytes, spare - spare / 2);
    let note = after
        .notes
        .iter()
        .find(|note| note.code == ReasonCode::ReservedByOtherSlots)
        .unwrap();
    assert!(note.detail.contains("main memory"), "{}", note.detail);
    // The headroom is the device's, as it was: nothing of it is kept twice.
    assert_eq!(
        after.memory.devices[0].headroom_bytes,
        before.memory.devices[0].headroom_bytes
    );

    // What fitted by less than the reservation does not fit, and says what others hold.
    let mut crowded = ask(Slot::Embeddings);
    crowded.reserved = vec![claim(spare / 2), claim(spare / 2 + 1)];
    let crowded = kb.rank(&crowded);
    let out = filtered(&crowded, "model.test-embed");
    assert_eq!(codes(out), vec![ReasonCode::DoesNotFit]);
    assert!(
        out.reasons[0]
            .detail
            .contains("other slots of the plan hold"),
        "{}",
        out.reasons[0].detail
    );
}

#[test]
fn a_figure_where_less_is_better_is_turned_and_floored_in_its_own_direction() {
    // A-F06-44.
    let mut kb = Kb::real();
    let speech = json!({ "working_set": [ { "id": "audio", "gib": 0.1, "basis": "published" } ] });
    for (id, active) in [("model.test-stt-small", 1.0), ("model.test-stt-large", 4.0)] {
        let mut entry = held(&speech);
        entry["params"] = json!({ "active_b": active, "total_b": active, "moe": false });
        kb.model(id, Slot::Stt, 100_000_000, &entry);
    }
    kb.prior_first(coefficient_row(
        "prior.test.asr",
        "asr_rtf_reference",
        0.1,
        &json!({ "reference_params_b": 1.0 }),
    ));
    // No floor, cap or task for the slot: said once, on the ranking.
    let unstated = kb.rank(&ask(Slot::Stt));
    assert_eq!(
        unstated
            .problems
            .iter()
            .filter(|problem| problem.code == ReasonCode::SlotPolicyNotStated)
            .count(),
        1
    );
    let term = |ranking: &Ranking, model: &str| {
        ranked(ranking, model)
            .utility
            .speed
            .map(|term| term.value)
            .unwrap()
    };
    // The faster one has the smaller figure and the larger term.
    assert!(term(&unstated, "model.test-stt-small") > term(&unstated, "model.test-stt-large"));
    assert!((term(&unstated, "model.test-stt-small") - 10.0).abs() < 1e-9);
    assert_eq!(
        unstated.ranked[0].candidate.model.as_str(),
        "model.test-stt-small"
    );

    // A floor in seconds of work per second of audio keeps the slower one out.
    kb.slot_policy(Slot::Stt, &json!({ "speed_floor": 0.2, "speed_cap": 0.05 }));
    let floored = kb.rank(&ask(Slot::Stt));
    assert!(
        !floored
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::SlotPolicyNotStated)
    );
    let out = filtered(&floored, "model.test-stt-large");
    assert_eq!(codes(out), vec![ReasonCode::BelowSpeedFloor]);
    // The small one's figure, 0.1, is under its floor; its slow end, 0.2, is at it.
    let small = ranked(&floored, "model.test-stt-small");
    assert!((term(&floored, "model.test-stt-small") - 10.0).abs() < 1e-9);
    assert!(
        !small
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::SpeedFloorWithinRange)
    );
    // The cap: a figure faster than it counts as the cap.
    kb.slot_policy(Slot::Stt, &json!({ "speed_cap": 0.2 }));
    let capped = kb.rank(&ask(Slot::Stt));
    assert!((term(&capped, "model.test-stt-small") - 5.0).abs() < 1e-9);
}

#[test]
fn a_calibration_of_a_figure_where_less_is_better_makes_the_next_estimate_faster() {
    // A-F06-46, the estimator's half.
    let mut kb = Kb::real();
    kb.model(
        "model.test-stt",
        Slot::Stt,
        100_000_000,
        &held(&json!({ "working_set": [
            { "id": "audio", "gib": 0.5, "basis": "proposal", "note": "A guess." },
            { "id": "buffer", "gib": 0.25, "basis": "published" }
        ] })),
    );
    kb.prior_first(coefficient_row(
        "prior.test.asr",
        "asr_rtf_reference",
        0.1,
        &json!({ "reference_params_b": 1.0 }),
    ));
    let prior = kb.rank(&ask(Slot::Stt));
    let first = ranked(&prior, "model.test-stt");
    let devices: Vec<String> = first
        .estimate
        .as_ref()
        .unwrap()
        .basis
        .iter()
        .map(|b| b.device.clone())
        .collect();

    let mut calibration = Calibration::new("test");
    // An entry with no metric is of generation: it does not touch this figure.
    calibration.speeds.push(SpeedCalibration {
        engine: KbRef::from(ENGINE),
        backend: Some(Backend::Cpu),
        devices: devices.clone(),
        metric: None,
        ratio: 4.0,
        observations: vec![SpeedObservation {
            record_id: "bch_1".to_owned(),
            measured_tps: 4.0,
            prior_tps: 1.0,
        }],
    });
    let untouched = kb.rank_with(&ask(Slot::Stt), Some(calibration.clone()));
    assert_eq!(
        ranked(&untouched, "model.test-stt").estimate,
        first.estimate
    );

    // Measured twice as fast as estimated: the ratio is two, and the figure halves.
    calibration.speeds.push(SpeedCalibration {
        engine: KbRef::from(ENGINE),
        backend: Some(Backend::Cpu),
        devices,
        metric: Some(TestKind::AsrRtf),
        ratio: 2.0,
        observations: vec![SpeedObservation {
            record_id: "bch_2".to_owned(),
            measured_tps: 2.0,
            prior_tps: 1.0,
        }],
    });
    // A working set observed in main memory replaces the proposal terms and names its source.
    calibration.working_sets.push(WorkingSetCalibration {
        engine: KbRef::from(ENGINE),
        backend: Some(Backend::Cpu),
        model: KbRef::from("model.test-stt"),
        bytes: 300 << 20,
        observations: vec![BufferObservation {
            record_id: "bch_2".to_owned(),
            bytes: 300 << 20,
            source: "private".to_owned(),
        }],
    });
    let calibrated = kb.rank_with(&ask(Slot::Stt), Some(calibration));
    let after = ranked(&calibrated, "model.test-stt");
    let estimate = after.estimate.as_ref().unwrap();
    assert_eq!(estimate.level, EvidenceLevel::Calibrated);
    let before = first.estimate.as_ref().unwrap().figure;
    assert!((estimate.figure.mid - before.mid / 2.0).abs() < 1e-12);
    assert!((estimate.figure.low - before.low / 2.0).abs() < 1e-12);
    assert!(
        after
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::SpeedCalibrated)
    );
    let terms: Vec<(&str, BufferBasis, u64)> = after
        .memory
        .working_set
        .iter()
        .map(|term| (term.term.as_str(), term.basis, term.bytes))
        .collect();
    assert_eq!(
        terms,
        vec![
            ("buffer", BufferBasis::Published, 1 << 28),
            ("observed", BufferBasis::Measured, 300 << 20)
        ]
    );
    assert!(
        after.memory.working_set[1]
            .note
            .as_deref()
            .unwrap()
            .contains("Observed on this machine")
    );
}

#[test]
fn a_model_of_several_files_holds_every_part_and_one_without_a_pin_has_no_size() {
    // D-F06-77; the knowledge base's R-K07-4.
    let mut kb = Kb::real();
    let mut entry = held(&json!({ "working_set": [
        { "id": "audio", "gib": 0.1, "basis": "published" } ] }));
    entry["artifacts"] = json!([{ "artifact": "model.test-tts.file", "engines": [ENGINE],
        "format": "gguf", "quant": "Q8_0", "trust": "vendor",
        "parts": [{ "role": "mmproj", "artifact": "test-codec" }] }]);
    kb.model("model.test-tts", Slot::Tts, 100_000_000, &entry);
    let mut orphan = entry.clone();
    orphan["artifacts"][0]["artifact"] = json!("model.test-tts-orphan.file");
    orphan["artifacts"][0]["parts"][0]["artifact"] = json!("test-codec-unpinned");
    kb.model("model.test-tts-orphan", Slot::Tts, 100_000_000, &orphan);
    let mut pin = kb.artifacts["items"][0].clone();
    pin["pin"]["id"] = json!("test-codec");
    pin["pin"]["bytes"] = json!(45_000_000);
    kb.artifacts["items"].as_array_mut().unwrap().push(pin);

    let ranking = kb.rank(&ask(Slot::Tts));
    let memory = filtered(&ranking, "model.test-tts").memory.clone().unwrap();
    assert_eq!(memory.devices[0].weights_bytes, 145_000_000);
    let out = filtered(&ranking, "model.test-tts-orphan");
    assert_eq!(codes(out), vec![ReasonCode::SizeUnknown]);
    assert!(out.reasons[0].detail.contains("test-codec-unpinned"));
}

#[test]
fn a_buffer_term_that_names_its_slots_is_counted_for_those_slots_only() {
    // D-F06-80; the knowledge base's R-F-M6-12.
    let mut kb = Kb::real();
    let mut article = kb.articles["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["id"] == "engine.llama-cpp")
        .unwrap()
        .clone();
    article["id"] = json!(ENGINE);
    article["meta"]["id"] = json!(ENGINE);
    article["meta"]["buffers"] = json!([
        { "id": "embedding_scratch", "gib": 0.5, "basis": "proposal", "slots": ["embeddings"],
          "note": "The batch's activations at the input length." }
    ]);
    kb.articles["items"].as_array_mut().unwrap().push(article);
    kb.model(
        "model.test-embed",
        Slot::Embeddings,
        639_150_592,
        &embedding_entry(8192),
    );
    kb.model(
        "model.test-stt",
        Slot::Stt,
        100_000_000,
        &held(&json!({ "working_set": [ { "id": "audio", "gib": 0.1, "basis": "published" } ] })),
    );
    kb.prior_first(pp_row());

    let embeddings = kb.rank(&ask(Slot::Embeddings));
    let memory = &ranked(&embeddings, "model.test-embed").memory;
    assert_eq!(memory.buffers.len(), 1);
    assert_eq!(memory.buffers[0].term, "embedding_scratch");
    assert_eq!(memory.devices[0].buffers_bytes, Some(1 << 29));

    // Speech is served by the same engine, and the term is not its.
    let stt = kb.rank(&ask(Slot::Stt));
    let memory = filtered(&stt, "model.test-stt").memory.clone().unwrap();
    assert_eq!(memory.buffers, Vec::new());
    assert_eq!(memory.devices[0].buffers_bytes, Some(0));
}

#[test]
fn a_file_of_another_slot_with_no_quantisation_label_is_not_held_to_the_ladder() {
    // D-F06-81: a whisper or a diffusion file has no label on the ladder of GGUF builds.
    let mut kb = Kb::real();
    let mut entry = held(&json!({ "working_set": [
        { "id": "audio", "gib": 0.1, "basis": "published" } ] }));
    entry["size_class"] = json!("tiny");
    entry["artifacts"] = json!([{ "artifact": "model.test-stt.file", "engines": [ENGINE],
                                  "format": "gguf", "trust": "vendor" }]);
    kb.model("model.test-stt", Slot::Stt, 100_000_000, &entry);
    kb.prior_first(coefficient_row(
        "prior.test.asr",
        "asr_rtf_reference",
        0.1,
        &json!({ "reference_params_b": 1.0 }),
    ));
    let ranking = kb.rank(&ask(Slot::Stt));
    let chosen = ranked(&ranking, "model.test-stt");
    assert_eq!(chosen.candidate.quant, None);
}

// SPDX-License-Identifier: Apache-2.0
//! Doubles for the three things outside the machine: a brain, a knowledge base, a user.
//!
//! Test-only. The brain here goes through F07's validator like any other, so what it hands the
//! machine is what a real adapter would hand it — including, on purpose, an action validated
//! against a schema wider than the call's.

use std::collections::VecDeque;
use std::sync::Mutex;

use fire_brain::{
    ActionSchema, Brain, BrainCall, BrainError, BrainFuture, BrainInfo, BrainOutput, ContextBlocks,
    Enumerations, KnowledgeError, PromptTemplate, SentRecord, Snippet, Usage, Validator,
};
use fire_types::kb::{Backend, Slot};
use fire_types::{DiskPlan, KbRef, RankRequest, Ranking, RunState};
use serde_json::{Value, json};

use crate::context::PLAN_PLACEHOLDERS;
use crate::ports::{
    EngineSteps, Knowledge, PinFacts, Planner, PreparedQuestion, PreparedReason, User,
};
use crate::question::{Card, CardOption, Reply};

/// One thing a scripted brain does when it is asked.
pub(crate) enum Script {
    /// Answers this document, validated against the call's own schema.
    Answer(Value),
    /// Answers this document, validated against a schema that also offers the smuggled
    /// candidates — which is what a careless or hostile adapter would do.
    Smuggle(Value),
    /// Does not answer.
    Fail(BrainError),
}

/// A brain that says what it was told to say, in order.
pub(crate) struct ScriptedBrain {
    script: Mutex<VecDeque<Script>>,
    calls: Mutex<Vec<ContextBlocks>>,
    smuggled: Vec<String>,
}

impl ScriptedBrain {
    /// A brain that is a model, with this script.
    pub(crate) fn model(script: impl IntoIterator<Item = Script>) -> Self {
        Self {
            script: Mutex::new(script.into_iter().collect()),
            calls: Mutex::new(Vec::new()),
            smuggled: Vec::new(),
        }
    }

    /// The same brain, validating its smuggled answers against these extra candidates.
    pub(crate) fn smuggling<const N: usize>(mut self, candidates: [&str; N]) -> Self {
        self.smuggled = candidates.iter().map(|it| (*it).to_owned()).collect();
        self
    }

    /// The context of every call it was asked, in order.
    pub(crate) fn calls(&self) -> Vec<ContextBlocks> {
        self.calls.lock().unwrap().clone()
    }

    /// The call's schema with the smuggled candidates added to every slot.
    fn widened(&self, schema: &ActionSchema) -> ActionSchema {
        let offered = schema.enumerations();
        let mut wide = Enumerations::new().with_reasons(offered.reasons().to_vec());
        for slot in offered.slots() {
            let id = offered.slot(slot).unwrap();
            let mut candidates = offered.candidates_of(&id).to_vec();
            candidates.extend(self.smuggled.iter().cloned());
            wide = wide.with_slot(slot, candidates);
        }
        ActionSchema::build(schema.state(), wide)
    }
}

impl Brain for ScriptedBrain {
    fn info(&self) -> BrainInfo {
        BrainInfo::local("brain.scripted", "scripted")
    }

    fn decide(&self, call: BrainCall) -> BrainFuture<'_> {
        self.calls.lock().unwrap().push(call.context.clone());
        let info = self.info();
        let sent = SentRecord::of(&info, &call.state_name(), &call.prompt.id, &call.context);
        let result = match self.script.lock().unwrap().pop_front() {
            None => Err(BrainError::unavailable("the script ran out")),
            Some(Script::Fail(error)) => Err(error),
            Some(Script::Answer(answer)) => Validator::new(&call.schema)
                .validate(&answer)
                .map_err(BrainError::Invalid),
            Some(Script::Smuggle(answer)) => Validator::new(&self.widened(&call.schema))
                .validate(&answer)
                .map_err(BrainError::Invalid),
        };
        Box::pin(std::future::ready(result.map(|action| BrainOutput {
            why: action.why().map(str::to_owned),
            action,
            usage: Usage::estimated(0, 0),
            sent,
        })))
    }
}

/// A knowledge base with one template, one question and one reason.
pub(crate) struct FixedKnowledge {
    pub(crate) template: Option<PromptTemplate>,
    pub(crate) snippets: Vec<Snippet>,
    pub(crate) steps: EngineSteps,
    pub(crate) release: u64,
    /// The residency rule that holds, as a release's policy would give it (D-F09-95).
    pub(crate) residency: Option<crate::residency::HeldRule>,
    /// The file found on this machine every pin is said to be (spec F05, D-F05-46). `None`:
    /// every pin is downloaded.
    pub(crate) found: Option<fire_types::FoundSource>,
}

impl FixedKnowledge {
    pub(crate) fn new() -> Self {
        Self {
            template: Some(PromptTemplate {
                id: "prompt.plan".to_owned(),
                state: "PLAN".to_owned(),
                placeholders: PLAN_PLACEHOLDERS
                    .iter()
                    .map(|(name, _)| (*name).to_owned())
                    .collect(),
                max_tokens: Some(3000),
                body: "Choose for {{slot}} at {{intent}}. {{machine_summary}} {{candidates}} \
                       {{kb_snippets}} {{notes}} {{validator_message}}"
                    .to_owned(),
            }),
            snippets: Vec::new(),
            steps: EngineSteps::default(),
            release: 7,
            residency: None,
            found: None,
        }
    }
}

impl Knowledge for FixedKnowledge {
    fn release(&self) -> u64 {
        self.release
    }

    fn prompt(&self, _state: RunState) -> Result<PromptTemplate, KnowledgeError> {
        self.template
            .clone()
            .ok_or_else(|| KnowledgeError::Missing {
                what: "a prompt template".to_owned(),
            })
    }

    fn briefing(&self, _slot: &str) -> Vec<Snippet> {
        self.snippets.clone()
    }

    fn search(&self, _query: &str, k: u8) -> Vec<Snippet> {
        let mut found = self.snippets.clone();
        found.truncate(usize::from(k));
        found
    }

    fn questions(&self) -> Vec<PreparedQuestion> {
        vec![PreparedQuestion {
            id: "question.example".to_owned(),
            text: "Which?".to_owned(),
            options: vec![
                CardOption {
                    id: "yes".to_owned(),
                    label: "Yes".to_owned(),
                },
                CardOption {
                    id: "no".to_owned(),
                    label: "No".to_owned(),
                },
            ],
        }]
    }

    fn reasons(&self) -> Vec<PreparedReason> {
        vec![PreparedReason {
            id: "reason.example".to_owned(),
            text: "Nothing fits.".to_owned(),
        }]
    }

    fn residency_rule(&self) -> Option<crate::residency::HeldRule> {
        self.residency.clone()
    }

    fn usable_engines(&self, _slot: Slot) -> Vec<KbRef> {
        vec![KbRef::from("engine.example")]
    }

    fn backend(&self, _engine: &KbRef) -> Option<Backend> {
        None
    }

    fn steps(&self, _serving: &crate::ports::Serving) -> EngineSteps {
        self.steps.clone()
    }

    fn pin(&self, artifact: &KbRef) -> Option<PinFacts> {
        Some(PinFacts {
            bytes: 80,
            licence: "Apache-2.0".to_owned(),
            hosts: vec!["example.org".to_owned()],
            requires_acceptance: Some(false),
            gated: Some(false),
            download: self.found.clone().map(|found| fire_types::DownloadFacts {
                artifact: artifact.clone(),
                bytes: 80,
                flags: Vec::new(),
                requires_acceptance: Some(false),
                gated: Some(false),
                restricted: None,
                notes: Vec::new(),
                found: Some(found),
            }),
        })
    }
}

/// The budget of main memory in every ranking built here. A number for arithmetic, and no
/// statement about any machine.
pub(crate) const BUDGET: u64 = 1000;
/// The headroom kept free of it.
pub(crate) const HEADROOM: u64 = 100;

/// One candidate in the estimator's own shape. `name` gives the model `model.<name>` and the
/// file `<name>.file`, on `engine.example`.
fn candidate(slot: &str, name: &str, weights: u64) -> Value {
    json!({
        "slot": slot,
        "engine": "engine.example",
        "model": format!("model.{name}"),
        "family": "family.example",
        "artifact": format!("{name}.file"),
        "format": "gguf",
        "quant": "Q4",
        "bpw": 4.5,
        "size_class": "small",
        "trust": "vendor",
        "weights_bytes": weights,
    })
}

fn memory(planned: u64) -> Value {
    json!({
        "placement": "full",
        "context": 32_768,
        "context_native": 131_072,
        "layers": 32,
        "layers_on_best_device": 32,
        "devices": [{
            "device": "ram",
            "pool": "ram",
            "budget_bytes": BUDGET,
            "headroom_bytes": HEADROOM,
            "weights_bytes": planned,
            "kv_bytes": 0,
            "state_bytes": 0,
            "planned_bytes": planned,
            "spare_bytes": (BUDGET - HEADROOM).saturating_sub(planned),
        }],
        "total_bytes": planned,
        "notes": [],
    })
}

/// A ranking for `slot` whose ranked candidates are `(name, weights_bytes, planned_bytes)`, best
/// first, and whose filtered candidates did not fit. Built as a document and read through the
/// shared types, so a field they do not have fails here.
pub(crate) fn ranking_for(slot: &str, ranked: &[(&str, u64, u64)], filtered: &[&str]) -> Ranking {
    let ranked: Vec<Value> = ranked
        .iter()
        .zip(1_u32..)
        .map(|((name, weights, planned), rank)| {
            json!({
                "rank": rank,
                "candidate": candidate(slot, name, *weights),
                "memory": memory(*planned),
                "speed": {
                    "level": "prior",
                    "tg_tps": { "low": 3.0, "mid": 4.5, "high": 6.0 },
                    "depth": 0,
                    "basis": [],
                },
                "utility": { "complete": false },
                "suggested_for_intent": false,
                "why": "It fits.",
                "notes": [],
            })
        })
        .collect();
    let filtered: Vec<Value> = filtered
        .iter()
        .map(|name| {
            json!({
                "candidate": candidate(slot, name, 5000),
                "reasons": [{
                    "code": "DOES_NOT_FIT",
                    "detail": "It does not fit at the working context in any placement.",
                }],
                "memory": memory(5000),
            })
        })
        .collect();
    serde_json::from_value(json!({
        "intent": "balanced",
        "slot": slot,
        "ranked": ranked,
        "filtered": filtered,
        "problems": [],
    }))
    .unwrap()
}

/// A text ranking with these ranked and filtered names, each ranked one small enough to fit.
pub(crate) fn ranking(ranked: &[&str], filtered: &[&str]) -> Ranking {
    let sized: Vec<(&str, u64, u64)> = ranked.iter().map(|name| (*name, 80, 200)).collect();
    ranking_for("text", &sized, filtered)
}

/// A text ranking with these ranked candidates and their sizes.
pub(crate) fn ranking_with(ranked: &[(&str, u64, u64)], filtered: &[&str]) -> Ranking {
    ranking_for("text", ranked, filtered)
}

/// A ranking for another slot.
pub(crate) fn ranking_in(slot: &str, ranked: &[(&str, u64, u64)]) -> Ranking {
    ranking_for(slot, ranked, &[])
}

/// A planner that answers with the rankings it was given and a disk with this much room.
pub(crate) struct FixedPlanner {
    pub(crate) rankings: Vec<Ranking>,
    /// Free bytes on the volume that holds the models; `None` when it did not report them.
    free: Option<u64>,
    /// Every request it was asked, in order: what each slot's ranking was told the others hold.
    pub(crate) asked: std::sync::Mutex<Vec<RankRequest>>,
    /// The files planned as adopted by a link: nothing downloaded, no room taken (D-F05-46).
    pub(crate) linked: Vec<KbRef>,
}

impl FixedPlanner {
    /// More room than any test file needs.
    pub(crate) fn roomy() -> Self {
        Self::with_free_bytes(1_000_000)
    }

    pub(crate) fn with_free_bytes(free: u64) -> Self {
        Self {
            rankings: Vec::new(),
            free: Some(free),
            asked: std::sync::Mutex::default(),
            linked: Vec::new(),
        }
    }

    pub(crate) fn with_unknown_free_space() -> Self {
        Self {
            rankings: Vec::new(),
            free: None,
            asked: std::sync::Mutex::default(),
            linked: Vec::new(),
        }
    }

    /// The same planner, answering with this ranking for its slot.
    pub(crate) fn ranking(mut self, ranking: Ranking) -> Self {
        self.rankings.push(ranking);
        self
    }
}

impl Planner for FixedPlanner {
    fn rank(&self, request: &RankRequest) -> Ranking {
        if let Ok(mut asked) = self.asked.lock() {
            asked.push(request.clone());
        }
        let mut found = self
            .rankings
            .iter()
            .find(|ranking| ranking.slot == request.slot)
            .cloned()
            .unwrap_or_else(|| ranking_for(request.slot.as_str(), &[], &[]));
        found.intent = request.intent;
        found
    }

    fn disk(&self, artifact: &KbRef) -> Option<DiskPlan> {
        // The size is the one a ranking carries for the file. A test that checks a board it
        // built by hand has no ranking here, so the board's own candidates are sized by name.
        let bytes = self
            .rankings
            .iter()
            .flat_map(|ranking| ranking.ranked.iter())
            .find(|ranked| &ranked.candidate.artifact == artifact)
            .and_then(|ranked| ranked.candidate.weights_bytes)
            .unwrap_or(if artifact.as_str().starts_with("large") {
                500
            } else {
                80
            });
        let bytes = if self.linked.contains(artifact) {
            0
        } else {
            bytes
        };
        let mut plan = json!({
            "artifact": artifact,
            "download_bytes": bytes,
            "disk_bytes": bytes,
            "target": "storage:/",
            "volumes": [{ "id": "storage:/", "mount": "/", "holds": ["model_store"] }],
            "problems": [],
        });
        match self.free {
            Some(free) => {
                plan["fits"] = json!(bytes <= free);
                plan["volumes"][0]["free_bytes"] = json!(free);
                plan["volumes"][0]["fits"] = json!(bytes <= free);
                if bytes > free {
                    plan["problems"] = json!([{
                        "code": "DOES_NOT_FIT",
                        "detail": "The file is larger than the free space where the models are kept.",
                    }]);
                }
            }
            None => {
                plan["problems"] = json!([{
                    "code": "FREE_SPACE_UNKNOWN",
                    "detail": "The volume did not report its free space.",
                }]);
            }
        }
        Some(serde_json::from_value(plan).unwrap())
    }
}

/// A user who gives these answers, in order, and then is gone.
pub(crate) struct ScriptedUser {
    answers: VecDeque<String>,
    pub(crate) asked: Vec<Card>,
}

impl ScriptedUser {
    pub(crate) fn answering<const N: usize>(answers: [&str; N]) -> Self {
        Self {
            answers: answers.iter().map(|it| (*it).to_owned()).collect(),
            asked: Vec::new(),
        }
    }
}

impl User for ScriptedUser {
    fn answer(&mut self, card: &Card) -> Reply {
        self.asked.push(card.clone());
        self.answers.pop_front().map_or(Reply::NoOne, Reply::Option)
    }
}

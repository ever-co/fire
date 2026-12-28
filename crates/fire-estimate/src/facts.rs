// SPDX-License-Identifier: Apache-2.0
//! The candidate as facts (spec F06, §5).
//!
//! A knowledge-base predicate reads facts through one trait, whatever they are about. So a
//! candidate becomes a small document under the `plan` root, and a prior's `when` or a known
//! issue's condition can ask about the engine, the format or the size class exactly as it asks
//! about the machine.

use fire_kb::{Facts, JsonFacts};
use fire_types::kb::FactPath;
use fire_types::{Candidate, PlacementKind, RankRequest};
use serde_json::{Map, Value};

/// What is known about a candidate at the moment a predicate is evaluated.
#[derive(Debug, Clone, Copy)]
pub struct CandidateView<'a> {
    /// The candidate.
    pub candidate: &'a Candidate,
    /// The request it is being judged for.
    pub request: &'a RankRequest,
    /// Whether its model is a mixture of experts.
    pub moe: bool,
    /// How it is placed, once the memory planner has found a placement.
    pub placement: Option<PlacementKind>,
}

/// The candidate under the `plan` root: `plan.intent`, `plan.slot`, `plan.engine`,
/// `plan.backend`, `plan.model`, `plan.family`, `plan.format`, `plan.quant`, `plan.bpw`,
/// `plan.size_class`, `plan.moe` and `plan.placement`.
///
/// A value the candidate does not have is left out, so a term that reads it is unknown and its
/// predicate does not hold: nothing applies because something was missing.
pub fn candidate_facts(view: &CandidateView<'_>) -> JsonFacts {
    let candidate = view.candidate;
    let mut plan = Map::new();
    let mut put = |name: &str, value: Value| {
        plan.insert(name.to_owned(), value);
    };
    put("intent", Value::from(view.request.intent.as_str()));
    put("slot", Value::from(candidate.slot.as_str()));
    put("engine", Value::from(candidate.engine.as_str()));
    put("model", Value::from(candidate.model.as_str()));
    put("family", Value::from(candidate.family.as_str()));
    put("format", Value::from(candidate.format.as_str()));
    put("size_class", Value::from(candidate.size_class.as_str()));
    put("moe", Value::from(view.moe));
    if let Some(backend) = candidate.backend {
        put("backend", Value::from(backend.as_str()));
    }
    if let Some(quant) = &candidate.quant {
        put("quant", Value::from(quant.as_str()));
    }
    if let Some(bpw) = candidate.bpw {
        put("bpw", Value::from(bpw));
    }
    if let Some(placement) = view.placement
        && let Ok(name) = serde_json::to_value(placement)
    {
        put("placement", name);
    }

    let mut document = Map::new();
    document.insert("plan".to_owned(), Value::Object(plan));
    JsonFacts::new(Value::Object(document))
}

/// One fact as a number, when the source carries it as one.
pub fn number(facts: &dyn Facts, path: &FactPath) -> Option<f64> {
    facts.fact(path)?.number()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_kb::FactValue;
    use fire_types::kb::{ArtifactTrust, Backend, KbModelFormat, SizeClass, Slot};
    use fire_types::{Intent, KbRef};

    fn candidate() -> Candidate {
        Candidate {
            slot: Slot::Text,
            engine: KbRef::from("engine.example"),
            backend: Some(Backend::Vulkan),
            model: KbRef::from("model.example-9b"),
            family: KbRef::from("family.example"),
            artifact: KbRef::from("example-9b.file"),
            format: KbModelFormat::Gguf,
            quant: Some("LABEL_A".to_owned()),
            bpw: None,
            size_class: SizeClass::Small,
            trust: ArtifactTrust::Vendor,
            weights_bytes: Some(1),
        }
    }

    fn path(text: &str) -> FactPath {
        text.parse().unwrap()
    }

    #[test]
    fn every_name_of_the_spec_is_answered_and_a_missing_value_is_absent() {
        let request = RankRequest::new(Intent::Smarter, Slot::Text);
        let candidate = candidate();
        let facts = candidate_facts(&CandidateView {
            candidate: &candidate,
            request: &request,
            moe: true,
            placement: Some(PlacementKind::PartialOffload),
        });
        let text = |name: &str| {
            facts
                .fact(&path(name))
                .and_then(|value| value.text().map(str::to_owned))
        };
        assert_eq!(text("plan.intent").as_deref(), Some("smarter"));
        assert_eq!(text("plan.slot").as_deref(), Some("text"));
        assert_eq!(text("plan.engine").as_deref(), Some("engine.example"));
        assert_eq!(text("plan.backend").as_deref(), Some("vulkan"));
        assert_eq!(text("plan.model").as_deref(), Some("model.example-9b"));
        assert_eq!(text("plan.family").as_deref(), Some("family.example"));
        assert_eq!(text("plan.format").as_deref(), Some("gguf"));
        assert_eq!(text("plan.quant").as_deref(), Some("LABEL_A"));
        assert_eq!(text("plan.size_class").as_deref(), Some("small"));
        assert_eq!(text("plan.placement").as_deref(), Some("partial_offload"));
        assert_eq!(facts.fact(&path("plan.moe")), Some(FactValue::Bool(true)));
        assert_eq!(facts.fact(&path("plan.bpw")), None, "the file states none");
    }

    #[test]
    fn what_is_not_known_yet_is_not_answered() {
        let request = RankRequest::new(Intent::Balanced, Slot::Text);
        let mut candidate = candidate();
        candidate.backend = None;
        let facts = candidate_facts(&CandidateView {
            candidate: &candidate,
            request: &request,
            moe: false,
            placement: None,
        });
        assert_eq!(facts.fact(&path("plan.placement")), None);
        assert_eq!(facts.fact(&path("plan.backend")), None);
        assert_eq!(number(&facts, &path("plan.bpw")), None);
    }
}

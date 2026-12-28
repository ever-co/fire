// SPDX-License-Identifier: Apache-2.0
//! The brain with no model (spec F07, D-F07-3).
//!
//! It needs no knowledge base, no network, no file and no state root, and it is the reason the
//! product can promise that no path requires a cloud service. Every decision takes the
//! deterministic default the caller already computed: the first of the ranked candidates, the
//! recipe's own default parameter, the first declared alternative, and "stop" for a tuning search.
//! A brain may only do as well as or better than this.
//!
//! Its answer is built as JSON and handed to the **same validator** every other kind goes
//! through. That is not ceremony: it is the test that the default Fire falls back to is itself
//! inside the rules.

use fire_types::RunState;
use serde_json::{Value, json};

use crate::brain::{Brain, BrainCall, BrainFuture, BrainInfo, BrainOutput, ready};
use crate::context::tokens;
use crate::error::BrainError;
use crate::record::SentRecord;
use crate::schema::{ActionSchema, ParamDomain};
use crate::usage::Usage;
use crate::validate::Validator;

/// No model at all.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoBrain;

impl NoBrain {
    /// The brain that takes the deterministic default every time.
    pub const fn new() -> Self {
        Self
    }

    /// The default answer for one call, as JSON, before validation.
    ///
    /// `None` when the caller offered nothing to take a default from: there is no answer to give,
    /// and inventing one would be exactly the thing this crate exists to prevent.
    pub fn default_answer(schema: &ActionSchema) -> Option<Value> {
        let enumerations = schema.enumerations();
        match schema.state() {
            RunState::Plan => {
                for slot in enumerations.slots() {
                    let slot = enumerations.slot(slot)?;
                    if let Some(best) = enumerations.candidates_of(&slot).first() {
                        return Some(json!({
                            "action": "propose_slot",
                            "slot": slot.as_str(),
                            "candidate": best,
                            "why": "the highest-ranked candidate, chosen without a model",
                        }));
                    }
                }
                // Nothing fits, and the knowledge base has a sentence for that.
                enumerations.reasons().first().map(|reason| {
                    json!({
                        "action": "none_fits",
                        "reason": reason,
                        "why": "no candidate was offered for this slot",
                    })
                })
            }
            RunState::Execute => {
                for step in enumerations.steps() {
                    let step = enumerations.step(step)?;
                    if let Some(param) = enumerations.params_of(&step).first() {
                        let param = enumerations.param(&step, param)?;
                        let value = match enumerations.param_domain(&step, &param)? {
                            ParamDomain::Values(values) => json!(values.first()?),
                            ParamDomain::Int { min, .. } => json!(min),
                        };
                        return Some(json!({
                            "action": "set_param",
                            "step": step.as_str(),
                            "param": param.as_str(),
                            "value": value,
                        }));
                    }
                    if let Some(alternative) = enumerations.alternatives_of(&step).first() {
                        return Some(json!({
                            "action": "choose_alternative",
                            "step": step.as_str(),
                            "alt": alternative,
                        }));
                    }
                }
                None
            }
            RunState::Tune => {
                // Without a model there is no search: the knowledge base's default configuration
                // stands, and the run moves on.
                let service = enumerations.services().first()?;
                let service = enumerations.service(service)?;
                Some(json!({
                    "action": "pick_config",
                    "service": service.as_str(),
                    "config": "stop",
                }))
            }
            _ => None,
        }
    }
}

impl Brain for NoBrain {
    fn info(&self) -> BrainInfo {
        BrainInfo::none()
    }

    fn decide(&self, call: BrainCall) -> BrainFuture<'_> {
        let info = self.info();
        let sent = SentRecord::of(&info, &call.state_name(), &call.prompt.id, &call.context);
        let Some(answer) = Self::default_answer(&call.schema) else {
            return ready(Err(BrainError::unavailable(
                "this call offered no default to take, and there is no model to ask",
            )));
        };
        // The same validator every other kind goes through. The default is not above the rules.
        let result = Validator::new(&call.schema)
            .validate(&answer)
            .map_err(BrainError::Invalid)
            .map(|action| {
                let why = action.why().map(str::to_owned);
                let prompt_tokens = u64::try_from(call.context.tokens()).unwrap_or(u64::MAX);
                let completion_tokens =
                    u64::try_from(tokens(&answer.to_string())).unwrap_or(u64::MAX);
                BrainOutput {
                    action,
                    why,
                    // Nothing was spent: no model ran. The counts describe the call's shape so a
                    // run with no brain still has a ledger of the same form.
                    usage: Usage::estimated(prompt_tokens, completion_tokens),
                    sent,
                }
            });
        ready(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::action::{Action, ActionName, Alternative, ConfigChoice, ParamValue};
    use crate::block_on;
    use crate::context::{BlockName, ContextBlocks, PromptRef};
    use crate::schema::Enumerations;

    fn call(state: RunState, enumerations: Enumerations) -> BrainCall {
        BrainCall::new(
            state,
            PromptRef::new("prompt.test"),
            ActionSchema::build(state, enumerations),
        )
        .with_context(ContextBlocks::new().with(BlockName::Goal, "run", "choose"))
    }

    #[test]
    fn it_takes_the_best_candidate_in_planning() {
        let output = block_on(NoBrain::new().decide(call(
            RunState::Plan,
            Enumerations::new().with_slot("text", ["best", "second"]),
        )))
        .unwrap();
        let Action::ProposeSlot {
            slot, candidate, ..
        } = output.action
        else {
            panic!("wrong action");
        };
        assert_eq!(slot.as_str(), "text");
        assert_eq!(candidate.as_str(), "best");
        assert!(!output.sent.leaves_machine);
        assert_eq!(output.usage.cost_micros, None);
    }

    #[test]
    fn it_abstains_with_the_knowledge_bases_reason_when_nothing_was_offered() {
        let output = block_on(
            NoBrain::new().decide(call(
                RunState::Plan,
                Enumerations::new()
                    .with_slot("text", Vec::<String>::new())
                    .with_reasons(["reason.no-model-fits"]),
            )),
        )
        .unwrap();
        assert_eq!(output.action.name(), ActionName::NoneFits);
    }

    #[test]
    fn it_takes_the_recipes_own_default_parameter() {
        let output = block_on(NoBrain::new().decide(call(
            RunState::Execute,
            Enumerations::new().with_param(
                "step.1",
                "backend",
                ParamDomain::values(["backend.cpu", "backend.gpu"]),
            ),
        )))
        .unwrap();
        let Action::SetParam { value, .. } = output.action else {
            panic!("wrong action");
        };
        let ParamValue::Choice(chosen) = value else {
            panic!("wrong value");
        };
        assert_eq!(chosen.as_str(), "backend.cpu");
    }

    #[test]
    fn it_takes_the_lowest_of_an_integer_parameter() {
        let output = block_on(NoBrain::new().decide(call(
            RunState::Execute,
            Enumerations::new().with_param(
                "step.1",
                "threads",
                ParamDomain::Int { min: 2, max: 9 },
            ),
        )))
        .unwrap();
        let Action::SetParam { value, .. } = output.action else {
            panic!("wrong action");
        };
        assert_eq!(value, ParamValue::Int(2));
    }

    #[test]
    fn it_takes_the_first_declared_alternative_after_a_failure() {
        let output = block_on(NoBrain::new().decide(call(
            RunState::Execute,
            Enumerations::new().with_alternatives("step.1", ["alt.cpu", "alt.smaller"]),
        )))
        .unwrap();
        let Action::ChooseAlternative { alt, .. } = output.action else {
            panic!("wrong action");
        };
        let Alternative::Declared(chosen) = alt else {
            panic!("wrong alternative");
        };
        assert_eq!(chosen.as_str(), "alt.cpu");
    }

    #[test]
    fn it_does_not_tune() {
        let output = block_on(NoBrain::new().decide(call(
            RunState::Tune,
            Enumerations::new().with_service("svc.one", ["grid.a", "grid.b"]),
        )))
        .unwrap();
        let Action::PickConfig { config, .. } = output.action else {
            panic!("wrong action");
        };
        assert_eq!(config, ConfigChoice::Stop);
    }

    #[test]
    fn a_call_with_nothing_to_choose_from_is_unavailable_rather_than_invented() {
        let error = block_on(NoBrain::new().decide(call(RunState::Plan, Enumerations::new())))
            .expect_err("there is no default to take");
        assert_eq!(error.code(), "brain_unavailable");
    }

    #[test]
    fn it_needs_no_knowledge_base_no_network_and_no_state_root() {
        // The whole test is the construction below: nothing is passed to it.
        let brain = NoBrain::new();
        let info = brain.info();
        assert_eq!(info.kind.as_str(), "none");
        assert!(!info.data_leaves_machine);
        assert!(!info.kind.needs_network());
        assert!(!info.kind.needs_account());
        assert!(
            block_on(brain.decide(call(
                RunState::Plan,
                Enumerations::new().with_slot("text", ["only"]),
            )))
            .is_ok()
        );
    }
}

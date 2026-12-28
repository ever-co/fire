// SPDX-License-Identifier: Apache-2.0
//! What one planning call carries, inside its budget (spec F09, D-F09-9).
//!
//! The call is F07's blocks, built here from what the machine holds for one slot. Two rules of
//! this module are worth stating before the code:
//!
//! - **The data travels in blocks, and the template points at them.** The knowledge base's
//!   template has a placeholder where the candidates, the excerpts and the notes belong. F07 sends
//!   those as delimited, labelled, capped blocks, so that nothing inside them can pass for an
//!   instruction. So a data placeholder is filled with the *name of the block that carries it*,
//!   written as the block's own delimiter spells it, and the content is sent once, in the block.
//!   Filling it with the content as well would send everything twice and send one copy outside
//!   its delimiters.
//! - **The identifiers are the last thing to give way.** A call that is over budget loses
//!   excerpts, then notes, then the candidates' detail lines, then the list of prepared
//!   questions. It never loses an identifier: one that is in the schema and missing from the
//!   text would be a choice the brain cannot see.

use std::fmt::Write as _;

use fire_brain::context::{CALL_TOKENS, NOTES_MAX, SNIPPETS_MAX, tokens};
use fire_brain::{ActionSchema, BlockName, ContextBlocks, Enumerations, PromptTemplate, Snippet};
use fire_types::{Intent, RunState};

use crate::offer::Offered;
use crate::ports::{PreparedQuestion, PreparedReason};

/// What a placeholder of the planning template is filled with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    /// The intent's own name.
    Intent,
    /// The slot's own name.
    Slot,
    /// The name of the block that carries the data.
    Block(BlockName),
}

/// Every placeholder this crate knows how to fill for a planning call.
///
/// The names are the knowledge base's. A template that declares one that is not here gets it
/// left empty — and a test over the compiled release fails, so the gap is found when the
/// knowledge base changes and not when a brain answers oddly.
pub const PLAN_PLACEHOLDERS: [(&str, Fill); 7] = [
    ("intent", Fill::Intent),
    ("slot", Fill::Slot),
    ("machine_summary", Fill::Block(BlockName::Machine)),
    ("candidates", Fill::Block(BlockName::Candidates)),
    ("kb_snippets", Fill::Block(BlockName::Snippets)),
    ("notes", Fill::Block(BlockName::Notes)),
    ("validator_message", Fill::Block(BlockName::LastResult)),
];

/// What the `BRAIN_CHECK` call carries (spec F07, D-F07-26): the release's `PLAN` template as
/// its system prompt, filled as a planning call's is — the intent, the slot, and the names of the
/// blocks the call carries — then the goal sentence and the candidates, best first. Without a
/// template it is the goal sentence alone, as it was: a check never fails for want of
/// knowledge.
pub fn check_context(
    template: Option<&PromptTemplate>,
    intent: Intent,
    slot: &str,
    goal: (&str, &str),
    candidates: &[&str],
) -> ContextBlocks {
    let (source, sentence) = goal;
    let Some(template) = template else {
        return ContextBlocks::new().with(BlockName::Goal, source, sentence);
    };
    let values: Vec<(&str, String)> = PLAN_PLACEHOLDERS
        .iter()
        .map(|(name, fill)| {
            let value = match fill {
                Fill::Intent => intent.as_str().to_owned(),
                Fill::Slot => slot.to_owned(),
                Fill::Block(BlockName::Candidates) => block_reference(BlockName::Candidates),
                // Nothing else is sent with a check, so nothing else is pointed at.
                Fill::Block(_) => String::new(),
            };
            (*name, value)
        })
        .collect();
    let values: Vec<(&str, &str)> = values
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();
    let listed = candidates
        .iter()
        .zip(1..)
        .fold(String::new(), |mut text, (candidate, n)| {
            let _ = writeln!(text, "{n}. {candidate}");
            text
        });
    ContextBlocks::new()
        .with(
            BlockName::Prompt,
            template.id.clone(),
            &template.fill(&values),
        )
        .with(BlockName::Goal, source, sentence)
        .with(BlockName::Candidates, source, &listed)
}

/// What a placeholder is filled with, when this crate knows it.
pub fn fill_of(placeholder: &str) -> Option<Fill> {
    PLAN_PLACEHOLDERS
        .iter()
        .find(|(name, _)| *name == placeholder)
        .map(|(_, fill)| *fill)
}

/// How a template refers to a block: the name the block's own delimiter carries.
pub fn block_reference(name: BlockName) -> String {
    format!("fire:{}", name.as_str())
}

/// Everything one planning call is built from.
#[derive(Debug, Clone, Copy)]
pub struct CallParts<'a> {
    /// The knowledge base's template for `PLAN`.
    pub template: &'a PromptTemplate,
    /// The machine summary: class, tags, usable memory. No identity.
    pub machine: &'a str,
    /// The intent the run serves.
    pub intent: Intent,
    /// The slot being decided.
    pub slot: &'a str,
    /// The candidates this call offers, best first.
    pub offered: &'a [Offered],
    /// The prepared questions the brain may ask.
    pub questions: &'a [PreparedQuestion],
    /// The prepared reasons the brain may abstain with.
    pub reasons: &'a [PreparedReason],
    /// Excerpts of the knowledge base, most relevant first.
    pub snippets: &'a [Snippet],
    /// The brain's notes, oldest first.
    pub notes: &'a [String],
    /// What the previous attempt or the user's answer left for this call.
    pub last_result: Option<&'a str>,
}

/// What was taken out of a call to make it fit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Cut {
    /// Excerpts left out, from the last.
    pub snippets: usize,
    /// Notes left out, from the oldest.
    pub notes: usize,
    /// Candidates whose detail line was left out, from the last-ranked up.
    pub detail_lines: usize,
    /// Whether the list of prepared questions was left out.
    pub questions: bool,
}

impl Cut {
    /// Whether anything was taken out.
    pub const fn any(&self) -> bool {
        self.snippets > 0 || self.notes > 0 || self.detail_lines > 0 || self.questions
    }
}

/// One planning call, ready to send.
#[derive(Debug, Clone)]
pub struct BuiltCall {
    /// The actions and identifiers the call offers.
    pub schema: ActionSchema,
    /// The blocks, in the order they are sent.
    pub context: ContextBlocks,
    /// About how many tokens the call is, the schema included.
    pub tokens: usize,
    /// The budget it was held to.
    pub budget: usize,
    /// What was taken out to hold it there.
    pub cut: Cut,
}

/// The budget of a call with this template: its own, and never more than F07 allows any call.
pub fn budget_of(template: &PromptTemplate) -> usize {
    template
        .max_tokens
        .map_or(CALL_TOKENS, |own| own.min(CALL_TOKENS))
}

/// Builds the call for one slot, cutting it until it fits.
///
/// `None` when the call is over budget with identifiers alone. It is then not sent: a call the
/// brain can only half read is worse than the default.
pub fn build(parts: &CallParts<'_>) -> Option<BuiltCall> {
    let budget = budget_of(parts.template);
    let mut kept = Kept {
        snippets: parts.snippets.len().min(SNIPPETS_MAX),
        notes: parts.notes.len().min(NOTES_MAX),
        detail_lines: parts.offered.len(),
        questions: !parts.questions.is_empty(),
    };
    let full = kept;
    loop {
        let (schema, context) = assemble(parts, kept);
        let size = context.tokens() + tokens(&schema.json().to_string());
        if size <= budget {
            return Some(BuiltCall {
                schema,
                context,
                tokens: size,
                budget,
                cut: Cut {
                    snippets: full.snippets - kept.snippets,
                    notes: full.notes - kept.notes,
                    detail_lines: full.detail_lines - kept.detail_lines,
                    questions: full.questions && !kept.questions,
                },
            });
        }
        if kept.snippets > 0 {
            kept.snippets -= 1;
        } else if kept.notes > 0 {
            kept.notes -= 1;
        } else if kept.detail_lines > 0 {
            kept.detail_lines -= 1;
        } else if kept.questions {
            kept.questions = false;
        } else {
            return None;
        }
    }
}

/// How much of each cuttable part a call keeps.
#[derive(Debug, Clone, Copy)]
struct Kept {
    snippets: usize,
    notes: usize,
    detail_lines: usize,
    questions: bool,
}

fn assemble(parts: &CallParts<'_>, kept: Kept) -> (ActionSchema, ContextBlocks) {
    let mut enumerations = Enumerations::new()
        .with_slot(parts.slot, parts.offered.iter().map(|it| it.id.clone()))
        .with_reasons(parts.reasons.iter().map(|it| it.id.clone()));
    for question in parts.questions {
        enumerations = enumerations.with_question(
            &question.id,
            question.options.iter().map(|option| option.id.clone()),
        );
    }
    let schema = ActionSchema::build(RunState::Plan, enumerations);

    let snippets = parts.snippets.get(..kept.snippets).unwrap_or_default();
    let notes = parts
        .notes
        .get(parts.notes.len().saturating_sub(kept.notes)..)
        .unwrap_or_default();

    let intent = parts.intent.as_str();
    let references: Vec<(&str, String)> = PLAN_PLACEHOLDERS
        .iter()
        .map(|(name, fill)| {
            let value = match fill {
                Fill::Intent => intent.to_owned(),
                Fill::Slot => parts.slot.to_owned(),
                Fill::Block(block) => {
                    let sent = match block {
                        BlockName::Snippets => !snippets.is_empty(),
                        BlockName::Notes => !notes.is_empty(),
                        BlockName::LastResult => parts.last_result.is_some(),
                        _ => true,
                    };
                    // A block that is not sent is not pointed at.
                    if sent {
                        block_reference(*block)
                    } else {
                        String::new()
                    }
                }
            };
            (*name, value)
        })
        .collect();
    let values: Vec<(&str, &str)> = references
        .iter()
        .map(|(name, value)| (*name, value.as_str()))
        .collect();

    let mut context = ContextBlocks::new().with(
        BlockName::Prompt,
        parts.template.id.clone(),
        &parts.template.fill(&values),
    );
    // Keep quotes and previous notes before the facts and the current ranking.
    if !snippets.is_empty() {
        context = context.with_snippets(snippets);
    }
    if !notes.is_empty() {
        context = context.with_notes(notes);
    }
    context = context
        .with(BlockName::Machine, "probe", parts.machine)
        .with(BlockName::Goal, "run", &goal(parts, kept.questions))
        .with(
            BlockName::Candidates,
            "ranking",
            &candidates(parts.offered, parts.intent, kept.detail_lines),
        );
    if let Some(result) = parts.last_result {
        context = context.with(BlockName::LastResult, "previous", result);
    }
    (schema, context)
}

/// The state, the slot and the intent, and the prepared questions by identifier.
fn goal(parts: &CallParts<'_>, with_questions: bool) -> String {
    let mut text = format!(
        "state: PLAN\nslot: {}\nintent: {}",
        parts.slot,
        parts.intent.as_str()
    );
    if with_questions {
        text.push_str("\nquestions:");
        for question in parts.questions {
            let options: Vec<&str> = question
                .options
                .iter()
                .map(|option| option.id.as_str())
                .collect();
            let _ = write!(text, "\n- {}: {}", question.id, options.join(" | "));
        }
    }
    text
}

/// The ranking already weighs speed against quality. Keep its recommendation beside the
/// identifier, even when the token budget leaves no room for performance figures.
fn candidates(offered: &[Offered], intent: Intent, detail_lines: usize) -> String {
    let mut text = String::new();
    for (at, candidate) in offered.iter().enumerate() {
        if at > 0 {
            text.push('\n');
        }
        let _ = write!(text, "{}. {}", at + 1, candidate.id);
        if at == 0 {
            let _ = write!(text, " | Fire's recommendation for {}", intent.as_str());
        } else {
            text.push_str(" | alternative");
        }
        if at < detail_lines && !candidate.line.is_empty() {
            let _ = write!(text, " | {}", candidate.line);
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::question::CardOption;

    fn template(max_tokens: Option<usize>) -> PromptTemplate {
        PromptTemplate {
            id: "prompt.plan".to_owned(),
            state: "PLAN".to_owned(),
            placeholders: PLAN_PLACEHOLDERS
                .iter()
                .map(|(name, _)| (*name).to_owned())
                .collect(),
            max_tokens,
            body: "For {{slot}} at {{intent}}.\nMachine: {{machine_summary}}\nCandidates: \
                   {{candidates}}\nExcerpts: {{kb_snippets}}\nNotes: {{notes}}\n\
                   {{validator_message}}"
                .to_owned(),
        }
    }

    fn snippet(text: &str) -> Snippet {
        Snippet {
            article_id: "guide.example".to_owned(),
            title: "A guide".to_owned(),
            heading: "Limits".to_owned(),
            anchor: "limits".to_owned(),
            text: text.to_owned(),
            tokens: tokens(text),
            kind: "guide".to_owned(),
        }
    }

    fn offered(count: usize, line: &str) -> Vec<Offered> {
        (1..=count)
            .map(|n| Offered::new(format!("cand.{n}"), line))
            .collect()
    }

    fn questions() -> Vec<PreparedQuestion> {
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

    fn reasons() -> Vec<PreparedReason> {
        vec![PreparedReason {
            id: "reason.example".to_owned(),
            text: "Nothing fits.".to_owned(),
        }]
    }

    #[test]
    fn the_template_points_at_the_blocks_and_the_data_is_sent_once() {
        let template = template(None);
        let offered = offered(2, "fits");
        let (questions, reasons) = (questions(), reasons());
        let snippets = [snippet("A sentence about memory.")];
        let notes = ["remember this".to_owned()];
        let built = build(&CallParts {
            template: &template,
            machine: "class: example.m",
            intent: Intent::Balanced,
            slot: "text",
            offered: &offered,
            questions: &questions,
            reasons: &reasons,
            snippets: &snippets,
            notes: &notes,
            last_result: None,
        })
        .unwrap();

        let prompt = &built.context.block(BlockName::Prompt).unwrap().text;
        assert!(prompt.contains("For text at balanced."));
        assert!(prompt.contains("Candidates: fire:candidates"));
        assert!(prompt.contains("Excerpts: fire:snippets"));
        assert!(prompt.contains("Notes: fire:notes"));
        assert!(
            !prompt.contains("fire:last_result"),
            "a block that is not sent is not pointed at"
        );
        assert!(!prompt.contains("cand.1"), "the data is not in the prompt");

        let rendered = built.context.render();
        assert_eq!(
            built
                .context
                .blocks()
                .iter()
                .map(|block| block.name)
                .collect::<Vec<_>>(),
            [
                BlockName::Prompt,
                BlockName::Snippets,
                BlockName::Notes,
                BlockName::Machine,
                BlockName::Goal,
                BlockName::Candidates,
            ]
        );
        assert_eq!(rendered.matches("A sentence about memory.").count(), 1);
        assert_eq!(
            rendered
                .matches("1. cand.1 | Fire's recommendation for balanced | fits")
                .count(),
            1
        );
        assert_eq!(
            rendered.matches("2. cand.2 | alternative | fits").count(),
            1
        );
        assert!(rendered.contains("<<<fire:candidates source=ranking>>>"));
        assert!(rendered.contains("- question.example: yes | no"));
        assert!(!built.cut.any());
        assert!(built.tokens <= built.budget);
    }

    #[test]
    fn the_recommendation_tracks_the_offered_order_without_details_or_excerpts() {
        let rows = [Offered::new("other", "slow"), Offered::new("first", "fast")];
        let list = candidates(&rows, Intent::Smartest, 0);
        assert_eq!(
            list,
            "1. other | Fire's recommendation for smartest\n2. first | alternative"
        );
        assert_eq!(candidates(&[], Intent::Smartest, 0), "");
    }

    #[test]
    fn the_schema_offers_exactly_what_the_call_was_given() {
        let template = template(None);
        let offered = offered(3, "");
        let (questions, reasons) = (questions(), reasons());
        let built = build(&CallParts {
            template: &template,
            machine: "",
            intent: Intent::Fastest,
            slot: "text",
            offered: &offered,
            questions: &questions,
            reasons: &reasons,
            snippets: &[],
            notes: &[],
            last_result: Some("refused: unknown_value"),
        })
        .unwrap();
        let enumerations = built.schema.enumerations();
        let slot = enumerations.slot("text").unwrap();
        assert_eq!(
            enumerations.candidates_of(&slot),
            ["cand.1", "cand.2", "cand.3"]
        );
        assert_eq!(enumerations.reasons(), ["reason.example"]);
        assert_eq!(enumerations.questions(), ["question.example"]);
        assert!(
            built
                .context
                .block(BlockName::Prompt)
                .unwrap()
                .text
                .contains("fire:last_result")
        );
        assert_eq!(
            built.context.block(BlockName::LastResult).unwrap().text,
            "refused: unknown_value"
        );
    }

    #[test]
    fn a_call_over_budget_loses_excerpts_then_notes_then_details_and_never_an_identifier() {
        // A budget small enough that the identifiers fit and little else does.
        let template = template(Some(260));
        let offered = offered(6, &"numbers ".repeat(12));
        let (questions, reasons) = (questions(), reasons());
        let long = "an excerpt ".repeat(40);
        let snippets = [snippet(&long), snippet(&long)];
        let notes: Vec<String> = (0..4)
            .map(|n| format!("note {n} {}", "x".repeat(60)))
            .collect();
        let built = build(&CallParts {
            template: &template,
            machine: "class: example.m",
            intent: Intent::Balanced,
            slot: "text",
            offered: &offered,
            questions: &questions,
            reasons: &reasons,
            snippets: &snippets,
            notes: &notes,
            last_result: None,
        })
        .unwrap();

        assert!(built.tokens <= built.budget, "never over the budget");
        assert_eq!(built.cut.snippets, 2, "excerpts go first");
        assert_eq!(built.cut.notes, 4, "then notes");
        assert!(built.cut.detail_lines > 0, "then detail lines");
        let listed = &built.context.block(BlockName::Candidates).unwrap().text;
        for candidate in &offered {
            assert!(
                listed.contains(&candidate.id),
                "{} was offered in the schema and must be in the text",
                candidate.id
            );
        }
    }

    #[test]
    fn a_call_that_cannot_fit_with_identifiers_alone_is_not_built() {
        let template = template(Some(20));
        let offered = offered(6, "");
        assert!(
            build(&CallParts {
                template: &template,
                machine: "",
                intent: Intent::Balanced,
                slot: "text",
                offered: &offered,
                questions: &[],
                reasons: &[],
                snippets: &[],
                notes: &[],
                last_result: None,
            })
            .is_none()
        );
    }

    #[test]
    fn a_templates_own_budget_never_exceeds_the_limit_for_any_call() {
        assert_eq!(budget_of(&template(None)), CALL_TOKENS);
        assert_eq!(budget_of(&template(Some(1200))), 1200);
        assert_eq!(budget_of(&template(Some(CALL_TOKENS * 4))), CALL_TOKENS);
    }

    #[test]
    fn the_newest_notes_are_the_ones_kept() {
        let template = template(None);
        let offered = offered(1, "");
        let notes: Vec<String> = (0..14).map(|n| format!("note {n}")).collect();
        let built = build(&CallParts {
            template: &template,
            machine: "",
            intent: Intent::Balanced,
            slot: "text",
            offered: &offered,
            questions: &[],
            reasons: &[],
            snippets: &[],
            notes: &notes,
            last_result: None,
        })
        .unwrap();
        let block = &built.context.block(BlockName::Notes).unwrap().text;
        assert!(block.contains("note 13"));
        assert!(!block.contains("note 3\n"), "the oldest are dropped");
        assert_eq!(block.lines().count(), NOTES_MAX);
    }

    #[test]
    fn every_placeholder_has_one_fill_and_an_unknown_one_has_none() {
        assert_eq!(fill_of("intent"), Some(Fill::Intent));
        assert_eq!(
            fill_of("kb_snippets"),
            Some(Fill::Block(BlockName::Snippets))
        );
        assert_eq!(fill_of("engine_summary"), None);
        assert_eq!(block_reference(BlockName::LastResult), "fire:last_result");
    }

    #[test]
    fn the_check_is_asked_with_the_planning_template_and_its_candidates() {
        // Spec F07, D-F07-26, A-F07-23.
        let template = template(None);
        let context = check_context(
            Some(&template),
            Intent::Balanced,
            "check",
            ("check", "A check: choose the first candidate."),
            &["check.first", "check.second"],
        );
        let prompt = &context.block(BlockName::Prompt).unwrap().text;
        assert!(prompt.contains("For check at balanced."), "{prompt}");
        assert!(prompt.contains("Candidates: fire:candidates"), "{prompt}");
        // Nothing else is sent, so nothing else is pointed at.
        assert!(prompt.contains("Excerpts: \n"), "{prompt}");
        assert!(prompt.contains("Machine: \n"), "{prompt}");
        assert_eq!(
            context.block(BlockName::Goal).unwrap().text,
            "A check: choose the first candidate."
        );
        let candidates = &context.block(BlockName::Candidates).unwrap().text;
        assert!(
            candidates.contains("1. check.first") && candidates.contains("2. check.second"),
            "{candidates}"
        );
        assert!(context.block(BlockName::Snippets).is_none());

        // Without a template, the goal sentence alone, as before.
        let bare = check_context(
            None,
            Intent::Balanced,
            "check",
            ("check", "A check: choose the first candidate."),
            &["check.first", "check.second"],
        );
        assert!(bare.block(BlockName::Prompt).is_none());
        assert!(bare.block(BlockName::Candidates).is_none());
        assert_eq!(
            bare.block(BlockName::Goal).unwrap().text,
            "A check: choose the first candidate."
        );
    }
}

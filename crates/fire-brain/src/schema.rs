// SPDX-License-Identifier: Apache-2.0
//! The enumerations a call offers, and the JSON Schema built from them (spec F07, D-F07-5).
//!
//! The caller (F09) fills [`Enumerations`] for one call from the signed knowledge base and the
//! machine probe. [`ActionSchema::build`] turns them into the schema a provider is asked to
//! enforce — and, much more importantly, into the only source of [`ValidId`]s, so the validator
//! cannot accept an identifier that was not offered.
//!
//! Order is kept: candidates arrive ranked, best first, and the brain with no model takes the
//! first one. A set that sorted itself would quietly change which default Fire falls back to.
//!
//! The schema stays inside the subset the local sidecar's converter supports: enumerations,
//! constants, required properties, array items and anchored patterns. It deliberately carries **no
//! numeric range**: that subset ignores ranges silently, so a range in the schema would look like a
//! guarantee and be none. Ranges are checked by [`Validator`](crate::validate::Validator), which
//! runs for every kind of brain.
//!
//! It comes in two forms (D-F07-25). [`ActionSchema::json`] is one flat object in which only
//! `action` is required, because a provider's strict mode may want an object at the root.
//! [`ActionSchema::branched`] is one branch per allowed action, each requiring exactly its own
//! fields, for a decoder that holds alternatives: with it, constrained decoding yields every
//! field the validator requires, where the flat form lets a model stop after `action`.

use std::collections::BTreeMap;

use fire_types::RunState;
use serde_json::{Map, Value, json};

use crate::action::{ABORT, ALL_ACTIONS, ASK_USER, ActionName, STOP, ValidId};

/// What a recipe parameter will accept.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamDomain {
    /// One of these values, in the order they were offered.
    Values(Vec<String>),
    /// An integer between these two, both ends included.
    Int {
        /// The lowest value allowed.
        min: i64,
        /// The highest value allowed.
        max: i64,
    },
}

impl ParamDomain {
    /// A value domain from a list.
    pub fn values<I, S>(values: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self::Values(ordered(values))
    }
}

/// Keeps the order things were offered in, and drops a repeat.
fn ordered<I, S>(values: I) -> Vec<String>
where
    I: IntoIterator<Item = S>,
    S: Into<String>,
{
    let mut out: Vec<String> = Vec::new();
    for value in values {
        let value = value.into();
        if !out.contains(&value) {
            out.push(value);
        }
    }
    out
}

fn push(set: &mut Vec<String>, value: &str) {
    if !set.iter().any(|held| held == value) {
        set.push(value.to_owned());
    }
}

/// `id` as a [`ValidId`] when the set holds it, compared byte for byte.
fn member(offered: &[String], id: &str) -> Option<ValidId> {
    offered
        .iter()
        .any(|held| held == id)
        .then(|| ValidId::new(id))
}

/// Every identifier a brain may use in one call, and nothing else.
///
/// Empty by default: an argument whose set was never filled can never validate, which is the
/// behaviour a caller that forgot to fill it should get.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Enumerations {
    slots: Vec<String>,
    candidates: BTreeMap<String, Vec<String>>,
    steps: Vec<String>,
    params: BTreeMap<String, Vec<String>>,
    param_values: BTreeMap<(String, String), ParamDomain>,
    alternatives: BTreeMap<String, Vec<String>>,
    services: Vec<String>,
    grid_points: BTreeMap<String, Vec<String>>,
    questions: Vec<String>,
    options: BTreeMap<String, Vec<String>>,
    reasons: Vec<String>,
}

impl Enumerations {
    /// Nothing is offered yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// Offers one slot and the candidates ranked for it, best first.
    #[must_use]
    pub fn with_slot<I, S>(mut self, slot: &str, candidates: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        push(&mut self.slots, slot);
        self.candidates.insert(slot.to_owned(), ordered(candidates));
        self
    }

    /// Offers one step of the plan.
    #[must_use]
    pub fn with_step(mut self, step: &str) -> Self {
        push(&mut self.steps, step);
        self
    }

    /// Offers a parameter of a step, with what it will accept.
    #[must_use]
    pub fn with_param(mut self, step: &str, param: &str, domain: ParamDomain) -> Self {
        push(&mut self.steps, step);
        push(self.params.entry(step.to_owned()).or_default(), param);
        self.param_values
            .insert((step.to_owned(), param.to_owned()), domain);
        self
    }

    /// Offers the alternatives a failed step declared, best first.
    #[must_use]
    pub fn with_alternatives<I, S>(mut self, step: &str, alternatives: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        push(&mut self.steps, step);
        self.alternatives
            .insert(step.to_owned(), ordered(alternatives));
        self
    }

    /// Offers a service and the tuning grid declared for it.
    #[must_use]
    pub fn with_service<I, S>(mut self, service: &str, grid_points: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        push(&mut self.services, service);
        self.grid_points
            .insert(service.to_owned(), ordered(grid_points));
        self
    }

    /// Offers one of the knowledge base's prepared questions and its options.
    #[must_use]
    pub fn with_question<I, S>(mut self, question: &str, options: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        push(&mut self.questions, question);
        self.options.insert(question.to_owned(), ordered(options));
        self
    }

    /// Offers the reasons a brain may abstain with.
    #[must_use]
    pub fn with_reasons<I, S>(mut self, reasons: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        for reason in ordered(reasons) {
            push(&mut self.reasons, &reason);
        }
        self
    }

    /// The slots offered, in order.
    pub fn slots(&self) -> &[String] {
        &self.slots
    }

    /// The candidates offered for a slot, best first.
    pub fn candidates_of(&self, slot: &ValidId) -> &[String] {
        self.candidates
            .get(slot.as_str())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The steps offered, in order.
    pub fn steps(&self) -> &[String] {
        &self.steps
    }

    /// The open parameters of a step, in order.
    pub fn params_of(&self, step: &ValidId) -> &[String] {
        self.params
            .get(step.as_str())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The alternatives a step declared, best first.
    pub fn alternatives_of(&self, step: &ValidId) -> &[String] {
        self.alternatives
            .get(step.as_str())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The services offered, in order.
    pub fn services(&self) -> &[String] {
        &self.services
    }

    /// The grid points a service declared, in order.
    pub fn grid_points_of(&self, service: &ValidId) -> &[String] {
        self.grid_points
            .get(service.as_str())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The prepared questions offered, in order.
    pub fn questions(&self) -> &[String] {
        &self.questions
    }

    /// The options a prepared question declares, in order.
    pub fn options_of(&self, question: &ValidId) -> &[String] {
        self.options
            .get(question.as_str())
            .map_or(&[][..], Vec::as_slice)
    }

    /// The reasons offered, in order.
    pub fn reasons(&self) -> &[String] {
        &self.reasons
    }

    /// The slot with this identifier, if it was offered.
    pub fn slot(&self, id: &str) -> Option<ValidId> {
        member(&self.slots, id)
    }

    /// The candidate with this identifier, if it was offered for that slot.
    pub fn candidate(&self, slot: &ValidId, id: &str) -> Option<ValidId> {
        member(self.candidates_of(slot), id)
    }

    /// The step with this identifier, if it was offered.
    pub fn step(&self, id: &str) -> Option<ValidId> {
        member(&self.steps, id)
    }

    /// The parameter with this identifier, if that step has one.
    pub fn param(&self, step: &ValidId, id: &str) -> Option<ValidId> {
        member(self.params_of(step), id)
    }

    /// What that parameter will accept.
    pub fn param_domain(&self, step: &ValidId, param: &ValidId) -> Option<&ParamDomain> {
        self.param_values
            .get(&(step.as_str().to_owned(), param.as_str().to_owned()))
    }

    /// The alternative with this identifier, if that step declared it.
    pub fn alternative(&self, step: &ValidId, id: &str) -> Option<ValidId> {
        member(self.alternatives_of(step), id)
    }

    /// The service with this identifier, if it was offered.
    pub fn service(&self, id: &str) -> Option<ValidId> {
        member(&self.services, id)
    }

    /// The grid point with this identifier, if that service declared it.
    pub fn grid_point(&self, service: &ValidId, id: &str) -> Option<ValidId> {
        member(self.grid_points_of(service), id)
    }

    /// The prepared question with this identifier, if it was offered.
    pub fn question(&self, id: &str) -> Option<ValidId> {
        member(&self.questions, id)
    }

    /// The option with this identifier, if that question declares it.
    pub fn option(&self, question: &ValidId, id: &str) -> Option<ValidId> {
        member(self.options_of(question), id)
    }

    /// The reason with this identifier, if it was offered.
    pub fn reason(&self, id: &str) -> Option<ValidId> {
        member(&self.reasons, id)
    }

    /// Every candidate of every slot, in order, which is what the schema's `candidate` lists.
    fn all_candidates(&self) -> Vec<String> {
        ordered(self.candidates.values().flatten().cloned())
    }

    fn all_params(&self) -> Vec<String> {
        ordered(self.params.values().flatten().cloned())
    }

    fn all_alternatives(&self) -> Vec<String> {
        ordered(self.alternatives.values().flatten().cloned())
    }

    fn all_grid_points(&self) -> Vec<String> {
        ordered(self.grid_points.values().flatten().cloned())
    }
}

/// The schema of one call: which actions are allowed, with which identifiers.
#[derive(Debug, Clone)]
pub struct ActionSchema {
    state: RunState,
    allowed: Vec<ActionName>,
    enumerations: Enumerations,
    json: Value,
    branched: Value,
}

impl ActionSchema {
    /// Builds the schema for one call in one state.
    pub fn build(state: RunState, enumerations: Enumerations) -> Self {
        let allowed: Vec<ActionName> = ALL_ACTIONS
            .into_iter()
            .filter(|name| name.allowed_in(state))
            .collect();
        let json = render(&allowed, &enumerations);
        let branched = render_branched(&allowed, &enumerations);
        Self {
            state,
            allowed,
            enumerations,
            json,
            branched,
        }
    }

    /// The same schema without one action (D-F07-27): an unattended run offers no `ask_user`,
    /// since nobody answers it. The validator, which reads the allowed actions from here, then
    /// refuses it as an action this call does not allow.
    #[must_use]
    pub fn without(mut self, name: ActionName) -> Self {
        self.allowed.retain(|allowed| *allowed != name);
        self.json = render(&self.allowed, &self.enumerations);
        self.branched = render_branched(&self.allowed, &self.enumerations);
        self
    }

    /// The same schema as one branch per allowed action, each requiring exactly its own fields
    /// (D-F07-25): what a decoder that holds alternatives — the local sidecar's — is asked to
    /// enforce, so that it yields every field Fire's validation requires.
    pub const fn branched(&self) -> &Value {
        &self.branched
    }

    /// The state this call is in.
    pub const fn state(&self) -> RunState {
        self.state
    }

    /// The actions allowed in it.
    pub fn allowed(&self) -> &[ActionName] {
        &self.allowed
    }

    /// The identifiers offered with it.
    pub const fn enumerations(&self) -> &Enumerations {
        &self.enumerations
    }

    /// The JSON Schema a provider is asked to enforce. Fire validates the answer regardless.
    pub const fn json(&self) -> &Value {
        &self.json
    }
}

/// Which properties the schema lists, given the actions this state allows.
fn render(allowed: &[ActionName], enumerations: &Enumerations) -> Value {
    json!({
        "type": "object",
        "properties": Value::Object(properties(allowed, enumerations)),
        "required": ["action"],
        "additionalProperties": false,
    })
}

/// One branch per allowed action (D-F07-25): its name as a one-value enumeration, its own fields
/// with the property schemas the flat form gives them, every one of them required, nothing else.
/// Nothing stands beside `anyOf`, which is the form the local sidecar's converter turns into a
/// grammar.
fn render_branched(allowed: &[ActionName], enumerations: &Enumerations) -> Value {
    let all = properties(allowed, enumerations);
    let mut branches: Vec<Value> = Vec::new();
    for name in allowed {
        // A question's own identifiers are its options (D-F07-27): one branch per prepared
        // question, and one for a question in the brain's own words.
        if *name == ActionName::AskUser {
            branches.extend(ask_user_branches(enumerations));
            continue;
        }
        branches.push({
            let mut own = Map::new();
            own.insert("action".to_owned(), json!({ "enum": [name.as_str()] }));
            let mut required = vec![json!("action")];
            for field in name.fields() {
                own.insert(
                    (*field).to_owned(),
                    bounded(field, all.get(*field).cloned().unwrap_or_else(|| json!({}))),
                );
                required.push(json!(field));
            }
            json!({
                "type": "object",
                "properties": Value::Object(own),
                "required": required,
                "additionalProperties": false,
            })
        });
    }
    json!({ "anyOf": branches })
}

/// The `ask_user` branches (D-F07-27): for each prepared question, its id and only its own
/// options; then a question in the brain's own words, with free-text options. No `pattern`:
/// the pinned sidecar drops the whole grammar when a schema holds one (measured on b12287), so
/// a control character in a text, and a free question that names a prepared one, stay the
/// validator's to refuse.
fn ask_user_branches(enumerations: &Enumerations) -> Vec<Value> {
    use crate::validate::{OPTION_MAX, OPTIONS_MAX, QUERY_MAX};
    let mut branches: Vec<Value> = enumerations
        .questions
        .iter()
        .map(|question| {
            let options = enumerations
                .options
                .get(question)
                .cloned()
                .unwrap_or_default();
            json!({
                "type": "object",
                "properties": {
                    "action": { "enum": [ASK_USER] },
                    "question": { "enum": [question] },
                    "options": {
                        "type": "array",
                        "items": { "enum": options },
                        "maxItems": OPTIONS_MAX,
                    },
                },
                "required": ["action", "question", "options"],
                "additionalProperties": false,
            })
        })
        .collect();
    branches.push(json!({
        "type": "object",
        "properties": {
            "action": { "enum": [ASK_USER] },
            "question": { "type": "string", "maxLength": QUERY_MAX },
            "options": {
                "type": "array",
                "items": { "type": "string", "maxLength": OPTION_MAX },
                "maxItems": OPTIONS_MAX,
            },
        },
        "required": ["action", "question", "options"],
        "additionalProperties": false,
    }));
    branches
}

/// A field's property schema with every bound Fire's validation enforces on it that the sidecar's
/// converter holds (D-F07-25): the length of each free text, the number and length of a
/// question's options, the range of `k`. Constrained decoding then cannot produce an answer
/// that is refused for its size. What cannot be stated per field stays the validator's alone: a
/// parameter's own integer range when several share `value`, a prepared question's own option
/// set, a control character.
fn bounded(field: &str, mut property: Value) -> Value {
    use crate::validate::{K_MAX, K_MIN, NOTE_MAX, OPTION_MAX, OPTIONS_MAX, QUERY_MAX, WHY_MAX};
    let longest = match field {
        "why" => Some(WHY_MAX),
        "text" => Some(NOTE_MAX),
        "query" | "question" => Some(QUERY_MAX),
        _ => None,
    };
    if let (Some(longest), Some(object)) = (longest, property.as_object_mut()) {
        object.insert("maxLength".to_owned(), json!(longest));
    }
    match field {
        "options" => json!({
            "type": "array",
            "items": { "type": "string", "maxLength": OPTION_MAX },
            "maxItems": OPTIONS_MAX,
        }),
        "k" => json!({ "type": "integer", "minimum": K_MIN, "maximum": K_MAX }),
        _ => property,
    }
}

/// The property schema of every field the allowed actions use, and of `action` itself.
fn properties(allowed: &[ActionName], enumerations: &Enumerations) -> Map<String, Value> {
    let mut properties = Map::new();
    properties.insert(
        "action".to_owned(),
        json!({ "enum": allowed.iter().map(|name| name.as_str()).collect::<Vec<_>>() }),
    );

    let uses = |field: &str| allowed.iter().any(|name| name.fields().contains(&field));
    let string = || json!({ "type": "string" });

    if uses("query") {
        properties.insert("query".to_owned(), string());
    }
    if uses("k") {
        // No range: the subset ignores one, and the validator checks the bound itself.
        properties.insert("k".to_owned(), json!({ "type": "integer" }));
    }
    if uses("slot") {
        properties.insert("slot".to_owned(), enumeration(&enumerations.slots));
        properties.insert(
            "candidate".to_owned(),
            enumeration(&enumerations.all_candidates()),
        );
    }
    if uses("why") {
        properties.insert("why".to_owned(), string());
    }
    if uses("step") {
        properties.insert("step".to_owned(), enumeration(&enumerations.steps));
    }
    if uses("param") {
        properties.insert("param".to_owned(), enumeration(&enumerations.all_params()));
        properties.insert("value".to_owned(), param_value(enumerations));
    }
    if uses("alt") {
        let mut alternatives = enumerations.all_alternatives();
        push(&mut alternatives, ASK_USER);
        push(&mut alternatives, ABORT);
        properties.insert("alt".to_owned(), enumeration(&alternatives));
    }
    if uses("service") {
        properties.insert("service".to_owned(), enumeration(&enumerations.services));
        let mut points = enumerations.all_grid_points();
        push(&mut points, STOP);
        properties.insert("config".to_owned(), enumeration(&points));
    }
    if uses("question") {
        // A question may be one of the prepared ones or free text, so the property cannot be an
        // enumeration. The validator tells the two apart and holds each to its own rule.
        properties.insert("question".to_owned(), string());
        properties.insert(
            "options".to_owned(),
            json!({ "type": "array", "items": { "type": "string" } }),
        );
    }
    if uses("reason") {
        properties.insert("reason".to_owned(), enumeration(&enumerations.reasons));
    }
    if uses("text") {
        properties.insert("text".to_owned(), string());
    }
    properties
}

fn enumeration(values: &[String]) -> Value {
    json!({ "enum": values })
}

/// The `value` property: an enumeration when every parameter takes values, an integer when every
/// parameter takes integers, and unconstrained when they are mixed. The validator decides either
/// way, per parameter.
fn param_value(enumerations: &Enumerations) -> Value {
    let mut values: Vec<String> = Vec::new();
    let mut integers = false;
    for domain in enumerations.param_values.values() {
        match domain {
            ParamDomain::Values(allowed) => {
                for value in allowed {
                    push(&mut values, value);
                }
            }
            ParamDomain::Int { .. } => integers = true,
        }
    }
    match (values.is_empty(), integers) {
        (false, false) => enumeration(&values),
        (true, true) => json!({ "type": "integer" }),
        _ => json!({}),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn planning() -> Enumerations {
        Enumerations::new()
            .with_slot("text", ["cand.one", "cand.two"])
            .with_reasons(["reason.no-model-fits"])
    }

    #[test]
    fn only_the_states_actions_are_offered() {
        let schema = ActionSchema::build(RunState::Plan, planning());
        let names: Vec<&str> = schema.allowed().iter().map(|a| a.as_str()).collect();
        assert_eq!(
            names,
            ["kb_search", "propose_slot", "ask_user", "none_fits", "note"]
        );
        assert_eq!(
            schema.json()["properties"]["action"]["enum"],
            json!(["kb_search", "propose_slot", "ask_user", "none_fits", "note"])
        );
    }

    #[test]
    fn the_schema_lists_the_identifiers_that_were_offered() {
        let schema = ActionSchema::build(RunState::Plan, planning());
        assert_eq!(schema.json()["properties"]["slot"]["enum"], json!(["text"]));
        assert_eq!(
            schema.json()["properties"]["candidate"]["enum"],
            json!(["cand.one", "cand.two"])
        );
        assert_eq!(schema.json()["properties"]["step"], Value::Null);
    }

    #[test]
    fn the_ranked_order_survives() {
        let enumerations = Enumerations::new().with_slot("text", ["best", "second", "third"]);
        let slot = enumerations.slot("text").unwrap();
        assert_eq!(
            enumerations.candidates_of(&slot),
            ["best", "second", "third"]
        );
        let schema = ActionSchema::build(RunState::Plan, enumerations);
        assert_eq!(
            schema.json()["properties"]["candidate"]["enum"],
            json!(["best", "second", "third"]),
            "a sorted set would change which candidate the default takes"
        );
    }

    #[test]
    fn the_schema_carries_no_range_keyword() {
        let schema = ActionSchema::build(
            RunState::Execute,
            Enumerations::new()
                .with_param("step.1", "threads", ParamDomain::Int { min: 1, max: 16 })
                .with_alternatives("step.1", ["alt.cpu"]),
        );
        let text = schema.json().to_string();
        for keyword in [
            "minimum",
            "maximum",
            "exclusiveMinimum",
            "exclusiveMaximum",
            "minItems",
            "maxItems",
            "minLength",
            "maxLength",
            "oneOf",
            "anyOf",
            "allOf",
            "$ref",
            "uniqueItems",
        ] {
            assert!(!text.contains(keyword), "{keyword} is outside the subset");
        }
        // The branched form uses alternatives at its root and nowhere else, and none of what the
        // sidecar's converter skips (D-F07-25). Its bounds are the validator's own, where the
        // converter holds them.
        let branched = schema.branched().to_string();
        assert_eq!(branched.matches("anyOf").count(), 1);
        for keyword in ["oneOf", "allOf", "$ref", "uniqueItems", "exclusiveMinimum"] {
            assert!(
                !branched.contains(keyword),
                "{keyword} is outside the subset"
            );
        }
    }

    #[test]
    fn a_prepared_question_offers_only_its_own_options_and_free_text_is_a_sentence() {
        // D-F07-27: one branch per prepared question, one for a question of the brain's own.
        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new()
                .with_slot("text", ["cand.one"])
                .with_question("question.intent", ["fastest", "balanced"])
                .with_question("question.share", ["share", "keep"]),
        );
        let asks: Vec<&Value> = schema.branched()["anyOf"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|branch| branch["properties"]["action"]["enum"] == json!(["ask_user"]))
            .collect();
        assert_eq!(
            asks.len(),
            3,
            "two prepared questions and one of the brain's own"
        );
        assert_eq!(
            asks[0]["properties"]["question"]["enum"],
            json!(["question.intent"])
        );
        assert_eq!(
            asks[0]["properties"]["options"]["items"]["enum"],
            json!(["fastest", "balanced"])
        );
        assert_eq!(
            asks[1]["properties"]["question"]["enum"],
            json!(["question.share"])
        );
        let own = &asks[2]["properties"];
        assert_eq!(own["question"]["type"], json!("string"));
        assert_eq!(own["options"]["items"]["type"], json!("string"));
        for branch in &asks {
            assert_eq!(branch["required"], json!(["action", "question", "options"]));
        }
        // No pattern anywhere: one makes the pinned sidecar drop the whole grammar.
        assert!(!schema.branched().to_string().contains("pattern"));
    }

    #[test]
    fn an_action_taken_out_is_out_of_both_forms_and_of_the_validator() {
        // D-F07-27: an unattended run offers no `ask_user`.
        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new()
                .with_slot("text", ["cand.one"])
                .with_question("question.intent", ["fastest"]),
        )
        .without(ActionName::AskUser);
        assert!(!schema.allowed().contains(&ActionName::AskUser));
        assert!(
            !schema.json()["properties"]["action"]["enum"]
                .as_array()
                .unwrap()
                .contains(&json!("ask_user"))
        );
        assert!(!schema.branched().to_string().contains("ask_user"));
        let refused = crate::validate::Validator::new(&schema)
            .validate(&json!({
                "action": "ask_user", "question": "question.intent", "options": ["fastest"]
            }))
            .unwrap_err();
        assert_eq!(refused.field(), "action", "{refused:?}");
    }

    #[test]
    fn the_branched_schema_carries_the_bounds_the_validator_enforces() {
        // D-F07-25 (as extended in M8): an answer the decoder can produce is never refused for
        // its size.
        use crate::validate::{
            K_MAX, K_MIN, NOTE_MAX, OPTION_MAX, OPTIONS_MAX, QUERY_MAX, WHY_MAX,
        };
        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new()
                .with_slot("text", ["cand.one"])
                .with_reasons(["reason.example"]),
        );
        let branch = |action: &str| {
            schema.branched()["anyOf"]
                .as_array()
                .unwrap()
                .iter()
                .find(|branch| branch["properties"]["action"]["enum"] == json!([action]))
                .unwrap()["properties"]
                .clone()
        };
        assert_eq!(branch("propose_slot")["why"]["maxLength"], json!(WHY_MAX));
        assert_eq!(branch("none_fits")["why"]["maxLength"], json!(WHY_MAX));
        assert_eq!(branch("note")["text"]["maxLength"], json!(NOTE_MAX));
        assert_eq!(branch("kb_search")["query"]["maxLength"], json!(QUERY_MAX));
        assert_eq!(branch("kb_search")["k"]["minimum"], json!(K_MIN));
        assert_eq!(branch("kb_search")["k"]["maximum"], json!(K_MAX));
        let ask = branch("ask_user");
        assert_eq!(ask["question"]["maxLength"], json!(QUERY_MAX));
        assert_eq!(ask["options"]["maxItems"], json!(OPTIONS_MAX));
        assert_eq!(ask["options"]["items"]["maxLength"], json!(OPTION_MAX));
        // The flat form still carries none: a provider's strict mode may skip them silently.
        let flat = schema.json().to_string();
        assert!(!flat.contains("maxLength") && !flat.contains("maxItems"));
    }

    #[test]
    fn the_branched_schema_requires_each_actions_own_fields_and_nothing_else() {
        // D-F07-25, A-F07-22.
        let enumerations = Enumerations::new()
            .with_slot("text", ["cand.one", "cand.two"])
            .with_reasons(["reason.example"]);
        let schema = ActionSchema::build(RunState::Plan, enumerations);
        let branched = schema.branched();
        let root = branched.as_object().unwrap();
        assert_eq!(
            root.keys().collect::<Vec<_>>(),
            ["anyOf"],
            "nothing stands beside the alternatives"
        );
        let alternatives = branched["anyOf"].as_array().unwrap();
        assert_eq!(alternatives.len(), schema.allowed().len());
        for (branch, name) in alternatives.iter().zip(schema.allowed()) {
            assert_eq!(
                branch["properties"]["action"]["enum"],
                json!([name.as_str()])
            );
            let mut expected: Vec<&str> = vec!["action"];
            expected.extend(name.fields());
            assert_eq!(branch["required"], json!(expected), "{name}");
            let mut fields_listed: Vec<&str> = branch["properties"]
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .collect();
            fields_listed.sort_unstable();
            let mut fields_required = expected.clone();
            fields_required.sort_unstable();
            assert_eq!(fields_listed, fields_required, "{name} lists another field");
            assert_eq!(branch["additionalProperties"], json!(false));
            // Each field keeps the property schema the flat form gives it, with the bounds the
            // validator enforces on it.
            for field in name.fields() {
                let mut own = branch["properties"][*field].clone();
                if let Some(object) = own.as_object_mut() {
                    object.remove("maxLength");
                    object.remove("pattern");
                }
                if *field != "options" && *field != "k" {
                    assert_eq!(own, schema.json()["properties"][*field], "{name}.{field}");
                }
            }
        }
        let none_fits = alternatives
            .iter()
            .find(|branch| branch["properties"]["action"]["enum"] == json!(["none_fits"]))
            .unwrap();
        assert_eq!(none_fits["required"], json!(["action", "reason", "why"]));
        assert_eq!(
            none_fits["properties"]["reason"]["enum"],
            json!(["reason.example"])
        );
        // The flat form is what it was: every field optional but `action`.
        assert_eq!(schema.json()["required"], json!(["action"]));
    }

    #[test]
    fn an_empty_enumeration_can_never_be_satisfied() {
        let schema = ActionSchema::build(RunState::Plan, Enumerations::new());
        assert_eq!(schema.json()["properties"]["slot"]["enum"], json!([]));
        assert_eq!(schema.enumerations().slot("text"), None);
    }

    #[test]
    fn membership_is_byte_for_byte() {
        let enumerations = planning();
        let slot = enumerations.slot("text").unwrap();
        assert_eq!(
            enumerations.candidate(&slot, "cand.one").unwrap().as_str(),
            "cand.one"
        );
        for refused in ["cand.three", "CAND.ONE", " cand.one", "cand.one "] {
            assert_eq!(enumerations.candidate(&slot, refused), None, "{refused}");
        }
    }

    #[test]
    fn the_literals_are_always_offered_beside_the_declared_values() {
        let schema = ActionSchema::build(
            RunState::Execute,
            Enumerations::new().with_alternatives("step.1", ["alt.cpu"]),
        );
        assert_eq!(
            schema.json()["properties"]["alt"]["enum"],
            json!(["alt.cpu", "ask_user", "abort"])
        );
        let tuning = ActionSchema::build(
            RunState::Tune,
            Enumerations::new().with_service("svc.one", ["grid.a"]),
        );
        assert_eq!(
            tuning.json()["properties"]["config"]["enum"],
            json!(["grid.a", "stop"])
        );
    }

    #[test]
    fn a_repeated_offer_is_kept_once() {
        let enumerations = Enumerations::new().with_slot("text", ["one", "one", "two"]);
        let slot = enumerations.slot("text").unwrap();
        assert_eq!(enumerations.candidates_of(&slot), ["one", "two"]);
    }
}

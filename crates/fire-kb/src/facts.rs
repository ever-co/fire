// SPDX-License-Identifier: Apache-2.0
//! Where a predicate's facts come from (spec F03, D-F03-30).
//!
//! A predicate reads the machine profile, the plan and what is installed. All three are JSON
//! documents, so the evaluator asks one small trait instead of any one of those types, and the
//! crate that owns each of them supplies it. [`profile_facts`] is the adapter for F02's
//! `MachineProfile`; it is [`JsonFacts`] over the profile's own JSON, with the three places
//! reshaped where a fact path asks for something in a different arrangement from the one the probe
//! reports it in.

use fire_types::MachineProfile;
use fire_types::kb::FactPath;
use serde_json::{Map, Value};

/// The value of one fact.
#[derive(Debug, Clone, PartialEq)]
pub enum FactValue {
    /// A string, usually an enumeration value.
    Text(String),
    /// A number.
    Number(f64),
    /// A boolean.
    Bool(bool),
    /// A list of values, for example `summary.tags`, or one value per graphics card.
    List(Vec<FactValue>),
    /// The fact is there but is not a value a predicate can compare — an object, say. `exists`
    /// is true for it and every comparison is unknown.
    Present,
}

impl FactValue {
    /// The value as JSON would carry it, or `None` when the JSON is `null`.
    pub fn from_json(value: &Value) -> Option<Self> {
        match value {
            Value::Null => None,
            Value::Bool(found) => Some(Self::Bool(*found)),
            Value::Number(found) => found.as_f64().map(Self::Number),
            Value::String(found) => Some(Self::Text(found.clone())),
            Value::Array(items) => Some(Self::List(
                items.iter().filter_map(Self::from_json).collect(),
            )),
            Value::Object(_) => Some(Self::Present),
        }
    }

    /// The value as text, when it is text.
    pub fn text(&self) -> Option<&str> {
        match self {
            Self::Text(found) => Some(found),
            _ => None,
        }
    }

    /// The value as a number, when it is one.
    pub const fn number(&self) -> Option<f64> {
        match self {
            Self::Number(found) => Some(*found),
            _ => None,
        }
    }
}

/// How a quantified fact root is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quantifier {
    /// One value: every root but `gpus[any]` and `gpus[all]`.
    One,
    /// A list with one value per device; the term holds when **any** of them makes it hold.
    Any,
    /// A list with one value per device; the term holds when **all** of them make it hold.
    All,
}

/// The quantifier a fact path's root implies.
pub fn quantifier_of(path: &FactPath) -> Quantifier {
    match path.root() {
        "gpus[any]" => Quantifier::Any,
        "gpus[all]" => Quantifier::All,
        _ => Quantifier::One,
    }
}

/// Somewhere a fact can be looked up.
pub trait Facts {
    /// The value at `path`, or `None` when this source does not carry it.
    ///
    /// A `None` is what makes a term **unknown**, and an unknown term makes its predicate false
    /// with the reason reported (spec F03, D-F03-26). Nothing silently applies.
    fn fact(&self, path: &FactPath) -> Option<FactValue>;

    /// The same facts with one device chosen: `summary.best_device_id` answers `device`, and
    /// `gpus[best]` and `gpus[candidate]` both resolve to the card of that id — to nothing at all
    /// when no card has it, which is the usual case, because the processor is not a card.
    ///
    /// This exists because choosing the best device has to happen *inside* the source that holds
    /// the cards: a sibling source saying which id won cannot change what `gpus[best]` means. The
    /// class rules use it twice — once per card while `best_device` is choosing, and once more
    /// with the winner before anything else is evaluated. A source that carries no cards cannot
    /// answer and says so, and the choice then has nothing to choose from.
    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        let _ = device;
        None
    }
}

impl<T: Facts + ?Sized> Facts for &T {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        (**self).fact(path)
    }

    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        (**self).with_device(device)
    }
}

/// The fact that carries the answer the `best_device` rules produce.
const BEST_DEVICE_ID: &str = "summary.best_device_id";

/// Facts read out of a JSON document — a machine profile, a plan, an installed set.
#[derive(Debug, Clone)]
pub struct JsonFacts {
    document: Value,
}

impl JsonFacts {
    /// Facts over one document.
    pub const fn new(document: Value) -> Self {
        Self { document }
    }

    /// The document, for a caller that wants to show it.
    pub const fn document(&self) -> &Value {
        &self.document
    }

    /// The id of the device the facts are being read for: the one a caller bound, else the one the
    /// document already names.
    fn chosen<'a>(&'a self, device: Option<&'a str>) -> Option<&'a str> {
        device.or_else(|| {
            self.document
                .get("summary")
                .and_then(|summary| summary.get("best_device_id"))
                .and_then(Value::as_str)
        })
    }

    /// The value a root resolves to, before the path's segments are walked.
    fn root(&self, root: &str, device: Option<&str>) -> Option<RootValue<'_>> {
        if let Some(selector) = root.strip_prefix("gpus[").and_then(|r| r.strip_suffix(']')) {
            let cards = self.document.get("gpus")?.as_array()?;
            return match selector {
                // `candidate` is the card a best-device rule is being tried against, and `best` is
                // that card once it has won: both are the device these facts are bound to.
                "best" | "candidate" => Some(RootValue::One(self.chosen_card(cards, device)?)),
                "any" | "all" => Some(RootValue::Many(cards.iter().collect())),
                _ => None,
            };
        }
        if let Some(selector) = root
            .strip_prefix("storage[")
            .and_then(|rest| rest.strip_suffix(']'))
        {
            return self
                .document
                .get("storage")?
                .get(selector)
                .map(RootValue::One);
        }
        self.document.get(root).map(RootValue::One)
    }

    /// The card the chosen device id names, or the first one when nothing has been chosen.
    ///
    /// Which card is best is the class rules' business, not this crate's: Fire reads the answer,
    /// it does not decide it. When a device *has* been named and no card carries that id there is
    /// no best card at all — which is what the processor having been chosen looks like, and why a
    /// tag such as `display-on-best-gpu` is then unknown rather than quietly about another card.
    fn chosen_card<'a>(&'a self, cards: &'a [Value], device: Option<&str>) -> Option<&'a Value> {
        match self.chosen(device) {
            Some(chosen) => cards
                .iter()
                .find(|card| card.get("id").and_then(Value::as_str) == Some(chosen)),
            None => cards.first(),
        }
    }

    /// One fact, read as though `device` had been chosen.
    fn lookup(&self, path: &FactPath, device: Option<&str>) -> Option<FactValue> {
        // A bound device answers for itself, whatever the document says: the probe wrote that
        // document before there was an answer, and the rules are applied to it afterwards.
        if let Some(device) = device
            && path.as_str() == BEST_DEVICE_ID
        {
            return Some(FactValue::Text(device.to_owned()));
        }
        match self.root(path.root(), device)? {
            RootValue::One(value) => FactValue::from_json(walk(value, path.segments())?),
            RootValue::Many(values) => {
                let per_device: Vec<FactValue> = values
                    .into_iter()
                    .filter_map(|value| walk(value, path.segments()))
                    .filter_map(FactValue::from_json)
                    .collect();
                if per_device.is_empty() {
                    None
                } else {
                    Some(FactValue::List(per_device))
                }
            }
        }
    }
}

/// A machine profile read as facts (spec F03, D-F03-30).
///
/// Most of it is the profile's own JSON, because the knowledge base's fact paths were written
/// against this type. Three things are rearranged, and none of them is a judgement — each is the
/// same information in the shape a rule asks about it in:
///
/// * `storage[model_store]` and `storage[state_root]` name a volume by what it holds, while the
///   probe reports the volumes in the order the system lists them, each saying what it holds.
/// * `cpu.isa` is asked as a list, so that a rule can say `has`; the probe reports one field per
///   flag, which is how it keeps *the processor lacks it* apart from *the probe could not tell*.
///   Only the flags the probe reported as present are listed, so an unanswered flag stays absent.
/// * `summary.warnings` is asked as a list of codes; the probe reports each warning with the
///   device and the prose beside its code.
///
/// What is **not** here matters as much. No fact is invented, renamed to something the probe did
/// not mean, or filled in because it was missing: a fact the probe did not answer stays missing,
/// and a rule that reads it is unknown rather than quietly true (D-F03-26). The summary the class
/// rules derive is not here either — [`crate::summarise`] adds it, and the device it chooses is
/// what makes `gpus[best]` mean anything.
pub fn profile_facts(profile: &MachineProfile) -> JsonFacts {
    // A profile is plain data, so this cannot fail in practice; an empty document rather than a
    // panic is still the right answer if it ever does, and every fact is then simply unknown.
    let mut document = serde_json::to_value(profile).unwrap_or_else(|_| Value::Object(Map::new()));
    let Some(object) = document.as_object_mut() else {
        return JsonFacts::new(document);
    };

    if let Some(volumes) = object.get("storage").and_then(Value::as_array) {
        let by_role = storage_by_role(volumes);
        object.insert("storage".to_owned(), Value::Object(by_role));
    }
    if let Some(flags) = object
        .get("cpu")
        .and_then(|cpu| cpu.get("isa"))
        .and_then(Value::as_object)
    {
        let present = flags_present(flags);
        if let Some(cpu) = object.get_mut("cpu").and_then(Value::as_object_mut) {
            cpu.insert("isa".to_owned(), Value::Array(present));
        }
    }
    let codes = warning_codes(object.get("warnings"));
    if !codes.is_empty() {
        let summary = object
            .entry("summary".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        // The probe writes `null` here until the rules have run, and `null` has no fields.
        if !summary.is_object() {
            *summary = Value::Object(Map::new());
        }
        if let Some(summary) = summary.as_object_mut() {
            // Added to whatever is already there rather than put in its place: a profile that has
            // been through the rules once carries their warnings here too, and a rule such as
            // `driver-outdated` reads both kinds from the one list.
            let mut all = match summary.remove("warnings") {
                Some(Value::Array(existing)) => existing,
                _ => Vec::new(),
            };
            all.extend(codes);
            summary.insert("warnings".to_owned(), Value::Array(all));
        }
    }
    JsonFacts::new(document)
}

/// The volumes keyed by what each holds, so `storage[model_store]` can select one.
///
/// Where two volumes claim the same role the first wins, which is the order the probe listed them
/// in; nothing here decides which volume ought to hold what.
fn storage_by_role(volumes: &[Value]) -> Map<String, Value> {
    let mut by_role = Map::new();
    for volume in volumes {
        let roles = volume.get("holds").and_then(Value::as_array);
        for role in roles.into_iter().flatten() {
            if let Some(role) = role.as_str()
                && !by_role.contains_key(role)
            {
                by_role.insert(role.to_owned(), volume.clone());
            }
        }
    }
    by_role
}

/// The names of the instruction-set flags the probe reported as present.
fn flags_present(flags: &Map<String, Value>) -> Vec<Value> {
    flags
        .iter()
        .filter(|(_, present)| present.as_bool() == Some(true))
        .map(|(name, _)| Value::from(name.clone()))
        .collect()
}

/// The codes of the probe's own warnings, which is what `summary.warnings` is asked for.
fn warning_codes(warnings: Option<&Value>) -> Vec<Value> {
    warnings
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|warning| warning.get("code").cloned())
        .collect()
}

/// One document read as though a particular device had been chosen.
///
/// It borrows the document rather than copying it, because the `best_device` rules build one of
/// these for every card they try.
struct DeviceView<'a> {
    facts: &'a JsonFacts,
    device: String,
}

impl Facts for DeviceView<'_> {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.facts.lookup(path, Some(&self.device))
    }

    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        self.facts.with_device(device)
    }
}

/// What a root resolved to.
enum RootValue<'a> {
    One(&'a Value),
    Many(Vec<&'a Value>),
}

/// Walks `segments` into `value`.
fn walk<'a>(value: &'a Value, segments: impl Iterator<Item = &'a str>) -> Option<&'a Value> {
    let mut current = value;
    for segment in segments {
        current = current.get(segment)?;
    }
    Some(current)
}

impl Facts for JsonFacts {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.lookup(path, None)
    }

    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        Some(Box::new(DeviceView {
            facts: self,
            device: device.to_owned(),
        }))
    }
}

/// Facts given directly, for a test or for a caller that has a handful of them.
#[derive(Debug, Clone, Default)]
pub struct MapFacts {
    entries: std::collections::BTreeMap<String, FactValue>,
}

impl MapFacts {
    /// An empty set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one fact.
    #[must_use]
    pub fn with(mut self, path: &str, value: FactValue) -> Self {
        self.entries.insert(path.to_owned(), value);
        self
    }
}

impl Facts for MapFacts {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.entries.get(path.as_str()).cloned()
    }
}

/// Several sources, in order: the first that carries a fact answers.
///
/// This is how the machine profile, the plan and the installed set are read as one, without any
/// of them knowing about the others.
pub struct ChainedFacts<'a> {
    sources: Vec<&'a dyn Facts>,
}

impl<'a> ChainedFacts<'a> {
    /// A chain over `sources`, in order.
    pub fn new(sources: Vec<&'a dyn Facts>) -> Self {
        Self { sources }
    }
}

impl Facts for ChainedFacts<'_> {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.sources.iter().find_map(|source| source.fact(path))
    }

    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        // Every source that knows what a device is binds it; the rest are kept as they are, in
        // the same order. The machine profile holds the cards, the plan and the installed set
        // have nothing to say about them, and the chain must still answer for all three.
        let sources: Vec<Box<dyn Facts + '_>> = self
            .sources
            .iter()
            .map(|source| {
                source
                    .with_device(device)
                    .unwrap_or_else(|| Box::new(*source))
            })
            .collect();
        Some(Box::new(BoundChain { sources }))
    }
}

/// A chain that owns its sources, which is what binding a device to a chain produces.
struct BoundChain<'a> {
    sources: Vec<Box<dyn Facts + 'a>>,
}

impl Facts for BoundChain<'_> {
    fn fact(&self, path: &FactPath) -> Option<FactValue> {
        self.sources.iter().find_map(|source| source.fact(path))
    }

    fn with_device(&self, device: &str) -> Option<Box<dyn Facts + '_>> {
        let sources: Vec<Box<dyn Facts + '_>> = self
            .sources
            .iter()
            .map(|source| {
                source
                    .with_device(device)
                    .unwrap_or_else(|| Box::new(source.as_ref()))
            })
            .collect();
        Some(Box::new(BoundChain { sources }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn path(text: &str) -> FactPath {
        text.parse()
            .unwrap_or_else(|error| panic!("{text}: {error}"))
    }

    fn profile() -> JsonFacts {
        JsonFacts::new(json!({
            "os": { "family": "linux", "version": "6.8", "container": false },
            "cpu": { "vendor": "other", "cores": 8 },
            "memory": { "total_bytes": 34_359_738_368_u64, "available_bytes": 25_769_803_776_u64 },
            "gpus": [
                { "id": "gpu:1", "vendor": "other", "vram_bytes": 8_589_934_592_u64,
                  "driver": { "version": "580.0" } },
                { "id": "gpu:2", "vendor": "other", "vram_bytes": 4_294_967_296_u64,
                  "driver": { "version": "575.0" } }
            ],
            "storage": {
                "model_store": { "free_bytes": 500_000_000_000_u64, "seq_read_mbps": 420 },
                "state_root": { "free_bytes": 100_000_000_000_u64 }
            },
            "summary": {
                "best_device_id": "gpu:2",
                "tags": ["slow-disk"],
                "hardware_class": "example.m"
            }
        }))
    }

    #[test]
    fn reads_a_plain_root_and_a_nested_one() {
        let facts = profile();
        assert_eq!(
            facts.fact(&path("os.family")),
            Some(FactValue::Text("linux".to_owned()))
        );
        assert_eq!(facts.fact(&path("cpu.cores")), Some(FactValue::Number(8.0)));
        assert_eq!(
            facts.fact(&path("os.container")),
            Some(FactValue::Bool(false))
        );
        assert_eq!(
            facts.fact(&path("summary.tags")),
            Some(FactValue::List(vec![FactValue::Text(
                "slow-disk".to_owned()
            )]))
        );
        assert_eq!(facts.fact(&path("os")), Some(FactValue::Present));
        assert_eq!(facts.fact(&path("os.nothing")), None);
        assert_eq!(facts.fact(&path("plan.intent")), None);
    }

    #[test]
    fn the_best_card_is_the_one_the_summary_names() {
        let facts = profile();
        assert_eq!(
            facts.fact(&path("gpus[best].id")),
            Some(FactValue::Text("gpu:2".to_owned()))
        );
        assert_eq!(
            facts.fact(&path("gpus[best].driver.version")),
            Some(FactValue::Text("575.0".to_owned()))
        );

        // With no summary, the first card is taken: the probe orders them.
        let unordered = JsonFacts::new(json!({ "gpus": [{ "id": "gpu:1" }, { "id": "gpu:2" }] }));
        assert_eq!(
            unordered.fact(&path("gpus[best].id")),
            Some(FactValue::Text("gpu:1".to_owned()))
        );
    }

    #[test]
    fn a_bound_device_answers_for_itself_and_for_gpus_best() {
        // What the class rules do: try each card in turn, then bind the one that won.
        let facts = profile();
        let bound = facts.with_device("gpu:1").expect("a profile carries cards");
        assert_eq!(
            bound.fact(&path("summary.best_device_id")),
            Some(FactValue::Text("gpu:1".to_owned())),
            "the binding answers, not the document the probe wrote"
        );
        assert_eq!(
            bound.fact(&path("gpus[best].driver.version")),
            Some(FactValue::Text("580.0".to_owned()))
        );
        // `candidate` is the same card: it is the name the best-device rules use while the
        // choice is being made, and `best` is the name for it afterwards.
        assert_eq!(
            bound.fact(&path("gpus[candidate].driver.version")),
            Some(FactValue::Text("580.0".to_owned()))
        );
        // Everything that is not about the device is untouched.
        assert_eq!(
            bound.fact(&path("os.family")),
            Some(FactValue::Text("linux".to_owned()))
        );
    }

    #[test]
    fn a_device_that_is_no_card_leaves_no_best_card() {
        // The processor is the chosen device on a machine whose graphics no rule claimed. There
        // is then no best *card*, so a term about one is unknown rather than about some other
        // card — which is what makes `display-on-best-gpu` false instead of wrong.
        let facts = profile();
        let bound = facts.with_device("cpu").expect("a profile carries cards");
        assert_eq!(
            bound.fact(&path("summary.best_device_id")),
            Some(FactValue::Text("cpu".to_owned()))
        );
        assert_eq!(bound.fact(&path("gpus[best].id")), None);
        assert_eq!(bound.fact(&path("gpus[best].driver.version")), None);
        // The cards themselves are still there to be quantified over.
        assert!(bound.fact(&path("gpus[any].id")).is_some());
    }

    #[test]
    fn a_chain_binds_the_source_that_holds_the_cards() {
        let profile = profile();
        let plan = JsonFacts::new(json!({ "plan": { "intent": "balanced" } }));
        let chain = ChainedFacts::new(vec![&profile, &plan]);
        let bound = chain.with_device("gpu:1").expect("one source can bind");
        assert_eq!(
            bound.fact(&path("gpus[best].driver.version")),
            Some(FactValue::Text("580.0".to_owned()))
        );
        assert_eq!(
            bound.fact(&path("plan.intent")),
            Some(FactValue::Text("balanced".to_owned())),
            "a source that knows nothing of devices still answers"
        );
    }

    #[test]
    fn a_source_with_no_cards_cannot_bind_a_device() {
        let facts = MapFacts::new().with("os.family", FactValue::Text("windows".to_owned()));
        assert!(facts.with_device("gpu:1").is_none());
    }

    #[test]
    fn a_quantified_root_gives_one_value_per_card() {
        let facts = profile();
        assert_eq!(
            facts.fact(&path("gpus[any].driver.version")),
            Some(FactValue::List(vec![
                FactValue::Text("580.0".to_owned()),
                FactValue::Text("575.0".to_owned())
            ]))
        );
        assert_eq!(quantifier_of(&path("gpus[any].vendor")), Quantifier::Any);
        assert_eq!(quantifier_of(&path("gpus[all].vendor")), Quantifier::All);
        assert_eq!(quantifier_of(&path("gpus[best].vendor")), Quantifier::One);
        assert_eq!(quantifier_of(&path("os.family")), Quantifier::One);
    }

    #[test]
    fn a_storage_selector_picks_its_own_place() {
        let facts = profile();
        assert_eq!(
            facts.fact(&path("storage[model_store].seq_read_mbps")),
            Some(FactValue::Number(420.0))
        );
        assert_eq!(facts.fact(&path("storage[state_root].seq_read_mbps")), None);
    }

    #[test]
    fn a_chain_answers_from_the_first_source_that_carries_a_fact() {
        let profile = profile();
        let plan = JsonFacts::new(json!({ "plan": { "intent": "balanced" } }));
        let chain = ChainedFacts::new(vec![&profile, &plan]);
        assert_eq!(
            chain.fact(&path("os.family")),
            Some(FactValue::Text("linux".to_owned()))
        );
        assert_eq!(
            chain.fact(&path("plan.intent")),
            Some(FactValue::Text("balanced".to_owned()))
        );
        assert_eq!(chain.fact(&path("installed.engines")), None);
    }

    #[test]
    fn a_map_is_a_source_too() {
        let facts = MapFacts::new()
            .with("os.family", FactValue::Text("windows".to_owned()))
            .with("memory.total_bytes", FactValue::Number(8.0));
        assert_eq!(
            facts.fact(&path("os.family")),
            Some(FactValue::Text("windows".to_owned()))
        );
        assert_eq!(facts.fact(&path("os.version")), None);
    }
}

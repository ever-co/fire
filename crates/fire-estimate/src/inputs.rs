// SPDX-License-Identifier: Apache-2.0
//! Everything the estimator reads, gathered once (spec F06, §3).
//!
//! The policy blocks arrive as open JSON, because a release must still load when one of them is
//! newer than this Fire. They are read through their typed doors here, and what cannot be read
//! becomes a coded problem of the ranking instead of a refusal or a silence.

use fire_kb::{Facts, Release};
use fire_types::calibration::Calibration;
use fire_types::kb::{
    ArticleEntry, CardRow, ClassRules, IntentsPolicy, LicencesPolicy, PolicyIndex, ResultsIndex,
    SpeedPrior, ThresholdsPolicy,
};
use fire_types::{Catalog, Reason, ReasonCode};

/// What a ranking is computed from: one release's knowledge and one machine's facts.
///
/// Nothing in it is owned by the estimator and nothing is changed by it.
pub struct Inputs<'a> {
    /// The catalog of the release (spec F05).
    pub catalog: &'a Catalog,
    /// The class rules, when the release ships any.
    pub rules: Option<&'a ClassRules>,
    /// The release's card table (spec F03, D-F03-49): the figure of the row that answers for the
    /// best device is laid over the rules' summary, where a prior may read it. Empty: no table,
    /// and the summary is the rules' alone.
    pub cards: &'a [CardRow],
    /// What each intent means, when the release says and this Fire can read it.
    pub intents: Option<IntentsPolicy>,
    /// The numbers Fire's code does not contain.
    pub thresholds: Option<ThresholdsPolicy>,
    /// What each licence class requires.
    pub licences: Option<LicencesPolicy>,
    /// The prior table, **in the release's order**: for one coefficient the first row that
    /// applies is the prior, so the order is the rule and is never changed here.
    pub priors: Vec<SpeedPrior>,
    /// Every article of the release: the ranking reads the fix articles a model names as known
    /// issues.
    pub articles: &'a [ArticleEntry],
    /// The machine's facts, as `fire_kb::profile_facts` gives them.
    pub profile: &'a dyn Facts,
    /// What was measured on this machine (spec F06, D-F06-37). `None`: nothing was, and the
    /// ranking is exactly what it is without one. The caller hands in only the calibration of
    /// the machine `profile` describes.
    pub calibration: Option<Calibration>,
    /// The device a person pinned the plan to, by its stable id (spec F09, D-F09-110). `None`:
    /// the class rules' best device, as before.
    pub device: Option<String>,
    /// What was missing or could not be read while this was gathered.
    pub problems: Vec<Reason>,
    /// The models nobody has run that a person took on this machine, each written as the entry
    /// it is judged as (spec F06, D-F06-98). A ranking judges them only where its request asks
    /// (D-F06-100). `None`: there are none.
    pub untested: Option<&'a Catalog>,
}

impl<'a> Inputs<'a> {
    /// The same inputs, with what was measured on this machine.
    #[must_use]
    pub fn with_calibration(mut self, calibration: Calibration) -> Self {
        self.calibration = Some(calibration);
        self
    }

    /// The same inputs, with the models nobody has run that a person took (spec F06, D-F06-98).
    #[must_use]
    pub const fn with_untested(mut self, untested: &'a Catalog) -> Self {
        self.untested = Some(untested);
        self
    }

    /// The same inputs, ranked on the device a person pinned the plan to instead of the class
    /// rules' best one (spec F09, D-F09-110).
    #[must_use]
    pub fn with_device(mut self, device: Option<String>) -> Self {
        self.device = device;
        self
    }

    /// The same inputs, with a card table (spec F03, D-F03-49), for a caller that holds the
    /// indices without a release around them.
    #[must_use]
    pub const fn with_cards(mut self, cards: &'a [CardRow]) -> Self {
        self.cards = cards;
        self
    }

    /// Gathers the inputs from a verified release, its catalog and a machine's facts.
    pub fn from_release(
        release: &'a Release,
        catalog: &'a Catalog,
        profile: &'a dyn Facts,
    ) -> Self {
        Self::from_parts(
            catalog,
            release.class_rules(),
            release.policy(),
            release.results(),
            release.articles(),
            profile,
        )
        .with_cards(&release.classes().cards)
    }

    /// Gathers the inputs from the indices themselves, for a caller that holds them without a
    /// release around them.
    pub fn from_parts(
        catalog: &'a Catalog,
        rules: Option<&'a ClassRules>,
        policy: &'a PolicyIndex,
        results: &'a ResultsIndex,
        articles: &'a [ArticleEntry],
        profile: &'a dyn Facts,
    ) -> Self {
        let mut problems = Vec::new();

        if rules.is_none() {
            problems.push(Reason::new(
                ReasonCode::ClassRulesMissing,
                "This release carries no class rules, so no memory budget can be derived for \
                 this machine.",
            ));
        }

        let intents = read(
            policy.intents.as_ref(),
            IntentsPolicy::from_open,
            "intents",
            ReasonCode::IntentsPolicyMissing,
            &mut problems,
        );
        let thresholds = read(
            policy.thresholds.as_ref(),
            ThresholdsPolicy::from_open,
            "thresholds",
            ReasonCode::ThresholdsPolicyMissing,
            &mut problems,
        );
        let licences = read(
            policy.licences.as_ref(),
            LicencesPolicy::from_open,
            "licences",
            ReasonCode::LicencesPolicyMissing,
            &mut problems,
        );
        // What the intents policy holds in a word of a newer knowledge base is left out and
        // said, and the rest is read as it stands (spec F03, D-F03-60): an intent that was left
        // out cannot be ranked for, and every other intent ranks as before.
        for row in intents.iter().flat_map(|policy| &policy.unread) {
            problems.push(Reason::new(
                ReasonCode::PolicyUnreadable,
                format!(
                    "The intents policy of this release has an entry of `{}`{} that does not fit \
                     the schema this Fire reads, and it is left out: {}. The rest of the policy \
                     is read as it stands.",
                    row.list,
                    row.subject
                        .as_ref()
                        .map(|subject| format!(", `{subject}`,"))
                        .unwrap_or_default(),
                    row.detail
                ),
            ));
        }
        // A row of the licences policy in a word of a newer knowledge base is left out and
        // said, and the rest of the policy is read as it stands (spec F03, D-F03-53): the
        // ranking keeps out the models under that class, and no other.
        for row in licences.iter().flat_map(|policy| &policy.unread) {
            problems.push(Reason::new(
                ReasonCode::PolicyUnreadable,
                format!(
                    "The licences policy of this release has a row of `{}`{} that does not fit \
                     the schema this Fire reads, and it is left out: {}. The rest of the policy \
                     is read as it stands.",
                    row.list,
                    row.subject
                        .as_ref()
                        .map(|subject| format!(", `{subject}`,"))
                        .unwrap_or_default(),
                    row.detail
                ),
            ));
        }

        // A row whose range is not positive and in order cannot be divided by. The knowledge
        // base's validator refuses one, so this is a broken release; the row is left out, said
        // so, and the others keep their order.
        let mut priors = Vec::new();
        for prior in &results.priors {
            if prior.range().is_usable() {
                priors.push(prior.clone());
            } else {
                problems.push(Reason::new(
                    ReasonCode::PriorUnreadable,
                    format!(
                        "The prior `{}` is left out: its low end, value and high end are not \
                         positive and in order.",
                        prior.id
                    ),
                ));
            }
        }

        Self {
            catalog,
            rules,
            cards: &[],
            intents,
            thresholds,
            licences,
            priors,
            articles,
            profile,
            calibration: None,
            device: None,
            problems,
            untested: None,
        }
    }
}

/// One policy block through its typed door: absent and unreadable are two different problems.
fn read<Block, Policy>(
    block: Option<&Block>,
    door: impl Fn(&Block) -> Result<Policy, serde_json::Error>,
    name: &str,
    missing: ReasonCode,
    problems: &mut Vec<Reason>,
) -> Option<Policy> {
    let Some(block) = block else {
        problems.push(Reason::new(
            missing,
            format!("This release carries no {name} policy."),
        ));
        return None;
    };
    match door(block) {
        Ok(policy) => Some(policy),
        Err(error) => {
            problems.push(Reason::new(
                ReasonCode::PolicyUnreadable,
                format!(
                    "The {name} policy of this release does not fit the schema this Fire reads: \
                     {error}."
                ),
            ));
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::budget::tests::rules;
    use crate::ladder::tests::real_articles;
    use crate::memory::tests::real_catalog;
    use fire_kb::MapFacts;
    use serde_json::json;

    pub(crate) fn real_policy() -> PolicyIndex {
        serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/policy.json"
        ))
        .unwrap()
    }

    pub(crate) fn real_results() -> ResultsIndex {
        serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/results.json"
        ))
        .unwrap()
    }

    #[test]
    fn a_real_release_gathers_whole_with_its_table_in_its_own_order() {
        let catalog = real_catalog();
        let rules = rules();
        let policy = real_policy();
        let results = real_results();
        let articles = real_articles();
        let facts = MapFacts::new();
        let inputs =
            Inputs::from_parts(&catalog, Some(&rules), &policy, &results, &articles, &facts);
        assert_eq!(
            inputs.problems,
            [],
            "everything the release carries can be read"
        );
        assert!(inputs.intents.is_some());
        assert!(inputs.thresholds.is_some());
        assert!(inputs.licences.is_some());

        // Every row, and in the order of the file: the order is the rule.
        let gathered: Vec<&str> = inputs
            .priors
            .iter()
            .map(|prior| prior.id.as_str())
            .collect();
        let published: Vec<&str> = results
            .priors
            .iter()
            .map(|prior| prior.id.as_str())
            .collect();
        assert_eq!(gathered, published);
        assert!(gathered.len() >= 19);
    }

    #[test]
    fn what_is_absent_and_what_is_unreadable_are_told_apart() {
        let catalog = real_catalog();
        let results = real_results();
        let articles = real_articles();
        let facts = MapFacts::new();

        let mut policy = real_policy();
        policy.thresholds = None;
        policy
            .intents
            .as_mut()
            .unwrap()
            .insert("intents".to_owned(), json!("five of them"));
        let inputs = Inputs::from_parts(&catalog, None, &policy, &results, &articles, &facts);
        let codes: Vec<_> = inputs.problems.iter().map(|problem| problem.code).collect();
        assert_eq!(
            codes,
            [
                ReasonCode::ClassRulesMissing,
                ReasonCode::PolicyUnreadable,
                ReasonCode::ThresholdsPolicyMissing,
            ]
        );
        assert!(inputs.intents.is_none());
        assert!(inputs.problems[1].detail.contains("intents"));
        assert!(inputs.licences.is_some());
    }

    #[test]
    fn a_prior_that_cannot_be_divided_by_is_left_out_and_the_others_keep_their_order() {
        let catalog = real_catalog();
        let policy = real_policy();
        let articles = real_articles();
        let facts = MapFacts::new();
        let rules = rules();

        // What a broken release would carry: the second row's range reversed.
        let mut results = real_results();
        let broken = results.priors[1].id.clone();
        let (low, high) = (results.priors[1].low, results.priors[1].high);
        results.priors[1].low = high;
        results.priors[1].high = low;

        let inputs =
            Inputs::from_parts(&catalog, Some(&rules), &policy, &results, &articles, &facts);
        assert_eq!(inputs.priors.len(), results.priors.len() - 1);
        assert!(inputs.priors.iter().all(|prior| prior.id != broken));
        assert_eq!(inputs.priors[0].id, results.priors[0].id);
        assert_eq!(inputs.priors[1].id, results.priors[2].id);
        assert_eq!(inputs.problems.len(), 1);
        assert_eq!(inputs.problems[0].code, ReasonCode::PriorUnreadable);
        assert!(inputs.problems[0].detail.contains(&broken));
    }
}

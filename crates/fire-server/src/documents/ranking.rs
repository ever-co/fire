// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/catalog/models?slot=&intent=&model=&workload=&device=`: the catalog judged for
//! this machine (spec F12, D-F12-27, D-F12-52, D-F12-80).
//!
//! The answer is F06's `Ranking`: every candidate for one slot and one intent, ranked or kept
//! out, each with its memory plan, its speed estimate and every reason. It is what a run plans
//! from, and it is asked for the way a run asks: through `fire_agent::Site::ranking`, which
//! composes the one question the estimator is asked (F09, D-F09-36). **Nothing here fills in a
//! field of that question.** If this module ever built a `RankRequest` itself, the ranking in a
//! browser and the ranking `fire plan` printed could differ, each correct by its own reading.
//!
//! A model the caller names is not part of the question either. It is looked up in the answer,
//! with the two functions a run's pick uses (`Board::best_of_model`, `Board::kept_out_of_model`),
//! so the catalog is ranked the same whether or not a model was named.
//!
//! An intent that ranks nothing is an answer: a `Ranking` with nothing ranked and every
//! candidate kept out with its reasons. It is `200`, never a refusal.
//!
//! # Which machine
//!
//! The machine is the profile the state root holds — `machine/profile.json`, which
//! `fire probe --save` writes — and, when it holds none, a fast probe made now. The server never
//! measures: the quick measurements take seconds, load the machine and write a scratch file,
//! and this server reads. `fire plan --profile <that file>` plans for the same profile, and then
//! the two agree to the last digit.

use fire_agent::{Board, Constraints, Site};
use fire_kb::Kb;
use fire_types::kb::Slot;
use fire_types::{Intent, KbRef, Ranking};
use serde::de::DeserializeOwned;

use crate::documents::class::profile_for_judging;
use crate::documents::kb::kb_error;
use crate::error::{ApiError, Reason};
use crate::view::ReadView;

/// What the query asks: a slot, an intent, and perhaps one model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ask {
    /// The slot to fill.
    pub slot: Slot,
    /// The intent to rank for.
    pub intent: Intent,
    /// Only this model, when one is named.
    pub model: Option<KbRef>,
    /// What the model is for, when it is named (D-F12-52): passed into the question as a run
    /// passes it, and judged by the estimator, which says when the release does not define it.
    pub workload: Option<String>,
    /// The device of the profile to rank for, when it is named (D-F12-80): the one a plan
    /// pinned to it would be made on, checked by the run machine's own function.
    pub device: Option<String>,
}

/// One of the vocabulary's words, read exactly as the shared types spell it.
fn word<T: DeserializeOwned>(value: &str) -> Option<T> {
    serde_json::from_value(serde_json::Value::String(value.to_owned())).ok()
}

/// Whether `value` could be the knowledge base's id of a model: letters, digits, `.`, `_`
/// and `-`. Nothing is decoded, so a `%` or a `+` is simply not an id.
fn is_an_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Whether `value` has the shape of a workload's id: a slug of lower-case letters, digits and
/// `-`. Whether the release defines it is the estimator's to say.
fn is_a_workload(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 48
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// A device's id as the query carries it (D-F12-80): `^[a-z0-9:.#-]{1,128}$`, with `:` and `#`
/// accepted as `%3A` and `%23` — and nothing else decoded, so any other `%` is no id.
fn a_device(value: &str) -> Option<String> {
    let mut decoded = String::with_capacity(value.len());
    let mut rest = value;
    while let Some(at) = rest.find('%') {
        decoded.push_str(&rest[..at]);
        let escape = rest.get(at..at + 3)?;
        decoded.push(if escape.eq_ignore_ascii_case("%3A") {
            ':'
        } else if escape == "%23" {
            '#'
        } else {
            return None;
        });
        rest = &rest[at + 3..];
    }
    decoded.push_str(rest);
    let shaped = !decoded.is_empty()
        && decoded.len() <= 128
        && decoded.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b':' | b'.' | b'#' | b'-')
        });
    shaped.then_some(decoded)
}

/// Reads the query: `slot` and `intent`, each exactly once, and at most one `model`, one
/// `workload` and one `device`.
///
/// Anything else — a missing or repeated parameter, an unknown one, a value that is not a word
/// of the vocabulary — is one refusal, `QUERY_INVALID`, and its sentence repeats nothing that
/// was sent.
pub fn parse(query: Option<&str>) -> Result<Ask, ApiError> {
    let invalid = || ApiError::refused(Reason::QueryInvalid);
    let (mut slot, mut intent, mut model, mut workload) = (None, None, None, None);
    let mut device = None;
    for pair in query.ok_or_else(invalid)?.split('&') {
        let (name, value) = pair.split_once('=').ok_or_else(invalid)?;
        match name {
            "slot" if slot.is_none() => slot = Some(word::<Slot>(value).ok_or_else(invalid)?),
            "intent" if intent.is_none() => {
                intent = Some(word::<Intent>(value).ok_or_else(invalid)?);
            }
            "model" if model.is_none() && is_an_id(value) => model = Some(KbRef::from(value)),
            "workload" if workload.is_none() && is_a_workload(value) => {
                workload = Some(value.to_owned());
            }
            "device" if device.is_none() => device = Some(a_device(value).ok_or_else(invalid)?),
            _ => return Err(invalid()),
        }
    }
    Ok(Ask {
        slot: slot.ok_or_else(invalid)?,
        intent: intent.ok_or_else(invalid)?,
        model,
        workload,
        device,
    })
}

/// A device the profile cannot be ranked on, as a refusal (D-F12-80). The sentence names the
/// profile's devices and never the id that was sent.
fn device_refused(refused: &fire_kb::DeviceRefused) -> ApiError {
    let sentence = match refused {
        fire_kb::DeviceRefused::NoRules => "the release of the knowledge base in use has no rule \
                                            that judges a device, so none can be named"
            .to_owned(),
        fire_kb::DeviceRefused::Unknown { devices, .. } => format!(
            "the saved machine profile has no device by that id; its devices are: {}",
            devices.join(", ")
        ),
        fire_kb::DeviceRefused::NotClaimed { .. } => "the knowledge base counts that card as no \
                                                     device a model runs on"
            .to_owned(),
    };
    ApiError::refused(Reason::DeviceRefused).with_message(sentence)
}

/// The catalog judged for this machine, for what the query asks.
pub fn judged(view: &ReadView, query: Option<&str>) -> Result<Ranking, ApiError> {
    let ask = parse(query)?;
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    let release = kb.release().map_err(|error| kb_error(view, error))?;
    let (profile, _source) = profile_for_judging(view)?;
    // What a setup measured on this machine, as `fire plan` reads it (spec F06, D-F06-40): a
    // view of the catalog ranks as the command does. A document that is not there or cannot
    // be read is no calibration.
    let calibration = fire_state::RelPath::new(fire_state::layout::files::CALIBRATION)
        .ok()
        .and_then(|place| {
            fire_state::StateDir::new(view.root())
                .read_json::<fire_types::calibration::Calibration>(&place)
                .ok()
                .flatten()
        });
    let site = Site::new(release, &profile)
        .calibrated(calibration)
        .on_device(ask.device.as_deref())
        .map_err(|refused| device_refused(&refused))?;

    // The one question, composed by the run machine and answered by the estimator.
    let constraints = Constraints {
        workload: ask.workload.clone(),
        ..Constraints::default()
    };
    let ranking = site.ranking(ask.intent, ask.slot, &constraints);
    let Some(model) = ask.model else {
        return Ok(ranking);
    };
    if site.catalog().entry(model.as_str()).is_none() {
        return Err(ApiError::refused(Reason::ModelNotInCatalog));
    }

    // "Show me this model" is a filter over that one ranking, made with the two lookups a run's
    // pick uses: its best-ranked file, and its files that were kept out.
    let slot = ranking.slot.as_str().to_owned();
    let board = Board::new(vec![ranking]);
    let ranked = board.best_of_model(&slot, &model).cloned();
    let filtered = board
        .kept_out_of_model(&slot, &model)
        .into_iter()
        .cloned()
        .collect();
    let mut answer = board.ranking(&slot).cloned().ok_or_else(ApiError::failed)?;
    answer.ranked = ranked.into_iter().collect();
    answer.filtered = filtered;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_is_a_slot_an_intent_and_perhaps_a_model() {
        let ask = parse(Some("slot=text&intent=balanced")).unwrap();
        assert_eq!(ask.slot, Slot::Text);
        assert_eq!(ask.intent, Intent::Balanced);
        assert_eq!(ask.model, None);

        // In any order, and with a model.
        let ask = parse(Some("model=gemma-4-12b&intent=fastest&slot=text")).unwrap();
        assert_eq!(ask.intent, Intent::Fastest);
        assert_eq!(ask.model, Some(KbRef::from("gemma-4-12b")));

        for intent in ["fastest", "faster", "balanced", "smarter", "smartest"] {
            assert!(parse(Some(&format!("slot=text&intent={intent}"))).is_ok());
        }

        // And with a workload, whose existence is the estimator's to judge (D-F12-52).
        let ask = parse(Some("slot=text&intent=smartest&workload=coding")).unwrap();
        assert_eq!(ask.workload.as_deref(), Some("coding"));
        assert_eq!(
            parse(Some("slot=text&intent=smartest")).unwrap().workload,
            None
        );
    }

    /// D-F12-80: a device's id, with `:` and `#` escaped or not, and nothing else decoded.
    #[test]
    fn a_device_is_read_as_its_id() {
        let asked = |device: &str| {
            parse(Some(&format!("slot=text&intent=balanced&device={device}"))).map(|ask| ask.device)
        };
        assert_eq!(
            asked("gpu%3Apci%3A0000%3Ac1%3A00.0").unwrap().as_deref(),
            Some("gpu:pci:0000:c1:00.0")
        );
        assert_eq!(asked("cpu").unwrap().as_deref(), Some("cpu"));
        assert_eq!(asked("gpu:0%23a").unwrap().as_deref(), Some("gpu:0#a"));
        for refused in ["GPU", "gpu%2F0", "gpu%3", "", "gpu%20x", "a%2523"] {
            assert_eq!(
                asked(refused).unwrap_err().reason(),
                Some("QUERY_INVALID"),
                "{refused}"
            );
        }
        assert!(parse(Some("slot=text&intent=balanced&device=cpu&device=cpu")).is_err());
    }

    #[test]
    fn anything_else_is_one_refusal_that_repeats_nothing() {
        for query in [
            None,
            Some(""),
            Some("slot=text"),
            Some("intent=balanced"),
            Some("slot=text&intent=balanced&intent=fastest"),
            Some("slot=text&slot=text&intent=balanced"),
            Some("slot=text&intent=balanced&model=a&model=b"),
            Some("slot=text&intent=Balanced"),
            Some("slot=TEXT&intent=balanced"),
            Some("slot=text&intent=quickest"),
            Some("slot=text&intent=balanced&verbose=1"),
            Some("slot=text&intent=balanced&"),
            Some("slot=text&intent"),
            Some("slot=text;intent=balanced"),
            Some("slot=text&intent=balanced&model="),
            Some("slot=text&intent=balanced&model=a%2Fb"),
            Some("slot=text&intent=balanced&model=../admin.token"),
            Some("slot=text&intent=balanced&model=a+b"),
            Some("slot=te%78t&intent=balanced"),
            Some("slot=text&intent=balanced&workload="),
            Some("slot=text&intent=balanced&workload=Coding"),
            Some("slot=text&intent=balanced&workload=a&workload=b"),
            Some("slot=text&intent=balanced&workload=../x"),
        ] {
            let refusal = parse(query).unwrap_err();
            assert_eq!(refusal.reason(), Some("QUERY_INVALID"), "{query:?}");
            assert_eq!(refusal.status(), 400);
            if let Some(sent) = query.filter(|sent| sent.len() > 8) {
                assert!(!refusal.message().contains(sent));
            }
        }
    }
}

// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/machine/class`: the hardware class the knowledge base derives for this machine
//! (spec F12, D-F12-29).
//!
//! The document `fire kb class --json` prints, and the one place that writes it: the command
//! calls [`class_of`] and prints what comes back.
//!
//! The class is a judgement of the knowledge base, not a fact of the machine, which is why it
//! is not part of the machine's own document: every name and number in it comes out of the
//! release's class rules, and the same machine is another class under another rule set. So the
//! document says which release and which rule set it was derived with, carries the warnings the
//! derivation raised, and says which reading of the machine it was derived from. It is derived
//! by the call a plan is made with — the knowledge-base client's summary over the profile's
//! facts — so it is the class `fire plan` plans with for the same profile.

use fire_kb::{Kb, SummaryWarning};
use fire_state::{RelPath, StateDir};
use fire_types::kb::Tier;
use fire_types::{MachineProfile, ProbeDepth};
use schemars::JsonSchema;
use serde::Serialize;

use crate::documents::kb::kb_error;
use crate::documents::machine::machine;
use crate::error::{ApiError, ErrorClass};
use crate::route::Reader;
use crate::view::ReadView;

/// Where the saved machine profile is, relative to the state root.
pub(crate) const SAVED_PROFILE: &str = "machine/profile.json";

/// The document of `GET /fire/v1/machine/class` and of `fire kb class --json`.
///
/// The release and the rule set's own version are part of the answer, not decoration: a reader
/// comparing two answers needs to know which rules produced each.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct HardwareClass {
    /// The release of the knowledge base whose rules derived this.
    pub release: u64,
    /// The version the rule set gives itself.
    pub rules_version: u32,
    /// The class, when a rule claims the machine.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hardware_class: Option<String>,
    /// The hardware family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub family: Option<String>,
    /// The tier within the family.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tier: Option<Tier>,
    /// The device the rules choose to run on.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_device_id: Option<String>,
    /// The rule that chose it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub best_device_rule: Option<String>,
    /// The memory a model may use on this machine, in bytes.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usable_model_memory_bytes: Option<u64>,
    /// The rule that gave it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usable_model_memory_rule: Option<String>,
    /// The tags the rules attach to the machine.
    pub tags: Vec<String>,
    /// What the derivation could not settle. A class with a warning behind it is one to distrust.
    pub warnings: Vec<SummaryWarning>,
    /// Which reading of the machine this was derived from.
    pub profile: ProfileSource,
}

/// Where the machine's facts came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProfileSource {
    /// Probed just now, at the named depth.
    Probed {
        /// `fast` or `full`.
        depth: String,
    },
    /// Read from a document `fire probe` wrote earlier.
    File {
        /// Where the document is.
        path: String,
        /// When it was captured.
        captured_at: String,
    },
}

/// Derives the class of `profile` from the release `kb` holds. The one place the document is
/// written: the resource and the command both call it.
pub fn class_of(
    kb: &Kb,
    profile: &MachineProfile,
    source: ProfileSource,
) -> Result<HardwareClass, ApiError> {
    let release = kb.release()?;
    let facts = fire_kb::profile_facts(profile);
    let summary = kb.summary(&facts)?.ok_or_else(|| {
        ApiError::of(
            ErrorClass::Usage,
            format!(
                "release {} ships no class rules, so no class can be derived; Fire holds no \
                 fallback, because a class boundary in Fire is what the knowledge base exists to \
                 avoid",
                release.release()
            ),
        )
    })?;
    Ok(HardwareClass {
        release: release.release(),
        rules_version: summary.rules_version,
        hardware_class: summary.hardware_class.clone(),
        family: summary.family.clone(),
        tier: summary.tier,
        best_device_id: summary.best_device_id.clone(),
        best_device_rule: summary.best_device_rule.clone(),
        usable_model_memory_bytes: summary.usable_model_memory_bytes,
        usable_model_memory_rule: summary.usable_model_memory_rule.clone(),
        tags: summary.tags.clone(),
        warnings: summary.warnings.clone(),
        profile: source,
    })
}

/// The machine a judgement is made for outside a run: the profile the state root holds —
/// `machine/profile.json`, which `fire probe --save` writes — or, when it holds none, a fast
/// probe made now. The server never measures. Both the class and the judged catalog read the
/// machine through this, so they are about the same machine.
pub(crate) fn profile_for_judging(
    view: &ReadView,
) -> Result<(MachineProfile, ProfileSource), ApiError> {
    let saved = RelPath::new(SAVED_PROFILE)?;
    let dir = StateDir::new(view.root());
    if let Some(profile) = dir.read_json::<MachineProfile>(&saved)? {
        let source = ProfileSource::File {
            path: dir.path(&saved).display().to_string(),
            captured_at: profile.captured_at.to_string(),
        };
        return Ok((profile, source));
    }
    let source = ProfileSource::Probed {
        depth: ProbeDepth::Fast.as_str().to_owned(),
    };
    Ok((machine(view)?, source))
}

/// The class of this machine, from the release in the state root.
pub fn class(view: &ReadView) -> Result<HardwareClass, ApiError> {
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    // Asked for before the machine is read: with no release there is no class to derive, and
    // saying so costs less than a probe.
    kb.release().map_err(|error| kb_error(view, error))?;
    let (profile, source) = profile_for_judging(view)?;
    class_of(&kb, &profile, source)
}

/// The reader behind `GET /fire/v1/machine/class`.
pub(crate) struct ClassReader;

impl Reader for ClassReader {
    type Document = HardwareClass;

    fn read(&self, view: &ReadView) -> Result<HardwareClass, ApiError> {
        class(view)
    }
}

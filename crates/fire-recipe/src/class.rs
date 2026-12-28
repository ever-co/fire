// SPDX-License-Identifier: Apache-2.0
//! The safety class and the consent flags, computed by Fire (spec F04, D-F04-7).
//!
//! The knowledge base's validator computed both before the release was signed, and wrote them
//! into the index beside the recipe. Fire computes them again from the recipe itself. The
//! index may agree or be stricter; when it states a lower class than Fire computes, the
//! variant is refused.
//!
//! **An input that is not stated is unknown, and unknown is not "no".** A pin that leaves out
//! `requires_acceptance`, `gated` or `restricted`, a release that states no large-download
//! size, a profile that does not say whether the connection is metered: the flag is not
//! raised, the value stays absent, and [`download_facts`] says "not known" with its code. It
//! is the one function that reads a pin for consent — for the preview, and for the review's
//! download rows alike.

use fire_kb::{FactValue, Facts, Release};
use fire_types::action::{DownloadFacts, DownloadNote};
use fire_types::kb::{ArtifactPin, ConsentFlag, FactPath, Restriction, ThresholdsPolicy};
use fire_types::recipe::{
    ArtifactRef, OsSetting, Recipe, RecipeStep, RecipeVariant, RegistryHive, Rollback, WriteDest,
};
use fire_types::service::{Lifecycle, ServiceDefinition, ServiceScope};
use fire_types::{ActionCode, KbRef, SafetyClass};

use crate::finding::Finding;

/// The fact that says whether the connection is metered, as the probe reports it.
const METERED: &str = "network.metered";

/// The service definition `service` that the release carries for `subject`, through the type
/// that follows the signed schema.
pub(crate) fn definition(
    release: &Release,
    subject: &KbRef,
    service: &KbRef,
) -> Result<ServiceDefinition, String> {
    let entry = release
        .services()
        .items
        .iter()
        .filter(|entry| entry.engine == subject.as_str())
        .find(|entry| {
            entry.service.get("id").and_then(serde_json::Value::as_str) == Some(service.as_str())
        })
        .ok_or_else(|| format!("the release carries no service `{service}` for `{subject}`"))?;
    let document = serde_json::Value::Object(
        entry
            .service
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    serde_json::from_value(document)
        .map_err(|error| format!("the service `{service}` does not read: {error}"))
}

/// The pin a step names by its id.
pub(crate) fn pin<'a>(release: &'a Release, artifact: &ArtifactRef) -> Option<&'a ArtifactPin> {
    match artifact {
        ArtifactRef::Id(id) => release.artifact(id.as_str()).map(|entry| &entry.pin),
        ArtifactRef::Param(_) => None,
    }
}

/// The class of one step: the table of D-F04-7, from the step's kind and its fields.
pub fn step_class(
    step: &RecipeStep,
    subject: &KbRef,
    release: &Release,
) -> Result<SafetyClass, Finding> {
    Ok(match step {
        RecipeStep::Probe(_)
        | RecipeStep::HttpCheck(_)
        | RecipeStep::Ask(_)
        | RecipeStep::Wait(_) => SafetyClass::S0,
        // An image lives in the container runtime's store, outside Fire's root (D-F04-87).
        RecipeStep::Fetch(step)
            if pin(release, &step.artifact).is_some_and(|pin| pin.image.is_some()) =>
        {
            SafetyClass::S2
        }
        // A container that is kept stays in the runtime after the step (D-F04-87).
        RecipeStep::Container(step) if step.run.remove == Some(false) => SafetyClass::S2,
        RecipeStep::Fetch(_)
        | RecipeStep::Unpack(_)
        | RecipeStep::Run(_)
        | RecipeStep::Benchmark(_)
        | RecipeStep::PyEnv(_)
        | RecipeStep::Container(_) => SafetyClass::S1,
        RecipeStep::WriteFile(step) => match step.dest {
            WriteDest::Path(_) => SafetyClass::S1,
            WriteDest::Config(_) => SafetyClass::S2,
        },
        RecipeStep::Service(step) => {
            let definition = definition(release, subject, &step.service)
                .map_err(|why| Finding::invalid(format!("steps.{}.service", step.id), why))?;
            match (definition.lifecycle, definition.scope) {
                (Lifecycle::Managed, _) => SafetyClass::S1,
                (Lifecycle::External, Some(ServiceScope::User)) => SafetyClass::S2,
                // An external service that does not say what controlling it touches is not
                // taken for the gentler of the two.
                (Lifecycle::External, Some(ServiceScope::System) | None) => SafetyClass::S3,
            }
        }
        RecipeStep::Link(_) => SafetyClass::S2,
        RecipeStep::OsSetting(step) => match (step.setting, step.hive) {
            (OsSetting::UserEnv | OsSetting::LaunchdEnv, _)
            | (OsSetting::RegistryValue, Some(RegistryHive::Hkcu)) => SafetyClass::S2,
            _ => SafetyClass::S3,
        },
        RecipeStep::Pkg(_) | RecipeStep::Installer(_) => SafetyClass::S3,
        RecipeStep::Reboot(_) => SafetyClass::S4,
    })
}

/// Every step of a variant, whichever list it is in.
pub(crate) fn every_step(variant: &RecipeVariant) -> impl Iterator<Item = &RecipeStep> {
    let rollback: &[RecipeStep] = match &variant.rollback {
        Rollback::Auto => &[],
        Rollback::Steps(steps) => steps,
    };
    variant.steps.iter().chain(&variant.verify).chain(rollback)
}

/// What Fire computes for one variant.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Classified {
    /// The variant's class: the highest among `steps`, `verify` and `rollback`, or the class
    /// the index states where that one is higher.
    pub safety: SafetyClass,
    /// The consent flags its downloads raise, each once. Empty: it raises none — which, beside
    /// a note in `downloads`, means "none that could be judged".
    pub consent: Vec<ConsentFlag>,
    /// What it downloads, each pin once, in the order its steps fetch them.
    pub downloads: Vec<DownloadFacts>,
}

/// The class and the consent flags of one variant.
///
/// Refused with `SAFETY_CLASS_UNDERSTATED` when the index states a lower class than the one
/// computed here, and with `RECIPE_INVALID` when the release's index states no class for the
/// variant at all: nothing is assumed in its place.
pub fn classify(
    recipe: &Recipe,
    variant: &RecipeVariant,
    release: &Release,
    facts: &dyn Facts,
) -> Result<Classified, Finding> {
    let field = format!("variants.{}", variant.id);
    let mut safety = SafetyClass::S0;
    for step in every_step(variant) {
        let class = step_class(step, &recipe.subject, release)?;
        if class > safety {
            safety = class;
        }
    }
    let stated = release
        .recipe(recipe.id.as_str())
        .and_then(|entry| entry.variant(&variant.id))
        .map(|facts| facts.safety)
        .ok_or_else(|| {
            Finding::invalid(
                &field,
                "the release's index states no class for the variant",
            )
        })?;
    if stated < safety {
        return Err(Finding::new(
            ActionCode::SafetyClassUnderstated,
            field,
            format!(
                "the index states {} and Fire computes {}",
                stated.as_str(),
                safety.as_str()
            ),
        ));
    }
    let safety = stated;

    let mut downloads: Vec<DownloadFacts> = Vec::new();
    for step in every_step(variant) {
        let RecipeStep::Fetch(fetch) = step else {
            continue;
        };
        let Some(pin) = pin(release, &fetch.artifact) else {
            continue;
        };
        if downloads
            .iter()
            .all(|found| found.artifact.as_str() != pin.id)
        {
            downloads.push(download_facts(pin, release, facts));
        }
    }
    let mut consent: Vec<ConsentFlag> = Vec::new();
    for flag in downloads.iter().flat_map(|download| &download.flags) {
        if !consent.contains(flag) {
            consent.push(*flag);
        }
    }
    consent.sort_by_key(|flag| flag_order(*flag));
    Ok(Classified {
        safety,
        consent,
        downloads,
    })
}

/// The order flags are listed in: the knowledge base's own.
const fn flag_order(flag: ConsentFlag) -> u8 {
    match flag {
        ConsentFlag::Licence => 0,
        ConsentFlag::LargeDownload => 1,
        ConsentFlag::MeteredNetwork => 2,
        ConsentFlag::RestrictedLicence => 3,
        ConsentFlag::UntestedModel => 4,
    }
}

/// What one pin means for a download: its flags, and what is not known about it.
///
/// - `licence` when the pin states `requires_acceptance: true`;
/// - `large_download` when the pin's `bytes` is at or above the release's
///   `thresholds.large_download_bytes`;
/// - `metered_network` when the profile says the connection is metered;
/// - `restricted_licence` when the pin states a `restricted` that is anything but `none`.
///
/// Each input that is not stated leaves its flag unraised, its value absent — never `false` —
/// and a note. A `restricted` the pin states in a word this build does not know raises the
/// flag, because it is stated and is not `none`; the typed value is then absent **without**
/// the "not stated" note, since it was stated.
pub fn download_facts(pin: &ArtifactPin, release: &Release, facts: &dyn Facts) -> DownloadFacts {
    let mut flags = Vec::new();
    let mut notes = Vec::new();

    match pin.requires_acceptance {
        Some(true) => flags.push(ConsentFlag::Licence),
        Some(false) => {}
        None => notes.push(DownloadNote::AcceptanceNotStated),
    }
    if pin.gated.is_none() {
        notes.push(DownloadNote::GatedNotStated);
    }
    let restricted = pin.restricted.as_deref().and_then(|stated| {
        serde_json::from_value::<Restriction>(serde_json::Value::from(stated)).ok()
    });
    let restricts = match (&pin.restricted, restricted) {
        (None, _) => {
            notes.push(DownloadNote::RestrictionNotStated);
            false
        }
        (Some(_), Some(Restriction::None)) => false,
        (Some(_), _) => true,
    };

    let large = release
        .policy()
        .thresholds
        .as_ref()
        .and_then(|block| ThresholdsPolicy::from_open(block).ok())
        .and_then(|thresholds| thresholds.large_download_bytes);
    match large {
        Some(threshold) if pin.bytes >= threshold => flags.push(ConsentFlag::LargeDownload),
        Some(_) => {}
        None => notes.push(DownloadNote::LargeDownloadSizeNotStated),
    }

    let metered = METERED
        .parse::<FactPath>()
        .ok()
        .and_then(|path| facts.fact(&path));
    match metered {
        Some(FactValue::Bool(true)) => flags.push(ConsentFlag::MeteredNetwork),
        Some(FactValue::Bool(false)) => {}
        _ => notes.push(DownloadNote::MeteredNotKnown),
    }
    if restricts {
        flags.push(ConsentFlag::RestrictedLicence);
    }
    // A build of a model nobody has run: its pin's id is the one Fire gives it (spec F05,
    // D-F05-41).
    if fire_types::is_untested_pin(&pin.id) {
        flags.push(ConsentFlag::UntestedModel);
    }

    DownloadFacts {
        artifact: KbRef::from(pin.id.as_str()),
        bytes: pin.bytes,
        flags,
        requires_acceptance: pin.requires_acceptance,
        gated: pin.gated,
        restricted,
        notes,
        found: None,
    }
}

/// [`download_facts`] of a pin the plan adopts from a file found on this machine (spec F05,
/// D-F05-45, D-F05-46): no download, so neither `large_download` nor `metered_network` is asked
/// for it, and what is not known of either is not noted. The licence's terms, its restriction and
/// a build nobody has run are the build's, wherever its bytes are: those flags stay.
pub fn found_facts(mut facts: DownloadFacts, found: &fire_types::FoundSource) -> DownloadFacts {
    facts.flags.retain(|flag| {
        !matches!(
            flag,
            ConsentFlag::LargeDownload | ConsentFlag::MeteredNetwork
        )
    });
    facts.notes.retain(|note| {
        !matches!(
            note,
            DownloadNote::LargeDownloadSizeNotStated | DownloadNote::MeteredNotKnown
        )
    });
    facts.found = Some(found.clone());
    facts
}

/// Whether an action can make the run wait for a restart, or for a new sign-in (spec F04,
/// D-F04-78, D-F04-111): a `reboot`; an installer that declares exit codes asking for one; a
/// kernel module's option, a boot parameter and a group's member, which take effect only then.
/// The plan counts these, and the executor starts no list holding one without a way to wait.
pub fn may_restart(body: &fire_types::action::ActionBody) -> bool {
    use fire_types::action::ActionBody;
    use fire_types::recipe::OsSetting;
    match body {
        ActionBody::Reboot { .. } => true,
        ActionBody::Installer { exit_codes, .. } => !exit_codes.reboot_required.is_empty(),
        ActionBody::OsSetting { setting, .. } => matches!(
            setting,
            OsSetting::KernelModuleOption | OsSetting::BootParam | OsSetting::GroupMember
        ),
        _ => false,
    }
}

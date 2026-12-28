// SPDX-License-Identifier: Apache-2.0
//! Approval by policy (spec F19, D-F19-11, `AR-F09-F19-1`): `risky_steps: auto` approves the list
//! a review holds — at `REVIEW`, and only what a review would have shown.
//!
//! "Automatic" means no click, never "anything". The policy approves the action list of a plan made
//! from signed, reviewed recipes; the plan was made at the policy's grant (S3, or S4 when a restart
//! is part of what was agreed); every action is still checked by the helper that carries it out
//! (spec F04, D-F04-75). A list the policy cannot approve stops at `REVIEW` with 16 and the reason
//! that says what the policy lacks.

use fire_kb::Release;
use fire_types::attachment::EffectivePolicy;
use fire_types::kb::ConsentFlag;
use fire_types::recipe::ProvenanceStatus;
use fire_types::{
    ActionCode, Approval, ApprovalPolicy, ApprovedBy, AttachmentId, KbRef, RebootPolicy,
    RiskySteps, SafetyClass, Timestamp,
};
use serde::{Deserialize, Serialize};

use crate::execute::Refused;

/// The class a policy of `risky_steps: auto` grants (D-F19-11): S3, and S4 when the restarts
/// are Fire's or the controller's. `None`: the policy approves nothing, a person does.
pub fn policy_grant(policy: &EffectivePolicy) -> Option<SafetyClass> {
    if policy.risky_steps.value != RiskySteps::Auto {
        return None;
    }
    Some(match policy.reboot.value {
        RebootPolicy::Immediate | RebootPolicy::Delegate => SafetyClass::S4,
        RebootPolicy::Ask => SafetyClass::S3,
    })
}

/// Whether the policy gives `flag` (D-F19-11, D-F19-13): a large download and a metered
/// network always under `auto`; a licence when the policy accepts plain licences; a restricted
/// licence only when it lists restrictions — a model whose restriction it does not list was kept
/// out of the plan by the ranking (`LICENCE_NOT_ENABLED`), so what is planned carries only listed
/// ones.
pub fn policy_gives(policy: &EffectivePolicy, flag: ConsentFlag) -> bool {
    match flag {
        ConsentFlag::LargeDownload | ConsentFlag::MeteredNetwork => true,
        ConsentFlag::Licence => policy.licences.value.accept,
        ConsentFlag::RestrictedLicence => !policy.licences.value.restrictions.is_empty(),
        // A model nobody has run is installed only when a person says so (spec F05,
        // D-F05-41; F09, D-F09-142): no policy, however it was set, gives this.
        ConsentFlag::UntestedModel => false,
    }
}

/// An action, or a step, of a variant nobody has verified (spec F19, D-F19-78): its number, its
/// recipe and variant, and the variant's provenance as the signed release states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct Unverified {
    /// Its number: an action's in a list of actions, or a step's among a plan's steps, as the
    /// policy was asked of them (D-F19-85). A review keeps steps.
    pub n: u32,
    /// The recipe it comes from.
    pub recipe: KbRef,
    /// The variant.
    pub variant: String,
    /// What the release states of the variant: `derived`. Absent: the release states nothing of
    /// it (it holds no such recipe or variant, or the recipe does not read), which is not
    /// `verified` either.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<ProvenanceStatus>,
}

impl Unverified {
    /// The provenance as a sentence names it.
    pub const fn provenance_said(&self) -> &'static str {
        match self.provenance {
            Some(ProvenanceStatus::Derived) => "derived",
            Some(ProvenanceStatus::Verified) => "verified",
            None => "not stated by the release",
        }
    }
}

/// What the numbers handed to a policy count (spec F19, D-F19-85): the actions of a list, as
/// `fire setup` asks it, or the steps of a plan, as the local API's host asks it. Its sentences
/// name each by that word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Numbered {
    /// The actions of the list a run carries out.
    Actions,
    /// The steps of a plan.
    Steps,
}

impl Numbered {
    /// The word a sentence names one by.
    pub const fn noun(self) -> &'static str {
        match self {
            Self::Actions => "action",
            Self::Steps => "step",
        }
    }
}

/// What a policy that approves by itself said of a plan it did not approve (spec F19,
/// D-F19-85), as a run's review keeps it so that the setup page shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PolicyRefusal {
    /// The refusal's code: `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` or `ACTIONS_CHANGED`.
    pub code: ActionCode,
    /// The policy's sentence. Fire's own words.
    pub detail: String,
    /// Each step of class S3 or S4 whose variant nobody has verified, which no policy approves
    /// (D-F19-78), as the plan's own release states it (D-F19-83), in the plan's order. Empty:
    /// the plan has none, or its release could not be read for it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unverified: Vec<Unverified>,
}

/// The refusal a review keeps (D-F19-85): `refused`, with those of `unverified` that `classes`
/// gives class S3 or S4, the ones a policy never approves whatever its grant.
pub fn refusal_of(
    refused: &Refused,
    classes: &[(u32, SafetyClass)],
    unverified: &[Unverified],
) -> PolicyRefusal {
    PolicyRefusal {
        code: refused.code,
        detail: refused.detail.clone(),
        unverified: unverified
            .iter()
            .filter(|one| risky(classes, one.n))
            .cloned()
            .collect(),
    }
}

/// Whether the action or step numbered `n` is of class S3 or S4 in `classes`.
fn risky(classes: &[(u32, SafetyClass)], n: u32) -> bool {
    classes
        .iter()
        .any(|(at, class)| *at == n && *class >= SafetyClass::S3)
}

/// The actions of `steps` — each action's number, recipe and variant — whose variant `release`
/// does not state as `verified` (D-F19-78, D-F19-83). A built-in action, which has no variant, is
/// not one. A recipe or a variant the release does not hold, or a recipe that does not read, is
/// one: what nobody can show was verified is not.
pub fn unverified<'s>(
    release: &Release,
    steps: impl IntoIterator<Item = (u32, &'s KbRef, Option<&'s str>)>,
) -> Vec<Unverified> {
    steps
        .into_iter()
        .filter_map(|(n, recipe, variant)| {
            let variant = variant?;
            let status = release
                .recipe(recipe.as_str())
                .and_then(|entry| fire_recipe::read(entry).ok())
                .and_then(|read| {
                    read.variants
                        .iter()
                        .find(|found| found.id == variant)
                        .map(|found| found.provenance.status)
                });
            if status == Some(ProvenanceStatus::Verified) {
                return None;
            }
            Some(Unverified {
                n,
                recipe: recipe.clone(),
                variant: variant.to_owned(),
                provenance: status,
            })
        })
        .collect()
}

/// [`unverified`] for a list planned on release `planned_on` of the knowledge base (D-F19-83):
/// what a variant rests on is read from the release the plan was made with, and no other. A
/// release in use that is not that one is `ACTIONS_CHANGED`. The plan is stale, a policy
/// approves nothing of it, and planning again does.
///
/// # Errors
///
/// The release in use is not the one the plan was made with.
pub fn unverified_as_planned<'s>(
    release: &Release,
    planned_on: u64,
    steps: impl IntoIterator<Item = (u32, &'s KbRef, Option<&'s str>)>,
) -> Result<Vec<Unverified>, Refused> {
    if release.release() != planned_on {
        return Err(Refused {
            code: ActionCode::ActionsChanged,
            detail: format!(
                "the plan was made on release {planned_on} of the knowledge base and release {} \
                 is in use, so what its variants rest on is not the plan's to read: a policy \
                 approves nothing of it, and planning again does",
                release.release()
            ),
        });
    }
    Ok(unverified(release, steps))
}

/// The attachment a policy came from, for the approval's record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PolicyOrigin {
    /// The attachment, when any part of the policy is its.
    pub attachment_id: Option<AttachmentId>,
    /// Its revision.
    pub revision: Option<u64>,
}

/// Approves a list — each action's number and class — by `policy`, or says why it cannot
/// (D-F19-11): every action's class within the policy's grant (`CLASS_NOT_ALLOWED` otherwise),
/// no action of class S3 or S4 from a variant nobody has verified (D-F19-78; `unverified`, from
/// [`unverified`]; `CONSENT_MISSING` otherwise, naming the action, its recipe and the
/// provenance), every consent the list — and what an alternate the review listed — needs given
/// by the policy (`CONSENT_MISSING` otherwise). The approval records `by: policy`, the grant, the
/// consents and the attachment's id and revision. `numbered` says whether the numbers are of a
/// list's actions or of a plan's steps, and the sentences name them so (D-F19-85).
pub fn approve_by_policy(
    numbered: Numbered,
    classes: &[(u32, SafetyClass)],
    needed: &[ConsentFlag],
    unverified: &[Unverified],
    policy: &EffectivePolicy,
    origin: PolicyOrigin,
    at: Timestamp,
) -> Result<Approval, Refused> {
    let Some(grant) = policy_grant(policy) else {
        return Err(Refused {
            code: ActionCode::ConsentMissing,
            detail: "the plan is not approved, and the policy in force asks for each risky step"
                .to_owned(),
        });
    };
    if let Some((n, class)) = classes.iter().find(|(_, class)| *class > grant) {
        return Err(Refused {
            code: ActionCode::ClassNotAllowed,
            detail: format!(
                "{} {n} is of class {class:?}, above the {grant:?} the policy grants{}",
                numbered.noun(),
                if grant < SafetyClass::S4 {
                    "; a restart is agreed with `reboot: self` or `delegate`"
                } else {
                    ""
                }
            ),
        });
    }
    // A system change nobody has verified is a person's to approve, whatever the grant.
    if let Some(step) = unverified.iter().find(|step| risky(classes, step.n)) {
        return Err(Refused {
            code: ActionCode::ConsentMissing,
            detail: format!(
                "{} {} comes from the variant `{}` of `{}`, whose provenance is {}, and a policy \
                 approves no system change nobody has verified: a person approves it at the \
                 review",
                numbered.noun(),
                step.n,
                step.variant,
                step.recipe,
                step.provenance_said()
            ),
        });
    }
    if let Some(flag) = needed.iter().find(|flag| !policy_gives(policy, **flag)) {
        return Err(Refused {
            code: ActionCode::ConsentMissing,
            detail: format!(
                "the plan needs the consent `{}`, which the policy in force does not give{}",
                flag.as_str(),
                match flag {
                    ConsentFlag::Licence => ": `licences.accept` gives it",
                    ConsentFlag::RestrictedLicence => ": `licences.restrictions` gives it",
                    ConsentFlag::UntestedModel => {
                        ": no policy gives it; a person approves a model nobody has run"
                    }
                    _ => "",
                }
            ),
        });
    }
    let mut consent = needed.to_vec();
    consent.sort_unstable_by_key(|flag| flag.as_str());
    consent.dedup();
    Ok(Approval {
        by: ApprovedBy::Policy,
        at,
        max_class: Some(grant),
        consent,
        policy: Some(ApprovalPolicy {
            attachment_id: origin.attachment_id,
            revision: origin.revision,
        }),
    })
}

/// Where a policy came from (D-F19-4): the attachment's id and revision while the machine is
/// attached, nothing otherwise — the person's own settings.
pub fn origin_of(attachment: Option<&fire_types::Attachment>) -> PolicyOrigin {
    PolicyOrigin {
        attachment_id: attachment.map(|a| a.attachment_id),
        revision: attachment.map(|a| a.revision),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::attachment::{ControllerPolicy, LicencePolicy, UpdatesPolicy};
    use fire_types::kb::model::Restriction;
    use fire_types::{AttachmentId, Config, MachineId};

    fn attached(policy: ControllerPolicy) -> fire_types::Attachment {
        let now = Timestamp::now();
        fire_types::Attachment {
            schema_version: 1,
            attachment_id: AttachmentId::generate(),
            machine_id: MachineId::generate(),
            controller: fire_types::attachment::Controller {
                name: "c".to_owned(),
            },
            labels: fire_types::attachment::Labels::new(),
            policy,
            telemetry_to_controller: true,
            listen_extra: None,
            controller_token_sha256: "ab".repeat(32).parse().unwrap(),
            attached_at: now,
            changed_at: now,
            changed_by: fire_types::ActedBy::Admin,
            revision: 4,
            extra: std::collections::BTreeMap::new(),
        }
    }

    fn effective(policy: ControllerPolicy) -> (EffectivePolicy, fire_types::Attachment) {
        let attachment = attached(policy);
        (
            fire_types::effective_policy(&Config::default(), Some(&attachment)),
            attachment,
        )
    }

    /// A-F19-8: under `auto` the grant is S3, S4 with `reboot: self` or `delegate`; a list
    /// within it is approved `by: policy` with the grant, the consents and the attachment.
    #[test]
    fn auto_approves_what_a_review_would_show_and_records_the_attachment() {
        let (policy, attachment) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            ..ControllerPolicy::default()
        });
        assert_eq!(policy_grant(&policy), Some(SafetyClass::S3));
        let approval = approve_by_policy(
            Numbered::Actions,
            &[(1, SafetyClass::S1), (2, SafetyClass::S3)],
            &[ConsentFlag::MeteredNetwork, ConsentFlag::LargeDownload],
            &[],
            &policy,
            origin_of(Some(&attachment)),
            Timestamp::now(),
        )
        .unwrap();
        assert_eq!(approval.by, ApprovedBy::Policy);
        assert_eq!(approval.max_class, Some(SafetyClass::S3));
        assert_eq!(
            approval.consent,
            [ConsentFlag::LargeDownload, ConsentFlag::MeteredNetwork]
        );
        let recorded = approval.policy.unwrap();
        assert_eq!(recorded.attachment_id, Some(attachment.attachment_id));
        assert_eq!(recorded.revision, Some(4));

        // An S4 action needs a restart that was agreed.
        let refused = approve_by_policy(
            Numbered::Actions,
            &[(3, SafetyClass::S4)],
            &[],
            &[],
            &policy,
            origin_of(Some(&attachment)),
            Timestamp::now(),
        )
        .unwrap_err();
        assert_eq!(refused.code, ActionCode::ClassNotAllowed);
        for reboot in [RebootPolicy::Immediate, RebootPolicy::Delegate] {
            let (policy, _) = effective(ControllerPolicy {
                risky_steps: Some(RiskySteps::Auto),
                reboot: Some(reboot),
                ..ControllerPolicy::default()
            });
            assert_eq!(policy_grant(&policy), Some(SafetyClass::S4));
            assert!(
                approve_by_policy(
                    Numbered::Actions,
                    &[(3, SafetyClass::S4)],
                    &[],
                    &[],
                    &policy,
                    origin_of(None),
                    Timestamp::now()
                )
                .is_ok()
            );
        }
    }

    /// A-F19-41 (D-F19-78): under `auto`, an S3 or S4 action of a variant nobody has verified
    /// is a person's to approve, and the reason names the action, its recipe and the
    /// provenance; the same list with the variant verified is approved `by: policy`; a derived
    /// variant of class S1 or S2 is approved as before.
    #[test]
    fn auto_approves_no_system_change_nobody_has_verified() {
        let (policy, _) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            reboot: Some(RebootPolicy::Immediate),
            ..ControllerPolicy::default()
        });
        let derived = |n: u32| Unverified {
            n,
            recipe: KbRef::from("driver.example/install"),
            variant: "linux".to_owned(),
            provenance: Some(ProvenanceStatus::Derived),
        };
        let approve = |classes: &[(u32, SafetyClass)], unverified: &[Unverified]| {
            approve_by_policy(
                Numbered::Actions,
                classes,
                &[],
                unverified,
                &policy,
                origin_of(None),
                Timestamp::now(),
            )
        };
        for class in [SafetyClass::S3, SafetyClass::S4] {
            let refused = approve(&[(1, SafetyClass::S1), (2, class)], &[derived(2)]).unwrap_err();
            assert_eq!(refused.code, ActionCode::ConsentMissing);
            for said in ["action 2", "`linux`", "`driver.example/install`", "derived"] {
                assert!(refused.detail.contains(said), "{}", refused.detail);
            }
            let approval = approve(&[(1, SafetyClass::S1), (2, class)], &[]).unwrap();
            assert_eq!(approval.by, ApprovedBy::Policy);
        }
        for class in [SafetyClass::S1, SafetyClass::S2] {
            assert!(approve(&[(2, class)], &[derived(2)]).is_ok(), "{class:?}");
        }
    }

    /// D-F19-85: asked of a plan's steps, the policy's sentences count steps. The refusal a
    /// review keeps holds the code, the sentence, and only the S3 or S4 steps of variants nobody
    /// has verified, each with its recipe, variant and the release's word for its provenance.
    #[test]
    fn a_refusal_keeps_the_risky_steps_it_left_and_counts_what_it_was_asked_of() {
        let (policy, _) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            reboot: Some(RebootPolicy::Delegate),
            ..ControllerPolicy::default()
        });
        let unverified = |n: u32, provenance: Option<ProvenanceStatus>| Unverified {
            n,
            recipe: KbRef::from("engine.example/install"),
            variant: format!("v{n}"),
            provenance,
        };
        let classes = [
            (1, SafetyClass::S1),
            (2, SafetyClass::S4),
            (3, SafetyClass::S3),
        ];
        let listed = [
            unverified(1, Some(ProvenanceStatus::Derived)),
            unverified(2, Some(ProvenanceStatus::Derived)),
            unverified(3, None),
        ];
        let refused = approve_by_policy(
            Numbered::Steps,
            &classes,
            &[],
            &listed,
            &policy,
            origin_of(None),
            Timestamp::now(),
        )
        .unwrap_err();
        assert_eq!(refused.code, ActionCode::ConsentMissing);
        assert!(
            refused
                .detail
                .starts_with("step 2 comes from the variant `v2` of `engine.example/install`"),
            "{}",
            refused.detail
        );
        let kept = refusal_of(&refused, &classes, &listed);
        assert_eq!(
            (kept.code, kept.detail.as_str()),
            (ActionCode::ConsentMissing, refused.detail.as_str())
        );
        assert_eq!(kept.unverified, [listed[1].clone(), listed[2].clone()]);
        // As a review keeps it: the provenance is the release's word, absent where it states none.
        let written = serde_json::to_value(&kept).unwrap();
        assert_eq!(written["code"], "CONSENT_MISSING");
        assert_eq!(
            written["unverified"][0],
            serde_json::json!({
                "n": 2, "recipe": "engine.example/install", "variant": "v2", "provenance": "derived"
            })
        );
        assert!(
            written["unverified"][1].get("provenance").is_none(),
            "{written}"
        );
        assert_eq!(
            serde_json::from_value::<PolicyRefusal>(written).unwrap(),
            kept
        );

        // A class above the grant is said of a step too, and a refusal with nothing unverified
        // names no step.
        let (at_s3, _) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            ..ControllerPolicy::default()
        });
        let above = approve_by_policy(
            Numbered::Steps,
            &classes,
            &[],
            &[],
            &at_s3,
            origin_of(None),
            Timestamp::now(),
        )
        .unwrap_err();
        assert_eq!(above.code, ActionCode::ClassNotAllowed);
        assert!(
            above.detail.starts_with("step 2 is of class S4"),
            "{}",
            above.detail
        );
        assert_eq!(
            refusal_of(&above, &classes, &[]).unverified,
            Vec::<Unverified>::new()
        );
    }

    /// Spec F05, D-F05-41: `untested_model` is given by no policy, the most open one included.
    #[test]
    fn no_policy_gives_the_consent_for_a_model_nobody_has_run() {
        let (policy, attachment) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            reboot: Some(RebootPolicy::Immediate),
            licences: Some(LicencePolicy {
                accept: true,
                restrictions: vec![
                    Restriction::NonCommercial,
                    Restriction::RevenueCapped,
                    Restriction::Territorial,
                ],
            }),
            ..ControllerPolicy::default()
        });
        for flag in [
            ConsentFlag::Licence,
            ConsentFlag::LargeDownload,
            ConsentFlag::MeteredNetwork,
            ConsentFlag::RestrictedLicence,
        ] {
            assert!(policy_gives(&policy, flag), "{flag:?}");
        }
        assert!(!policy_gives(&policy, ConsentFlag::UntestedModel));
        let refused = approve_by_policy(
            Numbered::Actions,
            &[(1, SafetyClass::S1)],
            &[ConsentFlag::LargeDownload, ConsentFlag::UntestedModel],
            &[],
            &policy,
            origin_of(Some(&attachment)),
            Timestamp::now(),
        )
        .unwrap_err();
        assert_eq!(refused.code, ActionCode::ConsentMissing);
        assert!(
            refused.detail.contains("untested_model"),
            "{}",
            refused.detail
        );
        assert!(
            refused.detail.contains("a person approves"),
            "{}",
            refused.detail
        );
    }

    /// A-F19-8, A-F19-10: a consent the policy lacks stops the run with `CONSENT_MISSING`; a
    /// licence only with `accept`, a restricted licence only with a listed restriction; `ask`
    /// approves nothing.
    #[test]
    fn a_consent_the_policy_lacks_is_missing_and_ask_approves_nothing() {
        let (bare, _) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            ..ControllerPolicy::default()
        });
        for flag in [ConsentFlag::Licence, ConsentFlag::RestrictedLicence] {
            let refused = approve_by_policy(
                Numbered::Actions,
                &[],
                &[flag],
                &[],
                &bare,
                origin_of(None),
                Timestamp::now(),
            )
            .unwrap_err();
            assert_eq!(refused.code, ActionCode::ConsentMissing, "{flag:?}");
            assert!(refused.detail.contains(flag.as_str()));
        }
        let (licensed, _) = effective(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            licences: Some(LicencePolicy {
                accept: true,
                restrictions: vec![Restriction::NonCommercial],
            }),
            updates: Some(UpdatesPolicy::Managed),
            ..ControllerPolicy::default()
        });
        assert!(
            approve_by_policy(
                Numbered::Actions,
                &[],
                &[ConsentFlag::Licence, ConsentFlag::RestrictedLicence],
                &[],
                &licensed,
                origin_of(None),
                Timestamp::now()
            )
            .is_ok()
        );
        let (ask, _) = effective(ControllerPolicy::default());
        assert_eq!(policy_grant(&ask), None);
        assert!(
            approve_by_policy(
                Numbered::Actions,
                &[],
                &[],
                &[],
                &ask,
                origin_of(None),
                Timestamp::now()
            )
            .is_err()
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Derived machine profiles (spec F09, D-F09-31).
//!
//! The project has one real machine and three written profiles. The gate needs fifteen. Rather
//! than write eleven more documents by hand — each a fresh chance to invent a field the probe
//! never reports — a further profile is **derived**: one of F02's profiles, with a short list of
//! stated facts changed, and a sentence for each saying why.
//!
//! A derivation can only change a fact its base already states. It cannot add a field, so it
//! cannot disagree with the probe about what a profile looks like; and the result must still
//! parse as F02's own `MachineProfile`, so it cannot disagree about a value's type either. What a
//! derived profile is never is evidence about hardware: it is a planning fixture, and its own
//! file says which facts are not the base's.

use fire_types::MachineProfile;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// Why a derivation could not be applied.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum DeriveError {
    /// The derivation changes a fact its base does not state.
    #[error("`{name}` changes `{fact}`, which its base profile `{base}` does not state")]
    FactNotStated {
        /// The derivation.
        name: String,
        /// The base profile.
        base: String,
        /// The JSON pointer that was not found.
        fact: String,
    },
    /// The derivation sets a fact to the value it already has.
    #[error("`{name}` sets `{fact}` to the value its base already has, which derives nothing")]
    ChangesNothing {
        /// The derivation.
        name: String,
        /// The JSON pointer.
        fact: String,
    },
    /// The derivation gives no reason for the profile or for one of its changes.
    #[error("`{name}` does not say why{}", .fact.as_ref().map(|fact| format!(" it changes `{fact}`")).unwrap_or_default())]
    NoReason {
        /// The derivation.
        name: String,
        /// The change with no reason, or none when the profile itself has no reason.
        fact: Option<String>,
    },
    /// The derivation changes nothing at all.
    #[error("`{name}` lists no change")]
    NoChanges {
        /// The derivation.
        name: String,
    },
    /// The result is not a machine profile any more.
    #[error("`{name}` is not a machine profile after its changes: {reason}")]
    NotAProfile {
        /// The derivation.
        name: String,
        /// What the type refused.
        reason: String,
    },
}

/// One stated fact, changed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Change {
    /// The fact, as a JSON pointer into the profile.
    pub fact: String,
    /// Its value in the derived profile.
    pub to: Value,
    /// Why it was changed.
    pub why: String,
}

/// A profile derived from one of F02's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Derivation {
    /// The derived profile's name.
    pub name: String,
    /// The name of the profile it is derived from.
    pub base: String,
    /// What machine it stands for and why the gate needs it.
    pub why: String,
    /// The facts that differ from the base, each with its reason.
    pub changes: Vec<Change>,
}

impl Derivation {
    /// Applies the changes to the base document and returns the derived document.
    ///
    /// The profile's hash is replaced by the digest of the derived document, so no two profiles
    /// of the harness share one. It is a fixture's identity; it is not F02's hardware
    /// fingerprint, which only the probe computes. A summary derived for the base is dropped:
    /// the class rules have to be asked again about the machine as it now is.
    pub fn apply(&self, base: &Value) -> Result<Value, DeriveError> {
        if self.why.trim().is_empty() {
            return Err(DeriveError::NoReason {
                name: self.name.clone(),
                fact: None,
            });
        }
        if self.changes.is_empty() {
            return Err(DeriveError::NoChanges {
                name: self.name.clone(),
            });
        }
        let mut derived = base.clone();
        for change in &self.changes {
            if change.why.trim().is_empty() {
                return Err(DeriveError::NoReason {
                    name: self.name.clone(),
                    fact: Some(change.fact.clone()),
                });
            }
            let Some(stated) = derived.pointer_mut(&change.fact) else {
                return Err(DeriveError::FactNotStated {
                    name: self.name.clone(),
                    base: self.base.clone(),
                    fact: change.fact.clone(),
                });
            };
            if *stated == change.to {
                return Err(DeriveError::ChangesNothing {
                    name: self.name.clone(),
                    fact: change.fact.clone(),
                });
            }
            *stated = change.to.clone();
        }
        if let Some(fields) = derived.as_object_mut() {
            fields.remove("summary");
            fields.remove("profile_hash");
            let digest = digest(&Value::Object(fields.clone()));
            fields.insert("profile_hash".to_owned(), Value::String(digest));
        }
        Ok(derived)
    }

    /// The note that stands beside the derived profile: what it is derived from, every fact
    /// that was changed, and why. Written from the derivation and from nothing else, so the note
    /// and the profile cannot say different things.
    pub fn note(&self) -> String {
        use std::fmt::Write as _;
        let mut note = format!(
            "# {name}.json\n\n**Derived** from `{base}.json` by changing the facts listed below, and \
             nothing else. It is a planning\nfixture and **never evidence about hardware**: \
             everything that is not listed is the base's, the names of\nits devices included.\n\n\
             {why}\n\n| Fact | Value here | Why |\n|---|---|---|\n",
            name = self.name,
            base = self.base,
            why = self.why,
        );
        for change in &self.changes {
            let _ = writeln!(
                note,
                "| `{}` | `{}` | {} |",
                change.fact,
                change.to.to_string().replace('|', "\\|"),
                change.why.replace('|', "\\|")
            );
        }
        let _ = write!(
            note,
            "\nThe profile's hash is the digest of this document, so that no two fixtures share \
             one; it is not the probe's\nhardware fingerprint. The base's derived summary is \
             dropped: the class is worked out again by the\nrelease's own rules.\n\nDo not edit \
             this file or the profile. Change `{name}.derived.json` and write both again with\n\
             `cargo run -p fire-eval --example fixtures -- write <this eval folder>` in the Fire \
             repository.\n",
            name = self.name,
        );
        note
    }

    /// The derived profile, as F02's own type.
    pub fn profile(&self, base: &Value) -> Result<MachineProfile, DeriveError> {
        let derived = self.apply(base)?;
        serde_json::from_value(derived).map_err(|error| DeriveError::NotAProfile {
            name: self.name.clone(),
            reason: error.to_string(),
        })
    }
}

/// The lower-case hexadecimal SHA-256 of a document. `serde_json` writes an object's keys in
/// order, so the same facts always give the same digest.
fn digest(document: &Value) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(document.to_string().as_bytes()) {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base() -> Value {
        json!({
            "profile_hash": "aa",
            "memory": { "total_bytes": 8, "available_bytes": 2 },
            "gpus": [{ "id": "gpu:one", "vram_total_bytes": 4 }],
            "summary": { "hardware_class": "example.s" }
        })
    }

    fn derivation(changes: Vec<Change>) -> Derivation {
        Derivation {
            name: "bigger".to_owned(),
            base: "small".to_owned(),
            why: "A machine with twice the memory.".to_owned(),
            changes,
        }
    }

    fn change(fact: &str, to: Value) -> Change {
        Change {
            fact: fact.to_owned(),
            to,
            why: "It has more.".to_owned(),
        }
    }

    #[test]
    fn a_stated_fact_is_changed_and_everything_else_is_the_bases() {
        let derived = derivation(vec![
            change("/memory/total_bytes", json!(16)),
            change("/gpus/0/vram_total_bytes", json!(8)),
        ])
        .apply(&base())
        .unwrap();
        assert_eq!(derived["memory"]["total_bytes"], json!(16));
        assert_eq!(derived["memory"]["available_bytes"], json!(2));
        assert_eq!(derived["gpus"][0]["vram_total_bytes"], json!(8));
        assert_eq!(derived["gpus"][0]["id"], json!("gpu:one"));
    }

    #[test]
    fn the_derived_profile_has_its_own_identity_and_no_inherited_summary() {
        let one = derivation(vec![change("/memory/total_bytes", json!(16))])
            .apply(&base())
            .unwrap();
        let two = derivation(vec![change("/memory/total_bytes", json!(32))])
            .apply(&base())
            .unwrap();
        let hash = one["profile_hash"].as_str().unwrap();
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, "aa");
        assert_ne!(one["profile_hash"], two["profile_hash"]);
        assert_eq!(one.get("summary"), None);
    }

    #[test]
    fn a_fact_the_base_does_not_state_cannot_be_changed() {
        let error = derivation(vec![change("/memory/kind", json!("ddr5"))])
            .apply(&base())
            .unwrap_err();
        assert!(
            matches!(error, DeriveError::FactNotStated { ref fact, .. } if fact == "/memory/kind")
        );
        assert!(error.to_string().contains("does not state"));
    }

    #[test]
    fn a_change_that_changes_nothing_or_gives_no_reason_is_refused() {
        assert!(matches!(
            derivation(vec![change("/memory/total_bytes", json!(8))]).apply(&base()),
            Err(DeriveError::ChangesNothing { .. })
        ));
        let mut silent = change("/memory/total_bytes", json!(16));
        silent.why = "  ".to_owned();
        assert!(matches!(
            derivation(vec![silent]).apply(&base()),
            Err(DeriveError::NoReason { fact: Some(_), .. })
        ));
        assert!(matches!(
            derivation(Vec::new()).apply(&base()),
            Err(DeriveError::NoChanges { .. })
        ));
        let mut unexplained = derivation(vec![change("/memory/total_bytes", json!(16))]);
        unexplained.why = String::new();
        assert!(matches!(
            unexplained.apply(&base()),
            Err(DeriveError::NoReason { fact: None, .. })
        ));
    }

    #[test]
    fn a_result_that_is_not_a_profile_is_refused() {
        // The toy base above is not a machine profile at all, which is the point of the check.
        let error = derivation(vec![change("/memory/total_bytes", json!(16))])
            .profile(&base())
            .unwrap_err();
        assert!(matches!(error, DeriveError::NotAProfile { .. }));
    }
}

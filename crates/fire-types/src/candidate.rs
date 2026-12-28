// SPDX-License-Identifier: Apache-2.0
//! What Fire shows of a model nobody has run, and what it keeps of the ones a person named
//! (spec F01, §8; spec F05, D-F05-40 and D-F05-42; spec F03, D-F03-59).
//!
//! The knowledge base's unverified tier is [`crate::kb::candidate`]: lines of data, with no id.
//! This module is Fire's side of it. A person names a tier candidate; Fire **takes** its line
//! ([`TakenCandidates`]), gives each of its builds an id of Fire's own so that the store, the
//! recipes and the plan can name it, and shows it — in a plan, a list or a document — with
//! [`Untested`]: where the file is from, and its licence as the tier states it.
//!
//! Nothing here knows a licence. The classes, the step each asks and every sentence are the
//! release's; this module only puts them side by side.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::candidate::{CandidateBuild, CandidateLine, CandidatesBlock, Gated, LicenceBy};
use crate::kb::manifest::Sha256Hex;
use crate::kb::model::{Commercial, LicenceClass, Restriction};
use crate::kb::policy::{LicenceUi, LicencesPolicy};
use crate::kb::vocab::ConsentFlag;
use crate::{KbRef, Timestamp};

/// What the id of a tier candidate's build begins with. The rest is the repository's eight
/// digits and the build's SHA-256.
pub const UNTESTED_PIN_PREFIX: &str = "candidate.";

/// What the id of a tier candidate's model begins with.
pub const UNTESTED_MODEL_PREFIX: &str = "model.untested.";

/// The id Fire gives a build of a tier candidate: `candidate.<repo8>.<sha256>`, `<repo8>` the
/// first eight digits of the SHA-256 of the repository in lower case.
///
/// Both parts are needed: the hub holds the same file in many repositories (mirrors and
/// re-uploads), each under its own licence, and a pin's licence and the consent it asks are that
/// repository's. An id of the file alone would let one repository's pin stand for another's. The id
/// is the same in every release that holds that build of that repository. It is Fire's own: the
/// knowledge base gives a candidate no id.
pub fn untested_pin_id(repo_sha256: &Sha256Hex, sha256: &Sha256Hex) -> String {
    let repo8 = &repo_sha256.as_str()[..8];
    format!("{UNTESTED_PIN_PREFIX}{repo8}.{sha256}")
}

/// Whether an artifact id is one Fire gave a tier candidate's build: the prefix, eight
/// lower-case digits, a dot, and a SHA-256.
pub fn is_untested_pin(id: &str) -> bool {
    id.strip_prefix(UNTESTED_PIN_PREFIX)
        .and_then(|rest| rest.split_once('.'))
        .is_some_and(|(repo8, sha256)| {
            repo8.len() == 8
                && repo8
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
                && sha256.parse::<Sha256Hex>().is_ok()
        })
}

/// The id Fire gives a tier candidate as a model: `model.untested.<slug>.<eight digits>`.
///
/// The slug is the repository in lower case with every run of other characters as one `-`, so
/// a person can read which repository it is; the eight digits are the first of the SHA-256 of
/// the repository in lower case — the digest the tier's shards are keyed by — so that two
/// repositories whose slugs are the same have two ids. `repo_sha256` is the caller's: this
/// crate computes no digest.
pub fn untested_model_id(repo: &str, repo_sha256: &Sha256Hex) -> String {
    let mut slug = String::new();
    for character in repo.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
        } else if !slug.is_empty() && !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let slug = slug.trim_end_matches('-');
    let digits = &repo_sha256.as_str()[..8];
    if slug.is_empty() {
        format!("{UNTESTED_MODEL_PREFIX}{digits}")
    } else {
        format!("{UNTESTED_MODEL_PREFIX}{slug}.{digits}")
    }
}

/// Whether a model id is one Fire gave a tier candidate.
pub fn is_untested_model(id: &str) -> bool {
    id.starts_with(UNTESTED_MODEL_PREFIX)
}

/// The member of a taken candidate's catalogue entry that names the curated entry its size
/// class was taken from, when it states none (spec F06, D-F06-98).
pub const SIZE_CLASS_FROM: &str = "size_class_from";

/// The member of a taken candidate's catalogue entry that holds the line it was written from.
pub const UNTESTED_LINE: &str = "untested_line";

/// The family a taken candidate is given when it is like no curated model: its own, shared with
/// no curated entry, so that nothing curated is judged with it.
pub const UNTESTED_FAMILY: &str = "family.untested";

/// What a build of the tier that no engine of the release serves is judged with, in place of an
/// engine (spec F09, D-F09-147): it is planned like any other and kept out with
/// `ENGINE_NOT_USABLE`, whose sentence names its format. No article has this id: an engine's
/// is `engine.<slug>`.
pub const NO_ENGINE: &str = "none";

/// Parameters in a billion: an entry states its parameter count in billions.
const PER_BILLION: f64 = 1_000_000_000.0;

impl CandidateLine {
    /// Its parameter count in billions, as a model entry states one. `None`: it states none.
    pub fn params_billions(&self) -> Option<f64> {
        // A parameter count is far below 2^52, so it is exact as a float.
        #[allow(clippy::cast_precision_loss)]
        self.params.map(|count| count as f64 / PER_BILLION)
    }
}

impl TakenCandidate {
    /// The day it was taken, `YYYY-MM-DD`: the one day anything here looked at it.
    pub fn taken_on(&self) -> String {
        let stamp = self.taken_at.to_string();
        stamp.split('T').next().unwrap_or(&stamp).to_owned()
    }
}

/// What a document shows of a tier candidate's build, wherever it shows one: a plan's chosen,
/// ranked and kept-out candidates, the catalogue, a slot's status (spec F12, D-F12-144).
///
/// It is everything that is known of the file and nothing that is not: where it is on the hub
/// at which commit, its size and digest as the hub published them, what it says it was made
/// from, and its licence as the tier states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Untested {
    /// The hub repository, `owner/name`.
    pub repo: String,
    /// The commit its files were read at.
    pub revision: String,
    /// The file's path in the repository.
    pub file: String,
    /// The file's size, as the hub published it.
    pub bytes: u64,
    /// The file's SHA-256, as the hub published it.
    pub sha256: Sha256Hex,
    /// The repository it says it was made from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The curated model it is planned like: its base, or itself, is that model's repository.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub like: Option<KbRef>,
    /// The architecture name its file declares.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<String>,
    /// How often it is downloaded, 0 to 9 on the tier's own scale. An order for a list, never
    /// a score of quality.
    pub popularity: u8,
    /// Whether, and how, the hub gates the repository.
    pub gated: Gated,
    /// The day the tier was read from the hub.
    pub read: String,
    /// Its licence, as the tier states it, with the step its class asks.
    pub licence: UntestedLicence,
}

impl Untested {
    /// What is shown of one build of a line, under one release's block and licences policy.
    pub fn of(
        line: &CandidateLine,
        build: &CandidateBuild,
        block: &CandidatesBlock,
        policy: Option<&LicencesPolicy>,
    ) -> Self {
        Self {
            repo: line.repo.clone(),
            revision: line.revision.clone(),
            file: build.file.clone(),
            bytes: build.bytes,
            sha256: build.sha256.clone(),
            base: line.base.clone(),
            like: line.like.as_deref().map(KbRef::from),
            architecture: line.architecture.clone(),
            popularity: line.popularity,
            gated: line.gated,
            read: block.read.to_string(),
            licence: UntestedLicence::of(line, block, policy),
        }
    }
}

/// The licence of a tier candidate, as it is shown (spec F05, D-F05-42): the tier's own
/// sentence, the uploader's tag, the terms the knowledge base's table gives, what they restrict
/// in its words, and the step the release's policy asks of the class.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UntestedLicence {
    /// What is said of every licence in the tier, word for word as the signed manifest holds
    /// it. Absent in a release from before the sentence: none is then shown, and none made up.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<String>,
    /// The hub's licence tag on the repository, as its uploader set it.
    pub tag: String,
    /// With the tag `other`: the licence the repository's card names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The licence the terms shown are those of.
    pub spdx: String,
    /// Whether commercial use is allowed.
    pub commercial: Commercial,
    /// The licence's class in the release's policy.
    pub class: LicenceClass,
    /// What it restricts, by the name of its class; `none` only for a permissive one.
    pub restricted: Restriction,
    /// What the licence restricts, in the knowledge base's words. Absent on a permissive one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub says: Option<String>,
    /// Present when the terms shown are the model's own and not the tag's, and says what told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub by: Option<LicenceBy>,
    /// The licence of the model the candidate points to, where the tier names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_licence: Option<String>,
    /// The step the class asks before a download. Absent: the release's policy has no row for
    /// the class that this Fire reads, and the candidate is then not offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<LicenceUi>,
    /// The class in a sentence, as the release's policy words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub describe: Option<String>,
    /// The consents the class asks, beside the one every tier candidate asks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub consent: Vec<ConsentFlag>,
    /// The repository's own page, where the licence text is: the tier carries none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
}

impl UntestedLicence {
    /// The block for one line: the tier's words, and the row of the release's policy for the
    /// line's class.
    pub fn of(
        line: &CandidateLine,
        block: &CandidatesBlock,
        policy: Option<&LicencesPolicy>,
    ) -> Self {
        let licence = &line.licence;
        let row = policy.and_then(|policy| {
            policy
                .classes
                .iter()
                .find(|class| class.id == licence.class)
        });
        Self {
            claim: block.claim.clone(),
            tag: licence.tag.clone(),
            name: licence.name.clone(),
            spdx: licence.spdx.clone(),
            commercial: licence.commercial,
            class: licence.class,
            restricted: licence.restricted,
            says: licence.says.clone(),
            by: licence.by,
            model_licence: licence.model_licence.clone(),
            step: row.map(|row| row.ui),
            describe: row.map(|row| row.describe.clone()),
            consent: row.map(|row| row.consent.clone()).unwrap_or_default(),
            page: block.page(&line.repo),
        }
    }
}

/// `kb/candidates/taken.json`: the tier candidates a person named on this machine (spec F03,
/// D-F03-59).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TakenCandidates {
    /// The schema version of this record.
    pub schema_version: u32,
    /// The lines, in the order they were taken. A repository is in the list once.
    #[serde(default)]
    pub taken: Vec<TakenCandidate>,
}

impl TakenCandidates {
    /// The taken line of a repository, without regard to letter case.
    pub fn of(&self, repo: &str) -> Option<&TakenCandidate> {
        self.taken
            .iter()
            .find(|taken| taken.line.repo.eq_ignore_ascii_case(repo))
    }

    /// Takes a line, in place of the one already taken for its repository.
    pub fn take(&mut self, taken: TakenCandidate) {
        self.taken
            .retain(|held| !held.line.repo.eq_ignore_ascii_case(&taken.line.repo));
        self.taken.push(taken);
    }
}

/// One taken line, with where it was read from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TakenCandidate {
    /// The line, as the tier held it.
    pub line: CandidateLine,
    /// The SHA-256 of the archive it was read from, which a signed manifest named. A line is
    /// used only while the release in use names that archive: otherwise it is stale.
    pub archive_sha256: Sha256Hex,
    /// The SHA-256 of the line's repository in lower case: what its shard and its model id are
    /// made from.
    pub repo_sha256: Sha256Hex,
    /// When it was taken.
    pub taken_at: Timestamp,
}

impl TakenCandidate {
    /// The id Fire gives this candidate as a model.
    pub fn model_id(&self) -> String {
        untested_model_id(&self.line.repo, &self.repo_sha256)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn digest(byte: char) -> Sha256Hex {
        byte.to_string().repeat(64).parse().unwrap()
    }

    #[test]
    fn the_ids_are_fires_own_and_say_which_file_and_which_repository() {
        let pin = untested_pin_id(&digest('b'), &digest('a'));
        assert_eq!(pin, format!("candidate.bbbbbbbb.{}", "a".repeat(64)));
        assert!(is_untested_pin(&pin));
        // The same file in another repository is another pin.
        assert_ne!(untested_pin_id(&digest('c'), &digest('a')), pin);
        assert!(!is_untested_pin("candidate.abc"));
        assert!(!is_untested_pin(&format!("candidate.{}", "a".repeat(64))));
        assert!(!is_untested_pin(&format!(
            "candidate.BBBBBBBB.{}",
            "a".repeat(64)
        )));
        assert!(!is_untested_pin("example-9b.gguf.q4-k-m"));

        let model = untested_model_id("Example-Org/Example_9B.GGUF", &digest('b'));
        assert_eq!(model, "model.untested.example-org-example-9b-gguf.bbbbbbbb");
        assert!(is_untested_model(&model));
        assert!(!is_untested_model("model.example-9b"));
        // Two repositories with one slug have two ids, by their digests.
        assert_ne!(
            untested_model_id("a_b/c", &digest('1')),
            untested_model_id("a-b/c", &digest('2'))
        );
        assert_eq!(
            untested_model_id("--/__", &digest('c')),
            "model.untested.cccccccc"
        );
    }

    #[test]
    fn a_line_is_taken_once_for_its_repository_whatever_its_letter_case() {
        let line = |repo: &str, revision: char| -> CandidateLine {
            serde_json::from_value(json!({
                "repo": repo,
                "revision": revision.to_string().repeat(40),
                "slot": "text",
                "licence": { "tag": "mit", "spdx": "MIT", "class": "permissive",
                             "commercial": "yes", "restricted": "none" },
                "gated": false, "popularity": 1,
                "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "f.gguf",
                             "bytes": 10, "sha256": "d".repeat(64) }]
            }))
            .unwrap()
        };
        let taken = |repo: &str, revision: char| TakenCandidate {
            line: line(repo, revision),
            archive_sha256: digest('e'),
            repo_sha256: digest('f'),
            taken_at: Timestamp::now(),
        };
        let mut held = TakenCandidates::default();
        held.take(taken("Owner/Name", '1'));
        held.take(taken("Other/Name", '1'));
        held.take(taken("owner/name", '2'));
        assert_eq!(held.taken.len(), 2);
        assert_eq!(held.of("OWNER/NAME").unwrap().line.revision, "2".repeat(40));
        assert!(held.of("nobody/nothing").is_none());
        assert_eq!(
            held.of("owner/name").unwrap().model_id(),
            "model.untested.owner-name.ffffffff"
        );
    }
}

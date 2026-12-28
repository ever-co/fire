// SPDX-License-Identifier: Apache-2.0
//! The keys Fire trusts, and the role each is trusted in (spec F03, D-F03-3 and D-F03-5).
//!
//! The set is **compiled in**: the public key files under `crates/fire-kb/keys/<channel>/` are
//! read at build time with `include_str!`, and the file name binds the role. Nothing at run time
//! can add a key — not a file in the state root, not an environment variable, not a download. Key
//! rotation is therefore a Fire release.
//!
//! [`TrustedKeys::from_dir`] exists for one case only: a bundle a contributor compiled and signed
//! themselves, read through `--kb-source` with `--kb-keys` (D-F03-13). It replaces the set rather
//! than widening it, the release is marked as development trust, and it cannot raise the
//! anti-rollback floor.

use std::path::Path;

use fire_types::Channel;
use fire_types::kb::{SignerRole, TrustLevel};

use crate::error::{KbError, Result};
use crate::minisign::PublicKey;

/// The committed key files, as `(channel, file name, contents)`.
///
/// A new key is added here **and** as a file under `keys/`, in one commit, by a person.
const COMPILED_IN: [(Channel, &str, &str); 5] = [
    (
        Channel::Edge,
        "dev-edge-ci.pub",
        include_str!("../keys/edge/dev-edge-ci.pub"),
    ),
    (
        Channel::Beta,
        "maintainer-ever-1.pub",
        include_str!("../keys/beta/maintainer-ever-1.pub"),
    ),
    (
        Channel::Beta,
        "ci-ever-1.pub",
        include_str!("../keys/beta/ci-ever-1.pub"),
    ),
    (
        Channel::Stable,
        "maintainer-ever-1.pub",
        include_str!("../keys/stable/maintainer-ever-1.pub"),
    ),
    (
        Channel::Stable,
        "ci-ever-1.pub",
        include_str!("../keys/stable/ci-ever-1.pub"),
    ),
];

/// The keys a verification may use, each with the role it is trusted in.
#[derive(Debug, Clone)]
pub struct TrustedKeys {
    keys: Vec<(SignerRole, PublicKey)>,
    level: TrustLevel,
}

impl TrustedKeys {
    /// The keys this build of Fire trusts for a channel.
    ///
    /// A channel with no committed key returns an empty set. A sync on it is refused before any
    /// request is made (`NO_TRUSTED_KEYS`, D-F03-43), and a release read another way is refused
    /// with `UNKNOWN_KEY`.
    pub fn compiled_in(channel: Channel) -> Self {
        let mut keys = Vec::new();
        for (key_channel, name, text) in COMPILED_IN {
            if key_channel != channel {
                continue;
            }
            // A committed key file that does not parse is a build-time mistake, and the test below
            // catches it; at run time the key is simply not trusted, which fails closed.
            if let (Some(role), Ok(key)) = (role_of(name), PublicKey::parse(text)) {
                keys.push((role, key));
            }
        }
        Self {
            keys,
            level: TrustLevel::BuiltIn,
        }
    }

    /// Keys given as `(role, public key file contents)`, at development trust.
    ///
    /// This is how [`Self::from_dir`] and the tests build a set. It can never reach built-in
    /// trust, so a key that did not come from the committed files cannot raise a channel's
    /// anti-rollback floor.
    pub fn from_texts<'a>(texts: impl IntoIterator<Item = (SignerRole, &'a str)>) -> Result<Self> {
        let mut keys = Vec::new();
        for (role, text) in texts {
            let key = PublicKey::parse(text).map_err(|error| KbError::Usage(error.to_string()))?;
            keys.push((role, key));
        }
        if keys.is_empty() {
            return Err(KbError::Usage("no public key was given".to_owned()));
        }
        Ok(Self {
            keys,
            level: TrustLevel::Development,
        })
    }

    /// The set of a channel with no committed key, for the tests of what such a build answers.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub const fn none() -> Self {
        Self {
            keys: Vec::new(),
            level: TrustLevel::BuiltIn,
        }
    }

    /// Treats this set as though its keys had been compiled in.
    ///
    /// Only the tests and the bundle builder use it: a real release reaches built-in trust by
    /// being signed with a key that is committed under `crates/fire-kb/keys/`, and nothing else.
    #[cfg(any(test, feature = "test-support"))]
    #[must_use]
    pub fn trusted_as_built_in(mut self) -> Self {
        self.level = TrustLevel::BuiltIn;
        self
    }

    /// The keys in a directory, for a development bundle (D-F03-13).
    ///
    /// Files are named `<role>-<name>.pub`, exactly as in the knowledge base. A file whose name
    /// does not begin with a role is an error, not a skipped file: a key nobody can place is a
    /// mistake worth stopping for.
    pub fn from_dir(dir: &Path) -> Result<Self> {
        let mut entries: Vec<_> = std::fs::read_dir(dir)
            .map_err(|error| KbError::io("read", dir, error))?
            .filter_map(std::result::Result::ok)
            .collect();
        entries.sort_by_key(std::fs::DirEntry::file_name);
        let mut keys = Vec::new();
        for entry in entries {
            let name = entry.file_name().to_string_lossy().into_owned();
            let is_public_key = entry
                .path()
                .extension()
                .is_some_and(|ext| ext.eq_ignore_ascii_case("pub"));
            if !is_public_key || !entry.path().is_file() {
                continue;
            }
            let role = role_of(&name).ok_or_else(|| {
                KbError::Usage(format!(
                    "{name}: a key file is named <dev|maintainer|ci>-<name>.pub"
                ))
            })?;
            let text = std::fs::read_to_string(entry.path())
                .map_err(|error| KbError::io("read", entry.path(), error))?;
            let key = PublicKey::parse(&text)
                .map_err(|error| KbError::Usage(format!("{name}: {error}")))?;
            keys.push((role, key));
        }
        if keys.is_empty() {
            return Err(KbError::Usage(format!(
                "{} holds no <role>-<name>.pub key file",
                dir.display()
            )));
        }
        Ok(Self {
            keys,
            level: TrustLevel::Development,
        })
    }

    /// How a release verified with this set is trusted.
    pub const fn level(&self) -> TrustLevel {
        self.level
    }

    /// Whether the set has any key at all.
    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    /// Every role this key id is trusted in. A key may be trusted in one role only in practice,
    /// but the set is a list, so a key file committed twice under two roles is handled rather
    /// than silently picking one.
    pub fn matching(
        &self,
        key_id: &[u8; crate::minisign::KEY_ID_LEN],
    ) -> Vec<(SignerRole, &PublicKey)> {
        self.keys
            .iter()
            .filter(|(_, key)| &key.key_id == key_id)
            .map(|(role, key)| (*role, key))
            .collect()
    }

    /// The ids of the keys in the set, for `fire kb status`.
    pub fn ids(&self) -> Vec<(SignerRole, String)> {
        self.keys
            .iter()
            .map(|(role, key)| (*role, key.id_hex()))
            .collect()
    }
}

/// The role a key file's name begins with.
fn role_of(file_name: &str) -> Option<SignerRole> {
    SignerRole::parse(file_name.split('-').next()?)
}

/// Which role sets satisfy a channel's policy. Any one of them suffices (spec F03, D-F03-5).
pub fn accepted_role_sets(channel: Channel) -> Vec<Vec<SignerRole>> {
    match channel {
        Channel::Edge => vec![
            vec![SignerRole::Dev],
            vec![SignerRole::Maintainer, SignerRole::Ci],
        ],
        Channel::Beta | Channel::Stable => {
            vec![vec![SignerRole::Maintainer, SignerRole::Ci]]
        }
    }
}

/// The channel's policy as a sentence, for a refusal message.
pub fn policy_sentence(channel: Channel) -> String {
    accepted_role_sets(channel)
        .iter()
        .map(|set| {
            set.iter()
                .map(|role| role.as_str())
                .collect::<Vec<_>>()
                .join(" + ")
        })
        .collect::<Vec<_>>()
        .join(" or ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key this Fire trusts, written out: a key is added, moved or retired here on purpose.
    #[test]
    fn the_committed_keys_are_these_and_each_is_trusted_in_its_role() {
        let development = vec![(SignerRole::Dev, "405932B47B907F16".to_owned())];
        let released = vec![
            (SignerRole::Maintainer, "107317CE32A50A91".to_owned()),
            (SignerRole::Ci, "EC052E999039716F".to_owned()),
        ];
        for (channel, expected) in [
            (Channel::Edge, &development),
            (Channel::Beta, &released),
            (Channel::Stable, &released),
        ] {
            let keys = TrustedKeys::compiled_in(channel);
            // A file that does not parse, or names no role, is left out of the set: the ids below
            // would then be short of one.
            assert_eq!(&keys.ids(), expected, "{channel:?}");
            assert_eq!(keys.level(), TrustLevel::BuiltIn);
        }
    }

    /// A channel's keys can meet its own policy, so a release signed as the policy asks is
    /// accepted, and the development key has no place on `beta` or `stable`.
    #[test]
    fn the_committed_keys_of_a_channel_can_meet_its_policy() {
        for channel in [Channel::Edge, Channel::Beta, Channel::Stable] {
            let held: Vec<SignerRole> = TrustedKeys::compiled_in(channel)
                .ids()
                .into_iter()
                .map(|(role, _)| role)
                .collect();
            let can_meet = accepted_role_sets(channel)
                .iter()
                .any(|set| set.iter().all(|role| held.contains(role)));
            assert!(can_meet, "{channel:?} holds {held:?}");
            let development_key = held.contains(&SignerRole::Dev);
            assert_eq!(development_key, channel == Channel::Edge, "{channel:?}");
        }
    }

    /// The table above and the folder hold the same files: a key committed as a file alone would
    /// be trusted by nobody, and nobody would notice.
    #[test]
    fn every_key_file_in_the_folder_is_compiled_in() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("keys");
        for channel in [Channel::Edge, Channel::Beta, Channel::Stable] {
            let mut files: Vec<String> = std::fs::read_dir(root.join(channel.as_str()))
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            files.sort();
            let mut compiled: Vec<String> = COMPILED_IN
                .iter()
                .filter(|(of, _, _)| *of == channel)
                .map(|(_, name, _)| (*name).to_owned())
                .collect();
            compiled.sort();
            assert_eq!(files, compiled, "{channel:?}");
        }
    }

    #[test]
    fn a_key_is_found_by_its_id_and_nothing_else_is() {
        let edge = TrustedKeys::compiled_in(Channel::Edge);
        let id = u64::from_str_radix("405932B47B907F16", 16)
            .unwrap()
            .to_le_bytes();
        assert_eq!(edge.matching(&id).len(), 1);
        assert_eq!(edge.matching(&id)[0].0, SignerRole::Dev);
        assert_eq!(edge.matching(&[0; 8]).len(), 0);
    }

    #[test]
    fn the_policy_table_is_the_one_in_the_spec() {
        assert_eq!(
            accepted_role_sets(Channel::Edge),
            vec![
                vec![SignerRole::Dev],
                vec![SignerRole::Maintainer, SignerRole::Ci]
            ]
        );
        for channel in [Channel::Beta, Channel::Stable] {
            assert_eq!(
                accepted_role_sets(channel),
                vec![vec![SignerRole::Maintainer, SignerRole::Ci]]
            );
            assert_eq!(policy_sentence(channel), "maintainer + ci");
        }
        assert_eq!(policy_sentence(Channel::Edge), "dev or maintainer + ci");
    }

    #[test]
    fn only_a_built_in_acceptance_raises_the_floor() {
        assert!(TrustLevel::BuiltIn.raises_the_floor());
        assert!(!TrustLevel::Development.raises_the_floor());
        assert_eq!(TrustLevel::Development.as_str(), "development");
    }

    #[test]
    fn a_development_key_directory_is_read_and_a_badly_named_file_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let key = include_str!("../keys/edge/dev-edge-ci.pub");
        std::fs::write(dir.path().join("maintainer-local.pub"), key).unwrap();
        let keys = TrustedKeys::from_dir(dir.path()).unwrap();
        assert_eq!(keys.level(), TrustLevel::Development);
        assert_eq!(keys.ids()[0].0, SignerRole::Maintainer);

        std::fs::write(dir.path().join("owner-local.pub"), key).unwrap();
        assert!(TrustedKeys::from_dir(dir.path()).is_err());

        let empty = tempfile::tempdir().unwrap();
        assert!(TrustedKeys::from_dir(empty.path()).is_err());
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Versions in semantic-version order (spec F17, D-F17-23): `0.7.0-edge.1204` before
//! `0.7.0-edge.1210`, every pre-release before the release of the same number.

use std::cmp::Ordering;

/// A version, parsed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    core: [u64; 3],
    pre: Vec<Identifier>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Identifier {
    Number(u64),
    Text(String),
}

impl Version {
    /// Parses `major.minor.patch[-pre][+build]`; the build part is ignored, as the order says.
    pub fn parse(text: &str) -> Option<Self> {
        let text = text.split('+').next()?;
        let (core, pre) = match text.split_once('-') {
            Some((core, pre)) => (core, Some(pre)),
            None => (text, None),
        };
        let mut parts = core.split('.');
        let mut numbers = [0_u64; 3];
        for number in &mut numbers {
            let part = parts.next()?;
            if part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            *number = part.parse().ok()?;
        }
        if parts.next().is_some() {
            return None;
        }
        let mut identifiers = Vec::new();
        if let Some(pre) = pre {
            for part in pre.split('.') {
                if part.is_empty() || !part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                {
                    return None;
                }
                identifiers.push(if part.bytes().all(|b| b.is_ascii_digit()) {
                    Identifier::Number(part.parse().ok()?)
                } else {
                    Identifier::Text(part.to_owned())
                });
            }
        }
        Some(Self {
            core: numbers,
            pre: identifiers,
        })
    }

    /// The major version.
    pub const fn major(&self) -> u64 {
        self.core[0]
    }

    /// The minor version.
    pub const fn minor(&self) -> u64 {
        self.core[1]
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.core
            .cmp(&other.core)
            .then_with(|| match (self.pre.is_empty(), other.pre.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => {
                    for (left, right) in self.pre.iter().zip(&other.pre) {
                        let order = match (left, right) {
                            (Identifier::Number(a), Identifier::Number(b)) => a.cmp(b),
                            (Identifier::Number(_), Identifier::Text(_)) => Ordering::Less,
                            (Identifier::Text(_), Identifier::Number(_)) => Ordering::Greater,
                            (Identifier::Text(a), Identifier::Text(b)) => a.cmp(b),
                        };
                        if order != Ordering::Equal {
                            return order;
                        }
                    }
                    self.pre.len().cmp(&other.pre.len())
                }
            })
    }
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Version {
        Version::parse(text).unwrap()
    }

    #[test]
    fn the_channels_versions_sort_as_the_spec_says() {
        assert!(v("0.7.0-edge.1204") < v("0.7.0-edge.1210"));
        assert!(v("0.7.0-edge.999") < v("0.7.0-edge.1204"));
        assert!(v("0.7.0-beta.1300") < v("0.7.0"));
        assert!(v("0.7.0-edge.1300") < v("0.7.0"));
        assert!(v("0.7.0") < v("0.7.1-edge.1"));
        assert!(v("0.1.0-dev") < v("0.1.0-edge.5"));
        assert!(v("0.6.9") < v("0.7.0-dev"));
        assert_eq!(v("1.2.3+abc"), v("1.2.3"));
        assert_eq!(v("0.7.0-edge.1204").minor(), 7);
    }

    #[test]
    fn what_is_not_a_version_is_refused() {
        for text in [
            "",
            "1",
            "1.2",
            "1.2.3.4",
            "1.x.3",
            "1.2.3-",
            "1.2.3-a..b",
            "v1.2.3",
        ] {
            assert!(Version::parse(text).is_none(), "{text}");
        }
    }
}

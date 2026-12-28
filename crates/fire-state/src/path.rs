// SPDX-License-Identifier: Apache-2.0
//! Paths relative to the state root (spec F01, D-F01-13).
//!
//! Callers name a file by a path relative to the root. Anything that could leave the root is
//! refused before a file is touched.

use std::fmt;
use std::path::{Path, PathBuf};

use crate::{Result, StateError};

/// A validated path relative to the state root, stored with forward slashes on every system.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct RelPath(String);

impl RelPath {
    /// Validates a relative path. Either slash style is accepted.
    ///
    /// Refused: an empty path, an absolute path, a drive or root prefix, and `.`, `..` or empty
    /// components.
    pub fn new(path: &str) -> Result<Self> {
        let invalid = |reason| StateError::InvalidPath {
            path: path.to_owned(),
            reason,
        };
        if path.is_empty() {
            return Err(invalid("the path is empty"));
        }
        if path.contains('\0') {
            return Err(invalid("the path contains a NUL character"));
        }
        let normalised = path.replace('\\', "/");
        if normalised.starts_with('/') {
            return Err(invalid("the path is absolute"));
        }
        for component in normalised.split('/') {
            match component {
                "" => return Err(invalid("the path has an empty component")),
                "." | ".." => return Err(invalid("the path has a `.` or `..` component")),
                // A colon is a drive prefix or an alternate data stream on Windows.
                _ if component.contains(':') => return Err(invalid("the path contains `:`")),
                _ => {}
            }
        }
        Ok(Self(normalised))
    }

    /// The path with forward slashes, as it is stored in records.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// This path with one more component (which may itself contain slashes).
    pub fn join(&self, more: &str) -> Result<Self> {
        Self::new(&format!("{}/{more}", self.0))
    }

    /// The location under `root`.
    pub fn under(&self, root: &Path) -> PathBuf {
        let mut full = root.to_path_buf();
        full.extend(self.0.split('/'));
        full
    }

    /// The form in which `path` is stored in a record: relative to `root` when it is inside it,
    /// unchanged otherwise.
    pub fn stored_form(root: &Path, path: &Path) -> String {
        path.strip_prefix(root)
            .ok()
            .map(|inside| inside.to_string_lossy().replace('\\', "/"))
            .filter(|inside| !inside.is_empty())
            .unwrap_or_else(|| path.to_string_lossy().into_owned())
    }
}

impl fmt::Display for RelPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_plain_relative_paths_in_either_slash_style() {
        assert_eq!(RelPath::new("fire.json").unwrap().as_str(), "fire.json");
        assert_eq!(
            RelPath::new("runs\\run_1\\journal.jsonl").unwrap().as_str(),
            "runs/run_1/journal.jsonl"
        );
        assert_eq!(
            RelPath::new("runs")
                .unwrap()
                .join("run_1/run.json")
                .unwrap()
                .as_str(),
            "runs/run_1/run.json"
        );
    }

    #[test]
    fn refuses_anything_that_could_leave_the_root() {
        for bad in [
            "",
            "/etc/passwd",
            "\\\\server\\share",
            "C:\\Windows\\win.ini",
            "C:relative",
            "../outside",
            "runs/../../outside",
            "runs/./x",
            "runs//x",
            "runs/",
            "file:stream",
            "nul\0byte",
        ] {
            assert!(
                matches!(RelPath::new(bad), Err(StateError::InvalidPath { .. })),
                "{bad:?} must be refused"
            );
        }
        assert!(RelPath::new("runs").unwrap().join("../x").is_err());
    }

    #[test]
    fn resolves_under_a_root() {
        let root = Path::new("state-root");
        let full = RelPath::new("runs/run_1/run.json").unwrap().under(root);
        assert_eq!(full, root.join("runs").join("run_1").join("run.json"));
    }

    #[test]
    fn stores_inside_paths_relative_and_outside_paths_unchanged() {
        let root = Path::new("state-root");
        let inside = root.join("engines").join("example");
        assert_eq!(RelPath::stored_form(root, &inside), "engines/example");
        let outside = Path::new("elsewhere").join("file.txt");
        assert_eq!(
            RelPath::stored_form(root, &outside),
            outside.to_string_lossy()
        );
    }
}

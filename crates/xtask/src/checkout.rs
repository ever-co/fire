// SPDX-License-Identifier: Apache-2.0
//! The checkout the release checks read (spec F20, D-F20-11 and D-F20-16): its files as git
//! tracks them, read through the `git` program with an array of arguments, never a shell.
//!
//! Nothing here writes: every git command used is a read (`ls-files`, `rev-list`, `log`,
//! `cat-file`), and none of them opens a network connection.

use std::path::{Path, PathBuf};
use std::process::Command;

/// The workspace this `xtask` was built from.
pub(crate) fn workspace() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| manifest.to_path_buf(), Path::to_path_buf)
}

/// A checkout: a folder git tracks files in.
#[derive(Debug, Clone)]
pub(crate) struct Checkout {
    root: PathBuf,
}

/// The longest file the text checks read, in bytes. A longer tracked file is data, and the
/// history scan's large-file check is what looks at it.
pub(crate) const MAX_TEXT_BYTES: u64 = 4 * 1024 * 1024;

impl Checkout {
    pub(crate) fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    pub(crate) fn root(&self) -> &Path {
        &self.root
    }

    pub(crate) fn path(&self, relative: &str) -> PathBuf {
        self.root.join(relative)
    }

    /// Runs `git` with these arguments in the checkout and returns what it printed. Quoting
    /// of paths is off, so a path is printed as it is.
    pub(crate) fn git(&self, args: &[&str]) -> Result<Vec<u8>, String> {
        let output = Command::new("git")
            .arg("-c")
            .arg("core.quotepath=off")
            .args(args)
            .current_dir(&self.root)
            .output()
            .map_err(|error| format!("cannot run git: {error}"))?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            let first = said.lines().next().unwrap_or("no message");
            return Err(format!(
                "git {} failed in {}: {first}",
                args.first().copied().unwrap_or_default(),
                self.root.display()
            ));
        }
        Ok(output.stdout)
    }

    /// The files git tracks, relative to the checkout, with `/` between names, sorted.
    pub(crate) fn tracked(&self) -> Result<Vec<String>, String> {
        let listed = self.git(&["ls-files", "-z"])?;
        let mut files: Vec<String> = String::from_utf8_lossy(&listed)
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect();
        files.sort();
        Ok(files)
    }

    /// A tracked file's text, or `None` when it is missing, too long, binary (a NUL in its
    /// first 8 KiB) or not UTF-8.
    pub(crate) fn text(&self, relative: &str) -> Option<String> {
        let path = self.path(relative);
        let length = std::fs::metadata(&path).ok()?.len();
        if length > MAX_TEXT_BYTES {
            return None;
        }
        let bytes = std::fs::read(&path).ok()?;
        if bytes.iter().take(8192).any(|byte| *byte == 0) {
            return None;
        }
        String::from_utf8(bytes).ok()
    }

    /// Whether the checkout has this file.
    pub(crate) fn has(&self, relative: &str) -> bool {
        self.path(relative).is_file()
    }
}

#[cfg(test)]
pub(crate) mod fixture {
    //! A throw-away git repository for the tests of the checks.

    use std::path::Path;
    use std::process::Command;

    /// Runs git in `dir`, with a made-up author, and fails the test when git does.
    pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .args([
                "-c",
                "user.name=Fixture",
                "-c",
                "user.email=fixture@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=develop",
                "-c",
                "core.autocrlf=false",
                // A commit starts git's upkeep in the background. Its lock file would come and go
                // while a test compares the files before and after.
                "-c",
                "maintenance.auto=false",
            ])
            .args(args)
            .current_dir(dir)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "git {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_owned()
    }

    /// A new repository in a temporary folder.
    pub(crate) fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q"]);
        dir
    }

    /// Writes files, adds them and commits them; returns the commit.
    pub(crate) fn commit(dir: &Path, files: &[(&str, &str)], message: &str) -> String {
        for (path, text) in files {
            let path = dir.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        git(dir, &["add", "-A"]);
        git(dir, &["commit", "-q", "-m", message]);
        git(dir, &["rev-parse", "HEAD"])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fixture_starts_no_background_upkeep() {
        let dir = fixture::repository();
        let upkeep = fixture::git(dir.path(), &["config", "--get", "maintenance.auto"]);
        assert_eq!(upkeep, "false");
    }

    #[test]
    fn lists_tracked_files_and_reads_only_text() {
        let dir = fixture::repository();
        fixture::commit(
            dir.path(),
            &[("a.txt", "hello\n"), ("bin/b.dat", "x\0y")],
            "first",
        );
        std::fs::write(dir.path().join("untracked.txt"), "no").unwrap();
        let checkout = Checkout::new(dir.path());
        assert_eq!(checkout.tracked().unwrap(), ["a.txt", "bin/b.dat"]);
        assert_eq!(checkout.text("a.txt").as_deref(), Some("hello\n"));
        assert_eq!(checkout.text("bin/b.dat"), None);
        assert!(checkout.has("a.txt"));
        assert!(!checkout.has("missing.txt"));
    }

    #[test]
    fn the_workspace_is_this_repository() {
        assert!(workspace().join("Cargo.toml").is_file());
        assert!(workspace().join("crates/xtask").is_dir());
    }
}

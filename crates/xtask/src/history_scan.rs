// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask history-scan` (spec F20, D-F20-16): every commit reachable from any branch or
//! tag of a checkout — or the commits of a range, for RC-9 and RC-10 — and four checks over each
//! commit's message and the lines it adds:
//!
//! 1. the naming check, with a word list given on the command line;
//! 2. the internal-reference check, with the internal list (outside the repositories);
//! 3. the secret check, with the patterns of [`crate::secrets`];
//! 4. the large-file check: a file of more than [`LARGE_BYTES`] in any commit (D-F20-32).
//!
//! A finding names the commit, the path and line, and the check — never the text that matched.
//! What is done with a finding in history is the maintainers' choice; this command only
//! reports. A merge commit's message is read; its diff is not, since every line it brings was
//! added by a commit that is read too.

use std::fmt::{self, Write as _};
use std::io::Write as _;
use std::process::{Command, Stdio};

use crate::checkout::Checkout;
use crate::lists::{Joined, ListCheck};

/// A file larger than this, in any commit, is a finding of the large-file check: 1 MiB.
pub(crate) const LARGE_BYTES: u64 = 1024 * 1024;

/// Which check found something.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Check {
    Naming,
    Internal,
    Secret,
    Large,
}

impl Check {
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Naming => "naming",
            Self::Internal => "internal reference",
            Self::Secret => "secret",
            Self::Large => "large file",
        }
    }
}

/// One finding: where, and which check. Never what matched.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Finding {
    /// The commit, its first 12 characters.
    pub(crate) commit: String,
    /// The file, or `None` for the commit's message.
    pub(crate) path: Option<String>,
    /// The line in the file as the commit left it, or in the message.
    pub(crate) line: Option<usize>,
    pub(crate) check: Check,
    /// For a secret, its kind and fingerprint; for a large file, its size.
    pub(crate) detail: String,
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let place = self.path.as_deref().unwrap_or("(commit message)");
        write!(f, "{} {place}", self.commit)?;
        if let Some(line) = self.line {
            write!(f, ":{line}")?;
        }
        write!(f, " {}", self.check.name())?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

/// Which commits.
#[derive(Debug, Clone)]
pub(crate) enum Commits {
    /// Every commit reachable from a branch, a tag or a remote branch.
    All,
    /// The commits after `since` up to `HEAD`.
    Since(String),
}

impl Commits {
    fn args(&self) -> Vec<String> {
        match self {
            Self::All => vec![
                "--branches".to_owned(),
                "--tags".to_owned(),
                "--remotes".to_owned(),
            ],
            Self::Since(since) => vec![format!("{since}..HEAD")],
        }
    }
}

/// The checks to run: the two list checks only when their list was given.
pub(crate) struct Scan<'a> {
    pub(crate) naming: Option<&'a dyn ListCheck>,
    pub(crate) internal: Option<&'a dyn ListCheck>,
}

/// Where a line of the joined text came from.
#[derive(Debug, Clone)]
struct Origin {
    commit: String,
    path: Option<String>,
    /// The line the run of added lines starts at in its file (1 for a message).
    first_line: usize,
}

/// The commits' messages and added lines, as one text with where each line came from.
fn read(checkout: &Checkout, commits: &Commits) -> Result<Joined<Origin>, String> {
    // \x01 starts a commit, \x02 ends its message; neither is in a message or a text file.
    let mut args: Vec<String> = [
        "log",
        "-p",
        "-U0",
        "--no-color",
        "--no-ext-diff",
        "--no-renames",
        "--format=format:%x01%H%n%B%x02",
    ]
    .iter()
    .map(|arg| (*arg).to_owned())
    .collect();
    args.extend(commits.args());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let log = checkout.git(&args)?;
    let log = String::from_utf8_lossy(&log);

    let mut joined = Joined::new();
    for entry in log.split('\x01').skip(1) {
        let (head, diff) = entry.split_once('\x02').unwrap_or((entry, ""));
        let (sha, message) = head.split_once('\n').unwrap_or((head, ""));
        let commit = sha.get(..12).unwrap_or(sha).to_owned();
        joined.push(
            Origin {
                commit: commit.clone(),
                path: None,
                first_line: 1,
            },
            message,
        );
        added(&commit, diff, &mut joined);
    }
    Ok(joined)
}

/// The added lines of one commit's diff, a run at a time.
fn added(commit: &str, diff: &str, joined: &mut Joined<Origin>) {
    let mut path: Option<String> = None;
    let mut in_hunk = false;
    let mut run = String::new();
    let mut run_start = 0;
    let mut next_line = 0;
    let flush =
        |run: &mut String, start: usize, path: &Option<String>, joined: &mut Joined<Origin>| {
            if let (false, Some(path)) = (run.is_empty(), path) {
                joined.push(
                    Origin {
                        commit: commit.to_owned(),
                        path: Some(path.clone()),
                        first_line: start,
                    },
                    run,
                );
            }
            run.clear();
        };
    for line in diff.lines() {
        if in_hunk {
            if let Some(content) = line.strip_prefix('+') {
                if run.is_empty() {
                    run_start = next_line;
                }
                run.push_str(content);
                run.push('\n');
                next_line += 1;
                continue;
            }
            if line.starts_with('-') || line.starts_with('\\') {
                continue;
            }
            if line.starts_with(' ') {
                flush(&mut run, run_start, &path, joined);
                next_line += 1;
                continue;
            }
            in_hunk = false;
        }
        flush(&mut run, run_start, &path, joined);
        if line.starts_with("diff --git ") {
            path = None;
        } else if let Some(new) = line.strip_prefix("+++ ") {
            path = new.strip_prefix("b/").map(str::to_owned);
        } else if let Some(header) = line.strip_prefix("@@ ") {
            next_line = new_start(header);
            in_hunk = true;
        }
    }
    flush(&mut run, run_start, &path, joined);
}

/// The new file's first line in a hunk header: `-a,b +c,d @@` → `c`.
fn new_start(header: &str) -> usize {
    header
        .split_whitespace()
        .find_map(|part| part.strip_prefix('+'))
        .and_then(|range| range.split(',').next())
        .and_then(|start| start.parse().ok())
        .unwrap_or(1)
}

/// The files larger than [`LARGE_BYTES`] in the commits, each with the first commit that has
/// it.
fn large(checkout: &Checkout, commits: &Commits) -> Result<Vec<Finding>, String> {
    let mut args = vec!["rev-list".to_owned(), "--objects".to_owned()];
    args.extend(commits.args());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let objects = checkout.git(&args)?;
    let mut child = Command::new("git")
        .args([
            "cat-file",
            "--batch-check=%(objecttype) %(objectname) %(objectsize) %(rest)",
        ])
        .current_dir(checkout.root())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|error| format!("cannot run git: {error}"))?;
    let mut stdin = child.stdin.take().ok_or("git has no input")?;
    let writer = std::thread::spawn(move || stdin.write_all(&objects));
    let output = child
        .wait_with_output()
        .map_err(|error| format!("git cat-file did not end: {error}"))?;
    let _ = writer.join();
    let listed = String::from_utf8_lossy(&output.stdout);
    let mut found = Vec::new();
    for line in listed.lines() {
        let mut parts = line.splitn(4, ' ');
        let (Some("blob"), Some(object), Some(size), Some(path)) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let Ok(size) = size.parse::<u64>() else {
            continue;
        };
        if size <= LARGE_BYTES {
            continue;
        }
        let first = checkout.git(&[
            "log",
            "--all",
            "--reverse",
            "--format=%H",
            &format!("--find-object={object}"),
        ])?;
        let first = String::from_utf8_lossy(&first);
        let commit = first.lines().next().unwrap_or(object);
        found.push(Finding {
            commit: commit.get(..12).unwrap_or(commit).to_owned(),
            path: Some(path.to_owned()),
            line: None,
            check: Check::Large,
            detail: format!("{} KiB", size / 1024),
        });
    }
    Ok(found)
}

/// Runs the checks over the commits; findings sorted by commit, path and line.
pub(crate) fn scan(
    checkout: &Checkout,
    commits: &Commits,
    checks: &Scan<'_>,
) -> Result<Vec<Finding>, String> {
    let joined = read(checkout, commits)?;
    let mut found = Vec::new();
    let mut place = |line: usize, check: Check, detail: String| {
        if let Some((origin, offset)) = joined.at(line) {
            found.push(Finding {
                commit: origin.commit,
                line: Some(origin.first_line + offset - 1),
                path: origin.path,
                check,
                detail,
            });
        }
    };
    for (list, check) in [
        (checks.naming, Check::Naming),
        (checks.internal, Check::Internal),
    ] {
        if let Some(list) = list {
            for line in list.lines(&joined.text)? {
                place(line, check, String::new());
            }
        }
    }
    for secret in crate::secrets::scan(&joined.text) {
        place(
            secret.line,
            Check::Secret,
            format!("{}, fingerprint {}", secret.kind, secret.fingerprint),
        );
    }
    found.extend(large(checkout, commits)?);
    found.sort();
    found.dedup();
    Ok(found)
}

/// `cargo xtask history-scan [--repo <dir>] [--since <commit>] [--naming-checker <path>
/// --naming-denylist <path>] [--internal-list <path>]`.
pub(crate) fn command(args: &[String]) -> Result<String, String> {
    let mut repo = None;
    let mut since = None;
    let mut program = None;
    let mut naming_list = None;
    let mut internal_list = None;
    for (flag, value) in crate::flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--repo" => repo = Some(std::path::PathBuf::from(value)),
            "--since" => since = Some(value.to_owned()),
            "--naming-checker" => program = Some(std::path::PathBuf::from(value)),
            "--naming-denylist" => naming_list = Some(std::path::PathBuf::from(value)),
            "--internal-list" => internal_list = Some(std::path::PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let checkout = Checkout::new(repo.unwrap_or_else(crate::checkout::workspace));
    let naming = crate::lists::checker(program.as_deref(), naming_list.as_deref());
    let internal = crate::lists::checker(program.as_deref(), internal_list.as_deref());
    let commits = since.map_or(Commits::All, Commits::Since);
    let found = scan(
        &checkout,
        &commits,
        &Scan {
            naming: naming.as_ref().map(|c| c as &dyn ListCheck),
            internal: internal.as_ref().map(|c| c as &dyn ListCheck),
        },
    )?;
    let mut report = String::new();
    for finding in &found {
        report.push_str(&finding.to_string());
        report.push('\n');
    }
    let not_run: Vec<&str> = [
        (
            naming.is_none(),
            "naming (--naming-checker and --naming-denylist)",
        ),
        (
            internal.is_none(),
            "internal reference (--naming-checker and --internal-list)",
        ),
    ]
    .iter()
    .filter(|(missing, _)| *missing)
    .map(|(_, what)| *what)
    .collect();
    if !not_run.is_empty() {
        let _ = writeln!(
            report,
            "not run, for want of a list: {}",
            not_run.join("; ")
        );
    }
    let summary = format!("{} findings in {}", found.len(), checkout.root().display());
    if found.is_empty() {
        Ok(format!("{report}{summary}"))
    } else {
        Err(format!("{report}{summary}"))
    }
}

const USAGE: &str = "usage: cargo xtask history-scan [--repo <dir>] [--since <commit>] \
                     [--naming-checker <path> --naming-denylist <path>] [--internal-list <path>]";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::fixture;
    use crate::lists::tests::Words;
    use crate::secrets::tests::fire_token;

    #[test]
    fn three_planted_findings_are_reported_by_commit_path_and_check_and_never_shown() {
        // A-F20-13: a listed word, an internal name and a fake token in three commits.
        let dir = fixture::repository();
        fixture::commit(dir.path(), &[("README.md", "# A project\n")], "start");
        let naming = fixture::commit(
            dir.path(),
            &[("docs/a.md", "one\ntwo\nlike zorblax does\n")],
            "docs",
        );
        let internal = fixture::commit(
            dir.path(),
            &[("notes.txt", "built on quuxhost-7\n")],
            "notes",
        );
        let token = fire_token();
        let secret = fixture::commit(
            dir.path(),
            &[(
                "src/config.rs",
                &format!("// x\nconst T: &str = \"{token}\";\n"),
            )],
            "config",
        );
        let checkout = Checkout::new(dir.path());
        let words = Words(vec!["zorblax"]);
        let hosts = Words(vec!["quuxhost-7"]);
        let found = scan(
            &checkout,
            &Commits::All,
            &Scan {
                naming: Some(&words),
                internal: Some(&hosts),
            },
        )
        .unwrap();
        let mut seen: Vec<(String, Option<String>, Option<usize>, Check)> = found
            .iter()
            .map(|f| (f.commit.clone(), f.path.clone(), f.line, f.check))
            .collect();
        seen.sort();
        let mut expected = vec![
            (
                naming[..12].to_owned(),
                Some("docs/a.md".to_owned()),
                Some(3),
                Check::Naming,
            ),
            (
                internal[..12].to_owned(),
                Some("notes.txt".to_owned()),
                Some(1),
                Check::Internal,
            ),
            (
                secret[..12].to_owned(),
                Some("src/config.rs".to_owned()),
                Some(2),
                Check::Secret,
            ),
        ];
        expected.sort();
        assert_eq!(seen, expected);
        let printed: String = found.iter().map(ToString::to_string).collect();
        for text in ["zorblax", "quuxhost", &token] {
            assert!(!printed.contains(text), "{printed}");
        }
        assert!(printed.contains("secret (fire token, fingerprint "));
    }

    #[test]
    fn a_clean_history_has_no_findings_and_a_range_reads_only_its_commits() {
        let dir = fixture::repository();
        let first = fixture::commit(
            dir.path(),
            &[("a.txt", &format!("{}\n", fire_token()))],
            "a token, before the range",
        );
        fixture::commit(dir.path(), &[("b.txt", "clean\n")], "clean");
        let checkout = Checkout::new(dir.path());
        let none = Scan {
            naming: None,
            internal: None,
        };
        assert_eq!(scan(&checkout, &Commits::All, &none).unwrap().len(), 1);
        assert_eq!(
            scan(&checkout, &Commits::Since(first), &none).unwrap(),
            Vec::new()
        );
    }

    #[test]
    fn a_word_in_a_commit_message_is_found_in_the_message() {
        let dir = fixture::repository();
        let commit = fixture::commit(dir.path(), &[("a.txt", "x\n")], "as zorblax does");
        let words = Words(vec!["zorblax"]);
        let found = scan(
            &Checkout::new(dir.path()),
            &Commits::All,
            &Scan {
                naming: Some(&words),
                internal: None,
            },
        )
        .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].commit, commit[..12]);
        assert_eq!(found[0].path, None);
        assert_eq!(
            found[0].to_string(),
            format!("{} (commit message):1 naming", &commit[..12])
        );
    }

    #[test]
    fn a_large_file_is_found_with_the_commit_that_added_it() {
        let dir = fixture::repository();
        let big = "x".repeat(usize::try_from(LARGE_BYTES).unwrap() + 10);
        let commit = fixture::commit(dir.path(), &[("data/big.bin", &big)], "big");
        let found = scan(
            &Checkout::new(dir.path()),
            &Commits::All,
            &Scan {
                naming: None,
                internal: None,
            },
        )
        .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].check, Check::Large);
        assert_eq!(found[0].commit, commit[..12]);
        assert_eq!(found[0].path.as_deref(), Some("data/big.bin"));
    }

    #[test]
    fn added_lines_keep_their_line_in_the_file() {
        let diff = "diff --git a/f.rs b/f.rs\nindex 1..2 100644\n--- a/f.rs\n+++ b/f.rs\n\
                    @@ -3,0 +4,2 @@ fn a()\n+one\n+two\n@@ -9 +11 @@\n-old\n+new\n";
        let mut joined = Joined::new();
        added("c", diff, &mut joined);
        assert_eq!(joined.text, "one\ntwo\nnew\n");
        let at = |line| {
            let (origin, offset): (Origin, usize) = joined.at(line).unwrap();
            (origin.path.unwrap(), origin.first_line + offset - 1)
        };
        assert_eq!(at(1), ("f.rs".to_owned(), 4));
        assert_eq!(at(2), ("f.rs".to_owned(), 5));
        assert_eq!(at(3), ("f.rs".to_owned(), 11));
    }
}

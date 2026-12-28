// SPDX-License-Identifier: Apache-2.0
//! The two checks against lists kept outside the repositories (spec F20, D-F20-16): the naming
//! deny list and the list of internal references. Both run through the existing checker
//! (`kb naming-check` of the knowledge base's tools), which reads a text on its standard input
//! and prints the line of each hit — never what matched. Neither list is ever read, printed or
//! copied here: only its path is handed to the checker.

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// A check of a text against a list.
pub(crate) trait ListCheck {
    /// The lines of `text`, from 1, on which an entry of the list matched.
    fn lines(&self, text: &str) -> Result<Vec<usize>, String>;
}

/// The checker program and one list.
#[derive(Debug, Clone)]
pub(crate) struct Checker {
    program: PathBuf,
    list: PathBuf,
}

/// The most text handed to the checker in one run; a longer text is cut at line ends.
const CHUNK_BYTES: usize = 16 * 1024 * 1024;

impl Checker {
    pub(crate) fn new(program: impl Into<PathBuf>, list: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            list: list.into(),
        }
    }

    fn run(&self, text: &str) -> Result<Vec<usize>, String> {
        let mut child = Command::new(&self.program)
            .arg("naming-check")
            .arg("--denylist")
            .arg(&self.list)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| {
                format!("cannot run the checker {}: {error}", self.program.display())
            })?;
        let mut stdin = child.stdin.take().ok_or("the checker has no input")?;
        let owned = text.to_owned();
        let writer = std::thread::spawn(move || stdin.write_all(owned.as_bytes()));
        let mut said = String::new();
        if let Some(mut stdout) = child.stdout.take() {
            stdout
                .read_to_string(&mut said)
                .map_err(|error| format!("cannot read the checker's answer: {error}"))?;
        }
        let mut complained = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut complained);
        }
        let status = child
            .wait()
            .map_err(|error| format!("the checker did not end: {error}"))?;
        let _ = writer.join();
        // 0: nothing found; 1: findings. Anything else is the checker failing — its own
        // message names the list's line, never an entry, so its first line can be shown.
        if !matches!(status.code(), Some(0 | 1)) {
            let first = complained.lines().next().unwrap_or("no message");
            return Err(format!("the checker failed: {first}"));
        }
        Ok(parse(&said))
    }
}

/// The lines of the checker's answer for its standard input: `-:<line>: <code>`.
fn parse(said: &str) -> Vec<usize> {
    said.lines()
        .filter_map(|line| line.strip_prefix("-:"))
        .filter_map(|rest| rest.split_once(':'))
        .filter_map(|(number, _)| number.trim().parse().ok())
        .collect()
}

impl ListCheck for Checker {
    fn lines(&self, text: &str) -> Result<Vec<usize>, String> {
        let mut found = Vec::new();
        let mut offset = 0;
        let mut rest = text;
        while !rest.is_empty() {
            let cut = if rest.len() <= CHUNK_BYTES {
                rest.len()
            } else {
                rest[..CHUNK_BYTES]
                    .rfind('\n')
                    .map_or(rest.len(), |at| at + 1)
            };
            let (chunk, after) = rest.split_at(cut);
            found.extend(self.run(chunk)?.into_iter().map(|line| line + offset));
            offset += chunk.lines().count();
            rest = after;
        }
        Ok(found)
    }
}

/// A text made of many pieces, and which piece each of its lines came from, so that a hit on a
/// line of the whole can be told by its piece.
#[derive(Debug, Default)]
pub(crate) struct Joined<T> {
    pub(crate) text: String,
    /// `(first line, piece)`, in order.
    starts: Vec<(usize, T)>,
    lines: usize,
}

impl<T: Clone> Joined<T> {
    pub(crate) fn new() -> Self {
        Self {
            text: String::new(),
            starts: Vec::new(),
            lines: 0,
        }
    }

    /// Adds a piece; each of its lines stays a line.
    pub(crate) fn push(&mut self, piece: T, text: &str) {
        self.starts.push((self.lines + 1, piece));
        for line in text.lines() {
            self.text.push_str(line);
            self.text.push('\n');
            self.lines += 1;
        }
    }

    /// The piece a line of the whole came from, and the line within it, from 1.
    pub(crate) fn at(&self, line: usize) -> Option<(T, usize)> {
        let index = self.starts.partition_point(|(first, _)| *first <= line);
        let (first, piece) = self.starts.get(index.checked_sub(1)?)?;
        Some((piece.clone(), line - first + 1))
    }
}

/// The checker and a list, both outside the repository, from the command line.
pub(crate) fn checker(program: Option<&Path>, list: Option<&Path>) -> Option<Checker> {
    Some(Checker::new(program?, list?))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A stand-in for the checker in tests: whole words of a list of its own, any case.
    pub(crate) struct Words(pub(crate) Vec<&'static str>);

    impl ListCheck for Words {
        fn lines(&self, text: &str) -> Result<Vec<usize>, String> {
            Ok(text
                .lines()
                .enumerate()
                .filter(|(_, line)| {
                    let line = line.to_lowercase();
                    line.split(|c: char| !c.is_alphanumeric() && c != '-')
                        .any(|word| self.0.contains(&word))
                })
                .map(|(index, _)| index + 1)
                .collect())
        }
    }

    #[test]
    fn reads_the_checkers_answer_by_line_only() {
        assert_eq!(
            parse("-:3: C09_NAMING\n-:17: C09_NAMING\nnaming check: no deny-listed term found\n"),
            [3, 17]
        );
        assert_eq!(
            parse("naming check: no deny-listed term found\n"),
            Vec::<usize>::new()
        );
    }

    #[test]
    fn a_line_of_the_whole_is_told_by_its_piece() {
        let mut joined = Joined::new();
        joined.push("a", "one\ntwo\n");
        joined.push("b", "");
        joined.push("c", "three\nfour\nfive");
        assert_eq!(joined.text.lines().count(), 5);
        assert_eq!(joined.at(1), Some(("a", 1)));
        assert_eq!(joined.at(2), Some(("a", 2)));
        assert_eq!(joined.at(3), Some(("c", 1)));
        assert_eq!(joined.at(5), Some(("c", 3)));
        assert_eq!(joined.at(0), None);
    }

    #[test]
    fn a_checker_that_cannot_run_is_an_error_not_a_pass() {
        let checker = Checker::new("no-such-checker-program", "no-such-list.txt");
        assert!(checker.lines("text\n").is_err());
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The two checks against lists kept outside the repositories (spec F20, D-F20-16): the naming
//! deny list and the list of internal references. Both run through the existing checker
//! (`kb naming-check` of the knowledge base's tools), which reads a text on its standard input
//! and prints the line of each hit — never what matched. Neither list is ever read, printed or
//! copied here: only its path is handed to the checker.

use std::io::Write;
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

/// Target request size. A single longer line stays together.
const CHUNK_BYTES: usize = 16 * 1024 * 1024;

impl Checker {
    pub(crate) fn new(program: impl Into<PathBuf>, list: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
            list: list.into(),
        }
    }

    fn run(&self, text: &str, line_count: usize) -> Result<Vec<usize>, String> {
        let mut child = Command::new(&self.program)
            .arg("naming-check")
            .arg("--denylist")
            .arg(&self.list)
            .arg("-")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Only the checker's structured stdout is part of the report.
            .stderr(Stdio::null())
            .spawn()
            .map_err(|error| {
                format!("cannot run the checker {}: {error}", self.program.display())
            })?;
        let mut stdin = child.stdin.take().ok_or("the checker has no input")?;
        // Drain the reply while writing. An early exit must not count as a complete check.
        let (output, written) = std::thread::scope(|scope| {
            let writer = scope.spawn(move || stdin.write_all(text.as_bytes()));
            (child.wait_with_output(), writer.join())
        });
        let output =
            output.map_err(|error| format!("cannot read the checker's answer: {error}"))?;
        written
            .map_err(|_| "the checker input thread stopped")?
            .map_err(|error| format!("cannot send all input to the checker: {error}"))?;
        let reply = std::str::from_utf8(&output.stdout)
            .map_err(|_| "the checker returned invalid UTF-8")?;
        parse(output.status.code(), reply, line_count)
    }
}

/// Match the exit code to the entire stdin report. Never echo an unexpected reply.
fn parse(code: Option<i32>, reply: &str, line_count: usize) -> Result<Vec<usize>, String> {
    const CLEAN: &str = "naming check: no deny-listed term found";
    match code {
        Some(0) if reply.lines().eq([CLEAN]) => Ok(Vec::new()),
        Some(1) if !reply.is_empty() => reply
            .lines()
            .map(|line| {
                line.strip_prefix("-:")
                    .and_then(|hit| hit.strip_suffix(": C09_NAMING"))
                    .and_then(|number| number.parse::<usize>().ok())
                    .filter(|number| (1..=line_count).contains(number))
                    .ok_or_else(|| "invalid finding from kb naming-check".to_owned())
            })
            .collect(),
        Some(0 | 1) => Err("inconsistent or empty kb naming-check report".to_owned()),
        _ => Err("kb naming-check failed. Check the program and list".to_owned()),
    }
}

/// Split only at line ends, even when the byte limit falls inside a UTF-8 character.
fn split_chunk(text: &str, limit: usize) -> (&str, &str) {
    if text.len() <= limit {
        return (text, "");
    }
    let end = text[..text.floor_char_boundary(limit)]
        .rfind('\n')
        .or_else(|| text.find('\n'))
        .map_or(text.len(), |at| at + 1);
    text.split_at(end)
}

impl ListCheck for Checker {
    fn lines(&self, text: &str) -> Result<Vec<usize>, String> {
        let mut found = Vec::new();
        let mut offset = 0;
        let mut rest = text;
        while !rest.is_empty() {
            let (chunk, after) = split_chunk(rest, CHUNK_BYTES);
            let line_count = chunk.lines().count();
            found.extend(
                self.run(chunk, line_count)?
                    .into_iter()
                    .map(|line| line + offset),
            );
            offset += line_count;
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
            parse(Some(1), "-:3: C09_NAMING\r\n-:17: C09_NAMING\r\n", 17),
            Ok(vec![3, 17])
        );
        assert_eq!(
            parse(Some(0), "naming check: no deny-listed term found\n", 1),
            Ok(Vec::new())
        );
    }

    #[test]
    fn incomplete_or_conflicting_reports_fail_without_echoing_text() {
        for (code, reply) in [
            (0, ""),
            (1, ""),
            (0, "-:1: C09_NAMING\n"),
            (1, "naming check: no deny-listed term found\n"),
            (1, "-:0: C09_NAMING\n"),
            (1, "-:3: C09_NAMING\n"),
            (1, "-:1: C09_NAMING\n-:2: other\n"),
            (
                1,
                "-:1: C09_NAMING\nnaming check: no deny-listed term found\n",
            ),
            (1, "sample reply\n"),
            (2, "sample reply\n"),
        ] {
            let Err(message) = parse(Some(code), reply, 2) else {
                panic!("unexpected success for exit code {code}");
            };
            assert!(!message.contains("sample reply"));
        }
    }

    #[test]
    fn chunks_keep_whole_lines_when_the_byte_limit_splits_a_character() {
        assert_eq!(split_chunk("a\né\nb", 3), ("a\n", "é\nb"));
        assert_eq!(split_chunk("éé\nb\nc", 3), ("éé\n", "b\nc"));
        assert_eq!(split_chunk("éé", 3), ("éé", ""));
        assert_eq!(split_chunk("ab\r\nc", 4), ("ab\r\n", "c"));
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

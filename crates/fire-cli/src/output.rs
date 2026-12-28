// SPDX-License-Identifier: Apache-2.0
//! Output rules (spec F15, D-F15-3).
//!
//! Without `--json`: short text on standard output, errors as one line on standard error that
//! starts with `fire:`. With `--json`: exactly one JSON document on standard output, for success
//! and for failure.

use std::io::{self, Write};

use serde::Serialize;
use serde_json::json;

use crate::exit::{CliError, ExitCode};

/// What a command hands back: the document for `--json` and the text for a person.
pub(crate) struct Report {
    pub(crate) json: serde_json::Value,
    pub(crate) text: String,
    /// What the process exits with once the report is printed. Success, unless the command has
    /// an outcome of its own to report: a plan that leaves a slot undecided is still a document
    /// worth printing, and still not a success.
    pub(crate) code: ExitCode,
}

impl Report {
    pub(crate) fn new(document: &impl Serialize, text: String) -> Self {
        Self {
            json: serde_json::to_value(document).unwrap_or(serde_json::Value::Null),
            text,
            code: ExitCode::Ok,
        }
    }

    /// The same report, exiting with this code.
    #[must_use]
    pub(crate) const fn with_code(mut self, code: ExitCode) -> Self {
        self.code = code;
        self
    }
}

/// Prints a command's result.
pub(crate) fn print_report(as_json: bool, report: &Report) {
    if as_json {
        print_json(&report.json);
    } else {
        print_out(&report.text);
    }
}

/// Prints a failure: the error document on standard output with `--json`, otherwise one line on
/// standard error.
pub(crate) fn print_error(as_json: bool, error: &CliError) {
    if as_json {
        let mut detail = json!({
            "code": error.code.name(),
            "exit_code": error.code.number(),
            "message": error.message,
        });
        if let Some(pid) = error.holder_pid {
            detail["holder_pid"] = json!(pid);
        }
        if let Some(reason) = error.reason {
            detail["reason"] = json!(reason);
        }
        print_json(&json!({ "error": detail }));
    } else {
        let mut stderr = io::stderr().lock();
        let _ = writeln!(stderr, "fire: {}", error.message);
    }
}

/// Prints one JSON document on one line and flushes it.
pub(crate) fn print_json(document: &serde_json::Value) {
    print_out(&document.to_string());
}

/// Prints one line of progress on standard error, where it never mixes with a command's result
/// (its `--json` document included). A closed pipe is not an error worth a panic.
pub(crate) fn print_note(text: &str) {
    let mut stderr = io::stderr().lock();
    let _ = writeln!(stderr, "{text}");
    let _ = stderr.flush();
}

/// Prints text on standard output and flushes it. A closed pipe is not an error worth a panic.
pub(crate) fn print_out(text: &str) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{text}");
    let _ = stdout.flush();
}

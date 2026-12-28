// SPDX-License-Identifier: Apache-2.0
//! The fixture author's tool.
//!
//! `cargo run -p fire-eval --example fixtures -- write <eval folder>` writes every derived
//! profile and its note again from its derivation; `… -- list <eval folder>` names the machines
//! and says where each came from. Without a folder both use the one the harness itself reads.

use std::io::Write as _;
use std::path::PathBuf;
use std::process::ExitCode;

use fire_eval::fixtures;

fn main() -> ExitCode {
    let mut arguments = std::env::args().skip(1);
    let command = arguments.next().unwrap_or_default();
    let eval = arguments
        .next()
        .map_or_else(fixtures::eval_dir, PathBuf::from);
    let mut out = std::io::stdout();
    let result = match command.as_str() {
        "write" => fixtures::write_derived(&eval).map(|written| {
            for name in written {
                let _ = writeln!(out, "wrote {name}.json and {name}.note.md");
            }
        }),
        "list" => fixtures::machines(&eval).map(|machines| {
            for machine in machines {
                let _ = match &machine.derived_from {
                    Some(base) => writeln!(out, "{} (derived from {base})", machine.name),
                    None => writeln!(out, "{}", machine.name),
                };
            }
        }),
        _ => {
            let _ = writeln!(
                std::io::stderr(),
                "usage: fixtures write [<eval folder>] | fixtures list [<eval folder>]"
            );
            return ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "{error}");
            ExitCode::FAILURE
        }
    }
}

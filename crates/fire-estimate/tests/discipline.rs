// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources (spec F06, A-F06-13).
//!
//! Facts live in code; knowledge lives in the knowledge base. No engine name, model name,
//! threshold, margin, weight or boundary may exist in the estimator: every number comes out of
//! the signed knowledge base, and the code applies it. These are the tests that notice when one
//! finds its way in — whoever writes it, and however reasonable it looks on the day.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;

/// Every `.rs` file under `src/`, with its path relative to it.
fn sources() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut queue = vec![root.clone()];
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    assert!(files.len() >= 8, "the crate has a root and its modules");
    files
}

/// The part of a file that ships: everything before its test module.
fn production(text: &str) -> &str {
    text.split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code)
}

/// Code with its comments and its string literals blanked, so that a number in a sentence is not
/// taken for a number in the arithmetic.
fn code_only(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(found) = chars.next() {
        if in_string {
            if found == '\\' {
                chars.next();
            } else if found == '"' {
                in_string = false;
            }
            out.push(' ');
        } else if found == '"' {
            in_string = true;
            out.push(' ');
        } else if found == '/' && chars.peek() == Some(&'/') {
            for rest in chars.by_ref() {
                if rest == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(found);
        }
    }
    out
}

/// Every numeric literal of a piece of code: a run of digits, underscores and one decimal point
/// that does not continue an identifier.
fn numbers(code: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let here = chars[at];
        let continues_a_name =
            at > 0 && (chars[at - 1].is_ascii_alphanumeric() || chars[at - 1] == '_');
        if here.is_ascii_digit() && !continues_a_name {
            let start = at;
            while at < chars.len()
                && (chars[at].is_ascii_digit()
                    || chars[at] == '_'
                    || (chars[at] == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit)))
            {
                at += 1;
            }
            let literal: String = chars[start..at].iter().collect();
            found.insert(literal.trim_end_matches('_').replace('_', ""));
        } else {
            at += 1;
        }
    }
    found
}

/// The names of the `const` items a piece of code declares.
fn constants(code: &str) -> BTreeSet<String> {
    code.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let rest = line
                .strip_prefix("pub const ")
                .or_else(|| line.strip_prefix("pub(crate) const "))
                .or_else(|| line.strip_prefix("const "))?;
            let name: String = rest
                .chars()
                .take_while(|found| found.is_ascii_alphanumeric() || *found == '_')
                .collect();
            // `const fn` declares a function, not a value.
            (name != "fn" && !name.is_empty()).then_some(name)
        })
        .collect()
}

/// The only constants the estimator may declare: units of measure, facts of arithmetic, and the
/// names of facts the probe reports. A constant that is not here is either a new unit, which is
/// added to this list with its reason, or a decision, which belongs in the knowledge base.
const UNITS_AND_FACT_NAMES: [(&str, &str); 10] = [
    (
        "SEQUENCES_PLANNED",
        "what the planner's own arithmetic is for: one cache and one sequence's state. It is          stated in every plan (D-F06-26) and decides nothing about a machine",
    ),
    ("BYTES_PER_GIB", "the bytes in a gibibyte"),
    (
        "ESTIMATOR_VERSION",
        "the version of the estimator's own arithmetic, which a row's coefficients state (spec \
         F06, D-F06-91): a count of this code's changes, not a figure about a machine",
    ),
    ("BYTES_PER_GB", "the bytes in a gigabyte"),
    (
        "MILLISECONDS_PER_SECOND",
        "the milliseconds in a second: a fixed cost per token is stated in the one (D-F06-92)",
    ),
    ("KV_TENSORS", "a cached head keeps a key and a value"),
    ("F16_BYTES", "a 16-bit value is two bytes"),
    (
        "CARD_MEMORY_FIELDS",
        "the probe's names for a card's own memory",
    ),
    ("CARD_IDS", "the fact that lists the machine's cards"),
    (
        "AVAILABLE_MEMORY",
        "the probe's figure for free main memory",
    ),
];

/// The only numbers that may be written in the estimator's shipped code: nought, one and two for
/// counting, and the three unit conversions. Everything else a plan or a ranking is computed with
/// is read out of the knowledge base or the machine profile.
const ARITHMETIC: [&str; 8] = [
    "0",
    "1",
    "2",
    "0.0",
    "1.0",
    "1073741824.0",
    "1000000000.0",
    "1000.0",
];

#[test]
fn every_constant_is_a_unit_or_the_name_of_a_fact() {
    let allowed: BTreeSet<&str> = UNITS_AND_FACT_NAMES.iter().map(|(name, _)| *name).collect();
    let mut declared = BTreeSet::new();
    for (name, text) in sources() {
        for constant in constants(&code_only(production(&text))) {
            assert!(
                allowed.contains(constant.as_str()),
                "{name} declares `{constant}`. A unit or a fact's name is added to the list in \
                 this test with its reason; a margin, a floor, a weight or a boundary belongs in \
                 the knowledge base."
            );
            declared.insert(constant);
        }
    }
    // The list cannot outlive what it lists: an entry nothing declares is removed.
    for (name, reason) in UNITS_AND_FACT_NAMES {
        assert!(
            declared.contains(name),
            "`{name}` ({reason}) is declared nowhere"
        );
    }
}

#[test]
fn the_shipped_code_holds_no_number_but_units_and_counting() {
    let allowed: BTreeSet<&str> = ARITHMETIC.into_iter().collect();
    for (name, text) in sources() {
        for literal in numbers(&code_only(production(&text))) {
            assert!(
                allowed.contains(literal.as_str()),
                "{name} holds the number `{literal}`. Every margin, floor, weight and \
                 coefficient the estimator uses comes out of the knowledge base."
            );
        }
    }
}

#[test]
fn no_word_that_sounds_like_a_decision() {
    for (name, text) in sources() {
        let code = code_only(production(&text));
        for word in [
            "MINIMUM_",
            "MIN_",
            "MAX_",
            "_THRESHOLD",
            "TIER_",
            "ENOUGH",
            "_MARGIN",
            "_FLOOR",
            "_WEIGHT",
            "_LIMIT",
            "_BUDGET",
            "DEFAULT_",
            "HEADROOM",
            "_FRACTION",
            "_FACTOR",
            "_EFFICIENCY",
            "_PENALTY",
            "_BONUS",
        ] {
            assert!(
                !code.contains(word),
                "{name} holds `{word}`, which sounds like a decision the knowledge base owns"
            );
        }
    }
}

#[test]
fn the_shipped_code_touches_no_file_no_socket_and_no_clock() {
    for (name, text) in sources() {
        let code = code_only(production(&text));
        for reach in [
            "std::fs",
            "std::net",
            "std::env",
            "std::process",
            "SystemTime",
            "Instant",
            "std::thread",
        ] {
            assert!(
                !code.contains(reach),
                "{name} uses `{reach}`; the estimator is pure functions over data (spec F06, \
                 D-F06-1)"
            );
        }
    }
}

#[test]
fn there_is_no_branch_on_an_intents_name() {
    // The intent decides through the policy alone (spec F06, D-F06-25). A `match` or a comparison
    // on one of the five would be a decision per intent living in code.
    for (name, text) in sources() {
        let code = code_only(production(&text));
        for intent in ["Fastest", "Faster", "Balanced", "Smarter", "Smartest"] {
            assert!(
                !code.contains(&format!("Intent::{intent}")),
                "{name} names `Intent::{intent}`; what an intent means is the intents policy's"
            );
        }
    }
}

/// The names a real release gives its engines, families, models and quantisations, read out of
/// the compiled indices rather than written here — writing them here would be the very thing
/// this test forbids.
fn names_of_a_real_release() -> BTreeSet<String> {
    let folder =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb/edge-43/index");
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_str(&std::fs::read_to_string(folder.join(file)).unwrap()).unwrap()
    };
    let models = read("models.json");
    let policy = read("policy.json");

    let mut ids: Vec<&str> = Vec::new();
    let mut names = BTreeSet::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap());
        for file in model["artifacts"].as_array().unwrap() {
            for engine in file["engines"].as_array().unwrap() {
                ids.push(engine.as_str().unwrap());
            }
        }
    }
    // An id is `<type>.<slug>`; the slug is the name.
    for id in ids {
        if let Some((_, slug)) = id.split_once('.') {
            names.insert(slug.to_owned());
        }
    }
    // Every quantisation label the release orders.
    for label in policy["intents"]["quant_ladder"].as_array().unwrap() {
        names.insert(label.as_str().unwrap().to_owned());
    }
    // A very short slug would match by accident inside an ordinary word.
    names.retain(|name| name.len() >= 4);
    assert!(
        names.len() >= 25,
        "the release names engines, families, models and quantisations; found only {names:?}"
    );
    names
}

#[test]
fn no_engine_model_or_quantisation_is_named_anywhere_in_the_sources() {
    let names = names_of_a_real_release();
    for (name, text) in sources() {
        let lowered = text.to_lowercase();
        for forbidden in &names {
            assert!(
                !lowered.contains(&forbidden.to_lowercase()),
                "{name} names `{forbidden}`, which is knowledge-base data and may not be in \
                 this crate's sources, tests included"
            );
        }
    }
}

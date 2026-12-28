// SPDX-License-Identifier: Apache-2.0
//! The probe and the knowledge base use one word for one processor architecture.
//!
//! A machine profile's `os.arch` is read by the knowledge base's class rules and matched against
//! the `platforms` of its engine articles. The words those may use are an enumeration of the
//! signed schema. The probe once wrote the toolchain's word for 64-bit ARM, which no rule matches:
//! every machine of that architecture would have been classed as nothing. This test fails if the
//! two sets ever differ again.
//!
//! The schema is a copy, with its source commit in the README beside it; a compiled bundle does
//! not carry one.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use fire_types::Arch;
use serde_json::Value;

/// Every architecture a profile can state.
const ALL: [Arch; 5] = [
    Arch::X86_64,
    Arch::X86,
    Arch::Aarch64,
    Arch::Arm,
    Arch::Other,
];

/// Whether the knowledge base has a word for the architecture. Written as a `match` with no
/// catch-all, so that a new architecture cannot be added without deciding this.
const fn the_knowledge_base_names(arch: Arch) -> bool {
    match arch {
        Arch::X86_64 | Arch::Aarch64 => true,
        // Fire is not built for these, and the knowledge base says nothing about them: a profile
        // may state them, and no rule matches.
        Arch::X86 | Arch::Arm | Arch::Other => false,
    }
}

fn word(arch: Arch) -> String {
    serde_json::to_value(arch)
        .unwrap()
        .as_str()
        .expect("an architecture is written as a word")
        .to_owned()
}

/// The `arch` enumeration, wherever in the file it is defined.
fn schema_words(value: &Value, found: &mut Vec<BTreeSet<String>>) {
    match value {
        Value::Object(fields) => {
            if let Some(words) = fields
                .get("arch")
                .and_then(|arch| arch.get("enum"))
                .and_then(Value::as_array)
            {
                found.push(
                    words
                        .iter()
                        .map(|word| word.as_str().unwrap().to_owned())
                        .collect(),
                );
            }
            for field in fields.values() {
                schema_words(field, found);
            }
        }
        Value::Array(items) => {
            for item in items {
                schema_words(item, found);
            }
        }
        _ => {}
    }
}

#[test]
fn a_profile_writes_the_schemas_words_for_an_architecture_and_no_others() {
    let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/kb/schema-1/common.schema.json");
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("the copied schema at {}: {error}", path.display()));
    let schema: Value = serde_json::from_str(&text).unwrap();
    let mut found = Vec::new();
    schema_words(&schema, &mut found);
    assert_eq!(
        found.len(),
        1,
        "the schema defines the `arch` enumeration once"
    );
    let theirs = &found[0];

    let ours: BTreeSet<String> = ALL
        .into_iter()
        .filter(|arch| the_knowledge_base_names(*arch))
        .map(word)
        .collect();
    assert_eq!(
        &ours, theirs,
        "the words a profile writes for the architectures the knowledge base names are not the \
         schema's enumeration"
    );
    // And a profile never writes one of the schema's words for anything else.
    for arch in ALL
        .into_iter()
        .filter(|arch| !the_knowledge_base_names(*arch))
    {
        assert!(
            !theirs.contains(&word(arch)),
            "`{}` is in the schema's enumeration, and the probe says the knowledge base has no \
             word for it",
            word(arch)
        );
    }
}

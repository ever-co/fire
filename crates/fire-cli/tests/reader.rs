// SPDX-License-Identifier: Apache-2.0
//! `fire` answers a probe's reader asked of it as a child (spec F02, D-F02-57, A-F02-43): the
//! hidden first argument is read before the argument parser, the answer is one JSON document,
//! and nothing else of the command runs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

use fire_probe::gpu::{level_zero, vulkan};
use fire_probe::isolate::{FLAG, VulkanAnswer};

fn ask(word: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_fire"))
        .args([FLAG, word])
        .output()
        .expect("the program starts")
}

#[test]
fn the_vulkan_reader_answers_one_document() {
    let answered = ask("vulkan");
    assert!(answered.status.success(), "{answered:?}");
    let answer: VulkanAnswer = serde_json::from_slice(&answered.stdout).unwrap();
    // The development machine has no Vulkan loader; a machine that has one answers its list.
    if cfg!(windows) && !std::path::Path::new(r"C:\Windows\System32\vulkan-1.dll").exists() {
        assert_eq!(answer.reading, vulkan::Reading::Absent);
        assert_eq!(answer.loader_version, None);
    }
}

#[test]
fn the_level_zero_reader_answers_one_document() {
    let answered = ask("level-zero");
    assert!(answered.status.success(), "{answered:?}");
    let _: level_zero::Reading = serde_json::from_slice(&answered.stdout).unwrap();
}

#[test]
fn an_unknown_reader_is_refused_and_nothing_else_runs() {
    let answered = ask("metal");
    assert_eq!(answered.status.code(), Some(2));
    assert_eq!(answered.stdout, Vec::<u8>::new());
}

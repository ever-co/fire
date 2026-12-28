// SPDX-License-Identifier: Apache-2.0
//! The recording fakes every test of the shell uses (spec F16, D-F16-24): a `fire` that answers
//! from recorded outputs and exit codes and writes down each call, and a clock a test moves.

#![allow(clippy::unwrap_used, missing_docs, unreachable_pub)]

use std::collections::BTreeMap;
use std::sync::Mutex;

use crate::fire::{Fire, Ran};
use crate::handoff::Clock;

/// A `fire` that answers each argument list from a script, the last answer of a list again once
/// its answers run out, and records every call.
#[derive(Default)]
pub struct FakeFire {
    pub missing: bool,
    answers: Mutex<BTreeMap<String, Vec<Ran>>>,
    calls: Mutex<Vec<String>>,
}

impl FakeFire {
    pub fn new() -> Self {
        Self::default()
    }

    /// A `fire` that is not there at all.
    pub fn missing() -> Self {
        Self {
            missing: true,
            ..Self::default()
        }
    }

    /// Answers `arguments` (joined by spaces) with `code` and `stdout`, after the answers given before.
    pub fn answer(&self, arguments: &str, code: i32, stdout: &str) -> &Self {
        self.answers
            .lock()
            .unwrap()
            .entry(arguments.to_owned())
            .or_default()
            .push(Ran {
                code: Some(code),
                stdout: stdout.to_owned(),
            });
        self
    }

    /// Every call so far, its arguments joined by spaces.
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

impl Fire for FakeFire {
    fn run(&self, arguments: &[&str]) -> Ran {
        let key = arguments.join(" ");
        self.calls.lock().unwrap().push(key.clone());
        let mut answers = self.answers.lock().unwrap();
        let Some(list) = answers.get_mut(&key) else {
            return Ran {
                code: None,
                stdout: String::new(),
            };
        };
        if list.len() > 1 {
            list.remove(0)
        } else {
            list[0].clone()
        }
    }

    fn present(&self) -> bool {
        !self.missing
    }
}

/// A clock a test moves, in seconds.
#[derive(Default)]
pub struct FakeClock(Mutex<u64>);

impl FakeClock {
    pub fn advance(&self, seconds: u64) {
        *self.0.lock().unwrap() += seconds;
    }
}

impl Clock for FakeClock {
    fn now_s(&self) -> u64 {
        *self.0.lock().unwrap()
    }
}

/// The recorded documents of `fire`, as F15 and F17 print them.
pub mod printed {
    pub const VERSION: &str = "fire 0.1.0 (a94389ac063d, edge, x86_64-pc-windows-msvc)";
    pub const REGISTERED_RUNNING: &str = r#"{"registered":true,"running":true}"#;
    pub const REGISTERED_STOPPED: &str = r#"{"registered":true,"running":false}"#;
    pub const NOT_REGISTERED: &str = r#"{"registered":false,"running":false}"#;
    pub const NO_MANAGER: &str = r#"{"error":{"code":"service_failed","exit_code":48,"message":"this account has no service manager to register Fire with","reason":"SERVICE_MANAGER_UNAVAILABLE"}}"#;
    pub const NOT_INITIALISED: &str = r#"{"error":{"code":"state_not_initialised","exit_code":3,"message":"the state root has not been created: run `fire state init`"}}"#;
    pub const UNREACHABLE: &str = r#"{"error":{"code":"server_unreachable","exit_code":40,"message":"no Fire server answers on 127.0.0.1:3473: start one with `fire serve --open`","reason":"SERVER_NOT_ANSWERING"}}"#;
    pub const NEWER: &str = r#"{"error":{"code":"state_unsupported","exit_code":5,"message":"the state root was written by a newer Fire (layout 9)"}}"#;
    pub const DENIED: &str = r#"{"error":{"code":"permission_denied","exit_code":6,"message":"the state root cannot be read"}}"#;
    pub const SERVING: &str = r#"{"listening":true,"address":"127.0.0.1","port":3473,"base_url":"http://127.0.0.1:3473/fire/v1","pid":4242,"read_only":false}"#;

    /// `fire open --no-browser --json`, with the launch token `n`.
    pub fn opened(n: u32, server: &str) -> String {
        format!(
            r#"{{"address":"http://127.0.0.1:3473/#launch=fire_lch_{n:064}","base_url":"http://127.0.0.1:3473/fire/v1","server_id":"{server}","expires_in_s":60}}"#
        )
    }
}

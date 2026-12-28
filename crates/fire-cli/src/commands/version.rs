// SPDX-License-Identifier: Apache-2.0
//! `fire --version` and `fire version` (spec F15, D-F15-5).

use fire_state::LAYOUT_VERSION;
use fire_types::{Channel, SCHEMA_VERSION};
use serde::Serialize;

use crate::build_info;
use crate::output::Report;

/// The document `fire version --json` prints.
#[derive(Debug, Serialize)]
struct VersionReport {
    name: &'static str,
    version: &'static str,
    commit: &'static str,
    target: &'static str,
    profile: &'static str,
    channel: Channel,
    schema_version: u32,
    layout_version: u32,
}

pub(crate) fn run() -> Report {
    let document = VersionReport {
        name: "fire",
        version: build_info::VERSION,
        commit: build_info::COMMIT,
        target: build_info::TARGET,
        profile: build_info::PROFILE,
        channel: build_info::channel(),
        schema_version: SCHEMA_VERSION,
        layout_version: LAYOUT_VERSION,
    };
    Report::new(&document, build_info::version_line())
}

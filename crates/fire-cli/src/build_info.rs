// SPDX-License-Identifier: Apache-2.0
//! What this binary is: version, commit, target, profile, channel. Captured by `build.rs`.

use fire_types::Channel;

/// The version of Fire, as the pipeline stamped it: `0.7.0`, `0.7.0-beta.1300`,
/// `0.7.0-edge.1204`, or `0.7.0-dev` for a build outside the pipeline (spec F17, D-F17-23).
pub(crate) const VERSION: &str = env!("FIRE_BUILD_VERSION");
/// The first twelve characters of the commit, or `unknown`.
pub(crate) const COMMIT: &str = env!("FIRE_BUILD_COMMIT");
/// The target triple the binary was built for.
pub(crate) const TARGET: &str = env!("FIRE_BUILD_TARGET");
/// `debug` or `release`.
pub(crate) const PROFILE: &str = env!("FIRE_BUILD_PROFILE");
/// `stable`, `beta` or `edge`.
const CHANNEL: &str = env!("FIRE_BUILD_CHANNEL");

/// The release channel this binary was built for.
pub(crate) fn channel() -> Channel {
    match CHANNEL {
        "stable" => Channel::Stable,
        "beta" => Channel::Beta,
        _ => Channel::Edge,
    }
}

/// The line `fire --version` prints.
pub(crate) fn version_line() -> String {
    format!("fire {VERSION} ({COMMIT}, {TARGET}, {PROFILE})")
}

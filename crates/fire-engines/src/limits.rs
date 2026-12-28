// SPDX-License-Identifier: Apache-2.0
//! The bounds of the mechanism (spec F10, D-F10-27).

use std::time::Duration;

/// One value that bounds Fire's own waiting and its logs. None of it says anything about an
/// engine: each bound is used only where a definition is silent, or where Fire itself waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Limits {
    /// How often a start is made again because its port was taken by someone else.
    pub port_attempts: u32,
    /// The pause between two askings of a readiness probe.
    pub ready_poll: Duration,
    /// How long one asking of a readiness probe may take before the process is looked at
    /// again. Without it, a program that takes the connection and never answers — another
    /// program that holds the port, say — would keep an engine that has ended from being
    /// noticed until the probe's whole time was up.
    pub ready_ask: Duration,
    /// How long a readiness probe is asked when it states no time of its own.
    pub ready_timeout_default: Duration,
    /// How long a process is given after being asked to end, when nothing states a grace.
    pub stop_grace_default: Duration,
    /// How long Fire waits, after ending a process for certain, for the system to report it
    /// gone.
    pub kill_wait: Duration,
    /// The first pause before a restart.
    pub restart_pause: Duration,
    /// The longest pause before a restart.
    pub restart_pause_max: Duration,
    /// The most of one line of output that is kept, in bytes; the rest of the line is cut.
    pub log_line_bytes: usize,
    /// The size at which an engine's log rotates, in bytes.
    pub log_rotate_bytes: u64,
    /// How many rotated logs are kept.
    pub log_files: u32,
    /// How much of the end of the output is matched against the release's signals, in bytes.
    pub signal_scan_bytes: u64,
    /// The window a load sample covers.
    pub load_window: Duration,
    /// The shortest window that still gives percentages.
    pub load_window_min: Duration,
    /// The most of a probe's answer that is read, in bytes. A longer answer does not hold.
    pub probe_body_bytes: usize,
    /// How often a card's list of processes is read while a release waits for it (D-F10-78).
    pub release_poll: Duration,
    /// How long a release waits for the card's list to stop naming the process (D-F10-78).
    pub release_wait: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            port_attempts: 3,
            ready_poll: Duration::from_millis(250),
            ready_ask: Duration::from_secs(2),
            ready_timeout_default: Duration::from_secs(180),
            stop_grace_default: Duration::from_secs(10),
            // A Windows job may still be draining after its main process has exited.
            kill_wait: Duration::from_secs(if cfg!(windows) { 30 } else { 5 }),
            restart_pause: Duration::from_secs(1),
            restart_pause_max: Duration::from_secs(30),
            log_line_bytes: 8 << 10,
            log_rotate_bytes: 8 << 20,
            log_files: 4,
            signal_scan_bytes: 64 << 10,
            load_window: Duration::from_secs(1),
            load_window_min: Duration::from_millis(500),
            probe_body_bytes: 1 << 20,
            release_poll: Duration::from_millis(250),
            release_wait: Duration::from_secs(10),
        }
    }
}

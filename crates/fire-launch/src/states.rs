// SPDX-License-Identifier: Apache-2.0
//! What `fire-launch.exe --service-control` tells the service control manager, and when (spec
//! F17, D-F17-69): pure functions, tested on every system. The calls to the system are
//! `control.rs`'s, on Windows only.

use std::ffi::OsString;

/// The first argument that makes the launcher a Windows service.
pub(crate) const SERVICE_CONTROL: &str = "--service-control";

/// `ERROR_SERVICE_SPECIFIC_ERROR`: the service's own code is in the specific exit code.
pub(crate) const SERVICE_SPECIFIC_ERROR: u32 = 1066;

/// How long the launcher waits for the server to end once it was asked to stop, in seconds.
pub(crate) const STOP_WAIT_SECONDS: u64 = 30;

/// Where the service stands, as the service control manager is told it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    /// Started; `fire.exe` is being started.
    StartPending,
    /// `fire.exe` runs.
    Running,
    /// Asked to stop: `fire stop` was run and the server is awaited.
    StopPending,
    /// `fire.exe` has ended.
    Stopped,
}

/// What happens to the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Event {
    /// `fire.exe` was started.
    Started,
    /// `fire.exe` could not be started.
    NotStarted,
    /// The service control manager asked it to stop, or the machine shuts down.
    StopAsked,
    /// `fire.exe` ended.
    Ended,
}

/// The phase after `event` in `phase`; `None` when the event changes nothing there (a second
/// stop, a stop before the server runs is answered once it does).
pub(crate) const fn next(phase: Phase, event: Event) -> Option<Phase> {
    match (phase, event) {
        (Phase::StartPending, Event::Started) => Some(Phase::Running),
        (
            Phase::StartPending | Phase::Running | Phase::StopPending,
            Event::NotStarted | Event::Ended,
        ) => Some(Phase::Stopped),
        (Phase::Running, Event::StopAsked) => Some(Phase::StopPending),
        _ => None,
    }
}

/// Whether the service control manager may ask for a stop in `phase`: only while the server
/// runs.
pub(crate) const fn accepts_stop(phase: Phase) -> bool {
    matches!(phase, Phase::Running)
}

/// The two exit codes the service ends with for the server's `code`: 0 and 0 for a clean end;
/// otherwise `ERROR_SERVICE_SPECIFIC_ERROR` with the server's code, so the recovery the service
/// was registered with sees a failure (D-F17-68).
pub(crate) fn exit_codes(code: i32) -> (u32, u32) {
    if code == 0 {
        (0, 0)
    } else {
        (SERVICE_SPECIFIC_ERROR, u32::try_from(code).unwrap_or(1))
    }
}

/// The arguments the launcher starts `fire.exe` with as a service: everything after
/// `--service-control`, when that is the first argument.
pub(crate) fn service_arguments(args: &[OsString]) -> Option<Vec<OsString>> {
    let (first, rest) = args.split_first()?;
    (first == SERVICE_CONTROL).then(|| rest.to_vec())
}

/// `fire stop` for the root the service serves: `--scope system`, and the `--state-dir` the
/// service was registered with.
pub(crate) fn stop_arguments(args: &[OsString]) -> Vec<OsString> {
    let mut stop: Vec<OsString> = ["stop", "--scope", "system"]
        .iter()
        .map(OsString::from)
        .collect();
    if let Some(at) = args.iter().position(|arg| arg == "--state-dir")
        && let Some(dir) = args.get(at + 1)
    {
        stop.push(OsString::from("--state-dir"));
        stop.push(dir.clone());
    }
    stop
}

#[cfg(test)]
mod tests {
    use super::*;

    fn os(words: &[&str]) -> Vec<OsString> {
        words.iter().map(OsString::from).collect()
    }

    /// D-F17-69: started, running, asked to stop, stopped — and a stop asked twice, or before
    /// the server runs, changes nothing.
    #[test]
    fn the_states_follow_the_server() {
        let mut phase = Phase::StartPending;
        let mut seen = vec![phase];
        for event in [
            Event::StopAsked,
            Event::Started,
            Event::StopAsked,
            Event::StopAsked,
            Event::Ended,
            Event::Ended,
        ] {
            if let Some(after) = next(phase, event) {
                phase = after;
                seen.push(phase);
            }
        }
        assert_eq!(
            seen,
            [
                Phase::StartPending,
                Phase::Running,
                Phase::StopPending,
                Phase::Stopped
            ]
        );
        assert_eq!(
            next(Phase::StartPending, Event::NotStarted),
            Some(Phase::Stopped)
        );
        assert_eq!(next(Phase::Running, Event::Ended), Some(Phase::Stopped));
        assert!(accepts_stop(Phase::Running));
        assert!(!accepts_stop(Phase::StartPending) && !accepts_stop(Phase::StopPending));
    }

    #[test]
    fn a_server_that_failed_is_a_failure_of_the_service() {
        assert_eq!(exit_codes(0), (0, 0));
        assert_eq!(exit_codes(3), (SERVICE_SPECIFIC_ERROR, 3));
        assert_eq!(exit_codes(-1), (SERVICE_SPECIFIC_ERROR, 1));
    }

    #[test]
    fn the_service_arguments_follow_the_switch_and_stop_names_the_root() {
        assert_eq!(service_arguments(&os(&["serve", "--service"])), None);
        assert_eq!(service_arguments(&[]), None);
        let args = service_arguments(&os(&[
            "--service-control",
            "serve",
            "--service",
            "--scope",
            "system",
            "--state-dir",
            r"D:\Fire State",
        ]))
        .unwrap();
        assert_eq!(
            args,
            os(&[
                "serve",
                "--service",
                "--scope",
                "system",
                "--state-dir",
                r"D:\Fire State"
            ])
        );
        assert_eq!(
            stop_arguments(&args),
            os(&["stop", "--scope", "system", "--state-dir", r"D:\Fire State"])
        );
        assert_eq!(
            stop_arguments(&os(&["serve", "--service", "--scope", "system"])),
            os(&["stop", "--scope", "system"])
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Probation, watched by the release that ran before (spec F17, D-F17-41).
//!
//! The watchdog is the previous release's program. It restarts the service, then reads the
//! server's status every two seconds: **healthy** is the new version answering, in a state other
//! than `error`, with every service that was `ready` before the swap `ready` again, within the
//! deadline. Healthy, it asks the server to commit. Not healthy by the deadline, three exits of
//! the service, or `error`: it stops the service, puts the previous release back, starts it and
//! checks it the same way — `rolled_back` when it serves, `rollback_failed` when it does not.

use std::time::{Duration, Instant};

use fire_types::{ServiceId, WatchState};

use crate::service::ServiceManager;

/// What the server says of itself, as the watchdog reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Health {
    /// The version answering.
    pub version: String,
    /// Whether its state is `error`.
    pub error: bool,
    /// The services that are `ready`.
    pub ready: Vec<ServiceId>,
}

/// The server, as the watchdog reaches it.
pub trait ServerProbe {
    /// Its status, when it answers.
    fn status(&self) -> Option<Health>;
    /// Asks it to commit `sequence`; whether it did.
    fn commit(&self, sequence: u64) -> bool;
}

/// Putting the previous release back: its programs, and the root's documents when they were
/// kept (D-F17-42).
pub trait PutBack {
    /// Puts it back; a sentence when it could not.
    fn put_back(&self) -> Result<(), String>;
}

/// How often the watchdog looks, and how long it waits.
#[derive(Debug, Clone, Copy)]
pub struct Timing {
    /// Between two looks: two seconds.
    pub poll: Duration,
    /// How long the new release has: `updates.health_timeout_seconds`.
    pub timeout: Duration,
}

/// How a probation ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ended {
    /// The new release serves and was committed.
    Committed,
    /// The new release failed its check and the previous one serves again.
    RolledBack {
        /// The check it failed.
        why: String,
    },
    /// The new release failed, and so did the previous one.
    RollbackFailed {
        /// What failed.
        why: String,
    },
}

/// How many exits of the service end a probation.
const EXITS: u32 = 3;

/// Watches the probation of `state` (D-F17-41).
pub fn watch(
    state: &WatchState,
    manager: &dyn ServiceManager,
    probe: &dyn ServerProbe,
    put_back: &dyn PutBack,
    timing: Timing,
) -> Ended {
    let first = match healthy_within(state, &state.to, manager, probe, timing) {
        Ok(()) => {
            if probe.commit(state.sequence) {
                return Ended::Committed;
            }
            "the server did not take the commit".to_owned()
        }
        Err(why) => why,
    };
    let _ = manager.stop();
    if let Err(why) = put_back.put_back() {
        return Ended::RollbackFailed {
            why: format!("{first}; the previous release could not be put back: {why}"),
        };
    }
    match healthy_within(state, &state.from, manager, probe, timing) {
        Ok(()) => Ended::RolledBack { why: first },
        Err(why) => Ended::RollbackFailed {
            why: format!("{first}; the previous release does not serve either: {why}"),
        },
    }
}

/// Starts the service and waits until `version` answers healthy, or says why it did not.
fn healthy_within(
    state: &WatchState,
    version: &str,
    manager: &dyn ServiceManager,
    probe: &dyn ServerProbe,
    timing: Timing,
) -> Result<(), String> {
    manager
        .start()
        .map_err(|error| format!("the service did not start: {error}"))?;
    let deadline = Instant::now() + timing.timeout;
    let mut exits = 0;
    let mut was_running = true;
    // The manager's own count, where it keeps one, from the lowest it says from here on (D-F17-80): a
    // program that ends at once is seldom seen running between two polls, and a manager waiting to
    // start it again says it is starting it.
    let mut fewest: Option<u64> = None;
    loop {
        let health = probe.status();
        if health.as_ref().is_some_and(|answer| answer.error) {
            return Err("the server's state is `error`".to_owned());
        }
        // A ready answer can arrive on the third restart. The restart limit still ends probation.
        if let Some(now) = manager.restarts() {
            let least = fewest.map_or(now, |was| was.min(now));
            fewest = Some(least);
            let restarted = now - least;
            if restarted >= u64::from(EXITS) {
                return Err(format!(
                    "the service exited and was started again by the service manager {restarted} times"
                ));
            }
        }
        if health.is_some_and(|answer| {
            answer.version == version && state.ready.iter().all(|id| answer.ready.contains(id))
        }) {
            return Ok(());
        }
        let running = manager.status().is_ok_and(|status| status.running);
        if was_running && !running {
            exits += 1;
            if exits >= EXITS {
                return Err(format!("the service exited {EXITS} times"));
            }
        }
        was_running = running;
        if Instant::now() >= deadline {
            return Err(format!(
                "{version} did not serve what was ready within {} seconds",
                timing.timeout.as_secs()
            ));
        }
        std::thread::sleep(timing.poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{RecordingServiceManager, ServiceCall, ServiceProgram};
    use fire_types::{Channel, ReleaseTrust, Timestamp};
    use std::cell::{Cell, RefCell};
    use std::path::PathBuf;

    fn state(ready: &[&str]) -> WatchState {
        WatchState {
            schema_version: 1,
            sequence: 12,
            channel: Channel::Edge,
            from: "0.7.0-edge.10".to_owned(),
            to: "0.7.0-edge.12".to_owned(),
            trust: ReleaseTrust::Verified,
            started: Timestamp::now(),
            deadline: Timestamp::now(),
            ready: ready.iter().map(|id| id.parse().unwrap()).collect(),
            root_kept: false,
        }
    }

    /// Answers each status from a script, the last one for ever.
    struct Script {
        answers: RefCell<Vec<Option<Health>>>,
        commits: Cell<u32>,
        accept_commit: bool,
    }

    impl Script {
        fn new(answers: Vec<Option<Health>>) -> Self {
            Self {
                answers: RefCell::new(answers),
                commits: Cell::new(0),
                accept_commit: true,
            }
        }
    }

    impl ServerProbe for Script {
        fn status(&self) -> Option<Health> {
            let mut answers = self.answers.borrow_mut();
            if answers.len() > 1 {
                answers.remove(0)
            } else {
                answers.first().cloned().flatten()
            }
        }
        fn commit(&self, _sequence: u64) -> bool {
            self.commits.set(self.commits.get() + 1);
            self.accept_commit
        }
    }

    struct Back {
        calls: Cell<u32>,
        fails: bool,
    }

    impl PutBack for Back {
        fn put_back(&self) -> Result<(), String> {
            self.calls.set(self.calls.get() + 1);
            if self.fails {
                Err("the disk is full".to_owned())
            } else {
                Ok(())
            }
        }
    }

    fn health(version: &str, ready: &[&str]) -> Health {
        Health {
            version: version.to_owned(),
            error: false,
            ready: ready.iter().map(|id| id.parse().unwrap()).collect(),
        }
    }

    fn manager() -> RecordingServiceManager {
        let manager = RecordingServiceManager::new();
        manager
            .register(&ServiceProgram::serve(
                PathBuf::from("/x/fire"),
                false,
                None,
            ))
            .unwrap();
        manager
    }

    const SVC: &str = "svc_01JD3W5N8Q0000000000000000";

    fn timing(timeout_ms: u64) -> Timing {
        Timing {
            poll: Duration::from_millis(1),
            timeout: Duration::from_millis(timeout_ms),
        }
    }

    #[test]
    fn a_release_that_serves_what_was_ready_is_committed() {
        let manager = manager();
        // Answers first without the service ready, then with it.
        let probe = Script::new(vec![
            None,
            Some(health("0.7.0-edge.12", &[])),
            Some(health("0.7.0-edge.12", &[SVC])),
        ]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[SVC]), &manager, &probe, &back, timing(60_000));
        assert_eq!(ended, Ended::Committed);
        assert_eq!(probe.commits.get(), 1);
        assert_eq!(back.calls.get(), 0);
        assert_eq!(manager.starts(), 1);
    }

    #[test]
    fn a_release_in_error_is_rolled_back_and_the_previous_serves_again() {
        let manager = manager();
        let mut error = health("0.7.0-edge.12", &[]);
        error.error = true;
        let probe = Script::new(vec![Some(error), Some(health("0.7.0-edge.10", &[SVC]))]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[SVC]), &manager, &probe, &back, timing(60_000));
        assert_eq!(
            ended,
            Ended::RolledBack {
                why: "the server's state is `error`".to_owned()
            }
        );
        assert_eq!(back.calls.get(), 1);
        assert_eq!(probe.commits.get(), 0);
        let calls = manager.calls();
        assert!(calls.contains(&ServiceCall::Stop));
        assert_eq!(manager.starts(), 2);
    }

    #[test]
    fn a_release_that_never_serves_is_rolled_back_at_the_deadline() {
        let manager = manager();
        let probe = Script::new(vec![None, Some(health("0.7.0-edge.10", &[]))]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[]), &manager, &probe, &back, timing(20));
        assert!(matches!(ended, Ended::RolledBack { .. }), "{ended:?}");
    }

    /// D-F17-80 (A-F17-36): a release that never serves while the manager counts three restarts is
    /// rolled back at the third, long before its deadline, and the reason names the restarts.
    #[test]
    fn three_restarts_the_manager_counts_roll_back_before_the_deadline() {
        let manager = manager().counting_restarts(&[0, 0, 1, 2, 3]);
        // The new release never answers; the previous one serves as soon as it is back.
        let probe = Script::new(vec![
            None,
            None,
            None,
            None,
            None,
            Some(health("0.7.0-edge.10", &[])),
        ]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let begun = Instant::now();
        let ended = watch(&state(&[]), &manager, &probe, &back, timing(600_000));
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the deadline was waited for"
        );
        let Ended::RolledBack { why } = ended else {
            panic!("{ended:?}")
        };
        assert!(
            why.contains("started again by the service manager 3 times"),
            "{why}"
        );
        assert_eq!(back.calls.get(), 1);
    }

    #[test]
    fn a_healthy_answer_on_the_third_restart_still_rolls_back() {
        let manager = manager().counting_restarts(&[7, 10]);
        let probe = Script::new(vec![
            None,
            Some(health("0.7.0-edge.12", &[SVC])),
            Some(health("0.7.0-edge.10", &[SVC])),
        ]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[SVC]), &manager, &probe, &back, timing(60_000));
        let Ended::RolledBack { why } = ended else {
            panic!("{ended:?}")
        };
        assert!(
            why.contains("started again by the service manager 3 times"),
            "{why}"
        );
        assert_eq!(probe.commits.get(), 0);
        assert_eq!(back.calls.get(), 1);
    }

    #[test]
    fn a_healthy_answer_after_two_restarts_can_commit() {
        let manager = manager().counting_restarts(&[7, 9]);
        let probe = Script::new(vec![None, Some(health("0.7.0-edge.12", &[SVC]))]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[SVC]), &manager, &probe, &back, timing(60_000));
        assert_eq!(ended, Ended::Committed);
        assert_eq!(probe.commits.get(), 1);
        assert_eq!(back.calls.get(), 0);
    }

    /// D-F17-80: a count the manager sets back to nought — systemd's, at a start by hand — is counted
    /// from there, and two restarts are not yet three exits.
    #[test]
    fn a_count_set_back_to_nought_is_counted_from_there() {
        let manager = manager().counting_restarts(&[25, 0, 1, 2]);
        let probe = Script::new(vec![None]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[]), &manager, &probe, &back, timing(50));
        let Ended::RollbackFailed { why } = ended else {
            panic!("{ended:?}")
        };
        // Neither the 25 before nor the two after is three restarts: the deadline ends it.
        assert!(why.contains("did not serve what was ready within"), "{why}");
        assert!(!why.contains("started again"), "{why}");
    }

    #[test]
    fn a_previous_release_that_fails_too_is_rollback_failed() {
        let manager = manager();
        let mut error = health("0.7.0-edge.12", &[]);
        error.error = true;
        let probe = Script::new(vec![Some(error)]);
        let back = Back {
            calls: Cell::new(0),
            fails: false,
        };
        let ended = watch(&state(&[]), &manager, &probe, &back, timing(60_000));
        assert!(matches!(ended, Ended::RollbackFailed { .. }), "{ended:?}");

        let broken = Back {
            calls: Cell::new(0),
            fails: true,
        };
        let probe = Script::new(vec![None]);
        let ended = watch(&state(&[]), &manager, &probe, &broken, timing(10));
        let Ended::RollbackFailed { why } = ended else {
            panic!()
        };
        assert!(why.contains("the disk is full"), "{why}");
    }
}

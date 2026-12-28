// SPDX-License-Identifier: Apache-2.0
//! When Fire could not see itself end, the next Fire cleans up (spec F10, D-F10-21).
//!
//! A `pid.json` that is still there when a supervisor opens names a process that an earlier
//! Fire started and did not stop. It is ended, because this Fire holds neither its containment
//! nor its secret — **but only if it is that process**: one with the recorded id is running,
//! **and** its creation time is the recorded one, **and** its program is the recorded file
//! under this state root. On any other finding the record is stale — the id was given to
//! something else — and it is removed without any process being touched.
//!
//! The three checks and the end are one function of the system-call module, per system; this
//! module reads the record, calls it, and removes the record.

use std::time::Duration;

use fire_state::{RelPath, StateDir, StateLock};
use fire_types::ServiceId;

use crate::os::{Recorded, host};
use crate::record;

/// What a record left behind turned out to name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Found {
    /// No running process has the recorded id. The record was removed.
    NoProcess,
    /// A process has the id and was created at another time. Not touched; the record was
    /// removed.
    AnotherCreationTime,
    /// A process has the id and the creation time and runs another program. Not touched; the
    /// record was removed.
    AnotherProgram,
    /// A process has the id and the system would not say enough about it; or the record names
    /// a program that is not a file under the state root — not a relative path, not there, or
    /// a link that leads out of it. Not known to be Fire's, so not touched; the record was
    /// removed.
    Unreadable,
    /// It was a process Fire started. It was ended and the record was removed.
    Ended,
    /// It was a process Fire started and was told to end, and the system had not reported it
    /// gone in time. The record is kept, so that the next supervisor to open looks again. For
    /// a container: the runtime did not stop or remove it.
    NotGone,
    /// A container that carries this state root's label, left behind by a Fire that did not
    /// see itself end: stopped and removed through its runtime (spec F10, D-F10-105). Its
    /// `pid` is nought: a container's processes are the runtime's.
    ContainerRemoved,
}

/// One record a supervisor found when it opened, and what became of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reconciliation {
    /// The instance the record belongs to.
    pub service_id: ServiceId,
    /// The process id the record named; nought for a container, whose processes are the
    /// runtime's.
    pub pid: u32,
    /// What it turned out to name.
    pub found: Found,
}

/// Looks at the `pid.json` of one instance, if it has one. `None`: there is no record.
pub(crate) fn reconcile(
    dir: &StateDir,
    lock: &StateLock,
    id: ServiceId,
    wait: Duration,
) -> Option<Reconciliation> {
    let recorded = record::read_pid(dir, id)?;
    let found = match program_under_root(dir, &recorded.exe) {
        Some(program) => {
            match host::end_if_started_here(recorded.pid, recorded.started, &program, wait) {
                Recorded::NoProcess => Found::NoProcess,
                Recorded::AnotherCreationTime => Found::AnotherCreationTime,
                Recorded::AnotherProgram => Found::AnotherProgram,
                Recorded::Unreadable => Found::Unreadable,
                Recorded::Ended => Found::Ended,
                Recorded::NotGone => Found::NotGone,
            }
        }
        // A program outside the state root is not one Fire started from it.
        None => Found::Unreadable,
    };
    if found != Found::NotGone {
        record::clear_running(dir, lock, id);
    }
    Some(Reconciliation {
        service_id: id,
        pid: recorded.pid,
        found,
    })
}

/// The recorded program as the real file it is, **if that file is under the real state
/// root**. `None`: the record's path is not a path relative to the state root, the file is not
/// there, or — followed through every link — it is somewhere else.
///
/// The system compares programs by the files they really are, so a link inside the state root
/// that points out of it would otherwise make a program outside the state root count as one
/// Fire started from it. What Fire starts, it starts from a file that is under its own root.
fn program_under_root(dir: &StateDir, exe: &str) -> Option<std::path::PathBuf> {
    let recorded = dir.path(&RelPath::new(exe).ok()?);
    let program = std::fs::canonicalize(recorded).ok()?;
    let root = std::fs::canonicalize(dir.root()).ok()?;
    program.starts_with(root).then_some(program)
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::process::{Child, Command, Stdio};

    use fire_types::Timestamp;
    use fire_types::service::PidRecord;

    use super::*;

    /// A process of this test, ended through its handle when the test ends, however it ends.
    struct Own(Child);

    impl Drop for Own {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    impl Own {
        /// A parallel test can fork while we copy the stand-in and briefly hold the copy
        /// open for writing. As in the controller tests, retry only that refusal to start.
        fn start(command: &mut Command) -> Self {
            let child = command.spawn();
            #[cfg(unix)]
            let child = {
                let mut child = child;
                let begun = std::time::Instant::now();
                while matches!(&child, Err(e) if e.raw_os_error() == Some(libc::ETXTBSY))
                    && begun.elapsed() < Duration::from_secs(30)
                {
                    std::thread::sleep(Duration::from_millis(20));
                    child = command.spawn();
                }
                child
            };
            Self(child.unwrap())
        }

        fn is_running(&mut self) -> bool {
            self.0.try_wait().unwrap().is_none()
        }

        fn ends_within(&mut self, wait: Duration) -> bool {
            let deadline = std::time::Instant::now() + wait;
            while self.is_running() {
                if std::time::Instant::now() >= deadline {
                    return false;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            true
        }
    }

    struct Fixture {
        _root: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
        id: ServiceId,
    }

    const PROGRAM: &str = if cfg!(windows) {
        "engines/one/standin.exe"
    } else {
        "engines/one/standin"
    };
    const OTHER_PROGRAM: &str = if cfg!(windows) {
        "engines/two/standin.exe"
    } else {
        "engines/two/standin"
    };

    impl Fixture {
        fn new() -> Self {
            let root = tempfile::tempdir().unwrap();
            let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
            let dir = StateDir::new(root.path());
            for program in [PROGRAM, OTHER_PROGRAM] {
                let path = dir.path(&RelPath::new(program).unwrap());
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::copy(fire_standin_engine::binary(), path).unwrap();
            }
            let id = ServiceId::generate();
            std::fs::create_dir_all(dir.path(&record::folder(id))).unwrap();
            Self {
                _root: root,
                dir,
                lock,
                id,
            }
        }

        fn path(&self, program: &str) -> std::path::PathBuf {
            self.dir.path(&RelPath::new(program).unwrap())
        }

        /// A stand-in engine started by this test the plain way, in a group of its own as the
        /// launcher would have put it, that idles until it is ended.
        fn start(&self, more: &[&str]) -> Own {
            let mut command = Command::new(self.path(PROGRAM));
            command
                .args(["--lifetime-s", "60"])
                .args(more)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null());
            #[cfg(unix)]
            {
                use std::os::unix::process::CommandExt;
                command.process_group(0);
            }
            Own::start(&mut command)
        }

        fn record(&self, pid: u32, change: impl FnOnce(&mut PidRecord)) {
            let (started, _) = host::identity(pid).expect("the system says what the process is");
            let mut recorded = PidRecord {
                pid,
                started,
                exe: PROGRAM.to_owned(),
                port: 0,
                fire_pid: std::process::id(),
                at: Timestamp::now(),
                confinement: None,
                account: None,
            };
            change(&mut recorded);
            record::write_pid(&self.dir, &self.lock, self.id, &recorded).unwrap();
        }

        fn reconcile(&self) -> Found {
            reconcile(&self.dir, &self.lock, self.id, Duration::from_secs(5))
                .expect("there is a record")
                .found
        }

        fn has_record(&self) -> bool {
            self.dir.path(&record::pid_json(self.id)).exists()
        }
    }

    #[test]
    fn the_test_reads_the_program_of_its_own_process() {
        let fixture = Fixture::new();
        let engine = fixture.start(&["--never-ready"]);
        let (_, program) = host::identity(engine.0.id()).unwrap();
        assert!(
            crate::os::same_file(&program, &fixture.path(PROGRAM)),
            "{program:?}"
        );
        assert!(!crate::os::same_file(&program, Path::new("no such file")));
    }

    #[test]
    fn another_creation_time_is_not_ours() {
        let fixture = Fixture::new();
        let mut engine = fixture.start(&["--never-ready"]);
        fixture.record(engine.0.id(), |recorded| recorded.started.ticks += 1);
        assert_eq!(fixture.reconcile(), Found::AnotherCreationTime);
        assert!(engine.is_running(), "a process with a reused id was ended");
        assert!(!fixture.has_record(), "a stale record is removed");
    }

    #[test]
    fn another_program_path_is_not_ours() {
        let fixture = Fixture::new();
        let mut engine = fixture.start(&["--never-ready"]);
        fixture.record(engine.0.id(), |recorded| {
            recorded.exe = OTHER_PROGRAM.to_owned();
        });
        assert_eq!(fixture.reconcile(), Found::AnotherProgram);
        assert!(
            engine.is_running(),
            "a process running another program was ended"
        );
        assert!(!fixture.has_record());

        // A record that points outside the state root names nothing Fire started from it.
        fixture.record(engine.0.id(), |recorded| {
            recorded.exe = "../elsewhere".to_owned();
        });
        assert_eq!(fixture.reconcile(), Found::Unreadable);
        assert!(engine.is_running());
        assert!(!fixture.has_record());
    }

    /// A link inside the state root that leads to a program outside it: the process really
    /// runs that outside program, at the recorded time, under the recorded id — and is not
    /// one Fire started from its state root.
    #[test]
    fn a_link_out_of_the_state_root_is_not_ours() {
        let fixture = Fixture::new();
        let outside = tempfile::tempdir().unwrap();
        let program = outside.path().join(if cfg!(windows) {
            "standin.exe"
        } else {
            "standin"
        });
        std::fs::copy(fire_standin_engine::binary(), &program).unwrap();
        let link = fixture.path("engines/one/linked");
        #[cfg(windows)]
        let linked = std::os::windows::fs::symlink_file(&program, &link);
        #[cfg(unix)]
        let linked = std::os::unix::fs::symlink(&program, &link);
        if let Err(error) = linked {
            // Windows lets a process make a link only with a privilege, or in developer mode.
            // Without it there is no link to test with, and the test says so.
            eprintln!("this system would not make a link ({error}): the guard is not shown here");
            return;
        }
        assert!(
            crate::os::same_file(&link, &program),
            "the link and the program are one file to the system"
        );

        let mut command = Command::new(&program);
        command
            .args(["--lifetime-s", "60", "--never-ready"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut engine = Own::start(&mut command);
        fixture.record(engine.0.id(), |recorded| {
            recorded.exe = "engines/one/linked".to_owned();
        });
        assert_eq!(fixture.reconcile(), Found::Unreadable);
        assert!(
            engine.is_running(),
            "a program outside the state root was ended"
        );
        assert!(!fixture.has_record());
        assert_eq!(program_under_root(&fixture.dir, "engines/one/linked"), None);
        assert!(program_under_root(&fixture.dir, PROGRAM).is_some());
        assert_eq!(
            program_under_root(&fixture.dir, "engines/one/no-such-file"),
            None
        );
    }

    #[test]
    fn a_record_of_a_process_that_is_gone_is_removed() {
        let fixture = Fixture::new();
        let mut engine = fixture.start(&["--never-ready"]);
        fixture.record(engine.0.id(), |_| {});
        engine.0.kill().unwrap();
        engine.0.wait().unwrap();
        // The id may have been given to something else by now; whatever has it is not ended.
        assert_ne!(fixture.reconcile(), Found::Ended);
        assert!(!fixture.has_record());
    }

    #[test]
    fn a_real_orphan_is_ended() {
        let fixture = Fixture::new();
        let mut engine = fixture.start(&["--never-ready"]);
        fixture.record(engine.0.id(), |_| {});
        assert_eq!(fixture.reconcile(), Found::Ended);
        assert!(
            engine.ends_within(Duration::from_secs(5)),
            "the orphan lives on"
        );
        assert!(!fixture.has_record());
    }

    #[test]
    fn an_instance_with_no_record_is_left_alone() {
        let fixture = Fixture::new();
        assert_eq!(
            reconcile(
                &fixture.dir,
                &fixture.lock,
                fixture.id,
                Duration::from_secs(1)
            ),
            None
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! `fire state`, `fire state init` and `fire state hold` (spec F15, D-F15-6 to D-F15-8).

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fire_state::{
    InitOptions, LAYOUT_VERSION, LockStatus, Os, ProcessEnv, Resolved, StateLock, layout,
};
use fire_types::{InstallRecord, InstallScope, LockHolder};
use serde::Serialize;

use crate::build_info;
use crate::cli::GlobalArgs;
use crate::exit::CliError;
use crate::output::{self, Report};

/// The document `fire state --json` and `fire state init --json` print.
#[derive(Debug, Serialize)]
struct StateReport {
    root: String,
    root_source: &'static str,
    scope: InstallScope,
    exists: bool,
    initialised: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    layout_version: Option<u32>,
    supported_layout_version: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    install: Option<InstallRecord>,
    lock: LockReport,
    /// Only for `init`: whether this call created the root.
    #[serde(skip_serializing_if = "Option::is_none")]
    created: Option<bool>,
}

#[derive(Debug, Serialize)]
struct LockReport {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    holder: Option<LockHolder>,
}

/// The document `fire state hold --json` prints once it has the lock.
#[derive(Debug, Serialize)]
struct HoldReport {
    holding: bool,
    root: String,
    pid: u32,
    seconds: u64,
}

/// `fire state` / `fire state show`: reads, never writes.
pub(crate) fn show(global: &GlobalArgs) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let report = describe(&resolved, None)?;
    Ok(Report::new(&report, text(&report)))
}

/// `fire state init`: creates the state root under the single-writer lock.
pub(crate) fn init(global: &GlobalArgs) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let options = InitOptions {
        scope: resolved.scope,
        version: build_info::VERSION.to_owned(),
        channel: build_info::channel(),
    };
    // On Windows a user root whose folder this creates is given an access list of its own
    // (spec F01, D-F01-36): the account, SYSTEM and the Administrators group.
    #[cfg(windows)]
    let user: Option<&dyn fire_state::AccessGuard> = Some(&fire_engines::confine::UserRootAccess);
    #[cfg(not(windows))]
    let user: Option<&dyn fire_state::AccessGuard> = None;
    // The machine itself, or the stand-in a test names (spec F17, D-F17-73).
    let machine = crate::machine::Machine::current();
    let outcome = init_root(&resolved, &options, Os::current(), (&machine, user))?;
    let report = describe(&resolved, Some(outcome.created))?;
    Ok(Report::new(&report, text(&report)))
}

/// What `fire state init` asks of the machine for a system root on Windows (spec F01,
/// D-F01-40): whether this process is an administrator, and the access list a system root is
/// given. Tests hand in a fake; the real one is `fire-helper`'s.
pub(crate) trait SystemRoot {
    /// Whether this process runs as an administrator, elevated.
    fn administrator(&self) -> bool;

    /// The access list a system root is given and checked against. `None`: this build has
    /// none for its system, where the folder's mode is the rule (Linux and macOS).
    fn access(&self) -> Option<&dyn fire_state::AccessGuard>;
}

/// What the refusal says when a system root on Windows is asked for by a process that is no
/// administrator (spec F01, D-F01-40).
pub(crate) const SYSTEM_ROOT_NEEDS_AN_ADMINISTRATOR: &str = "a system state root on Windows \
     belongs to SYSTEM and the Administrators group alone, so it is made, and used, by a \
     process that runs as an administrator, and this one does not. Open a terminal with \"Run \
     as administrator\" and run `fire state init --scope system` there; every later `fire` \
     command at system scope runs from such a terminal too. Nothing was created";

/// Creates the root, at system scope on Windows with its access list and only from a process
/// that is an administrator (spec F01, D-F01-40). On Linux and macOS a system root keeps the
/// folder's mode as its rule (D-F01-33). A user root is handed `user`, the list a user root's
/// folder is given when this call creates it (D-F01-36), where the system has one.
pub(crate) fn init_root(
    resolved: &Resolved,
    options: &InitOptions,
    os: Os,
    (machine, user): (&dyn SystemRoot, Option<&dyn fire_state::AccessGuard>),
) -> Result<fire_state::InitOutcome, CliError> {
    if resolved.scope == InstallScope::System && os == Os::Windows {
        // Asked before anything is created: a folder made by a process that cannot give it
        // its access list would be left readable by every local user.
        if !machine.administrator() {
            return Err(CliError {
                code: crate::exit::ExitCode::PermissionDenied,
                message: SYSTEM_ROOT_NEEDS_AN_ADMINISTRATOR.to_owned(),
                holder_pid: None,
                reason: None,
            });
        }
        return Ok(layout::init_guarded(
            &resolved.root,
            options,
            machine.access(),
        )?);
    }
    let guard = if resolved.scope == InstallScope::User {
        user
    } else {
        None
    };
    Ok(layout::init_guarded(&resolved.root, options, guard)?)
}

/// `fire state hold`: takes the lock, says so, keeps it for `seconds`, releases it.
///
/// It prints its own line as soon as it holds the lock, so another terminal can act on it; the
/// returned report is therefore empty.
pub(crate) fn hold(global: &GlobalArgs, seconds: u64) -> Result<(), CliError> {
    let resolved = resolve(global)?;
    layout::check_writable(&resolved.root)?;
    let lock = StateLock::acquire(&resolved.root, "hold", build_info::VERSION)?;

    let document = HoldReport {
        holding: true,
        root: resolved.root.display().to_string(),
        pid: lock.holder().pid,
        seconds,
    };
    let line = format!(
        "holding the lock of {} as process {} for {seconds} s (diagnostic)",
        document.root, document.pid
    );
    output::print_report(global.json, &Report::new(&document, line));

    let until = Instant::now() + Duration::from_secs(seconds);
    while Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    drop(lock);
    Ok(())
}

fn resolve(global: &GlobalArgs) -> Result<Resolved, CliError> {
    let scope = global.scope.map(InstallScope::from);
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        scope,
        Os::current(),
        &ProcessEnv,
    )?)
}

fn describe(resolved: &Resolved, created: Option<bool>) -> Result<StateReport, CliError> {
    let inspection = fire_state::inspect(&resolved.root)?;
    let lock = match StateLock::status(&resolved.root)? {
        LockStatus::Free => LockReport {
            state: "free",
            holder: None,
        },
        LockStatus::Held(holder) => LockReport {
            state: "held",
            holder,
        },
        LockStatus::Stale(holder) => LockReport {
            state: "stale",
            holder: Some(holder),
        },
    };
    Ok(StateReport {
        root: resolved.root.display().to_string(),
        root_source: resolved.root_source.as_str(),
        scope: resolved.scope,
        exists: inspection.exists,
        initialised: inspection.initialised,
        layout_version: inspection.layout_version,
        supported_layout_version: LAYOUT_VERSION,
        install: inspection.install,
        lock,
        created,
    })
}

fn text(report: &StateReport) -> String {
    let yes_no = |flag: bool| if flag { "yes" } else { "no" };
    let mut text = String::new();
    if let Some(created) = report.created {
        let outcome = if created {
            "created the state root"
        } else {
            "the state root was already initialised; nothing changed"
        };
        let _ = writeln!(text, "{outcome}");
    }
    let _ = writeln!(
        text,
        "state root:   {} ({})",
        report.root, report.root_source
    );
    let _ = writeln!(text, "scope:        {}", report.scope.as_str());
    let _ = writeln!(text, "exists:       {}", yes_no(report.exists));
    let layout = report.layout_version.map_or_else(String::new, |version| {
        format!(" (layout {version}; this fire writes layout {LAYOUT_VERSION})")
    });
    let _ = writeln!(text, "initialised:  {}{layout}", yes_no(report.initialised));
    if let Some(install) = &report.install {
        let _ = writeln!(text, "machine:      {}", install.machine_id);
        let _ = writeln!(
            text,
            "installed:    {} by fire {} ({})",
            install.created,
            install.version,
            install.channel.as_str()
        );
    }
    let lock = match (&report.lock.holder, report.lock.state) {
        (Some(holder), "held") => format!(
            "held by process {} ({}, fire {}, since {})",
            holder.pid, holder.purpose, holder.version, holder.since
        ),
        (None, "held") => "held by another process".to_owned(),
        (Some(holder), "stale") => format!(
            "free (process {} left its record behind; the next holder replaces it)",
            holder.pid
        ),
        _ => "free".to_owned(),
    };
    let _ = write!(text, "lock:         {lock}");
    text
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use fire_state::{FakeGuard, RootSource};

    /// A machine that says what it is told: an administrator or not, with a fake access list.
    struct Told {
        administrator: bool,
        guard: FakeGuard,
    }

    impl SystemRoot for Told {
        fn administrator(&self) -> bool {
            self.administrator
        }

        fn access(&self) -> Option<&dyn fire_state::AccessGuard> {
            Some(&self.guard)
        }
    }

    fn told(administrator: bool, too_wide: bool) -> Told {
        Told {
            administrator,
            guard: FakeGuard {
                too_wide,
                ..FakeGuard::default()
            },
        }
    }

    fn system_root(root: &std::path::Path) -> (Resolved, InitOptions) {
        (
            Resolved {
                root: root.to_path_buf(),
                root_source: RootSource::Flag,
                scope: InstallScope::System,
            },
            InitOptions {
                scope: InstallScope::System,
                version: "0.0.0-test".to_owned(),
                channel: fire_types::Channel::Edge,
            },
        )
    }

    /// Spec F01, D-F01-40: on Windows a process that is no administrator is refused with exit
    /// 6 before anything is created, and says how to go on; the access list is never asked.
    #[test]
    fn a_system_root_on_windows_is_refused_to_a_process_that_is_no_administrator() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("Ever").join("Fire");
        let (resolved, options) = system_root(&root);
        let machine = told(false, false);
        let refused = init_root(&resolved, &options, Os::Windows, (&machine, None)).unwrap_err();
        assert_eq!(refused.code, crate::exit::ExitCode::PermissionDenied);
        assert!(
            refused.message.contains("Run as administrator"),
            "{}",
            refused.message
        );
        assert!(!root.exists());
        assert_eq!(machine.guard.calls.borrow().len(), 0);
    }

    /// Spec F01, D-F01-40: from an administrator the root is given its access list before
    /// anything is written in it and checked when it is complete; a list that grants anyone
    /// else a right is exit 6.
    #[test]
    fn an_administrator_makes_a_system_root_with_its_access_list() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("Ever").join("Fire");
        let (resolved, options) = system_root(&root);
        let machine = told(true, false);
        let made = init_root(&resolved, &options, Os::Windows, (&machine, None)).unwrap();
        assert!(made.created);
        assert_eq!(made.install.scope, InstallScope::System);
        let calls: Vec<&str> = machine
            .guard
            .calls
            .borrow()
            .iter()
            .map(|(call, _)| *call)
            .collect();
        assert_eq!(calls, ["make", "check"]);
        assert!(root.join("fire.json").is_file());

        let other = parent.path().join("wide");
        let (resolved, options) = system_root(&other);
        let refused =
            init_root(&resolved, &options, Os::Windows, (&told(true, true), None)).unwrap_err();
        assert_eq!(refused.code, crate::exit::ExitCode::PermissionDenied);
    }

    /// Elsewhere the token is not asked: a system root on Linux and macOS is the folder's mode
    /// (D-F01-33), and a user root needs no administrator anywhere — it is handed the user
    /// root's own list, made on the folder this call creates (D-F01-36).
    #[test]
    fn only_a_system_root_on_windows_asks_for_an_administrator() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("user");
        let (mut resolved, mut options) = system_root(&root);
        resolved.scope = InstallScope::User;
        options.scope = InstallScope::User;
        let machine = told(false, true);
        let user = FakeGuard::default();
        assert!(
            init_root(&resolved, &options, Os::Windows, (&machine, Some(&user)))
                .unwrap()
                .created
        );
        assert_eq!(machine.guard.calls.borrow().len(), 0);
        assert_eq!(*user.calls.borrow(), [("make", root)]);
        #[cfg(unix)]
        {
            let (resolved, options) = system_root(&parent.path().join("system"));
            assert!(
                init_root(&resolved, &options, Os::Linux, (&machine, None))
                    .unwrap()
                    .created
            );
            assert_eq!(machine.guard.calls.borrow().len(), 0);
        }
    }
}

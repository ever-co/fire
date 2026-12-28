// SPDX-License-Identifier: Apache-2.0
//! The machine, or its stand-in, for what system scope does to the whole machine (spec F17,
//! D-F17-73; spec F01, D-F01-54).
//!
//! Registering the system service, asking whether this process is an administrator, giving a
//! system root its access list and checking it at every open: each goes through [`Machine`].
//! A debug build reads `FIRE_TEST_MACHINE` — a folder of the test's — and then sends every such
//! act to the stand-in kept there ([`fire_update::service::standin`]), so the tests of system
//! scope run on any machine without changing it. A release build never reads the variable.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use fire_engines::EngineAccount;
use fire_engines::account::{self, Account, FolderAct, RunAs, Standing};
use fire_engines::env::System;
use fire_state::{AccessGuard, Env, Os, Resolved, StateError};
use fire_types::InstallScope;
use fire_update::service::standin::MachineStandin;
use fire_update::service::{CommandRunner, ServiceManager, SystemRunner};
use fire_update::{Reason, UpdateError};
use serde::Serialize;

use crate::commands::state::SystemRoot;
use crate::engine_account::{self as tools, Call};
use crate::exit::{CliError, ExitCode};

/// The variable that names the stand-in's folder (debug builds only).
pub(crate) const STANDIN_ENV: &str = "FIRE_TEST_MACHINE";

/// The machine itself, or its stand-in.
pub(crate) enum Machine {
    /// The real one.
    Real,
    /// The stand-in kept in a test's folder.
    Standin(MachineStandin),
}

impl Machine {
    /// This process's machine: the stand-in when a debug build is given one, else the real one.
    pub(crate) fn current() -> Self {
        #[cfg(debug_assertions)]
        if let Some(folder) = std::env::var_os(STANDIN_ENV).filter(|value| !value.is_empty()) {
            return Self::Standin(MachineStandin::new(PathBuf::from(folder)));
        }
        Self::Real
    }

    /// The service manager at `scope`: the per-user one is always the machine's own (it needs
    /// no administrator, D-F17-34); the system's is the stand-in's when there is one.
    pub(crate) fn service_manager(
        &self,
        root: &Path,
        scope: InstallScope,
    ) -> Box<dyn ServiceManager> {
        match (self, scope) {
            (Self::Standin(standin), InstallScope::System) => Box::new(standin.service_manager()),
            _ => fire_update::service::for_scope(root, scope),
        }
    }

    /// Refuses a process that is no administrator before anything machine-wide is changed
    /// (D-F17-70): exit 6, `SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR`.
    pub(crate) fn require_administrator(&self, what: &str) -> Result<(), CliError> {
        if self.administrator() {
            return Ok(());
        }
        Err(CliError {
            code: ExitCode::PermissionDenied,
            message: format!(
                "{what} is machine-wide, and only an administrator may do it: run it as root \
                 (Linux and macOS) or from a terminal started with \"Run as administrator\" \
                 (Windows). Nothing was changed"
            ),
            holder_pid: None,
            reason: Some(SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR),
        })
    }

    /// The programs the service of the whole machine starts, every link resolved, when only an
    /// administrator could replace them (spec F17, D-F17-88): `program`, the `fire` running, and
    /// on Windows the launcher beside it. Asked before anything is changed; exit 6,
    /// `SYSTEM_SERVICE_PROGRAM_REPLACEABLE`. The stand-in records the question, and refuses when
    /// its folder holds [`STANDIN_REPLACEABLE`].
    pub(crate) fn program_for_the_machine(&self, program: &Path) -> Result<PathBuf, CliError> {
        let checked = match self {
            Self::Real => {
                let launcher = program.with_file_name(crate::commands::service::LAUNCHER);
                if cfg!(windows) && launcher.is_file() {
                    fire_helper::placed::for_the_machine(&launcher)
                } else {
                    Ok(launcher)
                }
                .and_then(|_| fire_helper::placed::for_the_machine(program))
            }
            Self::Standin(standin) => {
                standin.record(&serde_json::json!({ "act": "check_program", "program": program }));
                if standin.folder().join(STANDIN_REPLACEABLE).is_file() {
                    Err(format!("{} is not root's", program.display()))
                } else {
                    Ok(program.to_path_buf())
                }
            }
        };
        checked.map_err(|why| CliError {
            code: ExitCode::PermissionDenied,
            message: format!(
                "the service of the whole machine starts {} as the administrator account whenever \
                 the computer starts, and an account that is no administrator could replace it: \
                 {why}. Place Fire where only an administrator writes (`install.sh --prefix \
                 /usr/local` or `--prefix /opt/ever-fire` through sudo, `install.ps1 -Scope \
                 Machine`) and run this again with that `fire`. Nothing was changed",
                program.display()
            ),
            holder_pid: None,
            reason: Some(SYSTEM_SERVICE_PROGRAM_REPLACEABLE),
        })
    }

    /// Checks a system root at an open (spec F01, D-F01-54): on Linux and macOS its mode and its
    /// owner (root, or the account that opens it); on Windows its access list. The stand-in
    /// records the check, and on Linux and macOS still makes it, since it only reads. The mode
    /// may let the engines' account's group pass through (spec F19, D-F19-63).
    pub(crate) fn check_system_root(&self, root: &Path) -> Result<(), StateError> {
        if let Self::Standin(standin) = self {
            standin.record(&serde_json::json!({ "act": "check_root", "root": root }));
        }
        #[cfg(unix)]
        {
            fire_state::check_system_modes(root, self.engines_group())?;
            fire_state::check_owner(root, fire_helper::launch::account_id())?;
        }
        #[cfg(windows)]
        if matches!(self, Self::Real) {
            fire_helper::SystemRootAccess.check(root)?;
        }
        Ok(())
    }
}

/// The engines' account as `fire install --scope system` leaves it (spec F19, D-F19-61).
#[derive(Debug, Clone, Serialize)]
pub(crate) struct EngineAccountMade {
    /// Its name.
    pub(crate) name: &'static str,
    /// Whether this install made it: `false` when it was there already.
    pub(crate) made: bool,
    /// Whether this system has it: every system does (D-F19-66); kept for the readers of the
    /// document.
    pub(crate) built: bool,
    /// The card's device groups the account is in after the install (spec F19, D-F19-74):
    /// Linux; empty elsewhere, and for an account that was there and is in none.
    pub(crate) device_groups: Vec<String>,
}

/// Where the machine's stand-in keeps whether the engines' account "exists".
const STANDIN_ACCOUNT: &str = "engine-account";

impl Machine {
    /// Makes the machine's stand-in the engines' account of every supervisor of a system root in
    /// this process (spec F19, D-F19-64). The real machine needs nothing: a supervisor takes the
    /// system's own account by itself.
    pub(crate) fn account_for_this_process(&self) {
        if let Self::Standin(standin) = self {
            account::use_in_this_process(Box::new(StandinAccount(standin.clone())));
        }
    }

    /// The engines' account's group, which a system root may let pass through (spec F19,
    /// D-F19-63). The stand-in's roots are the test's folders and keep their modes: none.
    #[cfg_attr(not(unix), allow(dead_code))]
    fn engines_group(&self) -> Option<u32> {
        match self {
            Self::Real => fire_engines::SystemAccount
                .find()
                .ok()
                .flatten()
                .map(|found| found.gid),
            Self::Standin(_) => None,
        }
    }

    /// Makes the engines' account, or finds it made (spec F19, D-F19-61, D-F19-66): after the
    /// attachment and before the service. One that cannot be made is exit 48,
    /// `SERVICE_REGISTER_FAILED`.
    pub(crate) fn make_engine_account(&self) -> Result<EngineAccountMade, CliError> {
        let name = account::name();
        let left = |made, device_groups: Vec<String>| EngineAccountMade {
            name,
            made,
            built: true,
            device_groups,
        };
        let failed = |message: String| {
            crate::commands::update::refused(UpdateError::refused(
                Reason::ServiceRegisterFailed,
                format!(
                    "the engines' account {name} could not be made: {message}. The install is \
                     kept; `fire install --scope system` tries again"
                ),
            ))
        };
        // One already there is adopted only when it is an ordinary account (D-F19-73).
        let adopted = |standing: Option<Standing>, device_groups: Vec<String>| {
            let why = standing.map_or_else(Vec::new, |standing| {
                tools::too_much(&standing, System::HOST)
            });
            if why.is_empty() {
                return Ok(left(false, device_groups));
            }
            Err(crate::commands::update::refused(UpdateError::refused(
                Reason::ServiceRegisterFailed,
                format!(
                    "an account named {name} is already on this machine, and engines may not run \
                     as it: {}. Remove it, or make it an ordinary account that cannot sign in, and \
                     run `fire install --scope system` again; the install is kept",
                    why.join("; ")
                ),
            )))
        };
        match self {
            Self::Standin(standin) => {
                let place = standin.folder().join(STANDIN_ACCOUNT);
                // The stand-in's machine has both of a card's device groups, on Linux.
                let groups: &[&str] = if System::HOST == System::Linux {
                    &account::DEVICE_GROUPS
                } else {
                    &[]
                };
                if place.is_file() {
                    let standing = standin_standing(&place);
                    let in_groups = groups
                        .iter()
                        .filter(|group| standing.groups.iter().any(|mine| mine == *group))
                        .map(|group| (*group).to_owned())
                        .collect();
                    return adopted(Some(standing), in_groups);
                }
                let calls = tools::make_calls(System::HOST, tools::MACOS_IDS.0, groups);
                standin.record(&serde_json::json!({
                    "act": "make_engine_account",
                    "name": name,
                    "calls": rendered(&calls),
                }));
                std::fs::create_dir_all(standin.folder())
                    .and_then(|()| std::fs::write(&place, name))
                    .map_err(|error| failed(error.to_string()))?;
                Ok(left(
                    true,
                    groups.iter().map(|group| (*group).to_owned()).collect(),
                ))
            }
            Self::Real => {
                if let Some(found) = fire_engines::SystemAccount
                    .find()
                    .map_err(|error| failed(error.to_string()))?
                {
                    return adopted(
                        account::standing(&found).map_err(|error| failed(error.to_string()))?,
                        device_group_names(&found),
                    );
                }
                #[cfg(windows)]
                windows_account::make(name).map_err(failed)?;
                #[cfg(not(windows))]
                make_with_tools().map_err(failed)?;
                match fire_engines::SystemAccount.find() {
                    Ok(Some(found)) => Ok(left(true, device_group_names(&found))),
                    Ok(None) => Err(failed(
                        "the system does not list it after it was made".to_owned(),
                    )),
                    Err(error) => Err(failed(error.to_string())),
                }
            }
        }
    }

    /// Gives back what the engines' account was given under `root` (D-F19-63, D-F19-67), then
    /// removes the account when an install of the root made it (`made`, D-F19-73) — after the
    /// service is unregistered (spec F19, D-F19-61, D-F19-66). One that was there before is
    /// kept. `Err`: what is left, and how to remove it by hand; the uninstall goes on.
    pub(crate) fn remove_engine_account(
        &self,
        root: &Path,
        made: bool,
    ) -> Result<AccountAfter, String> {
        let name = account::name();
        let calls = tools::remove_calls(System::HOST);
        match self {
            Self::Standin(standin) => {
                let place = standin.folder().join(STANDIN_ACCOUNT);
                if !place.is_file() {
                    return Ok(AccountAfter::Absent);
                }
                standin.record(&serde_json::json!({ "act": "give_back", "root": root }));
                if !made {
                    return Ok(AccountAfter::Kept(name));
                }
                standin.record(&serde_json::json!({
                    "act": "remove_engine_account",
                    "name": name,
                    "calls": rendered(&calls),
                }));
                std::fs::remove_file(&place).map_err(|error| error.to_string())?;
                Ok(AccountAfter::Removed(name))
            }
            Self::Real => {
                let found = fire_engines::SystemAccount
                    .find()
                    .map_err(|error| format!("{name}: it could not be read ({error})"))?;
                let Some(found) = found else {
                    return Ok(AccountAfter::Absent);
                };
                if root.exists() {
                    let give_back = FolderAct::GiveBack {
                        path: root.to_path_buf(),
                    };
                    fire_engines::SystemAccount
                        .apply(root, &give_back, &found)
                        .map_err(|error| {
                            format!(
                                "{name}: kept, because what it owns under {} could not be given \
                                 back ({error})",
                                root.display()
                            )
                        })?;
                }
                if !made {
                    return Ok(AccountAfter::Kept(name));
                }
                let by_hand = |error: String| {
                    format!(
                        "{name}: {error}; remove it by hand: {}",
                        tools::by_hand(System::HOST)
                    )
                };
                #[cfg(windows)]
                windows_account::remove(name, found.sid.as_deref().unwrap_or_default())
                    .map_err(by_hand)?;
                #[cfg(not(windows))]
                for call in &calls {
                    run(call).map_err(by_hand)?;
                }
                Ok(AccountAfter::Removed(name))
            }
        }
    }
}

/// The names of the card's device groups the system's account `found` is in (D-F19-74).
fn device_group_names(found: &Account) -> Vec<String> {
    account::device_groups_of(found)
        .into_iter()
        .map(|(group, _)| group.to_owned())
        .collect()
}

/// The engines' account after an uninstall (spec F19, D-F19-73).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AccountAfter {
    /// There was none.
    Absent,
    /// An install of the root made it, and it is removed.
    Removed(&'static str),
    /// It was there before Fire's install, and is the machine's to keep.
    Kept(&'static str),
}

/// What the stand-in's account is (D-F19-73): the one it made is ordinary; a test that places
/// one before the install describes it as an object — `uid`, `groups`, `shell`,
/// `administrator` — and what it leaves out is ordinary.
fn standin_standing(place: &Path) -> Standing {
    let described: serde_json::Value = std::fs::read_to_string(place)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    Standing {
        uid: described["uid"]
            .as_u64()
            .and_then(|uid| u32::try_from(uid).ok())
            .unwrap_or(990),
        groups: described["groups"].as_array().map_or_else(
            || vec![account::name().to_owned()],
            |groups| {
                groups
                    .iter()
                    .filter_map(|group| group.as_str().map(str::to_owned))
                    .collect()
            },
        ),
        shell: Some(
            described["shell"]
                .as_str()
                .unwrap_or(tools::NO_SIGN_IN[0])
                .to_owned(),
        ),
        administrator: described["administrator"].as_bool().unwrap_or(false),
    }
}

/// Makes the engines' account with the system's tools (Linux and macOS, D-F19-61): on macOS
/// with the first id from 200 to 399 neither of `dscl`'s lists holds.
#[cfg(not(windows))]
fn make_with_tools() -> Result<(), String> {
    let id = if System::HOST == System::Macos {
        let [users, groups] = tools::macos_list_calls();
        let users = run(&users)?;
        let groups = run(&groups)?;
        tools::macos_free_id(&users, &groups).ok_or_else(|| {
            format!(
                "no id from {} to {} is free",
                tools::MACOS_IDS.0,
                tools::MACOS_IDS.1
            )
        })?
    } else {
        0
    };
    // The card's device groups this machine has (D-F19-74).
    let groups: Vec<&str> = account::device_groups()
        .into_iter()
        .map(|(group, _)| group)
        .collect();
    for call in tools::make_calls(System::HOST, id, &groups) {
        run(&call)?;
    }
    Ok(())
}

/// The engines' account on Windows, through fire-helper's acts (spec F19, D-F19-66), in the
/// order of `engine_account`'s calls. Run by nothing on the build machine: its proof waits for a
/// Windows test machine.
#[cfg(windows)]
mod windows_account {
    use fire_engines::EngineAccount;
    use fire_helper::engine_account as acts;

    /// The user, its rights, off the sign-in screen — whole or not at all: an act that fails
    /// after the user was made removes what was done before it.
    pub(super) fn make(name: &str) -> Result<(), String> {
        acts::add_user(name, &acts::new_password()?)?;
        let undo = |error: String, rights: Option<&str>| {
            if let Some(sid) = rights {
                let _ = acts::remove_rights(sid);
            }
            let _ = acts::delete_user(name);
            error
        };
        let sid = match fire_engines::SystemAccount.find() {
            Ok(Some(found)) => found.sid.unwrap_or_default(),
            Ok(None) => {
                return Err(undo(
                    "the system does not list it after it was made".to_owned(),
                    None,
                ));
            }
            Err(error) => return Err(undo(error.to_string(), None)),
        };
        acts::add_rights(&sid).map_err(|error| undo(error, Some(&sid)))?;
        acts::hide(name).map_err(|error| undo(error, Some(&sid)))
    }

    /// Its rights, its sign-in value, then the user.
    pub(super) fn remove(name: &str, sid: &str) -> Result<(), String> {
        acts::remove_rights(sid)?;
        acts::unhide(name)?;
        acts::delete_user(name)
    }
}

/// Runs one call of the system's tools; what it printed when it succeeded, or why it did not.
/// Windows has no tool to run for the account.
#[cfg_attr(windows, allow(dead_code))]
fn run(call: &Call) -> Result<String, String> {
    let args: Vec<OsString> = call.args.iter().map(OsString::from).collect();
    let ran = SystemRunner
        .run(Path::new(call.program), &args)
        .map_err(|error| format!("{} could not be run: {error}", call.program))?;
    if !ran.ok() {
        return Err(format!(
            "{} exited {:?}: {}",
            call.program,
            ran.code,
            ran.stderr.lines().next().unwrap_or("")
        ));
    }
    Ok(ran.stdout)
}

/// The calls as the stand-in records them: the tool and its arguments, one line each.
fn rendered(calls: &[Call]) -> Vec<String> {
    calls
        .iter()
        .map(|call| format!("{} {}", call.program, call.args.join(" ")))
        .collect()
}

/// The machine's stand-in as the engines' account (spec F19, D-F19-64): it "exists" once the
/// stand-in made it, records every act of a start, and gives a child no other user.
struct StandinAccount(MachineStandin);

impl EngineAccount for StandinAccount {
    fn find(&self) -> std::io::Result<Option<Account>> {
        Ok(self
            .0
            .folder()
            .join(STANDIN_ACCOUNT)
            .is_file()
            .then(|| Account {
                name: account::name().to_owned(),
                uid: 0,
                gid: 0,
                sid: None,
            }))
    }

    fn apply(&self, _root: &Path, act: &FolderAct, _account: &Account) -> std::io::Result<()> {
        self.0.record(&serde_json::json!({
            "act": "engine_folder",
            "what": act.word(),
            "path": act.path(),
        }));
        Ok(())
    }

    fn starts_as(&self, account: &Account) -> Option<RunAs> {
        self.0
            .record(&serde_json::json!({ "act": "start_as", "name": account.name }));
        None
    }
}

/// The reason of a machine-wide act refused to a process that is no administrator.
pub(crate) const SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR: &str = "SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR";

/// The reason of a service of the whole machine refused a program others could replace.
pub(crate) const SYSTEM_SERVICE_PROGRAM_REPLACEABLE: &str = "SYSTEM_SERVICE_PROGRAM_REPLACEABLE";

/// The file that tells the machine's stand-in that others could replace the program.
const STANDIN_REPLACEABLE: &str = "program-replaceable";

/// What `fire state init --scope system` asks of the machine (spec F01, D-F01-40): the real
/// one, or the stand-in's, which models both answers and records the access list it would have given.
impl SystemRoot for Machine {
    fn administrator(&self) -> bool {
        match self {
            Self::Real => fire_helper::launch::administrator(),
            Self::Standin(standin) => !standin.folder().join("not-administrator").exists(),
        }
    }

    fn access(&self) -> Option<&dyn AccessGuard> {
        match self {
            Self::Real => {
                #[cfg(windows)]
                let access: Option<&dyn AccessGuard> = Some(&fire_helper::SystemRootAccess);
                #[cfg(not(windows))]
                let access: Option<&dyn AccessGuard> = None;
                access
            }
            // On Linux and macOS the folder's mode is the rule and is real; on Windows the list
            // is recorded, never set.
            Self::Standin(standin) => {
                if cfg!(windows) {
                    Some(standin)
                } else {
                    None
                }
            }
        }
    }
}

/// Resolves the state root as `fire_state::resolve` does and, for a system root that is
/// already made, checks it before anything is read or written in it (spec F01, D-F01-54). A
/// root not made yet is checked by `init` once it has made it (D-F01-33).
pub(crate) fn resolve(
    dir_flag: Option<&Path>,
    scope_flag: Option<InstallScope>,
    os: Os,
    env: &dyn Env,
) -> Result<Resolved, StateError> {
    let resolved = fire_state::resolve(dir_flag, scope_flag, os, env)?;
    // At system scope what this process makes gives others nothing (spec F19, D-F19-62).
    if resolved.scope == InstallScope::System {
        account::owner_only_files();
    }
    if resolved.scope == InstallScope::System
        && resolved
            .root
            .join(fire_state::layout::files::INSTALL)
            .is_file()
    {
        Machine::current().check_system_root(&resolved.root)?;
    }
    Ok(resolved)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_standin_is_an_administrator_and_records_the_checks_it_makes() {
        let folder = tempfile::tempdir().unwrap();
        let standin = Machine::Standin(MachineStandin::new(folder.path().join("machine")));
        assert!(standin.administrator());
        standin.require_administrator("a system install").unwrap();
        let root = folder.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o700)).unwrap();
        }
        standin.check_system_root(&root).unwrap();
        let Machine::Standin(kept) = &standin else {
            unreachable!()
        };
        assert_eq!(kept.acts()[0]["act"], "check_root");
    }

    /// F19's A-F19-25 and A-F19-28 over the stand-in: the engines' account is made once with the
    /// calls this system would be given, a supervisor's account finds it and gives a child no
    /// other user, and it is removed after its share of the root is given back — on every system.
    #[test]
    fn the_standin_makes_and_removes_the_engines_account_and_records_the_calls() {
        let folder = tempfile::tempdir().unwrap();
        let standin = MachineStandin::new(folder.path().join("machine"));
        let machine = Machine::Standin(standin.clone());
        let made = machine.make_engine_account().unwrap();
        let again = machine.make_engine_account().unwrap();
        let engines = StandinAccount(standin.clone());
        let found = engines.find().unwrap();
        // A child is given no other user by the stand-in, which records that it was asked.
        let starts = found.as_ref().map(|found| engines.starts_as(found));
        let removed = machine
            .remove_engine_account(&folder.path().join("root"), true)
            .unwrap();
        let acts = standin.acts();
        let words: Vec<&str> = acts.iter().filter_map(|act| act["act"].as_str()).collect();
        assert!(made.built && made.made && !again.made, "{made:?} {again:?}");
        // On Linux the account made is in the card's device groups, and the call says so
        // (D-F19-74); one found again says nothing of groups it was not described with.
        let groups: &[&str] = if cfg!(target_os = "linux") {
            &["render", "video"]
        } else {
            &[]
        };
        assert_eq!(made.device_groups, groups);
        assert_eq!(again.device_groups, Vec::<String>::new());
        assert_eq!(
            acts[0]["calls"][0]
                .as_str()
                .unwrap()
                .contains("--groups render,video"),
            cfg!(target_os = "linux")
        );
        let found = found.unwrap();
        assert_eq!(found.name, account::name());
        assert_eq!(starts, Some(None));
        assert_eq!(removed, AccountAfter::Removed(account::name()));
        assert_eq!(
            words,
            [
                "make_engine_account",
                "start_as",
                "give_back",
                "remove_engine_account"
            ]
        );
        let first = acts[0]["calls"][0].as_str().unwrap();
        assert!(
            first.starts_with("/usr/sbin/useradd")
                || first.starts_with(tools::DSCL)
                || first.starts_with(tools::NET_USER_ADD),
            "{first}"
        );
        assert!(
            !first.contains("password=") || first.contains("never kept"),
            "{first}"
        );
        assert!(engines.find().unwrap().is_none(), "removed");
    }

    /// A-F19-35 (D-F19-73) over the stand-in, on each system as it reads an account: one of the
    /// engines' name already there is adopted when it is ordinary and refused, with every reason
    /// and exit 48, when it may do more than an engine; nothing is made either way.
    #[test]
    fn an_account_already_there_is_adopted_only_when_it_is_ordinary() {
        use serde_json::json;

        let ordinary = json!({ "uid": 990, "groups": ["engines"], "shell": "/usr/sbin/nologin" });
        let cases = [
            (ordinary.clone(), Vec::<System>::new()),
            (
                json!({ "uid": 0, "groups": ["root"], "shell": "/bin/bash" }),
                vec![System::Linux, System::Macos],
            ),
            (
                json!({ "uid": 990, "groups": ["engines", "sudo"] }),
                vec![System::Linux, System::Macos],
            ),
            (
                json!({ "uid": 990, "groups": ["engines", "admin"] }),
                vec![System::Linux, System::Macos],
            ),
            (
                json!({ "uid": 990, "groups": ["engines"], "shell": "/bin/zsh" }),
                vec![System::Linux, System::Macos],
            ),
            (
                json!({ "uid": 990, "groups": ["engines"], "administrator": true }),
                vec![System::Windows],
            ),
        ];
        for (described, refused_on) in cases {
            let folder = tempfile::tempdir().unwrap();
            let standin = MachineStandin::new(folder.path().join("machine"));
            std::fs::create_dir_all(standin.folder()).unwrap();
            std::fs::write(
                standin.folder().join(STANDIN_ACCOUNT),
                described.to_string(),
            )
            .unwrap();
            let adopted = Machine::Standin(standin.clone()).make_engine_account();
            if refused_on.contains(&System::HOST) {
                let error = adopted.unwrap_err();
                assert_eq!(error.code, ExitCode::ServiceFailed, "{described}");
                assert!(
                    error.message.contains("engines may not run as it"),
                    "{}",
                    error.message
                );
            } else {
                assert!(!adopted.unwrap().made, "{described}");
            }
            assert!(
                standin
                    .acts()
                    .iter()
                    .all(|act| act["act"] != "make_engine_account"),
                "nothing is made over an account that is there"
            );
        }
    }

    /// D-F19-73 over the stand-in: at uninstall an account an install did not make is kept, with
    /// its share of the root given back all the same.
    #[test]
    fn an_account_no_install_made_is_kept_at_uninstall() {
        let folder = tempfile::tempdir().unwrap();
        let standin = MachineStandin::new(folder.path().join("machine"));
        std::fs::create_dir_all(standin.folder()).unwrap();
        std::fs::write(standin.folder().join(STANDIN_ACCOUNT), "{}").unwrap();
        let machine = Machine::Standin(standin.clone());
        let after = machine
            .remove_engine_account(&folder.path().join("root"), false)
            .unwrap();
        assert_eq!(after, AccountAfter::Kept(account::name()));
        let words: Vec<String> = standin
            .acts()
            .iter()
            .filter_map(|act| act["act"].as_str().map(str::to_owned))
            .collect();
        assert_eq!(words, ["give_back"]);
        assert!(StandinAccount(standin).find().unwrap().is_some(), "kept");
        // Without one, nothing is done.
        let none = MachineStandin::new(folder.path().join("other"));
        assert_eq!(
            Machine::Standin(none)
                .remove_engine_account(&folder.path().join("root"), true)
                .unwrap(),
            AccountAfter::Absent
        );
    }

    /// D-F01-54 through the Unix guard on a folder of the test's own: a root its group may read
    /// is refused before anything else.
    #[cfg(unix)]
    #[test]
    fn a_system_root_its_group_may_read_is_refused() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o750)).unwrap();
        assert!(matches!(
            Machine::Real.check_system_root(folder.path()),
            Err(StateError::AccessTooWide { .. })
        ));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The shell's states, worked out from what `fire` says (spec F16, D-F16-4).
//!
//! One function asks `fire` in a fixed order — is it there and does it answer, is the per-user
//! service registered and running, does `fire open` mint a launch address — and the first answer
//! that is not "yes" is the state. Every state has one window content and one tray form. The
//! shell asks again when it starts, when a person presses a button of its pages or its tray, and
//! when its own event stream ends; never on a timer while it is connected.

use crate::fire::{self, Fire, FireError, Opened, Ran, ServiceStatus};

/// How Fire runs for this shell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mode {
    /// The account's per-user service (F17), driven through `fire service`.
    Service,
    /// The shell's own child, where the account has no service manager (D-F16-19).
    Child,
    /// Development mode (D-F16-24): the named `fire`, as the shell's child, on the named state
    /// root. `fire service` is never called and nothing outside the folder changes.
    Development {
        /// The state root, as `--dev-root` named it.
        root: String,
    },
}

impl Mode {
    /// The arguments every `fire` command of this mode ends with: the development root's.
    pub fn root_arguments(&self) -> Vec<&str> {
        match self {
            Self::Development { root } => vec!["--state-dir", root.as_str()],
            Self::Service | Self::Child => Vec::new(),
        }
    }

    /// Whether Fire is the shell's own child.
    pub const fn is_child(&self) -> bool {
        matches!(self, Self::Child | Self::Development { .. })
    }
}

/// The shell's state (D-F16-4's table).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellState {
    /// No `fire` beside the shell.
    FireNotFound,
    /// The `fire` beside the shell does not answer `--version`.
    FireNotRunnable,
    /// The service is not registered on this account.
    ServiceNotRegistered,
    /// The service is registered and not running; or the child is not running.
    ServiceStopped,
    /// Fire runs and its server does not answer yet; asked again after [`retry_after`].
    ServerNotAnswering {
        /// How many times in a row it did not answer.
        tries: u32,
    },
    /// `fire open` exited 5: a newer Fire wrote the state root.
    StateNewer(FireError),
    /// `fire open` exited 6: the state root cannot be read.
    PermissionDenied(FireError),
    /// Any other failure, with the command's own sentence and code.
    Problem(Option<FireError>),
    /// Fire's page can be shown: the window is sent to `opened.address` (D-F16-5).
    Connected(Opened),
}

impl ShellState {
    /// The state's one word, for the log (D-F16-18): never a document's word, never an address.
    pub const fn word(&self) -> &'static str {
        match self {
            Self::FireNotFound => "FIRE_NOT_FOUND",
            Self::FireNotRunnable => "FIRE_NOT_RUNNABLE",
            Self::ServiceNotRegistered => "SERVICE_NOT_REGISTERED",
            Self::ServiceStopped => "SERVICE_STOPPED",
            Self::ServerNotAnswering { .. } => "SERVER_NOT_ANSWERING",
            Self::StateNewer(_) => "STATE_NEWER",
            Self::PermissionDenied(_) => "PERMISSION_DENIED",
            Self::Problem(_) => "PROBLEM",
            Self::Connected(_) => "connected",
        }
    }
}

/// What the window shows for a state (D-F16-4, D-F16-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Content {
    /// The shell's page: Fire is not set up on this account.
    NotSetUp,
    /// The shell's page: Fire is stopped.
    Stopped,
    /// The shell's page: Fire is starting or not answering.
    NotAnswering,
    /// The shell's page: the state's sentence, and `fire`'s own where it gave one.
    Problem,
    /// Fire's own page.
    Fire,
}

/// The window's content for a state.
pub const fn content(state: &ShellState) -> Content {
    match state {
        ShellState::ServiceNotRegistered => Content::NotSetUp,
        ShellState::ServiceStopped => Content::Stopped,
        ShellState::ServerNotAnswering { .. } => Content::NotAnswering,
        ShellState::FireNotFound
        | ShellState::FireNotRunnable
        | ShellState::StateNewer(_)
        | ShellState::PermissionDenied(_)
        | ShellState::Problem(_) => Content::Problem,
        ShellState::Connected(_) => Content::Fire,
    }
}

/// How long the shell waits before it asks a server that did not answer again: 1, 2 and 5
/// seconds, then every 10 (D-F16-4).
pub const fn retry_after(tries: u32) -> u64 {
    match tries {
        0 | 1 => 1,
        2 => 2,
        3 => 5,
        _ => 10,
    }
}

/// What the service's status said, before the address is asked for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Service {
    /// It runs: ask `fire open`.
    Running,
    /// The state it says, which is the shell's.
    Is(ShellState),
    /// The account has no service manager: the shell runs Fire as its child (D-F16-19).
    NoManager,
}

/// Whether the `fire` beside the shell is there and answers (D-F16-3). `None`: it is, and
/// answers; otherwise its state.
pub fn usable(fire: &dyn Fire) -> Option<ShellState> {
    if !fire.present() {
        return Some(ShellState::FireNotFound);
    }
    let version = fire.run(&["--version"]);
    if version.code != Some(0) || version.stdout.trim().is_empty() {
        return Some(ShellState::FireNotRunnable);
    }
    None
}

/// `fire service status --json`, read (`AR-F15-F16-2`).
pub fn service(fire: &dyn Fire) -> Service {
    let ran = fire.run(&["service", "status", "--json"]);
    if ran.code == Some(0)
        && let Some(status) = ran.document::<ServiceStatus>()
    {
        return match (status.registered, status.running) {
            (false, _) => Service::Is(ShellState::ServiceNotRegistered),
            (true, false) => Service::Is(ShellState::ServiceStopped),
            (true, true) => Service::Running,
        };
    }
    let error = ran.error();
    if error
        .as_ref()
        .and_then(|error| error.reason.as_deref())
        .is_some_and(|reason| reason == fire::SERVICE_MANAGER_UNAVAILABLE)
    {
        return Service::NoManager;
    }
    Service::Is(ShellState::Problem(error))
}

/// `fire open --no-browser --json`, read (`AR-F15-F16-1`): an address, or why there is none.
/// `tries` counts the answers before this one that said no server answers.
pub fn open(fire: &dyn Fire, mode: &Mode, tries: u32) -> ShellState {
    let mut arguments = vec!["open", "--no-browser", "--json"];
    arguments.extend(mode.root_arguments());
    let ran = fire.run(&arguments);
    read_open(&ran, tries)
}

fn read_open(ran: &Ran, tries: u32) -> ShellState {
    if ran.code == Some(0)
        && let Some(opened) = ran.document::<Opened>()
    {
        return ShellState::Connected(opened);
    }
    let error = ran.error();
    match ran.code {
        Some(fire::exit::SERVER_UNREACHABLE) => ShellState::ServerNotAnswering { tries: tries + 1 },
        Some(fire::exit::STATE_UNSUPPORTED) => {
            error.map_or(ShellState::Problem(None), ShellState::StateNewer)
        }
        Some(fire::exit::PERMISSION_DENIED) => {
            error.map_or(ShellState::Problem(None), ShellState::PermissionDenied)
        }
        _ => ShellState::Problem(error),
    }
}

/// What the whole of D-F16-4 found for the service mode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Assessed {
    /// The shell's state.
    State(ShellState),
    /// The account has no service manager: the shell runs Fire as its child (D-F16-19).
    NoManager,
}

/// The whole of D-F16-4 for the service mode: the program, then the service, then the address.
pub fn assess(fire: &dyn Fire, tries: u32) -> Assessed {
    if let Some(state) = usable(fire) {
        return Assessed::State(state);
    }
    match service(fire) {
        Service::Running => Assessed::State(open(fire, &Mode::Service, tries)),
        Service::Is(state) => Assessed::State(state),
        Service::NoManager => Assessed::NoManager,
    }
}

/// Starts Fire as a person's press asks: `fire service install` (Set up Fire) or
/// `fire service start` (Start Fire). A start that finds no state root is answered by
/// `fire state init` and one more start, because the person installed an application whose
/// first need is that root (D-F16-4, after F12 D-F12-55). `Ok`: started; `Err`: its error.
pub fn start(fire: &dyn Fire, install: bool) -> Result<(), Option<FireError>> {
    let arguments: &[&str] = if install {
        &["service", "install", "--json"]
    } else {
        &["service", "start", "--json"]
    };
    let ran = fire.run(arguments);
    if ran.code == Some(0) {
        return Ok(());
    }
    if ran.code != Some(fire::exit::STATE_NOT_INITIALISED) {
        return Err(ran.error());
    }
    let init = fire.run(&["state", "init", "--json"]);
    if init.code != Some(0) {
        return Err(init.error());
    }
    let again = fire.run(arguments);
    if again.code == Some(0) {
        Ok(())
    } else {
        Err(again.error())
    }
}

/// Stops the service (D-F16-17), after the person confirmed.
pub fn stop(fire: &dyn Fire) -> Result<(), Option<FireError>> {
    let ran = fire.run(&["service", "stop", "--json"]);
    if ran.code == Some(0) {
        Ok(())
    } else {
        Err(ran.error())
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::fakes::{FakeFire, printed};

    const SERVER: &str = "srv_01JD3W5N8Q0000000000000001";

    fn fire_with_version() -> FakeFire {
        let fire = FakeFire::new();
        fire.answer("--version", 0, printed::VERSION);
        fire
    }

    #[test]
    fn no_fire_is_fire_not_found_and_a_silent_one_is_fire_not_runnable() {
        let missing = FakeFire::missing();
        assert_eq!(
            assess(&missing, 0),
            Assessed::State(ShellState::FireNotFound)
        );
        assert_eq!(missing.calls().len(), 0);
        let silent = FakeFire::new();
        assert_eq!(
            assess(&silent, 0),
            Assessed::State(ShellState::FireNotRunnable)
        );
        assert_eq!(silent.calls(), ["--version"]);
        let failing = FakeFire::new();
        failing.answer("--version", 1, "");
        assert_eq!(
            assess(&failing, 0),
            Assessed::State(ShellState::FireNotRunnable)
        );
    }

    #[test]
    fn each_row_of_the_table_gives_its_state_its_content_and_its_tray_form() {
        use crate::tray::{Form, form};
        let row = |status: &str, code: i32, open: Option<(i32, String)>| {
            let fire = fire_with_version();
            fire.answer("service status --json", code, status);
            if let Some((code, printed)) = open {
                fire.answer("open --no-browser --json", code, &printed);
            }
            match assess(&fire, 0) {
                Assessed::State(state) => Ok(state),
                Assessed::NoManager => Err(()),
            }
        };
        let not_registered = row(printed::NOT_REGISTERED, 0, None).unwrap();
        assert_eq!(not_registered, ShellState::ServiceNotRegistered);
        assert_eq!(content(&not_registered), Content::NotSetUp);
        assert_eq!(form(&not_registered, None), Form::Stopped);

        let stopped = row(printed::REGISTERED_STOPPED, 0, None).unwrap();
        assert_eq!(stopped, ShellState::ServiceStopped);
        assert_eq!(content(&stopped), Content::Stopped);
        assert_eq!(form(&stopped, None), Form::Stopped);

        let starting = row(
            printed::REGISTERED_RUNNING,
            0,
            Some((40, printed::UNREACHABLE.to_owned())),
        )
        .unwrap();
        assert_eq!(starting, ShellState::ServerNotAnswering { tries: 1 });
        assert_eq!(content(&starting), Content::NotAnswering);
        assert_eq!(form(&starting, None), Form::Working);

        let newer = row(
            printed::REGISTERED_RUNNING,
            0,
            Some((5, printed::NEWER.to_owned())),
        )
        .unwrap();
        assert!(matches!(&newer, ShellState::StateNewer(error) if error.exit_code == 5));
        assert_eq!(content(&newer), Content::Problem);
        assert_eq!(form(&newer, None), Form::Attention);

        let denied = row(
            printed::REGISTERED_RUNNING,
            0,
            Some((6, printed::DENIED.to_owned())),
        )
        .unwrap();
        assert!(
            matches!(&denied, ShellState::PermissionDenied(error) if error.message.contains("cannot be read"))
        );
        assert_eq!(form(&denied, None), Form::Attention);

        let connected = row(
            printed::REGISTERED_RUNNING,
            0,
            Some((0, printed::opened(1, SERVER))),
        )
        .unwrap();
        let ShellState::Connected(opened) = &connected else {
            panic!("not connected: {connected:?}")
        };
        assert_eq!(opened.server_id.as_deref(), Some(SERVER));
        assert_eq!(content(&connected), Content::Fire);

        // No service manager: the shell runs Fire as its child.
        assert_eq!(row(printed::NO_MANAGER, 48, None), Err(()));
        assert_eq!(content(&ShellState::FireNotFound), Content::Problem);
        assert_eq!(form(&ShellState::FireNotFound, None), Form::Stopped);
    }

    #[test]
    fn a_start_that_finds_no_state_root_initialises_it_once() {
        let fire = FakeFire::new();
        fire.answer("service start --json", 3, printed::NOT_INITIALISED)
            .answer("service start --json", 0, "{}")
            .answer("state init --json", 0, "{}");
        assert_eq!(start(&fire, false), Ok(()));
        assert_eq!(
            fire.calls(),
            [
                "service start --json",
                "state init --json",
                "service start --json"
            ]
        );

        // Initialised once, and only once: a second refusal is drawn with its sentence.
        let twice = FakeFire::new();
        twice
            .answer("service install --json", 3, printed::NOT_INITIALISED)
            .answer("state init --json", 0, "{}");
        let refused = start(&twice, true).unwrap_err().unwrap();
        assert_eq!(refused.exit_code, 3);
        assert_eq!(
            twice.calls(),
            [
                "service install --json",
                "state init --json",
                "service install --json"
            ]
        );

        // Any other failure is not answered by an initialisation.
        let other = FakeFire::new();
        other.answer(
            "service start --json",
            46,
            r#"{"error":{"code":"listen_failed","exit_code":46,"message":"the port is held"}}"#,
        );
        assert_eq!(start(&other, false).unwrap_err().unwrap().exit_code, 46);
        assert_eq!(other.calls(), ["service start --json"]);
    }

    #[test]
    fn a_server_that_does_not_answer_is_asked_again_after_one_two_five_then_ten_seconds() {
        let waits: Vec<u64> = (1..=6).map(retry_after).collect();
        assert_eq!(waits, [1, 2, 5, 10, 10, 10]);
    }

    #[test]
    fn development_mode_names_its_root_and_never_asks_the_service() {
        let fire = fire_with_version();
        let mode = Mode::Development {
            root: "C:/scratch/root".to_owned(),
        };
        fire.answer(
            "open --no-browser --json --state-dir C:/scratch/root",
            0,
            &printed::opened(1, SERVER),
        );
        assert!(matches!(open(&fire, &mode, 0), ShellState::Connected(_)));
        assert!(fire.calls().iter().all(|call| !call.starts_with("service")));
    }
}

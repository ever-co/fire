// SPDX-License-Identifier: Apache-2.0
//! Where the account has no service manager, the shell runs Fire itself (spec F16, D-F16-17,
//! D-F16-19); and development mode, which always does (D-F16-24).
//!
//! The shell starts `fire serve --json` as its own child — an argument array, no console — reads
//! its first line for the port (D-F12-25), and from then on behaves as with a service, through
//! `fire open`. A child that exits with 3 before its first line is answered by `fire state init`
//! and one more start. **Stop Fire** and **Quit** end the child in order with `fire stop`
//! (`AR-F15-F16-3`), which asks the server to end through the local API — the same on every
//! system, without a signal. A child that ends by itself is not started again: the state becomes
//! `SERVICE_STOPPED` and the person decides.

use crate::fire::{self, Fire, FireError, Serving};
use crate::state::{Mode, ShellState};

/// A `fire serve` the shell started.
pub trait Child: Send {
    /// The first line it printed, waiting for it; `None` once it has ended without one.
    fn first_line(&mut self) -> Option<String>;
    /// Whether it has ended, and with which code: `None` while it runs.
    fn ended(&mut self) -> Option<Option<i32>>;
    /// Waits for it to end.
    fn wait(&mut self) -> Option<i32>;
    /// Ends it as the system ends a program: only when `fire stop` could not.
    fn kill(&mut self);
}

/// Starts programs: the program's spawns the `fire` beside the shell; a test's is scripted.
pub trait Spawn {
    /// Starts `fire <arguments>` with its standard output piped, and no console window.
    fn spawn(&self, arguments: &[&str]) -> Option<Box<dyn Child>>;
}

/// How the child's start went.
pub enum Started {
    /// It listens on this port.
    Listening(Box<dyn Child>, u16),
    /// It did not start: the state that says why.
    Failed(ShellState),
}

/// One shell owns at most one server. Its session watcher may refresh the window
/// as soon as the server closes its streams, even while `fire stop` is waiting.
/// Serialize these operations in the shell, separately from the window state.
#[derive(Default)]
pub enum Supervisor {
    /// The next refresh may start a server.
    #[default]
    Ready,
    /// A process that belongs to this shell.
    Running(Box<dyn Child>),
    /// Wait for a person to request Start.
    Stopped,
    /// Never start another server in this process.
    Quitting,
}

impl Supervisor {
    /// Only an explicit start can undo Stop. Quit is terminal for this shell.
    pub fn request_start(&mut self) {
        if matches!(self, Self::Stopped) {
            *self = Self::Ready;
        }
    }

    /// Returns whether a child was started, or the state the shell should display.
    pub fn ensure(
        &mut self,
        spawn: &dyn Spawn,
        fire: &dyn Fire,
        mode: &Mode,
    ) -> Result<bool, ShellState> {
        match self {
            Self::Stopped | Self::Quitting => return Err(ended_by_itself()),
            Self::Running(child) => {
                if child.ended().is_none() {
                    return Ok(false);
                }
                *self = Self::Stopped;
                return Err(ended_by_itself());
            }
            Self::Ready => {}
        }
        match start(spawn, fire, mode) {
            Started::Listening(child, _) => {
                *self = Self::Running(child);
                Ok(true)
            }
            Started::Failed(state) => Err(state),
        }
    }

    /// End the server once, suppressing automatic starts after the stream closes.
    pub fn shutdown(&mut self, fire: &dyn Fire, mode: &Mode, quit: bool) -> bool {
        if matches!(self, Self::Quitting) {
            return false;
        }
        let next = if quit { Self::Quitting } else { Self::Stopped };
        if let Self::Running(mut child) = std::mem::replace(self, next) {
            end(fire, mode, child.as_mut());
            return true;
        }
        false
    }
}

impl std::fmt::Debug for Started {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Listening(_, port) => write!(f, "Listening({port})"),
            Self::Failed(state) => write!(f, "Failed({state:?})"),
        }
    }
}

fn serve_arguments(mode: &Mode) -> Vec<&str> {
    let mut arguments = vec!["serve", "--json"];
    arguments.extend(mode.root_arguments());
    arguments
}

/// Starts the child, once more after initialising a root that was not there.
pub fn start(spawn: &dyn Spawn, fire: &dyn Fire, mode: &Mode) -> Started {
    match start_once(spawn, mode) {
        Err(Some(error)) if error.exit_code == fire::exit::STATE_NOT_INITIALISED => {
            let mut init = vec!["state", "init", "--json"];
            init.extend(mode.root_arguments());
            let ran = fire.run(&init);
            if ran.code != Some(0) {
                return Started::Failed(ShellState::Problem(ran.error()));
            }
            match start_once(spawn, mode) {
                Ok((child, port)) => Started::Listening(child, port),
                Err(error) => Started::Failed(ShellState::Problem(error)),
            }
        }
        Ok((child, port)) => Started::Listening(child, port),
        Err(error) => Started::Failed(ShellState::Problem(error)),
    }
}

fn start_once(spawn: &dyn Spawn, mode: &Mode) -> Result<(Box<dyn Child>, u16), Option<FireError>> {
    let Some(mut child) = spawn.spawn(&serve_arguments(mode)) else {
        return Err(None);
    };
    let Some(line) = child.first_line() else {
        child.wait();
        return Err(None);
    };
    if let Ok(serving) = serde_json::from_str::<Serving>(&line)
        && serving.listening
    {
        return Ok((child, serving.port));
    }
    // Its first line is its refusal (a port another program holds is 46, with the port in its
    // sentence); it ends by itself.
    let error = serde_json::from_str::<serde_json::Value>(&line)
        .ok()
        .and_then(|value| serde_json::from_value::<FireError>(value.get("error")?.clone()).ok());
    child.wait();
    Err(error)
}

/// Ends the child in order: `fire stop`, then waits for it. Only where `fire stop` cannot ask it
/// — an older `fire` without the command — is it ended as the system ends a program.
pub fn end(fire: &dyn Fire, mode: &Mode, child: &mut dyn Child) {
    let mut stop = vec!["stop", "--json"];
    stop.extend(mode.root_arguments());
    let ran = fire.run(&stop);
    if ran.code != Some(0) && child.ended().is_none() {
        child.kill();
    }
    child.wait();
}

/// What the shell says of a child that ended by itself: stopped, and not started again.
pub const fn ended_by_itself() -> ShellState {
    ShellState::ServiceStopped
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::fakes::{FakeFire, printed};

    /// A child whose life is scripted, and which writes down how it was ended.
    struct Scripted {
        first: Option<String>,
        exit: Option<i32>,
        running: bool,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Child for Scripted {
        fn first_line(&mut self) -> Option<String> {
            self.first.take()
        }
        fn ended(&mut self) -> Option<Option<i32>> {
            if self.running { None } else { Some(self.exit) }
        }
        fn wait(&mut self) -> Option<i32> {
            self.running = false;
            self.log.lock().unwrap().push("waited".to_owned());
            self.exit
        }
        fn kill(&mut self) {
            self.running = false;
            self.log.lock().unwrap().push("killed".to_owned());
        }
    }

    /// Starts scripted children, one per entry, in order.
    struct Spawner {
        children: Mutex<Vec<(Option<&'static str>, Option<i32>)>>,
        started: Mutex<Vec<String>>,
        log: Arc<Mutex<Vec<String>>>,
    }

    impl Spawn for Spawner {
        fn spawn(&self, arguments: &[&str]) -> Option<Box<dyn Child>> {
            self.started.lock().unwrap().push(arguments.join(" "));
            let (first, exit) = self.children.lock().unwrap().remove(0);
            Some(Box::new(Scripted {
                first: first.map(str::to_owned),
                exit,
                running: first.is_some_and(|line| line.contains("listening")),
                log: Arc::clone(&self.log),
            }))
        }
    }

    fn spawner(children: Vec<(Option<&'static str>, Option<i32>)>) -> Spawner {
        Spawner {
            children: Mutex::new(children),
            started: Mutex::default(),
            log: Arc::default(),
        }
    }

    #[test]
    fn without_a_service_manager_the_shell_runs_serve_as_its_child() {
        let spawn = spawner(vec![(Some(printed::SERVING), None)]);
        let fire = FakeFire::new();
        let Started::Listening(_, port) = start(&spawn, &fire, &Mode::Child) else {
            panic!("not listening")
        };
        assert_eq!(port, 3473);
        assert_eq!(*spawn.started.lock().unwrap(), ["serve --json"]);
        assert_eq!(fire.calls().len(), 0);
    }

    #[test]
    fn a_child_that_finds_no_root_is_followed_by_state_init_and_one_more_start() {
        let spawn = spawner(vec![
            (Some(printed::NOT_INITIALISED), Some(3)),
            (Some(printed::SERVING), None),
        ]);
        let fire = FakeFire::new();
        fire.answer("state init --json --state-dir C:/scratch", 0, "{}");
        let mode = Mode::Development {
            root: "C:/scratch".to_owned(),
        };
        assert!(matches!(
            start(&spawn, &fire, &mode),
            Started::Listening(_, 3473)
        ));
        assert_eq!(fire.calls(), ["state init --json --state-dir C:/scratch"]);
        assert_eq!(
            *spawn.started.lock().unwrap(),
            [
                "serve --json --state-dir C:/scratch",
                "serve --json --state-dir C:/scratch"
            ]
        );

        // A port another program holds is drawn with its sentence and code.
        let held = spawner(vec![(
            Some(
                r#"{"error":{"code":"listen_failed","exit_code":46,"message":"127.0.0.1:3473 is in use by another program"}}"#,
            ),
            Some(46),
        )]);
        let Started::Failed(ShellState::Problem(Some(error))) =
            start(&held, &FakeFire::new(), &Mode::Child)
        else {
            panic!("not refused")
        };
        assert_eq!(error.exit_code, fire::exit::LISTEN_FAILED);
        assert!(error.message.contains("3473"));
    }

    #[test]
    fn quit_and_stop_end_the_child_with_fire_stop() {
        let spawn = spawner(vec![(Some(printed::SERVING), Some(0))]);
        let fire = FakeFire::new();
        fire.answer("stop --json", 0, "{}");
        let Started::Listening(mut child, _) = start(&spawn, &fire, &Mode::Child) else {
            panic!("not listening")
        };
        end(&fire, &Mode::Child, child.as_mut());
        assert_eq!(fire.calls(), ["stop --json"]);
        assert_eq!(*spawn.log.lock().unwrap(), ["waited"]);

        // A `fire` that cannot ask it to stop: the child is ended as the system ends a program.
        let older = spawner(vec![(Some(printed::SERVING), Some(1))]);
        let quiet = FakeFire::new();
        let Started::Listening(mut child, _) = start(&older, &quiet, &Mode::Child) else {
            panic!("not listening")
        };
        end(&quiet, &Mode::Child, child.as_mut());
        assert_eq!(*older.log.lock().unwrap(), ["killed", "waited"]);
    }

    #[test]
    fn stream_refresh_during_stop_or_quit_never_spawns_a_replacement() {
        let spawn = spawner(vec![
            (Some(printed::SERVING), None),
            (Some(printed::SERVING), None),
        ]);
        let fire = FakeFire::new();
        let mode = Mode::Child;
        let mut server = Supervisor::default();
        for quit in [false, true] {
            assert_eq!(server.ensure(&spawn, &fire, &mode), Ok(true));
            assert_eq!(server.ensure(&spawn, &fire, &mode), Ok(false));
            fire.answer("stop --json", 0, "{}");
            assert!(server.shutdown(&fire, &mode, quit));
            assert_eq!(
                server.ensure(&spawn, &fire, &mode),
                Err(ShellState::ServiceStopped)
            );
            server.request_start();
        }
        assert_eq!(
            server.ensure(&spawn, &fire, &mode),
            Err(ShellState::ServiceStopped)
        );
        assert_eq!(spawn.started.lock().unwrap().len(), 2);
        assert_eq!(fire.calls(), ["stop --json", "stop --json"]);
    }

    #[test]
    fn a_child_that_ends_is_not_started_again() {
        assert_eq!(ended_by_itself(), ShellState::ServiceStopped);
    }
}

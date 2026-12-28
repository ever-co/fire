// SPDX-License-Identifier: Apache-2.0
//! The tray: four forms, words, and a fixed menu (spec F16, D-F16-10, D-F16-11).
//!
//! The form, the tooltip and the menu are worked out here as data from the shell's state and the
//! status it last read; the program draws them. Each form is a different shape as well as a
//! different colour, and the tooltip says the state in words: nothing is said by colour alone.

use crate::documents::StatusView;
use crate::state::ShellState;
use crate::words;

/// The icon's four forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Form {
    /// Serving, nothing raised.
    Ready,
    /// A run, a tuning or an update in hand; or the server starting.
    Working,
    /// Fire needs the person.
    Attention,
    /// Not running, not set up, or the app incomplete.
    Stopped,
}

/// The tray's form for a state and the status last read.
pub fn form(state: &ShellState, status: Option<&StatusView>) -> Form {
    match state {
        ShellState::FireNotFound
        | ShellState::FireNotRunnable
        | ShellState::ServiceNotRegistered
        | ShellState::ServiceStopped => Form::Stopped,
        ShellState::ServerNotAnswering { .. } => Form::Working,
        ShellState::StateNewer(_) | ShellState::PermissionDenied(_) | ShellState::Problem(_) => {
            Form::Attention
        }
        ShellState::Connected(_) => status.map_or(Form::Working, connected),
    }
}

fn connected(status: &StatusView) -> Form {
    let waiting = status
        .setup
        .as_ref()
        .is_some_and(|setup| setup.waiting.is_some());
    match status.state.as_str() {
        _ if waiting => Form::Attention,
        "ready" => Form::Ready,
        "setting_up" | "tuning" | "updating" => Form::Working,
        // `new`, `degraded`, `error` — and a word the shell does not know, which it shows.
        _ => Form::Attention,
    }
}

/// One entry of the menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    /// A line that cannot be pressed: the state.
    Line(String),
    /// Opens the window.
    Open,
    /// A separator.
    Separator,
    /// Starts Fire.
    Start,
    /// Stops Fire, after a confirmation.
    Stop,
    /// The shell's own sign-in entry, with its check mark.
    OpenAtSignIn {
        /// Whether the entry is there.
        on: bool,
    },
    /// The about page.
    About,
    /// Ends the shell; in child mode, Fire with it.
    Quit {
        /// Whether Fire is the shell's child, and ends too.
        child: bool,
    },
}

impl Item {
    /// The words the menu shows for it.
    pub fn label(&self) -> String {
        match self {
            Self::Line(line) => line.clone(),
            Self::Open => words::menu::OPEN.to_owned(),
            Self::Separator => String::new(),
            Self::Start => words::menu::START.to_owned(),
            Self::Stop => words::menu::STOP.to_owned(),
            Self::OpenAtSignIn { .. } => words::menu::OPEN_AT_SIGN_IN.to_owned(),
            Self::About => words::menu::ABOUT.to_owned(),
            Self::Quit { child: false } => words::menu::QUIT.to_owned(),
            Self::Quit { child: true } => words::menu::QUIT_CHILD.to_owned(),
        }
    }
}

/// What the tray shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Model {
    /// The icon's form.
    pub form: Form,
    /// The tooltip, in words.
    pub tooltip: String,
    /// The menu, in its fixed order.
    pub menu: Vec<Item>,
}

/// The words of the state line, from the state and the status.
fn state_line(state: &ShellState, status: Option<&StatusView>) -> String {
    let known = |word: &str| crate::documents::FIRE_STATES.contains(&word);
    match state {
        ShellState::FireNotFound => words::state::FIRE_NOT_FOUND.to_owned(),
        ShellState::FireNotRunnable => words::state::FIRE_NOT_RUNNABLE.to_owned(),
        ShellState::ServiceNotRegistered => words::state::SERVICE_NOT_REGISTERED.to_owned(),
        ShellState::ServiceStopped => words::state::SERVICE_STOPPED.to_owned(),
        ShellState::ServerNotAnswering { .. } => words::state::SERVER_NOT_ANSWERING.to_owned(),
        ShellState::StateNewer(_) => words::state::STATE_NEWER.to_owned(),
        ShellState::PermissionDenied(_) => words::state::PERMISSION_DENIED.to_owned(),
        ShellState::Problem(_) => words::tooltip::ATTENTION.to_owned(),
        ShellState::Connected(_) => match status {
            Some(status) if !known(&status.state) => words::says_word(&status.state),
            Some(status) => match connected(status) {
                Form::Ready => words::state::READY.to_owned(),
                Form::Working => words::state::WORKING.to_owned(),
                Form::Attention | Form::Stopped => words::state::ATTENTION.to_owned(),
            },
            None => words::state::WORKING.to_owned(),
        },
    }
}

/// The tray's whole model (D-F16-10). `running`: whether Fire runs, which says Start or Stop;
/// `child`: whether Fire is the shell's own child (D-F16-19); `at_sign_in`: whether the shell's
/// entry is there.
pub fn model(
    state: &ShellState,
    status: Option<&StatusView>,
    child: bool,
    at_sign_in: bool,
) -> Model {
    let form = form(state, status);
    let tooltip = match (form, state) {
        (Form::Ready, _) => words::tooltip::READY.to_owned(),
        (Form::Working, ShellState::ServerNotAnswering { .. }) => {
            words::tooltip::STARTING.to_owned()
        }
        (Form::Working, _) => words::tooltip::WORKING.to_owned(),
        (Form::Stopped, _) => words::tooltip::STOPPED.to_owned(),
        (Form::Attention, _) => state_line(state, status),
    };
    let running = matches!(
        state,
        ShellState::Connected(_) | ShellState::ServerNotAnswering { .. }
    );
    let mut menu = vec![Item::Line(state_line(state, status))];
    if child {
        menu.push(Item::Line(words::menu::CHILD_NOTE.to_owned()));
    }
    menu.extend([Item::Open, Item::Separator]);
    menu.push(if running { Item::Stop } else { Item::Start });
    if !child {
        menu.push(Item::OpenAtSignIn { on: at_sign_in });
    }
    menu.extend([Item::Separator, Item::About, Item::Quit { child }]);
    Model {
        form,
        tooltip,
        menu,
    }
}

/// Whether the platform shows a tray: always on Windows and macOS; on Linux when a status-notifier
/// host answers (D-F16-11). Without one, closing the window quits the shell.
pub trait Platform {
    /// Whether a tray can be shown.
    fn has_tray(&self) -> bool;
}

/// What closing the window does (D-F16-7, D-F16-11).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OnClose {
    /// The window is hidden: page, session and stream kept.
    Hide,
    /// The shell quits; Fire keeps serving.
    Quit,
}

/// What closing the window does on this platform.
pub fn on_close(platform: &dyn Platform) -> OnClose {
    if platform.has_tray() {
        OnClose::Hide
    } else {
        OnClose::Quit
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::documents::SetupView;
    use crate::fire::Opened;

    fn connected_state() -> ShellState {
        ShellState::Connected(Opened {
            address: String::new(),
            base_url: "http://127.0.0.1:3473/fire/v1".to_owned(),
            server_id: None,
            expires_in_s: 60,
        })
    }

    fn status(state: &str, waiting: Option<&str>) -> StatusView {
        StatusView {
            state: state.to_owned(),
            version: "0.1.0".to_owned(),
            server_id: None,
            setup: Some(SetupView {
                run_id: None,
                waiting: waiting.map(str::to_owned),
            }),
        }
    }

    #[test]
    fn each_status_and_state_gives_its_form_tooltip_and_menu() {
        let on = connected_state();
        let cases = [
            (status("ready", None), Form::Ready, words::tooltip::READY),
            (
                status("setting_up", None),
                Form::Working,
                words::tooltip::WORKING,
            ),
            (
                status("tuning", None),
                Form::Working,
                words::tooltip::WORKING,
            ),
            (
                status("updating", None),
                Form::Working,
                words::tooltip::WORKING,
            ),
            (
                status("new", None),
                Form::Attention,
                words::state::ATTENTION,
            ),
            (
                status("degraded", None),
                Form::Attention,
                words::state::ATTENTION,
            ),
            (
                status("error", None),
                Form::Attention,
                words::state::ATTENTION,
            ),
            (
                status("ready", Some("approval")),
                Form::Attention,
                words::state::ATTENTION,
            ),
        ];
        for (status, want, tooltip) in cases {
            let model = model(&on, Some(&status), false, true);
            assert_eq!(model.form, want, "{status:?}");
            assert_eq!(model.tooltip, tooltip, "{status:?}");
        }
        let starting = model(
            &ShellState::ServerNotAnswering { tries: 1 },
            None,
            false,
            false,
        );
        assert_eq!(
            (starting.form, starting.tooltip.as_str()),
            (Form::Working, words::tooltip::STARTING)
        );
        let stopped = model(&ShellState::ServiceStopped, None, false, false);
        assert_eq!(
            (stopped.form, stopped.tooltip.as_str()),
            (Form::Stopped, words::tooltip::STOPPED)
        );
        assert!(stopped.menu.contains(&Item::Start));
        assert!(!stopped.menu.contains(&Item::Stop));
        let ready = model(&on, Some(&status("ready", None)), false, true);
        assert!(ready.menu.contains(&Item::Stop));
        assert!(ready.menu.contains(&Item::OpenAtSignIn { on: true }));
    }

    #[test]
    fn the_menu_is_in_the_fixed_order() {
        let ready = model(
            &connected_state(),
            Some(&status("ready", None)),
            false,
            false,
        );
        assert_eq!(
            ready.menu,
            [
                Item::Line(words::state::READY.to_owned()),
                Item::Open,
                Item::Separator,
                Item::Stop,
                Item::OpenAtSignIn { on: false },
                Item::Separator,
                Item::About,
                Item::Quit { child: false },
            ]
        );
        // The child of D-F16-19: Fire runs while the app runs, has no sign-in entry, and Quit says it stops Fire.
        let child = model(
            &connected_state(),
            Some(&status("ready", None)),
            true,
            false,
        );
        assert_eq!(
            child.menu[1],
            Item::Line(words::menu::CHILD_NOTE.to_owned())
        );
        assert!(
            !child
                .menu
                .iter()
                .any(|item| matches!(item, Item::OpenAtSignIn { .. }))
        );
        assert_eq!(child.menu.last().unwrap().label(), words::menu::QUIT_CHILD);
    }

    #[test]
    fn an_unknown_state_word_is_shown_not_dropped() {
        let model = model(
            &connected_state(),
            Some(&status("resting", None)),
            false,
            false,
        );
        assert_eq!(model.form, Form::Attention);
        assert_eq!(model.menu[0], Item::Line(words::says_word("resting")));
        assert!(model.tooltip.contains("resting"));
    }

    #[test]
    fn without_a_tray_host_closing_quits() {
        struct Host(bool);
        impl Platform for Host {
            fn has_tray(&self) -> bool {
                self.0
            }
        }
        assert_eq!(on_close(&Host(true)), OnClose::Hide);
        assert_eq!(on_close(&Host(false)), OnClose::Quit);
    }
}

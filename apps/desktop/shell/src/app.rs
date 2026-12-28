// SPDX-License-Identifier: Apache-2.0
//! The shell (spec F16): the window, the tray, the notifications and the shell's own session,
//! each a thin use of what `shell_core` decided.

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};
use shell_core::child::{self, Supervisor};
use shell_core::documents::StatusView;
use shell_core::fire::{Fire, FireError, Opened};
use shell_core::handoff::{self, Clock, Handed, OnShow};
use shell_core::log::Log;
use shell_core::navigation::{self, Asked, Verdict};
use shell_core::notify::Notifier;
use shell_core::relaunch::{self, Relaunch};
use shell_core::session::{self, Loopback, Outcome, Update};
use shell_core::sign_in::{self, Writes};
use shell_core::state::{self, Content, Mode, Service, ShellState};
use shell_core::tray::{self, Form, Item};
use shell_core::words;
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconEvent};
use tauri::{AppHandle, Manager, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
use tauri_plugin_notification::NotificationExt;

use crate::entry::SystemEntry;
use crate::logfile::Sink;
use crate::runner::Runner;

/// The shell's version, as `--version` prints it: the one the build stamped (D-F16-33), which
/// in a release is the version its `fire` says too.
pub(crate) const VERSION: &str = env!("EVER_FIRE_DESKTOP_VERSION");
/// The window's label.
pub(crate) const WINDOW: &str = "main";
/// The tray icon's id.
const TRAY: &str = "tray";

/// The address the shell's own pages are served at (the framework's own scheme).
pub(crate) fn own_page() -> &'static str {
    if cfg!(windows) {
        "http://tauri.localhost/index.html"
    } else {
        "tauri://localhost/index.html"
    }
}

/// `WebKit` can report the app document at its protocol root instead of `/index.html`.
/// Match complete local addresses only. A Fire or remote address must never receive a push.
pub(crate) fn is_own_page(url: &str) -> bool {
    matches!(
        url,
        "tauri://localhost"
            | "tauri://localhost/"
            | "tauri://localhost/index.html"
            | "http://tauri.localhost"
            | "http://tauri.localhost/"
            | "http://tauri.localhost/index.html"
    )
}

/// The system's clock, in seconds.
struct SystemClock;

impl Clock for SystemClock {
    fn now_s(&self) -> u64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs())
    }
}

/// What the shell holds while it runs. Never an address, never a token.
struct Inner {
    mode: Mode,
    state: ShellState,
    status: Option<StatusView>,
    handed: Option<Handed>,
    tries: u32,
    /// The port of the server the shell's own session watches.
    watching: Option<u16>,
    /// The page of the shell's own the window shows, when it shows one: the state's, or about.
    about: bool,
    /// The window is from an older version than Fire (D-F16-16).
    older: bool,
}

pub(crate) struct Shell {
    pub(crate) welcome: crate::live::Welcome,
    pub(crate) fire: Runner,
    /// The shell's own program file.
    pub(crate) own: PathBuf,
    pub(crate) relaunched_for: Option<String>,
    pub(crate) writes: Writes,
    pub(crate) has_tray: bool,
    log: Log,
    sink: Sink,
    clock: SystemClock,
    inner: Mutex<Inner>,
    child: Mutex<Supervisor>,
    notifier: Mutex<Notifier>,
}

impl Shell {
    pub(crate) fn new(
        fire: Runner,
        mode: Mode,
        own: PathBuf,
        relaunched_for: Option<String>,
        sink: Sink,
        has_tray: bool,
        live: bool,
    ) -> Self {
        let writes = if mode.is_child() {
            Writes::Never
        } else {
            Writes::Yes
        };
        Self {
            welcome: crate::live::Welcome::new(live),
            fire,
            own,
            relaunched_for,
            writes,
            has_tray,
            log: Log::default(),
            sink,
            clock: SystemClock,
            inner: Mutex::new(Inner {
                mode,
                state: ShellState::ServerNotAnswering { tries: 0 },
                status: None,
                handed: None,
                tries: 0,
                watching: None,
                about: false,
                older: false,
            }),
            child: Mutex::default(),
            notifier: Mutex::new(Notifier::new()),
        }
    }

    fn inner(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn supervisor(&self) -> MutexGuard<'_, Supervisor> {
        self.child.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn flush(&self) {
        self.sink.write(&self.log.take());
    }

    /// Runs `fire`, and logs the sub-command by its fixed words and its exit code.
    fn run(&self, words: &str, arguments: &[&str]) -> shell_core::fire::Ran {
        let ran = self.fire.run(arguments);
        self.log.ran(words, ran.code);
        ran
    }

    /// The port of the connected server, for the navigation rule.
    pub(crate) fn port(&self) -> Option<u16> {
        match &self.inner().state {
            ShellState::Connected(opened) => opened.port(),
            _ => None,
        }
    }

    /// Asks `fire` what state the shell is in (D-F16-4), and draws it. Never on a timer while
    /// connected: at the start, at a press, when the session's stream ends, and while a server
    /// that runs has not answered yet.
    pub(crate) fn refresh(self: &Arc<Self>, app: &AppHandle) {
        if self.welcome.pending() {
            self.draw(app);
            return;
        }
        let tries = self.inner().tries;
        let mode = self.inner().mode.clone();
        let state = if let Some(state) = state::usable(&self.fire) {
            state
        } else if mode.is_child() {
            self.with_child(&mode, tries)
        } else {
            match state::service(&self.fire) {
                Service::Running => state::open(&self.fire, &mode, tries),
                Service::Is(state) => state,
                Service::NoManager => {
                    // No service manager: Fire is the shell's child from now on (D-F16-19).
                    self.inner().mode = Mode::Child;
                    self.with_child(&Mode::Child, tries)
                }
            }
        };
        self.log.state(&state);
        self.flush();
        let retry = match &state {
            ShellState::ServerNotAnswering { tries } => Some(state::retry_after(*tries)),
            _ => None,
        };
        {
            let mut inner = self.inner();
            inner.tries = match &state {
                ShellState::ServerNotAnswering { tries } => *tries,
                _ => 0,
            };
            if !matches!(state, ShellState::Connected(_)) {
                inner.handed = None;
            }
            inner.state = state.clone();
        }
        self.draw(app);
        if let ShellState::Connected(opened) = &state {
            self.watch(app, opened);
            if window(app).is_some_and(|window| window.is_visible().unwrap_or(false)) {
                self.show(app);
            }
        }
        if let Some(seconds) = retry {
            let (shell, app) = (Arc::clone(self), app.clone());
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(seconds));
                if matches!(shell.inner().state, ShellState::ServerNotAnswering { .. }) {
                    shell.refresh(&app);
                }
            });
        }
    }

    /// The child of D-F16-19 (and of development mode): started when there is none, then asked
    /// for an address as a service would be.
    fn with_child(&self, mode: &Mode, tries: u32) -> ShellState {
        match self.supervisor().ensure(&self.fire, &self.fire, mode) {
            Ok(true) => self.log.ran("serve", None),
            Ok(false) => {}
            Err(state) => return state,
        }
        state::open(&self.fire, mode, tries)
    }

    /// The window shows its content for the state; the tray its form, tooltip and menu.
    fn draw(&self, app: &AppHandle) {
        let (state, status, child, about) = {
            let inner = self.inner();
            (
                inner.state.clone(),
                inner.status.clone(),
                inner.mode.is_child(),
                inner.about,
            )
        };
        if (state::content(&state) != Content::Fire || about)
            && let Some(window) = window(app)
        {
            let shown = window.url().is_ok_and(|url| is_own_page(url.as_str()));
            if shown {
                self.hand_state(&window);
            } else if let Ok(url) = own_page().parse() {
                let _ = window.navigate(url);
            }
        }
        let at_sign_in = sign_in::is_on(&SystemEntry);
        let model = tray::model(
            &state,
            status.as_ref(),
            child,
            at_sign_in && self.writes == Writes::Yes,
        );
        if let Some(icon) = app.tray_by_id(TRAY) {
            let _ = icon.set_icon(Some(tray_image(model.form)));
            let _ = icon.set_tooltip(Some(&model.tooltip));
            if let Ok(menu) = build_menu(app, &model.menu) {
                let _ = icon.set_menu(Some(menu));
            }
        }
    }

    /// What the shell's own page shows now.
    pub(crate) fn shown(&self) -> Option<Value> {
        let inner = self.inner();
        if inner.about {
            return Some(json!({ "page": "about", "about": self.about_with(inner.older) }));
        }
        if matches!(inner.state, ShellState::Connected(_)) {
            return None;
        }
        if self.welcome.pending() {
            return Some(json!({ "page": "live" }));
        }
        let child = inner.mode.is_child();
        Some(match &inner.state {
            ShellState::ServiceNotRegistered => json!({ "page": "not-set-up", "child": child }),
            ShellState::ServiceStopped => json!({ "page": "stopped", "child": child }),
            ShellState::ServerNotAnswering { tries } => {
                json!({ "page": "not-answering", "retry_in_s": state::retry_after(*tries) })
            }
            ShellState::StateNewer(error) | ShellState::PermissionDenied(error) => {
                json!({ "page": "problem", "state": inner.state.word(), "fire": said(Some(error)) })
            }
            ShellState::Problem(error) => {
                json!({ "page": "problem", "state": inner.state.word(), "fire": said(error.as_ref()) })
            }
            other => json!({ "page": "problem", "state": other.word(), "fire": Value::Null }),
        })
    }

    /// Hands the shell's own page its state, by calling the page's own function (D-F16-22).
    pub(crate) fn hand_state(&self, window: &WebviewWindow) {
        let Some(shown) = self.shown() else { return };
        let _ = window.eval(format!(
            "window.__everFireShell && window.__everFireShell.show({shown})"
        ));
    }

    fn about_with(&self, older: bool) -> Value {
        let line = self.fire.run(&["--version"]);
        let fire = (line.code == Some(0)).then(|| line.stdout.trim().to_owned());
        json!({ "shell": VERSION, "fire": fire, "older": older })
    }

    /// `about`: the versions, and the about page in the window.
    pub(crate) fn about(&self, app: &AppHandle) -> Value {
        let older = {
            let mut inner = self.inner();
            inner.about = true;
            inner.older
        };
        if let Some(window) = window(app) {
            if let Ok(url) = own_page().parse() {
                let _ = window.navigate(url);
            }
            let _ = window.show();
            let _ = window.set_focus();
        }
        self.about_with(older)
    }

    /// Shows the window: Fire's page, sent to a new launch address first where the server was
    /// replaced or the session is near its end (D-F16-5); the shell's own page otherwise.
    pub(crate) fn show(self: &Arc<Self>, app: &AppHandle) {
        let Some(window) = window(app) else {
            return;
        };
        let shown = window.is_visible().unwrap_or(false)
            && window.url().is_ok_and(|url| !is_own_page(url.as_str()));
        let (connected, handed, server_now) = {
            let mut inner = self.inner();
            inner.about = false;
            let server = inner
                .status
                .as_ref()
                .and_then(|status| status.server_id.clone());
            (
                matches!(inner.state, ShellState::Connected(_)),
                inner.handed.clone(),
                server,
            )
        };
        if connected
            && handoff::on_show(handed.as_ref(), server_now.as_deref(), &self.clock, shown)
                == OnShow::Renew
        {
            let mode = self.inner().mode.clone();
            let mut arguments = vec!["open", "--no-browser", "--json"];
            arguments.extend(mode.root_arguments());
            let ran = self.run("open", &arguments);
            if let Some(opened) = ran.document::<Opened>() {
                let handed = handoff::hand(&WindowOf(&window), opened, &self.clock);
                self.inner().handed = Some(handed);
            }
        } else if !connected {
            self.draw(app);
        }
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }

    /// Holds the shell's own read-only session on the server, for the tray and the
    /// notifications (D-F16-6). One watcher per server.
    fn watch(self: &Arc<Self>, app: &AppHandle, opened: &Opened) {
        let Some(port) = opened.port() else {
            return;
        };
        {
            let mut inner = self.inner();
            if inner.watching == Some(port) {
                return;
            }
            inner.watching = Some(port);
        }
        let (shell, app) = (Arc::clone(self), app.clone());
        std::thread::spawn(move || {
            let mode = shell.inner().mode.clone();
            let mut launch = || {
                let mut arguments = vec!["open", "--no-browser", "--json"];
                arguments.extend(mode.root_arguments());
                let opened = shell.run("open", &arguments).document::<Opened>()?;
                opened
                    .address
                    .split_once("#launch=")
                    .map(|(_, token)| token.to_owned())
            };
            let outcome = session::watch(&Loopback, port, &mut launch, &mut |update| {
                shell.heard(&app, &update)
            });
            shell.inner().watching = None;
            if outcome == Outcome::AskService {
                shell.refresh(&app);
            }
        });
    }

    /// One update of the session: the status for the tray, a transition for a notification.
    fn heard(self: &Arc<Self>, app: &AppHandle, update: &Update) -> bool {
        if let Update::Status(status) = update {
            self.inner().status = Some(status.clone());
            if !self.relaunched(app, &status.version) {
                return false;
            }
        }
        let focused = window(app).is_some_and(|window| {
            window.is_visible().unwrap_or(false) && window.is_focused().unwrap_or(false)
        });
        let told = self
            .notifier
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .hear(update, focused);
        if let Some(sentence) = told {
            let _ = app
                .notification()
                .builder()
                .title(words::APP_NAME)
                .body(sentence)
                .show();
        }
        self.draw(app);
        true
    }

    /// D-F16-16: a newer Fire, and a program file that now says its version, starts the new
    /// shell once. `false`: this shell is ending.
    fn relaunched(&self, app: &AppHandle, server: &str) -> bool {
        let decided =
            relaunch::decide(VERSION, server, self.relaunched_for.as_deref(), &mut || {
                let output = std::process::Command::new(&self.own)
                    .arg("--version")
                    .output()
                    .ok()?;
                let text = String::from_utf8_lossy(&output.stdout).into_owned();
                text.split_whitespace().nth(1).map(str::to_owned)
            });
        match decided {
            Relaunch::Stay => true,
            Relaunch::Older => {
                self.inner().older = true;
                true
            }
            Relaunch::Start { version } => {
                let mut command = std::process::Command::new(&self.own);
                command.args([relaunch::RELAUNCHED_FOR, version.as_str(), "--background"]);
                if command.spawn().is_ok() {
                    self.quit(app, false);
                    return false;
                }
                true
            }
        }
    }

    /// Start Fire, or Set up Fire (D-F16-4, D-F16-9).
    pub(crate) fn start(self: &Arc<Self>, app: &AppHandle, install: bool) {
        if self.inner().mode.is_child() {
            self.supervisor().request_start();
        } else {
            let started = state::start(&self.fire, install);
            self.log.ran(
                if install {
                    "service install"
                } else {
                    "service start"
                },
                Some(i32::from(started.is_err())),
            );
            if let Err(error) = started {
                self.inner().state = ShellState::Problem(error);
                self.draw(app);
                return;
            }
        }
        self.refresh(app);
    }

    /// Stop Fire, after a confirmation (D-F16-17).
    pub(crate) fn stop(self: &Arc<Self>, app: &AppHandle) {
        let confirmed = app
            .dialog()
            .message(words::stop::SAYS)
            .title(words::stop::TITLE)
            .buttons(MessageDialogButtons::OkCancelCustom(
                words::menu::STOP.to_owned(),
                words::stop::CANCEL.to_owned(),
            ))
            .blocking_show();
        if !confirmed {
            return;
        }
        let mode = self.inner().mode.clone();
        if mode.is_child() {
            self.end_child(&mode, false);
            self.inner().state = child::ended_by_itself();
            self.draw(app);
        } else {
            let stopped = state::stop(&self.fire);
            self.log
                .ran("service stop", Some(i32::from(stopped.is_err())));
            self.refresh(app);
        }
    }

    fn end_child(&self, mode: &Mode, quit: bool) {
        if self.supervisor().shutdown(&self.fire, mode, quit) {
            self.log.ran("stop", None);
        }
        self.flush();
    }

    /// Quit: the shell ends; Fire keeps serving — unless it is the shell's own child (D-F16-17).
    pub(crate) fn quit(&self, app: &AppHandle, end_child: bool) {
        let mode = self.inner().mode.clone();
        if end_child && mode.is_child() {
            self.end_child(&mode, true);
        }
        self.flush();
        app.exit(0);
    }

    /// `open_in_browser`: `fire open`, the system's browser (D-F16-9).
    pub(crate) fn open_in_browser(&self) {
        let mode = self.inner().mode.clone();
        let mut arguments = vec!["open"];
        arguments.extend(mode.root_arguments());
        self.run("open-in-browser", &arguments);
        self.flush();
    }

    /// Decides one navigation of the window (D-F16-8).
    pub(crate) fn navigation(&self, address: &str, asked: Asked) -> bool {
        match navigation::decide(address, self.port(), asked) {
            Verdict::Show => true,
            Verdict::Browser => {
                open_browser(address);
                false
            }
            Verdict::Refuse { scheme } => {
                self.log.refused(&scheme);
                self.flush();
                false
            }
        }
    }

    /// The tray's menu, pressed.
    pub(crate) fn menu(self: &Arc<Self>, app: &AppHandle, id: &str) {
        match id {
            "open" => self.show(app),
            "start" => self.start(app, false),
            "stop" => self.stop(app),
            "sign-in" => {
                let on = !sign_in::is_on(&SystemEntry);
                let _ = sign_in::turn(
                    &SystemEntry,
                    on,
                    shell_core::fire::Os::current(),
                    &self.own,
                    self.writes,
                );
                self.draw(app);
            }
            "about" => {
                self.about(app);
            }
            "quit" => self.quit(app, true),
            _ => {}
        }
    }

    /// Pressing the icon: the window on Windows and Linux; the menu on macOS (D-F16-10).
    pub(crate) fn tray_event(self: &Arc<Self>, tray: &TrayIcon, event: &TrayIconEvent) {
        if cfg!(target_os = "macos") {
            return;
        }
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            self.show(tray.app_handle());
        }
    }

    /// Closing the window hides it while there is a tray, and quits the shell without one
    /// (D-F16-7, D-F16-11).
    pub(crate) fn close_hides(&self) -> bool {
        tray::on_close(&TrayHost(self.has_tray)) == tray::OnClose::Hide
    }
}

struct TrayHost(bool);

impl tray::Platform for TrayHost {
    fn has_tray(&self) -> bool {
        self.0
    }
}

/// What `fire` said, for the shell's page: its sentence and its codes.
fn said(error: Option<&FireError>) -> Value {
    error.map_or(Value::Null, |error| {
        json!({ "message": error.message, "code": error.code, "exit_code": error.exit_code, "reason": error.reason })
    })
}

/// The hand-off's view of the window.
struct WindowOf<'a>(&'a WebviewWindow);

impl handoff::Window for WindowOf<'_> {
    fn navigate(&self, address: &str) {
        if let Ok(url) = address.parse() {
            let _ = self.0.navigate(url);
        }
    }
}

pub(crate) fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WINDOW)
}

/// The tray's four forms: a different shape each, as well as a different colour (D-F16-10).
pub(crate) fn tray_image(form: Form) -> tauri::image::Image<'static> {
    let bytes: &'static [u8] = match form {
        Form::Ready => include_bytes!("../icons/tray-ready.png"),
        Form::Working => include_bytes!("../icons/tray-working.png"),
        Form::Attention => include_bytes!("../icons/tray-attention.png"),
        Form::Stopped => include_bytes!("../icons/tray-stopped.png"),
    };
    tauri::image::Image::from_bytes(bytes)
        .unwrap_or_else(|_| tauri::image::Image::new(&[0, 0, 0, 0], 1, 1))
        .to_owned()
}

/// The tray's menu, in its fixed order (D-F16-10).
pub(crate) fn build_menu(app: &AppHandle, items: &[Item]) -> tauri::Result<Menu<tauri::Wry>> {
    let mut built: Vec<Box<dyn IsMenuItem<tauri::Wry>>> = Vec::new();
    for (n, item) in items.iter().enumerate() {
        let label = item.label();
        let one: Box<dyn IsMenuItem<tauri::Wry>> = match item {
            Item::Line(_) => Box::new(MenuItem::with_id(
                app,
                format!("line-{n}"),
                label,
                false,
                None::<&str>,
            )?),
            Item::Separator => Box::new(PredefinedMenuItem::separator(app)?),
            Item::Open => Box::new(MenuItem::with_id(app, "open", label, true, None::<&str>)?),
            Item::Start => Box::new(MenuItem::with_id(app, "start", label, true, None::<&str>)?),
            Item::Stop => Box::new(MenuItem::with_id(app, "stop", label, true, None::<&str>)?),
            Item::OpenAtSignIn { on } => Box::new(CheckMenuItem::with_id(
                app,
                "sign-in",
                label,
                true,
                *on,
                None::<&str>,
            )?),
            Item::About => Box::new(MenuItem::with_id(app, "about", label, true, None::<&str>)?),
            Item::Quit { .. } => {
                Box::new(MenuItem::with_id(app, "quit", label, true, None::<&str>)?)
            }
        };
        built.push(one);
    }
    let references: Vec<&dyn IsMenuItem<tauri::Wry>> = built.iter().map(AsRef::as_ref).collect();
    Menu::with_items(app, &references)
}

/// Hands an `https` address to the system's browser: a program and an argument array, never a
/// shell (D-F16-8, as F12 D-F12-54 starts it).
fn open_browser(address: &str) {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32.exe");
        command.args(["url.dll,FileProtocolHandler", address]);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg(address);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(address);
        command
    };
    let _ = command.spawn();
}

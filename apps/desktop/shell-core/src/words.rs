// SPDX-License-Identifier: Apache-2.0
//! Every sentence the shell shows outside its own pages: the tray's tooltip and menu, the
//! notifications, the confirmation of a stop (spec F16, D-F16-23). Plain British English, in one
//! place, ready for other languages; the pages have their own catalogue (`ui/src/i18n/en-GB.ts`).
//!
//! A notification's sentence is fixed and holds nothing a document said (D-F16-12, W6).

/// The name the operating system shows for the application (Q-F16-2: without the sign).
pub const APP_NAME: &str = "Ever Fire";

/// Native controls that remain reachable while a Fire Live review is open.
pub mod live {
    /// Application menu.
    pub const MENU: &str = "Fire Live";
    /// Network picker.
    pub const CONNECT: &str = "Connect to a network…";
    /// Storage and recovery menu entry.
    pub const STORAGE: &str = "USB storage and downloads…";
    /// Update source selection.
    pub const UPDATES: &str = "Knowledge base updates…";
    /// Same-boot restart.
    pub const RESTART: &str = "Restart Fire";
    /// Power-off confirmation.
    pub const POWER: &str = "Shut down…";
    /// Opened with no changes to the current plan.
    pub const RECOVERY: &str = "USB storage and downloads";
    /// Leave the review in place.
    pub const CLOSE: &str = "Close";
    /// Network error title.
    pub const NETWORK: &str = "Network connection";
    /// No network picker or a cancelled selection.
    pub const PICKER_FAILED: &str = "The network picker closed or could not start. Check the adapter and try again from the Fire Live menu.";

    /// Local measurements only. No path, network name or model name is included.
    pub fn recovery(space: Option<(u64, u64)>, partials: Option<usize>, network: &str) -> String {
        let storage = space.map_or_else(
            || "USB space unavailable".to_owned(),
            |(free, total)| format!("{} MiB free of {} MiB on the USB", free >> 20, total >> 20),
        );
        let interrupted = partials.map_or_else(String::new, |n| {
            format!("\nPartial downloads on the USB: {n}")
        });
        format!(
            "{storage}{interrupted}\nNetwork status: {network}\n\nIf a download stopped, reconnect and retry the same plan. Fire checks partial files before resuming. For low space, choose a smaller model or prepare a larger drive. Replace damaged or expired media with a freshly verified image."
        )
    }
}

/// The tray's tooltips (D-F16-10).
pub mod tooltip {
    /// Ready and nothing raised.
    pub const READY: &str = "Ever Fire is serving models";
    /// A run, a tuning or an update is in hand.
    pub const WORKING: &str = "Ever Fire is working";
    /// Fire is starting, or not answering yet.
    pub const STARTING: &str = "Ever Fire is starting";
    /// Fire needs the person.
    pub const ATTENTION: &str = "Ever Fire needs you";
    /// The service is not running, not set up, or the app is incomplete.
    pub const STOPPED: &str = "Ever Fire is stopped";
}

/// The tray's menu (D-F16-10, D-F16-15, D-F16-17, D-F16-19).
pub mod menu {
    /// Opens the window.
    pub const OPEN: &str = "Open Ever Fire";
    /// Starts Fire.
    pub const START: &str = "Start Fire";
    /// Stops Fire, after a confirmation.
    pub const STOP: &str = "Stop Fire";
    /// The shell's own sign-in entry.
    pub const OPEN_AT_SIGN_IN: &str = "Open at sign-in";
    /// The about page.
    pub const ABOUT: &str = "About Ever Fire";
    /// Ends the shell; Fire keeps serving.
    pub const QUIT: &str = "Quit";
    /// Ends the shell and the Fire it started (D-F16-19).
    pub const QUIT_CHILD: &str = "Quit (stops Fire)";
    /// The line under the state in child mode (D-F16-19).
    pub const CHILD_NOTE: &str = "Fire runs while this app runs, and does not start at sign-in";
}

/// The state line at the top of the menu, one per state (D-F16-4, D-F16-10).
pub mod state {
    /// Connected, ready.
    pub const READY: &str = "Ever Fire is serving models";
    /// Connected, Fire says it is working.
    pub const WORKING: &str = "Ever Fire is working";
    /// Connected, Fire needs the person.
    pub const ATTENTION: &str = "Ever Fire needs you";
    /// The app has no `fire` beside it.
    pub const FIRE_NOT_FOUND: &str = "This app is incomplete: reinstall Ever Fire";
    /// The `fire` beside it does not answer.
    pub const FIRE_NOT_RUNNABLE: &str = "This app's Fire does not start: reinstall Ever Fire";
    /// Fire is not set up to run on this account.
    pub const SERVICE_NOT_REGISTERED: &str = "Ever Fire is not set up on this account";
    /// The service is stopped.
    pub const SERVICE_STOPPED: &str = "Ever Fire is stopped";
    /// The service runs and its server does not answer yet.
    pub const SERVER_NOT_ANSWERING: &str = "Ever Fire is starting";
    /// The state root was written by a newer Fire.
    pub const STATE_NEWER: &str = "A newer Ever Fire wrote this computer's settings";
    /// The state root cannot be read.
    pub const PERMISSION_DENIED: &str = "Ever Fire cannot read its settings";
}

/// The notifications (D-F16-12): one fixed sentence each.
pub mod notification {
    /// A plan waits for the person's review.
    pub const APPROVAL: &str = "Ever Fire has a plan ready for you to review.";
    /// A question or a brain choice waits.
    pub const QUESTION: &str = "Ever Fire has a question about the setup.";
    /// A restart of the computer waits.
    pub const REBOOT: &str = "Restart this computer to finish setting up Ever Fire.";
    /// The system's administrator prompt is showing.
    pub const ELEVATION: &str =
        "Ever Fire is asking for an administrator's approval. Look for the system's prompt.";
    /// A setup run ended `DONE`.
    pub const DONE: &str = "Ever Fire is set up.";
    /// A setup run ended `FAILED`.
    pub const FAILED: &str = "Ever Fire could not finish the setup.";
    /// A model stopped answering.
    pub const MODEL_STOPPED: &str = "A model stopped answering.";
    /// A new version of Fire is available.
    pub const UPDATE: &str = "A new version of Ever Fire is available.";
}

/// The confirmation of **Stop Fire** (D-F16-17).
pub mod stop {
    /// Its title.
    pub const TITLE: &str = "Stop Ever Fire?";
    /// The button that does nothing.
    pub const CANCEL: &str = "Cancel";
    /// What stopping does.
    pub const SAYS: &str =
        "Programs that use models on this computer get no answer until Fire is started again.";
}

/// A state word the shell's view does not know: shown, never dropped (D-F16-10).
pub fn says_word(word: &str) -> String {
    format!("Ever Fire says: {word}")
}

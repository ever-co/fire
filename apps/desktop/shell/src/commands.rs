// SPDX-License-Identifier: Apache-2.0
//! The argument-free commands of the shell's own pages (spec F16, D-F16-9, W2). Each takes no argument
//! from a page: what it acts on is the shell's own state. Fire's page is granted none of them.

// The framework's command macro hands the application and the managed state by value.
#![allow(clippy::needless_pass_by_value)]

use std::sync::Arc;

use serde_json::Value;
use tauri::{AppHandle, State};

use crate::app::Shell;

/// Pull after listener registration, including `WebKit` reloads that missed an early push.
#[tauri::command(async)]
pub(crate) fn initial_state(shell: State<'_, Arc<Shell>>) -> Option<Value> {
    shell.shown()
}

/// `fire service install`, which registers the service and starts it.
#[tauri::command(async)]
pub(crate) fn set_up_fire(app: AppHandle, shell: State<'_, Arc<Shell>>) {
    shell.start(&app, true);
}

/// `fire service start`, or the shell's child.
#[tauri::command(async)]
pub(crate) fn start_fire(app: AppHandle, shell: State<'_, Arc<Shell>>) {
    shell.start(&app, false);
}

/// Asks `fire service status` and moves to the state it says.
#[tauri::command(async)]
pub(crate) fn try_again(app: AppHandle, shell: State<'_, Arc<Shell>>) {
    shell.refresh(&app);
}

/// `fire open`: the page in the system's browser, the way out when the window cannot show it.
#[tauri::command(async)]
pub(crate) fn open_in_browser(shell: State<'_, Arc<Shell>>) {
    shell.open_in_browser();
}

/// The shell's version and `fire --version`'s line.
#[tauri::command(async)]
pub(crate) fn about(app: AppHandle, shell: State<'_, Arc<Shell>>) -> Value {
    shell.about(&app)
}

/// Read local measurements while the welcome page is active.
#[tauri::command(async)]
pub(crate) fn live_status(
    shell: State<'_, Arc<Shell>>,
) -> Result<crate::live::Snapshot, &'static str> {
    shell.welcome.inspect(false)
}

/// Open the fixed native connection picker and measure the result.
#[tauri::command(async)]
pub(crate) fn live_connect(
    shell: State<'_, Arc<Shell>>,
) -> Result<crate::live::Snapshot, &'static str> {
    shell.welcome.inspect(true)
}

/// Start only after `NetworkManager` confirms networking is off.
#[tauri::command(async)]
pub(crate) fn live_offline(
    app: AppHandle,
    shell: State<'_, Arc<Shell>>,
) -> Result<(), &'static str> {
    shell.welcome.finish(true)?;
    shell.refresh(&app);
    Ok(())
}

/// Keep the current network configuration. Setup retains normal review and consent.
#[tauri::command(async)]
pub(crate) fn live_continue(
    app: AppHandle,
    shell: State<'_, Arc<Shell>>,
) -> Result<(), &'static str> {
    shell.welcome.finish(false)?;
    shell.refresh(&app);
    Ok(())
}

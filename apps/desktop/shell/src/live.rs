// SPDX-License-Identifier: Apache-2.0
//! Fixed operations in the verified Live environment. No path, URL or process argument
//! comes from a page. Installed desktop sessions never get an active welcome.
use shell_core::words::live as labels;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};

const STORE: &str = "/run/fire-state/store";
const DONE: &str = "/run/fire-state/.live-welcome-done";
const PROOF: &str = "/sys/firmware/qemu_fw_cfg/by_name/opt/ever-fire/verify/raw";
const NM: &str = "/usr/bin/nmcli";

fn show_welcome(ready: bool, resumed: bool, proof: bool) -> bool {
    ready && !resumed && !proof
}

fn live_boot() -> bool {
    cfg!(target_os = "linux")
        && std::env::var_os("FIRE_LIVE_ROOT").as_deref()
            == Some(std::ffi::OsStr::new("/usr/lib/ever-fire-live"))
        && Path::new("/run/fire-ready").is_file()
        && Path::new(STORE).is_dir()
}

pub(crate) struct Welcome {
    pending: AtomicBool,
    changing: Mutex<()>,
}

impl Welcome {
    pub(crate) fn new(live: bool) -> Self {
        let pending = live
            && show_welcome(
                live_boot(),
                Path::new(DONE).is_file()
                    || fs::read_dir("/run/fire-state/runs").is_ok_and(|mut runs| {
                        runs.any(|r| r.is_ok_and(|e| e.path().join("plan.json").is_file()))
                    }),
                Path::new(PROOF).is_file(),
            );
        Self {
            pending: AtomicBool::new(pending),
            changing: Mutex::new(()),
        }
    }

    pub(crate) fn pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    fn require_pending(&self) -> Result<(), &'static str> {
        if self.pending() && live_boot() {
            Ok(())
        } else {
            Err("not_live")
        }
    }

    pub(crate) fn inspect(&self, connect_first: bool) -> Result<Snapshot, &'static str> {
        let _guard = self.changing.try_lock().map_err(|_| "busy")?;
        self.require_pending()?;
        if connect_first {
            connect()?;
        }
        Ok(snapshot())
    }

    pub(crate) fn finish(&self, offline: bool) -> Result<(), &'static str> {
        let _guard = self.changing.try_lock().map_err(|_| "busy")?;
        self.require_pending()?;
        if offline {
            disable_network(nm)?;
        }
        // This directory is a private tmpfs. The marker contains no consent or network state.
        fs::File::create_new(DONE).map_err(|_| "session")?;
        self.pending.store(false, Ordering::Release);
        Ok(())
    }
}

fn output(exe: &str, args: &[&str]) -> Option<String> {
    let v = Command::new(exe)
        .env("LC_ALL", "C")
        .args(args)
        .stdin(Stdio::null())
        .output()
        .ok()?;
    v.status
        .success()
        .then(|| String::from_utf8_lossy(&v.stdout).trim().to_owned())
}

fn nm(args: &[&str]) -> Option<String> {
    let mut full = vec!["--wait", "5"];
    full.extend_from_slice(args);
    output(NM, &full)
}

fn disable_network(mut call: impl FnMut(&[&str]) -> Option<String>) -> Result<(), &'static str> {
    if call(&["networking"]).as_deref() == Some("disabled") {
        return Ok(());
    }
    if call(&["networking", "off"]).is_some()
        && call(&["networking"]).as_deref() == Some("disabled")
    {
        Ok(())
    } else {
        Err("offline_denied")
    }
}

fn connect() -> Result<(), &'static str> {
    if !live_boot() {
        return Err("not_live");
    }
    if nm(&["networking"]).as_deref() == Some("disabled") && nm(&["networking", "on"]).is_none() {
        return Err("network_denied");
    }
    let status = Command::new("/usr/lib/ever-fire-live/controls")
        .arg("network")
        .status();
    if status.is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err("network_closed")
    }
}

fn space(text: &str) -> Option<(u64, u64)> {
    let mut numbers = text.lines().last()?.split_ascii_whitespace();
    let free = numbers.next()?.parse().ok()?;
    let total = numbers.next()?.parse().ok()?;
    (total > 0 && free <= total && numbers.next().is_none()).then_some((free, total))
}

fn count(folder: &str, suffix: &str) -> Option<usize> {
    let mut found = 0;
    for file in fs::read_dir(folder).ok()? {
        let file = file.ok()?;
        let name = file.file_name();
        if name
            .to_str()
            .and_then(|n| n.strip_suffix(suffix))
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
            && file.file_type().ok()?.is_file()
        {
            found += 1;
        }
    }
    Some(found)
}

#[derive(serde::Serialize)]
pub(crate) struct Snapshot {
    network: &'static str,
    space: Option<(u64, u64)>,
    extras: Option<usize>,
    partials: Option<usize>,
}

fn snapshot() -> Snapshot {
    let network = match nm(&["networking"]).as_deref() {
        Some("disabled") => "disabled",
        Some("enabled") => {
            match nm(&["--terse", "--fields", "STATE", "general", "status"]).as_deref() {
                Some("connected") => "connected",
                Some("connected (local only)" | "connected (site only)") => "limited",
                Some("disconnected" | "disconnecting" | "connecting") => "disconnected",
                _ => "unknown",
            }
        }
        _ => "unknown",
    };
    Snapshot {
        network,
        space: output("/usr/bin/df", &["-B1", "--output=avail,size", STORE])
            .and_then(|s| space(&s)),
        extras: count("/run/fire-extras/blobs", ""),
        partials: count("/run/fire-state/store/downloads", ".part"),
    }
}

/// Available from the native menu even when the window is already showing a review.
/// This never navigates the webview or discards the active plan.
pub(crate) fn network_menu(app: &tauri::AppHandle, show_storage: bool) {
    if !live_boot() {
        return;
    }
    if show_storage {
        let info = snapshot();
        let message = labels::recovery(info.space, info.partials, info.network);
        if !app
            .dialog()
            .message(message)
            .title(labels::RECOVERY)
            .buttons(MessageDialogButtons::OkCancelCustom(
                labels::CONNECT.to_owned(),
                labels::CLOSE.to_owned(),
            ))
            .blocking_show()
        {
            return;
        }
    }
    if connect().is_err() {
        app.dialog()
            .message(labels::PICKER_FAILED)
            .title(labels::NETWORK)
            .blocking_show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_fresh_interactive_live_boot_waits() {
        assert!(show_welcome(true, false, false));
        assert!(!show_welcome(false, false, false));
        assert!(!show_welcome(true, true, false));
        assert!(!show_welcome(true, false, true));
        let installed = Welcome::new(false);
        assert!(installed.inspect(true).is_err());
        assert!(installed.finish(true).is_err());
    }
    #[test]
    fn measured_space_has_bounds_and_unknown_is_not_zero() {
        assert_eq!(space("Avail 1B-blocks\n  0  120"), Some((0, 120)));
        assert_eq!(space("Avail 1B-blocks\n  12  120\n"), Some((12, 120)));
        for bad in ["", "???", "120 0", "121 120", "0 0", "-1 100", "1 2 3"] {
            assert_eq!(space(bad), None);
        }
    }
    #[test]
    fn offline_requires_a_confirmed_disabled_state() {
        let mut replies = ["enabled", "", "disabled"].into_iter();
        assert!(disable_network(|_| replies.next().map(str::to_owned)).is_ok());
        assert!(disable_network(|_| Some("enabled".to_owned())).is_err());
        assert!(disable_network(|_| None).is_err());
        let mut calls = 0;
        assert!(
            disable_network(|_| {
                calls += 1;
                Some("disabled".to_owned())
            })
            .is_ok()
        );
        assert_eq!(calls, 1);
    }
}

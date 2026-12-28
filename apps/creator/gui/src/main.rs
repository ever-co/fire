// SPDX-License-Identifier: Apache-2.0
//! Ever Fire USB Creator. Paths originate only in native dialogs.
#![cfg_attr(windows, windows_subsystem = "windows")]
#![forbid(unsafe_code)]

use fire_usb::{Destination, Drive, Plan, Progress, VerifiedRelease, drives, open_manifest};
use serde::{Deserialize, Serialize};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

type Result<T> = std::result::Result<T, String>;
#[derive(Default)]
struct Session {
    release: Option<VerifiedRelease>,
    image_only: bool,
    output: Option<PathBuf>,
    running: bool,
    progress: Option<Progress>,
}
type Shared = Arc<Mutex<Session>>;
fn error(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn idle(state: &Shared) -> Result<std::sync::MutexGuard<'_, Session>> {
    let lock = state.lock().map_err(error)?;
    if lock.running {
        return Err("A write is already running".into());
    }
    Ok(lock)
}

#[derive(Serialize)]
struct Preview {
    release: VerifiedRelease,
    cache: PathBuf,
}

#[tauri::command]
async fn choose_release(
    app: AppHandle,
    state: State<'_, Shared>,
    image_only: bool,
) -> Result<Option<Preview>> {
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("Signed Fire Live release", &["json"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let release = open_manifest(&file.into_path().map_err(error)?).map_err(error)?;
    let cache = app.path().app_cache_dir().map_err(error)?;
    let mut session = idle(&state)?;
    session.release = Some(release.clone());
    session.image_only = image_only;
    session.output = None;
    Ok(Some(Preview { release, cache }))
}

#[tauri::command]
async fn choose_file(app: AppHandle, state: State<'_, Shared>) -> Result<Option<String>> {
    let name = if idle(&state)?.image_only {
        "ever-fire-replacement.img"
    } else {
        "ever-fire.img"
    };
    let Some(file) = app
        .dialog()
        .file()
        .add_filter("New disk image", &["img"])
        .set_file_name(name)
        .blocking_save_file()
    else {
        return Ok(None);
    };
    let path = file.into_path().map_err(error)?;
    if path.try_exists().map_err(error)? || path.extension().is_none_or(|s| s != "img") {
        return Err("Choose a new .img file. Existing files are protected.".into());
    }
    idle(&state)?.output = Some(path.clone());
    Ok(Some(path.display().to_string()))
}

#[tauri::command]
async fn media(state: State<'_, Shared>) -> Result<Vec<Drive>> {
    if idle(&state)?.image_only {
        return Ok(Vec::new());
    }
    tauri::async_runtime::spawn_blocking(drives)
        .await
        .map_err(error)?
        .map_err(error)
}

#[tauri::command]
fn progress(state: State<'_, Shared>) -> Result<Option<Progress>> {
    Ok(state.lock().map_err(error)?.progress.clone())
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
enum Output {
    Image {
        capacity: u64,
    },
    Usb {
        id: String,
        confirmation: String,
        backup: bool,
    },
}

fn check_destination(image_only: bool, output: &Output) -> Result<()> {
    if image_only && matches!(output, Output::Usb { .. }) {
        return Err("A replacement image requires a new file".into());
    }
    Ok(())
}

#[tauri::command]
async fn run_creator(
    app: AppHandle,
    state: State<'_, Shared>,
    output: Output,
    extras: Vec<String>,
    offline: bool,
) -> Result<Plan> {
    let cache = app.path().app_cache_dir().map_err(error)?;
    let (release, file) = {
        let mut session = idle(&state)?;
        let release = session.release.clone().ok_or("Select a signed release")?;
        check_destination(session.image_only, &output)?;
        session.running = true;
        session.progress = None;
        (release, session.output.clone())
    };
    let current = Arc::clone(&state);
    let response = tauri::async_runtime::spawn_blocking(move || {
        let destination = match output {
            Output::Image { capacity } => Destination::Image {
                capacity, path: file.ok_or("Choose a new output file")?,
            },
            Output::Usb { id, confirmation, backup } => {
                let d = drives().map_err(error)?.into_iter().find(|d| d.id == id)
                    .ok_or("Drive changed. Refresh the list.")?;
                if !backup || confirmation != d.confirmation {
                    return Err("Back up the drive and enter its erase phrase.".to_string());
                }
                let consent = app.dialog().message(format!(
                    "Erase all partitions and files on {} ({:.2} GB, ID {}) and write Fire Live {}?",
                    d.name, d.capacity as f64 / 1e9, &d.confirmation[6..], release.version
                )).title("Erase USB drive?").kind(MessageDialogKind::Warning)
                  .buttons(MessageDialogButtons::OkCancel).blocking_show();
                if !consent { return Err("Cancelled. The drive is unchanged.".into()); }
                Destination::Usb { id, confirmation, backup }
            }
        };
        release.create(&cache, destination, &extras, offline, &mut |p| {
            if let Ok(mut session) = current.lock() { session.progress = Some(p); }
        }).map_err(error)
    }).await;
    state.lock().map_err(error)?.running = false;
    response.map_err(error)?
}

#[test]
fn replacement_rejects_even_a_confirmed_usb_request() {
    let request = Output::Usb {
        id: "sample".into(),
        backup: true,
        confirmation: "ERASE 12345678".into(),
    };
    assert!(check_destination(true, &request).is_err());
    assert!(check_destination(false, &request).is_ok());
    assert!(
        check_destination(
            true,
            &Output::Image {
                capacity: 16_000_000_000
            }
        )
        .is_ok()
    );
}

fn main() {
    tauri::Builder::default()
        .manage(Shared::default())
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let state = window.state::<Shared>();
                if state.lock().is_ok_and(|session| session.running) {
                    api.prevent_close();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            choose_release,
            choose_file,
            media,
            progress,
            run_creator
        ])
        .run(tauri::generate_context!())
        .expect("USB creator startup");
}

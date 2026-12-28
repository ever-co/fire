// SPDX-License-Identifier: Apache-2.0
//! The Ever Fire desktop app (spec F16): a window on the page Fire serves, a tray icon,
//! notifications when Fire needs the person, and a sign-in entry of its own. It holds no Fire
//! logic: what it knows comes from the `fire` beside it and the local API.
//!
//! Arguments: `--background` (no window at start), `--open-at-sign-in on|off` (writes or removes
//! the shell's entry and ends), `--relaunched-for <version>` (D-F16-16), `--version`; and
//! development mode, `--dev-root <dir> --fire <path>` (D-F16-24): the named `fire` runs as the
//! shell's child on that state root, `fire service` is never called, no sign-in entry is written,
//! and the log goes to standard error.

// No console window for the program on Windows.
#![windows_subsystem = "windows"]

mod app;
mod commands;
mod entry;
mod live;
mod logfile;
mod runner;

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use shell_core::fire::{Os, fire_beside};
use shell_core::navigation::Asked;
use shell_core::sign_in::{self, Writes};
use shell_core::state::Mode;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};

use app::{Shell, WINDOW};
use entry::SystemEntry;
use logfile::Sink;
use runner::Runner;

/// What the command line asked for.
#[derive(Debug, Default)]
struct Arguments {
    live: bool,
    background: bool,
    version: bool,
    open_at_sign_in: Option<bool>,
    relaunched_for: Option<String>,
    dev_root: Option<String>,
    fire: Option<PathBuf>,
}

fn arguments() -> Result<Arguments, String> {
    let mut parsed = Arguments::default();
    let mut given = std::env::args().skip(1);
    while let Some(argument) = given.next() {
        match argument.as_str() {
            "--live" if cfg!(target_os = "linux") => parsed.live = true,
            "--background" => parsed.background = true,
            "--version" => parsed.version = true,
            "--open-at-sign-in" => {
                parsed.open_at_sign_in = match given.next().as_deref() {
                    Some("on") => Some(true),
                    Some("off") => Some(false),
                    _ => return Err("--open-at-sign-in takes on or off".to_owned()),
                }
            }
            "--relaunched-for" => parsed.relaunched_for = given.next(),
            "--dev-root" => parsed.dev_root = given.next(),
            "--fire" => parsed.fire = given.next().map(PathBuf::from),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if parsed.dev_root.is_some() != parsed.fire.is_some() {
        return Err("development mode takes both --dev-root and --fire".to_owned());
    }
    if parsed.live
        && (parsed.dev_root.is_some()
            || parsed.background
            || parsed.open_at_sign_in.is_some()
            || parsed.relaunched_for.is_some())
    {
        return Err("--live starts an interactive standalone session".to_owned());
    }
    Ok(parsed)
}

/// The file that starts this program again: the `AppImage` when it runs from one — its own
/// path is then inside a folder that is gone when it ends — and the program's file otherwise
/// (spec F16, D-F16-34). The sign-in entry and the start after an update name this file.
fn started_file(program_file: &Path) -> PathBuf {
    if cfg!(target_os = "linux") {
        let image = std::env::var_os("APPIMAGE").map(PathBuf::from);
        let folder = std::env::var_os("APPDIR").map(PathBuf::from);
        if let Some(image) = own_app_image(program_file, image, folder) {
            return image;
        }
    }
    program_file.to_path_buf()
}

/// The `AppImage` this program runs from, if it does: `APPIMAGE` names a file, and this program
/// is inside the folder `APPDIR` names. Every program started from an `AppImage` inherits both,
/// one started from another's too, so the folder is what says the file is this program's own.
fn own_app_image(
    program_file: &Path,
    image: Option<PathBuf>,
    folder: Option<PathBuf>,
) -> Option<PathBuf> {
    let image = image.filter(|path| path.is_absolute() && path.is_file())?;
    let folder = folder.filter(|path| path.is_absolute())?;
    // The program's own path is a real one; the folder is made one before the two are compared.
    let folder = std::fs::canonicalize(&folder).unwrap_or(folder);
    program_file.starts_with(&folder).then_some(image)
}

fn main() {
    let parsed = match arguments() {
        Ok(parsed) => parsed,
        Err(message) => {
            let _ = writeln!(std::io::stderr(), "ever-fire-desktop: {message}");
            std::process::exit(2);
        }
    };
    if parsed.version {
        let _ = writeln!(std::io::stdout(), "ever-fire-desktop {}", app::VERSION);
        return;
    }
    let program_file = std::env::current_exe().unwrap_or_default();
    let own = started_file(&program_file);
    let development = parsed.dev_root.clone().zip(parsed.fire.clone());
    let writes = if development.is_some() || parsed.live {
        Writes::Never
    } else {
        Writes::Yes
    };
    if let Some(on) = parsed.open_at_sign_in {
        let code = i32::from(sign_in::turn(&SystemEntry, on, Os::current(), &own, writes).is_err());
        std::process::exit(code);
    }
    // At each start, an entry that is on is written again from this program's path.
    let _ = sign_in::refresh(&SystemEntry, Os::current(), &own, writes);

    let (mode, program, sink, webview_folder) = if let Some((root, fire)) = development {
        let folder = PathBuf::from(format!("{root}-desktop"));
        (Mode::Development { root }, fire, Sink::Stderr, Some(folder))
    } else if parsed.live {
        let fire = fire_beside(&program_file, Os::current()).unwrap_or_default();
        (Mode::Child, fire, Sink::Stderr, None)
    } else {
        let folder = logfile::folder();
        let program = fire_beside(&program_file, Os::current()).unwrap_or_default();
        let sink = folder.clone().map_or(Sink::Stderr, Sink::Folder);
        (
            Mode::Service,
            program,
            sink,
            folder.map(|folder| folder.join("webview")),
        )
    };
    let has_tray = !parsed.live
        && (!cfg!(target_os = "linux")
            || std::env::var("XDG_CURRENT_DESKTOP")
                .is_ok_and(|desktop| !desktop.contains("GNOME")));
    let shell = Arc::new(Shell::new(
        Runner { program },
        mode,
        own,
        parsed.relaunched_for.clone(),
        sink,
        has_tray,
        parsed.live,
    ));
    let background = parsed.background || parsed.relaunched_for.is_some();

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, given, _folder| {
            // Starting the app again shows the window of the running one; `--background` shows nothing.
            if !given.iter().any(|one| one == "--background") {
                let shell: tauri::State<'_, Arc<Shell>> = app.state();
                shell.show(app);
            }
        }))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .manage(Arc::clone(&shell))
        .invoke_handler(tauri::generate_handler![
            commands::set_up_fire,
            commands::start_fire,
            commands::try_again,
            commands::open_in_browser,
            commands::about,
            commands::initial_state,
            commands::live_status,
            commands::live_connect,
            commands::live_offline,
            commands::live_continue
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            build_window(&handle, &shell, webview_folder.as_ref())?;
            device_menu(&handle, &program_file, parsed.live, &shell)?;
            build_tray(&handle, &shell)?;
            let started = Arc::clone(&shell);
            std::thread::spawn(move || {
                started.refresh(&handle);
                if !background {
                    started.show(&handle);
                }
            });
            Ok(())
        })
        .run(tauri::generate_context!());
    if let Err(error) = result {
        let _ = writeln!(std::io::stderr(), "ever-fire-desktop: {error}");
        std::process::exit(1);
    }
}

/// One window, hidden until shown; 1470 × 860 logical pixels or nine tenths of the work area,
/// whichever is smaller; never smaller than 360 × 480 (D-F16-7). It goes where the navigation
/// rule lets it (D-F16-8), keeps nothing of a page on disk, and downloads nothing.
fn build_window(
    app: &tauri::AppHandle,
    shell: &Arc<Shell>,
    folder: Option<&PathBuf>,
) -> tauri::Result<()> {
    let (mut width, mut height) = (1470.0_f64, 860.0_f64);
    if let Ok(Some(monitor)) = app.primary_monitor() {
        let area = monitor.work_area();
        let scale = monitor.scale_factor();
        width = width.min(f64::from(area.size.width) / scale * 0.9);
        height = height.min(f64::from(area.size.height) / scale * 0.9);
    }
    let navigating = Arc::clone(shell);
    let opening = Arc::clone(shell);
    let loading = Arc::clone(shell);
    let mut builder = WebviewWindowBuilder::new(app, WINDOW, WebviewUrl::App("index.html".into()))
        .title(shell_core::words::APP_NAME)
        .inner_size(width.max(360.0), height.max(480.0))
        .min_inner_size(360.0, 480.0)
        .visible(false)
        .center()
        .incognito(true)
        .on_navigation(move |url| navigating.navigation(url.as_str(), Asked::Navigation))
        .on_new_window(move |url, _features| {
            opening.navigation(url.as_str(), Asked::NewWindow);
            NewWindowResponse::Deny
        })
        .on_download(|_, _| shell_core::navigation::download_allowed())
        .on_page_load(move |window, payload| {
            if payload.event() == PageLoadEvent::Finished
                && app::is_own_page(payload.url().as_str())
            {
                loading.hand_state(&window);
            }
        });
    if let Some(folder) = folder {
        builder = builder.data_directory(folder.clone());
    }
    let window = builder.build()?;
    let closing = Arc::clone(shell);
    let handle = app.clone();
    let hiding = window.clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            if closing.close_hides() {
                api.prevent_close();
                let _ = hiding.hide();
            } else {
                closing.quit(&handle, true);
            }
        }
    });
    Ok(())
}

/// Only native menu events can launch a sibling program or a fixed Live action.
/// A page served over loopback has no access to the operating system.
fn device_menu(
    app: &tauri::AppHandle,
    program: &Path,
    live: bool,
    shell: &Arc<Shell>,
) -> tauri::Result<()> {
    use shell_core::words::live as labels;
    use tauri::menu::{MenuBuilder, SubmenuBuilder};
    let creator = program.with_file_name(format!(
        "ever-fire-usb-creator{}",
        std::env::consts::EXE_SUFFIX
    ));
    if !live && !creator.is_file() {
        return Ok(());
    }
    let menu = if live {
        SubmenuBuilder::new(app, labels::MENU)
            .text("live-network", labels::CONNECT)
            .text("live-storage", labels::STORAGE)
            .text("live-updates", labels::UPDATES)
            .text("live-restart", labels::RESTART)
            .separator()
            .text("live-power", labels::POWER)
    } else {
        SubmenuBuilder::new(app, "Tools").text("create-usb", "Create a Fire USB…")
    }
    .build()?;
    let menu = MenuBuilder::new(app).item(&menu).build()?;
    app.set_menu(menu)?;
    let shell = Arc::clone(shell);
    app.on_menu_event(move |app, event| {
        let id = event.id().as_ref();
        let mut command = match (live, id) {
            (true, "live-restart") => {
                let (shell, app) = (Arc::clone(&shell), app.clone());
                std::thread::spawn(move || shell.quit(&app, true));
                return;
            }
            (true, "live-network" | "live-storage") => {
                let storage = id == "live-storage";
                let app = app.clone();
                std::thread::spawn(move || live::network_menu(&app, storage));
                return;
            }
            (true, "live-updates") => {
                let mut control = std::process::Command::new("/usr/lib/ever-fire-live/updates.py");
                control.arg("configure");
                control
            }
            (true, "live-power") => {
                let mut control = std::process::Command::new("/usr/lib/ever-fire-live/controls");
                control.arg("power");
                control
            }
            (false, "create-usb") => std::process::Command::new(&creator),
            _ => return,
        };
        std::thread::spawn(move || {
            if let Err(error) = command.status() {
                let _ = writeln!(
                    std::io::stderr(),
                    "Could not open the selected tool: {error}"
                );
            }
        });
    });
    Ok(())
}

/// The tray icon, its tooltip and its menu (D-F16-10), drawn again at every change of state.
fn build_tray(app: &tauri::AppHandle, shell: &Arc<Shell>) -> tauri::Result<()> {
    if !shell.has_tray {
        return Ok(());
    }
    let model = shell_core::tray::model(
        &shell_core::state::ShellState::ServerNotAnswering { tries: 0 },
        None,
        false,
        false,
    );
    let menu = app::build_menu(app, &model.menu)?;
    let pressed = Arc::clone(shell);
    let clicked = Arc::clone(shell);
    tauri::tray::TrayIconBuilder::with_id("tray")
        .icon(app::tray_image(model.form))
        .tooltip(&model.tooltip)
        .menu(&menu)
        .show_menu_on_left_click(cfg!(target_os = "macos"))
        .on_menu_event(move |app, event| {
            let (shell, app, id) = (
                Arc::clone(&pressed),
                app.clone(),
                event.id().as_ref().to_owned(),
            );
            std::thread::spawn(move || shell.menu(&app, &id));
        })
        .on_tray_icon_event(move |tray, event| {
            let shell = Arc::clone(&clicked);
            let (tray, event) = (tray.clone(), event.clone());
            std::thread::spawn(move || shell.tray_event(&tray, &event));
        })
        .build(app)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn only_the_local_shells_root_and_index_are_push_targets() {
        for url in [
            crate::app::own_page(),
            "tauri://localhost",
            "tauri://localhost/",
            "tauri://localhost/index.html",
            "http://tauri.localhost",
            "http://tauri.localhost/",
            "http://tauri.localhost/index.html",
        ] {
            assert!(crate::app::is_own_page(url), "{url}");
        }
        for url in [
            "http://127.0.0.1:8080/",
            "tauri://localhost.example/",
            "tauri://user@localhost/",
            "tauri://localhost:9000/index.html",
            "tauri://localhost/other",
            "https://tauri.localhost/",
            "http://tauri.localhost/index.html?redirect=other",
        ] {
            assert!(!crate::app::is_own_page(url), "{url}");
        }
    }

    #[test]
    fn an_app_image_is_this_programs_own_only_when_the_program_is_inside_its_folder() {
        // A file that exists stands in for the `AppImage`, a real folder for where it is mounted.
        let image = std::env::current_exe().unwrap();
        let folder = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        let inside = folder.join("usr").join("bin").join("ever-fire-desktop");
        assert_eq!(
            own_app_image(&inside, Some(image.clone()), Some(folder.clone())),
            Some(image.clone())
        );
        // Another `AppImage`'s variables, inherited: this program is not inside its folder.
        let elsewhere = folder.parent().unwrap().join("ever-fire-desktop");
        assert_eq!(
            own_app_image(&elsewhere, Some(image.clone()), Some(folder.clone())),
            None
        );
        // Neither variable alone says anything, and a file that is not there is no `AppImage`.
        assert_eq!(own_app_image(&inside, None, Some(folder.clone())), None);
        assert_eq!(own_app_image(&inside, Some(image), None), None);
        let missing = folder.join("no-such.AppImage");
        assert_eq!(own_app_image(&inside, Some(missing), Some(folder)), None);
    }
}

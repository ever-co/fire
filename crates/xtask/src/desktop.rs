// SPDX-License-Identifier: Apache-2.0
//! The desktop bundles (spec F17, D-F17-32, D-F17-82): the folder a Windows installer or a Linux
//! `AppImage` is made from, staged for one target and held to the release's manifest.
//!
//! The pipeline builds the desktop program (spec F16) for the two Windows and the two Linux
//! targets and lists it in `release.json` beside `fire`. This stages what a bundle of one target
//! holds — every program read from `dist/` and refused unless it is the file `release.json`
//! lists, by size and SHA-256 — and says the name the bundles document knows the bundle by.
//! `makensis` then makes the installer from `packaging/windows/installer.nsi`, and `mksquashfs`
//! with the pinned runtime makes the `AppImage`: the same division as `nfpm-config` and `nfpm`.
//!
//! macOS has no bundle: its desktop program is built on a Mac (D-F16-20), not here.

use std::fs;
use std::path::{Path, PathBuf};

use fire_types::release::RELEASE_TARGETS;
use fire_types::{ArtifactKind, BundleFormat, ReleaseManifest};

use crate::bundles::{appimage_name, installer_name, read_release};
use crate::manifest::{artifact_name, measure};
use crate::package::repository;

/// The `AppImage`'s entry point, relative to the repository.
pub(crate) const APP_RUN: &str = "packaging/linux/AppRun";

/// The application's desktop entry, relative to the repository.
pub(crate) const DESKTOP_ENTRY: &str = "packaging/linux/co.ever.fire.desktop";

/// The desktop entry's file name: the application's identity (spec F16, D-F16-12).
const DESKTOP_ENTRY_NAME: &str = "co.ever.fire.desktop";

/// The desktop program's icons, relative to the repository.
const ICONS: &str = "apps/desktop/shell/icons";

/// The web view's loader, which the desktop program imports on the Windows targets (D-F17-82).
pub(crate) const LOADER: &str = "WebView2Loader.dll";

/// The systems the pipeline builds the desktop program for (spec F16, D-F16-20).
pub(crate) fn has_desktop(os: &str) -> bool {
    os != "macos"
}

/// What a staging wrote, and what the bundle made from it is called.
#[derive(Debug)]
pub(crate) struct Staged {
    /// The staged folder: the installer's files, or the `AppDir`.
    pub(crate) folder: PathBuf,
    /// `nsis` or `appimage`.
    pub(crate) format: BundleFormat,
    /// The bundle's file name, as the bundles document recognises it (D-F17-32).
    pub(crate) file: String,
    /// The release's version.
    pub(crate) version: String,
    /// The version as the four numbers a Windows program's resources take.
    pub(crate) file_version: String,
    /// `x86_64` or `aarch64`.
    pub(crate) arch: &'static str,
    /// Whether `release.json` is signed: an installer of an unsigned release asks first.
    pub(crate) signed: bool,
}

/// Stages the desktop bundle of `target` into `out`, which must be empty or not there.
pub(crate) fn stage(
    release_path: &Path,
    dist: &Path,
    target: &str,
    loader: Option<&Path>,
    out: &Path,
) -> Result<Staged, String> {
    stage_from(&repository(), release_path, dist, target, loader, out)
}

fn stage_from(
    repo: &Path,
    release_path: &Path,
    dist: &Path,
    target: &str,
    loader: Option<&Path>,
    out: &Path,
) -> Result<Staged, String> {
    let Some((_, os, arch)) = RELEASE_TARGETS
        .iter()
        .find(|(name, os, _)| *name == target && has_desktop(os))
    else {
        return Err(format!(
            "`{target}` has no desktop bundle: the pipeline builds the desktop program for the \
             Windows and the Linux targets (macOS waits for a Mac)"
        ));
    };
    let release = read_release(release_path)?;
    if out.is_dir()
        && fs::read_dir(out)
            .map_err(|e| format!("cannot read {}: {e}", out.display()))?
            .next()
            .is_some()
    {
        return Err(format!(
            "{} is not empty: a bundle is staged into a folder of its own",
            out.display()
        ));
    }
    make_dir(out)?;

    let from = Source {
        repo,
        release: &release,
        release_path,
        dist,
        target,
        os,
    };
    let (format, file) = if *os == "windows" {
        stage_windows(&from, loader, out)?;
        (BundleFormat::Nsis, installer_name(&release.version, arch))
    } else {
        stage_app_dir(&from, out)?;
        (
            BundleFormat::Appimage,
            appimage_name(&release.version, arch),
        )
    };

    Ok(Staged {
        folder: out.to_path_buf(),
        format,
        file,
        file_version: file_version(&release),
        version: release.version,
        arch,
        signed: release.signed,
    })
}

/// Where a staging takes its files from: the repository, and `dist/` as `release.json` lists it.
struct Source<'a> {
    repo: &'a Path,
    release: &'a ReleaseManifest,
    release_path: &'a Path,
    dist: &'a Path,
    target: &'a str,
    os: &'a str,
}

impl Source<'_> {
    /// A program as `dist/` holds it, and only if it is the file the release lists.
    fn program(&self, kind: ArtifactKind) -> Result<Vec<u8>, String> {
        let name = artifact_name(kind, self.target, self.os);
        let listed = self
            .release
            .artifacts
            .iter()
            .find(|a| a.kind == kind && a.target == self.target)
            .ok_or_else(|| {
                format!(
                    "{} lists no {} program for {}",
                    self.release_path.display(),
                    kind.as_str(),
                    self.target
                )
            })?;
        let path = self.dist.join(&name);
        let (bytes, sha256) = measure(&path)?;
        if bytes != listed.bytes || sha256 != listed.sha256 {
            return Err(format!(
                "{name} is not the file {} lists (its size or SHA-256 differs)",
                self.release_path.display()
            ));
        }
        read(&path)
    }

    /// A file of the repository, by its path in it.
    fn tracked(&self, path: &str) -> Result<Vec<u8>, String> {
        read(&self.repo.join(path))
    }

    /// One of the desktop program's icons.
    fn icon(&self, name: &str) -> Result<Vec<u8>, String> {
        read(&self.repo.join(ICONS).join(name))
    }
}

/// The files the Windows installer places, flat, under the names it places them by.
fn stage_windows(from: &Source<'_>, loader: Option<&Path>, out: &Path) -> Result<(), String> {
    let loader = loader.ok_or_else(|| {
        format!(
            "--loader is required for {}: the {LOADER} the desktop program was linked against",
            from.target
        )
    })?;
    let loader_bytes = read(loader)?;
    let machine = pe_machine(&loader_bytes)
        .ok_or_else(|| format!("{} is not a Windows library", loader.display()))?;
    // AMD64 and ARM64, as the PE header names them: a loader of the other processor would be
    // placed beside a program that cannot load it.
    let wanted = if from.target.starts_with("aarch64") {
        0xAA64
    } else {
        0x8664
    };
    if machine != wanted {
        return Err(format!(
            "{} is a library for another processor than {}",
            loader.display(),
            from.target
        ));
    }
    // The payload beside the document, as `install.ps1` places it: `fire install` refuses a
    // payload that is not the document's canonical form, so one left by another release must
    // not stay.
    let payload = fire_update::release::payload(from.release).map_err(|e| e.to_string())?;
    for (name, bytes) in [
        (
            "ever-fire-desktop.exe",
            from.program(ArtifactKind::Desktop)?,
        ),
        (LOADER, loader_bytes),
        ("fire.exe", from.program(ArtifactKind::Cli)?),
        ("fire-helper.exe", from.program(ArtifactKind::Helper)?),
        // What the per-user service starts (D-F17-34): `fire install` refuses without it.
        ("fire-launch.exe", from.program(ArtifactKind::Launcher)?),
        ("release.json", read(from.release_path)?),
        ("release.payload.json", payload),
        ("ever-fire.ico", from.icon("icon.ico")?),
        ("LICENSE.txt", from.tracked("LICENSE")?),
        ("NOTICE.txt", from.tracked("NOTICE")?),
        (crate::notices::FILE, from.tracked(crate::notices::FILE)?),
    ] {
        place(&out.join(name), &bytes, false)?;
    }
    Ok(())
}

/// The `AppDir`: what the `AppImage`'s image holds.
fn stage_app_dir(from: &Source<'_>, out: &Path) -> Result<(), String> {
    let entry = from.tracked(DESKTOP_ENTRY)?;
    let icon = from.icon("icon.png")?;
    place(&out.join("AppRun"), &from.tracked(APP_RUN)?, true)?;
    // The entry and the icon at the top are what the format asks for; the copies under
    // `usr/share` are where a desktop looks once the file is integrated.
    place(&out.join(DESKTOP_ENTRY_NAME), &entry, false)?;
    place(&out.join("ever-fire.png"), &icon, false)?;
    place(&out.join(".DirIcon"), &icon, false)?;
    let bin = out.join("usr").join("bin");
    // `fire` beside the desktop program, where the shell looks for it (spec F16, D-F16-3).
    for (name, kind) in [
        ("ever-fire-desktop", ArtifactKind::Desktop),
        ("fire", ArtifactKind::Cli),
        ("fire-helper", ArtifactKind::Helper),
    ] {
        place(&bin.join(name), &from.program(kind)?, true)?;
    }
    let share = out.join("usr").join("share");
    place(
        &share.join("ever-fire").join("release.json"),
        &read(from.release_path)?,
        false,
    )?;
    place(
        &share.join("applications").join(DESKTOP_ENTRY_NAME),
        &entry,
        false,
    )?;
    for (size, source) in [
        ("32x32", "32x32.png"),
        ("128x128", "128x128.png"),
        ("512x512", "icon.png"),
    ] {
        let folder = share.join("icons").join("hicolor").join(size).join("apps");
        place(&folder.join("ever-fire.png"), &from.icon(source)?, false)?;
    }
    for name in crate::package::LEGAL {
        place(
            &share.join("doc").join("ever-fire").join(name),
            &from.tracked(name)?,
            false,
        )?;
    }
    Ok(())
}

/// The processor a Windows program or library is for, as its PE header names it; `None` for a
/// file that is not one.
fn pe_machine(bytes: &[u8]) -> Option<u16> {
    if !bytes.starts_with(b"MZ") {
        return None;
    }
    let offset = u32::from_le_bytes(bytes.get(0x3c..0x40)?.try_into().ok()?);
    let offset = usize::try_from(offset).ok()?;
    let header = bytes.get(offset..offset.checked_add(6)?)?;
    if !header.starts_with(b"PE\0\0") {
        return None;
    }
    Some(u16::from_le_bytes([header[4], header[5]]))
}

/// The version as four numbers: `major.minor.patch.0`, whatever follows the patch. Each is at
/// most 65535, the largest a Windows file version holds.
fn file_version(release: &ReleaseManifest) -> String {
    let core = release.version.split(['-', '+']).next().unwrap_or_default();
    let mut numbers = core
        .split('.')
        .map(|part| part.parse::<u64>().map_or(0, |number| number.min(65_535)))
        .collect::<Vec<_>>();
    numbers.resize(3, 0);
    format!("{}.{}.{}.0", numbers[0], numbers[1], numbers[2])
}

fn read(path: &Path) -> Result<Vec<u8>, String> {
    fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

fn make_dir(path: &Path) -> Result<(), String> {
    fs::create_dir_all(path).map_err(|e| format!("cannot make {}: {e}", path.display()))
}

/// Writes one staged file: a program is `0755`, anything else `0644`.
fn place(path: &Path, bytes: &[u8], program: bool) -> Result<(), String> {
    if let Some(folder) = path.parent() {
        make_dir(folder)?;
    }
    fs::write(path, bytes).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    set_mode(path, if program { 0o755 } else { 0o644 })
}

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt as _;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("cannot set the mode of {}: {e}", path.display()))
}

/// Windows keeps no such mode: the bundles are made on Linux, where the mode is set.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn set_mode(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::{Options, build};
    use fire_types::{Channel, Timestamp};

    /// A `dist/` with the programs of `target` and a `release.json` that lists them.
    fn dist_for(target: &str, os: &str, kinds: &[ArtifactKind]) -> tempfile::TempDir {
        let dist = tempfile::tempdir().unwrap();
        for kind in kinds {
            fs::write(
                dist.path().join(artifact_name(*kind, target, os)),
                format!("{} of {target}", kind.as_str()),
            )
            .unwrap();
        }
        let manifest = build(
            dist.path(),
            &Options {
                version: "0.7.0-edge.12".to_owned(),
                channel: Channel::Edge,
                sequence: 12,
                commit: "0".repeat(40),
                built_at: Timestamp::now(),
                require_all: false,
                require_desktop: false,
                layout_version: None,
            },
        )
        .unwrap();
        fs::write(
            dist.path().join("release.json"),
            serde_json::to_vec_pretty(&manifest).unwrap(),
        )
        .unwrap();
        dist
    }

    const ALL: [ArtifactKind; 4] = [
        ArtifactKind::Cli,
        ArtifactKind::Helper,
        ArtifactKind::Launcher,
        ArtifactKind::Desktop,
    ];

    /// A stand-in library: the two headers a Windows library begins with, for one processor.
    fn library(machine: u16) -> Vec<u8> {
        let mut bytes = vec![0_u8; 0x40];
        bytes[..2].copy_from_slice(b"MZ");
        bytes[0x3c..0x40].copy_from_slice(&0x40_u32.to_le_bytes());
        bytes.extend_from_slice(b"PE\0\0");
        bytes.extend_from_slice(&machine.to_le_bytes());
        bytes
    }

    const AMD64: u16 = 0x8664;
    const ARM64: u16 = 0xAA64;

    fn names(folder: &Path) -> Vec<String> {
        fn walk(folder: &Path, base: &Path, found: &mut Vec<String>) {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    walk(&path, base, found);
                } else {
                    found.push(
                        path.strip_prefix(base)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        let mut found = Vec::new();
        walk(folder, folder, &mut found);
        found.sort();
        found
    }

    #[test]
    fn a_windows_installer_is_staged_with_the_programs_the_loader_and_the_manifest() {
        let target = "aarch64-pc-windows-gnullvm";
        let dist = dist_for(target, "windows", &ALL);
        let work = tempfile::tempdir().unwrap();
        let loader = work.path().join("loader.dll");
        fs::write(&loader, library(ARM64)).unwrap();
        let out = work.path().join("stage");
        let staged = stage(
            &dist.path().join("release.json"),
            dist.path(),
            target,
            Some(&loader),
            &out,
        )
        .unwrap();
        assert_eq!(staged.format, BundleFormat::Nsis);
        assert_eq!(staged.file, "Ever-Fire-0.7.0-edge.12-aarch64-setup.exe");
        assert_eq!(staged.file_version, "0.7.0.0");
        assert_eq!((staged.arch, staged.signed), ("aarch64", false));
        assert_eq!(
            names(&out),
            [
                "LICENSE.txt",
                "NOTICE.txt",
                "THIRD-PARTY-NOTICES.txt",
                "WebView2Loader.dll",
                "ever-fire-desktop.exe",
                "ever-fire.ico",
                "fire-helper.exe",
                "fire-launch.exe",
                "fire.exe",
                "release.json",
                "release.payload.json",
            ]
        );
        assert_eq!(
            fs::read(out.join("ever-fire-desktop.exe")).unwrap(),
            format!("desktop of {target}").into_bytes()
        );
        assert_eq!(
            fs::read(out.join("release.json")).unwrap(),
            fs::read(dist.path().join("release.json")).unwrap()
        );
        // The payload is the document's canonical form, the one `fire install` accepts beside it.
        let release: ReleaseManifest =
            serde_json::from_slice(&fs::read(out.join("release.json")).unwrap()).unwrap();
        assert_eq!(
            fs::read(out.join("release.payload.json")).unwrap(),
            fire_update::release::payload(&release).unwrap()
        );
        // The bundles document knows the file by this name.
        let bundles = tempfile::tempdir().unwrap();
        fs::write(bundles.path().join(&staged.file), b"installer").unwrap();
        let found = crate::bundles::find(&[bundles.path()], &staged.version).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].kind, fire_types::BundleKind::Bundle);
        assert_eq!(found[0].target, target);
    }

    #[test]
    fn an_appimage_is_staged_as_an_appdir_with_fire_beside_the_desktop_program() {
        let target = "x86_64-unknown-linux-gnu";
        let dist = dist_for(
            target,
            "linux",
            &[
                ArtifactKind::Cli,
                ArtifactKind::Helper,
                ArtifactKind::Desktop,
            ],
        );
        let work = tempfile::tempdir().unwrap();
        let out = work.path().join("AppDir");
        let staged = stage(
            &dist.path().join("release.json"),
            dist.path(),
            target,
            None,
            &out,
        )
        .unwrap();
        assert_eq!(staged.format, BundleFormat::Appimage);
        assert_eq!(staged.file, "Ever-Fire-0.7.0-edge.12-x86_64.AppImage");
        assert_eq!(
            names(&out),
            [
                ".DirIcon",
                "AppRun",
                "co.ever.fire.desktop",
                "ever-fire.png",
                "usr/bin/ever-fire-desktop",
                "usr/bin/fire",
                "usr/bin/fire-helper",
                "usr/share/applications/co.ever.fire.desktop",
                "usr/share/doc/ever-fire/LICENSE",
                "usr/share/doc/ever-fire/NOTICE",
                "usr/share/doc/ever-fire/THIRD-PARTY-NOTICES.txt",
                "usr/share/ever-fire/release.json",
                "usr/share/icons/hicolor/128x128/apps/ever-fire.png",
                "usr/share/icons/hicolor/32x32/apps/ever-fire.png",
                "usr/share/icons/hicolor/512x512/apps/ever-fire.png",
            ]
        );
        // The entry point hands `fire <arguments>` to the `fire` inside (D-F17-55), and the
        // desktop entry names the program and the icon the folder holds.
        let run = fs::read_to_string(out.join("AppRun")).unwrap();
        assert!(run.starts_with("#!/bin/sh\n"), "{run}");
        assert!(run.contains(r#"exec "$here/usr/bin/fire" "$@""#), "{run}");
        assert!(
            run.contains(r#"exec "$here/usr/bin/ever-fire-desktop" "$@""#),
            "{run}"
        );
        let entry = fs::read_to_string(out.join("co.ever.fire.desktop")).unwrap();
        assert!(entry.contains("\nExec=ever-fire-desktop\n"), "{entry}");
        assert!(entry.contains("\nIcon=ever-fire\n"), "{entry}");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode =
                |name: &str| fs::metadata(out.join(name)).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode("AppRun"), 0o755);
            assert_eq!(mode("usr/bin/fire"), 0o755);
            assert_eq!(mode("usr/share/ever-fire/release.json"), 0o644);
        }
    }

    #[test]
    fn a_program_the_release_does_not_list_is_refused() {
        let target = "x86_64-unknown-linux-gnu";
        let all = [
            ArtifactKind::Cli,
            ArtifactKind::Helper,
            ArtifactKind::Desktop,
        ];
        let work = tempfile::tempdir().unwrap();

        // Changed after the manifest was written.
        let dist = dist_for(target, "linux", &all);
        fs::write(dist.path().join(format!("fire-desktop-{target}")), b"other").unwrap();
        let error = stage(
            &dist.path().join("release.json"),
            dist.path(),
            target,
            None,
            &work.path().join("changed"),
        )
        .unwrap_err();
        assert!(error.contains("is not the file"), "{error}");

        // Never built.
        let dist = dist_for(target, "linux", &[ArtifactKind::Cli, ArtifactKind::Helper]);
        let error = stage(
            &dist.path().join("release.json"),
            dist.path(),
            target,
            None,
            &work.path().join("missing"),
        )
        .unwrap_err();
        assert!(error.contains("lists no desktop program"), "{error}");
    }

    #[test]
    fn a_target_without_a_bundle_a_missing_loader_and_a_full_folder_are_refused() {
        let work = tempfile::tempdir().unwrap();
        let mac = "aarch64-apple-darwin";
        let dist = dist_for(mac, "macos", &[ArtifactKind::Cli, ArtifactKind::Helper]);
        let release = dist.path().join("release.json");
        let error = stage(&release, dist.path(), mac, None, &work.path().join("mac")).unwrap_err();
        assert!(error.contains("has no desktop bundle"), "{error}");
        let error = stage(
            &release,
            dist.path(),
            "riscv64",
            None,
            &work.path().join("x"),
        )
        .unwrap_err();
        assert!(error.contains("has no desktop bundle"), "{error}");

        let windows = "x86_64-pc-windows-gnullvm";
        let dist = dist_for(windows, "windows", &ALL);
        let release = dist.path().join("release.json");
        let error = stage(
            &release,
            dist.path(),
            windows,
            None,
            &work.path().join("no-loader"),
        )
        .unwrap_err();
        assert!(error.contains("--loader is required"), "{error}");
        let not_a_library = work.path().join("text.dll");
        fs::write(&not_a_library, b"text").unwrap();
        let error = stage(
            &release,
            dist.path(),
            windows,
            Some(&not_a_library),
            &work.path().join("bad-loader"),
        )
        .unwrap_err();
        assert!(error.contains("is not a Windows library"), "{error}");
        // A library with nothing after its first two bytes is not one either.
        fs::write(&not_a_library, b"MZ").unwrap();
        let error = stage(
            &release,
            dist.path(),
            windows,
            Some(&not_a_library),
            &work.path().join("short-loader"),
        )
        .unwrap_err();
        assert!(error.contains("is not a Windows library"), "{error}");
        // The other processor's loader is refused: the program could not load it.
        let other = work.path().join("arm64.dll");
        fs::write(&other, library(ARM64)).unwrap();
        let error = stage(
            &release,
            dist.path(),
            windows,
            Some(&other),
            &work.path().join("other-loader"),
        )
        .unwrap_err();
        assert!(error.contains("another processor"), "{error}");

        let full = work.path().join("full");
        fs::create_dir_all(&full).unwrap();
        fs::write(full.join("left.txt"), b"x").unwrap();
        fs::write(&not_a_library, library(AMD64)).unwrap();
        let error = stage(&release, dist.path(), windows, Some(&not_a_library), &full).unwrap_err();
        assert!(error.contains("is not empty"), "{error}");
    }

    #[test]
    fn the_file_version_is_four_numbers_whatever_follows_the_patch() {
        let mut release: ReleaseManifest = serde_json::from_value(serde_json::json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.3.0", "channel": "stable",
            "sequence": 1, "commit": "0".repeat(40), "built_at": "2026-11-13T10:00:00.000Z",
            "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [], "signatures": []
        }))
        .unwrap();
        assert_eq!(file_version(&release), "0.3.0.0");
        release.version = "1.12.4-edge.70000".to_owned();
        assert_eq!(file_version(&release), "1.12.4.0");
        release.version = "2.0".to_owned();
        assert_eq!(file_version(&release), "2.0.0.0");
        release.version = "70000.1.2".to_owned();
        assert_eq!(file_version(&release), "65535.1.2.0");
    }

    #[test]
    fn the_checked_in_entry_point_and_installer_script_are_the_ones_staged_and_named() {
        let repo = repository();
        assert!(repo.join(APP_RUN).is_file());
        assert!(repo.join(DESKTOP_ENTRY).is_file());
        // The installer's script places exactly the files a Windows staging writes.
        let script = fs::read_to_string(repo.join("packaging/windows/installer.nsi")).unwrap();
        for name in [
            "${DESKTOP}",
            LOADER,
            "fire.exe",
            "fire-helper.exe",
            "fire-launch.exe",
            "release.json",
            "release.payload.json",
            "ever-fire.ico",
            "LICENSE.txt",
            "NOTICE.txt",
            crate::notices::FILE,
        ] {
            assert!(
                script.contains(&format!("!insertmacro Place \"{name}\"")),
                "installer.nsi places no {name}"
            );
            assert!(
                script.contains(&format!("Delete \"$INSTDIR\\{name}\"")),
                "installer.nsi's uninstaller leaves {name}"
            );
        }
        // The record is the script installer's: what `install.ps1` places, and no more.
        let recorded = script
            .lines()
            .filter_map(|line| line.trim().strip_prefix("FileWriteUTF16LE "))
            .filter_map(|rest| rest.split("$INSTDIR\\").nth(1))
            .filter_map(|rest| rest.split('$').next())
            .collect::<Vec<_>>();
        assert_eq!(
            recorded,
            [
                "fire.exe",
                "fire-helper.exe",
                "fire-launch.exe",
                "release.json",
                "release.payload.json",
                "install.json",
            ]
        );
        assert!(script.contains("!define DESKTOP \"ever-fire-desktop.exe\""));
        assert!(script.contains("RequestExecutionLevel user"));
    }
}

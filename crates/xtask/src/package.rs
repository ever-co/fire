// SPDX-License-Identifier: Apache-2.0
//! One package per target (spec F17, D-F17-12): an archive holding `fire`, `fire-helper`, the
//! installer, on Linux the polkit action, the release's manifest and the licence, in one folder.
//!
//! The same binaries give the same bytes: the entries are in a fixed order, their times are the
//! one given (the commit's), and owner and group are 0. `.tar.gz` for Linux and macOS; `.zip`
//! for Windows, written here over the deflate the workspace already has, so no archive writer
//! enters Fire itself (`xtask` is never shipped).

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use fire_types::ArtifactKind;
use fire_types::release::RELEASE_TARGETS;

use crate::manifest::artifact_name;

/// The repository's files every package carries beside the programs.
pub(crate) const LEGAL: &[&str] = &["LICENSE", "NOTICE", crate::notices::FILE];

/// Where the helper is placed on Linux (spec F17, D-F17-13): what the polkit action names.
pub(crate) const LINUX_HELPER: &str = "/usr/libexec/ever-fire/fire-helper";

/// The polkit action's template, relative to the repository (D-F17-15).
pub(crate) const POLICY_TEMPLATE: &str = "packaging/linux/co.ever.fire.helper.policy.in";

/// The polkit action's file name in a package and on the system.
pub(crate) const POLICY: &str = "co.ever.fire.helper.policy";

/// What a package is made from.
pub(crate) struct Inputs {
    /// The folder of built binaries and `release.json`.
    pub(crate) dist: PathBuf,
    /// The repository: `packaging/`, `LICENSE`, `NOTICE` and the third-party notices.
    pub(crate) repo: PathBuf,
    /// The release's version.
    pub(crate) version: String,
    /// Every entry's time, in seconds since 1970.
    pub(crate) mtime: u64,
}

/// One file of a package: its name inside the package's folder, its mode, its bytes.
struct Entry {
    name: String,
    mode: u32,
    bytes: Vec<u8>,
}

/// The repository this tool was built in: two folders up from `crates/xtask`, written without a
/// `..` part — a tool that reads a path literally (`nfpm` refuses one with `..` in it: "stat static
/// prefix … invalid argument") is given the plain path.
pub(crate) fn repository() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .parent()
        .and_then(Path::parent)
        .map_or_else(|| manifest.join("..").join(".."), Path::to_path_buf)
}

/// The polkit action, filled with the helper's place (D-F17-15).
pub(crate) fn policy(repo: &Path) -> Result<String, String> {
    let template = read_text(&repo.join(POLICY_TEMPLATE))?;
    if !template.contains("@HELPER@") {
        return Err(format!("{POLICY_TEMPLATE} names no `@HELPER@`"));
    }
    Ok(template.replace("@HELPER@", LINUX_HELPER))
}

/// Writes the package of `target` into `out` and answers its path.
pub(crate) fn package(inputs: &Inputs, target: &str, out: &Path) -> Result<PathBuf, String> {
    let Some((_, os, _)) = RELEASE_TARGETS.iter().find(|(name, _, _)| *name == target) else {
        return Err(format!("`{target}` is not one of the six targets"));
    };
    let windows = *os == "windows";
    let exe = if windows { ".exe" } else { "" };
    let read = |kind: ArtifactKind| -> Result<Vec<u8>, String> {
        let path = inputs.dist.join(artifact_name(kind, target, os));
        fs::read(&path).map_err(|error| format!("cannot read {}: {error}", path.display()))
    };

    let mut entries = vec![
        Entry {
            name: format!("fire{exe}"),
            mode: 0o755,
            bytes: read(ArtifactKind::Cli)?,
        },
        Entry {
            name: format!("fire-helper{exe}"),
            mode: 0o755,
            bytes: read(ArtifactKind::Helper)?,
        },
    ];
    // On Windows the launcher the per-user service starts sits beside `fire.exe` (spec F17,
    // D-F17-34), when the build made one.
    if windows && let Ok(bytes) = read(ArtifactKind::Launcher) {
        entries.push(Entry {
            name: "fire-launch.exe".to_owned(),
            mode: 0o755,
            bytes,
        });
    }
    let fill = |text: String| {
        text.replace("@TARGET@", target)
            .replace("@VERSION@", &inputs.version)
            .into_bytes()
    };
    if windows {
        entries.push(Entry {
            name: "install.ps1".to_owned(),
            mode: 0o644,
            bytes: fill(read_text(&inputs.repo.join("packaging/install.ps1"))?),
        });
    } else {
        entries.push(Entry {
            name: "install.sh".to_owned(),
            mode: 0o755,
            bytes: fill(read_text(&inputs.repo.join("packaging/install.sh"))?),
        });
    }
    if *os == "linux" {
        entries.push(Entry {
            name: POLICY.to_owned(),
            mode: 0o644,
            bytes: policy(&inputs.repo)?.into_bytes(),
        });
    }
    let manifest = inputs.dist.join("release.json");
    entries.push(Entry {
        name: "release.json".to_owned(),
        mode: 0o644,
        bytes: fs::read(&manifest)
            .map_err(|error| format!("cannot read {}: {error}", manifest.display()))?,
    });
    // The licence, the notice and the third-party notices travel with the programs (spec F20,
    // D-F20-17; AR-F17-F20-1).
    for name in LEGAL {
        entries.push(Entry {
            name: (*name).to_owned(),
            mode: 0o644,
            bytes: fs::read(inputs.repo.join(name))
                .map_err(|error| format!("cannot read {name}: {error}"))?,
        });
    }
    entries.sort_by(|a, b| a.name.cmp(&b.name));

    let folder = format!("ever-fire-{}-{target}", inputs.version);
    fs::create_dir_all(out).map_err(|error| format!("cannot make {}: {error}", out.display()))?;
    let (path, bytes) = if windows {
        (
            out.join(format!("{folder}.zip")),
            zip(&folder, &entries, inputs.mtime)?,
        )
    } else {
        (
            out.join(format!("{folder}.tar.gz")),
            tar_gz(&folder, &entries, inputs.mtime)?,
        )
    };
    fs::write(&path, bytes).map_err(|error| format!("cannot write {}: {error}", path.display()))?;
    Ok(path)
}

fn read_text(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// A gzip-compressed tarball: the folder, then each entry in it.
fn tar_gz(folder: &str, entries: &[Entry], mtime: u64) -> Result<Vec<u8>, String> {
    let failed = |error: std::io::Error| format!("cannot write the tarball: {error}");
    let gz = flate2::GzBuilder::new()
        .mtime(u32::try_from(mtime).unwrap_or(u32::MAX))
        .write(Vec::new(), flate2::Compression::best());
    let mut builder = tar::Builder::new(gz);
    let mut header = file_header(0o755, mtime, 0);
    header.set_entry_type(tar::EntryType::Directory);
    builder
        .append_data(&mut header, format!("{folder}/"), std::io::empty())
        .map_err(failed)?;
    for entry in entries {
        let mut header = file_header(entry.mode, mtime, entry.bytes.len() as u64);
        builder
            .append_data(
                &mut header,
                format!("{folder}/{}", entry.name),
                entry.bytes.as_slice(),
            )
            .map_err(failed)?;
    }
    builder
        .into_inner()
        .and_then(flate2::write::GzEncoder::finish)
        .map_err(failed)
}

/// A tar header of a file owned by 0:0.
fn file_header(mode: u32, mtime: u64, size: u64) -> tar::Header {
    let mut header = tar::Header::new_gnu();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_mode(mode);
    header.set_mtime(mtime);
    header.set_uid(0);
    header.set_gid(0);
    header.set_size(size);
    header
}

/// A zip archive: each entry deflated, with its Unix mode in the external attributes so that
/// an unpacker on Linux or macOS keeps the programs runnable.
fn zip(folder: &str, entries: &[Entry], mtime: u64) -> Result<Vec<u8>, String> {
    let (time, date) = dos_time(mtime);
    let mut out: Vec<u8> = Vec::new();
    let mut central: Vec<u8> = Vec::new();
    let mut count: u16 = 0;
    for entry in entries {
        let name = format!("{folder}/{}", entry.name);
        let crc = crc32fast::hash(&entry.bytes);
        let mut deflate =
            flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
        deflate
            .write_all(&entry.bytes)
            .map_err(|error| error.to_string())?;
        let packed = deflate.finish().map_err(|error| error.to_string())?;
        let too_large = || format!("{name} is too large for a zip without its 64-bit form");
        let packed_len = u32::try_from(packed.len()).map_err(|_| too_large())?;
        let plain_len = u32::try_from(entry.bytes.len()).map_err(|_| too_large())?;
        let name_len = u16::try_from(name.len()).map_err(|_| too_large())?;
        let offset = u32::try_from(out.len()).map_err(|_| too_large())?;

        // The local header, then the data.
        put32(&mut out, 0x0403_4b50);
        put16(&mut out, 20); // version needed: deflate
        put16(&mut out, 0x0800); // the name is UTF-8
        put16(&mut out, 8); // deflate
        put16(&mut out, time);
        put16(&mut out, date);
        put32(&mut out, crc);
        put32(&mut out, packed_len);
        put32(&mut out, plain_len);
        put16(&mut out, name_len);
        put16(&mut out, 0);
        out.extend_from_slice(name.as_bytes());
        out.extend_from_slice(&packed);

        // Its entry of the central directory.
        put32(&mut central, 0x0201_4b50);
        put16(&mut central, 0x0314); // made on Unix (3), zip 2.0: the mode below is read
        put16(&mut central, 20);
        put16(&mut central, 0x0800);
        put16(&mut central, 8);
        put16(&mut central, time);
        put16(&mut central, date);
        put32(&mut central, crc);
        put32(&mut central, packed_len);
        put32(&mut central, plain_len);
        put16(&mut central, name_len);
        put16(&mut central, 0); // extra
        put16(&mut central, 0); // comment
        put16(&mut central, 0); // disk
        put16(&mut central, 0); // internal attributes
        put32(&mut central, (0o100_000 | entry.mode) << 16);
        put32(&mut central, offset);
        central.extend_from_slice(name.as_bytes());
        count += 1;
    }
    let directory_at = u32::try_from(out.len()).map_err(|_| "the zip is too large".to_owned())?;
    let directory_len =
        u32::try_from(central.len()).map_err(|_| "the zip is too large".to_owned())?;
    out.extend_from_slice(&central);
    put32(&mut out, 0x0605_4b50);
    put16(&mut out, 0);
    put16(&mut out, 0);
    put16(&mut out, count);
    put16(&mut out, count);
    put32(&mut out, directory_len);
    put32(&mut out, directory_at);
    put16(&mut out, 0);
    Ok(out)
}

fn put16(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_le_bytes());
}

fn put32(out: &mut Vec<u8>, value: u32) {
    out.extend_from_slice(&value.to_le_bytes());
}

/// A time in seconds since 1970 as the two 16-bit words of a zip entry (local time is not
/// known here, so the time is written as UTC). The format starts in 1980: an earlier time is
/// written as its first day.
fn dos_time(seconds: u64) -> (u16, u16) {
    const DAY: u64 = 86_400;
    let days = seconds / DAY;
    let rest = seconds % DAY;
    // Days since 1970-01-01 to a civil date (proleptic Gregorian).
    let z = i64::try_from(days).unwrap_or(i64::MAX / 2) + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    if year < 1980 {
        return (0, (1 << 5) | 1);
    }
    let year = u16::try_from((year - 1980).min(127)).unwrap_or(127);
    let month = u16::try_from(month).unwrap_or(1);
    let day = u16::try_from(day).unwrap_or(1);
    let hour = u16::try_from(rest / 3_600).unwrap_or(0);
    let minute = u16::try_from(rest % 3_600 / 60).unwrap_or(0);
    let second = u16::try_from(rest % 60).unwrap_or(0);
    (
        (hour << 11) | (minute << 5) | (second / 2),
        (year << 9) | (month << 5) | day,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;

    use crate::manifest::{Options, build};
    use fire_types::{Channel, Timestamp};

    /// 2026-11-13T10:00:00Z.
    const COMMIT_TIME: u64 = 1_794_564_000;

    #[test]
    fn the_repository_is_named_without_a_parent_step() {
        let repo = repository();
        assert!(
            !repo
                .components()
                .any(|part| matches!(part, std::path::Component::ParentDir)),
            "{}",
            repo.display()
        );
        for name in LEGAL {
            assert!(repo.join(name).is_file(), "{name} under {}", repo.display());
        }
        assert!(repo.join(POLICY_TEMPLATE).is_file());
    }

    fn dist() -> tempfile::TempDir {
        let dist = tempfile::tempdir().unwrap();
        for (target, os, _) in RELEASE_TARGETS {
            for kind in [ArtifactKind::Cli, ArtifactKind::Helper] {
                let name = artifact_name(kind, target, os);
                fs::write(dist.path().join(&name), format!("the bytes of {name}")).unwrap();
            }
        }
        let manifest = build(
            dist.path(),
            &Options {
                version: "0.1.0".to_owned(),
                channel: Channel::Edge,
                sequence: 1,
                commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
                built_at: Timestamp::now(),
                require_all: true,
                require_desktop: false,
                layout_version: None,
            },
        )
        .unwrap();
        fs::write(
            dist.path().join("release.json"),
            serde_json::to_string_pretty(&manifest).unwrap(),
        )
        .unwrap();
        dist
    }

    fn inputs(dist: &Path) -> Inputs {
        Inputs {
            dist: dist.to_owned(),
            repo: repository(),
            version: "0.1.0".to_owned(),
            mtime: COMMIT_TIME,
        }
    }

    /// Every file of a `.tar.gz`: name, mode, owner, bytes.
    fn untar(path: &Path) -> Vec<(String, u32, u64, Vec<u8>)> {
        let file = fs::File::open(path).unwrap();
        let mut archive = tar::Archive::new(flate2::read::GzDecoder::new(file));
        let mut found = Vec::new();
        for entry in archive.entries().unwrap() {
            let mut entry = entry.unwrap();
            let name = entry.path().unwrap().to_string_lossy().into_owned();
            let mode = entry.header().mode().unwrap();
            let owner = entry.header().uid().unwrap();
            assert_eq!(entry.header().mtime().unwrap(), COMMIT_TIME);
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).unwrap();
            found.push((name, mode, owner, bytes));
        }
        found
    }

    /// Every file of a `.zip`, read through its central directory: name, mode, bytes.
    fn unzip(bytes: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
        let u16_at = |at: usize| u16::from_le_bytes([bytes[at], bytes[at + 1]]);
        let u32_at = |at: usize| {
            u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
        };
        let end = bytes.len() - 22;
        assert_eq!(u32_at(end), 0x0605_4b50);
        let count = usize::from(u16_at(end + 10));
        let mut at = u32_at(end + 16) as usize;
        let mut found = Vec::new();
        for _ in 0..count {
            assert_eq!(u32_at(at), 0x0201_4b50);
            let crc = u32_at(at + 16);
            let packed = u32_at(at + 20) as usize;
            let name_len = usize::from(u16_at(at + 28));
            let mode = u32_at(at + 38) >> 16;
            let local = u32_at(at + 42) as usize;
            let name = String::from_utf8(bytes[at + 46..at + 46 + name_len].to_vec()).unwrap();
            let data_at = local + 30 + usize::from(u16_at(local + 26));
            let mut plain = Vec::new();
            flate2::read::DeflateDecoder::new(&bytes[data_at..data_at + packed])
                .read_to_end(&mut plain)
                .unwrap();
            assert_eq!(crc32fast::hash(&plain), crc);
            found.push((name, mode & 0o777, plain));
            at += 46 + name_len;
        }
        found
    }

    #[test]
    fn a_linux_package_holds_the_two_programs_the_installer_and_the_polkit_action() {
        let dist = dist();
        let out = tempfile::tempdir().unwrap();
        let target = "x86_64-unknown-linux-gnu";
        let path = package(&inputs(dist.path()), target, out.path()).unwrap();
        assert_eq!(
            path.file_name().unwrap(),
            "ever-fire-0.1.0-x86_64-unknown-linux-gnu.tar.gz"
        );
        let found = untar(&path);
        let names: Vec<&str> = found
            .iter()
            .map(|(name, ..)| name.trim_end_matches('/'))
            .collect();
        let folder = "ever-fire-0.1.0-x86_64-unknown-linux-gnu";
        assert_eq!(
            names,
            [
                folder.to_owned(),
                format!("{folder}/LICENSE"),
                format!("{folder}/NOTICE"),
                format!("{folder}/THIRD-PARTY-NOTICES.txt"),
                format!("{folder}/co.ever.fire.helper.policy"),
                format!("{folder}/fire"),
                format!("{folder}/fire-helper"),
                format!("{folder}/install.sh"),
                format!("{folder}/release.json"),
            ]
        );
        let get = |name: &str| {
            found
                .iter()
                .find(|(path, ..)| path == &format!("{folder}/{name}"))
                .unwrap()
        };
        assert_eq!(get("fire").1, 0o755);
        assert_eq!(get("fire-helper").1, 0o755);
        assert_eq!(get("install.sh").1, 0o755);
        assert_eq!(get("release.json").1, 0o644);
        assert!(found.iter().all(|(_, _, owner, _)| *owner == 0));
        assert_eq!(
            get("fire-helper").3,
            b"the bytes of fire-helper-x86_64-unknown-linux-gnu"
        );
        let installer = String::from_utf8(get("install.sh").3.clone()).unwrap();
        assert!(installer.contains("target=\"x86_64-unknown-linux-gnu\""));
        assert!(!installer.contains("@TARGET@"));
        let policy = String::from_utf8(get(POLICY).3.clone()).unwrap();
        assert!(policy.contains(LINUX_HELPER));

        // The same files give the same bytes (A-F17-9).
        let again = tempfile::tempdir().unwrap();
        let second = package(&inputs(dist.path()), target, again.path()).unwrap();
        assert_eq!(fs::read(&path).unwrap(), fs::read(&second).unwrap());
    }

    #[test]
    fn a_macos_package_has_no_polkit_action() {
        let dist = dist();
        let out = tempfile::tempdir().unwrap();
        let path = package(&inputs(dist.path()), "aarch64-apple-darwin", out.path()).unwrap();
        let names: Vec<String> = untar(&path).into_iter().map(|(name, ..)| name).collect();
        assert!(names.iter().any(|name| name.ends_with("/install.sh")));
        assert!(names.iter().any(|name| name.ends_with("/fire-helper")));
        assert!(!names.iter().any(|name| name.ends_with(".policy")));
    }

    #[test]
    fn a_windows_package_is_a_zip_with_the_powershell_installer() {
        let dist = dist();
        let out = tempfile::tempdir().unwrap();
        let target = "aarch64-pc-windows-gnullvm";
        let path = package(&inputs(dist.path()), target, out.path()).unwrap();
        assert_eq!(
            path.file_name().unwrap(),
            "ever-fire-0.1.0-aarch64-pc-windows-gnullvm.zip"
        );
        let bytes = fs::read(&path).unwrap();
        let found = unzip(&bytes);
        let folder = "ever-fire-0.1.0-aarch64-pc-windows-gnullvm";
        let names: Vec<&str> = found.iter().map(|(name, ..)| name.as_str()).collect();
        assert_eq!(
            names,
            [
                format!("{folder}/LICENSE"),
                format!("{folder}/NOTICE"),
                format!("{folder}/THIRD-PARTY-NOTICES.txt"),
                format!("{folder}/fire-helper.exe"),
                format!("{folder}/fire.exe"),
                format!("{folder}/install.ps1"),
                format!("{folder}/release.json"),
            ]
        );
        let helper = found
            .iter()
            .find(|(name, ..)| name.ends_with("/fire-helper.exe"))
            .unwrap();
        assert_eq!(helper.1, 0o755);
        assert_eq!(
            helper.2,
            b"the bytes of fire-helper-aarch64-pc-windows-gnullvm.exe"
        );
        let installer = found
            .iter()
            .find(|(name, ..)| name.ends_with("/install.ps1"))
            .unwrap();
        let text = String::from_utf8(installer.2.clone()).unwrap();
        assert!(
            text.contains("'aarch64-pc-windows-gnullvm'"),
            "the target is filled in"
        );

        let again = tempfile::tempdir().unwrap();
        let second = package(&inputs(dist.path()), target, again.path()).unwrap();
        assert_eq!(bytes, fs::read(&second).unwrap());
    }

    #[test]
    fn a_package_without_its_helper_or_its_manifest_is_refused() {
        let dist = dist();
        let out = tempfile::tempdir().unwrap();
        fs::remove_file(dist.path().join("fire-helper-x86_64-apple-darwin")).unwrap();
        let error = package(&inputs(dist.path()), "x86_64-apple-darwin", out.path())
            .err()
            .unwrap();
        assert!(error.contains("fire-helper-x86_64-apple-darwin"), "{error}");
        fs::remove_file(dist.path().join("release.json")).unwrap();
        assert!(package(&inputs(dist.path()), "x86_64-unknown-linux-gnu", out.path()).is_err());
        assert!(
            package(
                &inputs(dist.path()),
                "riscv64gc-unknown-linux-gnu",
                out.path()
            )
            .is_err()
        );
    }

    #[test]
    fn dos_times_are_the_civil_date() {
        // 2026-11-13 10:00:00.
        let (time, date) = dos_time(COMMIT_TIME);
        assert_eq!(time >> 11, 10);
        assert_eq!((time >> 5) & 0x3f, 0);
        assert_eq!(date >> 9, 2026 - 1980);
        assert_eq!((date >> 5) & 0xf, 11);
        assert_eq!(date & 0x1f, 13);
        // 2024-02-29 23:59:58, a leap day.
        let (time, date) = dos_time(1_709_251_198);
        assert_eq!((date >> 9, (date >> 5) & 0xf, date & 0x1f), (44, 2, 29));
        assert_eq!(
            (time >> 11, (time >> 5) & 0x3f, (time & 0x1f) * 2),
            (23, 59, 58)
        );
        // Before 1980: its first day.
        assert_eq!(dos_time(0), (0, (1 << 5) | 1));
    }

    /// The polkit action (D-F17-15, A-F17-11): well-formed, an administrator every time and
    /// nothing kept, and the place of D-F17-13.
    #[test]
    fn the_polkit_action_asks_an_administrator_every_time_for_the_helper_alone() {
        let text = policy(&repository()).unwrap();
        well_formed(&text);
        assert!(
            text.contains("<action id=\"co.ever.fire.helper\">"),
            "{text}"
        );
        for default in ["allow_any", "allow_inactive", "allow_active"] {
            assert!(
                text.contains(&format!("<{default}>auth_admin</{default}>")),
                "{default} is not auth_admin"
            );
        }
        assert!(!text.contains("_keep"), "nothing is kept between two calls");
        assert!(!text.contains(">yes<"), "no default lets anyone through");
        assert!(text.contains(&format!(
            "<annotate key=\"org.freedesktop.policykit.exec.path\">{LINUX_HELPER}</annotate>"
        )));
        assert_eq!(text.matches("<action ").count(), 1);
    }

    /// A small reading of XML: every element that opens is closed, in order; comments, the
    /// declaration and the document type are passed over.
    fn well_formed(text: &str) {
        let mut open: Vec<String> = Vec::new();
        let mut rest = text;
        while let Some(start) = rest.find('<') {
            rest = &rest[start..];
            if let Some(after) = rest.strip_prefix("<!--") {
                let end = after.find("-->").expect("an unclosed comment");
                rest = &after[end + 3..];
                continue;
            }
            let end = rest.find('>').expect("an unclosed tag");
            let tag = &rest[1..end];
            rest = &rest[end + 1..];
            if tag.starts_with('?') || tag.starts_with('!') {
                continue;
            }
            if let Some(name) = tag.strip_prefix('/') {
                assert_eq!(
                    open.pop().as_deref(),
                    Some(name.trim()),
                    "a mismatched close"
                );
            } else if !tag.ends_with('/') {
                let name = tag.split_whitespace().next().unwrap_or_default();
                open.push(name.to_owned());
            }
        }
        assert!(open.is_empty(), "unclosed: {open:?}");
    }
}

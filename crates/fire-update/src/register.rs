// SPDX-License-Identifier: Apache-2.0
//! `fire install`: a placed program made an install (spec F17, D-F17-31). Steps 1, 2, 4 and 6;
//! the command line creates the state root (step 3) and registers the service (step 5).
//!
//! Every step is safe to repeat: a second run with the same release writes the same manifest
//! and changes nothing.

use std::path::{Path, PathBuf};

use fire_state::{StateDir, StateLock};
use fire_types::{
    ArtifactKind, Channel, InstallManifest, InstallMethod, InstallScope, InstalledFile,
    InstalledHelper, InstalledService, ReleaseManifest, ReleaseTrust, Timestamp,
};

use crate::error::{Reason, Result, UpdateError};
use crate::install::{Family, MANIFEST, beside, writable};
use crate::release::{self, Trusting};

/// What `fire install` is asked.
#[derive(Debug, Clone, Copy)]
pub struct InstallRequest<'a> {
    /// `script` or `desktop`.
    pub method: InstallMethod,
    /// The `release.json` that was placed with the program.
    pub release: &'a Path,
    /// The program running.
    pub program: &'a Path,
    /// The target it was built for.
    pub target: &'a str,
    /// For one person or for the machine.
    pub scope: InstallScope,
    /// The keys, and `--unsigned`.
    pub trusting: Trusting<'a>,
    /// Where the helper sits on this system when the script placed it (D-F17-13).
    pub helper_place: Option<&'a Path>,
    /// The family of system the paths are for.
    pub family: Family,
}

/// What `fire install` made.
#[derive(Debug, Clone, PartialEq)]
pub struct Installed {
    /// The manifest as written.
    pub manifest: InstallManifest,
    /// Where it was written.
    pub path: PathBuf,
    /// Whether the floor rose.
    pub raised_floor: bool,
    /// Whether the manifest was already this one.
    pub unchanged: bool,
}

/// Steps 1 and 2: the program is the one the release lists for its target, the payload beside
/// the document (when there is one) is its canonical form, and the signature holds.
pub fn verify_placed(request: &InstallRequest<'_>) -> Result<(ReleaseManifest, ReleaseTrust)> {
    let bytes = std::fs::read(request.release).map_err(|error| {
        UpdateError::refused(
            Reason::ReleaseSchemaUnknown,
            format!("{} cannot be read: {error}", request.release.display()),
        )
    })?;
    let channel = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|value| serde_json::from_value::<Channel>(value["channel"].clone()).ok())
        .unwrap_or(Channel::Edge);
    let verified = release::read_release(&bytes, None, channel, request.trusting)?;
    let document = verified.document;
    let payload_path = request.release.with_file_name("release.payload.json");
    if let Ok(payload) = std::fs::read(&payload_path)
        && payload != release::payload(&document)?
    {
        return Err(UpdateError::refused(
            Reason::ReleasePointerMismatch,
            format!(
                "{} is not the canonical form of {}",
                payload_path.display(),
                request.release.display()
            ),
        ));
    }
    let listed = document
        .artifacts
        .iter()
        .find(|a| a.kind == ArtifactKind::Cli && a.target == request.target)
        .ok_or_else(|| {
            UpdateError::refused(
                Reason::NoReleaseForTarget,
                format!(
                    "release {} lists no `fire` for {}",
                    document.version, request.target
                ),
            )
        })?;
    let own = sha256_of(request.program)?;
    if own != listed.sha256 {
        return Err(UpdateError::refused(
            Reason::ProgramNotInRelease,
            format!(
                "this program is not the `fire` release {} lists for {}: its digest differs",
                document.version, request.target
            ),
        ));
    }
    Ok((document, verified.trust))
}

/// Steps 4 and 6: writes `install.json` and raises the floor when the release is verified. The
/// service is recorded when `service` is given.
pub fn write_manifest(
    request: &InstallRequest<'_>,
    release: &ReleaseManifest,
    trust: ReleaseTrust,
    service: Option<InstalledService>,
    dir: &StateDir,
    lock: &StateLock,
) -> Result<Installed> {
    let folder = request
        .program
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let mut files = Vec::new();
    for artifact in release
        .artifacts
        .iter()
        .filter(|a| a.target == request.target)
    {
        let name = placed_name(artifact.kind, request.program, request.family);
        let path = folder.join(&name);
        if path.is_file() && sha256_of(&path)? == artifact.sha256 {
            files.push(InstalledFile {
                kind: artifact.kind,
                path: name,
                sha256: artifact.sha256.clone(),
            });
        }
    }
    let helper = request.helper_place.and_then(|place| {
        let listed = release
            .artifacts
            .iter()
            .find(|a| a.kind == ArtifactKind::Helper && a.target == request.target)?;
        let digest = sha256_of(place).ok()?;
        (digest == listed.sha256).then(|| InstalledHelper {
            path: place.to_string_lossy().into_owned(),
            sha256: digest,
        })
    });

    let path = manifest_path(request, dir)?;
    let previous: Option<InstallManifest> = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok());
    let mut manifest = InstallManifest {
        schema_version: fire_types::SCHEMA_VERSION,
        method: request.method,
        scope: request.scope,
        channel: release.channel,
        version: release.version.clone(),
        sequence: release.sequence,
        trust,
        installed_at: Timestamp::now(),
        dir: folder.to_string_lossy().into_owned(),
        files,
        helper,
        service: service.or_else(|| previous.as_ref().and_then(|p| p.service.clone())),
        extra: previous
            .as_ref()
            .map(|p| p.extra.clone())
            .unwrap_or_default(),
    };
    let unchanged = previous.as_ref().is_some_and(|previous| {
        let mut same = manifest.clone();
        same.installed_at = previous.installed_at;
        same == *previous
    });
    if let Some(previous) = &previous
        && unchanged
    {
        manifest.installed_at = previous.installed_at;
    } else {
        write_json(&path, &manifest)?;
    }
    let raised_floor = trust == ReleaseTrust::Verified
        && crate::records::raise_floor(dir, lock, release.channel, release.sequence)?;
    Ok(Installed {
        manifest,
        path,
        raised_floor,
        unchanged,
    })
}

/// Where the manifest of this install goes: beside the program when that folder may be
/// written, else the state root's `update/install.json` (D-F17-29).
fn manifest_path(request: &InstallRequest<'_>, dir: &StateDir) -> Result<PathBuf> {
    if let Some(path) = beside(request.program, request.family) {
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        if std::fs::create_dir_all(&folder).is_ok() && writable(&folder) {
            return Ok(path);
        }
    }
    Ok(dir.path(&fire_state::RelPath::new(crate::records::INSTALL)?))
}

/// The name a program of `kind` has beside `program` once placed.
pub fn placed_name(kind: ArtifactKind, program: &Path, family: Family) -> String {
    let exe = if family == Family::Windows {
        ".exe"
    } else {
        ""
    };
    match kind {
        ArtifactKind::Cli => program.file_name().map_or_else(
            || format!("fire{exe}"),
            |n| n.to_string_lossy().into_owned(),
        ),
        ArtifactKind::Helper => format!("fire-helper{exe}"),
        ArtifactKind::Launcher => format!("fire-launch{exe}"),
        ArtifactKind::Desktop => format!("ever-fire-desktop{exe}"),
    }
}

/// Writes a manifest atomically.
pub fn write_json(path: &Path, manifest: &InstallManifest) -> Result<()> {
    let mut bytes = serde_json::to_vec_pretty(manifest).map_err(|error| {
        UpdateError::refused(
            Reason::SwapFailed,
            format!("the manifest cannot be written: {error}"),
        )
    })?;
    bytes.push(b'\n');
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|error| fire_state::StateError::io("create", parent, error))?;
    }
    fire_state::atomic::write_atomic(path, &bytes, fire_state::atomic::AtomicOptions::default())?;
    Ok(())
}

/// The SHA-256 of a file, read in pieces.
pub fn sha256_of(path: &Path) -> Result<String> {
    use sha2::Digest as _;
    use std::io::Read as _;
    let failed =
        |error: std::io::Error| UpdateError::from(fire_state::StateError::io("read", path, error));
    let mut file = std::fs::File::open(path).map_err(failed)?;
    let mut hasher = sha2::Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    Ok(crate::hex(&hasher.finalize()))
}

/// The manifest's file name, for messages.
pub const fn manifest_name() -> &'static str {
    MANIFEST
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{KeyRole, Keyring};
    use crate::release::tests::{TARGET, key, release, sign_release};

    struct Placed {
        _tmp: tempfile::TempDir,
        bin: PathBuf,
        program: PathBuf,
        release: PathBuf,
        dir: StateDir,
        lock: StateLock,
    }

    /// `fire` placed in `<tmp>/p/bin`, with a release that lists it, signed by key 1.
    fn placed(program_bytes: &[u8]) -> Placed {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("p").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("fire");
        std::fs::write(&program, program_bytes).unwrap();
        let mut doc = release(Channel::Edge, 12, "0.7.0-edge.12");
        doc.artifacts[0].sha256 = release::sha256_hex(b"abc");
        sign_release(&mut doc, 1);
        let release_path = bin.join("release.json");
        std::fs::write(&release_path, serde_json::to_vec_pretty(&doc).unwrap()).unwrap();
        let root = tmp.path().join("state");
        std::fs::create_dir_all(&root).unwrap();
        let lock = StateLock::acquire(&root, "test", "0").unwrap();
        Placed {
            bin,
            program,
            release: release_path,
            dir: StateDir::new(&root),
            lock,
            _tmp: tmp,
        }
    }

    fn request<'a>(placed: &'a Placed, keys: &'a Keyring) -> InstallRequest<'a> {
        InstallRequest {
            method: InstallMethod::Script,
            release: &placed.release,
            program: &placed.program,
            target: TARGET,
            scope: InstallScope::User,
            trusting: Trusting {
                keys,
                allow_unsigned: false,
            },
            helper_place: None,
            family: Family::Unix,
        }
    }

    #[test]
    fn install_writes_the_manifest_raises_the_floor_and_a_second_run_changes_nothing() {
        let placed = placed(b"abc");
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], false);
        let asked = request(&placed, &keys);
        let (doc, trust) = verify_placed(&asked).unwrap();
        assert_eq!(trust, ReleaseTrust::Verified);
        let first = write_manifest(&asked, &doc, trust, None, &placed.dir, &placed.lock).unwrap();
        assert!(first.raised_floor && !first.unchanged);
        assert!(
            first.path.ends_with("share/ever-fire/install.json")
                || first.path.ends_with("share\\ever-fire\\install.json")
        );
        assert_eq!(first.manifest.method, InstallMethod::Script);
        assert_eq!(first.manifest.files.len(), 1);
        assert_eq!(first.manifest.files[0].path, "fire");
        assert_eq!(
            crate::records::floors(&placed.dir)
                .unwrap()
                .floor(Channel::Edge),
            12
        );

        let written = std::fs::read(&first.path).unwrap();
        let second = write_manifest(&asked, &doc, trust, None, &placed.dir, &placed.lock).unwrap();
        assert!(second.unchanged && !second.raised_floor);
        assert_eq!(std::fs::read(&first.path).unwrap(), written);
        let _ = &placed.bin;
    }

    #[test]
    fn a_program_the_release_does_not_list_or_a_changed_payload_is_refused() {
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], false);
        let other = placed(b"abd");
        assert_eq!(
            verify_placed(&request(&other, &keys)).unwrap_err().reason(),
            Some(Reason::ProgramNotInRelease)
        );
        let good = placed(b"abc");
        std::fs::write(good.release.with_file_name("release.payload.json"), b"{}").unwrap();
        assert_eq!(
            verify_placed(&request(&good, &keys)).unwrap_err().reason(),
            Some(Reason::ReleasePointerMismatch)
        );
    }

    #[test]
    fn an_unsigned_install_is_recorded_unsigned_and_raises_no_floor() {
        let placed = placed(b"abc");
        let none = Keyring::default();
        let mut asked = request(&placed, &none);
        assert_eq!(
            verify_placed(&asked).unwrap_err().reason(),
            Some(Reason::ReleaseKeyUntrusted)
        );
        asked.trusting.allow_unsigned = true;
        let (doc, trust) = verify_placed(&asked).unwrap();
        assert_eq!(trust, ReleaseTrust::Unsigned);
        let installed =
            write_manifest(&asked, &doc, trust, None, &placed.dir, &placed.lock).unwrap();
        assert_eq!(installed.manifest.trust, ReleaseTrust::Unsigned);
        assert!(!installed.raised_floor);
        assert_eq!(
            crate::records::floors(&placed.dir)
                .unwrap()
                .floor(Channel::Edge),
            0
        );
    }
}

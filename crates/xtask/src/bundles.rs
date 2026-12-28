// SPDX-License-Identifier: Apache-2.0
//! The second signed document of a release, `bundles.json`, and the channel's pointer,
//! `latest.json` (spec F17, D-F17-22).

use std::fs;
use std::path::Path;

use fire_types::release::{PRODUCT, RELEASE_TARGETS, release_tag};
use fire_types::{
    BundleArtifact, BundleFormat, BundlesManifest, ReleaseManifest, ReleasePointer, SCHEMA_VERSION,
};

use crate::manifest::{measure, sha256_file};

/// The packages and bundles of `version` found in `dirs`, by the names D-F17-12 and D-F17-32
/// give them. A file of another name is not part of the release and is left out.
pub(crate) fn find(dirs: &[&Path], version: &str) -> Result<Vec<BundleArtifact>, String> {
    let mut bundles = Vec::new();
    for dir in dirs {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut names: Vec<String> = entries
            .filter_map(Result::ok)
            .filter(|entry| entry.path().is_file())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        for name in names {
            let Some((format, target, os, arch)) = recognise(&name, version) else {
                continue;
            };
            let (bytes, sha256) = measure(&dir.join(&name))?;
            bundles.push(BundleArtifact {
                kind: format.kind(),
                format,
                target: target.to_owned(),
                os: os.to_owned(),
                arch: arch.to_owned(),
                file: name,
                bytes,
                sha256,
            });
        }
    }
    bundles.sort_by(|a, b| (a.format.as_str(), &a.target).cmp(&(b.format.as_str(), &b.target)));
    Ok(bundles)
}

/// What a file name says it is: its format, and the target, system and architecture.
fn recognise(
    name: &str,
    version: &str,
) -> Option<(BundleFormat, &'static str, &'static str, &'static str)> {
    for (target, os, arch) in RELEASE_TARGETS {
        let package = format!("ever-fire-{version}-{target}");
        if name == format!("{package}.tar.gz") && os != "windows" {
            return Some((BundleFormat::TarGz, target, os, arch));
        }
        if name == format!("{package}.zip") && os == "windows" {
            return Some((BundleFormat::Zip, target, os, arch));
        }
        // The bundles name the architecture, not the triple (D-F17-32).
        let named = match os {
            "windows" => vec![(installer_name(version, arch), BundleFormat::Nsis)],
            "macos" => vec![
                (
                    format!("Ever-Fire-{version}-{arch}.app.zip"),
                    BundleFormat::AppZip,
                ),
                (format!("Ever-Fire-{version}-{arch}.dmg"), BundleFormat::Dmg),
            ],
            _ => {
                let (deb, rpm) = system_package_names(version, arch);
                vec![
                    (appimage_name(version, arch), BundleFormat::Appimage),
                    (deb, BundleFormat::Deb),
                    (rpm, BundleFormat::Rpm),
                ]
            }
        };
        if let Some((_, format)) = named.into_iter().find(|(file, _)| file == name) {
            return Some((format, target, os, arch));
        }
    }
    None
}

/// The Windows installer of `version` for an architecture, by the name D-F17-32 gives it: what
/// the pipeline writes and what the bundles document recognises.
pub(crate) fn installer_name(version: &str, arch: &str) -> String {
    format!("Ever-Fire-{version}-{arch}-setup.exe")
}

/// The Linux `AppImage` of `version` for an architecture, by the name D-F17-32 gives it.
pub(crate) fn appimage_name(version: &str, arch: &str) -> String {
    format!("Ever-Fire-{version}-{arch}.AppImage")
}

/// The desktop bundles a release must list and `bundles` does not (D-F17-82): the installer of
/// each Windows target and the `AppImage` of each Linux one, by file name.
pub(crate) fn missing_desktop(bundles: &[BundleArtifact], version: &str) -> Vec<String> {
    RELEASE_TARGETS
        .iter()
        .filter_map(|(target, os, arch)| {
            let (format, file) = match *os {
                "windows" => (BundleFormat::Nsis, installer_name(version, arch)),
                "linux" => (BundleFormat::Appimage, appimage_name(version, arch)),
                _ => return None,
            };
            let listed = bundles
                .iter()
                .any(|b| b.format == format && b.target == *target && b.file == file);
            (!listed).then_some(file)
        })
        .collect()
}

/// The `.deb` and the `.rpm` of `version` for a Linux architecture, by the names D-F17-32 gives
/// them: what the pipeline writes and what the bundles document recognises.
pub(crate) fn system_package_names(version: &str, arch: &str) -> (String, String) {
    (
        format!("ever-fire_{version}_{}.deb", deb_arch(arch)),
        format!("ever-fire-{version}.{arch}.rpm"),
    )
}

/// The Debian name of an architecture.
pub(crate) const fn deb_arch(arch: &str) -> &'static str {
    match arch.as_bytes() {
        b"aarch64" => "arm64",
        _ => "amd64",
    }
}

/// `bundles.json` for the release `release.json` describes, unsigned.
pub(crate) fn build(release_path: &Path, dirs: &[&Path]) -> Result<BundlesManifest, String> {
    let release = read_release(release_path)?;
    Ok(BundlesManifest {
        schema_version: SCHEMA_VERSION,
        product: PRODUCT.to_owned(),
        version: release.version.clone(),
        channel: release.channel,
        sequence: release.sequence,
        release_sha256: sha256_file(release_path)?,
        signed: false,
        bundles: find(dirs, &release.version)?,
        signatures: Vec::new(),
    })
}

/// `latest.json` for a release and its bundles document.
pub(crate) fn pointer(release_path: &Path, bundles_path: &Path) -> Result<ReleasePointer, String> {
    let release = read_release(release_path)?;
    let bundles: BundlesManifest = serde_json::from_slice(
        &fs::read(bundles_path)
            .map_err(|e| format!("cannot read {}: {e}", bundles_path.display()))?,
    )
    .map_err(|e| format!("{} is not a bundles document: {e}", bundles_path.display()))?;
    let release_sha256 = sha256_file(release_path)?;
    if bundles.release_sha256 != release_sha256 {
        return Err(format!(
            "{} describes another release.json than {}",
            bundles_path.display(),
            release_path.display()
        ));
    }
    Ok(ReleasePointer {
        schema_version: SCHEMA_VERSION,
        product: PRODUCT.to_owned(),
        channel: release.channel,
        sequence: release.sequence,
        version: release.version,
        tag: release_tag(release.channel, release.sequence),
        release_sha256,
        bundles_sha256: sha256_file(bundles_path)?,
    })
}

pub(crate) fn read_release(path: &Path) -> Result<ReleaseManifest, String> {
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    serde_json::from_slice(&bytes)
        .map_err(|e| format!("{} is not a release manifest: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_package_and_bundle_name_is_recognised_and_nothing_else() {
        let v = "0.7.0-edge.12";
        let cases = [
            (
                "ever-fire-0.7.0-edge.12-x86_64-unknown-linux-gnu.tar.gz",
                BundleFormat::TarGz,
                "x86_64-unknown-linux-gnu",
            ),
            (
                "ever-fire-0.7.0-edge.12-aarch64-pc-windows-gnullvm.zip",
                BundleFormat::Zip,
                "aarch64-pc-windows-gnullvm",
            ),
            (
                "Ever-Fire-0.7.0-edge.12-x86_64-setup.exe",
                BundleFormat::Nsis,
                "x86_64-pc-windows-gnullvm",
            ),
            (
                "Ever-Fire-0.7.0-edge.12-aarch64.app.zip",
                BundleFormat::AppZip,
                "aarch64-apple-darwin",
            ),
            (
                "Ever-Fire-0.7.0-edge.12-x86_64.AppImage",
                BundleFormat::Appimage,
                "x86_64-unknown-linux-gnu",
            ),
            (
                "ever-fire_0.7.0-edge.12_arm64.deb",
                BundleFormat::Deb,
                "aarch64-unknown-linux-gnu",
            ),
            (
                "ever-fire-0.7.0-edge.12.x86_64.rpm",
                BundleFormat::Rpm,
                "x86_64-unknown-linux-gnu",
            ),
        ];
        for (name, format, target) in cases {
            let (found, found_target, _, _) = recognise(name, v).unwrap();
            assert_eq!((found, found_target), (format, target), "{name}");
        }
        for name in [
            "ever-fire-0.7.0-edge.11-x86_64-unknown-linux-gnu.tar.gz",
            "ever-fire-0.7.0-edge.12-x86_64-unknown-linux-gnu.zip",
            "release.json",
            "fire-x86_64-unknown-linux-gnu",
        ] {
            assert!(recognise(name, v).is_none(), "{name}");
        }
    }

    #[test]
    fn the_desktop_bundles_a_release_owes_are_named_until_each_is_there() {
        let v = "0.7.0-edge.12";
        let dir = tempfile::tempdir().unwrap();
        let all = [
            "Ever-Fire-0.7.0-edge.12-x86_64.AppImage",
            "Ever-Fire-0.7.0-edge.12-aarch64.AppImage",
            "Ever-Fire-0.7.0-edge.12-x86_64-setup.exe",
            "Ever-Fire-0.7.0-edge.12-aarch64-setup.exe",
        ];
        // None yet: all four are owed, the two Linux ones first, as the targets are listed.
        assert_eq!(missing_desktop(&find(&[dir.path()], v).unwrap(), v), all);
        // A package or a system package is not a desktop bundle.
        fs::write(dir.path().join("ever-fire_0.7.0-edge.12_amd64.deb"), b"d").unwrap();
        fs::write(dir.path().join(all[0]), b"a").unwrap();
        fs::write(dir.path().join(all[3]), b"n").unwrap();
        assert_eq!(
            missing_desktop(&find(&[dir.path()], v).unwrap(), v),
            [all[1], all[2]]
        );
        fs::write(dir.path().join(all[1]), b"a").unwrap();
        fs::write(dir.path().join(all[2]), b"n").unwrap();
        let found = find(&[dir.path()], v).unwrap();
        assert_eq!(missing_desktop(&found, v), Vec::<String>::new());
        assert_eq!(
            found
                .iter()
                .filter(|b| b.kind == fire_types::BundleKind::Bundle
                    && matches!(b.format, BundleFormat::Nsis | BundleFormat::Appimage))
                .count(),
            4
        );
    }

    #[test]
    fn the_bundles_document_names_the_release_and_the_pointer_both() {
        let dist = tempfile::tempdir().unwrap();
        let packages = dist.path().join("packages");
        fs::create_dir_all(&packages).unwrap();
        fs::write(
            packages.join("ever-fire-0.1.0-x86_64-unknown-linux-gnu.tar.gz"),
            b"tgz",
        )
        .unwrap();
        fs::write(packages.join("notes.txt"), b"x").unwrap();
        let release = serde_json::json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.1.0", "channel": "edge",
            "sequence": 12, "commit": "0".repeat(40), "built_at": "2026-11-13T10:00:00.000Z",
            "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [], "signatures": []
        });
        let release_path = dist.path().join("release.json");
        fs::write(&release_path, serde_json::to_vec_pretty(&release).unwrap()).unwrap();
        let bundles = build(&release_path, &[&packages]).unwrap();
        assert_eq!(bundles.bundles.len(), 1);
        assert_eq!(bundles.release_sha256, sha256_file(&release_path).unwrap());
        let bundles_path = dist.path().join("bundles.json");
        fs::write(&bundles_path, serde_json::to_vec_pretty(&bundles).unwrap()).unwrap();
        let pointer = pointer(&release_path, &bundles_path).unwrap();
        assert_eq!(pointer.tag, "fire-edge-12");
        assert_eq!(pointer.bundles_sha256, sha256_file(&bundles_path).unwrap());

        // A release.json changed after the bundles were listed: no pointer.
        fs::write(&release_path, b"{}").unwrap();
        assert!(super::pointer(&release_path, &bundles_path).is_err());
    }

    /// The document a release with its desktop bundles gets is one the published schema takes
    /// (D-F17-82): a client that reads `bundles.json` by the schema reads the four of them.
    #[test]
    fn a_document_with_the_desktop_bundles_is_valid_by_the_checked_in_schema() {
        let dist = tempfile::tempdir().unwrap();
        let folder = dist.path().join("bundles");
        fs::create_dir_all(&folder).unwrap();
        for name in [
            "Ever-Fire-0.1.0-x86_64-setup.exe",
            "Ever-Fire-0.1.0-aarch64-setup.exe",
            "Ever-Fire-0.1.0-x86_64.AppImage",
            "Ever-Fire-0.1.0-aarch64.AppImage",
            "ever-fire_0.1.0_amd64.deb",
        ] {
            fs::write(folder.join(name), name.as_bytes()).unwrap();
        }
        let release = serde_json::json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.1.0", "channel": "edge",
            "sequence": 12, "commit": "0".repeat(40), "built_at": "2026-11-13T10:00:00.000Z",
            "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [], "signatures": []
        });
        let release_path = dist.path().join("release.json");
        fs::write(&release_path, serde_json::to_vec_pretty(&release).unwrap()).unwrap();
        let bundles = build(&release_path, &[&folder]).unwrap();
        assert_eq!(
            missing_desktop(&bundles.bundles, "0.1.0"),
            Vec::<String>::new()
        );

        let schema: serde_json::Value = serde_json::from_slice(
            &fs::read(crate::package::repository().join("schemas/bundles.schema.json")).unwrap(),
        )
        .unwrap();
        let validator = jsonschema::options()
            .with_draft(jsonschema::Draft::Draft202012)
            .build(&schema)
            .expect("the bundles schema compiles");
        let document = serde_json::to_value(&bundles).unwrap();
        let refused = validator
            .iter_errors(&document)
            .map(|error| format!("{}: {error}", error.instance_path()))
            .collect::<Vec<_>>();
        assert_eq!(refused, Vec::<String>::new());
        let desktop = document["bundles"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|b| {
                b["kind"] == "bundle" && (b["format"] == "nsis" || b["format"] == "appimage")
            })
            .count();
        assert_eq!(desktop, 4);

        // The schema is not one that takes anything: a format it does not know is refused.
        let mut wrong = document;
        wrong["bundles"][0]["format"] = serde_json::json!("floppy");
        assert!(validator.iter_errors(&wrong).next().is_some());
    }
}

/// The install manifest a system package carries (D-F17-29, D-F17-32): `method: package`,
/// `/usr/bin/fire` and the helper at `/usr/libexec/ever-fire/`, the digests the release lists.
/// Its trust is the release's own: `verified` when the release is signed, else `unsigned`.
pub(crate) fn package_manifest(
    release_path: &Path,
    target: &str,
) -> Result<fire_types::InstallManifest, String> {
    use fire_types::{
        ArtifactKind, InstallManifest, InstallMethod, InstallScope, InstalledFile, InstalledHelper,
        ReleaseTrust,
    };
    let release = read_release(release_path)?;
    let digest = |kind: ArtifactKind| {
        release
            .artifacts
            .iter()
            .find(|a| a.kind == kind && a.target == target)
            .map(|a| a.sha256.clone())
            .ok_or_else(|| format!("{} lists no {kind:?} for {target}", release_path.display()))
    };
    Ok(InstallManifest {
        schema_version: SCHEMA_VERSION,
        method: InstallMethod::Package,
        scope: InstallScope::System,
        channel: release.channel,
        version: release.version.clone(),
        sequence: release.sequence,
        trust: if release.signed {
            ReleaseTrust::Verified
        } else {
            ReleaseTrust::Unsigned
        },
        installed_at: release.built_at,
        dir: "/usr/bin".to_owned(),
        files: vec![InstalledFile {
            kind: ArtifactKind::Cli,
            path: "fire".to_owned(),
            sha256: digest(ArtifactKind::Cli)?,
        }],
        helper: Some(InstalledHelper {
            path: "/usr/libexec/ever-fire/fire-helper".to_owned(),
            sha256: digest(ArtifactKind::Helper)?,
        }),
        service: None,
        extra: std::collections::BTreeMap::new(),
    })
}

#[cfg(test)]
mod package_manifest_tests {
    use super::*;

    #[test]
    fn a_system_package_carries_a_package_manifest_with_the_release_digests() {
        let dir = tempfile::tempdir().unwrap();
        let release = serde_json::json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.1.0-edge.9", "channel": "edge",
            "sequence": 9, "commit": "0".repeat(40), "built_at": "2026-11-13T10:00:00.000Z",
            "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [
                { "kind": "cli", "target": "x86_64-unknown-linux-gnu", "os": "linux", "arch": "x86_64",
                  "file": "fire-x86_64-unknown-linux-gnu", "bytes": 1, "sha256": "a".repeat(64) },
                { "kind": "helper", "target": "x86_64-unknown-linux-gnu", "os": "linux", "arch": "x86_64",
                  "file": "fire-helper-x86_64-unknown-linux-gnu", "bytes": 1, "sha256": "b".repeat(64) }
            ],
            "signatures": []
        });
        let path = dir.path().join("release.json");
        fs::write(&path, serde_json::to_vec(&release).unwrap()).unwrap();
        let manifest = package_manifest(&path, "x86_64-unknown-linux-gnu").unwrap();
        assert_eq!(manifest.method, fire_types::InstallMethod::Package);
        assert_eq!(manifest.dir, "/usr/bin");
        assert_eq!(manifest.files[0].sha256, "a".repeat(64));
        assert_eq!(manifest.helper.unwrap().sha256, "b".repeat(64));
        assert_eq!(manifest.trust, fire_types::ReleaseTrust::Unsigned);
        assert!(package_manifest(&path, "aarch64-unknown-linux-gnu").is_err());
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Builds the release manifest from a folder of built binaries (spec F17, D-F17-8 and D-F17-9).

use std::fmt::Write as _;
use std::fs::{self, File};
use std::io::Read;
use std::path::Path;

use fire_types::release::{PRODUCT, RELEASE_TARGETS};
use fire_types::{
    ArtifactKind, BundlesManifest, Channel, MinimumOs, ReleaseArtifact, ReleaseManifest,
    ReleaseSignature, SCHEMA_VERSION, Timestamp,
};
use sha2::{Digest, Sha256};

/// Every binary of a release is named `fire-<target>` or `fire-helper-<target>`, with `.exe` on
/// Windows (spec F17, D-F17-1 and D-F17-11).
const FILE_PREFIX: &str = "fire-";

/// The programs of every target, in the order the manifest lists them. `fire` and
/// `fire-helper` are required with `--require-all`; the launcher (Windows only, D-F17-34) and the
/// desktop program (F16) are taken when they are there.
const KINDS: [ArtifactKind; 4] = [
    ArtifactKind::Cli,
    ArtifactKind::Helper,
    ArtifactKind::Launcher,
    ArtifactKind::Desktop,
];

/// Whether a kind is one every target must have.
const fn required(kind: ArtifactKind) -> bool {
    matches!(kind, ArtifactKind::Cli | ArtifactKind::Helper)
}

/// What the manifest says besides the files.
pub(crate) struct Options {
    pub(crate) version: String,
    pub(crate) channel: Channel,
    pub(crate) sequence: u64,
    pub(crate) commit: String,
    pub(crate) built_at: Timestamp,
    /// Fail unless both programs of all six targets are present.
    pub(crate) require_all: bool,
    /// Fail unless the desktop program of every target the pipeline builds it for is present:
    /// the two Windows and the two Linux targets (spec F16, D-F16-20).
    pub(crate) require_desktop: bool,
    /// The state-root layout the release writes, when it raises it (D-F17-42).
    pub(crate) layout_version: Option<u32>,
}

/// Reads `dist` and describes the binaries in it. The manifest is unsigned: [`sign`] signs it.
pub(crate) fn build(dist: &Path, options: &Options) -> Result<ReleaseManifest, String> {
    let entries = fs::read_dir(dist).map_err(|e| format!("cannot read {}: {e}", dist.display()))?;
    let mut names: Vec<String> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.path().is_file())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with(FILE_PREFIX))
        .collect();
    names.sort_unstable();

    let mut artifacts = Vec::new();
    for (target, os, arch) in RELEASE_TARGETS {
        for kind in KINDS {
            if kind == ArtifactKind::Launcher && os != "windows" {
                continue;
            }
            let expected = artifact_name(kind, target, os);
            let Some(position) = names.iter().position(|name| *name == expected) else {
                let owed = (options.require_all && required(kind))
                    || (options.require_desktop
                        && kind == ArtifactKind::Desktop
                        && crate::desktop::has_desktop(os));
                if owed {
                    return Err(format!("{expected} is missing from {}", dist.display()));
                }
                continue;
            };
            names.remove(position);
            let (bytes, sha256) = measure(&dist.join(&expected))?;
            artifacts.push(ReleaseArtifact {
                kind,
                target: target.to_owned(),
                os: os.to_owned(),
                arch: arch.to_owned(),
                file: expected,
                bytes,
                sha256,
            });
        }
    }
    if let Some(unknown) = names.first() {
        return Err(format!(
            "{unknown} is not a binary of one of the six targets (expected `fire-<target>` or \
             `fire-helper-<target>`, with `.exe` for Windows)"
        ));
    }
    if artifacts.is_empty() {
        return Err(format!("no `fire-<target>` file in {}", dist.display()));
    }

    Ok(ReleaseManifest {
        schema_version: SCHEMA_VERSION,
        product: PRODUCT.to_owned(),
        version: options.version.clone(),
        channel: options.channel,
        sequence: options.sequence,
        commit: options.commit.clone(),
        built_at: options.built_at,
        signed: false,
        minimum_os: MinimumOs::default(),
        layout_version: options.layout_version,
        artifacts,
        signatures: Vec::new(),
    })
}

/// The file name of a target's `fire`.
#[cfg(test)]
pub(crate) fn file_name(target: &str, os: &str) -> String {
    artifact_name(ArtifactKind::Cli, target, os)
}

/// The file name of one program of a target, as `dist/` and the manifest name it.
pub(crate) fn artifact_name(kind: ArtifactKind, target: &str, os: &str) -> String {
    let extension = if os == "windows" { ".exe" } else { "" };
    let program = match kind {
        ArtifactKind::Helper => "helper-",
        ArtifactKind::Launcher => "launch-",
        ArtifactKind::Desktop => "desktop-",
        ArtifactKind::Cli => "",
    };
    format!("{FILE_PREFIX}{program}{target}{extension}")
}

/// The bytes a release signature covers: the document without `signatures`, as JSON with
/// every object's keys sorted and no space (spec F17, D-F17-8 and D-F17-19): `fire-types`' one
/// canonical form, which the updater verifies against.
pub(crate) fn signed_bytes<T: serde::Serialize>(document: &T) -> Result<Vec<u8>, String> {
    fire_types::release::signed_bytes(document).map_err(|error| error.to_string())
}

/// The key id of a public key: the first 16 hexadecimal characters of its SHA-256.
pub(crate) fn key_id(public: &[u8; 32]) -> String {
    hex(&Sha256::digest(public))[..16].to_owned()
}

/// Signs `manifest` with the Ed25519 key whose 32-byte seed `seed_hex` spells: `signed`
/// becomes true and the one signature is set (D-F17-19).
pub(crate) fn sign(manifest: &mut ReleaseManifest, seed_hex: &str) -> Result<(), String> {
    manifest.signed = true;
    manifest.signatures.clear();
    let signature = signature_of(&signed_bytes(manifest)?, seed_hex)?;
    manifest.signatures.push(signature);
    Ok(())
}

/// Signs `bundles.json` the same way (D-F17-22).
pub(crate) fn sign_bundles(bundles: &mut BundlesManifest, seed_hex: &str) -> Result<(), String> {
    bundles.signed = true;
    bundles.signatures.clear();
    let signature = signature_of(&signed_bytes(bundles)?, seed_hex)?;
    bundles.signatures.push(signature);
    Ok(())
}

/// The Ed25519 signature of `payload` by the key of `seed_hex`.
fn signature_of(payload: &[u8], seed_hex: &str) -> Result<ReleaseSignature, String> {
    use base64::Engine as _;
    use ed25519_dalek::Signer as _;
    let seed = parse_seed(seed_hex)?;
    let key = ed25519_dalek::SigningKey::from_bytes(&seed);
    Ok(ReleaseSignature {
        key_id: key_id(&key.verifying_key().to_bytes()),
        algorithm: "ed25519".to_owned(),
        value: base64::engine::general_purpose::STANDARD.encode(key.sign(payload).to_bytes()),
    })
}

/// Whether `manifest` carries a signature of `public` over its signed bytes.
#[cfg(test)]
pub(crate) fn verifies(manifest: &ReleaseManifest, public: &[u8; 32]) -> bool {
    use base64::Engine as _;
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public) else {
        return false;
    };
    let Ok(bytes) = signed_bytes(manifest) else {
        return false;
    };
    manifest.signed
        && manifest.signatures.iter().any(|signature| {
            signature.algorithm == "ed25519"
                && signature.key_id == key_id(public)
                && base64::engine::general_purpose::STANDARD
                    .decode(&signature.value)
                    .ok()
                    .and_then(|raw| ed25519_dalek::Signature::from_slice(&raw).ok())
                    .is_some_and(|signature| key.verify_strict(&bytes, &signature).is_ok())
        })
}

/// A 32-byte seed from 64 hexadecimal characters.
pub(crate) fn parse_seed(text: &str) -> Result<[u8; 32], String> {
    let text = text.trim();
    let refused = || "the release key is not 64 hexadecimal characters".to_owned();
    if text.len() != 64 || !text.is_ascii() {
        return Err(refused());
    }
    let mut seed = [0_u8; 32];
    for (index, byte) in seed.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[index * 2..index * 2 + 2], 16).map_err(|_| refused())?;
    }
    Ok(seed)
}

/// Lower-case hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The SHA-256 of a file.
pub(crate) fn sha256_file(path: &Path) -> Result<String, String> {
    measure(path).map(|(_, sha256)| sha256)
}

/// Size and SHA-256 (lower-case hexadecimal) of a file, read in pieces.
pub(crate) fn measure(path: &Path) -> Result<(u64, String), String> {
    let failed = |e: std::io::Error| format!("cannot read {}: {e}", path.display());
    let mut file = File::open(path).map_err(failed)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 64 * 1024];
    let mut bytes = 0_u64;
    loop {
        let read = file.read(&mut buffer).map_err(failed)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        bytes += read as u64;
    }
    Ok((bytes, hex(&hasher.finalize())))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn options(require_all: bool) -> Options {
        Options {
            version: "0.1.0".to_owned(),
            channel: Channel::Edge,
            sequence: 7,
            commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            built_at: Timestamp::now(),
            require_all,
            require_desktop: false,
            layout_version: None,
        }
    }

    fn fill(dist: &Path) {
        for (target, os, _) in RELEASE_TARGETS {
            fs::write(dist.join(file_name(target, os)), target.as_bytes()).unwrap();
            fs::write(
                dist.join(artifact_name(ArtifactKind::Helper, target, os)),
                format!("helper {target}"),
            )
            .unwrap();
        }
    }

    #[test]
    fn describes_all_six_binaries_with_size_and_hash() {
        let dist = tempfile::tempdir().unwrap();
        fill(dist.path());
        // Other files in the folder are not part of the release.
        fs::write(dist.path().join("release.json"), b"{}").unwrap();
        fs::write(dist.path().join("notes.txt"), b"hello").unwrap();

        let manifest = build(dist.path(), &options(true)).unwrap();
        assert_eq!(manifest.product, "ever-fire");
        assert!(!manifest.signed);
        assert_eq!(manifest.signatures.len(), 0);
        // Both programs of each of the six targets (A-F17-8).
        assert_eq!(manifest.artifacts.len(), 12);

        let of = |kind: ArtifactKind| -> Vec<&str> {
            manifest
                .artifacts
                .iter()
                .filter(|a| a.kind == kind)
                .map(|a| a.target.as_str())
                .collect()
        };
        let expected: Vec<_> = RELEASE_TARGETS
            .iter()
            .map(|(target, _, _)| *target)
            .collect();
        assert_eq!(of(ArtifactKind::Cli), expected);
        assert_eq!(of(ArtifactKind::Helper), expected);

        let windows = &manifest.artifacts[8];
        assert_eq!(windows.file, "fire-x86_64-pc-windows-gnullvm.exe");
        assert_eq!(
            (windows.os.as_str(), windows.arch.as_str()),
            ("windows", "x86_64")
        );
        assert_eq!(windows.bytes, "x86_64-pc-windows-gnullvm".len() as u64);
        assert_eq!(windows.kind, ArtifactKind::Cli);
        let windows_helper = &manifest.artifacts[9];
        assert_eq!(
            windows_helper.file,
            "fire-helper-x86_64-pc-windows-gnullvm.exe"
        );
        assert_eq!(windows_helper.kind, ArtifactKind::Helper);
    }

    #[test]
    fn a_missing_helper_fails_only_when_all_are_required() {
        let dist = tempfile::tempdir().unwrap();
        fill(dist.path());
        fs::remove_file(dist.path().join("fire-helper-aarch64-unknown-linux-gnu")).unwrap();
        assert_eq!(
            build(dist.path(), &options(false)).unwrap().artifacts.len(),
            11
        );
        let error = build(dist.path(), &options(true)).err().unwrap();
        assert!(
            error.contains("fire-helper-aarch64-unknown-linux-gnu is missing"),
            "{error}"
        );
    }

    #[test]
    fn a_signed_manifest_verifies_and_a_changed_one_does_not() {
        let dist = tempfile::tempdir().unwrap();
        fill(dist.path());
        let mut manifest = build(dist.path(), &options(true)).unwrap();
        let seed = "9d61b19deffd5a60ba844af492ec2cc44449c5697b326919703bac031cae7f60";
        sign(&mut manifest, seed).unwrap();
        assert!(manifest.signed);
        assert_eq!(manifest.signatures.len(), 1);
        assert_eq!(manifest.signatures[0].algorithm, "ed25519");
        let public = ed25519_dalek::SigningKey::from_bytes(&parse_seed(seed).unwrap())
            .verifying_key()
            .to_bytes();
        assert_eq!(manifest.signatures[0].key_id, key_id(&public));
        assert!(verifies(&manifest, &public));

        // One byte of what it covers changed: the signature no longer holds (A-F17-14).
        let mut changed = manifest.clone();
        let first = if changed.artifacts[0].sha256.starts_with('f') {
            "e"
        } else {
            "f"
        };
        changed.artifacts[0].sha256.replace_range(0..1, first);
        assert!(!verifies(&changed, &public));
        let mut sequence = manifest.clone();
        sequence.sequence += 1;
        assert!(!verifies(&sequence, &public));

        // Another key does not verify it, and a seed that is not 32 bytes is refused.
        let other = ed25519_dalek::SigningKey::from_bytes(&[7_u8; 32])
            .verifying_key()
            .to_bytes();
        assert!(!verifies(&manifest, &other));
        assert!(sign(&mut manifest.clone(), "abc").is_err());
        assert!(sign(&mut manifest.clone(), &"zz".repeat(32)).is_err());
    }

    #[test]
    fn the_signed_bytes_have_sorted_keys_no_space_and_no_signatures() {
        let dist = tempfile::tempdir().unwrap();
        fs::write(dist.path().join("fire-x86_64-unknown-linux-gnu"), b"abc").unwrap();
        let mut manifest = build(dist.path(), &options(false)).unwrap();
        sign(&mut manifest, &"11".repeat(32)).unwrap();
        let text = String::from_utf8(signed_bytes(&manifest).unwrap()).unwrap();
        assert!(!text.contains("signatures"), "{text}");
        assert!(!text.contains(' '), "{text}");
        assert!(
            text.starts_with(r#"{"artifacts":[{"arch":"x86_64","#),
            "{text}"
        );
        assert!(text.contains(r#""signed":true"#), "{text}");
    }

    #[test]
    fn the_hash_is_sha_256_in_lower_case_hexadecimal() {
        let dist = tempfile::tempdir().unwrap();
        fs::write(dist.path().join("fire-x86_64-unknown-linux-gnu"), b"abc").unwrap();
        let manifest = build(dist.path(), &options(false)).unwrap();
        assert_eq!(manifest.artifacts.len(), 1);
        assert_eq!(manifest.artifacts[0].bytes, 3);
        // The well-known SHA-256 of the three bytes "abc".
        assert_eq!(
            manifest.artifacts[0].sha256,
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn a_missing_target_fails_only_when_all_are_required() {
        let dist = tempfile::tempdir().unwrap();
        fill(dist.path());
        fs::remove_file(dist.path().join("fire-aarch64-apple-darwin")).unwrap();
        assert_eq!(
            build(dist.path(), &options(false)).unwrap().artifacts.len(),
            11
        );
        let error = build(dist.path(), &options(true)).err().unwrap();
        assert!(
            error.contains("fire-aarch64-apple-darwin is missing"),
            "{error}"
        );
    }

    #[test]
    fn the_desktop_program_is_listed_when_it_is_there_and_owed_only_when_asked() {
        let dist = tempfile::tempdir().unwrap();
        fill(dist.path());
        // Not asked for: a release without it is a release.
        assert_eq!(
            build(dist.path(), &options(true)).unwrap().artifacts.len(),
            12
        );
        let with_desktop = Options {
            require_desktop: true,
            ..options(true)
        };
        let error = build(dist.path(), &with_desktop).err().unwrap();
        assert!(
            error.contains("fire-desktop-x86_64-unknown-linux-gnu is missing"),
            "{error}"
        );
        // The four the pipeline builds: none for macOS, which waits for a Mac.
        for (target, os, _) in RELEASE_TARGETS {
            if os != "macos" {
                fs::write(
                    dist.path()
                        .join(artifact_name(ArtifactKind::Desktop, target, os)),
                    format!("desktop {target}"),
                )
                .unwrap();
            }
        }
        let manifest = build(dist.path(), &with_desktop).unwrap();
        let desktop: Vec<&str> = manifest
            .artifacts
            .iter()
            .filter(|a| a.kind == ArtifactKind::Desktop)
            .map(|a| a.file.as_str())
            .collect();
        assert_eq!(
            desktop,
            [
                "fire-desktop-x86_64-unknown-linux-gnu",
                "fire-desktop-aarch64-unknown-linux-gnu",
                "fire-desktop-x86_64-pc-windows-gnullvm.exe",
                "fire-desktop-aarch64-pc-windows-gnullvm.exe",
            ]
        );
    }

    #[test]
    fn an_unknown_binary_name_is_refused() {
        for name in [
            "fire-riscv64gc-unknown-linux-gnu",
            "fire-x86_64-pc-windows-gnullvm",
            "fire-x86_64-unknown-linux-gnu.exe",
            "fire-helper-riscv64gc-unknown-linux-gnu",
            "fire-helper-x86_64-pc-windows-gnullvm",
            "fire-updater-x86_64-unknown-linux-gnu",
        ] {
            let dist = tempfile::tempdir().unwrap();
            fill(dist.path());
            fs::write(dist.path().join(name), b"x").unwrap();
            let error = build(dist.path(), &options(false)).err().unwrap();
            assert!(error.contains(name), "{error}");
        }
    }

    #[test]
    fn an_empty_or_missing_folder_is_refused() {
        let dist = tempfile::tempdir().unwrap();
        assert!(build(dist.path(), &options(false)).is_err());
        assert!(build(&dist.path().join("missing"), &options(false)).is_err());
    }
}

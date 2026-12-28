// SPDX-License-Identifier: Apache-2.0
//! What a release of Fire is (spec F17, D-F17-8 and D-F17-22): the release manifest
//! `release.json`, the bundles manifest `bundles.json`, and the channel's pointer `latest.json`.
//!
//! None of them is a state file. They live here because types have one home. The canonical
//! form the two signed documents are signed in is defined here too (D-F17-19), because it is
//! part of what the documents are: the pipeline that signs and the updater that verifies call
//! the one function (spec F01, D-F01-49).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Channel, Timestamp};

/// The product name written into every manifest.
pub const PRODUCT: &str = "ever-fire";

/// The six targets a release carries, as `(target, os, arch)`.
pub const RELEASE_TARGETS: [(&str, &str, &str); 6] = [
    ("x86_64-unknown-linux-gnu", "linux", "x86_64"),
    ("aarch64-unknown-linux-gnu", "linux", "aarch64"),
    ("aarch64-apple-darwin", "macos", "aarch64"),
    ("x86_64-apple-darwin", "macos", "x86_64"),
    ("x86_64-pc-windows-gnullvm", "windows", "x86_64"),
    ("aarch64-pc-windows-gnullvm", "windows", "aarch64"),
];

/// `release.json`: one release of Fire on one channel.
///
/// A client must treat a manifest with `signed: false`, or with no signature it can verify, as
/// not installable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseManifest {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Always `ever-fire`.
    pub product: String,
    /// The version of Fire.
    pub version: String,
    /// The channel the release is for.
    pub channel: Channel,
    /// Rises with every release on a channel; a client refuses a lower one than it last
    /// accepted.
    pub sequence: u64,
    /// The full commit the release was built from.
    pub commit: String,
    /// When it was built.
    pub built_at: Timestamp,
    /// Whether `signatures` carries a signature of the release key.
    pub signed: bool,
    /// The oldest systems the binaries run on.
    pub minimum_os: MinimumOs,
    /// The state-root layout this release writes (spec F17, D-F17-42). Absent: 1.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout_version: Option<u32>,
    /// The files of the release.
    pub artifacts: Vec<ReleaseArtifact>,
    /// Signatures over the manifest without this field. Empty until releases are signed.
    #[serde(default)]
    pub signatures: Vec<ReleaseSignature>,
}

impl ReleaseManifest {
    /// The layout this release writes: 1 when the manifest does not say.
    pub fn layout(&self) -> u32 {
        self.layout_version.unwrap_or(1)
    }
}

/// `bundles.json`: the packages and bundles of one release (spec F17, D-F17-22).
///
/// Each of them carries the release's `release.json`, so `release.json` cannot list them; this
/// second document does, and names the `release.json` they carry by its SHA-256.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BundlesManifest {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Always `ever-fire`.
    pub product: String,
    /// The version of Fire, the release's.
    pub version: String,
    /// The channel, the release's.
    pub channel: Channel,
    /// The sequence, the release's.
    pub sequence: u64,
    /// The SHA-256 of the `release.json` every package and bundle listed here carries.
    pub release_sha256: String,
    /// Whether `signatures` carries a signature.
    pub signed: bool,
    /// The packages and bundles.
    pub bundles: Vec<BundleArtifact>,
    /// Signatures over the document without this field.
    #[serde(default)]
    pub signatures: Vec<ReleaseSignature>,
}

/// One package or bundle of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BundleArtifact {
    /// A package of the programs, or a bundle with the desktop program.
    pub kind: BundleKind,
    /// The file's format.
    pub format: BundleFormat,
    /// The Rust target triple it is for.
    pub target: String,
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// `x86_64` or `aarch64`.
    pub arch: String,
    /// The file name.
    pub file: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// SHA-256 of the file, 64 lower-case hexadecimal characters.
    pub sha256: String,
}

/// Whether a file of `bundles.json` is a package or a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BundleKind {
    /// The programs and the installers of one target (D-F17-12).
    Package,
    /// An installer or an application bundle (D-F17-32).
    Bundle,
}

/// The format of a package or a bundle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BundleFormat {
    /// A package for Linux and macOS.
    TarGz,
    /// A package for Windows.
    Zip,
    /// The Windows installer.
    Nsis,
    /// The macOS application, zipped.
    AppZip,
    /// The macOS disk image.
    Dmg,
    /// The Linux application image.
    Appimage,
    /// The Debian package.
    Deb,
    /// The RPM package.
    Rpm,
}

impl BundleFormat {
    /// The format as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TarGz => "tar_gz",
            Self::Zip => "zip",
            Self::Nsis => "nsis",
            Self::AppZip => "app_zip",
            Self::Dmg => "dmg",
            Self::Appimage => "appimage",
            Self::Deb => "deb",
            Self::Rpm => "rpm",
        }
    }

    /// Whether it is a package (D-F17-12) rather than a bundle (D-F17-32).
    pub const fn kind(self) -> BundleKind {
        match self {
            Self::TarGz | Self::Zip => BundleKind::Package,
            _ => BundleKind::Bundle,
        }
    }
}

/// `latest.json`: a channel's pointer to its newest release (spec F17, D-F17-22).
///
/// It is not signed and need not be: everything it names is verified against the two signed
/// documents. (Not the knowledge base's pointer, `kb::LatestPointer`, which has its own shape.)
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleasePointer {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Always `ever-fire`.
    pub product: String,
    /// The channel it is the pointer of.
    pub channel: Channel,
    /// The newest release's sequence.
    pub sequence: u64,
    /// The newest release's version.
    pub version: String,
    /// The tag of the release that holds its files, `fire-<channel>-<sequence>`.
    pub tag: String,
    /// The SHA-256 of that release's `release.json`.
    pub release_sha256: String,
    /// The SHA-256 of that release's `bundles.json`.
    pub bundles_sha256: String,
}

/// The tag of a release: `fire-<channel>-<sequence>` (spec F17, D-F17-24).
pub fn release_tag(channel: Channel, sequence: u64) -> String {
    format!("fire-{}-{sequence}", channel.as_str())
}

/// The tag of a channel's rolling release, which holds its pointer and its installers.
pub fn rolling_tag(channel: Channel) -> String {
    format!("fire-{}", channel.as_str())
}

/// The bytes a signature of a release document covers: the document without its top-level
/// `signatures`, as JSON with every object's keys sorted and no space (spec F17, D-F17-19).
/// These are also the bytes of the document's payload file (D-F17-22).
pub fn signed_bytes<T: Serialize>(document: &T) -> Result<Vec<u8>, serde_json::Error> {
    let mut value = serde_json::to_value(document)?;
    if let Some(object) = value.as_object_mut() {
        object.remove("signatures");
    }
    Ok(canonical_json(&value).into_bytes())
}

/// JSON with every object's keys in order and no space, whatever map the build of
/// `serde_json` keeps.
pub fn canonical_json(value: &serde_json::Value) -> String {
    let mut out = String::new();
    canonical_into(value, &mut out);
    out
}

fn canonical_into(value: &serde_json::Value, out: &mut String) {
    use serde_json::Value;
    match value {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                canonical_into(&map[key], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                canonical_into(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// The oldest systems a release runs on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MinimumOs {
    /// Windows build, for example `10.0.19045`.
    pub windows: String,
    /// macOS version, for example `14.0`.
    pub macos: String,
    /// The oldest glibc the Linux binaries link against, for example `2.35`.
    pub linux_glibc: String,
}

impl Default for MinimumOs {
    fn default() -> Self {
        Self {
            windows: "10.0.19045".to_owned(),
            macos: "14.0".to_owned(),
            linux_glibc: "2.35".to_owned(),
        }
    }
}

/// One file of a release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseArtifact {
    /// What the file is.
    pub kind: ArtifactKind,
    /// The Rust target triple it was built for.
    pub target: String,
    /// `windows`, `linux` or `macos`.
    pub os: String,
    /// `x86_64` or `aarch64`.
    pub arch: String,
    /// The file name.
    pub file: String,
    /// Its size in bytes.
    pub bytes: u64,
    /// SHA-256 of the file, 64 lower-case hexadecimal characters.
    pub sha256: String,
}

/// What a release file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ArtifactKind {
    /// The `fire` binary.
    Cli,
    /// The elevated helper binary.
    Helper,
    /// The desktop program (spec F16).
    Desktop,
    /// The Windows launcher the per-user service starts, `fire-launch.exe` (spec F17,
    /// D-F17-34).
    Launcher,
}

impl ArtifactKind {
    /// The kind as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Cli => "cli",
            Self::Helper => "helper",
            Self::Desktop => "desktop",
            Self::Launcher => "launcher",
        }
    }
}

/// One signature over a manifest.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ReleaseSignature {
    /// Which key signed.
    pub key_id: String,
    /// The signature algorithm, `ed25519`.
    pub algorithm: String,
    /// The signature, base64.
    pub value: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_spec_example_parses() {
        let source = json!({
            "schema_version": 1,
            "product": "ever-fire",
            "version": "0.1.0",
            "channel": "edge",
            "sequence": 1_794_571_200_u64,
            "commit": "a1fcc0e2b3c4d5e6f708192a3b4c5d6e7f809102",
            "built_at": "2026-11-13T10:00:00.000Z",
            "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [{
                "kind": "cli",
                "target": "x86_64-unknown-linux-gnu",
                "os": "linux",
                "arch": "x86_64",
                "file": "fire-x86_64-unknown-linux-gnu",
                "bytes": 2_468_104,
                "sha256": "0000000000000000000000000000000000000000000000000000000000000000"
            }],
            "signatures": []
        });
        let manifest: ReleaseManifest = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(manifest.product, PRODUCT);
        assert_eq!(manifest.minimum_os, MinimumOs::default());
        assert!(!manifest.signed);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);
    }

    #[test]
    fn a_manifest_of_m4_reads_with_layout_one_and_writes_back_as_it_was() {
        let source = json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.1.0", "channel": "beta",
            "sequence": 3, "commit": "a1fcc0e2b3c4d5e6f708192a3b4c5d6e7f809102",
            "built_at": "2026-11-13T10:00:00.000Z", "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [], "signatures": []
        });
        let manifest: ReleaseManifest = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(manifest.layout_version, None);
        assert_eq!(manifest.layout(), 1);
        assert_eq!(serde_json::to_value(&manifest).unwrap(), source);

        let mut raised = manifest;
        raised.layout_version = Some(2);
        assert_eq!(raised.layout(), 2);
        assert_eq!(serde_json::to_value(&raised).unwrap()["layout_version"], 2);
    }

    #[test]
    fn the_launcher_is_a_kind_of_artifact() {
        assert_eq!(
            serde_json::to_value(ArtifactKind::Launcher).unwrap(),
            "launcher"
        );
        for kind in [
            ArtifactKind::Cli,
            ArtifactKind::Helper,
            ArtifactKind::Desktop,
            ArtifactKind::Launcher,
        ] {
            assert_eq!(serde_json::to_value(kind).unwrap(), kind.as_str());
        }
    }

    #[test]
    fn the_bundles_example_and_the_pointer_example_parse() {
        let source = json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.7.0-edge.1204",
            "channel": "edge", "sequence": 1204, "release_sha256": "ab".repeat(32), "signed": true,
            "bundles": [
                { "kind": "package", "format": "tar_gz", "target": "x86_64-unknown-linux-gnu",
                  "os": "linux", "arch": "x86_64",
                  "file": "ever-fire-0.7.0-edge.1204-x86_64-unknown-linux-gnu.tar.gz",
                  "bytes": 2_468_104, "sha256": "cd".repeat(32) },
                { "kind": "bundle", "format": "nsis", "target": "x86_64-pc-windows-gnullvm",
                  "os": "windows", "arch": "x86_64", "file": "Ever-Fire-0.7.0-edge.1204-x86_64-setup.exe",
                  "bytes": 0, "sha256": "ef".repeat(32) }
            ],
            "signatures": []
        });
        let bundles: BundlesManifest = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(bundles.bundles[0].format.kind(), BundleKind::Package);
        assert_eq!(bundles.bundles[1].kind, BundleKind::Bundle);
        assert_eq!(serde_json::to_value(&bundles).unwrap(), source);
        for format in [
            BundleFormat::TarGz,
            BundleFormat::Zip,
            BundleFormat::Nsis,
            BundleFormat::AppZip,
            BundleFormat::Dmg,
            BundleFormat::Appimage,
            BundleFormat::Deb,
            BundleFormat::Rpm,
        ] {
            assert_eq!(serde_json::to_value(format).unwrap(), format.as_str());
        }

        let pointer = json!({
            "schema_version": 1, "product": "ever-fire", "channel": "edge", "sequence": 1204,
            "version": "0.7.0-edge.1204", "tag": "fire-edge-1204",
            "release_sha256": "ab".repeat(32), "bundles_sha256": "cd".repeat(32)
        });
        let read: ReleasePointer = serde_json::from_value(pointer.clone()).unwrap();
        assert_eq!(read.tag, release_tag(Channel::Edge, 1204));
        assert_eq!(rolling_tag(Channel::Stable), "fire-stable");
        assert_eq!(serde_json::to_value(&read).unwrap(), pointer);
    }

    #[test]
    fn the_signed_bytes_sort_keys_drop_space_and_leave_out_the_signatures() {
        let document = json!({
            "b": [ { "z": 1, "a": "x y" } ], "a": true,
            "signatures": [ { "key_id": "k" } ]
        });
        let bytes = signed_bytes(&document).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"a":true,"b":[{"a":"x y","z":1}]}"#
        );
        // Only the top level's `signatures` is the signatures.
        let nested = json!({ "x": { "signatures": 1 } });
        assert_eq!(
            String::from_utf8(signed_bytes(&nested).unwrap()).unwrap(),
            r#"{"x":{"signatures":1}}"#
        );
    }

    #[test]
    fn there_are_six_targets_two_per_system() {
        for os in ["linux", "macos", "windows"] {
            let count = RELEASE_TARGETS.iter().filter(|(_, o, _)| *o == os).count();
            assert_eq!(count, 2, "{os}");
        }
    }
}

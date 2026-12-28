// SPDX-License-Identifier: Apache-2.0
//! Whether an installed container runtime can hand a container a vendor's cards (spec F02,
//! D-F02-74; the knowledge base's `KR-FREQ-11`): `os.container.gpu_vendors`.
//!
//! Read from files, and no program is started: a container-device specification in either of
//! the two standard places for them, whose `kind` names a vendor's cards; and a runtime of a
//! vendor's toolkit registered in Docker's own configuration file. Linux only — elsewhere Fire
//! runs no container (spec F10, D-F10-81), and the fact is `null`.
//!
//! `[]` says a runtime is there and no way was found; `null` says a place could not be read, or
//! whether a runtime is there is not known. The fact says nothing of a card's driver, which the
//! card's own facts say.

use std::io;
use std::path::{Path, PathBuf};

use fire_types::facts::UnknownReason;
use fire_types::{ContainerRuntime, GpuVendor};

/// The two standard places for container-device specifications.
const DEVICE_SPEC_FOLDERS: [&str; 2] = ["/etc/cdi", "/var/run/cdi"];

/// Docker's own configuration file, where a toolkit registers its runtime.
const DOCKER_CONFIGURATION: &str = "/etc/docker/daemon.json";

/// The files the fact is read from: the disk, or a test's fixtures.
pub trait Files {
    /// The names in `folder`. `Ok(None)`: the folder is not there.
    ///
    /// # Errors
    ///
    /// The folder is there and could not be read.
    fn names(&self, folder: &Path) -> io::Result<Option<Vec<String>>>;

    /// The text of `file`. `Ok(None)`: the file is not there.
    ///
    /// # Errors
    ///
    /// The file is there and could not be read.
    fn text(&self, file: &Path) -> io::Result<Option<String>>;
}

/// The file system as it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disk;

impl Files for Disk {
    fn names(&self, folder: &Path) -> io::Result<Option<Vec<String>>> {
        match std::fs::read_dir(folder) {
            Ok(entries) => entries
                .map(|entry| entry.map(|entry| entry.file_name().to_string_lossy().into_owned()))
                .collect::<io::Result<Vec<_>>>()
                .map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    fn text(&self, file: &Path) -> io::Result<Option<String>> {
        match std::fs::read_to_string(file) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }
}

/// The vendor whose cards a device kind names: `<vendor's domain>/gpu`. Any other kind names no
/// cards Fire plans on.
fn vendor_of_kind(kind: &str) -> Option<GpuVendor> {
    match kind.split_once('/')? {
        ("nvidia.com", "gpu") => Some(GpuVendor::Nvidia),
        ("amd.com", "gpu") => Some(GpuVendor::Amd),
        ("intel.com", "gpu") => Some(GpuVendor::Intel),
        _ => None,
    }
}

/// The `kind` a device specification states, whether it is written as JSON or as YAML: the
/// value of its first `kind` member.
fn kind_of(text: &str) -> Option<&str> {
    fn quoted(rest: &str) -> Option<&str> {
        let rest = rest.trim_start().strip_prefix(':')?.trim_start();
        let rest = rest.strip_prefix('"').unwrap_or(rest);
        let end = rest.find(['"', ',', '}', '\n', '\r', ' '])?;
        Some(&rest[..end])
    }
    if let Some(at) = text.find("\"kind\"") {
        return quoted(&text[at + "\"kind\"".len()..]);
    }
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("kind")?;
        let value = rest.trim_start().strip_prefix(':')?;
        // A YAML comment begins at a `#` after a blank and runs to the end of the line; a kind
        // holds neither, so a commented line is never read as no vendor's.
        let value = value
            .find(" #")
            .or_else(|| value.find("\t#"))
            .map_or(value, |at| &value[..at])
            .trim();
        Some(value.trim_matches(['"', '\'']))
    })
}

/// The vendors whose toolkit's runtime Docker's configuration registers: a runtime whose program
/// is a vendor's container runtime. `None`: the text is no configuration this reads.
fn vendors_of_configuration(text: &str) -> Option<Vec<GpuVendor>> {
    let document: serde_json::Value = serde_json::from_str(text).ok()?;
    let Some(runtimes) = document.get("runtimes") else {
        return Some(Vec::new());
    };
    let runtimes = runtimes.as_object()?;
    Some(
        runtimes
            .values()
            .filter_map(|runtime| runtime.get("path")?.as_str())
            .filter_map(|path| {
                let program = path.rsplit(['/', '\\']).next().unwrap_or(path);
                match program {
                    "nvidia-container-runtime" => Some(GpuVendor::Nvidia),
                    "amd-container-runtime" => Some(GpuVendor::Amd),
                    _ => None,
                }
            })
            .collect(),
    )
}

/// `os.container.gpu_vendors` from `files`, given the runtimes the probe found: the vendors in
/// the fact table's order, each once. `Err`: why it is `null` — whether a runtime is there is not
/// known, or a place could not be read or understood.
///
/// # Errors
///
/// The reason the fact is not known.
pub fn gpu_vendors(
    files: &dyn Files,
    installed: Option<&[ContainerRuntime]>,
) -> Result<Vec<GpuVendor>, UnknownReason> {
    let installed = installed.ok_or(UnknownReason::ApiFailed)?;
    if installed.is_empty() {
        return Ok(Vec::new());
    }
    let read = |error: &io::Error| {
        if error.kind() == io::ErrorKind::PermissionDenied {
            UnknownReason::PermissionDenied
        } else {
            UnknownReason::ApiFailed
        }
    };
    let mut found = Vec::new();
    for folder in DEVICE_SPEC_FOLDERS.map(PathBuf::from) {
        let Some(mut names) = files.names(&folder).map_err(|error| read(&error))? else {
            continue;
        };
        names.sort();
        for name in names {
            let specification = [".json", ".yaml", ".yml"]
                .iter()
                .any(|suffix| name.ends_with(suffix));
            if !specification {
                continue;
            }
            let Some(text) = files
                .text(&folder.join(&name))
                .map_err(|error| read(&error))?
            else {
                continue;
            };
            found.extend(kind_of(&text).and_then(vendor_of_kind));
        }
    }
    if installed.contains(&ContainerRuntime::Docker)
        && let Some(text) = files
            .text(Path::new(DOCKER_CONFIGURATION))
            .map_err(|error| read(&error))?
    {
        found.extend(vendors_of_configuration(&text).ok_or(UnknownReason::ParseFailed)?);
    }
    let mut vendors = Vec::new();
    for vendor in [GpuVendor::Nvidia, GpuVendor::Amd, GpuVendor::Intel] {
        if found.contains(&vendor) {
            vendors.push(vendor);
        }
    }
    Ok(vendors)
}

/// [`gpu_vendors`] on this system: Linux only, `NotApplicable` elsewhere.
///
/// # Errors
///
/// The reason the fact is not known.
pub fn gpu_vendors_here(
    files: &dyn Files,
    installed: Option<&[ContainerRuntime]>,
) -> Result<Vec<GpuVendor>, UnknownReason> {
    if cfg!(target_os = "linux") {
        gpu_vendors(files, installed)
    } else {
        Err(UnknownReason::NotApplicable)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    /// Fixtures: each folder's names, each file's text, and the places that cannot be read.
    #[derive(Default)]
    struct Fixtures {
        folders: BTreeMap<PathBuf, Vec<String>>,
        texts: BTreeMap<PathBuf, String>,
        refused: Vec<PathBuf>,
    }

    impl Fixtures {
        fn spec(mut self, folder: &str, name: &str, text: &str) -> Self {
            let folder = PathBuf::from(folder);
            self.texts.insert(folder.join(name), text.to_owned());
            self.folders
                .entry(folder)
                .or_default()
                .push(name.to_owned());
            self
        }

        fn configuration(mut self, text: &str) -> Self {
            self.texts
                .insert(PathBuf::from(DOCKER_CONFIGURATION), text.to_owned());
            self
        }
    }

    impl Files for Fixtures {
        fn names(&self, folder: &Path) -> io::Result<Option<Vec<String>>> {
            if self.refused.iter().any(|refused| refused == folder) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(self.folders.get(folder).cloned())
        }

        fn text(&self, file: &Path) -> io::Result<Option<String>> {
            if self.refused.iter().any(|refused| refused == file) {
                return Err(io::Error::from(io::ErrorKind::PermissionDenied));
            }
            Ok(self.texts.get(file).cloned())
        }
    }

    const DOCKER: &[ContainerRuntime] = &[ContainerRuntime::Docker];
    const PODMAN: &[ContainerRuntime] = &[ContainerRuntime::Podman];

    const ONE_VENDOR_YAML: &str =
        "---\ncdiVersion: 0.5.0\nkind: nvidia.com/gpu\ndevices:\n  - name: \"0\"\n";
    const ONE_VENDOR_JSON: &str =
        r#"{"cdiVersion":"0.6.0","kind":"intel.com/gpu","devices":[{"name":"card0"}]}"#;

    /// A-F02-62: a specification naming one vendor's cards, two vendors' — each written as YAML
    /// or JSON — and none; files that are no specification are not read.
    #[test]
    fn the_vendors_are_those_a_device_specification_names() {
        let one = Fixtures::default().spec("/etc/cdi", "nvidia.yaml", ONE_VENDOR_YAML);
        assert_eq!(gpu_vendors(&one, Some(PODMAN)), Ok(vec![GpuVendor::Nvidia]));

        let two = Fixtures::default()
            .spec("/var/run/cdi", "intel.json", ONE_VENDOR_JSON)
            .spec("/etc/cdi", "nvidia.yaml", ONE_VENDOR_YAML)
            .spec("/etc/cdi", "notes.txt", "kind: amd.com/gpu");
        assert_eq!(
            gpu_vendors(&two, Some(PODMAN)),
            Ok(vec![GpuVendor::Nvidia, GpuVendor::Intel])
        );

        // A runtime is there and no way was found: none, said as such.
        let none =
            Fixtures::default().spec("/etc/cdi", "other.yaml", "kind: example.org/accelerator\n");
        assert_eq!(gpu_vendors(&none, Some(PODMAN)), Ok(Vec::new()));
        assert_eq!(
            gpu_vendors(&Fixtures::default(), Some(PODMAN)),
            Ok(Vec::new())
        );
    }

    /// A-F02-62: Docker's configuration with and without a vendor toolkit's runtime; a
    /// configuration that does not read is `null` with its reason.
    #[test]
    fn a_toolkits_runtime_in_dockers_configuration_names_its_vendor() {
        let with = Fixtures::default().configuration(
            r#"{ "runtimes": { "nvidia": { "path": "/usr/bin/nvidia-container-runtime", "runtimeArgs": [] } } }"#,
        );
        assert_eq!(
            gpu_vendors(&with, Some(DOCKER)),
            Ok(vec![GpuVendor::Nvidia])
        );
        // Podman reads no Docker configuration.
        assert_eq!(gpu_vendors(&with, Some(PODMAN)), Ok(Vec::new()));

        let without = Fixtures::default().configuration(r#"{ "log-driver": "json-file" }"#);
        assert_eq!(gpu_vendors(&without, Some(DOCKER)), Ok(Vec::new()));

        let broken = Fixtures::default().configuration("{ runtimes: ");
        assert_eq!(
            gpu_vendors(&broken, Some(DOCKER)),
            Err(UnknownReason::ParseFailed)
        );
    }

    /// A-F02-62: a place that cannot be read is `null` with its reason; whether a runtime is
    /// there not known is `null`; no runtime is none; off Linux the fact is `null`.
    #[test]
    fn what_cannot_be_read_is_null_with_its_reason() {
        let mut refused = Fixtures::default().spec("/var/run/cdi", "a.yaml", ONE_VENDOR_YAML);
        refused.refused.push(PathBuf::from("/etc/cdi"));
        assert_eq!(
            gpu_vendors(&refused, Some(PODMAN)),
            Err(UnknownReason::PermissionDenied)
        );
        assert_eq!(
            gpu_vendors(&Fixtures::default(), None),
            Err(UnknownReason::ApiFailed)
        );
        assert_eq!(gpu_vendors(&refused, Some(&[])), Ok(Vec::new()));
        let here = gpu_vendors_here(&Fixtures::default(), Some(PODMAN));
        if cfg!(target_os = "linux") {
            assert_eq!(here, Ok(Vec::new()));
        } else {
            assert_eq!(here, Err(UnknownReason::NotApplicable));
        }
    }

    #[test]
    fn a_kind_is_read_from_json_and_from_yaml() {
        assert_eq!(kind_of(ONE_VENDOR_YAML), Some("nvidia.com/gpu"));
        assert_eq!(kind_of(ONE_VENDOR_JSON), Some("intel.com/gpu"));
        assert_eq!(kind_of("kind: 'amd.com/gpu'\n"), Some("amd.com/gpu"));
        // A comment after the value is no part of it.
        assert_eq!(
            kind_of("cdiVersion: 0.5.0\nkind: amd.com/gpu # the vendor's devices\n"),
            Some("amd.com/gpu")
        );
        assert_eq!(
            kind_of("kind: \"intel.com/gpu\"\t# quoted\n"),
            Some("intel.com/gpu")
        );
        assert_eq!(kind_of("devices: []\n"), None);
        assert_eq!(vendor_of_kind("nvidia.com/mig"), None);
    }
}

// SPDX-License-Identifier: Apache-2.0
//! Whether a shared library the system must provide is there (spec F02, D-F02-83; the knowledge
//! base's `R-K16-2`).
//!
//! Which libraries matter is the knowledge base's: the probe looks only for the file names a scan
//! specification of kind `shared-library` gives. Where it looks is the system's own: on Linux the
//! folders the dynamic loader trusts — those `/etc/ld.so.conf` names, with its `include` lines
//! followed one level, then the standard ones — and the specification's own folders. Nothing is
//! opened or loaded, and `LD_LIBRARY_PATH` is not read: Fire writes the environment an engine
//! starts with, so the system's folders are what the engine will see.
//!
//! Everything here takes its input through [`Places`] or as text, so it is tested on every system.

use std::path::{Path, PathBuf};

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::ids::KbRef;
use fire_types::inventory::LibraryScanSpec;
use fire_types::{FoundFacts, OsFamily};

use crate::collect::{Collector, FactLog};
use crate::installed::{Disk, Places};

/// What the release's `shared-library` specifications find on this machine (spec F02,
/// D-F02-83). `None` when none was given: the block is then left out, as for a profile of a
/// Fire that read no release.
pub fn found(collector: &mut Collector, specs: &[LibraryScanSpec]) -> Option<FoundFacts> {
    if specs.is_empty() {
        return None;
    }
    let family = crate::os::family();
    let mut log = FactLog::new("found");
    let facts = found_with(specs, family, &loader_folders(family), &Disk, &expand_path);
    match &facts {
        Lookup::Done { .. } => {
            log.got("libraries", Source::Api, Confidence::High);
            log.got("libraries_missing", Source::Api, Confidence::High);
        }
        Lookup::NotKnown(reason, detail) => {
            log.missing_detailed("libraries", *reason, detail);
            log.missing_detailed("libraries_missing", *reason, detail);
        }
    }
    let _ = collector.absorb(log);
    Some(match facts {
        Lookup::Done { present, missing } => FoundFacts {
            libraries: Some(present),
            libraries_missing: Some(missing),
            ..FoundFacts::default()
        },
        Lookup::NotKnown(..) => FoundFacts::default(),
    })
}

/// A specification's folder as a path: `~/…`, `{env:NAME}/…` or absolute; anything that does not
/// come out absolute is not looked in.
pub fn expand_path(entry: &str) -> Option<PathBuf> {
    let expanded = match entry
        .strip_prefix("{env:")
        .and_then(|rest| rest.split_once('}'))
    {
        Some((name, rest)) => {
            let mut path = PathBuf::from(std::env::var_os(name)?);
            path.extend(rest.split(['/', '\\']).filter(|part| !part.is_empty()));
            path
        }
        None => crate::paths::expand(entry)?,
    };
    expanded.is_absolute().then_some(expanded)
}

/// The outcome of looking for every library one system's specifications name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// Each was found or not.
    Done {
        /// The ids of the specifications whose library is there.
        present: Vec<KbRef>,
        /// The ids of those that are not.
        missing: Vec<KbRef>,
    },
    /// Not one could be answered: why.
    NotKnown(UnknownReason, &'static str),
}

/// Looks for each specification's file for `family` in `folders` and the specification's own
/// paths (spec F02, D-F02-83). A specification that names no file for this system is not looked
/// for; when none names one, nothing is known (`not_applicable`). A library that could not be
/// looked for — a folder refused — makes the whole answer unknown rather than "missing": a rule
/// reading the missing list must not be told something false.
pub fn found_with(
    specs: &[LibraryScanSpec],
    family: OsFamily,
    folders: &[PathBuf],
    places: &impl Places,
    expand: &impl Fn(&str) -> Option<PathBuf>,
) -> Lookup {
    let mut present = Vec::new();
    let mut missing = Vec::new();
    let mut applies = false;
    for spec in specs {
        let Some(file) = spec.file_for(family) else {
            continue;
        };
        applies = true;
        let mut own: Vec<PathBuf> = spec
            .paths
            .iter()
            .filter(|path| path.os == family)
            .filter_map(|path| expand(&path.path))
            .collect();
        let mut all = folders.to_vec();
        all.append(&mut own);
        match look_for(file, &all, places) {
            Ok(true) => present.push(spec.id.clone()),
            Ok(false) => missing.push(spec.id.clone()),
            Err(_) => {
                return Lookup::NotKnown(
                    UnknownReason::PermissionDenied,
                    "a folder the library is looked for in could not be read",
                );
            }
        }
    }
    if !applies {
        return Lookup::NotKnown(
            UnknownReason::NotApplicable,
            "no specification of the release names a library for this system",
        );
    }
    present.sort();
    missing.sort();
    Lookup::Done { present, missing }
}

/// The folders the system's loader looks in, on `family` (spec F02, D-F02-83).
pub fn loader_folders(family: OsFamily) -> Vec<PathBuf> {
    match family {
        OsFamily::Linux => {
            let read = |path: &Path| std::fs::read_to_string(path).ok();
            let list = |path: &Path| {
                std::fs::read_dir(path).ok().map(|entries| {
                    entries
                        .flatten()
                        .map(|entry| entry.file_name().to_string_lossy().into_owned())
                        .collect()
                })
            };
            let mut folders = read(Path::new("/etc/ld.so.conf"))
                .map(|conf| ld_so_conf_folders(&conf, &read, &list))
                .unwrap_or_default();
            let triple = format!("{}-linux-gnu", std::env::consts::ARCH);
            for folder in linux_default_folders(&triple) {
                if !folders.contains(&folder) {
                    folders.push(folder);
                }
            }
            folders
        }
        // The system folder only, never the search path (D-F02-38's rule).
        OsFamily::Windows => std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .filter(|root| root.is_absolute())
            .map(|root| vec![root.join("System32")])
            .unwrap_or_default(),
        // The system's own libraries have no file on disk; Homebrew's two folders.
        OsFamily::Macos => vec![
            PathBuf::from("/opt/homebrew/lib"),
            PathBuf::from("/usr/local/lib"),
        ],
        OsFamily::Other => Vec::new(),
    }
}

/// The folders `/etc/ld.so.conf` names, in its order, with each `include` followed one level.
///
/// `read` gives a file's text (`None`: it cannot be read) and `list` the names in a folder.
/// Comments (`#` to the end of a line) and the old `hwcap` lines are skipped; a folder is kept
/// only when it is absolute. An `include` pattern is a folder and a file name in which `*` may
/// stand for any run of characters, which is the form every distribution writes.
pub fn ld_so_conf_folders(
    conf: &str,
    read: &impl Fn(&Path) -> Option<String>,
    list: &impl Fn(&Path) -> Option<Vec<String>>,
) -> Vec<PathBuf> {
    let mut folders = Vec::new();
    for line in conf_lines(conf) {
        if let Some(pattern) = line.strip_prefix("include") {
            let pattern = pattern.trim();
            for file in included(pattern, list) {
                if let Some(text) = read(&file) {
                    for inner in conf_lines(&text) {
                        if !inner.starts_with("include") {
                            push_folder(&mut folders, inner);
                        }
                    }
                }
            }
        } else {
            push_folder(&mut folders, line);
        }
    }
    folders
}

/// The meaningful lines of a loader configuration file.
fn conf_lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .map(|line| line.split('#').next().unwrap_or_default().trim())
        .filter(|line| !line.is_empty() && !line.starts_with("hwcap"))
}

fn push_folder(folders: &mut Vec<PathBuf>, line: &str) {
    // A line may name several folders, separated by spaces, commas or colons.
    for part in line
        .split([' ', '\t', ',', ':'])
        .filter(|part| !part.is_empty())
    {
        let folder = PathBuf::from(part);
        if part.starts_with('/') && !folders.contains(&folder) {
            folders.push(folder);
        }
    }
}

/// The files an `include` pattern names, sorted as the loader's configuration tool reads them.
fn included(pattern: &str, list: &impl Fn(&Path) -> Option<Vec<String>>) -> Vec<PathBuf> {
    let path = Path::new(pattern);
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Vec::new();
    };
    let name = name.to_string_lossy();
    if !name.contains('*') {
        return vec![path.to_path_buf()];
    }
    let mut names: Vec<String> = list(folder)
        .unwrap_or_default()
        .into_iter()
        .filter(|candidate| matches_star(&name, candidate))
        .collect();
    names.sort();
    names.into_iter().map(|found| folder.join(found)).collect()
}

/// Whether `name` matches `pattern`, where `*` stands for any run of characters.
fn matches_star(pattern: &str, name: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == name;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let (Some(first), Some(last)) = (parts.first(), parts.last()) else {
        return pattern == name;
    };
    if !name.starts_with(first) || !name.ends_with(last) || name.len() < first.len() + last.len() {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for middle in &parts[1..parts.len().saturating_sub(1)] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

/// The folders the dynamic loader trusts on Linux, after the configured ones (`triple` is the
/// machine's multiarch name, `x86_64-linux-gnu`).
pub fn linux_default_folders(triple: &str) -> Vec<PathBuf> {
    vec![
        PathBuf::from(format!("/lib/{triple}")),
        PathBuf::from(format!("/usr/lib/{triple}")),
        PathBuf::from("/lib64"),
        PathBuf::from("/usr/lib64"),
        PathBuf::from("/lib"),
        PathBuf::from("/usr/lib"),
    ]
}

/// Whether a file named `file` is in any of `folders` (spec F02, D-F02-83). `Err` with
/// `permission_denied` when it was not found and some folder could not be read — that is not
/// "missing".
pub fn look_for(
    file: &str,
    folders: &[PathBuf],
    places: &impl Places,
) -> Result<bool, UnknownReason> {
    let mut unreadable = false;
    for folder in folders {
        match places.is_file(&folder.join(file)) {
            Some(true) => return Ok(true),
            Some(false) => {}
            None => unreadable = true,
        }
    }
    if unreadable {
        Err(UnknownReason::PermissionDenied)
    } else {
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn spec(id: &str, files: &[(OsFamily, &str)], paths: &[(OsFamily, &str)]) -> LibraryScanSpec {
        LibraryScanSpec {
            id: KbRef::from(id),
            library: files
                .iter()
                .map(|(os, file)| fire_types::inventory::LibraryFile {
                    os: *os,
                    file: (*file).to_owned(),
                })
                .collect(),
            paths: paths
                .iter()
                .map(|(os, path)| fire_types::inventory::LibraryPath {
                    os: *os,
                    path: (*path).to_owned(),
                })
                .collect(),
        }
    }

    fn whisper_specs() -> Vec<LibraryScanSpec> {
        vec![
            spec(
                "scan.libstdcxx",
                &[(OsFamily::Linux, "libstdc++.so.6")],
                &[],
            ),
            spec(
                "scan.libgomp",
                &[(OsFamily::Linux, "libgomp.so.1")],
                &[(OsFamily::Linux, "/opt/vendor/lib")],
            ),
        ]
    }

    #[test]
    fn the_releases_libraries_are_found_missing_or_not_known() {
        // spec F02, A-F02-71.
        let folders = linux_default_folders("x86_64-linux-gnu");
        let expand = |path: &str| Some(PathBuf::from(path));
        let places = Recorded {
            files: vec![
                PathBuf::from("/usr/lib/x86_64-linux-gnu/libstdc++.so.6"),
                PathBuf::from("/opt/vendor/lib/libgomp.so.1"),
            ],
            ..Recorded::default()
        };
        assert_eq!(
            found_with(
                &whisper_specs(),
                OsFamily::Linux,
                &folders,
                &places,
                &expand
            ),
            Lookup::Done {
                present: vec![KbRef::from("scan.libgomp"), KbRef::from("scan.libstdcxx")],
                missing: Vec::new(),
            }
        );
        // The nightly's container: neither library.
        assert_eq!(
            found_with(
                &whisper_specs(),
                OsFamily::Linux,
                &folders,
                &Recorded::default(),
                &expand
            ),
            Lookup::Done {
                present: Vec::new(),
                missing: vec![KbRef::from("scan.libgomp"), KbRef::from("scan.libstdcxx")],
            }
        );
        // Another system: no specification names a file for it.
        assert_eq!(
            found_with(&whisper_specs(), OsFamily::Windows, &[], &places, &expand),
            Lookup::NotKnown(
                UnknownReason::NotApplicable,
                "no specification of the release names a library for this system"
            )
        );
        // A folder refused: unknown, never "missing".
        let refused = Recorded {
            unreadable: vec![PathBuf::from("/usr/lib64")],
            ..Recorded::default()
        };
        assert!(matches!(
            found_with(
                &whisper_specs(),
                OsFamily::Linux,
                &folders,
                &refused,
                &expand
            ),
            Lookup::NotKnown(UnknownReason::PermissionDenied, _)
        ));
    }

    #[test]
    fn a_release_scan_item_is_a_library_only_when_its_kind_says_so() {
        let library = serde_json::json!({
            "id": "scan.libgomp", "tool": "GNU OpenMP runtime", "kind": "shared-library",
            "library": [{ "os": "linux", "file": "libgomp.so.1" }],
            "sources": [], "reviewed": "2026-11-21"
        });
        let parsed = LibraryScanSpec::from_scan_item(&library).unwrap();
        assert_eq!(parsed.file_for(OsFamily::Linux), Some("libgomp.so.1"));
        assert_eq!(parsed.file_for(OsFamily::Windows), None);
        let engine = serde_json::json!({
            "id": "scan.ollama", "kind": "engine-install", "paths": [], "layout": "plain-files"
        });
        assert_eq!(LibraryScanSpec::from_scan_item(&engine), None);
        let empty = serde_json::json!({ "id": "scan.x", "kind": "shared-library", "library": [] });
        assert_eq!(LibraryScanSpec::from_scan_item(&empty), None);
    }

    /// Files written down for a test: a path that is listed is a file, one that is listed as
    /// unreadable cannot be looked at, and every other path is not there.
    #[derive(Default)]
    struct Recorded {
        files: Vec<PathBuf>,
        unreadable: Vec<PathBuf>,
    }

    impl Places for Recorded {
        fn is_file(&self, path: &Path) -> Option<bool> {
            if self
                .unreadable
                .iter()
                .any(|folder| path.starts_with(folder))
            {
                return None;
            }
            Some(self.files.iter().any(|file| file == path))
        }
    }

    fn conf_tree() -> (BTreeMap<PathBuf, String>, BTreeMap<PathBuf, Vec<String>>) {
        let mut files = BTreeMap::new();
        files.insert(
            PathBuf::from("/etc/ld.so.conf.d/x86_64-linux-gnu.conf"),
            "# Multiarch support\n/usr/local/lib/x86_64-linux-gnu\n/lib/x86_64-linux-gnu\n/usr/lib/x86_64-linux-gnu\n".to_owned(),
        );
        files.insert(
            PathBuf::from("/etc/ld.so.conf.d/libc.conf"),
            "# libc default configuration\n/usr/local/lib\n".to_owned(),
        );
        files.insert(
            PathBuf::from("/etc/ld.so.conf.d/README"),
            "/not/a/conf\n".to_owned(),
        );
        let mut folders = BTreeMap::new();
        folders.insert(
            PathBuf::from("/etc/ld.so.conf.d"),
            vec![
                "x86_64-linux-gnu.conf".to_owned(),
                "libc.conf".to_owned(),
                "README".to_owned(),
            ],
        );
        (files, folders)
    }

    #[test]
    fn the_loaders_configuration_is_followed_one_include_deep() {
        // spec F02, A-F02-71: Ubuntu's file, as it is written.
        let (files, folders) = conf_tree();
        let read = |path: &Path| files.get(path).cloned();
        let list = |path: &Path| folders.get(path).cloned();
        let found = ld_so_conf_folders(
            "include /etc/ld.so.conf.d/*.conf\n/opt/vendor/lib # a vendor's folder\nhwcap 1 nosegneg\nrelative/lib\n",
            &read,
            &list,
        );
        assert_eq!(
            found,
            vec![
                PathBuf::from("/usr/local/lib"),
                PathBuf::from("/usr/local/lib/x86_64-linux-gnu"),
                PathBuf::from("/lib/x86_64-linux-gnu"),
                PathBuf::from("/usr/lib/x86_64-linux-gnu"),
                PathBuf::from("/opt/vendor/lib"),
            ]
        );
    }

    #[test]
    fn a_pattern_matches_by_its_stars() {
        assert!(matches_star("*.conf", "libc.conf"));
        assert!(!matches_star("*.conf", "README"));
        assert!(matches_star("libc.conf", "libc.conf"));
        assert!(matches_star("a*b*c", "aXXbYYc"));
        assert!(!matches_star("a*b*c", "aXXcYYb"));
        assert!(!matches_star("ab*ba", "aba"));
    }

    #[test]
    fn a_library_is_there_missing_or_not_known() {
        let folders = linux_default_folders("x86_64-linux-gnu");
        let places = Recorded {
            files: vec![PathBuf::from("/usr/lib/x86_64-linux-gnu/libstdc++.so.6")],
            ..Recorded::default()
        };
        assert_eq!(look_for("libstdc++.so.6", &folders, &places), Ok(true));
        assert_eq!(look_for("libgomp.so.1", &folders, &places), Ok(false));
        // A folder that cannot be looked at: not found is not "missing".
        let places = Recorded {
            unreadable: vec![PathBuf::from("/usr/lib64")],
            ..Recorded::default()
        };
        assert_eq!(
            look_for("libgomp.so.1", &folders, &places),
            Err(UnknownReason::PermissionDenied)
        );
        // Found elsewhere first, the unreadable folder does not matter.
        let places = Recorded {
            files: vec![PathBuf::from("/lib/x86_64-linux-gnu/libgomp.so.1")],
            unreadable: vec![PathBuf::from("/usr/lib64")],
        };
        assert_eq!(look_for("libgomp.so.1", &folders, &places), Ok(true));
    }
}

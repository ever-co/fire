// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask notices` (spec F20, D-F20-17): `THIRD-PARTY-NOTICES.txt`, from
//!
//! - the crates compiled into the shipped programs (`fire`, `fire-helper`, `fire-launch`): the
//!   resolved graph of `cargo metadata --locked --offline`, normal dependencies only, for each of
//!   the six release targets;
//! - the crates compiled into the desktop app (`apps/desktop`, its own workspace), the same way;
//! - the packages compiled into the pages (`apps/web` and `apps/desktop/ui`): the production
//!   dependencies `pnpm-lock.yaml` resolves for them, read from the installed `node_modules`;
//! - what no lock file names ([`BUNDLED`], [`LINKED`]): the ready-made parts a package carries
//!   beside the programs, and the runtimes the build tools link into them. Their texts are kept
//!   in `crates/xtask/bundled/`.
//!
//! For each: its name, version, licence expression and the text of every licence file its
//! package carries. A package that carries none gets the standard text of each identifier of its
//! licence, marked as such. Identical texts are written once. Nothing here opens a network
//! connection; a crate that is not in the local cache is an error that says how to fetch it.
//!
//! RC-7 (`release-check`) generates the file again and compares it with the committed one. The
//! pages' licence texts are read from `node_modules` when it is installed; when it is not, the
//! texts the committed file holds for the same name and version are used, so that a package
//! added or changed without regenerating still fails (D-F20-29).

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::Value;

/// The file, at the root.
pub(crate) const FILE: &str = "THIRD-PARTY-NOTICES.txt";

/// One Cargo workspace and the shipped programs whose graphs it holds.
#[derive(Debug, Clone)]
pub(crate) struct CargoPart {
    pub(crate) title: &'static str,
    /// The workspace's manifest, relative to the root; `None` for the root's own.
    pub(crate) manifest: Option<&'static str>,
    /// The packages of the shipped programs.
    pub(crate) roots: &'static [&'static str],
}

/// One part no lock file names: its name, version, licence and licence texts.
pub(crate) type Part = (
    &'static str,
    &'static str,
    &'static str,
    &'static [&'static str],
);

const WEBVIEW_LOADER: Part = (
    "WebView2Loader.dll",
    "1.0.3800.47",
    "BSD-3-Clause",
    &[include_str!("../bundled/webview2-loader.txt")],
);
const INSTALLER: Part = (
    "nsis",
    "3",
    "Zlib AND CPL-1.0",
    &[include_str!("../bundled/nsis.txt")],
);
const RUST_LIBRARY: Part = ("rust-standard-library", "1.99", "MIT OR Apache-2.0", &[]);

/// The ready-made parts of the desktop app's packages: the web view's loader the Windows installer
/// places, the installer's own code, and the runtime in front of each `AppImage` with the libraries
/// that are linked into it. The last four come from the Linux distribution the runtime is built on.
const BUNDLED: &[Part] = &[
    WEBVIEW_LOADER,
    INSTALLER,
    (
        "appimage-type2-runtime",
        "20251108",
        "MIT",
        &[
            include_str!("../bundled/appimage-runtime.txt"),
            include_str!("../bundled/appimage-runtime-source.txt"),
        ],
    ),
    (
        "libfuse",
        "3.15.0",
        "LGPL-2.1-only",
        &[include_str!("../bundled/libfuse-lgpl-2.1.txt")],
    ),
    (
        "squashfuse",
        "0.5.2",
        "BSD-2-Clause",
        &[include_str!("../bundled/squashfuse.txt")],
    ),
    (
        "musl",
        "alpine-3.21",
        "MIT",
        &[include_str!("../bundled/musl.txt")],
    ),
    (
        "zstd",
        "alpine-3.21",
        "BSD-3-Clause",
        &[include_str!("../bundled/zstd.txt")],
    ),
    (
        "zlib",
        "alpine-3.21",
        "Zlib",
        &[include_str!("../bundled/zlib.txt")],
    ),
    (
        "mimalloc",
        "alpine-3.21",
        "MIT",
        &[include_str!("../bundled/mimalloc.txt")],
    ),
];

/// What the build tools link into the programs. An entry without a text of its own gets the
/// standard texts of its identifiers.
const LINKED: &[Part] = &[
    RUST_LIBRARY,
    (
        "mingw-w64-runtime",
        "20261104",
        "ZPL-2.1 AND MIT AND BSD-3-Clause",
        &[include_str!("../bundled/mingw-w64-runtime.txt")],
    ),
    (
        "llvm-runtimes",
        "20261104",
        "Apache-2.0 WITH LLVM-exception",
        &[include_str!("../bundled/llvm-runtimes.txt")],
    ),
    (
        "zig-compiler-rt",
        "0.17.0",
        "MIT",
        &[include_str!("../bundled/zig.txt")],
    ),
];

/// What the file is made from.
#[derive(Debug, Clone)]
pub(crate) struct Inputs {
    pub(crate) cargo: Vec<CargoPart>,
    pub(crate) page_title: &'static str,
    /// The importers of `pnpm-lock.yaml` whose production packages are compiled into a page.
    pub(crate) importers: &'static [&'static str],
    pub(crate) targets: Vec<&'static str>,
    /// Section titles, with the parts no lock file names.
    pub(crate) parts: &'static [(&'static str, &'static [Part])],
}

impl Inputs {
    /// This repository's.
    pub(crate) fn fire() -> Self {
        Self {
            cargo: vec![
                CargoPart {
                    title: "Crates compiled into fire, fire-helper and fire-launch",
                    manifest: None,
                    roots: &["fire-cli", "fire-helper", "fire-launch"],
                },
                CargoPart {
                    title: "Crates compiled into the desktop app",
                    manifest: Some("apps/desktop/Cargo.toml"),
                    roots: &["ever-fire-desktop"],
                },
            ],
            page_title: "Packages compiled into the pages (Fire's page and the desktop app's own)",
            importers: &["apps/web", "apps/desktop/ui"],
            targets: fire_types::release::RELEASE_TARGETS
                .iter()
                .map(|(target, _, _)| *target)
                .collect(),
            parts: &[
                (
                    "Ready-made parts of the desktop app's installers and AppImages",
                    BUNDLED,
                ),
                ("Runtimes the build tools link into the programs", LINKED),
            ],
        }
    }
}

/// One third-party package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Package {
    pub(crate) name: String,
    pub(crate) version: String,
    pub(crate) licence: String,
    /// Its licence texts, normalised.
    pub(crate) texts: Vec<String>,
    /// Whether the texts are the identifiers' standard ones, the package carrying none.
    pub(crate) standard: bool,
}

/// The standard texts this tool knows, by identifier. Apache-2.0 is the repository's own
/// `LICENSE`.
fn standard_text(root: &Path, identifier: &str) -> Option<String> {
    let text = match identifier {
        "MIT" => include_str!("../licences/MIT.txt").to_owned(),
        "BSD-3-Clause" => include_str!("../licences/BSD-3-Clause.txt").to_owned(),
        "MPL-2.0" => include_str!("../licences/MPL-2.0.txt").to_owned(),
        "Apache-2.0" => std::fs::read_to_string(root.join("LICENSE")).ok()?,
        _ => return None,
    };
    Some(normalise(&text))
}

/// The identifiers of a licence expression, in order: `(MIT OR Apache-2.0) AND Unicode-3.0` →
/// `MIT`, `Apache-2.0`, `Unicode-3.0`. The old `/` form counts as `OR`.
fn identifiers(expression: &str) -> Vec<&str> {
    expression
        .split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '/'))
        .filter(|word| !word.is_empty() && !matches!(*word, "OR" | "AND" | "WITH"))
        .filter(|word| !word.ends_with("-exception"))
        .collect()
}

/// Line ends as `\n`, no trailing spaces, no blank lines at either end.
fn normalise(text: &str) -> String {
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    let start = lines.iter().position(|line| !line.is_empty()).unwrap_or(0);
    let end = lines
        .iter()
        .rposition(|line| !line.is_empty())
        .map_or(start, |end| end + 1);
    lines[start..end].join("\n")
}

/// Whether a file name is a licence file's.
fn is_licence_file(name: &str) -> bool {
    let upper = name.to_ascii_uppercase();
    [
        "LICENSE",
        "LICENCE",
        "COPYING",
        "NOTICE",
        "UNLICENSE",
        "COPYRIGHT",
    ]
    .iter()
    .any(|start| upper.starts_with(start))
}

/// The texts of the licence files in a package's folder, by file name; `extra` names one more
/// (Cargo's `license-file`).
fn licence_files(dir: &Path, extra: Option<&str>) -> Vec<String> {
    let mut names: BTreeSet<String> = std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .filter(|entry| entry.path().is_file())
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| is_licence_file(name))
                .collect()
        })
        .unwrap_or_default();
    if let Some(extra) = extra {
        names.insert(extra.to_owned());
    }
    names
        .iter()
        .filter_map(|name| std::fs::read(dir.join(name)).ok())
        .map(|bytes| normalise(&String::from_utf8_lossy(&bytes)))
        .filter(|text| !text.is_empty())
        .collect()
}

/// A package's texts: its own, or else the standard ones of its identifiers.
fn texts_or_standard(root: &Path, own: Vec<String>, licence: &str) -> (Vec<String>, bool) {
    if !own.is_empty() {
        return (own, false);
    }
    let mut standard = Vec::new();
    for identifier in identifiers(licence) {
        if let Some(text) = standard_text(root, identifier)
            && !standard.contains(&text)
        {
            standard.push(text);
        }
    }
    (standard, true)
}

fn cargo() -> PathBuf {
    std::env::var_os("CARGO").map_or_else(|| PathBuf::from("cargo"), PathBuf::from)
}

/// `cargo metadata` of one workspace for one target, offline.
fn metadata(root: &Path, part: &CargoPart, target: &str) -> Result<Value, String> {
    let mut command = Command::new(cargo());
    command.args([
        "metadata",
        "--locked",
        "--offline",
        "--format-version",
        "1",
        "--filter-platform",
        target,
    ]);
    if let Some(manifest) = part.manifest {
        command.arg("--manifest-path").arg(root.join(manifest));
    }
    let output = command
        .current_dir(root)
        .output()
        .map_err(|error| format!("cannot run cargo metadata: {error}"))?;
    if !output.status.success() {
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said
            .lines()
            .rfind(|line| !line.trim().is_empty())
            .unwrap_or("");
        return Err(format!(
            "cargo metadata --offline failed for {} ({target}): {last} — fetch the crates              first (`cargo fetch{}`)",
            part.manifest.unwrap_or("the workspace"),
            part.manifest
                .map(|manifest| format!(" --manifest-path {manifest}"))
                .unwrap_or_default()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|error| format!("cargo metadata's answer is not JSON: {error}"))
}

/// The ids of the packages the roots reach by normal dependencies, the roots included.
fn reached_from(metadata: &Value, roots: &[&str]) -> BTreeSet<String> {
    let empty = Vec::new();
    let nodes: BTreeMap<&str, &Value> = metadata["resolve"]["nodes"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter_map(|node| Some((node["id"].as_str()?, node)))
        .collect();
    let mut stack: Vec<String> = metadata["packages"]
        .as_array()
        .unwrap_or(&empty)
        .iter()
        .filter(|package| package["source"].is_null())
        .filter(|package| {
            package["name"]
                .as_str()
                .is_some_and(|name| roots.contains(&name))
        })
        .filter_map(|package| package["id"].as_str().map(str::to_owned))
        .collect();
    let mut reached = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !reached.insert(id.clone()) {
            continue;
        }
        let Some(node) = nodes.get(id.as_str()) else {
            continue;
        };
        for dependency in node["deps"].as_array().unwrap_or(&empty) {
            let normal = dependency["dep_kinds"]
                .as_array()
                .unwrap_or(&empty)
                .iter()
                .any(|kind| kind["kind"].is_null());
            if normal && let Some(pkg) = dependency["pkg"].as_str() {
                stack.push(pkg.to_owned());
            }
        }
    }
    reached
}

/// One crate of `cargo metadata`, with its licence texts.
fn crate_package(root: &Path, package: &Value) -> Package {
    let licence = package["license"]
        .as_str()
        .unwrap_or("not stated")
        .to_owned();
    let dir = package["manifest_path"]
        .as_str()
        .and_then(|path| Path::new(path).parent())
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let own = licence_files(&dir, package["license_file"].as_str());
    let (texts, standard) = texts_or_standard(root, own, &licence);
    Package {
        name: package["name"].as_str().unwrap_or_default().to_owned(),
        version: package["version"].as_str().unwrap_or_default().to_owned(),
        licence,
        texts,
        standard,
    }
}

/// The third-party crates of one workspace's shipped programs, over every target.
/// Whether a package is the repository's own, under the repository's licence. A crate kept in a
/// `vendor` folder has no source either, but it is somebody else's work and is listed.
fn is_own(package: &Value) -> bool {
    package["source"].is_null()
        && !package["manifest_path"].as_str().is_some_and(|path| {
            Path::new(path)
                .parent()
                .and_then(Path::parent)
                .is_some_and(|folder| folder.ends_with("vendor"))
        })
}

fn cargo_packages(root: &Path, part: &CargoPart, targets: &[&str]) -> Result<Vec<Package>, String> {
    let mut packages: BTreeMap<String, Value> = BTreeMap::new();
    let mut reached: BTreeSet<String> = BTreeSet::new();
    for target in targets {
        let metadata = metadata(root, part, target)?;
        for package in metadata["packages"].as_array().into_iter().flatten() {
            if let Some(id) = package["id"].as_str() {
                packages.insert(id.to_owned(), package.clone());
            }
        }
        reached.extend(reached_from(&metadata, part.roots));
    }
    let mut found: Vec<Package> = reached
        .iter()
        .filter_map(|id| packages.get(id))
        .filter(|package| !is_own(package))
        .map(|package| crate_package(root, package))
        .collect();
    found.sort();
    found.dedup();
    Ok(found)
}

/// A package `pnpm-lock.yaml` resolves, as `name` and the version with its peers
/// (`1.6.12(seroval@1.6.12)`).
type Resolved = (String, String);

/// The production packages of some importers of a `pnpm-lock.yaml`, every one reached.
pub(crate) fn lock_packages(lock: &str, importers: &[&str]) -> BTreeSet<Resolved> {
    let unquote = |text: &str| text.trim().trim_matches('\'').trim_matches('"').to_owned();
    // importers: {importer: [(name, version)]}; snapshots: {key: [(name, version)]}.
    let mut direct: Vec<Resolved> = Vec::new();
    let mut snapshots: BTreeMap<String, Vec<Resolved>> = BTreeMap::new();
    let mut section = "";
    let mut importer = String::new();
    let mut group = String::new();
    let mut name = String::new();
    let mut snapshot = String::new();
    for line in lock.lines() {
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        let text = line.trim();
        if indent == 0 {
            section = match text {
                "importers:" => "importers",
                "snapshots:" => "snapshots",
                _ => "",
            };
            continue;
        }
        let Some((key, value)) = text.split_once(':').map(|(k, v)| (unquote(k), v.trim())) else {
            continue;
        };
        // A quoted key may hold a colon of its own; keys here are names and versions, which
        // do not.
        match (section, indent) {
            ("importers", 2) => importer = key,
            ("importers" | "snapshots", 4) => group = key,
            ("importers", 6) => name = key,
            ("importers", 8)
                if key == "version"
                    && group == "dependencies"
                    && importers.contains(&importer.as_str())
                    && !value.starts_with("link:") =>
            {
                direct.push((name.clone(), unquote(value)));
            }
            ("snapshots", 2) => {
                snapshot = key;
                snapshots.entry(snapshot.clone()).or_default();
            }
            ("snapshots", 6) if group == "dependencies" || group == "optionalDependencies" => {
                snapshots
                    .entry(snapshot.clone())
                    .or_default()
                    .push((key, unquote(value)));
            }
            _ => {}
        }
    }
    let mut reached = BTreeSet::new();
    let mut stack = direct;
    while let Some(package) = stack.pop() {
        if !reached.insert(package.clone()) {
            continue;
        }
        if let Some(dependencies) = snapshots.get(&format!("{}@{}", package.0, package.1)) {
            stack.extend(dependencies.iter().cloned());
        }
    }
    reached
}

/// The production packages of some importers, as the body of the npm registry's bulk advisory
/// request: each name with its versions, without their peers (spec F20, D-F20-39). `None` when
/// the importers have no production package, so that a check over nothing cannot pass.
pub(crate) fn advisory_request(lock: &str, importers: &[&str]) -> Option<String> {
    let mut by_name: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (name, version) in lock_packages(lock, importers) {
        by_name
            .entry(name)
            .or_default()
            .insert(plain(&version).to_owned());
    }
    if by_name.is_empty() {
        return None;
    }
    serde_json::to_string(&by_name).ok()
}

/// `cargo xtask page-packages`: the body of the advisory request for the pages' production
/// packages, read from `pnpm-lock.yaml` (spec F20, D-F20-39). The pipeline sends it to the
/// registry; this command opens no connection.
pub(crate) fn page_packages_command(args: &[String]) -> Result<String, String> {
    if !args.is_empty() {
        return Err("usage: cargo xtask page-packages".to_owned());
    }
    let path = crate::checkout::workspace().join("pnpm-lock.yaml");
    let lock = std::fs::read_to_string(&path)
        .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
    advisory_request(&lock, Inputs::fire().importers)
        .ok_or_else(|| "pnpm-lock.yaml lists no production package of the pages".to_owned())
}

/// A version without its peers: `1.6.12(seroval@1.6.12)` → `1.6.12`.
fn plain(version: &str) -> &str {
    version.split('(').next().unwrap_or(version)
}

/// Where pnpm installed a package: `node_modules/.pnpm/<name>@<version>[_<peers>]/node_modules/
/// <name>`, `/` in a scoped name written `+`.
fn installed(root: &Path, name: &str, version: &str) -> Option<PathBuf> {
    let store = root.join("node_modules").join(".pnpm");
    let stem = format!("{}@{}", name.replace('/', "+"), plain(version));
    let mut dirs: Vec<String> = std::fs::read_dir(&store)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|dir| *dir == stem || dir.starts_with(&format!("{stem}_")))
        .collect();
    dirs.sort();
    let dir = store.join(dirs.first()?).join("node_modules").join(name);
    dir.join("package.json").is_file().then_some(dir)
}

/// The pages' packages, with their texts from `node_modules`, or else from the committed file.
fn page_packages(
    root: &Path,
    inputs: &Inputs,
    committed: &BTreeMap<(String, String), (String, Vec<String>, bool)>,
) -> Result<Vec<Package>, String> {
    let Ok(lock) = std::fs::read_to_string(root.join("pnpm-lock.yaml")) else {
        return Ok(Vec::new());
    };
    let mut found = Vec::new();
    let mut not_installed = Vec::new();
    let versions: BTreeSet<(String, String)> = lock_packages(&lock, inputs.importers)
        .into_iter()
        .map(|(name, version)| (name, plain(&version).to_owned()))
        .collect();
    for (name, version) in versions {
        if let Some(dir) = installed(root, &name, &version) {
            let manifest: Value = std::fs::read(dir.join("package.json"))
                .ok()
                .and_then(|bytes| serde_json::from_slice(&bytes).ok())
                .unwrap_or(Value::Null);
            let licence = manifest["license"]
                .as_str()
                .unwrap_or("not stated")
                .to_owned();
            let own = licence_files(&dir, None);
            let (texts, standard) = texts_or_standard(root, own, &licence);
            found.push(Package {
                name,
                version,
                licence,
                texts,
                standard,
            });
        } else if let Some((licence, texts, standard)) =
            committed.get(&(name.clone(), version.clone()))
        {
            found.push(Package {
                licence: licence.clone(),
                texts: texts.clone(),
                standard: *standard,
                name,
                version,
            });
        } else {
            not_installed.push(format!("{name} {version}"));
        }
    }
    if !not_installed.is_empty() {
        return Err(format!(
            "the pages' packages {} are not in {FILE} and not installed: run `pnpm install \
             --frozen-lockfile`, then `cargo xtask notices`",
            not_installed.join(", ")
        ));
    }
    found.sort();
    Ok(found)
}

const HEAD: &str = "Ever Fire - third-party notices

Ever Fire is licensed under the Apache License, Version 2.0: see LICENSE and NOTICE. The programs
it ships contain the third-party software listed below, each under its own licence. Each entry
names the licence texts it is under; the texts follow the lists, each once.

Generated by `cargo xtask notices` from Cargo.lock, apps/desktop/Cargo.lock, pnpm-lock.yaml and
the parts listed in crates/xtask/src/notices.rs. Do not edit it by hand: `cargo xtask release-check` (RC-7) fails when it differs.";

const STANDARD_NOTE: &str = " (the package carries no licence file: the standard text)";

/// The file's text.
pub(crate) fn render(sections: &[(&str, Vec<Package>)]) -> String {
    render_with_header(HEAD, sections)
}

fn render_with_header(header: &str, sections: &[(&str, Vec<Package>)]) -> String {
    let mut labels: Vec<String> = Vec::new();
    let mut out = format!("{header}\n");
    for (title, packages) in sections {
        let _ = write!(out, "\n== {title} ==\n\n");
        if packages.is_empty() {
            out.push_str("(none)\n");
        }
        for package in packages {
            let mut used = Vec::new();
            for text in &package.texts {
                let index = labels
                    .iter()
                    .position(|known| known == text)
                    .unwrap_or_else(|| {
                        labels.push(text.clone());
                        labels.len() - 1
                    });
                used.push(format!("L{}", index + 1));
            }
            let used = if used.is_empty() {
                "none".to_owned()
            } else {
                used.join(", ")
            };
            let _ = writeln!(
                out,
                "- {} {}: {}; texts {used}{}",
                package.name,
                package.version,
                package.licence,
                if package.standard { STANDARD_NOTE } else { "" }
            );
        }
    }
    out.push_str("\n== Licence texts ==\n");
    for (index, text) in labels.iter().enumerate() {
        let _ = write!(out, "\n==== L{} ====\n\n{text}\n", index + 1);
    }
    out
}

/// What the committed file says of each package of one section: `(name, version)` →
/// `(licence, texts, standard)`.
fn parse(text: &str, section: &str) -> BTreeMap<(String, String), (String, Vec<String>, bool)> {
    let mut texts: BTreeMap<String, String> = BTreeMap::new();
    if let Some((_, blocks)) = text.split_once("\n== Licence texts ==\n") {
        let mut label: Option<String> = None;
        let mut body = String::new();
        let mut finish = |label: &Option<String>, body: &mut String| {
            if let Some(label) = label {
                texts.insert(label.clone(), normalise(body));
            }
            body.clear();
        };
        for line in blocks.lines() {
            if let Some(name) = line
                .strip_prefix("==== ")
                .and_then(|rest| rest.strip_suffix(" ===="))
            {
                finish(&label, &mut body);
                label = Some(name.to_owned());
            } else {
                body.push_str(line);
                body.push('\n');
            }
        }
        finish(&label, &mut body);
    }
    let mut packages = BTreeMap::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(title) = line.strip_prefix("== ").and_then(|l| l.strip_suffix(" ==")) {
            inside = title == section;
            continue;
        }
        let Some(entry) = line.strip_prefix("- ").filter(|_| inside) else {
            continue;
        };
        let standard = entry.ends_with(STANDARD_NOTE);
        let entry = entry.strip_suffix(STANDARD_NOTE).unwrap_or(entry);
        let Some((name, rest)) = entry.split_once(' ') else {
            continue;
        };
        let Some((version, rest)) = rest.split_once(": ") else {
            continue;
        };
        let Some((licence, labels)) = rest.rsplit_once("; texts ") else {
            continue;
        };
        let bodies = labels
            .split(", ")
            .filter_map(|label| texts.get(label).cloned())
            .collect();
        packages.insert(
            (name.to_owned(), version.to_owned()),
            (licence.to_owned(), bodies, standard),
        );
    }
    packages
}

/// The entries of one section of [`Inputs::parts`].
fn part_packages(root: &Path, parts: &[Part]) -> Vec<Package> {
    parts
        .iter()
        .map(|(name, version, licence, texts)| {
            let own = texts.iter().map(|text| normalise(text)).collect();
            let (texts, standard) = texts_or_standard(root, own, licence);
            Package {
                name: (*name).to_owned(),
                version: (*version).to_owned(),
                licence: (*licence).to_owned(),
                texts,
                standard,
            }
        })
        .collect()
}

/// The file as it should be.
pub(crate) fn generate(root: &Path, inputs: &Inputs) -> Result<String, String> {
    let committed = std::fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let mut sections = Vec::new();
    for part in &inputs.cargo {
        if part
            .manifest
            .is_some_and(|manifest| !root.join(manifest).is_file())
        {
            continue;
        }
        sections.push((part.title, cargo_packages(root, part, &inputs.targets)?));
    }
    let committed_pages = parse(&committed, inputs.page_title);
    sections.push((
        inputs.page_title,
        page_packages(root, inputs, &committed_pages)?,
    ));
    for (title, parts) in inputs.parts {
        sections.push((title, part_packages(root, parts)));
    }
    Ok(render(&sections))
}

/// RC-7: the committed file is what generating it gives. `Err` holds the sentence.
pub(crate) fn check(root: &Path, inputs: &Inputs) -> Result<(), String> {
    let generated = generate(root, inputs)?;
    let Ok(committed) = std::fs::read_to_string(root.join(FILE)) else {
        return Err(format!("{FILE} is missing: run `cargo xtask notices`"));
    };
    if committed.replace("\r\n", "\n") == generated {
        return Ok(());
    }
    let added: Vec<&str> = generated
        .lines()
        .filter(|line| line.starts_with("- ") && !committed.contains(*line))
        .take(3)
        .collect();
    let mut sentence = format!("{FILE} is not what the lock files give: run `cargo xtask notices`");
    if !added.is_empty() {
        let _ = write!(
            sentence,
            " (missing, among others: {})",
            added
                .iter()
                .map(|line| line
                    .trim_start_matches("- ")
                    .split(':')
                    .next()
                    .unwrap_or(line))
                .collect::<Vec<_>>()
                .join(", ")
        );
    }
    Err(sentence)
}

/// The portable Creator has two independent Rust lock files and one page. Its
/// package travels separately from the desktop app (F23).
fn creator(root: &Path) -> Result<String, String> {
    let mut sections = Vec::new();
    for (title, manifest, roots) in [
        ("Creator CLI", "apps/creator/Cargo.toml", &["fire-usb"]),
        (
            "Creator desktop",
            "apps/creator/gui/Cargo.toml",
            &["ever-fire-usb-creator"],
        ),
    ] {
        let part = CargoPart {
            title,
            manifest: Some(manifest),
            roots,
        };
        let packages = cargo_packages(
            root,
            &part,
            &["x86_64-pc-windows-gnu", "x86_64-unknown-linux-gnu"],
        )?;
        sections.push((title, packages));
    }
    let inputs = Inputs {
        importers: &["apps/creator"],
        ..Inputs::fire()
    };
    let committed = std::fs::read_to_string(root.join(FILE)).unwrap_or_default();
    let pages = page_packages(root, &inputs, &parse(&committed, inputs.page_title))?;
    sections.push(("Creator user interface", pages));
    sections.push((
        "Windows loader and installer",
        part_packages(root, &[WEBVIEW_LOADER, INSTALLER]),
    ));
    sections.push((
        "Rust standard library",
        part_packages(root, &[RUST_LIBRARY]),
    ));
    for (title, packages) in &sections {
        if packages.is_empty() {
            return Err(format!("missing dependencies for {title}"));
        }
        for package in packages {
            if package.texts.is_empty() || package.licence == "not stated" {
                return Err(format!(
                    "missing licence for {} {}",
                    package.name, package.version
                ));
            }
        }
    }
    Ok(render_with_header(
        "Ever Fire USB Creator - third-party notices\n\nSee LICENSE.txt and NOTICE.txt for Ever Fire. Generated from the Creator CLI and\ndesktop Cargo locks, the Creator page in pnpm-lock.yaml and the bundled parts.\nThe entries for Windows apply to the Windows distribution.",
        &sections,
    ))
}

/// Stage in a new directory so an old or hand-edited file is never silently reused.
fn stage_creator(root: &Path, folder: &Path) -> Result<String, String> {
    let text = creator(root)?;
    let write = || -> std::io::Result<()> {
        let license = std::fs::read(root.join("LICENSE"))?;
        let notice = std::fs::read(root.join("NOTICE"))?;
        std::fs::create_dir(folder)?;
        std::fs::write(folder.join("LICENSE.txt"), license)?;
        std::fs::write(folder.join("NOTICE.txt"), notice)?;
        std::fs::write(folder.join(FILE), text)
    };
    write().map_err(|error| format!("cannot stage Creator notices: {error}"))?;
    Ok(format!("wrote Creator notices in {}", folder.display()))
}

/// `cargo xtask notices [--check | --creator NEW_FOLDER]`.
pub(crate) fn command(args: &[String]) -> Result<String, String> {
    let root = crate::checkout::workspace();
    let inputs = Inputs::fire();
    match args {
        [] => {
            let text = generate(&root, &inputs)?;
            std::fs::write(root.join(FILE), &text)
                .map_err(|error| format!("cannot write {FILE}: {error}"))?;
            let packages = text.lines().filter(|line| line.starts_with("- ")).count();
            Ok(format!("wrote {FILE} ({packages} packages)"))
        }
        [flag] if flag == "--check" => {
            check(&root, &inputs)?;
            Ok(format!("{FILE} is current"))
        }
        [flag, folder] if flag == "--creator" => stage_creator(&root, Path::new(folder)),
        _ => Err("usage: cargo xtask notices [--check | --creator NEW_FOLDER]".to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LOCK: &str = "lockfileVersion: '9.0'

importers:

  .:
    devDependencies:
      turbo:
        specifier: ^2
        version: 2.0.0

  apps/web:
    dependencies:
      solid-js:
        specifier: ^1.9.19
        version: 1.9.19
      '@scope/thing':
        specifier: ^1
        version: 1.0.0
    devDependencies:
      vite:
        specifier: ^8
        version: 8.0.0

packages:

  solid-js@1.9.19:
    resolution: {integrity: sha512-x}

snapshots:

  '@scope/thing@1.0.0': {}

  seroval-plugins@1.6.12(seroval@1.6.12):
    dependencies:
      seroval: 1.6.12

  seroval@1.6.12: {}

  solid-js@1.9.19:
    dependencies:
      seroval: 1.6.12
      seroval-plugins: 1.6.12(seroval@1.6.12)

  vite@8.0.0:
    dependencies:
      esbuild: 0.25.0
";

    #[test]
    fn the_lock_gives_the_production_packages_and_all_they_reach() {
        let reached: Vec<(String, String)> = lock_packages(LOCK, &["apps/web"])
            .into_iter()
            .map(|(name, version)| (name, plain(&version).to_owned()))
            .collect();
        let names: Vec<String> = reached
            .iter()
            .map(|(name, version)| format!("{name}@{version}"))
            .collect();
        assert_eq!(
            names,
            [
                "@scope/thing@1.0.0",
                "seroval@1.6.12",
                "seroval-plugins@1.6.12",
                "solid-js@1.9.19"
            ]
        );
        assert_eq!(lock_packages(LOCK, &["apps/other"]), BTreeSet::new());
    }

    /// The body the pipeline sends to the registry's advisory database (D-F20-39): every
    /// production package of the pages by name, its versions without peers, and nothing of the
    /// development tools; nothing at all is no request.
    #[test]
    fn the_advisory_request_names_the_pages_packages_and_no_tool() {
        let body = advisory_request(LOCK, &["apps/web"]).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&body).unwrap(),
            serde_json::json!({
                "@scope/thing": ["1.0.0"],
                "seroval": ["1.6.12"],
                "seroval-plugins": ["1.6.12"],
                "solid-js": ["1.9.19"],
            })
        );
        assert_eq!(advisory_request(LOCK, &["apps/other"]), None);
    }

    /// The repository's own lock names the pages' packages (the pipeline's check is never over
    /// nothing).
    #[test]
    fn the_repositorys_lock_names_the_pages_packages() {
        let body = page_packages_command(&[]).unwrap();
        assert!(body.contains("\"solid-js\""), "{body}");
        assert!(!body.contains("\"vite\""), "{body}");
    }

    #[test]
    fn a_vendored_crate_is_not_the_repositorys_own() {
        let package = |source: Value, path: &str| serde_json::json!({ "source": source, "manifest_path": path });
        let own = package(Value::Null, "/fire/apps/desktop/shell/Cargo.toml");
        let vendored = package(Value::Null, "/fire/apps/desktop/vendor/plugin/Cargo.toml");
        let registry = package(
            "registry+https://example.org".into(),
            "/r/vendor/x/Cargo.toml",
        );
        assert!(is_own(&own));
        assert!(!is_own(&vendored));
        assert!(!is_own(&registry));
    }

    #[test]
    fn identifiers_of_an_expression() {
        assert_eq!(
            identifiers("(MIT OR Apache-2.0) AND Unicode-3.0"),
            ["MIT", "Apache-2.0", "Unicode-3.0"]
        );
        assert_eq!(identifiers("MIT/Apache-2.0"), ["MIT", "Apache-2.0"]);
        assert_eq!(
            identifiers("Apache-2.0 WITH LLVM-exception OR MIT"),
            ["Apache-2.0", "MIT"]
        );
    }

    fn package(name: &str, texts: &[&str]) -> Package {
        Package {
            name: name.to_owned(),
            version: "1.0.0".to_owned(),
            licence: "MIT OR Apache-2.0".to_owned(),
            texts: texts.iter().map(|text| (*text).to_owned()).collect(),
            standard: false,
        }
    }

    #[test]
    fn a_text_is_written_once_and_the_file_reads_back() {
        let mut standard = package("bare", &["the MIT text"]);
        standard.standard = true;
        let text = render(&[
            (
                "Crates",
                vec![
                    package("a", &["text one"]),
                    package("b", &["text one", "text two"]),
                ],
            ),
            ("Pages", vec![standard, package("p", &["text two"])]),
        ]);
        assert_eq!(text.matches("text one").count(), 1);
        assert!(text.contains("- a 1.0.0: MIT OR Apache-2.0; texts L1\n"));
        assert!(text.contains("- b 1.0.0: MIT OR Apache-2.0; texts L1, L2\n"));
        assert!(text.contains(&format!(
            "- bare 1.0.0: MIT OR Apache-2.0; texts L3{STANDARD_NOTE}\n"
        )));
        let pages = parse(&text, "Pages");
        assert_eq!(
            pages[&("p".to_owned(), "1.0.0".to_owned())],
            (
                "MIT OR Apache-2.0".to_owned(),
                vec!["text two".to_owned()],
                false
            )
        );
        assert!(pages[&("bare".to_owned(), "1.0.0".to_owned())].2);
        assert!(parse(&text, "Crates").contains_key(&("a".to_owned(), "1.0.0".to_owned())));
    }

    /// A workspace with one shipped program and no third-party crate, and a page with one
    /// package installed.
    fn fixture() -> (tempfile::TempDir, Inputs) {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let write = |path: &str, text: &str| {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        write(
            "Cargo.toml",
            "[package]\nname = \"fixture-cli\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
             publish = false\n\n[workspace]\n",
        );
        write("src/main.rs", "fn main() {}\n");
        write(
            "Cargo.lock",
            "version = 4\n\n[[package]]\nname = \"fixture-cli\"\nversion = \"0.1.0\"\n",
        );
        write("LICENSE", "Apache License\nVersion 2.0\n");
        write(
            "pnpm-lock.yaml",
            "lockfileVersion: '9.0'\n\nimporters:\n\n  apps/web:\n    dependencies:\n      \
             left-pad:\n        specifier: ^1\n        version: 1.3.0\n\nsnapshots:\n\n  \
             left-pad@1.3.0: {}\n",
        );
        let package = "node_modules/.pnpm/left-pad@1.3.0/node_modules/left-pad";
        write(
            &format!("{package}/package.json"),
            "{\"name\":\"left-pad\",\"version\":\"1.3.0\",\"license\":\"WTFPL\"}",
        );
        write(&format!("{package}/LICENSE"), "Do what you want.\r\n");
        let inputs = Inputs {
            cargo: vec![CargoPart {
                title: "Crates",
                manifest: None,
                roots: &["fixture-cli"],
            }],
            page_title: "Pages",
            importers: &["apps/web"],
            targets: vec!["x86_64-unknown-linux-gnu"],
            parts: &[(
                "Parts",
                &[("loader.dll", "2", "Other", &["Keep this notice.\n"])],
            )],
        };
        (dir, inputs)
    }

    /// The version the repository pins a part at, read from the file that pins it.
    fn pinned(file: &str, before: &str) -> String {
        let text = std::fs::read_to_string(crate::checkout::workspace().join(file)).unwrap();
        let (_, rest) = text.split_once(before).unwrap();
        rest.trim_start_matches([' ', '"'])
            .split(['"', '\r', '\n'])
            .next()
            .unwrap()
            .to_owned()
    }

    fn version_of(parts: &[Part], name: &str) -> &'static str {
        parts
            .iter()
            .find(|part| part.0 == name)
            .map(|part| part.1)
            .unwrap()
    }

    #[test]
    fn the_parts_no_lock_names_are_the_ones_the_pipeline_uses() {
        // Raising one of these versions must bring its notice along.
        let ci = ".github/workflows/ci.yml";
        assert_eq!(
            version_of(BUNDLED, "appimage-type2-runtime"),
            pinned(ci, "APPIMAGE_RUNTIME_VERSION:")
        );
        assert_eq!(
            version_of(LINKED, "mingw-w64-runtime"),
            pinned(ci, "LLVM_MINGW_VERSION:")
        );
        assert_eq!(
            version_of(LINKED, "zig-compiler-rt"),
            pinned(ci, "ZIG_VERSION:")
        );
        assert_eq!(
            version_of(LINKED, "rust-standard-library"),
            pinned("rust-toolchain.toml", "channel =")
        );
        // The crate that carries `WebView2Loader.dll`: 0.39.1 holds 1.0.3800.47.
        assert_eq!(
            pinned(
                "apps/desktop/Cargo.lock",
                "name = \"webview2-com-sys\"\nversion ="
            ),
            "0.39.1"
        );
        assert_eq!(
            pinned(
                "apps/creator/gui/Cargo.lock",
                "name = \"webview2-com-sys\"\nversion ="
            ),
            "0.39.1"
        );
        assert_eq!(version_of(BUNDLED, "WebView2Loader.dll"), "1.0.3800.47");
    }

    #[test]
    fn a_package_added_without_regenerating_fails_the_check() {
        // A-F20-14, on a fixture: generated, the file is current; a package added to the lock
        // and installed, and the check fails naming it until the file is generated again.
        let (dir, inputs) = fixture();
        let root = dir.path();
        assert!(check(root, &inputs).unwrap_err().contains("is missing"));
        let text = generate(root, &inputs).unwrap();
        assert!(text.contains("== Crates ==\n\n(none)\n"));
        assert!(text.contains("- left-pad 1.3.0: WTFPL; texts L1\n"));
        assert!(text.contains("Do what you want."));
        assert!(text.contains("== Parts ==\n\n- loader.dll 2: Other; texts L2\n"));
        assert!(text.contains("Keep this notice."));
        std::fs::write(root.join(FILE), &text).unwrap();
        check(root, &inputs).unwrap();

        // Without node_modules, the committed texts stand in: still current.
        std::fs::rename(root.join("node_modules"), root.join("away")).unwrap();
        check(root, &inputs).unwrap();
        std::fs::rename(root.join("away"), root.join("node_modules")).unwrap();

        let lock = std::fs::read_to_string(root.join("pnpm-lock.yaml"))
            .unwrap()
            .replace(
                "        version: 1.3.0\n",
                "        version: 1.3.0\n      right-pad:\n        specifier: ^2\n        \
                 version: 2.0.0\n",
            );
        std::fs::write(root.join("pnpm-lock.yaml"), lock).unwrap();
        let package = root.join("node_modules/.pnpm/right-pad@2.0.0/node_modules/right-pad");
        std::fs::create_dir_all(&package).unwrap();
        std::fs::write(
            package.join("package.json"),
            "{\"name\":\"right-pad\",\"license\":\"MIT\"}",
        )
        .unwrap();
        let sentence = check(root, &inputs).unwrap_err();
        assert!(sentence.contains("right-pad 2.0.0"), "{sentence}");
        // It carries no licence file: the standard text of its identifier, marked.
        let text = generate(root, &inputs).unwrap();
        assert!(text.contains(&format!("- right-pad 2.0.0: MIT; texts L2{STANDARD_NOTE}")));
        assert!(text.contains("Permission is hereby granted"));
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own source and its own behaviour
//! (spec F02, A-F02-9, A-F02-10, A-F02-17 and D-F02-29).
//!
//! These are the tests that notice a rule being broken by someone who did not read the spec.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fire_probe::{ProbeOptions, probe};
use fire_types::ProbeDepth;
use fire_types::facts::WarningCode;

/// Every `.rs` file of the crate, with its path relative to the crate root.
fn sources() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut queue = vec![root.clone()];
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    assert!(files.len() > 10, "the crate has more than ten source files");
    files
}

/// The modules that are allowed to call outside Rust: the operating system directly (D-F02-29),
/// and a vendor's library opened at run time (`gpu/ffi/`, D-F02-38).
const FFI_MODULES: &[&str] = &["os/windows/ffi.rs", "os/unix.rs"];

/// The folder whose every file is a module that calls a vendor's library (D-F02-38).
const FFI_FOLDER: &str = "gpu/ffi/";

fn is_ffi_module(name: &str) -> bool {
    FFI_MODULES.contains(&name) || name.starts_with(FFI_FOLDER)
}

#[test]
fn unsafe_code_lives_only_in_the_two_named_modules() {
    for (name, text) in sources() {
        if is_ffi_module(&name) {
            assert!(
                text.contains("#![allow(unsafe_code)]"),
                "{name} is an interface module and must say so at the top"
            );
            assert!(
                text.matches("// SAFETY:").count() >= 3,
                "{name} must give a reason at every call"
            );
            continue;
        }
        // Production code may not call the operating system directly at all. A test may touch
        // an environment variable, which the standard library calls unsafe for its own reasons;
        // it says so with an allow of its own.
        let (production, tests) = text
            .split_once("#[cfg(test)]")
            .unwrap_or((text.as_str(), ""));
        assert!(
            !production.contains("unsafe {"),
            "{name} calls the operating system directly; that belongs in one of {FFI_MODULES:?} \
             or under {FFI_FOLDER}"
        );
        assert!(
            !tests.contains("unsafe {") || tests.contains("#[allow(unsafe_code)]"),
            "{name}'s tests use unsafe without saying why"
        );
    }
}

/// Spec F02, D-F02-38: the NVIDIA wrapper's own opening takes a bare name, which Windows looks
/// for in folders a driver does not install to.
#[test]
fn the_nvidia_library_is_opened_in_one_place() {
    for (name, text) in sources() {
        assert!(
            !text.contains("Nvml::init"),
            "{name} opens the NVIDIA library by the wrapper's bare name; `gpu::nvml::open` knows \
             where its driver installs it"
        );
        assert!(
            name == "gpu/nvml.rs" || !text.contains("Nvml::builder"),
            "{name} opens the NVIDIA library; only `gpu::nvml::open` does"
        );
    }
}

#[test]
fn the_thirty_two_bit_adapter_memory_field_appears_nowhere() {
    for (name, text) in sources() {
        assert!(
            !text.contains("AdapterRAM"),
            "{name} reads the 32-bit adapter-memory field, which is wrong at and above 4 GiB \
             (spec F02, D-F02-15)"
        );
    }
}

#[test]
fn the_warning_codes_are_exactly_the_ones_the_spec_lists() {
    // Spec F02, D-F02-9. A code added here without the spec changing is the bug this catches.
    let expected: BTreeSet<&str> = [
        "ON_BATTERY",
        "BATTERY_SAVER_ON",
        "THERMAL_THROTTLING",
        "DISPLAY_ADAPTER_IGNORED",
        "GPU_DRIVES_DISPLAY",
        "PCIE_LINK_BELOW_MAX",
        "DRIVER_LIBRARY_MISMATCH",
        "DRIVER_NOT_LOADED",
        "HYPERVISOR_PRESENT",
        "INSIDE_VM",
        "INSIDE_CONTAINER",
        "INSIDE_WSL",
        "RUNNING_TRANSLATED",
        "MEMORY_LIMITED_BY_CGROUP",
        "MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL",
        "MODEL_STORE_UNREADABLE",
        "METERED_NETWORK",
        "OFFLINE",
        "DEVICE_ID_NOT_STABLE",
        "PROBE_READER_TIMED_OUT",
        "PROBE_BUDGET_EXCEEDED",
    ]
    .into_iter()
    .collect();

    for code in &expected {
        let value: WarningCode = serde_json::from_value(serde_json::json!(code))
            .unwrap_or_else(|_| panic!("{code} is in the spec and not in the type"));
        assert_eq!(
            serde_json::to_value(value).unwrap(),
            serde_json::json!(code)
        );
    }
    // A verdict about a driver needs a minimum version, which is knowledge-base data, so none of
    // these may ever become a code of the probe's own (spec F02, D-F02-32).
    for verdict in [
        "DRIVER_TOO_OLD",
        "DRIVER_TOO_OLD_FOR_CUDA13",
        "DRIVER_BELOW_OLLAMA_MIN",
    ] {
        assert!(
            serde_json::from_value::<WarningCode>(serde_json::json!(verdict)).is_err(),
            "{verdict} is a decision, and decisions live in the knowledge base"
        );
    }
}

#[test]
fn a_fast_probe_writes_nothing_and_a_full_one_leaves_nothing_behind() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    std::fs::create_dir_all(state.join("tmp")).unwrap();
    let before = tree(&state);

    let fast = ProbeOptions::new("0.0.0-test").with_folders(Some(state.clone()), None);
    probe(&fast).unwrap();
    assert_eq!(tree(&state), before, "a fast probe writes nothing at all");

    let full = ProbeOptions::new("0.0.0-test")
        .with_depth(ProbeDepth::Full)
        .with_folders(Some(state.clone()), None);
    probe(&full).unwrap();
    assert_eq!(
        tree(&state),
        before,
        "a full probe must remove the one file it is allowed to write"
    );
}

/// Resolves one of the dotted paths a missing fact names, for example `os.kernel` or
/// `storage[0].seq_read_mbps`.
///
/// `None` means the path names nothing in the document: a few entries describe a step rather than
/// a field, such as `measurements[<device>]`, and those are not fields to check.
fn field<'a>(document: &'a serde_json::Value, path: &str) -> Option<&'a serde_json::Value> {
    let mut here = document;
    for part in path.split('.') {
        let (name, index) = match part.split_once('[') {
            Some((name, rest)) => (name, Some(rest.trim_end_matches(']'))),
            None => (part, None),
        };
        here = here.get(name)?;
        if let Some(index) = index {
            here = here.get(index.parse::<usize>().ok()?)?;
        }
    }
    Some(here)
}

#[test]
fn a_fact_the_document_answers_is_never_also_listed_as_missing() {
    // The facts pass runs at every depth and marks the measured fields as not measured, which is
    // the truth at `fast` depth. A `full` probe then measures some of them, and the entries it
    // answered have to be gone: a document that carries a value and still calls the field missing
    // says both things at once (A-F02-3).
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    std::fs::create_dir_all(state.join("tmp")).unwrap();
    let options = ProbeOptions::new("0.0.0-test")
        .with_depth(ProbeDepth::Full)
        .with_folders(Some(state), None);
    let profile = probe(&options).unwrap();

    let measured = profile.memory.measured_bandwidth_gbps.is_some()
        || profile
            .storage
            .iter()
            .any(|volume| volume.seq_read_mbps.is_some());
    assert!(
        measured,
        "a full probe on the machine running this test measured nothing at all, so this test \
         would pass without checking anything"
    );

    let document = serde_json::to_value(&profile).unwrap();
    for missing in &profile.unknown {
        let Some(value) = field(&document, &missing.fact) else {
            continue;
        };
        // Not every field can be `null`. A list says "could not be filled" by being empty, as
        // `os.wsl.guests` does on a machine with no subsystem, and an enumeration says it with
        // its own `unknown` member, as `storage[].bus` does. What must never appear here is a
        // real answer.
        let empty = match value {
            serde_json::Value::Null => true,
            serde_json::Value::Array(items) => items.is_empty(),
            serde_json::Value::Object(fields) => fields.is_empty(),
            serde_json::Value::String(text) => text.is_empty() || text == "unknown",
            _ => false,
        };
        assert!(
            empty,
            "`{}` is listed as missing ({:?}) and yet the document answers it with {value}",
            missing.fact, missing.reason
        );
    }
}

#[test]
fn the_probe_holds_no_threshold_but_the_one_the_architecture_asks_for() {
    // The crate's own sources, searched for the shapes a threshold takes. The bandwidth ratio of
    // Q-F02-4 is named, and it is the only one.
    let allowed = ["HALF_OF_THEORETICAL"];
    for (name, text) in sources() {
        for word in ["MINIMUM_", "MIN_VERSION", "_THRESHOLD", "TIER_", "ENOUGH"] {
            assert!(
                !text.contains(word),
                "{name} holds `{word}`, which sounds like a decision the knowledge base owns"
            );
        }
        if name == "measure/mod.rs" {
            assert!(text.contains(allowed[0]));
        }
    }
}

#[test]
fn the_probe_is_optimised_in_every_profile() {
    // The measuring loops time the build when the optimiser is off (D-F02-33), so the workspace
    // must optimise this crate in the development profile too. The section is read from the
    // workspace's own manifest: removing it, or lowering the level, fails here.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let text = std::fs::read_to_string(&manifest).unwrap();
    let section = text
        .split("[profile.dev.package.fire-probe]")
        .nth(1)
        .expect("the workspace manifest optimises fire-probe in the development profile");
    // The section ends where the next table begins.
    let section = section.split("\n[").next().unwrap();
    let level = section
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .find_map(|line| line.trim().strip_prefix("opt-level"))
        .expect("the section states an optimisation level");
    assert_eq!(level.trim().trim_start_matches('=').trim(), "3");
}

fn tree(root: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut queue = vec![root.to_path_buf()];
    while let Some(folder) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            found.insert(path.to_string_lossy().into_owned());
            if path.is_dir() {
                queue.push(path);
            }
        }
    }
    found
}

// ── the portable system-information library is not for macOS (D-F02-34) ──────

/// Whether a condition keeps an item out of a macOS build: it is Windows, Linux, or both, and
/// nothing else.
fn excludes_macos(condition: &str) -> bool {
    let inner = condition
        .trim()
        .strip_prefix("any(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(condition.trim());
    !inner.is_empty()
        && inner.split(',').map(str::trim).all(|part| {
            [
                "windows",
                r#"target_os = "windows""#,
                r#"target_os = "linux""#,
            ]
            .contains(&part)
        })
}

/// The condition of the item a line is in: the `#[cfg(..)]` among the attributes right above
/// the nearest item that begins at the left margin at or above the line.
fn condition_of_item(lines: &[&str], at: usize) -> Option<String> {
    let starts_an_item = |line: &str| {
        [
            "pub fn ",
            "fn ",
            "pub(crate) fn ",
            "pub const ",
            "const ",
            "pub static ",
            "static ",
        ]
        .iter()
        .any(|start| line.starts_with(start))
    };
    let item = (0..=at).rev().find(|line| starts_an_item(lines[*line]))?;
    (0..item)
        .rev()
        .take_while(|line| lines[*line].starts_with("#[") || lines[*line].starts_with("///"))
        .find_map(|line| {
            lines[line]
                .strip_prefix("#[cfg(")
                .and_then(|rest| rest.strip_suffix(")]"))
                .map(str::to_owned)
        })
}

#[test]
fn the_system_information_library_is_named_only_where_macos_is_not_built() {
    // The rule in the sources: every name of the library is in a module compiled for Windows
    // alone, or in an item whose condition is Windows, Linux or both.
    let windows_only = |name: &str| name == "os/windows.rs" || name.starts_with("os/windows/");
    let mut named = 0;
    for (name, text) in sources() {
        let lines: Vec<&str> = text.lines().collect();
        for (at, line) in lines.iter().enumerate() {
            let code = line.split_once("//").map_or(*line, |(code, _)| code);
            if !code.contains("sysinfo::") {
                continue;
            }
            named += 1;
            if windows_only(&name) {
                continue;
            }
            let condition = condition_of_item(&lines, at);
            assert!(
                condition.as_deref().is_some_and(excludes_macos),
                "{name}:{} names the system-information library in an item that is built for \
                 macOS (its condition: {condition:?}). On macOS that library needs Apple's \
                 frameworks, which cannot be linked when Fire is cross-built (spec F02, \
                 D-F02-34)",
                at + 1
            );
        }
    }
    assert!(
        named >= 3,
        "the probe uses the library on Windows and Linux; saw {named} uses"
    );

    // The rule in the manifest, which is what makes a use on macOS fail to compile: the
    // library is a dependency for Windows and Linux only.
    let manifest =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .unwrap();
    let mut table = "";
    let mut tables = Vec::new();
    for line in manifest.lines() {
        if line.starts_with('[') {
            table = line;
        } else if line.starts_with("sysinfo") {
            tables.push(table);
        }
    }
    assert_eq!(
        tables,
        [r#"[target.'cfg(any(target_os = "windows", target_os = "linux"))'.dependencies]"#],
        "the system-information library is a dependency for Windows and Linux only"
    );
    // And the module that is Windows-only is declared so.
    let os = sources()
        .into_iter()
        .find(|(name, _)| name == "os/mod.rs")
        .unwrap()
        .1;
    assert!(os.contains("#[cfg(windows)]\npub mod windows;"));
}

#[test]
fn the_condition_that_keeps_macos_out_is_read_strictly() {
    for kept_out in [
        "windows",
        r#"target_os = "linux""#,
        r#"any(windows, target_os = "linux")"#,
        r#"any(target_os = "windows", target_os = "linux")"#,
    ] {
        assert!(excludes_macos(kept_out), "{kept_out}");
    }
    for built in [
        "unix",
        r#"target_os = "macos""#,
        r#"any(windows, target_os = "macos")"#,
        r#"not(target_os = "linux")"#,
        "any(windows, unix)",
        "test",
        "",
    ] {
        assert!(!excludes_macos(built), "{built}");
    }
    // An item with no condition is built everywhere.
    let lines = [
        "/// A reader.",
        "pub fn reader() {",
        "    sysinfo::System::new();",
        "}",
    ];
    assert_eq!(condition_of_item(&lines, 2), None);
    let lines = [
        "#[cfg(windows)]",
        "/// A reader.",
        "pub fn reader() {",
        "    x();",
        "}",
    ];
    assert_eq!(condition_of_item(&lines, 3).as_deref(), Some("windows"));
}

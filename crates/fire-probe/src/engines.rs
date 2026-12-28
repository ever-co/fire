// SPDX-License-Identifier: Apache-2.0
//! Engines already on the machine (spec F02, D-F02-22).
//!
//! The probe looks for the executables the scan specification names, on the search path, and
//! for the places the release's specification names for this system (spec F02, D-F02-73). It
//! does **not** ask an engine's endpoint whether it is running: that would give this crate a
//! network client, and the fact is worth less than the dependency (Q-F02-9). It says the
//! address the specification's `liveness` names — on the loopback address only — and its
//! caller asks; `running` is `null` until then.

use std::path::{Path, PathBuf};

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{EngineInventory, EngineManagedBy, EngineScanSpec};

use crate::collect::{Collector, FactLog};

/// Looks for one engine.
pub fn look_for(collector: &mut Collector, index: usize, spec: &EngineScanSpec) -> EngineInventory {
    look_for_with(collector, index, spec, &|name| std::env::var_os(name))
}

/// [`look_for`], reading the environment through `env`.
pub fn look_for_with(
    collector: &mut Collector,
    index: usize,
    spec: &EngineScanSpec,
    env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
) -> EngineInventory {
    let mut log = FactLog::new(format!("engines[{index}]"));
    let family = crate::os::family();
    let places: Vec<&str> = spec
        .per_system
        .iter()
        .filter(|place| place.os == family)
        .map(|place| place.path.as_str())
        .collect();
    for name in crate::models::unset_places(&places, env) {
        log.missing_detailed(
            "places",
            UnknownReason::NotApplicable,
            &format!(
                "PLACE_VARIABLE_UNSET: `{name}` is not set, so the place under it is not looked in"
            ),
        );
    }
    let found = spec
        .executables
        .iter()
        .find_map(|name| on_search_path(name))
        .or_else(|| {
            spec.per_system
                .iter()
                .filter(|place| place.os == family)
                .filter_map(|place| crate::libraries::expand_path(&place.path))
                .find(|path| path.exists())
        });
    // The first probe's address: where the install answers by default (KR-S5-3). Its caller
    // tries the others when that one does not answer, and writes the one that did.
    let answers_at = spec
        .liveness
        .first()
        .map(|liveness| spec.liveness_address(liveness.port, env));

    let mut engine = EngineInventory {
        id: spec.id.clone(),
        label: spec.label.clone(),
        installed: found.is_some(),
        running: None,
        version: None,
        endpoint: match &answers_at {
            Some(Ok(address)) => Some(address.clone()),
            Some(Err(_)) => None,
            None => spec.endpoints.first().cloned(),
        },
        path: found.as_deref().map(crate::paths::stored),
        // Whether Fire supervises it is settled by Fire's own records, not by the probe.
        managed_by: if found.is_some() {
            EngineManagedBy::Other
        } else {
            EngineManagedBy::None
        },
        sources: fire_types::Provenance::new(),
    };
    log.got("id", Source::Derived, Confidence::High);
    log.got("installed", Source::Api, Confidence::High);
    log.got("managed_by", Source::Derived, Confidence::Low);
    if engine.path.is_some() {
        log.got("path", Source::Api, Confidence::High);
    } else {
        log.missing("path", UnknownReason::FileAbsent);
    }
    match (&answers_at, engine.endpoint.is_some()) {
        // Another host: never asked, and said so (spec F02, D-F02-73).
        (Some(Err(why)), _) => {
            log.missing_detailed("endpoint", UnknownReason::NotApplicable, why);
        }
        (_, true) => log.got("endpoint", Source::KbTable, Confidence::High),
        (_, false) => log.missing("endpoint", UnknownReason::NotApplicable),
    }
    // Reading a version means running the program, which a read-only probe does not do.
    log.missing("version", UnknownReason::NotImplementedOnPlatform);
    log.missing("running", UnknownReason::NotImplementedOnPlatform);

    engine.sources = collector.absorb(log);
    engine
}

/// Where an executable of this name is, if it is on the search path.
fn on_search_path(name: &str) -> Option<PathBuf> {
    if name.contains(['/', '\\']) {
        let path = crate::paths::expand(name)?;
        return path.is_file().then_some(path);
    }
    let path = std::env::var_os("PATH")?;
    for folder in std::env::split_paths(&path) {
        for candidate in candidates(&folder, name) {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// The names one executable can have on this platform.
fn candidates(folder: &Path, name: &str) -> Vec<PathBuf> {
    if cfg!(windows) {
        ["exe", "cmd", "bat", "com"]
            .iter()
            .map(|extension| folder.join(format!("{name}.{extension}")))
            .chain(std::iter::once(folder.join(name)))
            .collect()
    } else {
        vec![folder.join(name)]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_that_is_not_installed_is_reported_as_absent_and_not_as_an_error() {
        let mut collector = Collector::new();
        let engine = look_for(
            &mut collector,
            0,
            &EngineScanSpec::new("engine.absent", &["no-such-engine-xyzzy"]),
        );
        assert!(!engine.installed);
        assert_eq!(engine.managed_by, EngineManagedBy::None);
        assert_eq!(engine.path, None);
        assert_eq!(engine.running, None);
    }

    #[test]
    fn the_endpoint_is_carried_and_never_contacted() {
        let mut collector = Collector::new();
        let engine = look_for(
            &mut collector,
            0,
            &EngineScanSpec::new("engine.example", &["nothing-here"])
                .with_endpoints(&["http://127.0.0.1:1/health"]),
        );
        assert_eq!(
            engine.endpoint.as_deref(),
            Some("http://127.0.0.1:1/health")
        );
        assert_eq!(engine.running, None);
        let (unknown, _) = collector.finish();
        assert!(unknown.iter().any(|fact| fact.fact == "engines[0].running"));
    }

    /// A-F02-73 (D-F02-73): an install found at a place the release names for this system, and
    /// the loopback address its liveness is asked on — its port, or an override's when that is
    /// the loopback address or every address; another host is never asked, and said so.
    #[test]
    fn an_install_at_a_release_place_answers_where_its_liveness_says() {
        let folder = tempfile::tempdir().unwrap();
        let place = folder.path().join("Example");
        std::fs::create_dir(&place).unwrap();
        let mut spec = EngineScanSpec::new("scan.example", &[]);
        spec.per_system = vec![
            fire_types::inventory::LibraryPath {
                os: crate::os::family(),
                path: place.to_string_lossy().into_owned(),
            },
            fire_types::inventory::LibraryPath {
                os: fire_types::OsFamily::Other,
                path: "/nowhere".to_owned(),
            },
        ];
        spec.env_overrides = vec!["EXAMPLE_HOST".to_owned()];
        spec.liveness = vec![fire_types::inventory::LivenessSpec {
            port: 11434,
            method: "GET".to_owned(),
            path: "/api/version".to_owned(),
        }];
        let looked = |value: Option<&str>| {
            let mut collector = Collector::new();
            let value = value.map(std::ffi::OsString::from);
            let engine = look_for_with(&mut collector, 0, &spec, &|_| value.clone());
            (engine, collector.finish().0)
        };
        let (engine, _) = looked(None);
        assert!(engine.installed);
        assert_eq!(engine.managed_by, EngineManagedBy::Other);
        assert_eq!(engine.endpoint.as_deref(), Some("127.0.0.1:11434"));
        assert_eq!(engine.running, None, "the probe asks nothing");
        for (value, address) in [
            ("127.0.0.1:9999", "127.0.0.1:9999"),
            ("http://localhost:8000", "127.0.0.1:8000"),
            ("0.0.0.0:11500", "127.0.0.1:11500"),
            ("0.0.0.0", "127.0.0.1:11434"),
            ("[::1]:7000", "[::1]:7000"),
        ] {
            assert_eq!(
                looked(Some(value)).0.endpoint.as_deref(),
                Some(address),
                "{value}"
            );
        }
        let (engine, unknown) = looked(Some("192.0.2.10:11434"));
        assert_eq!(engine.endpoint, None);
        assert!(unknown.iter().any(|fact| {
            fact.fact == "engines[0].endpoint"
                && fact
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.contains("LIVENESS_NOT_ASKED"))
        }));
        // Nothing at the place: not installed.
        std::fs::remove_dir(&place).unwrap();
        assert!(!looked(None).0.installed);
    }

    #[test]
    fn an_executable_that_exists_is_found_on_the_search_path() {
        // Every platform has at least one program the search path can resolve.
        let name = if cfg!(windows) { "cmd" } else { "sh" };
        let mut collector = Collector::new();
        let engine = look_for(
            &mut collector,
            0,
            &EngineScanSpec::new("engine.shell", &[name]),
        );
        assert!(engine.installed, "{name} should be on the search path");
        assert!(engine.path.is_some());
        assert_eq!(engine.managed_by, EngineManagedBy::Other);
    }
}

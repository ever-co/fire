// SPDX-License-Identifier: Apache-2.0
//! Running a scan specification (spec F02, D-F02-22).
//!
//! The probe holds no path and no engine name of its own. Everything it looks for comes from the
//! [`ScanSpec`] the caller passes, which the knowledge-base client (F03) will fill from the signed
//! bundle. Until that exists, [`builtin_fallback`] is the bridge, and the profile records
//! `scan_spec_source: fallback` so that nobody mistakes it for knowledge (Q-F02-6).

use fire_types::{
    EngineInventory, EngineScanSpec, ModelStore, ScanSpec, ScanSpecSource, StoreLayout,
    StoreScanSpec,
};

use crate::collect::Collector;

/// Reads every store and looks for every engine the specification names.
pub fn run(collector: &mut Collector, spec: &ScanSpec) -> (Vec<EngineInventory>, Vec<ModelStore>) {
    let engines = spec
        .engines
        .iter()
        .enumerate()
        .map(|(index, engine)| crate::engines::look_for(collector, index, engine))
        .collect();
    let stores = spec
        .stores
        .iter()
        .enumerate()
        .map(|(index, store)| crate::models::scan_store(collector, index, store))
        .collect();
    (engines, stores)
}

/// The bridge list, used until the knowledge-base client supplies the real one.
///
/// **This is the one place in the crate that names a location**, and it is a bridge, not
/// knowledge: where engines and stores live is knowledge-base data (knowledge-base design §4.11),
/// and only these were confirmed. It exists so that `fire probe` is useful on a developer's
/// machine before F03 lands, and it is deleted the day the knowledge base supplies the list.
pub fn builtin_fallback() -> ScanSpec {
    ScanSpec {
        // Which libraries matter is the release's to say; the fallback names none (D-F02-83).
        libraries: Vec::new(),
        skipped: Vec::new(),
        stores: vec![
            StoreScanSpec::new(
                "store.ollama",
                StoreLayout::ContentAddressed,
                &[
                    "~/.ollama/models",
                    "/usr/share/ollama/.ollama/models",
                    "/var/lib/ollama/.ollama/models",
                ],
            )
            .with_env_overrides(&["OLLAMA_MODELS"])
            .with_label("Ollama"),
            StoreScanSpec::new(
                "store.hugging-face-cache",
                StoreLayout::HubCache,
                &["~/.cache/huggingface/hub"],
            )
            .with_env_overrides(&["HF_HUB_CACHE", "HF_HOME/hub"])
            .with_label("Hugging Face cache"),
            StoreScanSpec::new(
                "store.lm-studio",
                StoreLayout::PublisherTree,
                &["~/.lmstudio/models", "~/.cache/lm-studio/models"],
            )
            .with_label("LM Studio"),
            StoreScanSpec::new(
                "store.llama-cpp-cache",
                StoreLayout::FlatFiles,
                &["~/.cache/llama.cpp", "~/Library/Caches/llama.cpp"],
            )
            .with_env_overrides(&["LLAMA_CACHE"])
            .with_label("llama.cpp cache"),
        ],
        engines: vec![
            EngineScanSpec::new("engine.ollama", &["ollama"])
                .with_endpoints(&["http://127.0.0.1:11434/api/version"])
                .with_label("Ollama"),
            EngineScanSpec::new("engine.llama-cpp", &["llama-server", "llama-cli"])
                .with_endpoints(&["http://127.0.0.1:8080/health"])
                .with_label("llama.cpp"),
            EngineScanSpec::new("engine.lm-studio", &["lms"])
                .with_endpoints(&["http://127.0.0.1:1234/v1/models"])
                .with_label("LM Studio"),
            EngineScanSpec::new("engine.vllm", &["vllm"]).with_label("vLLM"),
        ],
        source: ScanSpecSource::Fallback,
    }
}

/// Notes in `unknown[]` each item of the release's scan the reader left out, with why (spec F02,
/// D-F02-73): `scan[<id>]`, its reason beginning with `SCAN_LAYOUT_UNKNOWN` or
/// `SCAN_ITEM_UNREADABLE`. The other items are read all the same.
pub fn note_skipped(collector: &mut Collector, spec: &ScanSpec) {
    for skipped in &spec.skipped {
        let mut log = crate::collect::FactLog::new(format!("scan[{}]", skipped.id));
        log.missing_detailed(
            "item",
            fire_types::facts::UnknownReason::NotApplicable,
            &skipped.reason,
        );
        let _ = collector.absorb(log);
    }
}

/// What the release's own specifications found, beside the libraries (spec F03, D-F03-51): the
/// ids of its `engine-install` items whose install is here, and of its `model-store` items whose
/// store is here. A bridge entry has no id a predicate could name, so it is never listed. Both
/// lists are absent when the release names no item of that kind; whether an install answers is
/// its caller's to add (`answering`).
#[must_use]
pub fn found_by_the_release(
    libraries: Option<fire_types::FoundFacts>,
    scan: &ScanSpec,
    engines: &[EngineInventory],
    stores: &[ModelStore],
) -> Option<fire_types::FoundFacts> {
    let release_installs: Vec<&EngineScanSpec> = scan
        .engines
        .iter()
        .filter(|spec| !spec.per_system.is_empty())
        .collect();
    let release_stores: Vec<&StoreScanSpec> = scan
        .stores
        .iter()
        .filter(|spec| !spec.per_system.is_empty())
        .collect();
    if release_installs.is_empty() && release_stores.is_empty() {
        return libraries;
    }
    let mut found = libraries.unwrap_or_default();
    if !release_installs.is_empty() {
        found.installs = Some(
            engines
                .iter()
                .filter(|engine| {
                    engine.installed && release_installs.iter().any(|spec| spec.id == engine.id)
                })
                .map(|engine| engine.id.clone())
                .collect(),
        );
    }
    if !release_stores.is_empty() {
        found.stores = Some(
            stores
                .iter()
                .filter(|store| {
                    store.exists && release_stores.iter().any(|spec| spec.kind == store.kind)
                })
                .map(|store| store.kind.clone())
                .collect(),
        );
    }
    Some(found)
}

/// Writes which of the release's installs answered (spec F03, D-F03-51), from the ids the
/// caller's liveness requests were sent to (`asked`) and those that answered: `answering` is
/// kept a subset of `installs`, and is not written when no install of the release's was looked
/// for or none of them was asked — an install on another host is never asked, and "not asked"
/// is not "no answer". It is a fact of the moment the request was made; a plan that rests on it
/// is checked again when the instance starts (F10, D-F10-130).
pub fn answered(
    found: &mut Option<fire_types::FoundFacts>,
    asked: &[fire_types::KbRef],
    answering: Vec<fire_types::KbRef>,
) {
    if let Some(found) = found.as_mut()
        && let Some(installs) = &found.installs
        && installs.iter().any(|id| asked.contains(id))
    {
        found.answering = Some(
            answering
                .into_iter()
                .filter(|id| installs.contains(id))
                .collect(),
        );
    }
}

/// The release's scan with the bridge list beside it (spec F02, D-F02-73): a store or an install of
/// the bridge list is dropped only where the release has an item for the same one, and the
/// release's item is then read in its place. Until the release names every one of them, a synced
/// machine finds no less than one that is not synced.
///
/// - A release store covers a bridge store when both are read in the same layout and the
///   release's item names one of the bridge store's paths for some system, or one of its
///   override variables.
/// - A release install covers a bridge install when one of its places, for some system, ends in
///   a name that is one of the bridge install's programs (a folder, a program file, or an
///   application bundle of that name).
#[must_use]
pub fn beside_the_bridge(release: ScanSpec) -> ScanSpec {
    let bridge = builtin_fallback();
    let mut stores = release.stores;
    let kept_stores: Vec<StoreScanSpec> = bridge
        .stores
        .into_iter()
        .filter(|old| !stores.iter().any(|new| covers_store(new, old)))
        .collect();
    stores.extend(kept_stores);
    let mut engines = release.engines;
    let kept_engines: Vec<EngineScanSpec> = bridge
        .engines
        .into_iter()
        .filter(|old| !engines.iter().any(|new| covers_install(new, old)))
        .collect();
    engines.extend(kept_engines);
    ScanSpec {
        stores,
        engines,
        libraries: release.libraries,
        source: release.source,
        skipped: release.skipped,
    }
}

/// Whether the release's store `new` is the bridge store `old`: the same layout, and one of
/// `old`'s paths or override variables among `new`'s.
fn covers_store(new: &StoreScanSpec, old: &StoreScanSpec) -> bool {
    new.layout == old.layout
        && (old
            .paths
            .iter()
            .any(|path| new.per_system.iter().any(|place| place.path == *path))
            || old
                .env_overrides
                .iter()
                .any(|name| new.env_overrides.contains(name)))
}

/// Whether the release's install `new` is the bridge install `old`: a place of `new` ends in
/// one of `old`'s programs.
fn covers_install(new: &EngineScanSpec, old: &EngineScanSpec) -> bool {
    new.per_system.iter().any(|place| {
        let last = place
            .path
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or_default()
            .to_ascii_lowercase();
        let name = last
            .strip_suffix(".exe")
            .or_else(|| last.strip_suffix(".app"))
            .unwrap_or(&last);
        old.executables
            .iter()
            .any(|program| program.eq_ignore_ascii_case(name))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::OsFamily;
    use fire_types::inventory::LibraryPath;

    /// A-F03-43 (D-F03-51): the release's installs and stores that are here, by their ids; a bridge entry is
    /// never listed, and a release that names no item of a kind leaves its list out.
    #[test]
    fn what_the_release_found_is_listed_by_its_ids() {
        let mut store = StoreScanSpec::new("scan.example-models", StoreLayout::FlatFiles, &[]);
        store.per_system = vec![place(OsFamily::Windows, "~/models")];
        let mut install = EngineScanSpec::new("scan.example", &[]);
        install.per_system = vec![place(OsFamily::Windows, "~/Programs/Example")];
        let mut other = EngineScanSpec::new("scan.other", &[]);
        other.per_system = vec![place(OsFamily::Windows, "~/Programs/Other")];
        let scan = beside_the_bridge(ScanSpec {
            stores: vec![store],
            engines: vec![install, other],
            source: ScanSpecSource::Kb,
            ..ScanSpec::default()
        });
        let engine = |id: &str, installed: bool| EngineInventory {
            id: id.into(),
            label: None,
            installed,
            running: None,
            version: None,
            endpoint: None,
            path: None,
            managed_by: fire_types::EngineManagedBy::Other,
            sources: fire_types::Provenance::new(),
        };
        let engines = vec![
            engine("scan.example", true),
            engine("scan.other", false),
            engine("engine.llama-cpp", true),
        ];
        let stores: Vec<ModelStore> = serde_json::from_value(serde_json::json!([
            { "kind": "scan.example-models", "path": "~/models", "exists": true,
              "readable": true, "layout": "flat_files", "truncated": false, "models": [] },
            { "kind": "store.lm-studio", "path": "~/.lmstudio/models", "exists": true,
              "readable": true, "layout": "publisher_tree", "truncated": false, "models": [] }
        ]))
        .unwrap();
        let found = found_by_the_release(None, &scan, &engines, &stores).unwrap();
        assert_eq!(found.installs, Some(vec!["scan.example".into()]));
        assert_eq!(found.stores, Some(vec!["scan.example-models".into()]));
        assert_eq!(found.answering, None, "the caller asks");
        assert_eq!(found.libraries, None);
        // Nothing of the release's: nothing listed, and the libraries' block as it was.
        assert_eq!(
            found_by_the_release(None, &builtin_fallback(), &engines, &stores),
            None
        );

        // `answering` is a subset of `installs`: an id that answered and is no install of the
        // release's — a bridge engine, say — is not listed; none looked for, none written.
        let asked: Vec<fire_types::KbRef> = vec!["scan.example".into(), "engine.llama-cpp".into()];
        let mut with = Some(found.clone());
        answered(
            &mut with,
            &asked,
            vec!["scan.example".into(), "engine.llama-cpp".into()],
        );
        assert_eq!(
            with.as_ref().unwrap().answering,
            Some(vec!["scan.example".into()])
        );
        // Asked and no answer is an empty list; not asked at all — an install of another host,
        // say — is no list, so that the two are never read as one.
        let mut silent = Some(found.clone());
        answered(&mut silent, &asked, Vec::new());
        assert_eq!(silent.unwrap().answering, Some(Vec::new()));
        let mut unasked = Some(found.clone());
        answered(&mut unasked, &[], Vec::new());
        assert_eq!(unasked.unwrap().answering, None);
        let mut bridge_only = Some(found);
        answered(&mut bridge_only, &["engine.llama-cpp".into()], Vec::new());
        assert_eq!(
            bridge_only.unwrap().answering,
            None,
            "only a bridge engine was asked, no install of the release's"
        );
        let mut none = Some(fire_types::FoundFacts::default());
        answered(&mut none, &asked, vec!["scan.example".into()]);
        assert_eq!(none.unwrap().answering, None);
    }

    fn place(os: OsFamily, path: &str) -> LibraryPath {
        LibraryPath {
            os,
            path: path.to_owned(),
        }
    }

    /// Where the release names a store or an install of the bridge list, its item is read in the
    /// bridge entry's place; every other bridge entry is kept beside the release's.
    #[test]
    fn a_bridge_entry_is_dropped_only_where_the_release_names_the_same_one() {
        let mut store =
            StoreScanSpec::new("scan.example-models", StoreLayout::ContentAddressed, &[]);
        store.per_system = vec![
            place(OsFamily::Windows, "~/.ollama/models"),
            place(OsFamily::Linux, "/usr/share/ollama/.ollama/models"),
        ];
        let mut install = EngineScanSpec::new("scan.example", &[]);
        install.per_system = vec![
            place(OsFamily::Windows, "{env:LOCALAPPDATA}/Programs/Ollama"),
            place(OsFamily::Linux, "/usr/local/bin/ollama"),
        ];
        let release = ScanSpec {
            stores: vec![store],
            engines: vec![install],
            source: ScanSpecSource::Kb,
            ..ScanSpec::default()
        };
        let merged = beside_the_bridge(release);
        let kinds: Vec<&str> = merged
            .stores
            .iter()
            .map(|store| store.kind.as_str())
            .collect();
        // The release covers the bridge's first store; the three others are kept.
        assert_eq!(
            kinds,
            vec![
                "scan.example-models",
                "store.hugging-face-cache",
                "store.lm-studio",
                "store.llama-cpp-cache"
            ]
        );
        let ids: Vec<&str> = merged
            .engines
            .iter()
            .map(|engine| engine.id.as_str())
            .collect();
        assert_eq!(
            ids,
            vec![
                "scan.example",
                "engine.llama-cpp",
                "engine.lm-studio",
                "engine.vllm"
            ]
        );
        assert_eq!(merged.source, ScanSpecSource::Kb);

        // A release that names nothing of the bridge's keeps every bridge entry.
        // What the release left out is carried, and noted in `unknown[]`.
        let with_skipped = beside_the_bridge(ScanSpec {
            skipped: vec![fire_types::SkippedScanItem {
                id: "scan.tomorrow".to_owned(),
                reason: "SCAN_LAYOUT_UNKNOWN: the layout `x` is not one this build reads"
                    .to_owned(),
            }],
            source: ScanSpecSource::Kb,
            ..ScanSpec::default()
        });
        let mut collector = Collector::new();
        note_skipped(&mut collector, &with_skipped);
        let (unknown, _) = collector.finish();
        assert!(unknown.iter().any(|fact| {
            fact.fact == "scan[scan.tomorrow].item"
                && fact
                    .detail
                    .as_deref()
                    .is_some_and(|detail| detail.starts_with("SCAN_LAYOUT_UNKNOWN"))
        }));

        let silent = beside_the_bridge(ScanSpec {
            source: ScanSpecSource::Kb,
            ..ScanSpec::default()
        });
        assert_eq!(silent.stores.len(), builtin_fallback().stores.len());
        assert_eq!(silent.engines.len(), builtin_fallback().engines.len());

        // The same paths read in another layout are another store: kept.
        let mut other = StoreScanSpec::new("scan.other", StoreLayout::FlatFiles, &[]);
        other.per_system = vec![place(OsFamily::Windows, "~/.ollama/models")];
        let kept = beside_the_bridge(ScanSpec {
            stores: vec![other],
            source: ScanSpecSource::Kb,
            ..ScanSpec::default()
        });
        assert!(
            kept.stores
                .iter()
                .any(|store| store.kind.as_str() == "store.ollama")
        );
    }

    #[test]
    fn the_bridge_list_names_its_source_so_nobody_mistakes_it_for_knowledge() {
        let spec = builtin_fallback();
        assert_eq!(spec.source, ScanSpecSource::Fallback);
        assert_ne!(spec.stores.len(), 0);
        assert_ne!(spec.engines.len(), 0);
    }

    #[test]
    fn every_store_of_the_bridge_list_has_a_path_and_a_layout_the_probe_can_read() {
        for store in builtin_fallback().stores {
            assert!(!store.paths.is_empty(), "{} has no path", store.kind);
            assert!(store.max_files > 0 && store.max_depth > 0);
        }
    }

    #[test]
    fn running_a_specification_produces_one_entry_per_store_and_engine() {
        let mut collector = Collector::new();
        let spec = builtin_fallback();
        let (engines, stores) = run(&mut collector, &spec);
        assert_eq!(engines.len(), spec.engines.len());
        assert_eq!(stores.len(), spec.stores.len());
    }

    #[test]
    fn an_empty_specification_scans_nothing() {
        let mut collector = Collector::new();
        let (engines, stores) = run(&mut collector, &ScanSpec::empty());
        assert!(engines.is_empty() && stores.is_empty());
    }
}

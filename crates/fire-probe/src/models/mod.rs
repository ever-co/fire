// SPDX-License-Identifier: Apache-2.0
//! Model files and the stores that hold them (spec F02, D-F02-22 and D-F02-23).
//!
//! The probe holds no path: *where* a store is comes from the scan specification the caller
//! supplies, which the knowledge-base client will fill from the signed bundle. *How to read a
//! store's shape* is code, and that is what this module is.
//!
//! A file is identified from its header and never by running it. A pickle-based archive is
//! identified by name and size and is **never opened**, because inspecting one means executing it
//! (architecture §16.2).

// Bits per weight is a ratio of two counts.
#![allow(clippy::cast_precision_loss)]

pub mod gguf;
pub mod safetensors;

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    KbRef, ModelFile, ModelFormat, ModelSplit, ModelStore, StoreLayout, StoreScanSpec,
};

use crate::collect::{Collector, FactLog};

/// Reads one store, as far as its caps allow.
pub fn scan_store(collector: &mut Collector, index: usize, spec: &StoreScanSpec) -> ModelStore {
    scan_store_with(collector, index, spec, &|name| std::env::var_os(name))
}

/// [`scan_store`], with the process environment read through `env`: a test hands in its own and
/// never changes the process's, which other tests of the same binary read at the same time.
fn scan_store_with(
    collector: &mut Collector,
    index: usize,
    spec: &StoreScanSpec,
    env: &dyn Fn(&str) -> Option<OsString>,
) -> ModelStore {
    let mut log = FactLog::new(format!("model_stores[{index}]"));
    for name in unset_places(&places_here(spec), env) {
        log.missing_detailed(
            "places",
            UnknownReason::NotApplicable,
            &format!(
                "PLACE_VARIABLE_UNSET: `{name}` is not set, so the place under it is not looked in"
            ),
        );
    }
    let path = locate(spec, env);

    let mut store = ModelStore {
        kind: spec.kind.clone(),
        label: spec.label.clone(),
        path: path.as_deref().map_or_else(
            || {
                spec.paths
                    .first()
                    .cloned()
                    .or_else(|| places_here(spec).first().map(|place| (*place).to_owned()))
                    .unwrap_or_default()
            },
            crate::paths::stored,
        ),
        exists: false,
        readable: false,
        layout: spec.layout,
        truncated: false,
        models: Vec::new(),
        sources: fire_types::Provenance::new(),
    };
    log.got("kind", Source::Derived, Confidence::High);
    log.got("path", Source::Derived, Confidence::High);
    log.got("layout", Source::Derived, Confidence::High);

    let Some(path) = path else {
        log.got("exists", Source::Api, Confidence::High);
        log.got("readable", Source::Api, Confidence::High);
        store.sources = collector.absorb(log);
        return store;
    };
    store.exists = true;
    log.got("exists", Source::Api, Confidence::High);

    let found = match spec.layout {
        StoreLayout::FlatFiles | StoreLayout::PublisherTree => walk(&path, spec),
        StoreLayout::ContentAddressed => content_addressed(&path, spec),
        StoreLayout::HubCache => hub_cache(&path, spec),
    };
    match found {
        Some(found) => {
            store.readable = true;
            store.truncated = found.truncated;
            store.models = found.files;
            if found.truncated {
                log.missing_detailed(
                    "models",
                    UnknownReason::NotImplementedOnPlatform,
                    "the scan stopped at the specification's file cap",
                );
            }
        }
        None => {
            log.warn(
                Warning::new(WarningCode::ModelStoreUnreadable).with_detail(format!(
                    "the store {} exists and this process may not read it",
                    spec.kind
                )),
            );
        }
    }
    log.got("readable", Source::Api, Confidence::High);
    log.got("truncated", Source::Derived, Confidence::High);
    store.sources = collector.absorb(log);
    store
}

/// Where a store is, following its environment overrides first. An override is a variable's
/// name, which names the store itself, or a name and a folder under it (`HF_HOME/hub`): the
/// variable then names the folder the store is in, as a model hub's home holds its cache.
fn locate(spec: &StoreScanSpec, env: &dyn Fn(&str) -> Option<OsString>) -> Option<PathBuf> {
    for entry in &spec.env_overrides {
        let (name, under) = entry.split_once('/').unwrap_or((entry.as_str(), ""));
        if let Some(value) = env(name)
            && !value.is_empty()
        {
            let mut path = PathBuf::from(value);
            path.extend(under.split('/').filter(|part| !part.is_empty()));
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    spec.paths
        .iter()
        .filter_map(|entry| crate::paths::expand(entry))
        .chain(
            places_here(spec)
                .into_iter()
                .filter_map(crate::libraries::expand_path),
        )
        .find(|path| path.is_dir())
}

/// The variables of `{env:NAME}` places that are not set, or set to nothing: a place under such a
/// variable is skipped, and the profile says so (spec F02, D-F02-73).
pub(crate) fn unset_places(places: &[&str], env: &dyn Fn(&str) -> Option<OsString>) -> Vec<String> {
    places
        .iter()
        .filter_map(|place| {
            let name = place.strip_prefix("{env:")?.split_once('}')?.0;
            env(name)
                .is_none_or(|value| value.is_empty())
                .then(|| name.to_owned())
        })
        .collect()
}

/// The places the release's specification names for this system (spec F02, D-F02-73).
fn places_here(spec: &StoreScanSpec) -> Vec<&str> {
    let family = crate::os::family();
    spec.per_system
        .iter()
        .filter(|place| place.os == family)
        .map(|place| place.path.as_str())
        .collect()
}

/// What one scan found.
struct Found {
    files: Vec<ModelFile>,
    truncated: bool,
}

/// Every model file in a folder tree.
fn walk(root: &Path, spec: &StoreScanSpec) -> Option<Found> {
    let mut files = Vec::new();
    let mut truncated = false;
    let mut queue = vec![(root.to_path_buf(), 0u32)];
    let readable = std::fs::read_dir(root).is_ok();
    if !readable {
        return None;
    }

    while let Some((folder, depth)) = queue.pop() {
        if depth >= spec.max_depth || files.len() >= spec.max_files as usize {
            truncated = truncated || files.len() >= spec.max_files as usize;
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                queue.push((path, depth + 1));
                continue;
            }
            if files.len() >= spec.max_files as usize {
                truncated = true;
                break;
            }
            let Some(format) = format_from_name(&path) else {
                continue;
            };
            let Ok(metadata) = entry.metadata() else {
                continue;
            };
            let mut file = identify(&path, format, metadata.len());
            file.tag = tag_from_tree(root, &path, spec.layout);
            files.push(file);
        }
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Some(Found { files, truncated })
}

/// A manifest tree that points at blobs named after their digest.
fn content_addressed(root: &Path, spec: &StoreScanSpec) -> Option<Found> {
    let blobs = root.join("blobs");
    if !blobs.is_dir() {
        return walk(root, spec);
    }
    let tags = manifest_tags(&root.join("manifests"), spec.max_depth);
    let entries = std::fs::read_dir(&blobs).ok()?;

    let mut files = Vec::new();
    let mut truncated = false;
    for entry in entries.flatten() {
        if files.len() >= spec.max_files as usize {
            truncated = true;
            break;
        }
        let path = entry.path();
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            continue;
        };
        // A blob has no extension, so the format comes from its first bytes.
        let Some(format) = format_from_bytes(&path) else {
            continue;
        };
        let mut file = identify(&path, format, metadata.len());
        let digest = entry
            .file_name()
            .to_string_lossy()
            .rsplit([':', '-'])
            .next()
            .map(str::to_owned);
        if let Some(digest) = digest {
            file.tag = tags.get(&digest).cloned();
            file.sha256 = (digest.len() == 64 && digest.chars().all(|c| c.is_ascii_hexdigit()))
                .then_some(digest);
        }
        files.push(file);
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Some(Found { files, truncated })
}

/// The digest of each layer a manifest names, with the name the store knows it by.
fn manifest_tags(manifests: &Path, max_depth: u32) -> BTreeMap<String, String> {
    let mut tags = BTreeMap::new();
    let mut queue = vec![(manifests.to_path_buf(), 0u32)];
    while let Some((folder, depth)) = queue.pop() {
        if depth >= max_depth {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                queue.push((path, depth + 1));
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            let Ok(document) = serde_json::from_str::<serde_json::Value>(&text) else {
                continue;
            };
            let tag = tag_from_manifest(manifests, &path);
            for digest in layer_digests(&document) {
                tags.entry(digest).or_insert_with(|| tag.clone());
            }
        }
    }
    tags
}

/// The digest of every layer a manifest lists.
fn layer_digests(document: &serde_json::Value) -> Vec<String> {
    let mut digests = Vec::new();
    if let Some(layers) = document.get("layers").and_then(serde_json::Value::as_array) {
        for layer in layers {
            if let Some(digest) = layer.get("digest").and_then(serde_json::Value::as_str) {
                digests.push(
                    digest
                        .rsplit([':', '-'])
                        .next()
                        .unwrap_or(digest)
                        .to_owned(),
                );
            }
        }
    }
    digests
}

/// The name a manifest tree knows a model by: its path under the manifests folder.
fn tag_from_manifest(root: &Path, manifest: &Path) -> String {
    let relative = manifest.strip_prefix(root).unwrap_or(manifest);
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    match parts.len() {
        0 => String::new(),
        1 => parts[0].clone(),
        _ => format!("{}:{}", parts[parts.len() - 2], parts[parts.len() - 1]),
    }
}

/// A model hub's cache: one folder per repository, with the files under its snapshots.
fn hub_cache(root: &Path, spec: &StoreScanSpec) -> Option<Found> {
    let entries = std::fs::read_dir(root).ok()?;
    let mut files = Vec::new();
    let mut truncated = false;

    for entry in entries.flatten() {
        let repository = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let Some(rest) = name.strip_prefix("models--") else {
            continue;
        };
        let tag = rest.replace("--", "/");
        let snapshots = repository.join("snapshots");
        if !snapshots.is_dir() {
            continue;
        }
        let mut nested = spec.clone();
        nested.max_files = spec
            .max_files
            .saturating_sub(u32::try_from(files.len()).unwrap_or(spec.max_files));
        let Some(found) = walk(&snapshots, &nested) else {
            continue;
        };
        truncated = truncated || found.truncated;
        for mut file in found.files {
            file.tag = Some(tag.clone());
            files.push(file);
        }
        if files.len() >= spec.max_files as usize {
            truncated = true;
            break;
        }
    }
    files.sort_by(|left, right| left.path.cmp(&right.path));
    Some(Found { files, truncated })
}

/// The name a folder tree knows a model by.
fn tag_from_tree(root: &Path, file: &Path, layout: StoreLayout) -> Option<String> {
    if layout != StoreLayout::PublisherTree {
        return None;
    }
    let relative = file.strip_prefix(root).ok()?;
    let parts: Vec<String> = relative
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect();
    (parts.len() >= 2).then(|| format!("{}/{}", parts[0], parts[1]))
}

/// What a file looks like from its name alone.
pub fn format_from_name(path: &Path) -> Option<ModelFormat> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    if [".incomplete", ".part", ".tmp"]
        .iter()
        .any(|suffix| name.ends_with(suffix))
    {
        return None;
    }
    let extension = name.rsplit('.').next()?;
    Some(match extension {
        "gguf" => ModelFormat::Gguf,
        "safetensors" => ModelFormat::Safetensors,
        "onnx" => ModelFormat::Onnx,
        "ggml" => ModelFormat::Ggml,
        // A pickle-based archive. Identified, never opened (architecture §16.2).
        "bin" | "pt" | "pth" | "ckpt" => ModelFormat::Pickle,
        _ => return None,
    })
}

/// What a file looks like from its first bytes, for a store whose files have no extension.
fn format_from_bytes(path: &Path) -> Option<ModelFormat> {
    let mut file = File::open(path).ok()?;
    let mut magic = [0u8; 4];
    file.read_exact(&mut magic).ok()?;
    match &magic {
        b"GGUF" => Some(ModelFormat::Gguf),
        b"ggml" | b"lmgg" => Some(ModelFormat::Ggml),
        _ => None,
    }
}

/// Reads what a file says about itself. Opens nothing it refuses to open.
pub fn identify(path: &Path, format: ModelFormat, size_bytes: u64) -> ModelFile {
    let stored = crate::paths::stored(path);
    let mut file = ModelFile::uninspected(stored, format, size_bytes);
    file.split = split_from_name(path);

    match format {
        ModelFormat::Gguf => {
            if let Some(header) = read_gguf(path) {
                file.inspected = true;
                file.architecture = header.architecture.as_deref().map(KbRef::from);
                file.name.clone_from(&header.name);
                file.file_type = header.file_type.map(|value| value.to_string());
                file.context_length = header.context_length;
                file.block_count = header.block_count;
                file.embedding_length = header.embedding_length;
                file.head_count = header.head_count;
                file.head_count_kv = header.head_count_kv;
                file.tensor_count = Some(header.tensor_count);
                file.bits_per_weight = header.bits_per_weight(size_bytes);
                if let (Some(index), Some(of)) = (header.split_index, header.split_count) {
                    file.split = Some(ModelSplit {
                        index: index + 1,
                        of,
                    });
                }
            }
        }
        ModelFormat::Safetensors => {
            if let Some(header) = read_safetensors(path, size_bytes) {
                file.inspected = true;
                file.tensor_count = Some(header.tensor_count);
                file.file_type = header.dtypes.first().cloned();
                file.bits_per_weight = (header.parameter_count > 0)
                    .then(|| size_bytes as f64 * 8.0 / header.parameter_count as f64);
            }
            if let Some(config) = std::fs::read_to_string(path.with_file_name("config.json")).ok()
                && let Some(quantisation) = safetensors::quantisation_from_config(&config)
            {
                file.file_type = Some(quantisation);
            }
        }
        // Everything else is identified by name and size. A pickle-based archive is never opened.
        ModelFormat::Pickle
        | ModelFormat::Onnx
        | ModelFormat::Ggml
        | ModelFormat::OpenvinoIr
        | ModelFormat::Unknown => {}
    }
    file
}

/// Reads as little of a file as its header needs, doubling until the header fits or the cap is
/// reached.
fn read_gguf(path: &Path) -> Option<gguf::GgufHeader> {
    let mut file = File::open(path).ok()?;
    let mut buffer = Vec::new();
    let mut want = 256 * 1024usize;
    loop {
        let missing = want.saturating_sub(buffer.len());
        if missing > 0 {
            let read = (&mut file)
                .take(missing as u64)
                .read_to_end(&mut buffer)
                .ok()?;
            if read == 0 {
                break;
            }
        }
        match gguf::parse(&buffer) {
            Ok(header) => return Some(header),
            Err(gguf::GgufError::Truncated) if (want as u64) < gguf::MAX_HEADER_BYTES => {
                want = want.saturating_mul(8);
            }
            Err(_) => return None,
        }
    }
    gguf::parse(&buffer).ok()
}

fn read_safetensors(path: &Path, size_bytes: u64) -> Option<safetensors::SafetensorsHeader> {
    let mut file = File::open(path).ok()?;
    let mut prefix = [0u8; safetensors::LENGTH_PREFIX];
    file.read_exact(&mut prefix).ok()?;
    let length = safetensors::header_length(&prefix, size_bytes).ok()?;
    let mut buffer = prefix.to_vec();
    (&mut file).take(length).read_to_end(&mut buffer).ok()?;
    safetensors::parse(&buffer, size_bytes).ok()
}

/// Which shard a file is, from a name such as `model-00001-of-00009.gguf`.
fn split_from_name(path: &Path) -> Option<ModelSplit> {
    let name = path.file_name()?.to_string_lossy().to_ascii_lowercase();
    let (before, after) = name.split_once("-of-")?;
    let index: u32 = before.rsplit(['-', '_']).next()?.parse().ok()?;
    let of: u32 = after.split(['.', '-', '_']).next()?.parse().ok()?;
    (of > 0 && index <= of).then_some(ModelSplit { index, of })
}

#[cfg(test)]
mod tests {
    use super::gguf::fixture::{Entry, build};
    use super::*;
    use fire_types::StoreLayout;

    fn model_bytes(architecture: &str) -> Vec<u8> {
        build(
            3,
            &[
                Entry::Text("general.architecture", architecture),
                Entry::Text("general.name", "Example"),
                Entry::U32("general.file_type", 15),
                Entry::U32(&format!("{architecture}.block_count"), 32),
            ],
            &[("a", 1_000_000)],
        )
    }

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn spec(kind: &str, layout: StoreLayout, root: &Path) -> StoreScanSpec {
        StoreScanSpec::new(kind, layout, &[&root.to_string_lossy()])
    }

    #[test]
    fn a_flat_tree_is_read_and_its_files_identified() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("a.gguf"), &model_bytes("llama"));
        write(&root.path().join("nested/b.gguf"), &model_bytes("qwen3"));
        write(&root.path().join("notes.txt"), b"not a model");

        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &spec("store.flat", StoreLayout::FlatFiles, root.path()),
        );
        assert!(store.exists && store.readable && !store.truncated);
        assert_eq!(store.models.len(), 2);
        assert!(store.models.iter().all(|file| file.inspected));
        assert_eq!(store.models[0].block_count, Some(32));
        assert_eq!(store.models[0].file_type.as_deref(), Some("15"));
    }

    #[test]
    fn a_publisher_tree_names_each_model_by_its_folders() {
        let root = tempfile::tempdir().unwrap();
        write(
            &root.path().join("a-publisher/a-model/weights.gguf"),
            &model_bytes("llama"),
        );
        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &spec("store.publisher", StoreLayout::PublisherTree, root.path()),
        );
        assert_eq!(store.models.len(), 1);
        assert_eq!(store.models[0].tag.as_deref(), Some("a-publisher/a-model"));
    }

    #[test]
    fn a_content_addressed_store_reads_its_blobs_and_names_them_from_its_manifests() {
        let root = tempfile::tempdir().unwrap();
        let digest = "a".repeat(64);
        write(
            &root.path().join("blobs").join(format!("sha256-{digest}")),
            &model_bytes("llama"),
        );
        write(
            &root.path().join("manifests/registry/library/example/8b"),
            format!(
                r#"{{"layers":[{{"mediaType":"application/vnd.model","digest":"sha256:{digest}"}}]}}"#
            )
            .as_bytes(),
        );

        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &spec("store.blobs", StoreLayout::ContentAddressed, root.path()),
        );
        assert_eq!(store.models.len(), 1);
        assert!(store.models[0].inspected);
        assert_eq!(store.models[0].tag.as_deref(), Some("example:8b"));
        assert_eq!(store.models[0].sha256.as_deref(), Some(digest.as_str()));
    }

    #[test]
    fn a_hub_cache_is_read_in_both_the_linked_and_the_copied_form() {
        let root = tempfile::tempdir().unwrap();
        let repository = root.path().join("models--an-org--a-model");
        write(
            &repository.join("snapshots/abc123/model.safetensors"),
            &safetensors::fixture::build(
                r#"{"w":{"dtype":"BF16","shape":[16,16],"data_offsets":[0,512]}}"#,
                512,
            ),
        );
        write(&repository.join("blobs/abc"), b"the same bytes, elsewhere");
        write(
            &repository.join("snapshots/abc123/model.safetensors.incomplete"),
            b"half a download",
        );

        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &spec("store.hub", StoreLayout::HubCache, root.path()),
        );
        assert_eq!(store.models.len(), 1);
        assert_eq!(store.models[0].tag.as_deref(), Some("an-org/a-model"));
        assert!(store.models[0].inspected);
        assert_eq!(store.models[0].tensor_count, Some(1));
    }

    #[test]
    fn a_store_that_is_not_there_is_absent_and_not_an_error() {
        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &StoreScanSpec::new(
                "store.absent",
                StoreLayout::FlatFiles,
                &["~/no-such-store-xyz"],
            ),
        );
        assert!(!store.exists && !store.readable);
        assert_eq!(store.models.len(), 0);
        assert_eq!(store.path, "~/no-such-store-xyz");
    }

    #[test]
    fn the_file_cap_truncates_the_scan_and_says_so() {
        let root = tempfile::tempdir().unwrap();
        for index in 0..5 {
            write(
                &root.path().join(format!("m{index}.gguf")),
                &model_bytes("llama"),
            );
        }
        let mut specification = spec("store.capped", StoreLayout::FlatFiles, root.path());
        specification.max_files = 2;

        let mut collector = Collector::new();
        let store = scan_store(&mut collector, 0, &specification);
        assert_eq!(store.models.len(), 2);
        assert!(store.truncated);
    }

    #[test]
    fn a_pickle_archive_is_listed_and_never_opened() {
        let root = tempfile::tempdir().unwrap();
        // A file whose contents would run code if anything unpickled it.
        write(&root.path().join("weights.pt"), b"\x80\x04\x95 not opened");
        let mut collector = Collector::new();
        let store = scan_store(
            &mut collector,
            0,
            &spec("store.pickle", StoreLayout::FlatFiles, root.path()),
        );
        assert_eq!(store.models.len(), 1);
        assert_eq!(store.models[0].format, ModelFormat::Pickle);
        assert!(!store.models[0].inspected);
        assert_eq!(store.models[0].architecture, None);
    }

    #[test]
    fn a_shard_is_recognised_from_its_name() {
        assert_eq!(
            split_from_name(Path::new("model-00002-of-00009.gguf")),
            Some(ModelSplit { index: 2, of: 9 })
        );
        assert_eq!(split_from_name(Path::new("model.gguf")), None);
        assert_eq!(split_from_name(Path::new("a-12-of-3.gguf")), None);
    }

    #[test]
    fn a_partial_download_is_not_a_model_file() {
        assert_eq!(format_from_name(Path::new("a.gguf.incomplete")), None);
        assert_eq!(format_from_name(Path::new("a.gguf.part")), None);
        assert_eq!(
            format_from_name(Path::new("a.safetensors")),
            Some(ModelFormat::Safetensors)
        );
        assert_eq!(format_from_name(Path::new("readme.md")), None);
    }

    /// The environment is the test's own: the process's is never changed, because other tests of
    /// the same binary read it at the same time.
    #[test]
    fn an_environment_override_wins_over_the_default_path() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("a.gguf"), &model_bytes("llama"));
        let name = "FIRE_TEST_STORE_OVERRIDE";
        let env = |asked: &str| (asked == name).then(|| root.path().as_os_str().to_owned());

        let mut specification =
            StoreScanSpec::new("store.env", StoreLayout::FlatFiles, &["~/not-here-at-all"]);
        specification = specification.with_env_overrides(&[name]);
        let mut collector = Collector::new();
        let store = scan_store_with(&mut collector, 0, &specification, &env);

        assert!(store.exists);
        assert_eq!(store.models.len(), 1);
    }

    /// An override may name the folder a store is in: `HF_HOME/hub` is the `hub` folder of the
    /// folder `HF_HOME` names, never that folder itself; a plain name is the store.
    #[test]
    fn an_override_with_a_folder_names_the_folder_under_the_variables() {
        let home = tempfile::tempdir().unwrap();
        let hub = home.path().join("hub");
        std::fs::create_dir_all(&hub).unwrap();
        write(&hub.join("a.gguf"), &model_bytes("llama"));
        write(&home.path().join("stray.gguf"), &model_bytes("llama"));
        let env =
            |asked: &str| (asked == "FIRE_TEST_HOME").then(|| home.path().as_os_str().to_owned());
        let specification =
            StoreScanSpec::new("store.hub", StoreLayout::FlatFiles, &["~/not-here-at-all"])
                .with_env_overrides(&["FIRE_TEST_CACHE", "FIRE_TEST_HOME/hub"]);
        assert_eq!(locate(&specification, &env), Some(hub.clone()));
        // The variable that names the store itself, when it is set, comes first.
        let cache = tempfile::tempdir().unwrap();
        let both = |asked: &str| match asked {
            "FIRE_TEST_CACHE" => Some(cache.path().as_os_str().to_owned()),
            "FIRE_TEST_HOME" => Some(home.path().as_os_str().to_owned()),
            _ => None,
        };
        assert_eq!(
            locate(&specification, &both),
            Some(cache.path().to_path_buf())
        );
        // A home with no such folder is not the store.
        std::fs::remove_dir_all(&hub).unwrap();
        assert_eq!(locate(&specification, &env), None);
    }

    /// D-F02-73: a release place under a variable that is not set is skipped and said so in
    /// `unknown[]`; one whose variable is set is not.
    #[test]
    fn a_place_under_an_unset_variable_is_noted_and_not_looked_in() {
        let mut specification = StoreScanSpec::new("scan.example", StoreLayout::FlatFiles, &[]);
        specification.per_system = vec![fire_types::inventory::LibraryPath {
            os: crate::os::family(),
            path: "{env:FIRE_TEST_UNSET_HOME}/models".to_owned(),
        }];
        let mut collector = Collector::new();
        let store = scan_store_with(&mut collector, 0, &specification, &|_| None);
        assert!(!store.exists);
        let (unknown, _) = collector.finish();
        assert!(unknown.iter().any(|fact| {
            fact.fact == "model_stores[0].places"
                && fact.detail.as_deref().is_some_and(|detail| {
                    detail.contains("PLACE_VARIABLE_UNSET")
                        && detail.contains("FIRE_TEST_UNSET_HOME")
                })
        }));
        let set = |asked: &str| (asked == "FIRE_TEST_UNSET_HOME").then(|| OsString::from("C:/x"));
        assert_eq!(
            unset_places(&["{env:FIRE_TEST_UNSET_HOME}/models"], &set),
            Vec::<String>::new()
        );
    }
}

// SPDX-License-Identifier: Apache-2.0
//! The catalogue's view of the model candidates a person named (spec F05, D-F05-40, D-F05-42;
//! spec F06, D-F06-98).
//!
//! A candidate of the knowledge base's unverified tier is a line, not a model entry: it states
//! a hub repository at a commit, its single-file builds with their sizes and digests, a licence
//! its uploader tagged, and — nearly always — a parameter count, a native context and the name
//! of the architecture its file declares. A person who names one takes it (spec F03,
//! D-F03-59), and the release in use then carries a pin per build. This module writes, for each
//! taken line, the entry a ranking judges it as, in a catalogue of its own: the curated
//! catalogue never holds one, so nothing that reads it — a default plan above all — can.
//!
//! *With `like`* (its base, or itself, is a curated entry's repository) the entry is the curated
//! one's architecture, context, parameter split, family and known issues, with the candidate's
//! own files, licence and gating. Not its quality rows, its intent hints or its capabilities:
//! nobody measured the conversion.
//!
//! *Without* it states no layers. The entry has no `architecture`, and its size class is that of
//! the curated dense text entry nearest in parameter count, which the entry records so the
//! ranking can say so. Nothing here is a guess the ranking cannot see.
//!
//! Pure: what it reads is handed in, and it writes nothing.

use std::collections::BTreeSet;

use fire_types::candidate::{SIZE_CLASS_FROM, TakenCandidate, UNTESTED_FAMILY, UNTESTED_LINE};
use fire_types::kb::candidate::{CandidateBuild, CandidateLine};
use fire_types::kb::{ArticleEntry, ArticleType, ArtifactEntry, KbModelFormat, ModelEntry, Slot};
use fire_types::{
    Catalog, CatalogArtifact, CatalogEntry, CatalogFolderFile, CatalogProblem, CatalogProblemCode,
    KbRef,
};
use serde_json::{Value, json};

/// The catalogue of the candidates a person named: one entry per taken line, each with one file
/// per build whose pin the release carries.
///
/// `pins` are the release's pins of those builds (`Release::untested_pins`); a build without
/// one — its address was not allowed — is not a file of the entry. `curated` is the release's
/// own catalogue, read for what a candidate is like and for the size classes. `articles` are the
/// release's, read for the engines that load a file of the build's format.
pub fn untested_catalog(
    taken: &[TakenCandidate],
    pins: &[ArtifactEntry],
    curated: &Catalog,
    articles: &[ArticleEntry],
) -> Catalog {
    let mut entries = Vec::new();
    let mut problems = Vec::new();
    for held in taken {
        match entry_of(held, pins, (curated, articles), &mut problems) {
            Ok(entry) => entries.push(entry),
            Err(detail) => problems.push(CatalogProblem {
                code: CatalogProblemCode::EntryUnreadable,
                subject: held.line.repo.clone(),
                detail,
                slot: Some(held.line.slot),
            }),
        }
    }
    Catalog { entries, problems }
}

/// The engines of the release that load a file of `format` for the text slot and can serve one:
/// their article lists the format and the slot, and declares a `serve` recipe.
fn engines_for(format: &str, articles: &[ArticleEntry]) -> Vec<String> {
    let lists = |value: Option<&Value>, word: &str| {
        value
            .and_then(Value::as_array)
            .is_some_and(|items| items.iter().any(|item| item.as_str() == Some(word)))
    };
    articles
        .iter()
        .filter(|article| article.article_type == ArticleType::Engine)
        .filter(|article| {
            lists(article.meta.field("formats"), format)
                && article.meta.slots.contains(&Slot::Text)
                && lists(article.meta.field("recipes"), "serve")
        })
        .map(|article| article.id.clone())
        .collect()
}

/// The curated dense text entry nearest in parameter count, by the ratio of the two counts.
fn nearest(params_b: f64, curated: &Catalog) -> Option<&ModelEntry> {
    curated
        .entries
        .iter()
        .map(|entry| &entry.model)
        .filter(|model| {
            model.slot == Slot::Text
                && !model.params.moe
                && model.params.total_b.is_normal()
                && model.params.total_b.is_sign_positive()
        })
        .min_by(|left, right| {
            let distance = |model: &ModelEntry| (model.params.total_b / params_b).ln().abs();
            distance(left)
                .partial_cmp(&distance(right))
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

/// The entry a ranking judges one taken line as.
fn entry_of(
    held: &TakenCandidate,
    pins: &[ArtifactEntry],
    (curated, articles): (&Catalog, &[ArticleEntry]),
    problems: &mut Vec<CatalogProblem>,
) -> Result<CatalogEntry, String> {
    let line = &held.line;
    let twin = line
        .like
        .as_deref()
        .and_then(|like| curated.entry(like))
        .map(|entry| &entry.model);
    let (artifacts, files) = files_of(held, pins, twin, articles, problems);
    if artifacts.is_empty() {
        return Err(format!(
            "no build of {} has an address the release's host policy allows",
            line.repo
        ));
    }

    let id = fire_types::untested_model_id(&line.repo, &held.repo_sha256);
    let taken_on = held.taken_on();
    let licence = &line.licence;
    let mut entry = json!({
        "id": id,
        "type": "model",
        "title": line.repo,
        "brief": format!(
            "A model nobody here has run: {} at {}, as the knowledge base's list of candidates \
             found it on the hub.",
            line.repo, line.revision
        ),
        "slots": ["text"],
        "status": "active",
        "sources": [],
        // The day it was taken is the one day anything here looked at it.
        "reviewed": taken_on,
        "verified": taken_on,
        "slot": "text",
        "hub": { "repo": line.repo, "revision": line.revision },
        "licence": {
            "spdx": licence.spdx,
            "commercial": licence.commercial,
            "restricted": licence.restricted
        },
        "gated": line.gated.is_gated(),
        "modalities": { "input": ["text"], "output": ["text"] },
        "artifacts": artifacts,
    });
    shape(&mut entry, line, twin, curated)?;
    entry[UNTESTED_LINE] = serde_json::to_value(held).map_err(|error| error.to_string())?;
    let model: ModelEntry = serde_json::from_value(entry).map_err(|error| error.to_string())?;

    let artifacts = model
        .artifacts
        .iter()
        .zip(&files)
        .map(|(file, (build, pinned))| CatalogArtifact {
            artifact: KbRef(file.artifact.clone()),
            format: file.format,
            quant: file.quant.clone(),
            bpw: None,
            trust: file.trust,
            engines: file.engines.iter().cloned().map(KbRef).collect(),
            // A folder build's weights are its weights files', never its configuration's or
            // its tokenizer's (spec F06, D-F06-103).
            bytes: Some(weights_of(build)),
            sha256: Some(build.sha256.to_string()),
            gated: pinned.pin.gated,
            restricted: Some(licence.restricted),
            requires_acceptance: pinned.pin.requires_acceptance,
            parts: Vec::new(),
            // A folder build is laid out from its files' pins, as a curated one is (spec F05,
            // D-F05-44, D-F05-34).
            folder: folder_of(held, build),
            // The tier's own block and the release's licences policy say the rest: a document
            // fills it in from the release (spec F12, D-F12-144).
            untested: None,
        })
        .collect();
    Ok(CatalogEntry {
        licence_class: Some(licence.class),
        model,
        artifacts,
    })
}

/// The files of a folder build, each by its pin (spec F05, D-F05-44). Empty for one file.
fn folder_of(held: &TakenCandidate, build: &CandidateBuild) -> Vec<CatalogFolderFile> {
    build
        .folder
        .iter()
        .map(|file| CatalogFolderFile {
            path: file.path.clone(),
            artifact: KbRef(fire_types::untested_pin_id(&held.repo_sha256, &file.sha256)),
            bytes: file.bytes,
            sha256: file.sha256.to_string(),
        })
        .collect()
}

/// What a build's weights are: its one file, or the weights files of its folder, which are
/// the files the safetensors format holds tensors in (spec F06, D-F06-103).
fn weights_of(build: &CandidateBuild) -> u64 {
    if build.folder.is_empty() {
        return build.bytes;
    }
    build
        .folder
        .iter()
        .filter(|file| {
            std::path::Path::new(&file.path)
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("safetensors"))
        })
        .map(|file| file.bytes)
        .sum()
}

/// The files of a line's entry: each build whose pin the release carries, with the engines that
/// load it — those of the curated entry it is like for its format, else the release's engines
/// that serve its format — and the build and pin each came from.
fn files_of<'a>(
    held: &'a TakenCandidate,
    pins: &'a [ArtifactEntry],
    twin: Option<&ModelEntry>,
    articles: &[ArticleEntry],
    problems: &mut Vec<CatalogProblem>,
) -> (Vec<Value>, Vec<(&'a CandidateBuild, &'a ArtifactEntry)>) {
    let line = &held.line;
    let mut artifacts = Vec::new();
    let mut files = Vec::new();
    for build in &line.builds {
        // A folder the store would not lay out costs its build, with the store's reason (spec
        // F05, D-F05-44, D-F05-34).
        let paths: Vec<&str> = build.folder.iter().map(|file| file.path.as_str()).collect();
        if let Some(why) = fire_types::recipe::build_folder_refusal(&paths) {
            problems.push(CatalogProblem {
                code: CatalogProblemCode::FolderPathRefused,
                subject: line.repo.clone(),
                detail: format!(
                    "The build `{}` of {} is not offered: {why}.",
                    build.quant, line.repo
                ),
                slot: Some(line.slot),
            });
            continue;
        }
        let id = fire_types::untested_pin_id(&held.repo_sha256, &build.sha256);
        let Some(pinned) = pins.iter().find(|entry| entry.pin.id == id) else {
            continue;
        };
        let format = serde_json::to_value(build.format)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        let engines: Vec<String> = twin.map_or_else(
            || engines_for(&format, articles),
            // What loads the curated entry's files of this format loads the conversion's.
            |twin| {
                twin.artifacts
                    .iter()
                    .filter(|file| file.format == build.format)
                    .flat_map(|file| file.engines.iter().cloned())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect()
            },
        );
        artifacts.push(json!({
            "artifact": id,
            "format": format,
            "quant": build.quant,
            "trust": "community",
            "engines": engines,
        }));
        files.push((build, pinned));
    }
    (artifacts, files)
}

/// What an entry says of the model's shape: the curated entry's it is like, else what the line
/// states, with the size class of the curated dense text entry nearest in parameter count.
fn shape(
    entry: &mut Value,
    line: &CandidateLine,
    twin: Option<&ModelEntry>,
    curated: &Catalog,
) -> Result<(), String> {
    if let Some(twin) = twin {
        entry["family"] = json!(twin.family);
        entry["params"] = serde_json::to_value(twin.params).map_err(|e| e.to_string())?;
        entry["size_class"] = serde_json::to_value(twin.size_class).map_err(|e| e.to_string())?;
        if let Some(context) = twin.context {
            entry["context"] = serde_json::to_value(context).map_err(|e| e.to_string())?;
        }
        if let Some(architecture) = &twin.architecture {
            entry["architecture"] =
                serde_json::to_value(architecture).map_err(|e| e.to_string())?;
        }
        if !twin.known_issues.is_empty() {
            entry["known_issues"] = json!(twin.known_issues);
        }
        return Ok(());
    }
    let billions = line.params_billions();
    entry["family"] = json!(UNTESTED_FAMILY);
    // A line with no parameter count states nothing a size class or a speed can be read from:
    // the entry says nought, and the ranking keeps it out for that.
    let total = billions.unwrap_or_default();
    entry["params"] = json!({ "total_b": total, "active_b": total, "moe": false });
    let near = billions.and_then(|count| nearest(count, curated));
    entry["size_class"] = near.map_or(json!("small"), |near| json!(near.size_class));
    if let Some(near) = near {
        entry[SIZE_CLASS_FROM] = json!(near.id);
    }
    if let Some(context) = line.context {
        entry["context"] = json!({ "native": context });
    }
    // A line that states its layers, heads and head width is planned with the cache of its
    // context (spec F06, D-F06-103; the knowledge base's R-K17-4): every layer counted as
    // attending over the whole context, which the line does not say otherwise of.
    if let Some(arch) = line.arch
        && let (Some(kv_heads), Some(head_dim)) = (arch.kv_heads, arch.head_dim)
    {
        let mut architecture = json!({
            "layers": arch.layers,
            "attention": [{
                "type": "full",
                "layers": arch.layers,
                "kv_heads": kv_heads,
                "head_dim": head_dim
            }]
        });
        if let Some(vocab) = arch.vocab {
            architecture["vocab"] = json!(vocab);
        }
        entry["architecture"] = architecture;
    }
    Ok(())
}

/// The line a candidate's entry was written from, when the entry is one.
pub fn untested_line(model: &ModelEntry) -> Option<TakenCandidate> {
    model
        .extra
        .get(UNTESTED_LINE)
        .and_then(|value| serde_json::from_value(value.clone()).ok())
}

/// The curated entry a candidate's size class was taken from, when it states no layers.
pub fn size_class_from(model: &ModelEntry) -> Option<&str> {
    model.extra.get(SIZE_CLASS_FROM).and_then(Value::as_str)
}

/// Whether the file's format is one a candidate's build may have (the knowledge base's K17
/// added the two folder formats).
pub const fn is_build_format(format: KbModelFormat) -> bool {
    matches!(
        format,
        KbModelFormat::Gguf | KbModelFormat::Safetensors | KbModelFormat::Mlx
    )
}

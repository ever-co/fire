// SPDX-License-Identifier: Apache-2.0
//! The catalog: the release's model entries, each file joined to its pin (spec F05, D-F05-2 to
//! D-F05-8).
//!
//! Nothing here knows a model, an engine or a size. An entry is read through the typed door, a
//! file's size comes from its pin and from nowhere else, and whatever does not read or does not
//! join is reported with a code rather than repaired.

use std::collections::{BTreeMap, BTreeSet};

use fire_types::kb::{
    ArtifactEntry, FamilyEntry, LicenceClass, ModelArtifact, ModelEntry, ModelsIndex, PinKind,
    Restriction, Slot,
};
use fire_types::{
    Catalog, CatalogArtifact, CatalogEntry, CatalogFolderFile, CatalogPart, CatalogProblem,
    CatalogProblemCode, KbRef,
};

/// The files of a build's folder, each with its pin's size and digest, or why the build is not
/// offered: the code, the id it is about and the sentence (D-F05-34).
fn folder(
    model: &str,
    file: &ModelArtifact,
    pins: &BTreeMap<&str, &ArtifactEntry>,
) -> Result<Vec<CatalogFolderFile>, CatalogProblem> {
    let refused = |why: String| {
        problem(
            CatalogProblemCode::FolderPathRefused,
            &file.artifact,
            format!(
                "The build `{}` of the model `{model}` is not offered: {why}.",
                file.artifact
            ),
        )
    };
    if !file.parts.is_empty() {
        return Err(refused(
            "it states a folder and parts, and a build is handed over as one or the other"
                .to_owned(),
        ));
    }
    if let Some(member) = file
        .folder
        .iter()
        .find_map(|entry| entry.extra.keys().next())
    {
        return Err(refused(format!(
            "a file of its folder states `{member}`, which this Fire does not read and so              cannot place"
        )));
    }
    let paths: Vec<&str> = file
        .folder
        .iter()
        .map(|entry| entry.path.as_str())
        .collect();
    if let Some(why) = fire_types::recipe::build_folder_refusal(&paths) {
        return Err(refused(why));
    }
    // Exactly once (spec F01 §7.2, `KR-FREQ-8`): a folder without the build's own file is not
    // that build's, and one that names it twice would be counted, and fetched, as two files.
    let mut own = file
        .folder
        .iter()
        .filter(|entry| entry.artifact == file.artifact);
    if own.next().is_none() {
        return Err(refused(
            "its own file is not among the files of its folder".to_owned(),
        ));
    }
    if own.next().is_some() {
        return Err(refused(
            "its own file is among the files of its folder more than once".to_owned(),
        ));
    }
    file.folder
        .iter()
        .map(|entry| {
            let Some(pin) = pins.get(entry.artifact.as_str()).map(|found| &found.pin) else {
                return Err(problem(
                    CatalogProblemCode::PinMissing,
                    &entry.artifact,
                    format!(
                        "The model `{model}` names `{}` as `{}` of a build's folder, which this                          release has no pin for, so the build cannot be fetched.",
                        entry.artifact, entry.path
                    ),
                ));
            };
            if pin.kind != PinKind::ModelFile {
                return Err(problem(
                    CatalogProblemCode::PinNotAModelFile,
                    &entry.artifact,
                    format!(
                        "The model `{model}` names `{}` as `{}` of a build's folder, whose pin is                          of kind `{}` and not a model file.",
                        entry.artifact,
                        entry.path,
                        pin.kind.as_str()
                    ),
                ));
            }
            Ok(CatalogFolderFile {
                path: entry.path.clone(),
                artifact: KbRef(entry.artifact.clone()),
                bytes: pin.bytes,
                sha256: pin.sha256.clone(),
            })
        })
        .collect()
}

/// Builds the catalog of one release from its model index and its artifact pins.
///
/// The entries keep the release's order, which the knowledge base's compiler sorts by id. An
/// entry that cannot be read is reported and left out; an entry whose file has no pin stays in,
/// with that file's size absent, so a reader sees both that the file exists and why it cannot be
/// used.
pub fn catalog(models: &ModelsIndex, artifacts: &[ArtifactEntry]) -> Catalog {
    let mut problems = Vec::new();

    let mut licence_classes: BTreeMap<String, LicenceClass> = BTreeMap::new();
    let mut families_seen: BTreeSet<&str> = BTreeSet::new();
    for meta in &models.families {
        families_seen.insert(meta.id.as_str());
        match FamilyEntry::from_meta(meta) {
            Ok(family) => {
                licence_classes.insert(family.id, family.licence_class);
            }
            Err(error) => problems.push(problem(
                CatalogProblemCode::FamilyUnreadable,
                &meta.id,
                format!(
                    "The family `{}` does not fit the schema this Fire reads: {error}.",
                    meta.id
                ),
            )),
        }
    }

    let pins: BTreeMap<&str, &ArtifactEntry> = artifacts
        .iter()
        .map(|entry| (entry.pin.id.as_str(), entry))
        .collect();

    let mut entries = Vec::new();
    for meta in &models.models {
        // Part by part (spec F03, D-F03-63): a build, a quality row or a hint this Fire cannot
        // read costs itself, and the entry's own members decide whether there is a model.
        let (model, unread) = match ModelEntry::from_meta_by_parts(meta) {
            Ok(read) => read,
            Err(error) => {
                problems.push(CatalogProblem {
                    slot: slot_named(meta),
                    ..problem(
                        CatalogProblemCode::EntryUnreadable,
                        &meta.id,
                        format!(
                            "The model entry `{}` does not fit the schema this Fire reads, so it \
                             is left out: {error}.",
                            meta.id
                        ),
                    )
                });
                continue;
            }
        };
        for part in &unread {
            let (code, what) = if part.is_build() {
                (CatalogProblemCode::BuildUnreadable, "build")
            } else {
                (CatalogProblemCode::PartUnreadable, part.list)
            };
            problems.push(CatalogProblem {
                slot: Some(model.slot),
                ..problem(
                    code,
                    if part.is_build() {
                        &part.subject
                    } else {
                        &model.id
                    },
                    format!(
                        "The {what} `{}` of the model `{}` does not fit the schema this Fire \
                         reads, so it is left out: {}.",
                        part.subject, model.id, part.detail
                    ),
                )
            });
        }

        let licence_class = licence_classes.get(&model.family).copied();
        // An unreadable family has been reported already; only a family the release does not
        // carry at all is "missing".
        if licence_class.is_none() && !families_seen.contains(model.family.as_str()) {
            problems.push(problem(
                CatalogProblemCode::FamilyMissing,
                &model.id,
                format!(
                    "The model `{}` names the family `{}`, which this release does not carry.",
                    model.id, model.family
                ),
            ));
        }

        if model.slot == Slot::Text && (model.context.is_none() || model.architecture.is_none()) {
            problems.push(problem(
                CatalogProblemCode::PlanningFieldsMissing,
                &model.id,
                format!(
                    "The text model `{}` lacks its `context` or its `architecture`, so its memory \
                     cannot be planned.",
                    model.id
                ),
            ));
        }

        let files = model
            .artifacts
            .iter()
            .map(|file| join(&model.id, file, &pins, &mut problems))
            .collect();

        entries.push(CatalogEntry {
            model,
            licence_class,
            artifacts: files,
        });
    }

    Catalog { entries, problems }
}

/// One file of a model with what its pin says.
fn join(
    model: &str,
    file: &ModelArtifact,
    pins: &BTreeMap<&str, &ArtifactEntry>,
    problems: &mut Vec<CatalogProblem>,
) -> CatalogArtifact {
    let mut joined = CatalogArtifact {
        artifact: KbRef(file.artifact.clone()),
        format: file.format,
        quant: file.quant.clone(),
        bpw: file.bpw,
        trust: file.trust,
        engines: file.engines.iter().cloned().map(KbRef).collect(),
        bytes: None,
        sha256: None,
        gated: None,
        restricted: None,
        requires_acceptance: None,
        // Each part with its pin's size; a part without a pin is said, as a file is, and the
        // estimator then has no size for the model (spec F06, D-F06-77).
        parts: file
            .parts
            .iter()
            .map(|part| {
                let bytes = pins
                    .get(part.artifact.as_str())
                    .map(|entry| entry.pin.bytes);
                if bytes.is_none() {
                    problems.push(problem(
                        CatalogProblemCode::PinMissing,
                        &part.artifact,
                        format!(
                            "The model `{model}` names `{}` as its part `{}`, which this \
                             release has no pin for, so its size is not known and it cannot be \
                             fetched.",
                            part.artifact, part.role
                        ),
                    ));
                }
                CatalogPart {
                    role: part.role.clone(),
                    artifact: KbRef(part.artifact.clone()),
                    bytes,
                }
            })
            .collect(),
        folder: Vec::new(),
        untested: None,
    };

    let Some(entry) = pins.get(file.artifact.as_str()) else {
        problems.push(problem(
            CatalogProblemCode::PinMissing,
            &file.artifact,
            format!(
                "The model `{model}` names the file `{}`, which this release has no pin for, so \
                 its size is not known and it cannot be fetched.",
                file.artifact
            ),
        ));
        return joined;
    };
    let pin = &entry.pin;
    if pin.kind != PinKind::ModelFile {
        problems.push(problem(
            CatalogProblemCode::PinNotAModelFile,
            &file.artifact,
            format!(
                "The model `{model}` names `{}`, whose pin is of kind `{}` and not a model file.",
                file.artifact,
                pin.kind.as_str()
            ),
        ));
        return joined;
    }

    joined.bytes = Some(pin.bytes);
    joined.sha256 = Some(pin.sha256.clone());
    // A build that is a folder (D-F05-34): its size is the sum of its files' pins. One whose
    // folder is refused is not offered: it stays in, as a file without a pin does, with no
    // size, so that a reader sees both that it exists and why it cannot be used.
    if !file.folder.is_empty() {
        match folder(model, file, pins) {
            Ok(files) => {
                joined.bytes = Some(files.iter().map(|found| found.bytes).sum());
                joined.folder = files;
            }
            Err(found) => {
                problems.push(found);
                joined.bytes = None;
            }
        }
    }
    joined.gated = pin.gated;
    joined.requires_acceptance = pin.requires_acceptance;
    // The pin carries the restriction as the knowledge base wrote it. A word outside the closed
    // list is left absent rather than read as one of the others.
    joined.restricted = pin
        .restricted
        .as_deref()
        .and_then(|word| serde_json::from_value::<Restriction>(word.into()).ok());
    joined
}

/// The slot an entry's frontmatter names, where that word reads.
fn slot_named(meta: &fire_types::kb::ArticleMeta) -> Option<Slot> {
    meta.extra
        .get("slot")
        .and_then(|word| serde_json::from_value(word.clone()).ok())
}

fn problem(code: CatalogProblemCode, subject: &str, detail: String) -> CatalogProblem {
    CatalogProblem {
        slot: None,
        code,
        subject: subject.to_owned(),
        detail,
    }
}

/// The catalog's entries for one slot, in the catalog's order.
pub fn for_slot(catalog: &Catalog, slot: Slot) -> impl Iterator<Item = &CatalogEntry> {
    catalog
        .entries
        .iter()
        .filter(move |entry| entry.model.slot == slot)
}

/// The catalog's entries whose status says they are still offered.
///
/// An entry that is not offered stays in the catalog, so that a model already on the machine can
/// still be named; it only stops being proposed.
pub fn offered(catalog: &Catalog) -> impl Iterator<Item = &CatalogEntry> {
    catalog
        .entries
        .iter()
        .filter(|entry| entry.model.status.is_offered())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::kb::{ArticleStatus, ArtifactsIndex};
    use serde_json::{Value, json};

    /// `index/models.json` and `index/artifacts.json` of a real release, as the knowledge base's
    /// compiler wrote them. See the note in the folder for the commit they came from.
    const MODELS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/models.json");
    const ARTIFACTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/artifacts.json");

    fn release() -> (ModelsIndex, ArtifactsIndex) {
        (
            serde_json::from_str(MODELS).unwrap(),
            serde_json::from_str(ARTIFACTS).unwrap(),
        )
    }

    /// The release's own indices as JSON, for a test that takes something away from them.
    fn release_json() -> (Value, Value) {
        (
            serde_json::from_str(MODELS).unwrap(),
            serde_json::from_str(ARTIFACTS).unwrap(),
        )
    }

    fn build(models: Value, artifacts: Value) -> Catalog {
        let models: ModelsIndex = serde_json::from_value(models).unwrap();
        let artifacts: ArtifactsIndex = serde_json::from_value(artifacts).unwrap();
        catalog(&models, &artifacts.items)
    }

    #[test]
    fn a_real_release_joins_without_a_problem() {
        let (models, artifacts) = release();
        let built = catalog(&models, &artifacts.items);
        assert_eq!(built.problems, [], "the published catalog is whole");
        assert_eq!(built.entries.len(), models.models.len());
        assert!(built.entries.len() >= 10);

        // The order is the release's, which is sorted by id.
        let ids: Vec<&str> = built
            .entries
            .iter()
            .map(|entry| entry.model.id.as_str())
            .collect();
        let mut sorted = ids.clone();
        sorted.sort_unstable();
        assert_eq!(ids, sorted);

        for entry in &built.entries {
            assert!(entry.licence_class.is_some(), "{}", entry.model.id);
            assert_eq!(entry.artifacts.len(), entry.model.artifacts.len());
            for file in &entry.artifacts {
                // Every size is the pin's, to the byte.
                let pin = artifacts.pin(file.artifact.as_str()).unwrap();
                assert_eq!(file.bytes, Some(pin.pin.bytes), "{}", file.artifact);
                assert_eq!(file.sha256.as_deref(), Some(pin.pin.sha256.as_str()));
                assert_ne!(file.engines.len(), 0);
            }
        }
    }

    #[test]
    fn a_file_without_a_pin_stays_in_the_entry_with_no_size() {
        let (models, mut artifacts) = release_json();
        let first_file = models["models"][0]["artifacts"][0]["artifact"]
            .as_str()
            .unwrap()
            .to_owned();
        let model = models["models"][0]["id"].as_str().unwrap().to_owned();
        artifacts["items"]
            .as_array_mut()
            .unwrap()
            .retain(|item| item["pin"]["id"] != first_file.as_str());

        let built = build(models, artifacts);
        assert_eq!(built.problems.len(), 1);
        assert_eq!(built.problems[0].code, CatalogProblemCode::PinMissing);
        assert_eq!(built.problems[0].subject, first_file);
        assert!(built.problems[0].detail.contains(&model));

        let file = built.entry(&model).unwrap().artifact(&first_file).unwrap();
        assert_eq!(file.bytes, None, "a size is never derived");
        assert_eq!(file.sha256, None);
    }

    #[test]
    fn a_pin_that_is_not_a_model_file_gives_no_size() {
        let (models, mut artifacts) = release_json();
        let first_file = models["models"][0]["artifacts"][0]["artifact"]
            .as_str()
            .unwrap()
            .to_owned();
        for item in artifacts["items"].as_array_mut().unwrap() {
            if item["pin"]["id"] == first_file.as_str() {
                item["pin"]["kind"] = json!("tool");
            }
        }
        let built = build(models, artifacts);
        assert_eq!(built.problems.len(), 1);
        assert_eq!(built.problems[0].code, CatalogProblemCode::PinNotAModelFile);
        let model = built.entries[0].model.id.clone();
        assert_eq!(
            built
                .entry(&model)
                .unwrap()
                .artifact(&first_file)
                .unwrap()
                .bytes,
            None
        );
    }

    #[test]
    fn an_entry_that_does_not_fit_the_schema_is_reported_and_left_out() {
        let (mut models, artifacts) = release_json();
        let total = models["models"].as_array().unwrap().len();
        let broken = models["models"][1]["id"].as_str().unwrap().to_owned();
        // A boolean where the schema has three words: the defect of the first milestone.
        models["models"][1]["licence"]["commercial"] = json!(true);

        let built = build(models, artifacts);
        assert_eq!(built.entries.len(), total - 1, "the others are all there");
        assert!(built.entry(&broken).is_none());
        assert_eq!(built.problems.len(), 1);
        assert_eq!(built.problems[0].code, CatalogProblemCode::EntryUnreadable);
        assert_eq!(built.problems[0].subject, broken);
    }

    #[test]
    fn a_missing_family_and_an_unreadable_one_are_told_apart() {
        let (mut models, artifacts) = release_json();
        let family = models["families"][0]["id"].as_str().unwrap().to_owned();
        let members = models["models"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|model| model["family"] == family.as_str())
            .count();
        assert!(members > 0);

        let mut unreadable = models.clone();
        unreadable["families"][0]["licence_class"] = json!("generous");
        let built = build(unreadable, artifacts.clone());
        let codes: Vec<_> = built.problems.iter().map(|found| found.code).collect();
        assert_eq!(codes, [CatalogProblemCode::FamilyUnreadable]);

        models["families"].as_array_mut().unwrap().remove(0);
        let built = build(models, artifacts);
        assert_eq!(built.problems.len(), members);
        assert!(
            built
                .problems
                .iter()
                .all(|found| found.code == CatalogProblemCode::FamilyMissing)
        );
        assert!(
            built
                .entries
                .iter()
                .filter(|entry| entry.model.family == family)
                .all(|entry| entry.licence_class.is_none())
        );
    }

    #[test]
    fn a_text_model_without_its_layers_is_reported_and_kept() {
        let (mut models, artifacts) = release_json();
        let model = models["models"][0]["id"].as_str().unwrap().to_owned();
        models["models"][0]
            .as_object_mut()
            .unwrap()
            .remove("architecture");
        let built = build(models, artifacts);
        assert_eq!(built.problems.len(), 1);
        assert_eq!(
            built.problems[0].code,
            CatalogProblemCode::PlanningFieldsMissing
        );
        assert!(built.entry(&model).is_some(), "it can still be shown");
    }

    #[test]
    fn the_views_filter_by_slot_and_by_status() {
        let (mut models, artifacts) = release_json();
        let retired = models["models"][0]["id"].as_str().unwrap().to_owned();
        models["models"][0]["status"] = json!("deprecated");
        let built = build(models, artifacts);

        let text: Vec<_> = for_slot(&built, Slot::Text).collect();
        assert_eq!(
            text.len(),
            built.entries.len(),
            "the first catalog is all text"
        );
        assert_eq!(for_slot(&built, Slot::Stt).count(), 0);

        assert_eq!(
            built.entry(&retired).unwrap().model.status,
            ArticleStatus::Deprecated
        );
        assert_eq!(offered(&built).count(), built.entries.len() - 1);
        assert!(offered(&built).all(|entry| entry.model.id != retired));
    }

    #[test]
    fn an_empty_release_is_an_empty_catalog() {
        // What a release from before the first model entry carries.
        let models: ModelsIndex = serde_json::from_value(json!({
            "schema": "ever-fire/kb@1", "index": "models", "families": [], "models": []
        }))
        .unwrap();
        let built = catalog(&models, &[]);
        assert_eq!(built.entries.len(), 0);
        assert_eq!(built.problems, []);
    }

    /// The real release with a folder stated on its first model's first build: that build's
    /// own file and three more pins of model files, which are only sizes and digests here.
    /// Answers the indices, the model, the build and each file's pin id and size.
    fn with_a_folder(paths: [&str; 4]) -> (Value, Value, String, String, Vec<(String, u64)>) {
        let (mut models, artifacts) = release_json();
        let model = models["models"][0]["id"].as_str().unwrap().to_owned();
        let own = models["models"][0]["artifacts"][0]["artifact"]
            .as_str()
            .unwrap()
            .to_owned();
        let size = |id: &str| {
            artifacts["items"]
                .as_array()
                .unwrap()
                .iter()
                .find(|item| item["pin"]["id"] == id)
                .unwrap()["pin"]["bytes"]
                .as_u64()
                .unwrap()
        };
        let mut files = vec![(own.clone(), size(&own))];
        files.extend(
            artifacts["items"]
                .as_array()
                .unwrap()
                .iter()
                .filter(|item| {
                    item["pin"]["kind"] == "model-file" && item["pin"]["id"] != own.as_str()
                })
                .take(3)
                .map(|item| {
                    (
                        item["pin"]["id"].as_str().unwrap().to_owned(),
                        item["pin"]["bytes"].as_u64().unwrap(),
                    )
                }),
        );
        assert_eq!(files.len(), 4);
        models["models"][0]["artifacts"][0]["folder"] = files
            .iter()
            .zip(paths)
            .map(|((id, _), path)| json!({ "path": path, "artifact": id }))
            .collect();
        (models, artifacts, model, own, files)
    }

    const PATHS: [&str; 4] = [
        "weights.bin",
        "settings.json",
        "words/list.txt",
        "words/merges.txt",
    ];

    #[test]
    fn a_build_that_is_a_folder_is_the_sum_of_its_files() {
        let (models, artifacts, model, own, files) = with_a_folder(PATHS);
        let built = build(models, artifacts);
        assert_eq!(built.problems, []);
        let entry = built
            .entries
            .iter()
            .find(|entry| entry.model.id == model)
            .unwrap();
        let file = entry.artifact(&own).unwrap();
        // Each file under its path, with its pin's size and digest; the build's size is the sum.
        assert_eq!(
            file.folder
                .iter()
                .map(|found| (found.path.as_str(), found.artifact.as_str(), found.bytes))
                .collect::<Vec<_>>(),
            PATHS
                .iter()
                .zip(&files)
                .map(|(path, (id, bytes))| (*path, id.as_str(), *bytes))
                .collect::<Vec<_>>()
        );
        assert!(file.folder.iter().all(|found| found.sha256.len() == 64));
        assert_eq!(
            file.bytes,
            Some(files.iter().map(|(_, bytes)| bytes).sum::<u64>())
        );
        // Every other build of the release is the one file it was.
        assert!(
            built
                .entries
                .iter()
                .flat_map(|entry| &entry.artifacts)
                .filter(|other| other.artifact.as_str() != own)
                .all(|other| other.folder.is_empty())
        );
        // A build that states none is written as it was before there could be one.
        let plain = serde_json::to_value(&entry.artifacts[1..]).unwrap();
        assert!(!plain.to_string().contains("\"folder\""), "{plain}");
    }

    /// `KR-FREQ-8`: the build's own file is named in its folder exactly once. Under two paths
    /// the build is kept out — with no size, so nothing counts the file twice — and every
    /// other build is read.
    #[test]
    fn a_folder_that_names_its_builds_own_file_twice_keeps_the_build_out() {
        let (mut models, artifacts, model, own, _) = with_a_folder(PATHS);
        models["models"][0]["artifacts"][0]["folder"][1]["artifact"] = json!(own.clone());
        let built = build(models, artifacts);
        assert_eq!(built.problems.len(), 1, "{:?}", built.problems);
        assert_eq!(
            (built.problems[0].code, built.problems[0].subject.as_str()),
            (CatalogProblemCode::FolderPathRefused, own.as_str())
        );
        assert!(
            built.problems[0].detail.contains("more than once"),
            "{}",
            built.problems[0].detail
        );
        let entry = built.entry(&model).unwrap();
        let file = entry.artifact(&own).unwrap();
        assert_eq!((file.bytes, file.folder.len()), (None, 0));
        assert!(
            entry.artifacts[1..]
                .iter()
                .all(|other| other.bytes.is_some())
        );
    }

    #[test]
    fn a_folder_this_fire_does_not_lay_out_keeps_its_build_out_and_no_other() {
        let long = format!("a/{}", "b".repeat(255));
        let refused: Vec<[&str; 4]> = vec![
            // A path that leaves the folder, an absolute one, an empty component.
            ["weights.bin", "../settings.json", "words/list.txt", "x"],
            ["weights.bin", "/settings.json", "words/list.txt", "x"],
            ["weights.bin", "words//list.txt", "y", "x"],
            // A character outside the list, a component that starts or ends wrongly, a device.
            ["weights.bin", "set:tings.json", "y", "x"],
            ["weights.bin", "back\\slash", "y", "x"],
            ["weights.bin", ".hidden", "y", "x"],
            ["weights.bin", "-dash", "y", "x"],
            ["weights.bin", "ends.", "y", "x"],
            ["weights.bin", "words/NUL.txt", "y", "x"],
            ["weights.bin", "com1", "y", "x"],
            // Too deep, too long.
            ["weights.bin", "1/2/3/4/5/6/7/8/9", "y", "x"],
            ["weights.bin", long.as_str(), "y", "x"],
            // Two that are one name, and a file that is a folder of another.
            ["weights.bin", "Weights.BIN", "y", "x"],
            ["weights.bin", "words", "words/list.txt", "x"],
            ["weights.bin", "words", "words-more", "words/list.txt"],
        ];
        for paths in refused {
            let (models, artifacts, model, own, _) = with_a_folder(paths);
            let total = models["models"].as_array().unwrap().len();
            let built = build(models, artifacts);
            assert_eq!(built.problems.len(), 1, "{paths:?}: {:?}", built.problems);
            let problem = &built.problems[0];
            assert_eq!(
                problem.code,
                CatalogProblemCode::FolderPathRefused,
                "{paths:?}"
            );
            assert_eq!(problem.subject, own, "{paths:?}");
            // The build stays in with no size and no folder; every model is still read.
            assert_eq!(built.entries.len(), total);
            let entry = built
                .entries
                .iter()
                .find(|entry| entry.model.id == model)
                .unwrap();
            let file = entry.artifact(&own).unwrap();
            assert_eq!((file.bytes, file.folder.len()), (None, 0), "{paths:?}");
            assert!(
                entry.artifacts[1..]
                    .iter()
                    .all(|other| other.bytes.is_some())
            );
        }
        // Eight components and 256 characters are within the form.
        let deep = "1/2/3/4/5/6/7/8";
        let longest = format!("a/{}", "b".repeat(254));
        let (models, artifacts, ..) = with_a_folder(["weights.bin", deep, longest.as_str(), "x y"]);
        assert_eq!(build(models, artifacts).problems, []);

        // A member this Fire does not read, parts beside the folder, and a folder without the
        // build's own file: the same code, each with its own sentence.
        let (mut models, artifacts, ..) = with_a_folder(PATHS);
        models["models"][0]["artifacts"][0]["folder"][1]["placed"] = json!("copy");
        let built = build(models, artifacts);
        assert_eq!(
            built.problems[0].code,
            CatalogProblemCode::FolderPathRefused
        );
        assert!(built.problems[0].detail.contains("placed"));

        let (mut models, artifacts, _, _, files) = with_a_folder(PATHS);
        models["models"][0]["artifacts"][0]["parts"] =
            json!([{ "role": "words", "artifact": files[1].0 }]);
        let built = build(models, artifacts);
        assert_eq!(
            built.problems[0].code,
            CatalogProblemCode::FolderPathRefused
        );

        let (mut models, artifacts, _, _, files) = with_a_folder(PATHS);
        models["models"][0]["artifacts"][0]["folder"][0]["artifact"] = json!(files[1].0);
        let built = build(models, artifacts);
        assert_eq!(
            built.problems[0].code,
            CatalogProblemCode::FolderPathRefused
        );
        assert!(
            built.problems[0]
                .detail
                .contains("its own file is not among")
        );

        // A file of the folder without a pin: the build has no size, and the problem names the
        // pin that is missing.
        let (models, mut artifacts, model, own, files) = with_a_folder(PATHS);
        artifacts["items"]
            .as_array_mut()
            .unwrap()
            .retain(|item| item["pin"]["id"] != files[2].0.as_str());
        let built = build(models, artifacts);
        let about: Vec<_> = built
            .problems
            .iter()
            .filter(|problem| {
                problem.code == CatalogProblemCode::PinMissing && problem.subject == files[2].0
            })
            .collect();
        assert!(!about.is_empty(), "{:?}", built.problems);
        let entry = built
            .entries
            .iter()
            .find(|entry| entry.model.id == model)
            .unwrap();
        assert_eq!(entry.artifact(&own).unwrap().bytes, None);
    }
}

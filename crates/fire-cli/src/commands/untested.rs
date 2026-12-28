// SPDX-License-Identifier: Apache-2.0
//! A model named by its hub repository (spec F15, D-F15-61; spec F09, D-F09-142).
//!
//! `--model` takes a model's id, or a hub repository as `owner/name`, with `:<label>` after it
//! for one build. A name is looked up in this order, without regard to letter case, and the
//! first that answers is the model:
//!
//! 1. a model of the release, by its id — or one a person took before, by the id Fire gave it;
//! 2. a curated model whose repository it is — with a label, the build of it the label names;
//! 3. a model candidate of the release's tier whose repository it is;
//! 4. the candidates that say they were made from it, the most downloaded first.
//!
//! The last two take what they find (spec F03, D-F03-59) before the run begins, so the run is
//! asked for a model the release in use carries. A name in neither tier is refused, and nothing
//! is looked for on the hub.

use std::path::Path;

use fire_kb::Kb;
use fire_types::kb::candidate::is_repo;
use fire_types::kb::{ModelEntry, Slot};

use crate::build_info;
use crate::commands::plan;
use crate::exit::CliError;

/// The model `name` asks for, as a run is asked for it: a model id of the release in use, which
/// a tier candidate's is once it is taken. `None` when nothing was named.
///
/// # Errors
///
/// Nothing is synced; the name is neither a model nor a hub repository either tier holds (exit
/// 2); the release's tier cannot be read or is not on this machine (exit 20, with its code); a
/// label no build of the candidate has (exit 2); the record of what was taken could not be
/// written.
pub(crate) fn named(root: &Path, name: Option<&str>) -> Result<Option<String>, CliError> {
    let Some(name) = name else {
        return Ok(None);
    };
    let kb = Kb::open(root)?;
    let release = kb
        .release()
        .map_err(|error| plan::not_synced(error, build_info::channel()))?;

    // A model of the release, or one taken before, by its id.
    let taken_ids: Vec<String> = release
        .taken()
        .iter()
        .map(fire_types::candidate::TakenCandidate::model_id)
        .collect();
    if release.models().models.iter().any(|meta| meta.id == name)
        || taken_ids.iter().any(|id| id == name)
    {
        return Ok(Some(name.to_owned()));
    }

    let (repo, label) = match name.split_once(':') {
        Some((repo, label)) => (repo, Some(label)),
        None => (name, None),
    };
    // A curated model whose repository it is, with or without a label: only a name the curated
    // models do not hold reaches the tier.
    if let Some(model) = release
        .models()
        .models
        .iter()
        .filter_map(|meta| ModelEntry::from_meta(meta).ok())
        .find(|model| model.hub.repo.eq_ignore_ascii_case(repo))
    {
        let Some(label) = label else {
            return Ok(Some(model.id));
        };
        // A label names one of its builds, and the run is asked for that file.
        return match model.artifacts.iter().find(|file| {
            file.quant
                .as_deref()
                .is_some_and(|quant| quant.eq_ignore_ascii_case(label))
        }) {
            Some(file) => Ok(Some(file.artifact.clone())),
            None => Err(CliError::usage(format!(
                "`{}` has no build labelled `{label}`; its builds are {}",
                model.id,
                model
                    .artifacts
                    .iter()
                    .filter_map(|file| file.quant.as_deref())
                    .collect::<Vec<_>>()
                    .join(", ")
            ))),
        };
    }
    if !is_repo(repo) {
        return Err(CliError::usage(format!(
            "`{name}` is not a model of release {} of the knowledge base, nor a hub repository \
             written as owner/name: `fire models` lists the models",
            release.release()
        )));
    }

    // A candidate of the tier: its own repository, else the ones made from it.
    let tier = kb.candidates()?;
    let found = match tier.find(repo)? {
        Some(line) => Some(line),
        None => tier.made_from(repo)?.into_iter().next(),
    };
    let found = found.filter(|line| line.slot == Slot::Text);
    let Some(mut line) = found else {
        // The candidates that are folders may hold it, when they are not here (spec F03,
        // D-F03-62): the answer says so, with what fetching them costs, and fetches nothing.
        let folders = tier
            .folders_not_fetched()
            .map(|bytes| {
                format!(
                    "; the release's candidates that are folders are not on this machine and may \
                     name it: `fire kb sync --candidates folders` fetches them ({bytes} bytes)"
                )
            })
            .unwrap_or_default();
        return Err(CliError::usage(format!(
            "`{repo}` is neither a model of release {} of the knowledge base nor a repository its \
             candidates name, as their own or as what they were made from; nothing is looked for \
             on the hub{folders}",
            release.release()
        )));
    };
    if let Some(label) = label {
        let labels: Vec<String> = line
            .builds
            .iter()
            .map(|build| build.quant.clone())
            .collect();
        line.builds
            .retain(|build| build.quant.eq_ignore_ascii_case(label));
        if line.builds.is_empty() {
            return Err(CliError::usage(format!(
                "`{}` has no build labelled `{label}`; its builds are {}",
                line.repo,
                labels.join(", ")
            )));
        }
    }
    let lock = crate::writer::acquire(root, "plan", build_info::VERSION)?;
    let held = fire_kb::candidates::take(kb.store(), &lock, line, &tier)?;
    Ok(Some(held.model_id()))
}

/// The models `--model` named: the text slot's, and each other slot's (D-F09-146).
pub(crate) type NamedModels = (Option<String>, Vec<(Slot, String)>);

/// The models `--model` named, by slot (spec F09, D-F09-146; F15, D-F15-62): `<slot>=<name>`
/// for a slot, a plain `<name>` for the text slot. Each slot once, and only a slot the run
/// plans. The names are as typed; [`named_models`] looks them up.
///
/// # Errors
///
/// A word before `=` that is no slot, a slot named twice, and a slot the run does not plan are
/// usage errors that say which.
pub(crate) fn models_asked(values: &[String], slots: &[Slot]) -> Result<NamedModels, CliError> {
    let mut text = None;
    let mut others: Vec<(Slot, String)> = Vec::new();
    for value in values {
        let (slot, name) = match value.split_once('=') {
            Some((word, name)) => {
                let slot: Slot =
                    serde_json::from_value(serde_json::Value::String(word.trim().to_owned()))
                        .map_err(|_| {
                            CliError::usage(format!(
                                "--model: `{word}` is not a slot; the slots are text, embeddings, \
                         rerank, stt, tts, image, video and realtime"
                            ))
                        })?;
                (slot, name.trim())
            }
            None => (Slot::Text, value.trim()),
        };
        if name.is_empty() {
            return Err(CliError::usage(format!(
                "--model: `{value}` names no model"
            )));
        }
        let named_before = if slot == Slot::Text {
            text.is_some()
        } else {
            others.iter().any(|(held, _)| *held == slot)
        };
        if named_before {
            return Err(CliError::usage(format!(
                "--model: the {} slot is named twice; name each slot's model once",
                slot.as_str()
            )));
        }
        if !slots.contains(&slot) {
            return Err(CliError::usage(format!(
                "--model: this run does not plan the {} slot; add it to --slots",
                slot.as_str()
            )));
        }
        if slot == Slot::Text {
            text = Some(name.to_owned());
        } else {
            others.push((slot, name.to_owned()));
        }
    }
    Ok((text, others))
}

/// The models `--model` named, looked up (spec F09, D-F09-146): the text slot's as [`named`]
/// looks one up, and each other slot's as a model of the release, by its id or its curated
/// repository. The knowledge base's candidates are text models, so a name for another slot is
/// never looked for among them, and nothing is looked for on the hub.
///
/// # Errors
///
/// As [`models_asked`] and [`named`]; and a name for another slot that is no model of the
/// release, or a model of another slot.
pub(crate) fn named_models(
    root: &Path,
    values: &[String],
    slots: &[Slot],
) -> Result<NamedModels, CliError> {
    let (text, others) = models_asked(values, slots)?;
    let text = named(root, text.as_deref())?;
    if others.is_empty() {
        return Ok((text, Vec::new()));
    }
    let kb = Kb::open(root)?;
    let release = kb
        .release()
        .map_err(|error| plan::not_synced(error, build_info::channel()))?;
    let models: Vec<ModelEntry> = release
        .models()
        .models
        .iter()
        .filter_map(|meta| ModelEntry::from_meta(meta).ok())
        .collect();
    let mut found = Vec::new();
    for (slot, name) in others {
        let (repo, label) = match name.split_once(':') {
            Some((repo, label)) => (repo, Some(label)),
            None => (name.as_str(), None),
        };
        let entry = models.iter().find(|model| {
            (label.is_none() && model.id == name) || model.hub.repo.eq_ignore_ascii_case(repo)
        });
        let Some(entry) = entry else {
            return Err(CliError::usage(format!(
                "`{name}` is not a model of release {} of the knowledge base for the {} slot; \
                 the knowledge base's candidates nobody here has run are text models, and \
                 nothing is looked for on the hub",
                release.release(),
                slot.as_str()
            )));
        };
        if entry.slot != slot {
            return Err(CliError::usage(format!(
                "`{}` is a model of the {} slot, not of the {} slot",
                entry.id,
                entry.slot.as_str(),
                slot.as_str()
            )));
        }
        // A label names one of its builds, as for the text slot.
        let id = match label {
            None => entry.id.clone(),
            Some(label) => entry
                .artifacts
                .iter()
                .find(|file| {
                    file.quant
                        .as_deref()
                        .is_some_and(|quant| quant.eq_ignore_ascii_case(label))
                })
                .map(|file| file.artifact.clone())
                .ok_or_else(|| {
                    CliError::usage(format!("`{}` has no build labelled `{label}`", entry.id))
                })?,
        };
        found.push((slot, id));
    }
    Ok((text, found))
}

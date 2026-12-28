// SPDX-License-Identifier: Apache-2.0
//! The model files found on this machine, as a run hands them to the store and the plan (spec
//! F05, D-F05-45, D-F05-46).
//!
//! The probe lists the files of the stores the scan found, each with its path as a person sees
//! it and its size. The store reads no environment: each path is made whole here. A setup run,
//! which holds the lock, has the store read the digest of each file whose size is a model pin's
//! and remember it; a plan then offers a pin from a file remembered as that pin's, and the
//! action adopts it, reading it whole once more.

use std::collections::BTreeSet;

use fire_kb::Release;
use fire_state::{StateDir, StateLock};
use fire_store::{Bring, Candidate, Store};
use fire_types::kb::{ArtifactPin, PinKind};
use fire_types::{FoundSource, ModelStore, StoreLayout};

/// The files the probe found, with their paths made whole. A file whose path cannot be made
/// whole is left out: it cannot be read, and nothing is offered from it.
pub(crate) fn candidates(stores: &[ModelStore]) -> Vec<Candidate> {
    stores
        .iter()
        .filter(|store| store.exists && store.readable)
        .flat_map(|store| {
            let digest_named = matches!(
                store.layout,
                StoreLayout::ContentAddressed | StoreLayout::HubCache
            );
            store.models.iter().filter_map(move |model| {
                Some(Candidate {
                    path: fire_probe::paths::expand(&model.path)?,
                    shown: model.path.clone(),
                    store: store.kind.clone(),
                    digest_named,
                })
            })
        })
        .collect()
}

/// The sizes of the release's model files that are downloads: a found file of another size is
/// never read.
pub(crate) fn sizes(release: &Release) -> BTreeSet<u64> {
    release
        .artifacts()
        .iter()
        .map(|entry| &entry.pin)
        .filter(|pin| pin.kind == PinKind::ModelFile && !pin.urls.is_empty())
        .map(|pin| pin.bytes)
        .collect()
}

/// Has the store read and remember the digest of each candidate of a model pin's size that it
/// has not read already (D-F05-46), saying each file it read on standard error when `say` is
/// set. A cancel keeps what was read, and the run goes on: what is not read is not offered.
pub(crate) fn read(
    dir: &StateDir,
    lock: &StateLock,
    candidates: &[Candidate],
    release: &Release,
    say: bool,
) {
    let cancel = std::sync::atomic::AtomicBool::new(false);
    let mut told = |found: &Candidate, bytes: u64| {
        if say {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr(),
                "read {} ({bytes} bytes), a file found on this machine, to see which build it is",
                found.shown
            );
        }
    };
    let _ = Store::new(dir, lock).read_found(candidates, &sizes(release), &cancel, &mut told);
}

/// Which found file a pin is, by what the store remembers and while the file is still what was
/// read, and how it would be brought in: linked only where [`Bring::for_found`] allows it.
pub(crate) fn lookup<'a>(
    dir: &'a StateDir,
    candidates: &'a [Candidate],
    system_scope: bool,
) -> impl Fn(&ArtifactPin) -> Option<FoundSource> + 'a {
    move |pin| {
        fire_store::adoptable(dir, pin, candidates).map(|found| FoundSource {
            store: found.store.clone(),
            link: Bring::for_found(system_scope, found.digest_named) == Bring::LinkOrCopy,
        })
    }
}

/// What a review recorded of each found file (spec F05, D-F05-46): for the pin of each of its
/// downloads, the found file it says is adopted, from the store it names and linked or copied
/// as it says; nothing for a pin it downloads. A run carried on resolves its list again on this
/// and not on what is remembered now, so the list it checks against the approved digest is the
/// one that was approved; each adoption still reads its file when it is carried out (D-F05-45).
pub(crate) fn as_reviewed(
    review: &fire_agent::Review,
) -> impl Fn(&ArtifactPin) -> Option<FoundSource> + '_ {
    move |pin| reviewed_as(review, &pin.id)
}

/// The found file `review` says the pin `artifact` is adopted from, if any.
fn reviewed_as(review: &fire_agent::Review, artifact: &str) -> Option<FoundSource> {
    review
        .downloads
        .iter()
        .find(|download| download.artifact.as_str() == artifact)
        .and_then(|download| download.found.clone())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// A review says which found file each pin is, as its download row recorded it,
    /// and nothing of a pin it downloads or does not list.
    #[test]
    fn a_review_says_which_found_file_each_pin_is() {
        let mut review: fire_agent::Review =
            serde_json::from_str(include_str!("../tests/fixtures/m2-review.json")).unwrap();
        let found = FoundSource {
            store: fire_types::KbRef::from("store.example"),
            link: false,
        };
        let mut downloaded = review.downloads[0].clone();
        downloaded.artifact = fire_types::KbRef::from("model.other.gguf.q8-0");
        downloaded.found = None;
        review.downloads[0].found = Some(found.clone());
        review.downloads.push(downloaded);
        let adopted = review.downloads[0].artifact.as_str().to_owned();
        assert_eq!(reviewed_as(&review, &adopted), Some(found));
        assert_eq!(reviewed_as(&review, "model.other.gguf.q8-0"), None);
        assert_eq!(reviewed_as(&review, "model.nowhere.gguf"), None);
    }

    /// The probe's stores, as the plan reads them: each found file of a readable store, with its
    /// path made whole and whether its store names files by their digest.
    #[test]
    fn a_found_file_of_a_readable_store_is_a_candidate() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder
            .path()
            .join("model.gguf")
            .to_string_lossy()
            .into_owned();
        let profile_part = serde_json::json!([
            { "kind": "scan.example-models", "path": folder.path().to_string_lossy(),
              "exists": true, "readable": true, "layout": "content_addressed", "truncated": false,
              "models": [{ "path": path, "format": "gguf", "size_bytes": 5, "inspected": false,
                           "architecture": null, "name": null, "file_type": null,
                           "bits_per_weight": null, "context_length": null, "block_count": null,
                           "embedding_length": null, "head_count": null, "head_count_kv": null,
                           "tensor_count": null }] },
            { "kind": "scan.unreadable", "path": "/nowhere", "exists": true, "readable": false,
              "layout": "flat_files", "truncated": false,
              "models": [{ "path": "/nowhere/x.gguf", "format": "gguf", "size_bytes": 5,
                           "inspected": false, "architecture": null, "name": null,
                           "file_type": null, "bits_per_weight": null, "context_length": null,
                           "block_count": null, "embedding_length": null, "head_count": null,
                           "head_count_kv": null, "tensor_count": null }] }
        ]);
        let stores: Vec<ModelStore> = serde_json::from_value(profile_part).unwrap();
        let found = candidates(&stores);
        assert_eq!(found.len(), 1);
        assert!(found[0].digest_named);
        assert_eq!(found[0].store.as_str(), "scan.example-models");
    }
}

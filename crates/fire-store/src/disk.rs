// SPDX-License-Identifier: Apache-2.0
//! Disk planning: what one model file would cost on each volume (spec F05, D-F05-9 to D-F05-13).
//!
//! Arithmetic over the pin's size and the free space the probe reported. Nothing is reserved,
//! nothing is written, and no margin is kept: the knowledge base states none, and this crate may
//! not hold one of its own.

use fire_types::kb::ThresholdsPolicy;
use fire_types::profile::{StorageRole, StorageVolume};
use fire_types::{CatalogArtifact, DiskPlan, DiskProblem, DiskProblemCode, VolumeFit};

/// What fetching one model file would cost, against the volumes of a machine profile.
///
/// `thresholds` is the release's thresholds policy when it carries one; it gives the size at or
/// above which a download needs the user's consent.
///
/// # Errors
///
/// [`DiskProblemCode::SizeUnknown`] when the release has no pin for the file: without a size
/// there is nothing to compare, and no size is assumed.
pub fn disk_plan(
    artifact: &CatalogArtifact,
    volumes: &[StorageVolume],
    thresholds: Option<&ThresholdsPolicy>,
) -> Result<DiskPlan, DiskProblem> {
    planned(artifact, volumes, thresholds, None)
}

/// What a build costs when files found on this machine are adopted in place of their download
/// (spec F05, D-F05-46). `found` answers, for the build's file or for each file of a folder
/// build, whether it is found — and then whether it is linked (`Some(true)`) or copied
/// (`Some(false)`) — or `None` for a file that is downloaded. A found file arrives from nowhere:
/// linked it costs no room, copied its bytes once. A file not found is downloaded and kept, as
/// [`disk_plan`] has it. A folder build lays out a copy of every file beside (D-F05-34). Whether
/// what is still downloaded is a large download is judged on it alone; a build wholly found
/// downloads nothing, so the question is not asked.
///
/// # Errors
///
/// [`DiskProblemCode::SizeUnknown`] when the release has no pin for the file.
pub fn adoption_disk_plan(
    artifact: &CatalogArtifact,
    volumes: &[StorageVolume],
    thresholds: Option<&ThresholdsPolicy>,
    found: FoundLink<'_>,
) -> Result<DiskPlan, DiskProblem> {
    planned(artifact, volumes, thresholds, Some(found))
}

/// Whether a file of a build, by its id, is found on this machine: linked (`Some(true)`), copied
/// (`Some(false)`), or downloaded (`None`).
pub type FoundLink<'a> = &'a dyn Fn(&fire_types::KbRef) -> Option<bool>;

/// What a build downloads and what of it is kept in the store, file by file where some of its
/// files are found (D-F05-46); a download keeps what it fetches.
fn arrives_and_kept(
    artifact: &CatalogArtifact,
    size: u64,
    found: Option<FoundLink<'_>>,
) -> (u64, u64) {
    // No byte: a found file arrives from nowhere, and linked it takes no room. Not a number of
    // this crate's own (the discipline of the pure half): the type's default, nothing at all.
    let nothing = u64::default();
    match found {
        None => (size, size),
        Some(found) if artifact.folder.is_empty() => match found(&artifact.artifact) {
            Some(true) => (nothing, nothing),
            Some(false) => (nothing, size),
            None => (size, size),
        },
        Some(found) => {
            artifact
                .folder
                .iter()
                .fold((nothing, nothing), |(download, stored), file| {
                    match found(&file.artifact) {
                        Some(true) => (download, stored),
                        Some(false) => (download, stored.saturating_add(file.bytes)),
                        None => (
                            download.saturating_add(file.bytes),
                            stored.saturating_add(file.bytes),
                        ),
                    }
                })
        }
    }
}

/// The plan of a download (`found` absent) or of a build some of whose files are found.
fn planned(
    artifact: &CatalogArtifact,
    volumes: &[StorageVolume],
    thresholds: Option<&ThresholdsPolicy>,
    found: Option<FoundLink<'_>>,
) -> Result<DiskPlan, DiskProblem> {
    let Some(bytes) = artifact.bytes else {
        return Err(DiskProblem {
            code: DiskProblemCode::SizeUnknown,
            detail: format!(
                "This release has no pin for `{}`, so its size is not known.",
                artifact.artifact
            ),
        });
    };

    let mut problems = Vec::new();

    // What arrives over the network and what is kept, file by file where some are found.
    let size = bytes;
    let (download, stored) = arrives_and_kept(artifact, size, found);
    // Nothing downloaded is no download: whether it is large is not a question for it.
    let nothing_arrives = found.is_some() && download == u64::default();

    let large_download = thresholds.and_then(|policy| policy.large_download_bytes);
    if !nothing_arrives && large_download.is_none() {
        problems.push(DiskProblem {
            code: DiskProblemCode::LargeDownloadSizeNotStated,
            detail: "This release states no size from which a download counts as large, so \
                     whether this one needs that consent cannot be judged."
                .to_owned(),
        });
    }

    // A build that is a folder is laid out from its stored files (D-F05-34): a link costs no
    // room and a copy costs the file's again, and nothing here knows that the store's volume
    // links, so the room asked for is the room of the files and of a copy of each.
    let bytes = if artifact.folder.is_empty() {
        stored
    } else {
        stored.saturating_add(size)
    };

    let fits: Vec<VolumeFit> = volumes.iter().map(|volume| fit(volume, bytes)).collect();

    // The model store is under the state root unless the settings name another folder
    // (`Config::models_dir`), and the probe marks a volume as the model store only in that second
    // case. So the store's volume is the one marked as the model store, and otherwise the one
    // that holds the state root.
    let holding = |role: StorageRole| {
        volumes
            .iter()
            .zip(&fits)
            .find(|(volume, _)| volume.holds.contains(&role))
    };
    let target = holding(StorageRole::ModelStore).or_else(|| holding(StorageRole::StateRoot));
    let (target_id, target_fits) = match target {
        None => {
            problems.push(DiskProblem {
                code: DiskProblemCode::NoStoreVolume,
                detail: "The probe marked no volume as holding the model store or the state \
                         root, so the plan names none. Every volume is listed with whether the \
                         file fits on it."
                    .to_owned(),
            });
            (None, None)
        }
        Some((volume, fit)) => {
            if volume.read_only == Some(true) {
                problems.push(DiskProblem {
                    code: DiskProblemCode::StoreVolumeReadOnly,
                    detail: format!("The model store's volume `{}` is read-only.", volume.mount),
                });
            }
            match (fit.fits, volume.free_bytes) {
                (None, _) | (_, None) => problems.push(DiskProblem {
                    code: DiskProblemCode::FreeSpaceUnknown,
                    detail: format!(
                        "The model store's volume `{}` did not report its free space.",
                        volume.mount
                    ),
                }),
                (Some(false), Some(free)) => problems.push(DiskProblem {
                    code: DiskProblemCode::DoesNotFit,
                    detail: format!(
                        "The file needs {bytes} bytes and the model store's volume `{}` has \
                         {free} free: {} too few.",
                        volume.mount,
                        bytes.saturating_sub(free)
                    ),
                }),
                (Some(true), Some(_)) => {}
            }
            (Some(fit.id.clone()), fit.fits)
        }
    };

    Ok(DiskPlan {
        artifact: artifact.artifact.clone(),
        // The store keeps a file as it arrives and unpacks nothing, so what is downloaded is what
        // stays on disk — and, of a folder, at most a copy of it beside.
        download_bytes: download,
        disk_bytes: bytes,
        // "At or above", as the thresholds policy words it. An adoption is no download at all.
        large_download: if nothing_arrives {
            Some(false)
        } else {
            large_download.map(|limit| download >= limit)
        },
        target: target_id,
        fits: target_fits,
        volumes: fits,
        problems,
    })
}

/// Whether `bytes` fit on one volume, exactly as its free space was reported.
fn fit(volume: &StorageVolume, bytes: u64) -> VolumeFit {
    let fits = volume.free_bytes.map(|free| bytes <= free);
    VolumeFit {
        id: volume.id.to_string(),
        mount: volume.mount.clone(),
        holds: volume.holds.clone(),
        free_bytes: volume.free_bytes,
        free_after_bytes: volume.free_bytes.and_then(|free| free.checked_sub(bytes)),
        fits,
        writable: volume.read_only.map(|read_only| !read_only),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::kb::{ArtifactsIndex, ModelsIndex, PolicyIndex};
    use fire_types::{Catalog, MachineProfile};

    /// A profile F02 recorded from a real machine: two volumes, neither marked as the model store.
    const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");
    /// One recorded from a server, for a machine of another shape.
    const SERVER: &str = include_str!("../../fire-probe/tests/profiles/linux-nvidia-server.json");

    fn profile(text: &str) -> MachineProfile {
        serde_json::from_str(text).unwrap()
    }

    fn real_catalog() -> Catalog {
        let models: ModelsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/models.json"
        ))
        .unwrap();
        let artifacts: ArtifactsIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/artifacts.json"
        ))
        .unwrap();
        crate::catalog(&models, &artifacts.items)
    }

    fn thresholds() -> ThresholdsPolicy {
        let policy: PolicyIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/policy.json"
        ))
        .unwrap();
        ThresholdsPolicy::from_open(policy.thresholds.as_ref().unwrap()).unwrap()
    }

    /// The smallest and the largest file of the real catalog.
    fn smallest_and_largest(catalog: &Catalog) -> (CatalogArtifact, CatalogArtifact) {
        let mut files: Vec<&CatalogArtifact> = catalog
            .entries
            .iter()
            .flat_map(|entry| &entry.artifacts)
            .collect();
        files.sort_by_key(|file| file.bytes);
        (
            (*files.first().unwrap()).clone(),
            (*files.last().unwrap()).clone(),
        )
    }

    #[test]
    fn a_file_is_compared_with_every_volume_exactly() {
        let catalog = real_catalog();
        let (small, large) = smallest_and_largest(&catalog);
        let machine = profile(THIS_MACHINE);
        assert!(machine.storage.len() >= 2);

        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.download_bytes, small.bytes.unwrap());
        assert_eq!(plan.disk_bytes, small.bytes.unwrap());
        assert_eq!(plan.volumes.len(), machine.storage.len());
        for (fit, volume) in plan.volumes.iter().zip(&machine.storage) {
            let free = volume.free_bytes.unwrap();
            assert_eq!(fit.fits, Some(small.bytes.unwrap() <= free));
            assert_eq!(fit.free_after_bytes, free.checked_sub(small.bytes.unwrap()));
            assert_eq!(fit.mount, volume.mount);
        }

        // The largest file of the catalog is tens of gigabytes; this machine's volumes hold less.
        let plan = disk_plan(&large, &machine.storage, Some(&thresholds())).unwrap();
        assert!(plan.volumes.iter().all(|fit| fit.fits == Some(false)));
        assert!(
            plan.volumes
                .iter()
                .all(|fit| fit.free_after_bytes.is_none())
        );
    }

    #[test]
    fn with_no_volume_marked_there_is_no_target_and_every_volume_is_still_listed() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let machine = profile(THIS_MACHINE);
        assert!(
            machine
                .storage
                .iter()
                .all(|volume| !volume.holds.contains(&StorageRole::ModelStore)),
            "this profile was recorded without a model store"
        );
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.target, None);
        assert_eq!(plan.fits, None);
        assert_eq!(plan.volumes.len(), machine.storage.len());
        let codes: Vec<_> = plan.problems.iter().map(|found| found.code).collect();
        assert_eq!(codes, [DiskProblemCode::NoStoreVolume]);
    }

    #[test]
    fn with_no_model_store_marked_the_store_is_where_the_state_root_is() {
        // What a real probe of a machine with default settings reports: the state root's volume
        // is marked, and no volume is marked as the model store, because the store is under the
        // state root unless the settings say otherwise.
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let mut machine = profile(THIS_MACHINE);
        machine.storage[1].holds.push(StorageRole::StateRoot);
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.target.as_deref(), Some(machine.storage[1].id.as_str()));
        assert_eq!(plan.problems, []);

        // A volume marked as the model store wins over the state root's.
        machine.storage[0].holds.push(StorageRole::ModelStore);
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.target.as_deref(), Some(machine.storage[0].id.as_str()));
    }

    #[test]
    fn the_marked_volume_is_the_target_and_says_whether_the_file_fits() {
        let catalog = real_catalog();
        let (small, large) = smallest_and_largest(&catalog);
        let mut machine = profile(THIS_MACHINE);
        // What the probe does when it is told where the store is: it marks the volume.
        machine.storage[0].holds.push(StorageRole::ModelStore);
        let free = machine.storage[0].free_bytes.unwrap();

        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.target.as_deref(), Some(machine.storage[0].id.as_str()));
        assert_eq!(plan.fits, Some(true));
        assert_eq!(plan.problems, []);

        let plan = disk_plan(&large, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.fits, Some(false));
        assert_eq!(plan.problems.len(), 1);
        assert_eq!(plan.problems[0].code, DiskProblemCode::DoesNotFit);
        let short = large.bytes.unwrap() - free;
        assert!(plan.problems[0].detail.contains(&short.to_string()));
    }

    #[test]
    fn the_boundary_is_exact_and_no_margin_is_kept() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let bytes = small.bytes.unwrap();
        let mut machine = profile(THIS_MACHINE);
        machine.storage[0].holds.push(StorageRole::ModelStore);

        machine.storage[0].free_bytes = Some(bytes);
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.fits, Some(true), "exactly enough is enough");
        assert_eq!(plan.volumes[0].free_after_bytes, Some(0));

        machine.storage[0].free_bytes = Some(bytes - 1);
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.fits, Some(false), "one byte short is short");
    }

    #[test]
    fn a_volume_that_did_not_report_free_space_is_not_known_never_fits() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let mut machine = profile(THIS_MACHINE);
        machine.storage[0].holds.push(StorageRole::ModelStore);
        machine.storage[0].free_bytes = None;
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.fits, None);
        assert_eq!(plan.volumes[0].fits, None);
        assert_eq!(plan.problems[0].code, DiskProblemCode::FreeSpaceUnknown);
    }

    #[test]
    fn a_read_only_store_volume_is_said_so() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let mut machine = profile(THIS_MACHINE);
        machine.storage[0].holds.push(StorageRole::ModelStore);
        machine.storage[0].read_only = Some(true);
        let plan = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.volumes[0].writable, Some(false));
        assert!(
            plan.problems
                .iter()
                .any(|found| found.code == DiskProblemCode::StoreVolumeReadOnly)
        );
    }

    #[test]
    fn a_large_download_is_what_the_published_policy_says_it_is() {
        let catalog = real_catalog();
        let policy = thresholds();
        let limit = policy.large_download_bytes.unwrap();
        let machine = profile(SERVER);
        let (small, large) = smallest_and_largest(&catalog);

        // The real catalog has files on both sides of the published size.
        assert!(small.bytes.unwrap() < limit && large.bytes.unwrap() > limit);
        let plan = disk_plan(&small, &machine.storage, Some(&policy)).unwrap();
        assert_eq!(plan.large_download, Some(false));
        let plan = disk_plan(&large, &machine.storage, Some(&policy)).unwrap();
        assert_eq!(plan.large_download, Some(true));

        // Equal is large: the policy says "at or above".
        let mut at_the_limit = small.clone();
        at_the_limit.bytes = Some(limit);
        let plan = disk_plan(&at_the_limit, &machine.storage, Some(&policy)).unwrap();
        assert_eq!(plan.large_download, Some(true));
        at_the_limit.bytes = Some(limit - 1);
        let plan = disk_plan(&at_the_limit, &machine.storage, Some(&policy)).unwrap();
        assert_eq!(plan.large_download, Some(false));
    }

    #[test]
    fn without_a_stated_size_the_consent_is_not_judged() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let machine = profile(SERVER);

        let plan = disk_plan(&small, &machine.storage, None).unwrap();
        assert_eq!(plan.large_download, None);
        assert!(
            plan.problems
                .iter()
                .any(|found| found.code == DiskProblemCode::LargeDownloadSizeNotStated)
        );

        let mut silent = thresholds();
        silent.large_download_bytes = None;
        let plan = disk_plan(&small, &machine.storage, Some(&silent)).unwrap();
        assert_eq!(plan.large_download, None);
    }

    #[test]
    fn a_file_with_no_pin_has_no_plan() {
        let catalog = real_catalog();
        let (mut small, _) = smallest_and_largest(&catalog);
        small.bytes = None;
        let machine = profile(SERVER);
        let error = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap_err();
        assert_eq!(error.code, DiskProblemCode::SizeUnknown);
        assert!(error.detail.contains(small.artifact.as_str()));
    }

    /// A build that is a folder (D-F05-34): what arrives is the sum of its files, and the room
    /// asked for is that and a copy of each, since a volume may refuse a link.
    #[test]
    fn a_folder_is_asked_the_room_of_its_files_and_of_a_copy_of_each() {
        let catalog = real_catalog();
        let (small, _) = smallest_and_largest(&catalog);
        let machine = profile(THIS_MACHINE);
        let size = small.bytes.unwrap();
        let mut folder = small.clone();
        folder.folder = vec![fire_types::CatalogFolderFile {
            path: "weights.bin".to_owned(),
            artifact: small.artifact.clone(),
            bytes: size,
            sha256: small.sha256.clone().unwrap(),
        }];

        let plan = disk_plan(&folder, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.download_bytes, size);
        assert_eq!(plan.disk_bytes, size * 2);
        for (fit, volume) in plan.volumes.iter().zip(&machine.storage) {
            assert_eq!(fit.fits, Some(size * 2 <= volume.free_bytes.unwrap()));
        }
        // Whether the download is a large one is asked of what arrives, not of the room.
        let one_file = disk_plan(&small, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(plan.large_download, one_file.large_download);
    }

    /// A-F05-26 (D-F05-46): an adoption downloads nothing; a link costs no room, a copy the file's
    /// bytes once; a folder build still lays out a copy of its file beside; and no consent for a
    /// download's size is judged — the knowledge base's thresholds are not even asked.
    #[test]
    fn an_adoption_counts_no_download_and_a_copy_once() {
        let catalog = real_catalog();
        let (_, large) = smallest_and_largest(&catalog);
        let machine = profile(THIS_MACHINE);
        let size = large.bytes.unwrap();

        let linked = adoption_disk_plan(&large, &machine.storage, Some(&thresholds()), &|_| {
            Some(true)
        })
        .unwrap();
        assert_eq!((linked.download_bytes, linked.disk_bytes), (0, 0));
        assert_eq!(linked.large_download, Some(false));
        assert!(
            linked
                .problems
                .iter()
                .all(|problem| { problem.code != DiskProblemCode::LargeDownloadSizeNotStated })
        );
        for fit in &linked.volumes {
            assert_eq!(fit.fits, fit.free_bytes.map(|_| true), "no room is asked");
        }

        let copied = adoption_disk_plan(&large, &machine.storage, Some(&thresholds()), &|_| {
            Some(false)
        })
        .unwrap();
        assert_eq!((copied.download_bytes, copied.disk_bytes), (0, size));
        for (fit, volume) in copied.volumes.iter().zip(&machine.storage) {
            assert_eq!(fit.fits, Some(size <= volume.free_bytes.unwrap()));
        }
        // The download of the same file, for the comparison: its bytes, and its consent judged.
        let downloaded = disk_plan(&large, &machine.storage, Some(&thresholds())).unwrap();
        assert_eq!(
            (downloaded.download_bytes, downloaded.disk_bytes),
            (size, size)
        );
        assert_eq!(downloaded.large_download, Some(true));

        let mut folder = large.clone();
        folder.folder = vec![fire_types::CatalogFolderFile {
            path: "weights.bin".to_owned(),
            artifact: large.artifact.clone(),
            bytes: size,
            sha256: large.sha256.clone().unwrap(),
        }];
        let linked = adoption_disk_plan(&folder, &machine.storage, Some(&thresholds()), &|_| {
            Some(true)
        })
        .unwrap();
        assert_eq!((linked.download_bytes, linked.disk_bytes), (0, size));
        let copied = adoption_disk_plan(&folder, &machine.storage, Some(&thresholds()), &|_| {
            Some(false)
        })
        .unwrap();
        assert_eq!((copied.download_bytes, copied.disk_bytes), (0, size * 2));

        // A folder build partly found: the file not found is downloaded and kept, the found one
        // linked, and every file laid out beside.
        let second = fire_types::KbRef::from("artifact.second-part");
        let mut parts = large.clone();
        let half = size / 2;
        parts.folder = vec![
            fire_types::CatalogFolderFile {
                path: "part-1.bin".to_owned(),
                artifact: large.artifact.clone(),
                bytes: half,
                sha256: large.sha256.clone().unwrap(),
            },
            fire_types::CatalogFolderFile {
                path: "part-2.bin".to_owned(),
                artifact: second.clone(),
                bytes: size - half,
                sha256: large.sha256.clone().unwrap(),
            },
        ];
        let first_found = large.artifact.clone();
        let partly = adoption_disk_plan(
            &parts,
            &machine.storage,
            Some(&thresholds()),
            &|id: &fire_types::KbRef| (*id == first_found).then_some(true),
        )
        .unwrap();
        assert_eq!(
            partly.download_bytes,
            size - half,
            "the second file is downloaded"
        );
        assert_eq!(
            partly.disk_bytes,
            (size - half) + size,
            "kept, and every file laid out"
        );
        assert_ne!(partly.large_download, None, "what is downloaded is judged");

        let mut unpinned = large;
        unpinned.bytes = None;
        let error =
            adoption_disk_plan(&unpinned, &machine.storage, None, &|_| Some(true)).unwrap_err();
        assert_eq!(error.code, DiskProblemCode::SizeUnknown);
    }
}

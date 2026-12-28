// SPDX-License-Identifier: Apache-2.0
//! Every recording in a release fixture is this project's own (spec F09, D-F09-168).
//!
//! A fixture is a whole release, so what a release carries is in this repository as well. A
//! recording nobody can name the origin of cannot be: the archive is signed, so it could not be
//! taken out of it later.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use fire_eval::fixtures;
use fire_kb::verify::sha256_hex;

/// The recordings of the knowledge base's `bench/clips/`, whose text and voice its NOTICE states.
const OWN: [(&str, &str); 2] = [
    (
        "speech-en.wav",
        "faaa95053e88aaead247659b606ca0cb48e1d591934a7ed2d073c29d76cb4eef",
    ),
    (
        "speech-en-3s.wav",
        "ffd9168b09c83013fcd39568b99f262966d82847c446766b5492c66a814156c2",
    ),
];

fn recordings(folder: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            recordings(&path, found);
            continue;
        }
        let is_recording = path
            .extension()
            .is_some_and(|ending| ["wav", "mp3", "flac", "ogg"].iter().any(|it| ending == *it));
        if is_recording {
            found.push(path);
        }
    }
}

#[test]
fn every_recording_in_a_release_fixture_is_this_projects_own() {
    let mut releases = 0;
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures::crate_dir().join("fixtures/release")).unwrap() {
        let release = entry.unwrap().path();
        let root = tempfile::tempdir().unwrap();
        let synced = fixtures::sync_release(&release, root.path()).unwrap();
        let number = synced.kb.release().unwrap().release();
        let mut found = Vec::new();
        recordings(&synced.kb.store().release_dir(number).unwrap(), &mut found);
        releases += 1;
        for path in found {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let sha256 = sha256_hex(&std::fs::read(&path).unwrap());
            assert!(
                OWN.contains(&(name.as_str(), sha256.as_str())),
                "{} carries {name} ({sha256}), which is not a recording of this project's",
                release.display()
            );
            checked += 1;
        }
    }
    assert!(releases >= 4, "{releases} release fixtures");
    assert!(checked >= OWN.len(), "no release carries the recordings");
}

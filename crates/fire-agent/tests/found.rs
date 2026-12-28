// SPDX-License-Identifier: Apache-2.0
//! A model's pin that a file found on this machine is, is reviewed as an adoption (spec F05,
//! D-F05-46; A-F05-26): the facts the review's download row is written from say `found`, and
//! ask none of the consents a download asks for its size or the network, as the adoption's own
//! action does not.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fire_agent::{Knowledge, Planner, Site};
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::kb::{ArtifactPin, BundleManifest, ConsentFlag, PinKind};
use fire_types::{FoundSource, KbRef, MachineProfile};
use serde_json::Value;

const RELEASE: &str = "edge-103";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

fn release() -> Arc<Release> {
    let dir = root()
        .join("crates/fire-types/tests/kb")
        .join(RELEASE)
        .join("index");
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let bytes = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
            files.insert(format!("index/{name}"), bytes);
        }
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, &files).unwrap()
}

/// A machine on a metered connection, so that a download of any size asks `metered_network`.
fn metered() -> MachineProfile {
    let path = root().join("crates/fire-eval/fixtures/eval/profiles/apple-16gb.json");
    let mut profile: MachineProfile =
        serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    profile.network.metered = Some(true);
    profile
}

#[test]
fn a_found_model_asks_no_consent_a_download_asks_and_says_it_was_found() {
    let release = release();
    let profile = metered();
    let model = release
        .artifacts()
        .iter()
        .find(|entry| entry.pin.kind == PinKind::ModelFile)
        .expect("the release pins a model file");
    let artifact = KbRef::from(model.pin.id.as_str());
    let found = FoundSource {
        store: KbRef::from("scan.example-models"),
        link: true,
    };

    // Downloaded: the network's consent is asked, and nothing says it was found.
    let site = Site::new(&release, &profile);
    let downloaded = site.pin(&artifact).unwrap().download.unwrap();
    assert!(
        downloaded.flags.contains(&ConsentFlag::MeteredNetwork),
        "{downloaded:?}"
    );
    assert_eq!(downloaded.found, None);

    // Found: the same pin is adopted, and asks neither of a download's consents.
    let lookup = |pin: &ArtifactPin| (pin.id == model.pin.id).then(|| found.clone());
    let site = Site::new(&release, &profile).finding(&lookup);
    let adopted = site.pin(&artifact).unwrap().download.unwrap();
    assert!(
        !adopted.flags.contains(&ConsentFlag::MeteredNetwork)
            && !adopted.flags.contains(&ConsentFlag::LargeDownload),
        "{adopted:?}"
    );
    assert_eq!(adopted.found, Some(found.clone()));

    // Its disk plan is the adoption's: nothing downloaded, and a link takes no room;
    // the same pin downloaded is its bytes.
    let bytes = model.pin.bytes;
    let downloaded = Planner::disk(&Site::new(&release, &profile), &artifact).unwrap();
    assert_eq!(
        (downloaded.download_bytes, downloaded.disk_bytes),
        (bytes, bytes)
    );
    let linked = Planner::disk(&site, &artifact).unwrap();
    assert_eq!((linked.download_bytes, linked.disk_bytes), (0, 0));
    assert_eq!(linked.large_download, Some(false));
    let copy = FoundSource {
        link: false,
        ..found
    };
    let lookup = |pin: &ArtifactPin| (pin.id == model.pin.id).then(|| copy.clone());
    let copied = Planner::disk(&Site::new(&release, &profile).finding(&lookup), &artifact).unwrap();
    assert_eq!((copied.download_bytes, copied.disk_bytes), (0, bytes));
}

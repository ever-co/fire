// SPDX-License-Identifier: Apache-2.0
//! The whole check of a folder by its manifest (spec F15, D-F15-55, D-F15-56): every file by
//! its size and SHA-256, and the manifest found as a start finds it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use fire_engines::{Difference, MANIFEST, Mismatch, manifest_above, verify_folder};
use support::Fixture;

fn with_manifest(fixture: &Fixture) {
    std::fs::write(
        fixture.unpacked(MANIFEST),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
}

#[test]
fn every_file_of_a_manifest_is_checked_by_its_digest_and_what_differs_is_listed() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let program = format!("{}/{}", fixture.folder.as_str(), fixture.program);

    // Found as a start finds it: the nearest folder above the program that holds one.
    let (folder, inside, manifest) = manifest_above(&fixture.dir, &program).unwrap();
    assert_eq!(folder, fixture.folder);
    assert_eq!(inside, fixture.program);
    assert_eq!(manifest, fixture.manifest);
    assert!(manifest_above(&fixture.dir, "engines/elsewhere/bin/tool").is_none());

    let whole = verify_folder(&fixture.dir, &folder, &manifest);
    assert_eq!(whole.files, 2);
    assert_eq!(
        whole.bytes,
        fixture
            .manifest
            .files
            .iter()
            .map(|file| file.bytes)
            .sum::<u64>()
    );
    assert_eq!(whole.differs, []);

    // One byte changed, the size kept: only the digest tells.
    let notes = fixture.unpacked("notes.txt");
    let mut bytes = std::fs::read(&notes).unwrap();
    bytes[0] ^= 1;
    std::fs::write(&notes, &bytes).unwrap();
    assert_eq!(
        verify_folder(&fixture.dir, &folder, &manifest).differs,
        [Difference {
            file: "notes.txt".to_owned(),
            why: Some(Mismatch::Digest),
        }]
    );

    // A byte more is a size; a file gone is missing; a folder in its place is not a file.
    bytes.push(b'!');
    std::fs::write(&notes, &bytes).unwrap();
    let expected = fixture.manifest.files[1].bytes;
    assert_eq!(
        verify_folder(&fixture.dir, &folder, &manifest).differs[0].why,
        Some(Mismatch::Size {
            expected,
            found: expected + 1,
        })
    );
    std::fs::remove_file(&notes).unwrap();
    assert_eq!(
        verify_folder(&fixture.dir, &folder, &manifest).differs[0].why,
        Some(Mismatch::Missing)
    );
    std::fs::create_dir(&notes).unwrap();
    assert_eq!(
        verify_folder(&fixture.dir, &folder, &manifest).differs[0].why,
        Some(Mismatch::NotAFile)
    );
    // A file the folder holds and the manifest does not list is no difference: a step may
    // write beside what it unpacked.
    std::fs::remove_dir(&notes).unwrap();
    std::fs::write(&notes, b"a second file of the artifact\n").unwrap();
    std::fs::write(fixture.unpacked("config.json"), b"{}").unwrap();
    assert_eq!(verify_folder(&fixture.dir, &folder, &manifest).differs, []);
}

/// Spec F10, D-F10-120 (Linux and macOS): a file handed through a chain of listed links is refused
/// when a link further down holds other text, even where the file it would end at has the same
/// bytes; a listed file replaced by a link to a file of the same bytes is refused; and each refusal
/// says how the entry differs.
#[cfg(unix)]
#[test]
fn a_handed_file_is_refused_for_any_link_on_its_way_and_never_followed_in_a_files_place() {
    use std::os::unix::fs::symlink;

    use fire_types::action::UnpackedLink;

    let (_root, mut fixture) = Fixture::new();
    std::fs::write(fixture.unpacked("libexample.so.0.0.1"), b"a library").unwrap();
    std::fs::write(fixture.unpacked("twin.so"), b"a library").unwrap();
    symlink("libexample.so.0.0.1", fixture.unpacked("libexample.so.0")).unwrap();
    symlink("libexample.so.0", fixture.unpacked("libexample.so")).unwrap();
    let library = fixture.entry("libexample.so.0.0.1", false);
    fixture.manifest.files.push(library);
    let twin = fixture.entry("twin.so", false);
    fixture.manifest.files.push(twin);
    let link = |path: &str, target: &str| UnpackedLink {
        path: path.to_owned(),
        target: target.to_owned(),
    };
    fixture.manifest.links = vec![
        link("libexample.so", "libexample.so.0"),
        link("libexample.so.0", "libexample.so.0.0.1"),
    ];
    let handed = |file: &str| {
        fire_engines::verify_file(&fixture.dir, &fixture.folder, &fixture.manifest, file)
    };
    handed("libexample.so").unwrap();
    handed("notes.txt").unwrap();

    // The second link retargeted to a listed file of the same bytes: refused, naming it.
    std::fs::remove_file(fixture.unpacked("libexample.so.0")).unwrap();
    symlink("twin.so", fixture.unpacked("libexample.so.0")).unwrap();
    match handed("libexample.so") {
        Err(fire_engines::VerifyError::Mismatch { file, why }) => {
            assert_eq!(
                (file.as_str(), why),
                ("libexample.so.0", Mismatch::LinkTarget)
            );
        }
        other => panic!("{other:?}"),
    }
    std::fs::remove_file(fixture.unpacked("libexample.so.0")).unwrap();
    symlink("libexample.so.0.0.1", fixture.unpacked("libexample.so.0")).unwrap();
    handed("libexample.so").unwrap();

    // A listed file replaced by a link to a file of the same bytes: refused, never followed.
    std::fs::remove_file(fixture.unpacked("libexample.so.0.0.1")).unwrap();
    symlink("twin.so", fixture.unpacked("libexample.so.0.0.1")).unwrap();
    let refused = handed("libexample.so.0.0.1").unwrap_err();
    assert!(
        matches!(
            &refused,
            fire_engines::VerifyError::Mismatch {
                why: Mismatch::NotAFile,
                ..
            }
        ),
        "{refused:?}"
    );
    // The sentence says how it differs (D-F10-129).
    assert!(
        refused.to_string().contains("not an ordinary file"),
        "{refused}"
    );
}

/// Spec F04, D-F04-185 (Linux and macOS, where an unpack makes a link a symbolic link): a
/// listed link is accepted as the exact text the manifest records, naming a listed file beside
/// it — through a chain of listed links — and a program that is a listed link is the file it
/// ends at. Refused, each naming the entry: a file where a link was, a link where a file was,
/// other text, an absolute target, one that climbs out, one that names nothing listed, a cycle.
#[cfg(unix)]
#[test]
// Every way a link can differ, over one unpacked folder whose links each case changes and puts
// back: one story, read in one place.
#[allow(clippy::too_many_lines)]
fn a_listed_link_is_its_own_text_ending_at_a_listed_file_and_nothing_else() {
    use std::os::unix::fs::symlink;

    use fire_types::action::UnpackedLink;

    let (_root, mut fixture) = Fixture::new();
    // As an engine's Linux build ships a library: the file, and two links to it.
    std::fs::write(fixture.unpacked("libexample.so.0.0.1"), b"a library").unwrap();
    symlink("libexample.so.0.0.1", fixture.unpacked("libexample.so.0")).unwrap();
    symlink("libexample.so.0", fixture.unpacked("libexample.so")).unwrap();
    let library = fixture.entry("libexample.so.0.0.1", false);
    fixture.manifest.files.push(library);
    let link = |path: &str, target: &str| UnpackedLink {
        path: path.to_owned(),
        target: target.to_owned(),
    };
    fixture.manifest.links = vec![
        link("libexample.so", "libexample.so.0"),
        link("libexample.so.0", "libexample.so.0.0.1"),
    ];
    with_manifest(&fixture);
    fixture.verify().unwrap();
    assert_eq!(
        verify_folder(&fixture.dir, &fixture.folder, &fixture.manifest).differs,
        []
    );

    // A program that is a listed link is the file it ends at.
    let program = std::path::Path::new(&fixture.program)
        .file_name()
        .unwrap()
        .to_string_lossy()
        .into_owned();
    symlink(&program, fixture.unpacked("bin/server")).unwrap();
    let mut through = fixture.manifest.clone();
    through.links.push(link("bin/server", &program));
    let verified = fire_engines::VerifiedProgram::verify(
        &fixture.dir,
        &fixture.folder,
        &through,
        "bin/server",
    )
    .unwrap();
    assert_eq!(
        verified.stored().as_str(),
        format!("{}/{}", fixture.folder.as_str(), fixture.program)
    );

    let refused = |manifest: &fire_types::action::UnpackManifest| {
        match fire_engines::VerifiedProgram::verify(
            &fixture.dir,
            &fixture.folder,
            manifest,
            &fixture.program,
        ) {
            Err(fire_engines::VerifyError::Mismatch { file, why }) => (file, why),
            other => panic!("{other:?}"),
        }
    };
    // The manifest's word for a link that is not what is there.
    for (target, why) in [
        ("/etc/passwd", Mismatch::LinkTarget),
        ("../libexample.so.0.0.1", Mismatch::LinkTarget),
        ("libnothing.so", Mismatch::LinkTarget),
        ("libexample.so.0.0.2", Mismatch::LinkTarget),
    ] {
        let mut changed = fixture.manifest.clone();
        changed.links[1].target = target.to_owned();
        assert_eq!(
            refused(&changed),
            ("libexample.so.0".to_owned(), why),
            "{target}"
        );
    }
    // Links that end in a cycle.
    let mut cycle = fixture.manifest.clone();
    cycle.links[1].target = "libexample.so".to_owned();
    assert_eq!(refused(&cycle).1, Mismatch::LinkTarget);
    // Every text right, on disk as in the manifest, and the second link names nothing listed:
    // the chain through the first breaks at the second, and the second is named.
    std::fs::remove_file(fixture.unpacked("libexample.so.0")).unwrap();
    symlink("libmissing.so", fixture.unpacked("libexample.so.0")).unwrap();
    let mut dangling = fixture.manifest.clone();
    dangling.links[1].target = "libmissing.so".to_owned();
    assert_eq!(
        refused(&dangling),
        ("libexample.so.0".to_owned(), Mismatch::LinkTarget)
    );
    std::fs::remove_file(fixture.unpacked("libexample.so.0")).unwrap();
    symlink(
        fixture.manifest.links[1].target.as_str(),
        fixture.unpacked("libexample.so.0"),
    )
    .unwrap();
    // A link where the manifest lists a file.
    let mut as_file = fixture.manifest.clone();
    as_file.files.push(fire_types::action::UnpackedFile {
        path: "libexample.so".to_owned(),
        ..as_file.files.last().unwrap().clone()
    });
    as_file.links.remove(0);
    assert_eq!(
        refused(&as_file),
        ("libexample.so".to_owned(), Mismatch::NotAFile)
    );

    // What is on disk changed under a right manifest: other text, then a file in its place.
    std::fs::remove_file(fixture.unpacked("libexample.so")).unwrap();
    symlink("libexample.so.0.0.1", fixture.unpacked("libexample.so")).unwrap();
    assert_eq!(
        refused(&fixture.manifest),
        ("libexample.so".to_owned(), Mismatch::LinkTarget)
    );
    std::fs::remove_file(fixture.unpacked("libexample.so")).unwrap();
    std::fs::write(fixture.unpacked("libexample.so"), b"a library").unwrap();
    assert_eq!(
        refused(&fixture.manifest),
        ("libexample.so".to_owned(), Mismatch::NotALink)
    );
    assert_eq!(
        verify_folder(&fixture.dir, &fixture.folder, &fixture.manifest).differs,
        [Difference {
            file: "libexample.so".to_owned(),
            why: Some(Mismatch::NotALink),
        }]
    );
}

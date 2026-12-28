// SPDX-License-Identifier: Apache-2.0
//! Data-plane keys (spec F11, A-F11-4; D-F11-8, D-F11-9).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_router::keys::{self, KeysError, PREFIX, RunKey};
use fire_state::{StateDir, StateLock};
use fire_types::KeyId;

struct Fixture {
    root: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
}

fn fixture() -> Fixture {
    let root = tempfile::tempdir().unwrap();
    let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
    let dir = StateDir::new(root.path());
    Fixture { root, dir, lock }
}

/// Every file under the state root, as text.
fn everything_on_disk(fixture: &Fixture) -> String {
    let mut all = String::new();
    let mut folders = vec![fixture.root.path().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
            } else {
                // The lock's own file is held, and cannot be read on every system.
                if let Ok(bytes) = std::fs::read(&path) {
                    all.push_str(&String::from_utf8_lossy(&bytes));
                }
            }
        }
    }
    all
}

#[test]
fn a_key_has_the_shape_and_the_file_holds_its_digest() {
    let fixture = fixture();
    assert_eq!(
        keys::list(&fixture.dir).unwrap(),
        [],
        "no file: no key was ever made"
    );
    assert_eq!(keys::digests(&fixture.dir).unwrap(), []);

    let made = keys::create(&fixture.dir, &fixture.lock, "the laptop's chat program").unwrap();
    let bits = made.key.strip_prefix(PREFIX).expect("the prefix");
    assert_eq!(bits.len(), 64, "256 bits, written as hexadecimal");
    assert!(
        bits.chars()
            .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
    );

    let listed = keys::list(&fixture.dir).unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(
        (listed[0].key_id, listed[0].name.as_str()),
        (made.key_id, "the laptop's chat program")
    );
    assert!(listed[0].is_live());

    // What is compared with a presented key is the digest of its text.
    let live = keys::digests(&fixture.dir).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].key_id, made.key_id);
    assert_eq!(live[0].sha256, keys::digest(&made.key));
    assert_ne!(live[0].sha256, keys::digest("fire_key_something-else"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let permissions = std::fs::metadata(fixture.root.path().join("keys.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(permissions & 0o777, 0o600, "readable by its owner only");
    }
}

#[test]
fn the_text_is_in_one_document_and_nowhere_else() {
    let fixture = fixture();
    let made = keys::create(&fixture.dir, &fixture.lock, "one").unwrap();
    let other = keys::create(&fixture.dir, &fixture.lock, "two").unwrap();
    assert_ne!(made.key, other.key);
    assert_ne!(made.key_id, other.key_id);

    let disk = everything_on_disk(&fixture);
    assert!(disk.contains(&made.key_id.to_string()), "the id is stored");
    for key in [&made.key, &other.key] {
        assert!(!disk.contains(key.as_str()), "a key's text is on disk");
        assert!(
            !disk.contains(key.strip_prefix(PREFIX).unwrap()),
            "a key's bits are on disk"
        );
    }
    // The one document that holds it does not show it when it is printed.
    let shown = format!("{made:?}");
    assert!(!shown.contains(&made.key), "{shown}");
    assert!(shown.contains("[redacted]"));
    // And it is not in what is listed.
    assert!(!format!("{:?}", keys::list(&fixture.dir).unwrap()).contains(&made.key));
}

#[test]
fn a_revoked_key_keeps_its_id() {
    let fixture = fixture();
    let made = keys::create(&fixture.dir, &fixture.lock, "one").unwrap();
    let kept = keys::create(&fixture.dir, &fixture.lock, "two").unwrap();
    keys::revoke(&fixture.dir, &fixture.lock, made.key_id).unwrap();

    // It is still in the file, as revoked, so its id is never given to another; and it is
    // no longer among the keys a presented one is compared with.
    let listed = keys::list(&fixture.dir).unwrap();
    assert_eq!(listed.len(), 2);
    let revoked = listed
        .iter()
        .find(|record| record.key_id == made.key_id)
        .unwrap();
    assert!(!revoked.is_live());
    let live = keys::digests(&fixture.dir).unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].key_id, kept.key_id);

    // Revoking it again keeps the time it was first revoked.
    let first = revoked.revoked;
    keys::revoke(&fixture.dir, &fixture.lock, made.key_id).unwrap();
    let again = keys::list(&fixture.dir).unwrap();
    assert_eq!(
        again
            .iter()
            .find(|record| record.key_id == made.key_id)
            .unwrap()
            .revoked,
        first
    );

    assert!(matches!(
        keys::revoke(&fixture.dir, &fixture.lock, KeyId::generate()),
        Err(KeysError::Unknown(_))
    ));
}

#[test]
fn a_name_that_is_not_a_name_is_refused_and_nothing_is_written() {
    let fixture = fixture();
    for name in ["", "line\nbreak", &"x".repeat(65)] {
        assert!(matches!(
            keys::create(&fixture.dir, &fixture.lock, name),
            Err(KeysError::Name)
        ));
    }
    assert!(!fixture.root.path().join("keys.json").exists());
    assert!(keys::create(&fixture.dir, &fixture.lock, &"x".repeat(64)).is_ok());
}

#[test]
fn the_runs_key_is_never_written() {
    let fixture = fixture();
    let run = RunKey::new().unwrap();
    let text = run.text().expose().to_owned();
    assert!(text.starts_with(PREFIX) && text.len() == PREFIX.len() + 64);
    assert_eq!(run.sha256(), keys::digest(&text));
    assert_ne!(
        RunKey::new().unwrap().sha256(),
        run.sha256(),
        "a key per run"
    );

    // It is in no file, in no list, and not in its own debug output.
    assert!(!everything_on_disk(&fixture).contains(&text));
    assert_eq!(keys::digests(&fixture.dir).unwrap(), []);
    assert!(!fixture.root.path().join("keys.json").exists());
    assert!(!format!("{run:?}").contains(&text));
}

// SPDX-License-Identifier: Apache-2.0
//! No file git tracks holds a path of somebody's own machine.
//!
//! A path under a user's profile or a real temporary folder says who ran something and where.
//! It gets into a repository the quiet way: a recording, a transcript, a log pasted into a
//! document, a file a test wrote beside its crate. This test reads every tracked file and
//! fails on:
//!
//! - a Windows profile path: a drive, `Users`, and a name;
//! - a Unix home path with a name: `/home/<name>` and `/Users/<name>`;
//! - a real temporary folder: the profile's `AppData\Local\Temp`, the system's
//!   `/var/folders`, and a folder named the way the tests' temporary folders are named;
//! - in a text file, a path on a Windows drive whose first folder is not one of the system's or
//!   one this repository's own documents and tests make up: a checkout or a work folder.
//!
//! A name that is plainly nobody's — `you`, `<user>`, `example` — is not a finding. A file
//! that has to hold such a path is listed below, with the reason, and the list is short on
//! purpose: the answer to a finding is nearly always to take the path out.
//!
//! A finding is printed as the file and the line, and never as the text that was found.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};
use std::process::Command;

/// Files that hold such a path on purpose, each with why.
const EXCEPTED: &[(&str, &str)] = &[(
    "crates/xtask/tests/tracked_files.rs",
    "this test: its own examples of what it looks for",
)];

/// Account names that are nobody's: the words a document or a made-up fixture uses. `sam`
/// and the two longer forms of it are this repository's own made-up person: its documents
/// show `/home/sam/…`, and the tests of the redactor take that name out of a path.
const NOBODY: &[&str] = &[
    "you", "me", "user", "name", "username", "example", "someone", "public", "default", "shared",
    "sam", "sammy", "samantha",
];

/// The first folder, or its first word, of the drive paths that are nobody's: the system's own
/// folders, and the made-up ones of this repository's documents and tests, in lower case. A name
/// of one letter is made up too.
const MADE_UP_FOLDERS: &[&str] = &[
    "windows",
    "program",
    "programdata",
    "programs",
    "users",
    "fire",
    "state",
    "work",
    "apps",
    "sample",
    "scratch",
    "file",
    "root",
    "nowhere",
    "shared",
    "data",
    "path",
    "dir",
    "dev",
    "new",
    "old",
    "my",
    "other",
    "common",
    "models",
    "store",
    "elsewhere",
    "untrusted",
];

fn workspace() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The files git tracks, relative to the workspace. `None`: this is no checkout — a source
/// archive — and there is nothing tracked to read.
fn tracked() -> Option<Vec<String>> {
    let listed = Command::new("git")
        .args(["ls-files", "-z"])
        .current_dir(workspace())
        .output()
        .ok()?;
    if !listed.status.success() {
        return None;
    }
    Some(
        String::from_utf8_lossy(&listed.stdout)
            .split('\0')
            .filter(|path| !path.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

fn is_separator(character: char) -> bool {
    character == '\\' || character == '/'
}

/// The name that follows `at` after one or more separators: the next path component.
fn name_after(text: &str, at: usize) -> Option<&str> {
    let rest = &text[at..];
    let name = rest.trim_start_matches(is_separator);
    if name.len() == rest.len() {
        return None;
    }
    let end = name
        .find(|character: char| {
            is_separator(character)
                || character.is_whitespace()
                || "\"'`<>|*?,;)]}".contains(character)
        })
        .unwrap_or(name.len());
    (end > 0).then(|| &name[..end])
}

/// Whether a name is somebody's: not a placeholder, not a variable, not a pattern.
fn somebodys(name: &str) -> bool {
    let plain = name.trim_matches(|character: char| !character.is_alphanumeric());
    !plain.is_empty()
        && !name.contains(['{', '$', '%', '<', '[', '(', '…', '.'])
        && !NOBODY.contains(&plain.to_lowercase().as_str())
}

/// Whether what stands before `at` is a drive: a letter, a colon, and separators.
fn after_a_drive(text: &str, at: usize) -> bool {
    let before = text[..at].trim_end_matches(is_separator);
    let mut characters = before.chars().rev();
    before.len() < at
        && characters.next() == Some(':')
        && characters
            .next()
            .is_some_and(|drive| drive.is_ascii_alphabetic())
}

/// Whether a line holds a path on a drive whose first folder is not a made-up one. For text only:
/// the bytes of a binary file hold such a run of characters by chance.
fn on_somebodys_drive(line: &str) -> bool {
    line.match_indices(':').any(|(at, _)| {
        let mut before = line[..at].chars().rev();
        before
            .next()
            .is_some_and(|drive| drive.is_ascii_alphabetic())
            && before.next().is_none_or(|c| !c.is_alphanumeric())
            && name_after(line, at + 1).is_some_and(|folder| {
                // `Data:stream` is a stream of the folder `Data`.
                let plain = folder
                    .split(':')
                    .next()
                    .unwrap_or(folder)
                    .trim_matches(|c: char| !c.is_alphanumeric())
                    .to_lowercase();
                somebodys(folder)
                    && plain.chars().count() > 1
                    && !MADE_UP_FOLDERS.contains(&plain.as_str())
            })
    })
}

/// What one line holds that it must not, in a word; `None` when it holds nothing.
fn finding(line: &str) -> Option<&'static str> {
    for (at, _) in line.match_indices("Users") {
        let Some(name) = name_after(line, at + "Users".len()) else {
            continue;
        };
        if !somebodys(name) {
            continue;
        }
        if after_a_drive(line, at) {
            return Some("a Windows profile path");
        }
        // `/Users/<name>` at the root of a path: not part of a longer word or folder. One
        // exception: `/Users/_<name>` is a `dscl` record path of one of macOS's own accounts
        // (`_www`, the engines' `_everfire`, spec F19 D-F19-61), never a person's home folder.
        let before = &line[..at];
        if name.starts_with('_') && before.ends_with('/') {
            continue;
        }
        if before.ends_with('/') && !before.ends_with("//") {
            let root = before[..before.len() - 1].chars().next_back();
            if root.is_none_or(|character| !character.is_alphanumeric() && character != '/') {
                return Some("a home path");
            }
        }
    }
    for (at, _) in line.match_indices("/home/") {
        let rooted = line[..at]
            .chars()
            .next_back()
            .is_none_or(|character| !character.is_alphanumeric() && character != '.');
        if rooted && name_after(line, at + "/home".len()).is_some_and(somebodys) {
            return Some("a home path");
        }
    }
    for (at, _) in line.match_indices("AppData") {
        let local = name_after(line, at + "AppData".len());
        if local == Some("Local") {
            let rest = &line[at + "AppData".len()..];
            let after_local = rest.find("Local").map_or(0, |found| found + "Local".len());
            if name_after(rest, after_local) == Some("Temp") && after_a_profile(line, at) {
                return Some("a temporary folder of a profile");
            }
        }
    }
    if line.contains("/var/folders/") {
        return Some("a temporary folder of a system");
    }
    // The tests' temporary folders: `.tmp` and six letters or digits, as a path component.
    for (at, _) in line.match_indices(".tmp") {
        let name: String = line[at + 4..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        let mixed = name
            .chars()
            .any(|c| c.is_ascii_uppercase() || c.is_ascii_digit());
        let component = line[..at].chars().next_back().is_some_and(is_separator);
        if name.len() == 6 && mixed && component {
            return Some("a temporary folder a test made");
        }
    }
    None
}

/// Whether the `AppData` at `at` stands under a profile somebody has, and not a placeholder.
fn after_a_profile(line: &str, at: usize) -> bool {
    let before = line[..at].trim_end_matches(is_separator);
    let name = before.rsplit(is_separator).next().unwrap_or_default();
    somebodys(name)
}

#[test]
fn the_rules_find_a_real_path_and_leave_a_made_up_one() {
    for held in [
        r"C:\Users\jsmith\AppData\Local\Temp\x",
        r#""root": "C:\\Users\\jsmith\\state""#,
        "D:/Users/jsmith/work",
        "/home/jsmith/.cache",
        "at /Users/jsmith/Library",
        "/var/folders/ab/cd/T/x",
        r"Temp\.tmpduXPhL\state",
        "/tmp/.tmp9aK2bQ/state",
        // The exception for a macOS account's record path is that one path alone.
        r"C:\Users\_jsmith\AppData\Local\Temp\x",
        "/home/_jsmith/.cache",
    ] {
        assert!(finding(held).is_some(), "not found: {held}");
    }
    for free in [
        r"C:\Users\<you>\AppData\Local\EVER\Fire",
        r"C:\Users\you\AppData\Local\Temp",
        "%LOCALAPPDATA%\\Temp",
        "/home/you/.local/share",
        "/home/{user}/.cache",
        "$HOME/.cache and /home/$USER/x",
        "https://example.org/Users/guide",
        "dscl . -create /Users/_everfire UniqueID 299",
        "the Users table",
        "a file named .tmpfiles",
        "releases/.66.tmp",
    ] {
        assert_eq!(finding(free), None, "{free}");
    }
}

#[test]
fn a_work_folder_on_a_drive_is_found_and_a_made_up_one_is_left() {
    for held in [
        r"C:\Coding\project\state",
        r#"{"path":"C:\\Coding\\Worktrees\\project\\machine\\profile.json"}"#,
        "D:/repos/project/target",
        r"see E:\checkouts",
    ] {
        assert!(on_somebodys_drive(held), "not found: {held}");
    }
    for free in [
        r"C:\Windows\System32",
        r"C:\Program Files\Ever Fire",
        r#"{"path":"C:\\fire\\state\\machine\\profile.json"}"#,
        r"D:\Fire State",
        r"C:\a b\c",
        r"Z:\%Other%",
        r"F:\Data:stream",
        r"C:\",
        "https://example.org/guide",
        "file:///srv/x",
        "a ratio of a:b",
    ] {
        assert!(!on_somebodys_drive(free), "{free}");
    }
}

#[test]
fn no_tracked_file_holds_a_path_of_somebodys_machine() {
    let Some(files) = tracked() else {
        // A source archive has no index to read, and nothing was committed from here.
        return;
    };
    assert!(files.len() > 200, "git listed only {} files", files.len());
    let root = workspace();
    let mut found = Vec::new();
    for file in &files {
        if EXCEPTED.iter().any(|(path, _)| path == file) {
            continue;
        }
        // A file git tracks and the working tree no longer has is being deleted.
        let Ok(bytes) = std::fs::read(root.join(file)) else {
            continue;
        };
        let text = !bytes.contains(&0);
        for (number, line) in String::from_utf8_lossy(&bytes).lines().enumerate() {
            if let Some(what) = finding(line) {
                found.push(format!("{file}:{}: {what}", number + 1));
            } else if text && on_somebodys_drive(line) {
                found.push(format!("{file}:{}: a work folder on a drive", number + 1));
            }
        }
    }
    assert!(
        found.is_empty(),
        "{} tracked line(s) hold a path of somebody's machine. Take the path out, or — if the \
         file must hold it — list the file in `EXCEPTED` with the reason:\n{}",
        found.len(),
        found.join("\n")
    );
    // Every exception is still a file, so the list cannot outlive what it excuses.
    for (path, reason) in EXCEPTED {
        assert!(
            files.iter().any(|file| file == path),
            "{path} ({reason}) is gone"
        );
    }
}

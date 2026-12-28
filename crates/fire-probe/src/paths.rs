// SPDX-License-Identifier: Apache-2.0
//! Paths in the form the profile stores them (spec F02, D-F02-10).
//!
//! A path under the user's home folder is stored `~`-relative, with forward slashes on every
//! system, so that a profile never carries a user name. A path outside it is stored as it is,
//! because `D:/models` identifies nobody.

use std::path::{Path, PathBuf};

/// The user's home folder.
pub fn home() -> Option<PathBuf> {
    std::env::home_dir()
}

/// `path` in the form the profile stores it.
pub fn stored(path: &Path) -> String {
    stored_against(path, home().as_deref())
}

/// `path` in the form the profile stores it, against an explicit home folder. The form tests use.
pub fn stored_against(path: &Path, home: Option<&Path>) -> String {
    let text = slashes(&path.to_string_lossy());
    let Some(home) = home else {
        return text;
    };
    let home_text = slashes(&home.to_string_lossy());
    let home_text = home_text.trim_end_matches('/');
    if home_text.is_empty() {
        return text;
    }
    if same(&text, home_text) {
        return "~".to_owned();
    }
    let prefix = format!("{home_text}/");
    // The length may lie inside a letter of another path, and then it is not under the home folder.
    let Some((start, rest)) = text.split_at_checked(prefix.len()) else {
        return text;
    };
    if rest.is_empty() || !same(start, &prefix) {
        return text;
    }
    format!("~/{rest}")
}

/// The path a `~`-relative or absolute entry of a scan specification points at.
pub fn expand(entry: &str) -> Option<PathBuf> {
    if let Some(rest) = entry
        .strip_prefix("~/")
        .or_else(|| entry.strip_prefix("~\\"))
    {
        let mut path = home()?;
        path.extend(rest.split(['/', '\\']).filter(|part| !part.is_empty()));
        return Some(path);
    }
    if entry == "~" {
        return home();
    }
    if entry.is_empty() {
        return None;
    }
    Some(PathBuf::from(entry))
}

/// The same string with backslashes turned into forward slashes.
pub fn slashes(path: &str) -> String {
    path.replace('\\', "/")
}

/// Whether two paths are the same. Windows ignores case; Linux and macOS do not.
fn same(left: &str, right: &str) -> bool {
    if cfg!(windows) {
        left.eq_ignore_ascii_case(right)
    } else {
        left == right
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_under_the_home_folder_loses_the_user_name() {
        let home = PathBuf::from("/home/sam");
        assert_eq!(
            stored_against(Path::new("/home/sam/.ollama/models"), Some(&home)),
            "~/.ollama/models"
        );
        assert_eq!(stored_against(Path::new("/home/sam"), Some(&home)), "~");
    }

    #[test]
    fn a_path_outside_the_home_folder_is_kept_with_forward_slashes() {
        let home = PathBuf::from("C:\\Users\\sam");
        assert_eq!(
            stored_against(Path::new("D:\\models\\big"), Some(&home)),
            "D:/models/big"
        );
        assert_eq!(
            stored_against(
                Path::new("/home/sammy/models"),
                Some(Path::new("/home/sam"))
            ),
            "/home/sammy/models"
        );
    }

    #[test]
    fn a_folder_name_in_any_script_is_kept_as_it_is() {
        let home = PathBuf::from("/home/sam");
        for folder in [
            "/srv/\u{43c}\u{43e}\u{434}\u{435}\u{43b}\u{438}/big",
            "/data/\u{6a21}\u{578b}/big",
            "/mnt/abcd\u{1f525}/big",
            "/home/sam\u{e4}/models",
        ] {
            assert_eq!(stored_against(Path::new(folder), Some(&home)), folder);
        }
        assert_eq!(
            stored_against(
                Path::new("/home/\u{6a21}\u{578b}/\u{43c}"),
                Some(Path::new("/home/\u{6a21}\u{578b}"))
            ),
            "~/\u{43c}"
        );
    }

    #[cfg(windows)]
    #[test]
    fn windows_matches_the_home_folder_whatever_its_case() {
        let home = PathBuf::from("C:\\Users\\Sam");
        assert_eq!(
            stored_against(Path::new("c:\\users\\sam\\.cache"), Some(&home)),
            "~/.cache"
        );
    }

    #[test]
    fn a_tilde_entry_expands_and_an_absolute_one_does_not() {
        let absolute = expand("/opt/models").unwrap();
        assert_eq!(absolute, PathBuf::from("/opt/models"));
        assert_eq!(expand(""), None);
        if let Some(home) = home() {
            assert_eq!(expand("~").unwrap(), home);
            assert_eq!(expand("~/x/y").unwrap(), home.join("x").join("y"));
        }
    }
}

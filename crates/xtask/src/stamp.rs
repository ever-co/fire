// SPDX-License-Identifier: Apache-2.0
//! `stamp-installers`: the one-line installers of a channel (spec F17, D-F17-30), stamped with
//! the channel, the address releases are fetched from, the public keys trusted on it — as text
//! `openssl` reads — and the polkit action, so a downloaded script needs no second file.

use std::fs;
use std::path::{Path, PathBuf};

use fire_types::Channel;
use fire_update::keys::{KeyRole, parse_key_file, to_pem};

use crate::package::{policy, repository};

/// Writes `install.sh` and `install.ps1` for `channel` into `out`; answers their paths.
pub(crate) fn stamp(
    channel: Channel,
    base_url: &str,
    keys_dir: &Path,
    out: &Path,
) -> Result<Vec<PathBuf>, String> {
    let repo = repository();
    let keys = keys_for(channel, keys_dir)?;
    fs::create_dir_all(out).map_err(|e| format!("cannot make {}: {e}", out.display()))?;
    let fill = |text: String| {
        text.replace("@CHANNEL@", channel.as_str())
            .replace("@BASE_URL@", base_url)
    };
    let sh = fill(read(&repo.join("packaging/install.sh"))?)
        .replace("@KEYS@", keys.trim_end())
        .replace("@POLICY@", policy(&repo)?.trim_end());
    let ps1 = fill(read(&repo.join("packaging/install.ps1"))?);
    let mut written = Vec::new();
    for (name, text) in [("install.sh", sh), ("install.ps1", ps1)] {
        let path = out.join(name);
        fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
        written.push(path);
    }
    Ok(written)
}

/// The PEM text of every key in `dir` trusted on `channel`: `dev` keys on `edge` only, `release`
/// keys everywhere (D-F17-25).
fn keys_for(channel: Channel, dir: &Path) -> Result<String, String> {
    let mut names: Vec<String> = fs::read_dir(dir)
        .map_err(|e| format!("cannot read {}: {e}", dir.display()))?
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| Path::new(name).extension().is_some_and(|e| e == "pub"))
        .collect();
    names.sort();
    let mut text = String::new();
    for name in names {
        let content = read(&dir.join(&name))?;
        let key = parse_key_file(&name, &content).map_err(|e| e.to_string())?;
        if key.role == KeyRole::Release || channel == Channel::Edge {
            text.push_str(&to_pem(&key.public));
        }
    }
    Ok(text)
}

fn read(path: &Path) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stamped keys: a line that is only the PEM header (the script's own pattern is not).
    fn key_lines(script: &str) -> usize {
        script
            .lines()
            .filter(|line| *line == "-----BEGIN PUBLIC KEY-----")
            .count()
    }

    #[test]
    fn the_installers_are_stamped_with_the_channel_its_keys_and_the_policy() {
        let dir = tempfile::tempdir().unwrap();
        let keys = dir.path().join("keys");
        crate::keygen::write_pair("dev", "ci", &keys, None, &[1; 32]).unwrap();
        crate::keygen::write_pair("release", "owner", &keys, None, &[2; 32]).unwrap();
        let out = dir.path().join("out");
        let written = stamp(Channel::Edge, "https://example.test/r", &keys, &out).unwrap();
        assert_eq!(written.len(), 2);
        let sh = fs::read_to_string(out.join("install.sh")).unwrap();
        assert!(sh.contains("stamped_channel=\"edge\""));
        assert!(sh.contains("base_url=\"https://example.test/r\""));
        assert_eq!(key_lines(&sh), 2);
        assert!(sh.contains("/usr/libexec/ever-fire/fire-helper"));
        assert!(!sh.contains("@KEYS@") && !sh.contains("@POLICY@") && !sh.contains("@CHANNEL@"));

        // On `stable` the development key is not trusted, so it is not stamped.
        stamp(Channel::Stable, "https://example.test/r", &keys, &out).unwrap();
        let sh = fs::read_to_string(out.join("install.sh")).unwrap();
        assert_eq!(key_lines(&sh), 1);
        let ps1 = fs::read_to_string(out.join("install.ps1")).unwrap();
        assert!(
            ps1.contains("'stable'"),
            "the PowerShell installer names its channel"
        );
    }
}

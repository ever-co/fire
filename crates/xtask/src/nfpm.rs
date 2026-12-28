// SPDX-License-Identifier: Apache-2.0
//! `nfpm-config`: the configuration a pinned `nfpm` makes a Linux system package from (spec F17,
//! D-F17-32), with every value written out (D-F17-65).
//!
//! `nfpm` expands `${…}` in some fields of its configuration, but in `contents` only where an
//! entry says `expand: true`: a `${FIRE_PROGRAM}` left there is read as a file name, and the
//! package is refused (`Glob failed`). So nothing is left for `nfpm` to expand. Each `${FIRE_…}`
//! of the template is filled here — from the release, the built files beside it and the two files
//! written next to the configuration — as a YAML literal; a name this does not fill, or a source
//! that is not there, refuses the render; and the pipeline prints the configuration `nfpm` reads.

use std::fs;
use std::path::{Path, PathBuf};

use fire_types::release::RELEASE_TARGETS;

use crate::bundles::{deb_arch, package_manifest, read_release, system_package_names};
use crate::package::{POLICY, policy, repository};

/// The template, relative to the repository.
pub(crate) const TEMPLATE: &str = "packaging/linux/nfpm.yaml";

/// What a render wrote.
#[derive(Debug)]
pub(crate) struct Rendered {
    /// The configuration `nfpm` reads.
    pub(crate) config: PathBuf,
    /// The `.deb` file name the bundles document recognises (D-F17-32).
    pub(crate) deb: String,
    /// The `.rpm` file name the bundles document recognises.
    pub(crate) rpm: String,
}

/// Renders the checked-in template for `target` into `out`: `nfpm.yaml`, and beside it the
/// install manifest and the polkit action the package carries.
pub(crate) fn render(
    release_path: &Path,
    dist: &Path,
    target: &str,
    out: &Path,
) -> Result<Rendered, String> {
    let path = repository().join(TEMPLATE);
    let template =
        fs::read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    render_from(&template, release_path, dist, target, out)
}

fn render_from(
    template: &str,
    release_path: &Path,
    dist: &Path,
    target: &str,
    out: &Path,
) -> Result<Rendered, String> {
    let Some((_, _, arch)) = RELEASE_TARGETS
        .iter()
        .find(|(name, os, _)| *name == target && *os == "linux")
    else {
        return Err(format!("`{target}` is not a Linux target"));
    };
    let release = read_release(release_path)?;
    fs::create_dir_all(out).map_err(|e| format!("cannot make {}: {e}", out.display()))?;

    let manifest_path = out.join("install.json");
    let mut manifest = serde_json::to_string_pretty(&package_manifest(release_path, target)?)
        .map_err(|e| e.to_string())?;
    manifest.push('\n');
    write(&manifest_path, &manifest)?;
    let policy_path = out.join(POLICY);
    write(&policy_path, &policy(&repository())?)?;

    let mut values = vec![
        ("FIRE_ARCH", deb_arch(arch).to_owned()),
        ("FIRE_VERSION", release.version.clone()),
    ];
    for (name, path) in [
        ("FIRE_PROGRAM", dist.join(format!("fire-{target}"))),
        ("FIRE_HELPER", dist.join(format!("fire-helper-{target}"))),
        ("FIRE_POLICY", policy_path),
        ("FIRE_RELEASE", release_path.to_path_buf()),
        ("FIRE_MANIFEST", manifest_path),
        ("FIRE_LICENSE", repository().join("LICENSE")),
        ("FIRE_NOTICE", repository().join("NOTICE")),
        ("FIRE_NOTICES", repository().join(crate::notices::FILE)),
    ] {
        if !path.is_file() {
            return Err(format!("{name}: {} is not there", path.display()));
        }
        let path = std::path::absolute(&path)
            .map_err(|e| format!("{name}: no absolute path for {}: {e}", path.display()))?;
        values.push((name, path.to_string_lossy().into_owned()));
    }

    let mut text = template.to_owned();
    for (name, value) in &values {
        text = text.replace(&format!("${{{name}}}"), &quoted(value));
    }
    // Nothing is left for `nfpm` to expand, or to read as a file name.
    if let Some(line) = text
        .lines()
        .find(|line| !line.trim_start().starts_with('#') && line.contains("${"))
    {
        return Err(format!(
            "{TEMPLATE} names a value this does not fill: `{}`",
            line.trim()
        ));
    }
    for source in sources(&text) {
        if !Path::new(&source).is_file() {
            return Err(format!(
                "{TEMPLATE} names a source that is not there: {source}"
            ));
        }
    }

    let config = out.join("nfpm.yaml");
    write(&config, &text)?;
    let (deb, rpm) = system_package_names(&release.version, arch);
    Ok(Rendered { config, deb, rpm })
}

/// The `src` of every entry of `contents`, unquoted.
fn sources(text: &str) -> Vec<String> {
    text.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let line = line.strip_prefix("- ").unwrap_or(line);
            line.strip_prefix("src:")
                .map(|value| unquoted(value.trim()))
        })
        .collect()
}

/// A YAML single-quoted scalar: nothing in it is an escape, and a `'` is written twice.
fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

fn unquoted(value: &str) -> String {
    value
        .strip_prefix('\'')
        .and_then(|inner| inner.strip_suffix('\''))
        .map_or_else(|| value.to_owned(), |inner| inner.replace("''", "'"))
}

fn write(path: &Path, text: &str) -> Result<(), String> {
    fs::write(path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TARGET: &str = "x86_64-unknown-linux-gnu";

    /// A built release of `TARGET` in `dist`: its manifest, `fire` and the helper.
    fn built(dist: &Path) -> PathBuf {
        fs::create_dir_all(dist).unwrap();
        let release = serde_json::json!({
            "schema_version": 1, "product": "ever-fire", "version": "0.1.0-edge.9",
            "channel": "edge", "sequence": 9, "commit": "0".repeat(40),
            "built_at": "2026-11-13T10:00:00.000Z", "signed": false,
            "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
            "artifacts": [
                { "kind": "cli", "target": TARGET, "os": "linux", "arch": "x86_64",
                  "file": format!("fire-{TARGET}"), "bytes": 4, "sha256": "a".repeat(64) },
                { "kind": "helper", "target": TARGET, "os": "linux", "arch": "x86_64",
                  "file": format!("fire-helper-{TARGET}"), "bytes": 6, "sha256": "b".repeat(64) }
            ],
            "signatures": []
        });
        let path = dist.join("release.json");
        fs::write(&path, serde_json::to_vec_pretty(&release).unwrap()).unwrap();
        fs::write(dist.join(format!("fire-{TARGET}")), b"fire").unwrap();
        fs::write(dist.join(format!("fire-helper-{TARGET}")), b"helper").unwrap();
        path
    }

    #[test]
    fn the_checked_in_configuration_is_rendered_with_every_value_written_out() {
        let dir = tempfile::tempdir().unwrap();
        let dist = dir.path().join("dist");
        let release = built(&dist);
        let out = dir.path().join("out");
        let rendered = render(&release, &dist, TARGET, &out).unwrap();
        let text = fs::read_to_string(&rendered.config).unwrap();
        let template = fs::read_to_string(repository().join(TEMPLATE)).unwrap();

        // Line for line the template, with nothing left for nfpm to expand.
        assert_eq!(text.lines().count(), template.lines().count());
        assert!(template.contains("${FIRE_PROGRAM}"));
        assert!(
            !text
                .lines()
                .any(|line| !line.trim_start().starts_with('#') && line.contains('$')),
            "{text}"
        );
        assert!(text.contains("\narch: 'amd64'\n"), "{text}");
        assert!(text.contains("\nversion: '0.1.0-edge.9'\n"), "{text}");

        // Every source is a file that is there, named by its absolute path; the first is `fire`,
        // the last three the licence, the notice and the third-party notices (spec F20, D-F20-29).
        let sources = sources(&text);
        assert_eq!(sources.len(), 8, "{text}");
        for source in &sources {
            assert!(Path::new(source).is_absolute(), "{source}");
            assert!(Path::new(source).is_file(), "{source}");
        }
        assert_eq!(
            Path::new(&sources[0]),
            std::path::absolute(dist.join(format!("fire-{TARGET}"))).unwrap()
        );
        assert!(sources[7].ends_with(crate::notices::FILE), "{}", sources[7]);

        // The two files written beside it: the package's install manifest and the polkit action.
        let manifest = fs::read_to_string(out.join("install.json")).unwrap();
        assert!(manifest.contains("\"method\": \"package\""), "{manifest}");
        let action = fs::read_to_string(out.join(POLICY)).unwrap();
        assert!(action.contains(crate::package::LINUX_HELPER));
        assert!(!action.contains("@HELPER@"));

        // The names the bundles document recognises.
        assert_eq!(rendered.deb, "ever-fire_0.1.0-edge.9_amd64.deb");
        assert_eq!(rendered.rpm, "ever-fire-0.1.0-edge.9.x86_64.rpm");
    }

    #[test]
    fn a_missing_program_a_value_not_filled_or_another_system_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let dist = dir.path().join("dist");
        let release = built(&dist);
        let out = dir.path().join("out");

        let unknown = render_from(
            "name: ever-fire\nhomepage: ${FIRE_HOMEPAGE}\n",
            &release,
            &dist,
            TARGET,
            &out,
        )
        .unwrap_err();
        assert!(unknown.contains("FIRE_HOMEPAGE"), "{unknown}");
        assert!(!out.join("nfpm.yaml").exists());

        let elsewhere = render_from(
            "contents:\n  - src: /nowhere/fire\n",
            &release,
            &dist,
            TARGET,
            &out,
        )
        .unwrap_err();
        assert!(elsewhere.contains("/nowhere/fire"), "{elsewhere}");

        assert!(render(&release, &dist, "x86_64-pc-windows-gnullvm", &out).is_err());

        fs::remove_file(dist.join(format!("fire-helper-{TARGET}"))).unwrap();
        let missing = render(&release, &dist, TARGET, &out).unwrap_err();
        assert!(missing.starts_with("FIRE_HELPER"), "{missing}");
    }

    #[test]
    fn a_value_is_a_yaml_literal_whatever_it_holds() {
        assert_eq!(quoted(r"C:\work\it's"), r"'C:\work\it''s'");
        assert_eq!(unquoted(&quoted(r"C:\work\it's")), r"C:\work\it's");
        assert_eq!(unquoted("/usr/bin/fire"), "/usr/bin/fire");
    }
}

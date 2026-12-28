// SPDX-License-Identifier: Apache-2.0
//! Release tooling for the build pipeline (spec F17). Never shipped.
//!
//! ```text
//! cargo xtask release-manifest --dist <dir> --channel <stable|beta|edge> --commit <sha>
//!       --sequence <n> [--version <v>] [--built-at <rfc3339>] [--out <file>] [--require-all]
//!       [--require-desktop] [--sign-key-env <NAME>] [--layout-version <n>]
//! cargo xtask package --dist <dir> --target <target|all> [--version <v>] [--mtime <seconds>]
//!       [--out <dir>]
//! cargo xtask version --channel <stable|beta|edge> --sequence <n>
//! cargo xtask bundles-manifest --release <release.json> --dir <dir>... [--out <file>]
//!       [--require-desktop] [--sign-key-env <NAME>]
//! cargo xtask pointer --release <release.json> --bundles <bundles.json> [--out <file>]
//! cargo xtask sign --document <release.json|bundles.json> --sign-key-env <NAME>
//! cargo xtask keygen --role <dev|release> --name <name> --out <dir> [--seed-file <file>]
//! cargo xtask stamp-installers --channel <c> --base-url <url> --keys <dir> --out <dir>
//! cargo xtask package-manifest --release <release.json> --target <target> --out <file>
//! cargo xtask nfpm-config --release <release.json> --dist <dir> --target <target> --out <dir>
//! cargo xtask desktop-bundle --release <release.json> --dist <dir> --target <target>
//!       --out <dir> [--loader <WebView2Loader.dll>]
//! cargo xtask release-check [--channel <c>] [--since <commit>] [--repository] [--fire <path>]
//!       [--naming-checker <path> --naming-denylist <path>] [--internal-list <path>]
//!       [--release <dir>] [--kb-release <dir>] [--only <id>[,<id>...]]
//! cargo xtask history-scan [--repo <dir>] [--since <commit>] [--naming-checker <path>
//!       --naming-denylist <path>] [--internal-list <path>]
//! cargo xtask notices [--check | --creator NEW_FOLDER]
//! cargo xtask page-packages
//! cargo xtask headers [--fix]
//! cargo xtask fuzz [--budget smoke|release] [--target <name>] [--seconds <n>] [--seed <n>] [--jobs <n>]
//! ```
//!
//! `release-manifest` reads the built `fire-<target>[.exe]`, `fire-helper-<target>[.exe]`,
//! `fire-launch-<target>.exe` and `fire-desktop-<target>[.exe]` files in `<dir>`, computes their
//! size and SHA-256, and writes the release manifest (default `<dir>/release.json`) and its
//! payload `release.payload.json`, the exact bytes a signature covers; with `--sign-key-env`
//! and that variable set, it signs it (D-F17-19, D-F17-25). `package` makes one archive per
//! target from those files, the manifest and `packaging/` (D-F17-12), into `<dir>/packages`
//! unless `--out` says otherwise. `bundles-manifest` and `pointer` write the second signed
//! document and the channel's pointer (D-F17-22); `version` prints the version the pipeline
//! stamps (D-F17-23); `keygen` makes a signing pair (D-F17-25). `nfpm-config` writes the
//! configuration `nfpm` makes a `.deb` and an `.rpm` from, every value written out, and prints
//! it, then the two file names (D-F17-32, D-F17-65). `desktop-bundle` stages the folder a
//! Windows installer or a Linux `AppImage` of the desktop app is made from, each program held
//! to `release.json`, and prints the bundle's file name (D-F17-82); with `--require-desktop`,
//! `release-manifest` and `bundles-manifest` fail unless the desktop program and its bundle are
//! there for the two Windows and the two Linux targets.
//!
//! The release checklist's tools (spec F20, §8): `release-check` runs every item of
//! `docs/releasing.md` a program can check (D-F20-11), or with `--only` the items named and no
//! other (D-F20-43); `history-scan` walks every commit for
//! listed names, internal references, secrets and large files (D-F20-16); `notices` writes
//! `THIRD-PARTY-NOTICES.txt` (D-F20-17); `headers` checks or adds the licence headers
//! (D-F20-18). None of them writes outside the repository, opens a network connection or
//! publishes anything (D-F20-9).

mod bundles;
mod checkout;
mod desktop;
mod docs_check;
mod headers;
mod history_scan;
mod keygen;
mod lists;
mod manifest;
mod nfpm;
mod notices;
mod package;
mod release_check;
mod secrets;
mod stamp;

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use fire_types::{Channel, Timestamp};

use crate::manifest::Options;

const USAGE: &str = "usage: cargo xtask release-manifest --dist <dir> --channel <stable|beta|edge> \
                     --commit <sha> --sequence <n> [--version <v>] [--built-at <rfc3339>] \
                     [--out <file>] [--require-all] [--require-desktop] \
                     [--sign-key-env <NAME>] [--layout-version <n>]\n       \
                     cargo xtask package --dist <dir> --target <target|all> [--version <v>] \
                     [--mtime <seconds>] [--out <dir>]\n       \
                     cargo xtask version --channel <c> --sequence <n>\n       \
                     cargo xtask bundles-manifest --release <file> --dir <dir>... [--out <file>] \
                     [--require-desktop] [--sign-key-env <NAME>]\n       \
                     cargo xtask pointer --release <file> --bundles <file> [--out <file>]\n       \
                     cargo xtask sign --document <file> --sign-key-env <NAME>\n       \
                     cargo xtask keygen --role <dev|release> --name <name> --out <dir> \
                     [--seed-file <file>]\n       \
                     cargo xtask nfpm-config --release <file> --dist <dir> --target <target> \
                     --out <dir>\n       \
                     cargo xtask desktop-bundle --release <file> --dist <dir> --target <target> \
                     --out <dir> [--loader <file>]\n       \
                     cargo xtask release-check [--channel <c>] [--since <commit>] \
                     [--repository] [--fire <path>] [--naming-checker <path> \
                     --naming-denylist <path>] [--internal-list <path>] [--release <dir>] \
                     [--kb-release <dir>] [--only <id>[,<id>...]]\n       \
                     cargo xtask history-scan [--repo <dir>] [--since <commit>] \
                     [--naming-checker <path> --naming-denylist <path>] \
                     [--internal-list <path>]\n       \
                     cargo xtask notices [--check | --creator NEW_FOLDER]\n       \
                     cargo xtask page-packages\n       \
                     cargo xtask headers [--fix]\n       \
                     cargo xtask fuzz [--budget smoke|release] [--target <name>] \
                     [--seconds <n>] [--seed <n>] [--jobs <n>]";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(message) => {
            let _ = writeln!(std::io::stdout().lock(), "{message}");
            ExitCode::SUCCESS
        }
        Err(message) => {
            let _ = writeln!(std::io::stderr().lock(), "xtask: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: &[String]) -> Result<String, String> {
    match args.split_first() {
        Some((command, rest)) if command == "release-manifest" => release_manifest(rest),
        Some((command, rest)) if command == "package" => package(rest),
        Some((command, rest)) if command == "version" => version(rest),
        Some((command, rest)) if command == "bundles-manifest" => bundles_manifest(rest),
        Some((command, rest)) if command == "pointer" => pointer(rest),
        Some((command, rest)) if command == "sign" => sign(rest),
        Some((command, rest)) if command == "keygen" => keygen(rest),
        Some((command, rest)) if command == "stamp-installers" => stamp_installers(rest),
        Some((command, rest)) if command == "package-manifest" => package_manifest(rest),
        Some((command, rest)) if command == "nfpm-config" => nfpm_config(rest),
        Some((command, rest)) if command == "desktop-bundle" => desktop_bundle(rest),
        Some((command, rest)) if command == "release-check" => release_check::command(rest),
        Some((command, rest)) if command == "history-scan" => history_scan::command(rest),
        Some((command, rest)) if command == "notices" => notices::command(rest),
        Some((command, rest)) if command == "page-packages" => notices::page_packages_command(rest),
        Some((command, rest)) if command == "headers" => headers::command(rest),
        Some((command, rest)) if command == "fuzz" => fuzz(rest),
        _ => Err(USAGE.to_owned()),
    }
}

fn release_manifest(args: &[String]) -> Result<String, String> {
    let mut dist = None;
    let mut out = None;
    let mut channel = None;
    let mut commit = None;
    let mut sequence = None;
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    let mut built_at = Timestamp::now();
    let mut require_all = false;
    let mut require_desktop = false;
    let mut sign_key_env = None;
    let mut layout_version = None;

    for (flag, value) in flags(args, &["--require-all", "--require-desktop"])? {
        let Some(value) = value else {
            if flag == "--require-desktop" {
                require_desktop = true;
            } else {
                require_all = true;
            }
            continue;
        };
        match flag {
            "--dist" => dist = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--channel" => channel = Some(parse_channel(value)?),
            "--commit" => commit = Some(value.to_owned()),
            "--sign-key-env" => sign_key_env = Some(value.to_owned()),
            "--version" => value.clone_into(&mut version),
            "--sequence" => {
                sequence =
                    Some(value.parse::<u64>().map_err(|_| {
                        format!("--sequence must be a whole number, not `{value}`")
                    })?);
            }
            "--built-at" => {
                built_at = value
                    .parse()
                    .map_err(|_| format!("--built-at must be an RFC 3339 time, not `{value}`"))?;
            }
            "--layout-version" => {
                layout_version = Some(value.parse::<u32>().map_err(|_| {
                    format!("--layout-version must be a whole number, not `{value}`")
                })?);
            }
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }

    let dist = dist.ok_or_else(|| format!("--dist is required\n{USAGE}"))?;
    let options = Options {
        version,
        channel: channel.ok_or_else(|| format!("--channel is required\n{USAGE}"))?,
        sequence: sequence.ok_or_else(|| format!("--sequence is required\n{USAGE}"))?,
        commit: commit.ok_or_else(|| format!("--commit is required\n{USAGE}"))?,
        built_at,
        require_all,
        require_desktop,
        layout_version,
    };
    let mut manifest = manifest::build(&dist, &options)?;
    let signing = match signing_key(sign_key_env.as_deref()) {
        Some((name, seed)) => {
            manifest::sign(&mut manifest, &seed).map_err(|why| format!("${name}: {why}"))?;
            format!("signed with the key {}", manifest.signatures[0].key_id)
        }
        None => unsigned_because(sign_key_env.as_deref()),
    };
    let out = out.unwrap_or_else(|| dist.join("release.json"));
    write_document(&out, &manifest)?;
    Ok(format!(
        "wrote {} ({} artifacts, {signing})",
        out.display(),
        manifest.artifacts.len()
    ))
}

fn package(args: &[String]) -> Result<String, String> {
    let mut dist = None;
    let mut out = None;
    let mut target = None;
    let mut version = env!("CARGO_PKG_VERSION").to_owned();
    let mut mtime = 0_u64;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--dist" => dist = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--target" => target = Some(value.to_owned()),
            "--version" => value.clone_into(&mut version),
            "--mtime" => {
                mtime = value.parse().map_err(|_| {
                    format!("--mtime must be a whole number of seconds, not `{value}`")
                })?;
            }
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let dist = dist.ok_or_else(|| format!("--dist is required\n{USAGE}"))?;
    let target = target.ok_or_else(|| format!("--target is required\n{USAGE}"))?;
    let out = out.unwrap_or_else(|| dist.join("packages"));
    let inputs = package::Inputs {
        dist,
        repo: package::repository(),
        version,
        mtime,
    };
    let targets: Vec<&str> = if target == "all" {
        fire_types::release::RELEASE_TARGETS
            .iter()
            .map(|(target, _, _)| *target)
            .collect()
    } else {
        vec![target.as_str()]
    };
    let mut written = Vec::new();
    for target in targets {
        written.push(
            package::package(&inputs, target, &out)?
                .display()
                .to_string(),
        );
    }
    Ok(format!("wrote {}", written.join(", ")))
}

/// The seed in the variable `name`, when it is set. The keys are the release maintainers' and,
/// for `dev`, the pipeline's: a variable that is absent or empty leaves the document unsigned, and the
/// message says so; one that is set and not a key fails.
fn signing_key(name: Option<&str>) -> Option<(String, String)> {
    let name = name?;
    std::env::var(name)
        .ok()
        .filter(|value| !value.trim().is_empty())
        .map(|value| (name.to_owned(), value))
}

fn unsigned_because(name: Option<&str>) -> String {
    match name {
        Some(name) => format!("unsigned: ${name} holds no key"),
        None => "unsigned".to_owned(),
    }
}

/// Writes a signed document, and its payload beside it, `<stem>.payload.json`: the exact bytes
/// a signature covers (D-F17-22). The document is read back: what was written is what a client
/// parses.
fn write_document<T>(out: &Path, document: &T) -> Result<(), String>
where
    T: serde::Serialize + serde::de::DeserializeOwned + PartialEq,
{
    let mut text = serde_json::to_string_pretty(document).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(out, &text).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    let payload = payload_path(out);
    std::fs::write(&payload, manifest::signed_bytes(document)?)
        .map_err(|e| format!("cannot write {}: {e}", payload.display()))?;
    let read =
        std::fs::read_to_string(out).map_err(|e| format!("cannot read {}: {e}", out.display()))?;
    let written: T = serde_json::from_str(&read)
        .map_err(|e| format!("{} does not read back: {e}", out.display()))?;
    if written != *document {
        return Err(format!("{} does not round-trip", out.display()));
    }
    Ok(())
}

/// `release.json` → `release.payload.json`.
fn payload_path(document: &Path) -> PathBuf {
    let stem = document.file_stem().map_or_else(
        || "document".to_owned(),
        |stem| stem.to_string_lossy().into_owned(),
    );
    document.with_file_name(format!("{stem}.payload.json"))
}

/// The flags of a command as `(flag, value)`; the names in `switches` take no value.
fn flags<'a>(
    args: &'a [String],
    switches: &[&str],
) -> Result<Vec<(&'a str, Option<&'a str>)>, String> {
    let mut parsed = Vec::new();
    let mut rest = args.iter();
    while let Some(flag) = rest.next() {
        if switches.contains(&flag.as_str()) {
            parsed.push((flag.as_str(), None));
            continue;
        }
        let value = rest
            .next()
            .ok_or_else(|| format!("{flag} needs a value\n{USAGE}"))?;
        parsed.push((flag.as_str(), Some(value.as_str())));
    }
    Ok(parsed)
}

/// `version`: the version the pipeline stamps (D-F17-23).
fn version(args: &[String]) -> Result<String, String> {
    let mut channel = None;
    let mut sequence = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--channel" => channel = Some(parse_channel(value)?),
            "--sequence" => {
                sequence =
                    Some(value.parse::<u64>().map_err(|_| {
                        format!("--sequence must be a whole number, not `{value}`")
                    })?);
            }
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let channel = channel.ok_or_else(|| format!("--channel is required\n{USAGE}"))?;
    let sequence = sequence.ok_or_else(|| format!("--sequence is required\n{USAGE}"))?;
    Ok(stamp(env!("CARGO_PKG_VERSION"), channel, sequence))
}

/// The workspace's version on `stable`, `-beta.<n>` and `-edge.<n>` after it on the others.
fn stamp(package: &str, channel: Channel, sequence: u64) -> String {
    match channel {
        Channel::Stable => package.to_owned(),
        Channel::Beta => format!("{package}-beta.{sequence}"),
        Channel::Edge => format!("{package}-edge.{sequence}"),
    }
}

/// `bundles-manifest`: `bundles.json` and its payload, for the release and the packages and
/// bundles in the folders given.
fn bundles_manifest(args: &[String]) -> Result<String, String> {
    let mut release = None;
    let mut dirs = Vec::new();
    let mut out = None;
    let mut key_env = None;
    let mut require_desktop = false;
    for (flag, value) in flags(args, &["--require-desktop"])? {
        let Some(value) = value else {
            require_desktop = true;
            continue;
        };
        match flag {
            "--release" => release = Some(PathBuf::from(value)),
            "--dir" => dirs.push(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            "--sign-key-env" => key_env = Some(value.to_owned()),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let release = release.ok_or_else(|| format!("--release is required\n{USAGE}"))?;
    let folders: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
    let mut document = bundles::build(&release, &folders)?;
    if require_desktop {
        // Before anything is signed or written: a release that owes a desktop bundle has none.
        let missing = bundles::missing_desktop(&document.bundles, &document.version);
        if !missing.is_empty() {
            return Err(format!(
                "the desktop bundles of this release are not all there; missing: {}",
                missing.join(", ")
            ));
        }
    }
    let signing = match signing_key(key_env.as_deref()) {
        Some((name, seed)) => {
            manifest::sign_bundles(&mut document, &seed)
                .map_err(|why| format!("${name}: {why}"))?;
            format!("signed with the key {}", document.signatures[0].key_id)
        }
        None => unsigned_because(key_env.as_deref()),
    };
    let out = out.unwrap_or_else(|| release.with_file_name("bundles.json"));
    write_document(&out, &document)?;
    Ok(format!(
        "wrote {} ({} packages and bundles, {signing})",
        out.display(),
        document.bundles.len()
    ))
}

/// `pointer`: the channel's `latest.json`, for a release and its bundles document.
fn pointer(args: &[String]) -> Result<String, String> {
    let mut release = None;
    let mut bundles_path = None;
    let mut out = None;
    for (flag, value) in flags(args, &[])? {
        let value = PathBuf::from(value.unwrap_or_default());
        match flag {
            "--release" => release = Some(value),
            "--bundles" => bundles_path = Some(value),
            "--out" => out = Some(value),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let release = release.ok_or_else(|| format!("--release is required\n{USAGE}"))?;
    let bundles_path = bundles_path.ok_or_else(|| format!("--bundles is required\n{USAGE}"))?;
    let pointer = bundles::pointer(&release, &bundles_path)?;
    let out = out.unwrap_or_else(|| release.with_file_name("latest.json"));
    let mut text = serde_json::to_string_pretty(&pointer).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&out, text).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    Ok(format!("wrote {} ({})", out.display(), pointer.tag))
}

/// `sign`: signs a `release.json` or a `bundles.json` again with the key in a variable, and
/// rewrites its payload. For development and for the pipeline's own check (A-F17-16); the
/// pipeline's releases are signed while they are written.
fn sign(args: &[String]) -> Result<String, String> {
    let mut document = None;
    let mut key_env = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--document" => document = Some(PathBuf::from(value)),
            "--sign-key-env" => key_env = Some(value.to_owned()),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let path = document.ok_or_else(|| format!("--document is required\n{USAGE}"))?;
    let (name, seed) = signing_key(key_env.as_deref())
        .ok_or_else(|| format!("--sign-key-env names no variable that holds a key\n{USAGE}"))?;
    let text = std::fs::read_to_string(&path)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let value: serde_json::Value =
        serde_json::from_str(&text).map_err(|e| format!("{} is not JSON: {e}", path.display()))?;
    let key_id = if value.get("bundles").is_some() {
        let mut bundles: fire_types::BundlesManifest = serde_json::from_value(value)
            .map_err(|e| format!("{} is not a bundles document: {e}", path.display()))?;
        manifest::sign_bundles(&mut bundles, &seed).map_err(|why| format!("${name}: {why}"))?;
        write_document(&path, &bundles)?;
        bundles.signatures[0].key_id.clone()
    } else {
        let mut release: fire_types::ReleaseManifest = serde_json::from_value(value)
            .map_err(|e| format!("{} is not a release manifest: {e}", path.display()))?;
        manifest::sign(&mut release, &seed).map_err(|why| format!("${name}: {why}"))?;
        write_document(&path, &release)?;
        release.signatures[0].key_id.clone()
    };
    Ok(format!("signed {} with the key {key_id}", path.display()))
}

/// `keygen`: an Ed25519 pair for signing releases (D-F17-25).
fn keygen(args: &[String]) -> Result<String, String> {
    let mut role = None;
    let mut name = None;
    let mut out = None;
    let mut seed_file = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--role" => role = Some(value.to_owned()),
            "--name" => name = Some(value.to_owned()),
            "--out" => out = Some(PathBuf::from(value)),
            "--seed-file" => seed_file = Some(PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let role = role.ok_or_else(|| format!("--role is required\n{USAGE}"))?;
    let name = name.ok_or_else(|| format!("--name is required\n{USAGE}"))?;
    let out = out.ok_or_else(|| format!("--out is required\n{USAGE}"))?;
    let made = keygen::keygen(&role, &name, &out, seed_file.as_deref())?;
    let mut message = format!("wrote {} (key {})", made.public.display(), made.key_id);
    match made.seed {
        Some(seed) => {
            message.push_str(
                "\nthe seed, shown this once; put it in the secret store and nowhere else:\n",
            );
            message.push_str(&seed);
        }
        None => message.push_str("; the seed is in the file given, readable by its owner only"),
    }
    Ok(message)
}

/// `package-manifest`: the `install.json` a `.deb` or `.rpm` carries (D-F17-32).
fn package_manifest(args: &[String]) -> Result<String, String> {
    let mut release = None;
    let mut target = None;
    let mut out = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--release" => release = Some(PathBuf::from(value)),
            "--target" => target = Some(value.to_owned()),
            "--out" => out = Some(PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}")),
        }
    }
    let release = release.ok_or("--release is required")?;
    let target = target.ok_or("--target is required")?;
    let out = out.ok_or("--out is required")?;
    let manifest = bundles::package_manifest(&release, &target)?;
    let mut text = serde_json::to_string_pretty(&manifest).map_err(|e| e.to_string())?;
    text.push('\n');
    std::fs::write(&out, text).map_err(|e| format!("cannot write {}: {e}", out.display()))?;
    Ok(format!("wrote {}", out.display()))
}

/// `nfpm-config`: the configuration of a `.deb` and an `.rpm`, every value written out
/// (D-F17-32, D-F17-65). Prints `config <path>`, `deb <file>` and `rpm <file>`, one a line.
fn nfpm_config(args: &[String]) -> Result<String, String> {
    let mut release = None;
    let mut dist = None;
    let mut target = None;
    let mut out = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--release" => release = Some(PathBuf::from(value)),
            "--dist" => dist = Some(PathBuf::from(value)),
            "--target" => target = Some(value.to_owned()),
            "--out" => out = Some(PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let release = release.ok_or_else(|| format!("--release is required\n{USAGE}"))?;
    let dist = dist.ok_or_else(|| format!("--dist is required\n{USAGE}"))?;
    let target = target.ok_or_else(|| format!("--target is required\n{USAGE}"))?;
    let out = out.ok_or_else(|| format!("--out is required\n{USAGE}"))?;
    let rendered = nfpm::render(&release, &dist, &target, &out)?;
    Ok(format!(
        "config {}\ndeb {}\nrpm {}",
        rendered.config.display(),
        rendered.deb,
        rendered.rpm
    ))
}

/// `desktop-bundle`: the folder a desktop bundle of one target is made from, each program held
/// to the release (D-F17-82). Prints `folder`, `format`, `file`, `version`, `file-version`,
/// `arch` and `signed`, one a line, for the step that runs `makensis` or `mksquashfs`.
fn desktop_bundle(args: &[String]) -> Result<String, String> {
    let mut release = None;
    let mut dist = None;
    let mut target = None;
    let mut out = None;
    let mut loader = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--release" => release = Some(PathBuf::from(value)),
            "--dist" => dist = Some(PathBuf::from(value)),
            "--target" => target = Some(value.to_owned()),
            "--out" => out = Some(PathBuf::from(value)),
            "--loader" => loader = Some(PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let release = release.ok_or_else(|| format!("--release is required\n{USAGE}"))?;
    let dist = dist.ok_or_else(|| format!("--dist is required\n{USAGE}"))?;
    let target = target.ok_or_else(|| format!("--target is required\n{USAGE}"))?;
    let out = out.ok_or_else(|| format!("--out is required\n{USAGE}"))?;
    let staged = desktop::stage(&release, &dist, &target, loader.as_deref(), &out)?;
    Ok(format!(
        "folder {}\nformat {}\nfile {}\nversion {}\nfile-version {}\narch {}\nsigned {}",
        staged.folder.display(),
        staged.format.as_str(),
        staged.file,
        staged.version,
        staged.file_version,
        staged.arch,
        staged.signed
    ))
}

/// `stamp-installers`: the one-line installers of a channel (D-F17-30).
fn stamp_installers(args: &[String]) -> Result<String, String> {
    let mut channel = None;
    let mut base_url = None;
    let mut keys = None;
    let mut out = None;
    for (flag, value) in flags(args, &[])? {
        let value = value.unwrap_or_default();
        match flag {
            "--channel" => channel = Some(parse_channel(value)?),
            "--base-url" => base_url = Some(value.to_owned()),
            "--keys" => keys = Some(PathBuf::from(value)),
            "--out" => out = Some(PathBuf::from(value)),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    let channel = channel.ok_or_else(|| format!("--channel is required\n{USAGE}"))?;
    let base_url = base_url.ok_or_else(|| format!("--base-url is required\n{USAGE}"))?;
    let keys = keys.ok_or_else(|| format!("--keys is required\n{USAGE}"))?;
    let out = out.ok_or_else(|| format!("--out is required\n{USAGE}"))?;
    let written = stamp::stamp(channel, &base_url, &keys, &out)?;
    Ok(format!(
        "wrote {}",
        written
            .iter()
            .map(|path| path.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// `fuzz`: the harness of `crates/fire-fuzz`, built optimised, with these arguments (spec F20,
/// D-F20-14, D-F20-37). `--budget release` is RC-13: ten minutes a target.
fn fuzz(args: &[String]) -> Result<String, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let status = std::process::Command::new(cargo)
        .args([
            "run",
            "--release",
            "--locked",
            "--package",
            "fire-fuzz",
            "--",
        ])
        .args(args)
        .current_dir(checkout::workspace())
        .status()
        .map_err(|error| format!("cannot run cargo: {error}"))?;
    if status.success() {
        Ok("every fuzz target ran its budget with no failure".to_owned())
    } else {
        Err(
            "a fuzz target failed: its input is saved under crates/fire-fuzz/regressions/ \
             (see above)"
                .to_owned(),
        )
    }
}

fn parse_channel(value: &str) -> Result<Channel, String> {
    match value {
        "stable" => Ok(Channel::Stable),
        "beta" => Ok(Channel::Beta),
        "edge" => Ok(Channel::Edge),
        other => Err(format!(
            "--channel must be stable, beta or edge, not `{other}`"
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::ReleaseManifest;

    fn strings(args: &[&str]) -> Vec<String> {
        args.iter().map(|arg| (*arg).to_owned()).collect()
    }

    #[test]
    fn writes_the_manifest_file_and_its_payload() {
        let dist = tempfile::tempdir().unwrap();
        std::fs::write(dist.path().join("fire-x86_64-unknown-linux-gnu"), b"elf").unwrap();
        let dir = dist.path().to_string_lossy().into_owned();
        let message = run(&strings(&[
            "release-manifest",
            "--dist",
            &dir,
            "--channel",
            "edge",
            "--commit",
            "0123456789abcdef0123456789abcdef01234567",
            "--sequence",
            "1794571200",
            "--built-at",
            "2026-11-13T10:00:00Z",
        ]))
        .unwrap();
        assert!(message.contains("1 artifacts"), "{message}");

        let text = std::fs::read_to_string(dist.path().join("release.json")).unwrap();
        assert!(text.ends_with("}\n"));
        let manifest: ReleaseManifest = serde_json::from_str(&text).unwrap();
        assert_eq!(manifest.sequence, 1_794_571_200);
        assert_eq!(manifest.built_at.to_string(), "2026-11-13T10:00:00.000Z");
        assert_eq!(manifest.version, env!("CARGO_PKG_VERSION"));
        assert!(!manifest.signed);
        let payload = std::fs::read(dist.path().join("release.payload.json")).unwrap();
        assert_eq!(
            payload,
            fire_types::release::signed_bytes(&manifest).unwrap()
        );
    }

    #[test]
    // One story, from the files in `dist/` to a refusal: split, it would be read in pieces.
    #[allow(clippy::too_many_lines)]
    fn a_release_signed_by_a_throw_away_key_verifies_as_fire_does_and_a_byte_changed_refuses_it() {
        // A-F17-16: both documents sign and verify with a key made here; a byte changed in
        // either refuses it.
        let dist = tempfile::tempdir().unwrap();
        std::fs::write(
            dist.path().join("fire-x86_64-pc-windows-gnullvm.exe"),
            b"pe",
        )
        .unwrap();
        std::fs::write(
            dist.path()
                .join("fire-launch-x86_64-pc-windows-gnullvm.exe"),
            b"la",
        )
        .unwrap();
        let packages = dist.path().join("packages");
        std::fs::create_dir_all(&packages).unwrap();
        std::fs::write(
            packages.join("ever-fire-0.1.0-edge.7-x86_64-pc-windows-gnullvm.zip"),
            b"zip",
        )
        .unwrap();
        let keys = dist.path().join("keys");
        let made = keygen::write_pair("dev", "test", &keys, None, &[9; 32]).unwrap();
        let seed = made.seed.unwrap();
        let dir = dist.path().to_string_lossy().into_owned();
        // Written unsigned by the command, then signed as `--sign-key-env` signs: a test does
        // not set a variable of its process.
        run(&strings(&[
            "release-manifest",
            "--dist",
            &dir,
            "--channel",
            "edge",
            "--commit",
            &"0".repeat(40),
            "--sequence",
            "7",
            "--version",
            "0.1.0-edge.7",
        ]))
        .unwrap();
        let release_path = dist.path().join("release.json");
        let mut release: ReleaseManifest =
            serde_json::from_slice(&std::fs::read(&release_path).unwrap()).unwrap();
        assert!(
            release
                .artifacts
                .iter()
                .any(|a| a.kind == fire_types::ArtifactKind::Launcher)
        );
        manifest::sign(&mut release, &seed).unwrap();
        write_document(&release_path, &release).unwrap();
        let mut bundles_document = bundles::build(&release_path, &[&packages]).unwrap();
        assert_eq!(bundles_document.bundles.len(), 1);
        manifest::sign_bundles(&mut bundles_document, &seed).unwrap();
        let bundles_path = dist.path().join("bundles.json");
        write_document(&bundles_path, &bundles_document).unwrap();
        assert_eq!(
            std::fs::read(dist.path().join("bundles.payload.json")).unwrap(),
            fire_types::release::signed_bytes(&bundles_document).unwrap()
        );
        run(&strings(&[
            "pointer",
            "--release",
            &release_path.to_string_lossy(),
            "--bundles",
            &bundles_path.to_string_lossy(),
        ]))
        .unwrap();

        let keyring = fire_update::keys::Keyring::from_dir(&keys).unwrap();
        let trusting = fire_update::release::Trusting {
            keys: &keyring,
            allow_unsigned: false,
        };
        let pointer = fire_update::release::read_pointer(
            &std::fs::read(dist.path().join("latest.json")).unwrap(),
            Channel::Edge,
        )
        .unwrap();
        let release_bytes = std::fs::read(&release_path).unwrap();
        let verified = fire_update::release::read_release(
            &release_bytes,
            Some(&pointer),
            Channel::Edge,
            trusting,
        )
        .unwrap();
        let bundles_bytes = std::fs::read(&bundles_path).unwrap();
        fire_update::release::read_bundles(&bundles_bytes, Some(&pointer), &verified, trusting)
            .unwrap();

        let changed = String::from_utf8(release_bytes)
            .unwrap()
            .replace("\"sequence\": 7", "\"sequence\": 8");
        let refused =
            fire_update::release::read_release(changed.as_bytes(), None, Channel::Edge, trusting)
                .unwrap_err();
        assert_eq!(
            refused.reason(),
            Some(fire_update::Reason::ReleaseSignatureInvalid)
        );
        let changed = String::from_utf8(bundles_bytes)
            .unwrap()
            .replace("\"bytes\": 3", "\"bytes\": 4");
        let refused =
            fire_update::release::read_bundles(changed.as_bytes(), None, &verified, trusting)
                .unwrap_err();
        assert_eq!(
            refused.reason(),
            Some(fire_update::Reason::ReleaseSignatureInvalid)
        );
    }

    #[test]
    fn the_stamped_version_names_the_channel() {
        assert_eq!(stamp("0.7.0", Channel::Stable, 1204), "0.7.0");
        assert_eq!(stamp("0.7.0", Channel::Beta, 1204), "0.7.0-beta.1204");
        assert_eq!(stamp("0.7.0", Channel::Edge, 1204), "0.7.0-edge.1204");
        assert_eq!(
            run(&strings(&[
                "version",
                "--channel",
                "edge",
                "--sequence",
                "5"
            ]))
            .unwrap(),
            format!("{}-edge.5", env!("CARGO_PKG_VERSION"))
        );
    }

    #[test]
    fn wrong_command_lines_are_refused_with_a_reason() {
        for args in [
            &[][..],
            &["publish"],
            &["release-manifest"],
            &["release-manifest", "--dist"],
            &["release-manifest", "--dist", "x", "--channel", "nightly"],
            &["release-manifest", "--dist", "x", "--sequence", "soon"],
            &["release-manifest", "--dist", "x", "--built-at", "today"],
            &["release-manifest", "--dist", "x", "--colour", "red"],
            &[
                "release-manifest",
                "--dist",
                "x",
                "--channel",
                "edge",
                "--commit",
                "abc",
            ],
            &["version", "--channel", "edge"],
            &["sign", "--document", "x"],
            &["keygen", "--role", "dev"],
        ] {
            assert!(run(&strings(args)).is_err(), "{args:?}");
        }
    }
}

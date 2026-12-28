// SPDX-License-Identifier: Apache-2.0
//! `cargo xtask release-check` (spec F20, D-F20-11): every item of the release checklist
//! (`docs/releasing.md`) that a program can check, and one line for each of the others.
//!
//! One line per item: its id, its status and one sentence. `pass` and `fail` are the mechanical
//! items; `manual` is an item a person signs (an item the maintainers sign says `maintainers:`); `skipped`
//! is an item of the other tier or of another channel; `not-run` is a mechanical item whose
//! input was not given — the sentence says which option gives it (D-F20-28). A failure's
//! sentence says what to look at and never holds the matched text of a list or a secret. The
//! command exits non-zero when a mechanical item fails.
//!
//! It reads the checkout, runs `git` and `cargo metadata --offline` and, when given them, the
//! naming checker and a `fire` binary; it writes no file and opens no network connection: the
//! pipeline's status (RC-1) is read by a maintainer, not by the command.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fire_types::Channel;

use crate::checkout::Checkout;
use crate::history_scan::{self, Commits, Scan};
use crate::lists::{Joined, ListCheck};

/// The two tiers of D-F20-8.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tier {
    /// Every release: RC-1 … RC-17.
    Every,
    /// The repository as a whole, when asked for: RC-P1 … RC-P13.
    Repository,
}

/// Every item's id, in the page's order, with its tier.
pub(crate) const ITEMS: &[(&str, Tier)] = &[
    ("RC-1", Tier::Every),
    ("RC-2", Tier::Every),
    ("RC-3", Tier::Every),
    ("RC-4", Tier::Every),
    ("RC-5", Tier::Every),
    ("RC-6", Tier::Every),
    ("RC-7", Tier::Every),
    ("RC-8", Tier::Every),
    ("RC-9", Tier::Every),
    ("RC-10", Tier::Every),
    ("RC-11", Tier::Every),
    ("RC-12", Tier::Every),
    ("RC-13", Tier::Every),
    ("RC-14", Tier::Every),
    ("RC-15", Tier::Every),
    ("RC-16", Tier::Every),
    ("RC-17", Tier::Every),
    ("RC-P1", Tier::Repository),
    ("RC-P2", Tier::Repository),
    ("RC-P3", Tier::Repository),
    ("RC-P4", Tier::Repository),
    ("RC-P5", Tier::Repository),
    ("RC-P6", Tier::Repository),
    ("RC-P7", Tier::Repository),
    ("RC-P8", Tier::Repository),
    ("RC-P9", Tier::Repository),
    ("RC-P10", Tier::Repository),
    ("RC-P11", Tier::Repository),
    ("RC-P12", Tier::Repository),
    ("RC-P13", Tier::Repository),
];

/// What an item came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Status {
    Pass,
    Fail,
    Manual,
    Skipped,
    NotRun,
}

impl Status {
    const fn word(self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Manual => "manual",
            Self::Skipped => "skipped",
            Self::NotRun => "not-run",
        }
    }
}

/// One item's line, and the lines under it (files, findings), each never a matched text.
#[derive(Debug, Clone)]
pub(crate) struct Line {
    pub(crate) id: &'static str,
    pub(crate) status: Status,
    pub(crate) sentence: String,
    pub(crate) details: Vec<String>,
}

/// The command's options.
#[derive(Debug, Clone)]
pub(crate) struct Options {
    pub(crate) root: PathBuf,
    pub(crate) channel: Channel,
    /// The previous release, for RC-9 and RC-10.
    pub(crate) since: Option<String>,
    pub(crate) repository: bool,
    pub(crate) naming_checker: Option<PathBuf>,
    pub(crate) naming_denylist: Option<PathBuf>,
    pub(crate) internal_list: Option<PathBuf>,
    /// A folder with `release.json` and `bundles.json` (and the files they list), for RC-3.
    pub(crate) release: Option<PathBuf>,
    /// A knowledge-base release folder (as `fire kb sync --kb-source` reads), for RC-5.
    pub(crate) kb_release: Option<PathBuf>,
    /// A `fire` binary, for RC-6's command page.
    pub(crate) fire: Option<PathBuf>,
    /// `--only`: the items to run and judge, and no other (D-F20-43). `None`: every item of
    /// the tier.
    pub(crate) only: Option<Vec<&'static str>>,
}

/// The two list checks, made from the options, or stand-ins in tests.
pub(crate) struct Lists<'a> {
    pub(crate) naming: Option<&'a dyn ListCheck>,
    pub(crate) internal: Option<&'a dyn ListCheck>,
}

/// How many detail lines an item prints at most; the sentence gives the count.
const DETAILS: usize = 20;

fn line(id: &'static str, status: Status, sentence: impl Into<String>) -> Line {
    Line {
        id,
        status,
        sentence: sentence.into(),
        details: Vec::new(),
    }
}

fn with_details(mut line: Line, details: Vec<String>) -> Line {
    line.details = details.into_iter().take(DETAILS).collect();
    line
}

/// Runs every item — or, with `--only`, the items it names and no other, whatever their tier.
pub(crate) fn run(options: &Options, lists: &Lists<'_>) -> Vec<Line> {
    let checkout = Checkout::new(&options.root);
    let mut lines = Vec::new();
    for (id, tier) in ITEMS {
        if let Some(only) = &options.only {
            if !only.contains(id) {
                continue;
            }
        } else if *tier == Tier::Repository && !options.repository {
            lines.push(line(
                id,
                Status::Skipped,
                "about the repository as a whole: --repository",
            ));
            continue;
        }
        let checked = item(id, options, lists, &checkout, &lines);
        lines.push(checked);
    }
    lines
}

fn channel_name(channel: Channel) -> &'static str {
    channel.as_str()
}

/// One item. `before` holds the items already run, for those that sum others up.
#[allow(clippy::too_many_lines)] // One arm per item of the page, in its order.
fn item(
    id: &'static str,
    options: &Options,
    lists: &Lists<'_>,
    checkout: &Checkout,
    before: &[Line],
) -> Line {
    let edge = options.channel == Channel::Edge;
    match id {
        "RC-1" => line(
            id,
            Status::Manual,
            "a maintainer: the pipeline's run of the release's commit is green (this command \
             opens no network connection to read it)",
        ),
        "RC-2" => line(
            id,
            if edge {
                Status::Skipped
            } else {
                Status::Manual
            },
            if edge {
                "edge is built from develop itself".to_owned()
            } else {
                format!(
                    "a maintainer: {} was reached through develop, stage and main by ordinary merges",
                    channel_name(options.channel)
                )
            },
        ),
        "RC-3" => release_documents(id, options),
        "RC-4" => {
            let macos = match options.channel {
                Channel::Edge => {
                    return line(id, Status::Skipped, "edge carries no publisher signature");
                }
                Channel::Beta => {
                    "The macOS programs may be unsigned on beta: the pipeline's signing step \
                     says whether they are"
                }
                Channel::Stable => {
                    "The macOS programs must be signed and notarised on stable: the pipeline \
                     publishes nothing until it has the certificate and the notary key, and \
                     Apple accepts them"
                }
            };
            line(
                id,
                Status::Fail,
                format!(
                    "maintainers: this command does not read the programs' signatures, so no \
                     release is offered on this channel (the pipeline signs the Windows programs \
                     as Ever Co. LTD and verifies each). {macos}"
                ),
            )
        }
        "RC-5" => knowledge_base(id, options),
        "RC-6" => docs(id, options, checkout),
        "RC-7" => match crate::notices::check(&options.root, &crate::notices::Inputs::fire()) {
            Ok(()) => line(
                id,
                Status::Pass,
                format!("{} is current", crate::notices::FILE),
            ),
            Err(sentence) => line(id, Status::Fail, sentence),
        },
        "RC-8" => match crate::headers::missing(checkout) {
            Ok(missing) if missing.is_empty() => line(
                id,
                Status::Pass,
                "every source file carries its licence header",
            ),
            Ok(missing) => with_details(
                line(
                    id,
                    Status::Fail,
                    format!(
                        "{} source files have no licence header: run `cargo xtask headers --fix`",
                        missing.len()
                    ),
                ),
                missing,
            ),
            Err(error) => line(id, Status::Fail, error),
        },
        "RC-9" => naming(id, options, lists, checkout),
        "RC-10" => secrets(id, options, checkout),
        "RC-11" => piece(
            id,
            checkout,
            "crates/fire-types/tests/pairing.rs",
            "the pairing-readiness checks",
            "cargo test -p fire-types --test pairing",
        ),
        "RC-12" => piece(
            id,
            checkout,
            "tests/controller/Cargo.toml",
            "the fake controller (spec F19)",
            "cargo test -p fire-fake-controller, which the M8 demo runs",
        ),
        "RC-13" => piece(
            id,
            checkout,
            "crates/fire-fuzz/Cargo.toml",
            "the fuzz harness (spec F20)",
            "cargo xtask fuzz --budget release, ten minutes a target, in the pipeline's Linux job",
        ),
        "RC-14" => line(
            id,
            Status::Manual,
            "the pipeline: the previous release updates to this one and rolls back when its \
             health check fails",
        ),
        "RC-15" => line(
            id,
            Status::Manual,
            "a maintainer: the milestone demos with this release's programs on each system a \
             machine exists for; maintainers: test machines for the other systems",
        ),
        "RC-16" => line(
            id,
            if options.channel == Channel::Stable {
                Status::Manual
            } else {
                Status::Skipped
            },
            "a maintainer, once per stable release: a capture of a whole setup with sharing off",
        ),
        "RC-17" => line(
            id,
            Status::Manual,
            "a maintainer: the hardening review of this release is recorded outside the \
             repository; maintainers: a finding accepted rather than closed",
        ),
        "RC-P1" => line(
            id,
            Status::Manual,
            "maintainers: what is published, and where",
        ),
        "RC-P2" => line(
            id,
            Status::Manual,
            "a maintainer: `cargo xtask history-scan` over both repositories, with both lists; \
             maintainers: what is done with a finding",
        ),
        "RC-P3" => internal(id, lists, checkout),
        "RC-P4" => files_present(
            id,
            checkout,
            &["SECURITY.md", "docs/security.md"],
            "a maintainer: both are current; maintainers: the reporting channel (the repository \
             host's private reporting, turned on with RC-P12, or an address)",
        ),
        "RC-P5" => repository_files(id, checkout, before),
        "RC-P6" => line(
            id,
            Status::Manual,
            "maintainers: the licence questions — engines under copyleft licences as separate \
             processes, NVIDIA's runtime libraries from an engine's release, restricted model \
             licences, the licence of shared results",
        ),
        "RC-P7" => files_present(
            id,
            checkout,
            &["CONTRIBUTING.md"],
            "maintainers: the contribution terms (the default is the Apache License's clause 5)",
        ),
        "RC-P8" => line(
            id,
            Status::Manual,
            "maintainers: install paths, release documents and knowledge-base bundles reachable \
             without a token or an access gate, and so are the docs site's public pages",
        ),
        "RC-P9" => keys(id, checkout),
        "RC-P10" => match crate::docs_check::to_be_defined(checkout) {
            Ok(open) => with_details(
                line(
                    id,
                    Status::Manual,
                    format!(
                        "a maintainer: every page says what is true that day; {} \"to be defined\" \
                         left on the site, each resolved or still honest",
                        open.len()
                    ),
                ),
                open,
            ),
            Err(error) => line(id, Status::Fail, error),
        },
        "RC-P11" => line(
            id,
            Status::Manual,
            "the knowledge base's maintainers: the same checks of its own repository (KR-F20-1)",
        ),
        "RC-P12" => line(
            id,
            Status::Manual,
            "maintainers: protected develop, stage and main; private vulnerability reporting on; \
             hosted workflow runners off",
        ),
        "RC-P13" => line(
            id,
            Status::Manual,
            "maintainers: the product's name with its trademark sign",
        ),
        other => line(other, Status::Fail, "no check is known for this id"),
    }
}

/// RC-11, RC-12, RC-13: a piece proved by another command. `fail` while the piece is not in the
/// tree, naming it; `manual` with the command that proves it once it is.
fn piece(id: &'static str, checkout: &Checkout, file: &str, what: &str, proof: &str) -> Line {
    if checkout.has(file) {
        line(id, Status::Manual, format!("proved by `{proof}`"))
    } else {
        line(
            id,
            Status::Fail,
            format!("not built in this tree: {what} ({file} is missing)"),
        )
    }
}

fn files_present(id: &'static str, checkout: &Checkout, files: &[&str], then: &str) -> Line {
    let missing: Vec<&str> = files.iter().copied().filter(|f| !checkout.has(f)).collect();
    if missing.is_empty() {
        line(id, Status::Manual, then)
    } else {
        line(id, Status::Fail, format!("missing: {}", missing.join(", ")))
    }
}

/// RC-P5: `LICENSE`, `NOTICE`, the notices file, and RC-7 and RC-8.
fn repository_files(id: &'static str, checkout: &Checkout, before: &[Line]) -> Line {
    let missing: Vec<&str> = ["LICENSE", "NOTICE", crate::notices::FILE]
        .into_iter()
        .filter(|f| !checkout.has(f))
        .collect();
    let failed: Vec<&str> = before
        .iter()
        .filter(|l| matches!(l.id, "RC-7" | "RC-8") && l.status != Status::Pass)
        .map(|l| l.id)
        .collect();
    if missing.is_empty() && failed.is_empty() {
        line(
            id,
            Status::Pass,
            "LICENSE, NOTICE and the third-party notices are in place, current, and every source \
             file has its header",
        )
    } else {
        let mut sentence = String::new();
        if !missing.is_empty() {
            let _ = write!(sentence, "missing: {}", missing.join(", "));
        }
        if !failed.is_empty() {
            if !sentence.is_empty() {
                sentence.push_str("; ");
            }
            let _ = write!(sentence, "{} failed", failed.join(" and "));
        }
        line(id, Status::Fail, sentence)
    }
}

/// RC-3: the release documents in `--release`, read as Fire reads them, and every file they
/// list that is in the folder against its size and hash.
fn release_documents(id: &'static str, options: &Options) -> Line {
    let edge = options.channel == Channel::Edge;
    let Some(dir) = &options.release else {
        return line(
            id,
            if edge { Status::NotRun } else { Status::Fail },
            if edge {
                "no release folder: --release <dir> with release.json and bundles.json (the \
                 pipeline's release job writes and checks them)"
                    .to_owned()
            } else {
                "maintainers: beta and stable are signed with the release key; --release <dir> \
                 with release.json and bundles.json"
                    .to_owned()
            },
        );
    };
    match verify_release(dir, options.channel) {
        Ok(sentence) => line(id, Status::Pass, sentence),
        Err(sentence) => line(id, Status::Fail, sentence),
    }
}

fn verify_release(dir: &Path, channel: Channel) -> Result<String, String> {
    use fire_update::release::{Trusting, read_bundles, read_pointer, read_release, sha256_hex};
    let read = |name: &str| {
        std::fs::read(dir.join(name)).map_err(|error| format!("{name} cannot be read: {error}"))
    };
    let keys = fire_update::keys::Keyring::compiled_in();
    let trusting = Trusting {
        keys: &keys,
        // On edge a release may be unsigned, when no development key was given to the run.
        allow_unsigned: channel == Channel::Edge,
    };
    let pointer = match std::fs::read(dir.join("latest.json")) {
        Ok(bytes) => Some(read_pointer(&bytes, channel).map_err(|error| error.to_string())?),
        Err(_) => None,
    };
    let release = read_release(&read("release.json")?, pointer.as_ref(), channel, trusting)
        .map_err(|error| error.to_string())?;
    let bundles = read_bundles(&read("bundles.json")?, pointer.as_ref(), &release, trusting)
        .map_err(|error| error.to_string())?;
    let mut checked = 0;
    let files = release
        .document
        .artifacts
        .iter()
        .map(|a| (a.file.as_str(), a.bytes, a.sha256.as_str()))
        .chain(
            bundles
                .document
                .bundles
                .iter()
                .map(|b| (b.file.as_str(), b.bytes, b.sha256.as_str())),
        );
    for (file, bytes, sha256) in files {
        // Where the pipeline's release job leaves them: the programs beside the documents, the
        // packages and the bundles (the system packages, the desktop bundles) in folders of
        // their own.
        let path = [
            dir.join(file),
            dir.join("packages").join(file),
            dir.join("bundles").join(file),
        ]
        .into_iter()
        .find(|path| path.is_file());
        let Some(path) = path else {
            continue;
        };
        let content = std::fs::read(&path)
            .map_err(|error| format!("{} cannot be read: {error}", path.display()))?;
        if content.len() as u64 != bytes || sha256_hex(&content) != sha256 {
            return Err(format!("{file} is not the file the release documents list"));
        }
        checked += 1;
    }
    Ok(format!(
        "release.json and bundles.json of {} read as Fire reads them ({:?}); {checked} files \
         match their size and hash",
        release.document.version, release.trust
    ))
}

/// RC-5: the knowledge-base release in `--kb-release` verifies on the channel with the keys
/// compiled into this build and has not expired.
fn knowledge_base(id: &'static str, options: &Options) -> Line {
    let Some(dir) = &options.kb_release else {
        return line(
            id,
            Status::NotRun,
            "no knowledge-base release: --kb-release <dir>, a folder as `fire kb sync \
             --kb-source` reads (the brain's evaluation gate is the knowledge base's own)",
        );
    };
    match verify_kb(dir, options.channel) {
        Ok(sentence) => line(id, Status::Pass, sentence),
        Err(sentence) => line(id, Status::Fail, sentence),
    }
}

fn verify_kb(dir: &Path, channel: Channel) -> Result<String, String> {
    use fire_kb::source::{BundleSource, DirSource, FetchedContent};
    use fire_kb::verify::{Content, Request};
    let source = DirSource::open(dir).map_err(|error| error.to_string())?;
    let release = source
        .latest(channel, 1)
        .map_err(|error| error.to_string())?
        .ok_or_else(|| format!("{} holds no release on {}", dir.display(), channel.as_str()))?;
    let fetched = source
        .fetch(channel, 1, release)
        .map_err(|error| error.to_string())?;
    let keys = fire_kb::TrustedKeys::compiled_in(channel);
    let now = i64::try_from(fire_types::Timestamp::now().unix_millis() / 1000).unwrap_or(i64::MAX);
    let content = match &fetched.content {
        FetchedContent::Archive(bytes) => Content::Archive(bytes),
        FetchedContent::Files(files) => Content::Files(files.clone()),
    };
    let verified = fire_kb::verify(Request {
        manifest_bytes: &fetched.manifest_bytes,
        signature_text: fetched.signature_text.as_deref(),
        keys: &keys,
        channel,
        now,
        floor: None,
        fire_version: env!("CARGO_PKG_VERSION"),
        content,
        limits: fire_kb::Limits::default(),
    })
    .map_err(|reason| format!("the knowledge-base release is refused: {reason}"))?;
    Ok(format!(
        "knowledge-base release {} verifies on {} with this build's keys and has not expired \
         (the brain's evaluation gate is the knowledge base's own)",
        verified.manifest.release,
        channel.as_str()
    ))
}

/// RC-6: links, the API pages, the reason codes, and with `--fire` the command page.
fn docs(id: &'static str, options: &Options, checkout: &Checkout) -> Line {
    let mut problems = Vec::new();
    let mut sentences = Vec::new();
    let mut part = |name: &str, found: Result<Vec<String>, String>| match found {
        Ok(found) if found.is_empty() => {}
        Ok(found) => {
            sentences.push(format!("{} {name}", found.len()));
            problems.extend(found);
        }
        Err(error) => {
            sentences.push(format!("{name} could not be checked ({error})"));
        }
    };
    part("broken links", crate::docs_check::broken_links(checkout));
    part(
        "differences between the API pages and the OpenAPI document",
        crate::docs_check::route_differences(checkout),
    );
    part(
        "reason codes missing from docs/reason-codes.md",
        crate::docs_check::missing_reason_codes(checkout),
    );
    let fire_compared = if let Some(fire) = &options.fire {
        part(
            "commands missing from docs/cli.md",
            crate::docs_check::commands_not_on_page(checkout, fire),
        );
        true
    } else {
        false
    };
    if !sentences.is_empty() {
        return with_details(line(id, Status::Fail, sentences.join("; ")), problems);
    }
    if fire_compared {
        line(
            id,
            Status::Pass,
            "no broken link; the API pages, the reason codes and the command page match",
        )
    } else {
        line(
            id,
            Status::NotRun,
            "no broken link; the API pages and the reason codes match; the command page was not \
             compared: --fire <path to the fire binary>",
        )
    }
}

/// The tracked text files as one text, each line told by its file.
fn tree_text(checkout: &Checkout) -> Result<Joined<String>, String> {
    let mut joined = Joined::new();
    for path in checkout.tracked()? {
        if let Some(text) = checkout.text(&path) {
            joined.push(path, &text);
        }
    }
    Ok(joined)
}

/// The hits of a list check over the tree, as `path:line`.
fn tree_hits(list: &dyn ListCheck, checkout: &Checkout) -> Result<Vec<String>, String> {
    let tree = tree_text(checkout)?;
    Ok(list
        .lines(&tree.text)?
        .into_iter()
        .filter_map(|line| tree.at(line))
        .map(|(path, line)| format!("{path}:{line}"))
        .collect())
}

/// RC-9: the naming check over the tree, and over the commits since the previous release.
fn naming(id: &'static str, options: &Options, lists: &Lists<'_>, checkout: &Checkout) -> Line {
    let Some(list) = lists.naming else {
        return line(
            id,
            Status::NotRun,
            "needs a checker and a word list of your own: --naming-checker <path> \
             --naming-denylist <path>",
        );
    };
    let mut found = match tree_hits(list, checkout) {
        Ok(found) => found,
        Err(error) => return line(id, Status::Fail, error),
    };
    let mut over = "the tree".to_owned();
    if let Some(since) = &options.since {
        match history_scan::scan(
            checkout,
            &Commits::Since(since.clone()),
            &Scan {
                naming: Some(list),
                internal: None,
            },
        ) {
            Ok(findings) => found.extend(
                findings
                    .into_iter()
                    .filter(|f| f.check == history_scan::Check::Naming)
                    .map(|f| f.to_string()),
            ),
            Err(error) => return line(id, Status::Fail, error),
        }
        over = format!("the tree and the commits since {since}");
    }
    if found.is_empty() {
        line(id, Status::Pass, format!("no listed name in {over}"))
    } else {
        let count = found.len();
        with_details(
            line(
                id,
                Status::Fail,
                format!("{count} listed names in {over}, at these places (never the name)"),
            ),
            found,
        )
    }
}

/// RC-10: the secret check over the tree, and over the commits since the previous release.
fn secrets(id: &'static str, options: &Options, checkout: &Checkout) -> Line {
    let tree = match tree_text(checkout) {
        Ok(tree) => tree,
        Err(error) => return line(id, Status::Fail, error),
    };
    let mut found: Vec<String> = crate::secrets::scan(&tree.text)
        .into_iter()
        .filter_map(|secret| {
            let (path, line) = tree.at(secret.line)?;
            Some(format!(
                "{path}:{line} {} (fingerprint {})",
                secret.kind, secret.fingerprint
            ))
        })
        .collect();
    let mut over = "the tree".to_owned();
    if let Some(since) = &options.since {
        match history_scan::scan(
            checkout,
            &Commits::Since(since.clone()),
            &Scan {
                naming: None,
                internal: None,
            },
        ) {
            Ok(findings) => found.extend(
                findings
                    .into_iter()
                    .filter(|f| f.check == history_scan::Check::Secret)
                    .map(|f| f.to_string()),
            ),
            Err(error) => return line(id, Status::Fail, error),
        }
        over = format!("the tree and the commits since {since}");
    }
    if found.is_empty() {
        let mut sentence = format!("no secret in {over}");
        if options.since.is_none() {
            sentence.push_str(" (--since <previous release> adds its commits)");
        }
        line(id, Status::Pass, sentence)
    } else {
        let count = found.len();
        with_details(
            line(
                id,
                Status::Fail,
                format!("{count} secrets in {over}: revoke each at its source, then remove it"),
            ),
            found,
        )
    }
}

/// RC-P3: the internal-reference check over the tree.
fn internal(id: &'static str, lists: &Lists<'_>, checkout: &Checkout) -> Line {
    let Some(list) = lists.internal else {
        return line(
            id,
            Status::NotRun,
            "needs a word list of your own: --naming-checker <path> \
             --internal-list <path>",
        );
    };
    match tree_hits(list, checkout) {
        Ok(found) if found.is_empty() => {
            line(id, Status::Pass, "no internal reference in the tree")
        }
        Ok(found) => {
            let count = found.len();
            with_details(
                line(
                    id,
                    Status::Fail,
                    format!("{count} internal references in the tree, at these places"),
                ),
                found,
            )
        }
        Err(error) => line(id, Status::Fail, error),
    }
}

/// RC-P9: the mechanical half — no development key is trusted on `beta` or `stable` — and the
/// maintainers' — the release and knowledge-base keys exist.
fn keys(id: &'static str, checkout: &Checkout) -> Line {
    use fire_update::keys::KeyRole;
    let mut wrong = Vec::new();
    if KeyRole::Dev.trusted_on(Channel::Beta) || KeyRole::Dev.trusted_on(Channel::Stable) {
        wrong.push("fire-update trusts a development key on beta or stable".to_owned());
    }
    for channel in ["beta", "stable"] {
        let dir = checkout.path(&format!("crates/fire-kb/keys/{channel}"));
        for entry in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with("dev-") {
                wrong.push(format!(
                    "crates/fire-kb/keys/{channel}/{name} is a development key"
                ));
            }
        }
    }
    if !wrong.is_empty() {
        return with_details(
            line(
                id,
                Status::Fail,
                "a development key is trusted on beta or stable",
            ),
            wrong,
        );
    }
    let release_keys = std::fs::read_dir(checkout.path("crates/fire-update/keys"))
        .into_iter()
        .flatten()
        .flatten()
        .any(|entry| entry.file_name().to_string_lossy().starts_with("release-"));
    line(
        id,
        Status::Manual,
        if release_keys {
            "no development key is trusted on beta or stable; maintainers: the keys are held as \
             decided"
        } else {
            "no development key is trusted on beta or stable; maintainers: the release and \
             knowledge-base signing keys do not exist yet"
        },
    )
}

/// The lines as printed, then a summary.
pub(crate) fn render(options: &Options, lines: &[Line]) -> String {
    let mut out = String::new();
    for item in lines {
        let _ = writeln!(
            out,
            "{:<7} {:<8} {}",
            item.id,
            item.status.word(),
            item.sentence
        );
        for detail in &item.details {
            let _ = writeln!(out, "{:16} {detail}", "");
        }
    }
    let count = |status: Status| lines.iter().filter(|l| l.status == status).count();
    let only = options
        .only
        .as_ref()
        .map_or_else(String::new, |only| format!(", only {}", only.join(", ")));
    let _ = write!(
        out,
        "release-check ({}{}{only}): {} pass, {} fail, {} manual, {} not-run, {} skipped",
        options.channel.as_str(),
        if options.repository {
            ", with the repository"
        } else {
            ""
        },
        count(Status::Pass),
        count(Status::Fail),
        count(Status::Manual),
        count(Status::NotRun),
        count(Status::Skipped),
    );
    out
}

const USAGE: &str = "usage: cargo xtask release-check [--channel <edge|beta|stable>] \
                     [--since <tag or commit>] [--repository] [--naming-checker <path>] \
                     [--naming-denylist <path>] [--internal-list <path>] [--release <dir>] \
                     [--kb-release <dir>] [--fire <path>] [--only <id>[,<id>...]]";

/// The items an item sums up: named with `--only`, it needs them named too, or it would judge
/// them by their absence.
const SUMS_UP: &[(&str, &[&str])] = &[("RC-P5", &["RC-7", "RC-8"])];

/// `--only`'s value: ids of the page separated by commas, each known and kept once.
fn parse_only(value: &str) -> Result<Vec<&'static str>, String> {
    let mut named = Vec::new();
    for asked in value.split(',').map(str::trim) {
        let Some((id, _)) = ITEMS.iter().find(|(id, _)| *id == asked) else {
            return Err(format!(
                "--only: `{asked}` is not an item of the checklist\n{USAGE}"
            ));
        };
        if !named.contains(id) {
            named.push(*id);
        }
    }
    for (sum, parts) in SUMS_UP {
        if !named.contains(sum) {
            continue;
        }
        if let Some(missing) = parts.iter().find(|part| !named.contains(part)) {
            return Err(format!(
                "--only: {sum} sums up {}, so name {missing} too\n{USAGE}",
                parts.join(" and ")
            ));
        }
    }
    Ok(named)
}

/// The options of a command line.
pub(crate) fn parse(args: &[String], root: PathBuf) -> Result<Options, String> {
    let mut options = Options {
        root,
        channel: Channel::Edge,
        since: None,
        repository: false,
        naming_checker: None,
        naming_denylist: None,
        internal_list: None,
        release: None,
        kb_release: None,
        fire: None,
        only: None,
    };
    for (flag, value) in crate::flags(args, &["--repository"])? {
        let Some(value) = value else {
            options.repository = true;
            continue;
        };
        match flag {
            "--channel" => options.channel = crate::parse_channel(value)?,
            "--since" => options.since = Some(value.to_owned()),
            "--naming-checker" => options.naming_checker = Some(PathBuf::from(value)),
            "--naming-denylist" => options.naming_denylist = Some(PathBuf::from(value)),
            "--internal-list" => options.internal_list = Some(PathBuf::from(value)),
            "--release" => options.release = Some(PathBuf::from(value)),
            "--kb-release" => options.kb_release = Some(PathBuf::from(value)),
            "--fire" => options.fire = Some(PathBuf::from(value)),
            "--only" => options.only = Some(parse_only(value)?),
            other => return Err(format!("unknown flag {other}\n{USAGE}")),
        }
    }
    Ok(options)
}

/// `cargo xtask release-check …`: the report, `Err` when a mechanical item failed.
pub(crate) fn command(args: &[String]) -> Result<String, String> {
    let options = parse(args, crate::checkout::workspace())?;
    let naming = crate::lists::checker(
        options.naming_checker.as_deref(),
        options.naming_denylist.as_deref(),
    );
    let internal = crate::lists::checker(
        options.naming_checker.as_deref(),
        options.internal_list.as_deref(),
    );
    let lists = Lists {
        naming: naming.as_ref().map(|c| c as &dyn ListCheck),
        internal: internal.as_ref().map(|c| c as &dyn ListCheck),
    };
    let lines = run(&options, &lists);
    let report = render(&options, &lines);
    let failed = lines.iter().filter(|l| l.status == Status::Fail).count();
    if failed > 0 {
        Err(format!(
            "release-check: {failed} items failed
{report}"
        ))
    } else {
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::checkout::fixture;
    use crate::headers::SPDX;
    use crate::lists::tests::Words;

    fn options(root: &Path) -> Options {
        parse(&[], root.to_path_buf()).unwrap()
    }

    fn status<'a>(lines: &'a [Line], id: &str) -> &'a Line {
        lines.iter().find(|l| l.id == id).unwrap()
    }

    #[test]
    fn the_releasing_page_and_the_command_know_the_same_ids() {
        // A-F20-9.
        let page = std::fs::read_to_string(crate::checkout::workspace().join("docs/releasing.md"))
            .unwrap();
        let on_page: Vec<&str> = page
            .lines()
            .filter_map(|line| line.strip_prefix("| "))
            .filter_map(|rest| rest.split(" |").next())
            .filter(|id| id.starts_with("RC-"))
            .collect();
        // The page lists every release's items and no other; the repository's are the command's own.
        let known: Vec<&str> = ITEMS
            .iter()
            .filter(|(_, tier)| *tier == Tier::Every)
            .map(|(id, _)| *id)
            .collect();
        assert_eq!(on_page, known);
    }

    /// A checkout with a header missing, a stale notices file and a broken link (A-F20-10).
    fn broken_fixture() -> tempfile::TempDir {
        let dir = fixture::repository();
        fixture::commit(
            dir.path(),
            &[
                (
                    "Cargo.toml",
                    "[package]\nname = \"fixture-cli\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\
                     publish = false\n\n[workspace]\n",
                ),
                (
                    "Cargo.lock",
                    "version = 4\n\n[[package]]\nname = \"fixture-cli\"\nversion = \"0.1.0\"\n",
                ),
                ("src/main.rs", "fn main() {}\n"),
                ("src/lib.rs", &format!("// {SPDX}\n//! A crate.\n")),
                ("LICENSE", "Apache License\n"),
                (crate::notices::FILE, "stale\n"),
                (
                    "docs/index.md",
                    "---\nslug: /\n---\n\nSee [this](/nowhere).\n",
                ),
                (
                    "crates/fire-server/openapi/fire-v1.json",
                    "{\"paths\": {}, \"components\": {\"schemas\": {}}}",
                ),
                ("docs/reason-codes.md", "# Codes\n"),
                ("docs/local-api.md", "# API\n"),
                ("docs/model-endpoint.md", "# Endpoint\n"),
            ],
            "a broken checkout",
        );
        dir
    }

    #[test]
    fn a_missing_header_a_stale_notices_file_and_a_broken_link_fail_their_items() {
        // A-F20-10: each fails with its sentence, the command exits non-zero, and every item
        // has one line.
        let dir = broken_fixture();
        let options = options(dir.path());
        let lines = run(
            &options,
            &Lists {
                naming: None,
                internal: None,
            },
        );
        assert_eq!(lines.len(), ITEMS.len());
        let rc8 = status(&lines, "RC-8");
        assert_eq!(rc8.status, Status::Fail);
        assert!(
            rc8.sentence
                .contains("1 source files have no licence header")
        );
        assert_eq!(rc8.details, ["src/main.rs"]);
        let rc7 = status(&lines, "RC-7");
        assert_eq!(rc7.status, Status::Fail, "{}", rc7.sentence);
        assert!(
            rc7.sentence.contains("run `cargo xtask notices`"),
            "{}",
            rc7.sentence
        );
        let rc6 = status(&lines, "RC-6");
        assert_eq!(rc6.status, Status::Fail);
        assert!(rc6.sentence.contains("1 broken links"), "{}", rc6.sentence);
        assert_eq!(rc6.details, ["docs/index.md:5: /nowhere"]);
        // What waits for an input says which, and the repository's items are skipped.
        assert_eq!(status(&lines, "RC-9").status, Status::NotRun);
        assert_eq!(status(&lines, "RC-3").status, Status::NotRun);
        assert_eq!(status(&lines, "RC-P1").status, Status::Skipped);
        // Pieces not built are named.
        let rc12 = status(&lines, "RC-12");
        assert_eq!(rc12.status, Status::Fail);
        assert!(rc12.sentence.contains("tests/controller/Cargo.toml"));
        let report = render(&options, &lines);
        assert!(report.ends_with("skipped"), "{report}");
        assert!(report.lines().any(|l| l.starts_with("RC-8    fail     ")));
    }

    #[test]
    fn only_runs_and_judges_the_items_it_names() {
        // A-F20-25: `--only RC-6` is one line, RC-6's, and nothing else is run or counted.
        let dir = broken_fixture();
        let none = Lists {
            naming: None,
            internal: None,
        };
        let only = |root: &Path| {
            parse(
                &["--only".to_owned(), "RC-6".to_owned()],
                root.to_path_buf(),
            )
            .unwrap()
        };
        let asked = only(dir.path());
        let lines = run(&asked, &none);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].id, "RC-6");
        assert_eq!(lines[0].status, Status::Fail);
        assert_eq!(lines[0].details, ["docs/index.md:5: /nowhere"]);
        let report = render(&asked, &lines);
        assert!(
            report.ends_with(
                "release-check (edge, only RC-6): 0 pass, 1 fail, 0 manual, 0 not-run, 0 skipped"
            ),
            "{report}"
        );
        // With the link mended the one item no longer fails, though the header and the notices
        // of this checkout still would: they are not asked about.
        fixture::commit(
            dir.path(),
            &[(
                "docs/index.md",
                "---\nslug: /\n---\n\nSee [this](/reason-codes).\n",
            )],
            "the link mended",
        );
        let lines = run(&only(dir.path()), &none);
        assert_eq!(lines.len(), 1);
        assert_eq!(lines[0].status, Status::NotRun, "{}", lines[0].sentence);
        let all = run(&options(dir.path()), &none);
        assert_eq!(status(&all, "RC-8").status, Status::Fail);
    }

    #[test]
    fn only_refuses_an_id_it_does_not_know_and_a_sum_without_its_parts() {
        // A-F20-25.
        let parsed = |value: &str| {
            parse(&["--only".to_owned(), value.to_owned()], PathBuf::from("."))
                .map(|options| options.only.unwrap_or_default())
        };
        let unknown = parsed("RC-99").unwrap_err();
        assert!(unknown.contains("`RC-99` is not an item"), "{unknown}");
        assert!(unknown.contains("usage:"), "{unknown}");
        // Named twice, an item is kept once; `run` walks the page, so the order asked is not
        // the order run.
        assert_eq!(parsed("RC-8, RC-6,RC-8").unwrap(), ["RC-8", "RC-6"]);
        // An item of the repository's may be named without `--repository`.
        assert_eq!(parsed("RC-P3").unwrap(), ["RC-P3"]);
        let sum = parsed("RC-P5").unwrap_err();
        assert!(sum.contains("RC-P5 sums up RC-7 and RC-8"), "{sum}");
        assert_eq!(
            parsed("RC-7,RC-8,RC-P5").unwrap(),
            ["RC-7", "RC-8", "RC-P5"]
        );
    }

    #[test]
    fn it_changes_no_file_and_reaches_no_network() {
        // A-F20-10's other half: every file of the checkout is the same after a run, the
        // repository's items included. (The network half is read from the sources, below: cargo runs
        // `--offline`, git only reads, and no part of xtask has a socket.)
        let dir = broken_fixture();
        let snapshot = |root: &Path| {
            let mut files = Vec::new();
            let mut stack = vec![root.to_path_buf()];
            while let Some(dir) = stack.pop() {
                for entry in std::fs::read_dir(&dir).unwrap().flatten() {
                    let path = entry.path();
                    if path.is_dir() {
                        stack.push(path);
                    } else {
                        let bytes = std::fs::read(&path).unwrap();
                        let modified = entry.metadata().unwrap().modified().unwrap();
                        files.push((path, bytes, modified));
                    }
                }
            }
            files.sort();
            files
        };
        let before = snapshot(dir.path());
        let words = Words(vec!["zorblax"]);
        let lines = run(
            &Options {
                repository: true,
                ..options(dir.path())
            },
            &Lists {
                naming: Some(&words),
                internal: Some(&words),
            },
        );
        assert_eq!(snapshot(dir.path()), before);
        assert_eq!(status(&lines, "RC-9").status, Status::Pass);
        assert_eq!(status(&lines, "RC-P3").status, Status::Pass);
        assert_eq!(status(&lines, "RC-P5").status, Status::Fail);
    }

    #[test]
    fn the_command_reads_no_network_api_and_publishes_nothing() {
        // A-F20-20 and the no-network half of A-F20-10, read from the sources: no part of
        // `xtask` speaks to the network, calls the code host's repository-settings or release
        // endpoints, or runs a program that would.
        let dir = crate::checkout::workspace().join("crates/xtask/src");
        for entry in std::fs::read_dir(&dir).unwrap().flatten() {
            let whole = std::fs::read_to_string(entry.path()).unwrap();
            // What runs, not the tests: a test may name a command to prove it is refused.
            let text = whole.split("#[cfg(test)]").next().unwrap_or_default();
            let name = entry.file_name();
            for forbidden in [
                ["Tcp", "Stream"].concat(),
                ["Udp", "Socket"].concat(),
                ["req", "west"].concat(),
                ["ure", "q::"].concat(),
                ["api.", "github", ".com"].concat(),
                ["\"g", "h\""].concat(),
                ["/rel", "eases"].concat(),
                ["\"pu", "sh\""].concat(),
                ["\"pub", "lish\""].concat(),
                ["visi", "bility"].concat(),
            ] {
                assert!(
                    !text.contains(&forbidden),
                    "{} uses {forbidden}",
                    name.to_string_lossy()
                );
            }
            // Every cargo metadata runs offline.
            if text.contains("\"metadata\",") {
                assert!(text.contains("\"--offline\""), "{}", name.to_string_lossy());
            }
        }
    }

    #[test]
    fn beta_and_stable_name_what_the_maintainers_owe() {
        let dir = broken_fixture();
        let lines = run(
            &Options {
                channel: Channel::Stable,
                ..options(dir.path())
            },
            &Lists {
                naming: None,
                internal: None,
            },
        );
        for id in ["RC-3", "RC-4"] {
            let item = status(&lines, id);
            assert_eq!(item.status, Status::Fail, "{id}");
            assert!(
                item.sentence.starts_with("maintainers: "),
                "{id}: {}",
                item.sentence
            );
        }
    }

    /// RC-4 asks Apple's signature and notarisation of `stable` only (D-F17-85), so on `beta` the
    /// command must not say that the release waits for them.
    #[test]
    fn rc4_asks_notarised_macos_programs_of_stable_and_not_of_beta() {
        let dir = broken_fixture();
        let sentence = |channel| {
            let lines = run(
                &Options {
                    channel,
                    ..options(dir.path())
                },
                &Lists {
                    naming: None,
                    internal: None,
                },
            );
            status(&lines, "RC-4").sentence.clone()
        };
        let stable = sentence(Channel::Stable);
        assert!(
            stable.contains("must be signed and notarised on stable"),
            "{stable}"
        );
        let beta = sentence(Channel::Beta);
        assert!(beta.contains("may be unsigned on beta"), "{beta}");
        assert!(!beta.contains("notarised"), "{beta}");
        assert!(sentence(Channel::Edge).contains("edge carries no publisher signature"));
    }

    /// The pipeline holds each release to RC-3 before it publishes it (D-F17-19): a `beta` or
    /// `stable` one that was not signed stops there, while an unsigned `edge` one passes.
    #[test]
    fn an_unsigned_release_passes_rc3_on_edge_and_fails_it_on_beta_and_stable() {
        for (channel, expected) in [
            (Channel::Edge, Status::Pass),
            (Channel::Beta, Status::Fail),
            (Channel::Stable, Status::Fail),
        ] {
            let dist = tempfile::tempdir().unwrap();
            let release = serde_json::json!({
                "schema_version": 1, "product": "ever-fire", "version": "0.1.0",
                "channel": channel.as_str(), "sequence": 12, "commit": "0".repeat(40),
                "built_at": "2026-11-13T10:00:00.000Z", "signed": false,
                "minimum_os": { "windows": "10.0.19045", "macos": "14.0", "linux_glibc": "2.35" },
                "artifacts": [], "signatures": []
            });
            let release_path = dist.path().join("release.json");
            std::fs::write(&release_path, serde_json::to_vec_pretty(&release).unwrap()).unwrap();
            let bundles = crate::bundles::build(&release_path, &[]).unwrap();
            std::fs::write(
                dist.path().join("bundles.json"),
                serde_json::to_vec_pretty(&bundles).unwrap(),
            )
            .unwrap();
            let item = release_documents(
                "RC-3",
                &Options {
                    channel,
                    release: Some(dist.path().to_owned()),
                    ..options(dist.path())
                },
            );
            assert_eq!(item.status, expected, "{channel:?}: {}", item.sentence);
            if expected == Status::Fail {
                assert!(item.sentence.contains("not signed"), "{}", item.sentence);
            }
        }
    }

    #[test]
    fn a_planted_name_and_a_planted_secret_fail_rc9_and_rc10_without_being_printed() {
        let dir = fixture::repository();
        let token = crate::secrets::tests::fire_token();
        fixture::commit(
            dir.path(),
            &[
                ("a.md", "fine\nas zorblax does\n"),
                ("b.rs", &format!("const T: &str = \"{token}\";\n")),
            ],
            "planted",
        );
        let words = Words(vec!["zorblax"]);
        let options = options(dir.path());
        let lines = run(
            &options,
            &Lists {
                naming: Some(&words),
                internal: None,
            },
        );
        let rc9 = status(&lines, "RC-9");
        assert_eq!(rc9.status, Status::Fail);
        assert_eq!(rc9.details, ["a.md:2"]);
        let rc10 = status(&lines, "RC-10");
        assert_eq!(rc10.status, Status::Fail);
        assert!(rc10.details[0].starts_with("b.rs:1 fire token (fingerprint "));
        let report = render(&options, &lines);
        assert!(!report.contains("zorblax") && !report.contains(&token));
    }

    #[test]
    fn rc3_holds_a_desktop_bundle_in_the_bundles_folder_to_the_document_that_lists_it() {
        use fire_types::{ArtifactKind, Timestamp};
        // A release folder as the pipeline's release job leaves it: the programs beside the
        // documents, the desktop bundle under `bundles/`.
        let dist = tempfile::tempdir().unwrap();
        let target = "x86_64-pc-windows-gnullvm";
        for kind in [
            ArtifactKind::Cli,
            ArtifactKind::Helper,
            ArtifactKind::Desktop,
        ] {
            let name = crate::manifest::artifact_name(kind, target, "windows");
            std::fs::write(dist.path().join(&name), format!("the bytes of {name}")).unwrap();
        }
        let release = crate::manifest::build(
            dist.path(),
            &crate::manifest::Options {
                version: "0.7.0-edge.12".to_owned(),
                channel: Channel::Edge,
                sequence: 12,
                commit: "0".repeat(40),
                built_at: Timestamp::now(),
                require_all: false,
                require_desktop: false,
                layout_version: None,
            },
        )
        .unwrap();
        let release_path = dist.path().join("release.json");
        std::fs::write(&release_path, serde_json::to_vec_pretty(&release).unwrap()).unwrap();
        let bundles_dir = dist.path().join("bundles");
        std::fs::create_dir_all(&bundles_dir).unwrap();
        let installer = bundles_dir.join("Ever-Fire-0.7.0-edge.12-x86_64-setup.exe");
        std::fs::write(&installer, b"the installer").unwrap();
        let document = crate::bundles::build(&release_path, &[&bundles_dir]).unwrap();
        assert_eq!(document.bundles.len(), 1);
        std::fs::write(
            dist.path().join("bundles.json"),
            serde_json::to_vec_pretty(&document).unwrap(),
        )
        .unwrap();

        // Three programs and the bundle: four files, each the one listed.
        let sentence = verify_release(dist.path(), Channel::Edge).unwrap();
        assert!(sentence.contains("4 files match"), "{sentence}");
        // The bundle changed after it was listed: named, and the item fails.
        std::fs::write(&installer, b"another installer").unwrap();
        let sentence = verify_release(dist.path(), Channel::Edge).unwrap_err();
        assert!(
            sentence.contains("Ever-Fire-0.7.0-edge.12-x86_64-setup.exe is not the file"),
            "{sentence}"
        );
    }
}

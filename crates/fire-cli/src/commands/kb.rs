// SPDX-License-Identifier: Apache-2.0
//! `fire kb sync | status | class | search | show | verify` (spec F03, A-F03-23 … A-F03-26).
//!
//! Every read works without the single-writer lock and changes nothing; only `sync` writes, and
//! it takes the lock. Every command has a `--json` form, and a refusal carries the knowledge
//! base's own reason code so a script can branch on it.

use std::fmt::Write as _;
use std::path::Path;

use fire_kb::store::KbStore;
use fire_kb::{
    DirSource, Kb, KbPosture, ReleaseAssetSource, RetrieveRequest, SyncOptions, TrustedKeys,
};
use fire_probe::ProbeOptions;
use fire_state::{FileSecretStore, Os, ProcessEnv, Resolved, SecretName, SecretStore, StateDir};
use fire_types::{Channel, InstallScope, MachineProfile, ProbeDepth};
use serde::Serialize;

use crate::build_info;
use crate::cli::{ChannelArg, GlobalArgs};
use crate::exit::CliError;
use crate::output::Report;

/// Where the knowledge base's release assets live.
const RELEASE_ASSETS: &str = "https://github.com/ever-co/fire-kb/releases/download";

/// The secret a fetch of the knowledge base's release assets carries, when the release host asks for one.
///
/// It lives in the state root's secret store, which is owner-only, so it is never a command-line
/// argument and never an environment variable a child process would inherit (AGENTS.md rule 10).
/// Without it the fetch is made without a token. A host that asks for one refuses it, and Fire says
/// so as a plain refusal from the server rather than as a missing feature.
const KB_TOKEN: &str = "kb.token";

/// The transport the release-asset source runs on.
///
/// Built from a feature so that a target which cannot link the TLS stack still builds and gives
/// `TRANSPORT_UNAVAILABLE` (spec F03, D-F03-14). No target needs that today: all six link it.
#[cfg(feature = "net")]
fn transport() -> fire_kb::NetTransport {
    fire_kb::NetTransport::for_fire()
}

#[cfg(not(feature = "net"))]
fn transport() -> fire_kb::NoTransport {
    fire_kb::NoTransport
}

/// The token for the knowledge base's repository, when this machine has one.
///
/// A missing store, an unreadable one or a missing entry all mean the same thing — there is no
/// token — and none of them should stop a sync of a public release, so they are not errors here.
fn kb_token(root: &Path) -> Option<String> {
    let name = SecretName::new(KB_TOKEN).ok()?;
    FileSecretStore::open(&StateDir::new(root))
        .ok()?
        .get(&name)
        .ok()?
        .map(|value| value.expose().to_owned())
}

/// What `fire kb sync --json` prints.
#[derive(Debug, Serialize)]
struct SyncReport {
    synced: bool,
    changed: bool,
    channel: &'static str,
    major: u32,
    release: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    previous: Option<u64>,
    trust: &'static str,
    roles: Vec<String>,
    created: String,
    expires: String,
    posture: KbPosture,
    source: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pruned: Vec<u64>,
    /// The release's model candidates, when they were asked for with `--candidates`.
    #[serde(skip_serializing_if = "Option::is_none")]
    candidates: Option<CandidatesFetched>,
}

/// What `--candidates` did.
#[derive(Debug, Serialize)]
struct CandidatesFetched {
    /// How many archives the tier is.
    archives: usize,
    /// How many of them were fetched now: the others were here already.
    fetched: usize,
    /// How many bytes arrived.
    bytes: u64,
    /// How many candidates, and how many builds, the tier holds.
    count: u64,
    builds: u64,
}

use fire_server::documents::class::{HardwareClass as ClassReport, ProfileSource};

/// What `fire kb search --json` prints.
#[derive(Debug, Serialize)]
struct SearchReport {
    query: String,
    release: u64,
    tokens: u64,
    budget: u64,
    snippets: Vec<fire_kb::Snippet>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    left_out: Vec<String>,
}

/// What `fire kb show --json` prints.
#[derive(Debug, Serialize)]
struct ShowReport {
    id: String,
    #[serde(rename = "type")]
    article_type: String,
    path: String,
    meta: fire_types::kb::ArticleMeta,
    brief_tokens: u64,
    sections: Vec<fire_types::kb::Section>,
}

/// What `fire kb verify --json` prints.
#[derive(Debug, Serialize)]
struct VerifyReport {
    verified: bool,
    release: u64,
    channel: &'static str,
    roles: Vec<String>,
    trust: &'static str,
    manifest_sha256: String,
    files: usize,
}

/// A release accepted is one event of local telemetry (spec F18, D-F18-5).
fn note_release(root: &Path, lock: &fire_state::StateLock, outcome: &fire_kb::SyncOutcome) {
    if outcome.changed
        && let serde_json::Value::Object(data) = serde_json::json!({
            "channel": outcome.current.channel,
            "release": outcome.current.release,
            "trust": outcome.trust,
        })
    {
        let _ = fire_telemetry::events::note(
            &fire_state::StateDir::new(root),
            lock,
            fire_types::telemetry::TelemetryEventKind::Kb,
            data,
        );
    }
}

/// The model candidates of the release in use, fetched and checked against its signed manifest,
/// and nothing else (spec F03, D-F03-57; F12, D-F12-145): what `POST /fire/v1/kb/candidates`
/// runs. No release is synced, so a plan waiting in review keeps the release it was made with,
/// and the tier fetched is the one whose size the page showed. A release with no tier is a
/// failure, `CANDIDATES_NONE`. The archive comes from `kb_source` when the server was given
/// one, else from where releases are published; it is checked against the manifest the release
/// in use was accepted with, so no key is read here.
pub(crate) fn fetch_candidates(
    global: &GlobalArgs,
    kb_source: Option<&Path>,
) -> Result<fire_kb::candidates::Fetched, CliError> {
    let resolved = resolve(global)?;
    fire_state::layout::check_writable(&resolved.root)?;
    let lock = crate::writer::acquire(&resolved.root, "kb candidates", build_info::VERSION)?;
    let kb = Kb::open(&resolved.root)?;
    let fetched = match kb_source {
        Some(dir) => kb.fetch_candidates(&lock, &DirSource::open(dir)?)?,
        None => kb.fetch_candidates(
            &lock,
            &ReleaseAssetSource::new(transport(), RELEASE_ASSETS)
                .with_token(kb_token(&resolved.root)),
        )?,
    };
    drop(lock);
    Ok(fetched)
}

/// `fire kb sync`: fetch, verify and install the newest release on a channel.
pub(crate) fn sync(
    global: &GlobalArgs,
    channel: Option<ChannelArg>,
    (kb_source, kb_keys): (Option<&Path>, Option<&Path>),
    candidates: Option<fire_kb::candidates::Kinds>,
) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    fire_state::layout::check_writable(&resolved.root)?;

    let channel = channel.map_or_else(build_info::channel, Channel::from);
    if kb_keys.is_some() && kb_source.is_none() {
        return Err(CliError::usage(
            "--kb-keys is only accepted with --kb-source: it replaces the keys compiled into \
             Fire for one local bundle, and the release it accepts is marked as development \
             trust (spec F03, D-F03-13)",
        ));
    }
    let keys = match kb_keys {
        Some(dir) => TrustedKeys::from_dir(dir)?,
        None => TrustedKeys::compiled_in(channel),
    };

    let lock = crate::writer::acquire(&resolved.root, "kb sync", build_info::VERSION)?;
    let mut kb = Kb::open(&resolved.root)?;
    let options = SyncOptions::new(channel, now(), &keys);

    // The release's model candidates come from the source the release came from, and only
    // when they were asked for (spec F03, D-F03-57).
    let fetch_tier = |kb: &Kb, source: &dyn fire_kb::source::BundleSource| {
        candidates
            .map(|kinds| kb.fetch_candidates_of(&lock, source, kinds))
            .transpose()
    };
    // The tier is fetched after the release is accepted, and what it comes to is settled after the
    // release's own telemetry is written: a release that has no tier is synced all the same, and
    // says so.
    let (outcome, fetched) = if let Some(dir) = kb_source {
        let source = DirSource::open(dir)?;
        let outcome = kb.sync(&lock, &source, &options)?;
        (outcome, fetch_tier(&kb, &source))
    } else {
        let source = ReleaseAssetSource::new(transport(), RELEASE_ASSETS)
            .with_token(kb_token(&resolved.root));
        let outcome = kb.sync(&lock, &source, &options)?;
        (outcome, fetch_tier(&kb, &source))
    };
    let fetched = match fetched {
        Ok(fetched) => fetched,
        // Asked for and absent: nothing to fetch, which the report shows by saying nothing.
        Err(error) if error.reason_code() == Some(fire_kb::candidates::NONE) => None,
        Err(error) => {
            note_release(&resolved.root, &lock, &outcome);
            return Err(error.into());
        }
    };
    let tier = match (&fetched, kb.candidates()) {
        (Some(fetched), Ok(tier)) => Some(CandidatesFetched {
            archives: fetched.archives,
            fetched: fetched.asked,
            bytes: fetched.bytes,
            count: tier.block().count,
            builds: tier.block().builds,
        }),
        _ => None,
    };
    note_release(&resolved.root, &lock, &outcome);
    drop(lock);

    let report = SyncReport {
        synced: true,
        changed: outcome.changed,
        channel: outcome.current.channel.as_str(),
        major: outcome.current.major,
        release: outcome.current.release,
        previous: outcome.previous,
        trust: outcome.trust.as_str(),
        roles: outcome
            .roles
            .iter()
            .map(|role| role.as_str().to_owned())
            .collect(),
        created: outcome.current.created.to_string(),
        expires: outcome.current.expires.to_string(),
        posture: kb.posture(now()),
        source: outcome.source,
        pruned: outcome.pruned,
        candidates: tier,
    };
    let text = sync_text(&report);
    Ok(Report::new(&report, text))
}

fn sync_text(report: &SyncReport) -> String {
    let mut text = String::new();
    let headline = if report.changed {
        format!(
            "verified and unpacked knowledge base {} release {}",
            report.channel, report.release
        )
    } else {
        format!(
            "knowledge base {} release {} was already in use; nothing changed",
            report.channel, report.release
        )
    };
    let _ = writeln!(text, "{headline}");
    let _ = writeln!(text, "source:       {}", report.source);
    let _ = writeln!(
        text,
        "signed by:    {} ({} keys)",
        report.roles.join(" + "),
        report.trust
    );
    let _ = writeln!(text, "compiled:     {}", report.created);
    let _ = writeln!(text, "expires:      {}", report.expires);
    if let Some(previous) = report.previous {
        let _ = writeln!(text, "previous:     release {previous}");
    }
    if !report.pruned.is_empty() {
        let list: Vec<String> = report.pruned.iter().map(u64::to_string).collect();
        let _ = writeln!(text, "removed:      release {}", list.join(", "));
    }
    if let Some(tier) = &report.candidates {
        let _ = writeln!(
            text,
            "candidates:   {} models nobody here has run, {} builds; {}",
            tier.count,
            tier.builds,
            if tier.fetched == 0 {
                "already on this machine".to_owned()
            } else {
                format!("fetched and checked, {} bytes", tier.bytes)
            }
        );
    }
    let _ = write!(text, "posture:      {}", report.posture.as_str());
    text
}

/// `fire kb status`: where the knowledge base stands. Reads, never writes.
pub(crate) fn status(global: &GlobalArgs) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let kb = Kb::open(&resolved.root)?;
    let status = kb.status(now());
    if status.posture == KbPosture::None {
        return Err(CliError::from(fire_kb::KbError::NotSynced));
    }
    let text = status_text(&status);
    Ok(Report::new(&status, text))
}

/// The line `fire kb status` gives the release's model candidates (spec F15, D-F15-61).
fn candidates_line(tier: &fire_kb::TierStatus) -> String {
    let mut line = match (tier.count, tier.builds, &tier.read) {
        (Some(count), Some(builds), Some(read)) => format!(
            "candidates:     {count} models nobody here has run, {builds} builds, read from the \
             hub on {read}; {}",
            if tier.on_disk {
                "on this machine".to_owned()
            } else {
                format!(
                    "not fetched ({} bytes: `fire kb sync --candidates`)",
                    tier.bytes.unwrap_or_default()
                )
            }
        ),
        _ => format!(
            "candidates:     none this Fire can use ({})",
            tier.problem.as_deref().unwrap_or("CANDIDATES_UNREADABLE")
        ),
    };
    // The candidates that are folders, apart: fetched only when asked (D-F03-62).
    if let (Some(bytes), Some(here)) = (tier.folder_bytes, tier.folders_on_disk) {
        if here {
            line.push_str("; the candidates that are folders on this machine too");
        } else {
            let _ = write!(
                line,
                "; the candidates that are folders not fetched ({bytes} bytes: `fire kb sync \
                 --candidates folders`)"
            );
        }
    }
    if tier.taken > 0 {
        let _ = write!(line, "; {} named here", tier.taken);
        if tier.stale > 0 {
            let _ = write!(line, ", {} of an older release", tier.stale);
        }
    }
    line
}

fn status_text(status: &fire_kb::Status) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "knowledge base: {} release {} (schema major {})",
        status.channel.map_or("—", Channel::as_str),
        status.release.unwrap_or_default(),
        status.major.unwrap_or_default()
    );
    let _ = writeln!(
        text,
        "posture:        {} ({})",
        status.posture.as_str(),
        if status.allows_system_steps {
            "system-level steps allowed"
        } else {
            "new system-level steps are held back until it syncs"
        }
    );
    let _ = writeln!(
        text,
        "signed by:      {} ({} keys)",
        status.roles.join(" + "),
        status.trust.as_deref().unwrap_or("—")
    );
    // A test build is read as any release; it is named, so that one in use by mistake is seen
    // (spec F03, D-F03-61; F15, D-F15-63).
    if status.test_build {
        let _ = writeln!(
            text,
            "test build:     yes — the knowledge base's test models laid over its catalogue \
             (`kb compile --test`), for testing Fire and never for a machine in use"
        );
    }
    let _ = writeln!(
        text,
        "compiled:       {} from {}@{}",
        status.created.as_deref().unwrap_or("—"),
        status.source_repo.as_deref().unwrap_or("—"),
        status
            .source_commit
            .as_deref()
            .map_or("—", |commit| &commit[..commit.len().min(12)])
    );
    let _ = writeln!(
        text,
        "expires:        {}",
        status.expires.as_deref().unwrap_or("—")
    );
    let _ = writeln!(text, "trusted keys:   {}", status.trusted_keys.join(", "));
    if !status.keys_next.is_empty() {
        let _ = writeln!(
            text,
            "next keys:      {} (announced; a Fire release has to carry them)",
            status.keys_next.join(", ")
        );
    }
    let counts: Vec<String> = status
        .counts
        .iter()
        .filter(|(_, count)| **count > 0)
        .map(|(name, count)| format!("{count} {name}"))
        .collect();
    let _ = write!(text, "holds:          {}", counts.join(", "));
    // The line of the tier, under the counts: the text ends without a line break, as it did.
    if let Some(tier) = &status.candidates {
        let _ = write!(
            text,
            "
{}",
            candidates_line(tier)
        );
    }
    text
}

/// `fire kb class`: what the class rules make of this machine.
///
/// It lives under `fire kb` and not under `fire probe` because the answer is the knowledge base's
/// and not the probe's: every number and every name in it comes out of `classes/rules.yaml`, and
/// without a synced release there is no answer at all — which is why it exits with the knowledge
/// base's own code 20 rather than a new one. `fire probe` is deliberately free of judgements and
/// of any need for a release, and it stays that way (spec F03, D-F03-42).
pub(crate) fn class(
    global: &GlobalArgs,
    profile_path: Option<&Path>,
    full: bool,
) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    // Opened before the machine is read: a run with no knowledge base has no class to print, and
    // saying so costs less than a probe.
    let kb = Kb::open(&resolved.root)?;
    kb.release()?;

    let (profile, source) = if let Some(path) = profile_path {
        let profile = read_profile(path)?;
        let captured_at = profile.captured_at.to_string();
        let source = ProfileSource::File {
            path: path.display().to_string(),
            captured_at,
        };
        (profile, source)
    } else {
        let depth = if full {
            ProbeDepth::Full
        } else {
            ProbeDepth::Fast
        };
        let options = ProbeOptions::new(build_info::VERSION)
            .with_depth(depth)
            .with_folders(Some(resolved.root.clone()), None)
            // A measurement says what else the machine was doing while it ran.
            .with_load(std::sync::Arc::new(fire_engines::MachineLoad));
        let profile = fire_probe::probe(&options)?;
        let source = ProfileSource::Probed {
            depth: depth.as_str().to_owned(),
        };
        (profile, source)
    };

    // The document is the one the local API serves for `GET /fire/v1/machine/class`, written
    // in one place (spec F12, D-F12-29): the command prints what the resource returns.
    let report = fire_server::documents::class::class_of(&kb, &profile, source)?;
    let text = class_text(&report, &profile);
    Ok(Report::new(&report, text))
}

/// A machine profile `fire probe` wrote earlier.
fn read_profile(path: &Path) -> Result<MachineProfile, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::usage(format!("{} cannot be read: {error}", path.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        CliError::usage(format!(
            "{} is not a machine profile `fire probe` wrote: {error}",
            path.display()
        ))
    })
}

fn class_text(report: &ClassReport, profile: &MachineProfile) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "hardware class: {}",
        report.hardware_class.as_deref().unwrap_or("—")
    );
    let _ = writeln!(
        text,
        "family:         {}",
        report.family.as_deref().unwrap_or("—")
    );
    let _ = writeln!(
        text,
        "tier:           {}",
        report.tier.map_or("—", fire_types::kb::Tier::as_str)
    );
    // The device and the rule that chose it, because "which card" is the first thing a reader
    // checks when a class looks wrong.
    let _ = writeln!(
        text,
        "best device:    {}{}",
        report.best_device_id.as_deref().unwrap_or("—"),
        match (&report.best_device_rule, &report.best_device_id) {
            (Some(rule), _) => format!(" ({}, by the `{rule}` rule)", device_name(profile, report)),
            (None, Some(_)) => " (no rule claimed a graphics card)".to_owned(),
            (None, None) => String::new(),
        }
    );
    let _ = writeln!(
        text,
        "usable memory:  {}{}",
        report
            .usable_model_memory_bytes
            .map_or_else(|| "—".to_owned(), gibibytes),
        report
            .usable_model_memory_rule
            .as_deref()
            .map_or_else(String::new, |rule| format!(" (by the `{rule}` rule)"))
    );
    let _ = writeln!(
        text,
        "tags:           {}",
        if report.tags.is_empty() {
            "none".to_owned()
        } else {
            report.tags.join(", ")
        }
    );
    let _ = write!(
        text,
        "derived by:     release {}, rules_version {}{}",
        report.release,
        report.rules_version,
        match &report.profile {
            ProfileSource::Probed { depth } => format!(", from a {depth} probe"),
            ProfileSource::File { path, captured_at } =>
                format!(", from {path} captured {captured_at}"),
        }
    );
    // Shown, never swallowed: a class with a warning behind it is a class to distrust.
    for warning in &report.warnings {
        let _ = write!(text, "\nwarning {}: {}", warning.code, warning.detail);
    }
    text
}

/// The chosen card's name, for a reader who knows their machine by its label and not its id.
fn device_name(profile: &MachineProfile, report: &ClassReport) -> String {
    let id = report.best_device_id.as_deref().unwrap_or_default();
    profile
        .gpus
        .iter()
        .find(|gpu| gpu.id.as_str() == id)
        .and_then(|gpu| gpu.name.clone())
        .unwrap_or_else(|| profile.cpu.model.clone().unwrap_or_else(|| id.to_owned()))
}

/// A byte count as the rules' own unit, which is how every boundary in them is written.
fn gibibytes(bytes: u64) -> String {
    // A machine's memory is far below the point where a 64-bit integer stops fitting a double.
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    format!("{gib:.2} GiB ({bytes} bytes)")
}

/// `fire kb search <query>`: the retrieval stages, as a brain would get them.
pub(crate) fn search(global: &GlobalArgs, query: &str, budget: u64) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let kb = Kb::open(&resolved.root)?;
    let release = kb.release()?;
    // Every article of the release is a candidate here: the machine profile belongs to a run,
    // and this command exists to look at what the knowledge base holds.
    let candidates: Vec<String> = release
        .articles()
        .iter()
        .filter(|article| article.meta.status.is_offered())
        .map(|article| article.id.clone())
        .collect();
    let request = RetrieveRequest::new(candidates)
        .asking(query)
        .with_budget(budget, fire_kb::retrieve::DEFAULT_MAX_SNIPPETS);
    let found = kb.retrieve(&request)?;

    let report = SearchReport {
        query: query.to_owned(),
        release: release.release(),
        tokens: found.tokens,
        budget,
        snippets: found.snippets,
        left_out: found.left_out,
    };
    let text = search_text(&report);
    Ok(Report::new(&report, text))
}

fn search_text(report: &SearchReport) -> String {
    let mut text = String::new();
    if report.snippets.is_empty() {
        let _ = write!(text, "nothing in release {} matches that", report.release);
        return text;
    }
    let _ = writeln!(
        text,
        "{} snippet(s), {} of {} tokens, from release {}",
        report.snippets.len(),
        report.tokens,
        report.budget,
        report.release
    );
    for snippet in &report.snippets {
        let heading = snippet
            .heading
            .as_deref()
            .map_or_else(|| "brief".to_owned(), |heading| format!("## {heading}"));
        let _ = writeln!(
            text,
            "\n[{}] {} — {} ({} tokens)",
            snippet.article_id, snippet.title, heading, snippet.tokens
        );
        let _ = writeln!(text, "{}", snippet.text);
    }
    if !report.left_out.is_empty() {
        let _ = write!(
            text,
            "also matched, not shown (the budget is {} tokens in at most {} snippets): {}",
            report.budget,
            fire_kb::retrieve::DEFAULT_MAX_SNIPPETS,
            report.left_out.join(", ")
        );
    }
    text.trim_end().to_owned()
}

/// `fire kb show <article id>`: one article's frontmatter and sections.
pub(crate) fn show(global: &GlobalArgs, id: &str) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let kb = Kb::open(&resolved.root)?;
    let release = kb.release()?;
    let article = release.article(id).ok_or_else(|| {
        CliError::usage(format!(
            "release {} has no article `{id}`; `fire kb search` finds one by its words",
            release.release()
        ))
    })?;

    let report = ShowReport {
        id: article.id.clone(),
        article_type: article.article_type.as_str().to_owned(),
        path: article.path.clone(),
        meta: article.meta.clone(),
        brief_tokens: article.brief_tokens,
        sections: article.sections.clone(),
    };
    let text = show_text(&report);
    Ok(Report::new(&report, text))
}

fn show_text(report: &ShowReport) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "{} — {}", report.id, report.meta.title);
    let _ = writeln!(
        text,
        "type {}, status {}, from {}",
        report.article_type,
        report.meta.status.as_str(),
        report.path
    );
    if let Some(brief) = &report.meta.brief {
        let _ = writeln!(text, "\n{brief}");
    }
    for section in &report.sections {
        let _ = writeln!(text, "\n## {} ({} tokens)", section.heading, section.tokens);
        let _ = writeln!(text, "{}", section.text);
    }
    text.trim_end().to_owned()
}

/// `fire kb verify`: re-verify the release on disk, fetching nothing.
///
/// It reads the store directly rather than loading the release: a release whose indices no longer
/// parse is exactly when this command is wanted, and the answer should be which file changed
/// rather than which index broke.
pub(crate) fn verify(global: &GlobalArgs, kb_keys: Option<&Path>) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    let store = KbStore::new(&resolved.root);
    let current = store.current()?.ok_or(fire_kb::KbError::NotSynced)?;
    let keys = match kb_keys {
        Some(dir) => TrustedKeys::from_dir(dir)?,
        None => TrustedKeys::compiled_in(current.channel),
    };
    let options = SyncOptions::new(current.channel, now(), &keys);
    let verified = fire_kb::verify_stored(&store, &options)?;

    let report = VerifyReport {
        verified: true,
        release: verified.manifest.release,
        channel: verified.manifest.channel.as_str(),
        roles: verified
            .roles
            .iter()
            .map(|role| role.as_str().to_owned())
            .collect(),
        trust: verified.trust.as_str(),
        manifest_sha256: verified.manifest_sha256.clone(),
        files: verified.files.len(),
    };
    let text = format!(
        "release {} on {} verifies: {} file(s), signed by {} ({} keys)",
        report.release,
        report.channel,
        report.files,
        report.roles.join(" + "),
        report.trust
    );
    Ok(Report::new(&report, text))
}

fn resolve(global: &GlobalArgs) -> Result<Resolved, CliError> {
    let scope = global.scope.map(InstallScope::from);
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        scope,
        Os::current(),
        &ProcessEnv,
    )?)
}

/// Now, in seconds since the Unix epoch.
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}

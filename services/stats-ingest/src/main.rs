// SPDX-License-Identifier: Apache-2.0
//! `stats-ingest`: the stats ingest's one binary (spec F18, D-F18-17 … D-F18-19).
//!
//! ```text
//! stats-ingest serve   --listen <addr> --data <dir> --kb-root <state root>… [--licence <id>]
//! stats-ingest publish --data <dir> --kb <checkout> --day <yyyy-mm-dd> --kb-root <state root>
//! stats-ingest mark    --data <dir> --day <yyyy-mm-dd> [--pull-request <url>] [--closed-on <yyyy-mm-dd>]
//! stats-ingest prune   --data <dir> --today <yyyy-mm-dd>
//! ```
//!
//! `--kb-root` names a state root `fire kb sync` keeps at built-in trust; the ingest reads its
//! current release and fetches nothing itself. Its hosts are chosen where it is deployed
//! (D-F18-21): nothing here knows an address.

use std::collections::BTreeMap;
use std::io::Write as _;
use std::net::TcpListener;
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use fire_kb::{Kb, TrustLevel};
use fire_telemetry::share::ReleaseFacts;
use fire_telemetry::share::facts::WithTier;
use fire_types::Timestamp;
use stats_ingest::contract::DEFAULT_LICENCE;
use stats_ingest::limit::RateLimit;
use stats_ingest::publish::{self, OutlierPolicy};
use stats_ingest::store::{IngestStore, Published};
use stats_ingest::{Ingest, Releases};

/// The arguments, as `--name value` pairs; a name given more than once keeps every value.
fn arguments() -> (Option<String>, BTreeMap<String, Vec<String>>) {
    let mut args = std::env::args().skip(1);
    let command = args.next();
    let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
    while let Some(name) = args.next() {
        let Some(name) = name.strip_prefix("--") else {
            continue;
        };
        let value = args.next().unwrap_or_default();
        named.entry(name.to_owned()).or_default().push(value);
    }
    (command, named)
}

fn one<'a>(named: &'a BTreeMap<String, Vec<String>>, name: &str) -> Result<&'a str, String> {
    named
        .get(name)
        .and_then(|values| values.last())
        .map(String::as_str)
        .ok_or_else(|| format!("--{name} is required"))
}

/// The current release of each state root, refused unless it was accepted at built-in trust,
/// with its tier of model candidates when the root has fetched it (spec F18, D-F18-54).
fn releases(roots: &[String]) -> Result<Vec<Arc<WithTier>>, String> {
    let mut out = Vec::new();
    for root in roots {
        let kb = Kb::open(PathBuf::from(root)).map_err(|error| format!("{root}: {error}"))?;
        if kb
            .current()
            .is_none_or(|current| current.trust != TrustLevel::BuiltIn)
        {
            return Err(format!(
                "{root}: the release is not trusted at built-in level"
            ));
        }
        out.push(Arc::new(WithTier {
            release: Arc::clone(kb.release().map_err(|error| format!("{root}: {error}"))?),
            tier: kb.candidates().ok(),
        }));
    }
    Ok(out)
}

fn run() -> Result<(), String> {
    let (command, named) = arguments();
    let data = || one(&named, "data").map(PathBuf::from);
    let store = || IngestStore::open(data()?).map_err(|error| error.to_string());
    match command.as_deref() {
        Some("serve") => {
            let held = releases(named.get("kb-root").map_or(&[][..], Vec::as_slice))?;
            let facts: Vec<Arc<dyn ReleaseFacts + Send + Sync>> = held
                .into_iter()
                .map(|release| release as Arc<dyn ReleaseFacts + Send + Sync>)
                .collect();
            let ingest = Arc::new(Ingest {
                store: store()?,
                releases: Releases::new(facts),
                limit: RateLimit::new(),
                licence: one(&named, "licence").unwrap_or(DEFAULT_LICENCE).to_owned(),
                clock: Box::new(Timestamp::now),
                log: Mutex::new(Box::new(std::io::stderr())),
            });
            let listener = TcpListener::bind(one(&named, "listen")?).map_err(|e| e.to_string())?;
            let address = listener.local_addr().map_err(|e| e.to_string())?;
            // The one line that says where it listens, for the deployment's probe and the tests.
            let _ = writeln!(std::io::stdout(), "listening {address}");
            let stop = AtomicBool::new(false);
            stats_ingest::serve(&listener, &ingest, &stop).map_err(|error| error.to_string())
        }
        Some("publish") => {
            let held = releases(named.get("kb-root").map_or(&[][..], Vec::as_slice))?;
            let policy: Option<OutlierPolicy> = held.last().and_then(|held| {
                let thresholds = held.release.policy().thresholds.as_ref()?;
                let read = fire_types::kb::policy::ThresholdsPolicy::from_open(thresholds).ok()?;
                publish::policy_of(&read.extra)
            });
            let report = publish::publish(
                &store()?,
                &PathBuf::from(one(&named, "kb")?),
                one(&named, "day")?,
                policy,
            )
            .map_err(|error| error.to_string())?;
            for file in &report.files {
                let _ = writeln!(std::io::stdout(), "{file}");
            }
            Ok(())
        }
        Some("mark") => {
            let store = store()?;
            let day = one(&named, "day")?;
            let mut published = store
                .published(day)
                .map_err(|error| error.to_string())?
                .unwrap_or(Published {
                    day: day.to_owned(),
                    ..Published::default()
                });
            if let Ok(url) = one(&named, "pull-request") {
                published.pull_request = Some(url.to_owned());
            }
            if let Ok(closed) = one(&named, "closed-on") {
                published.closed_on = Some(closed.to_owned());
            }
            store
                .record_published(&published)
                .map_err(|error| error.to_string())
        }
        Some("prune") => {
            let removed = store()?
                .prune(one(&named, "today")?)
                .map_err(|error| error.to_string())?;
            for file in removed {
                let _ = writeln!(std::io::stdout(), "removed {file}");
            }
            Ok(())
        }
        _ => Err("usage: stats-ingest serve|publish|mark|prune …".to_owned()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(std::io::stderr(), "stats-ingest: {error}");
            ExitCode::FAILURE
        }
    }
}

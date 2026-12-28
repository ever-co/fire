// SPDX-License-Identifier: Apache-2.0
//! `fire models load|unload <model>` (spec F15, D-F15-51): the residency manager's two acts,
//! through the server that holds the state root. And `fire models --untested` (D-F15-61): the
//! release's model candidates, listed from the disk.
//!
//! The ledger is the server's, in its memory: without a `fire serve` of this root that proves
//! itself and serves `residency`, there is nothing to load into, and the command is refused with
//! 4. The admin token goes to that port and nowhere else (D-F15-45).

use std::fmt::Write as _;
use std::time::{Duration, Instant};

use fire_state::{Os, ProcessEnv, StateError};
use serde_json::Value;

use crate::cli::{GlobalArgs, ModelsCommand};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;
use crate::served::{self, Served};

/// The state root, which has to be there.
fn root(global: &GlobalArgs) -> Result<std::path::PathBuf, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    if !fire_state::inspect(&resolved.root)?.initialised {
        return Err(StateError::NotInitialised {
            root: resolved.root,
        }
        .into());
    }
    Ok(resolved.root)
}

/// The most candidates one listing gives, as the local API's list gives them.
const LIMIT_MAX: usize = 1000;

/// `fire models --untested [--search <words>] [--limit <n>]` (spec F15, D-F15-61): the
/// release's tier of model candidates, the most downloaded first on the tier's own scale, then by
/// repository. Each is printed as not yet tested, with its licence as the tier states it. Nothing
/// is ranked, and nothing is fetched: a tier not on this machine is exit 20 with
/// `CANDIDATES_NOT_FETCHED`.
pub(crate) fn untested(
    global: &GlobalArgs,
    search: Option<&str>,
    limit: Option<usize>,
) -> Result<Report, CliError> {
    let limit = limit.unwrap_or(fire_kb::candidates::LISTED);
    if !(1..=LIMIT_MAX).contains(&limit) {
        return Err(CliError::usage(format!(
            "--limit is a number of candidates, from 1 to {LIMIT_MAX}"
        )));
    }
    let root = root(global)?;
    let kb = fire_kb::Kb::open(&root)?;
    let release = kb
        .release()
        .map_err(|error| crate::commands::plan::not_synced(error, crate::build_info::channel()))?;
    let listing = kb.candidates()?.list(search.unwrap_or_default(), limit)?;
    let text = listing_text(release.release(), search, &listing);
    Ok(Report::new(&listing, text))
}

/// The terminal's words for a listing of the tier: each candidate begins "not yet tested", and
/// carries its builds, its licence as the tier states it and whether the hub gates it.
fn listing_text(
    release: u64,
    search: Option<&str>,
    listing: &fire_kb::candidates::Listing,
) -> String {
    use crate::commands::plan::{gib, word};
    use fire_types::kb::candidate::Gated;

    let mut text = String::new();
    let searched = search
        .map(str::trim)
        .filter(|words| !words.is_empty())
        .map(|words| format!(" whose repository or base holds `{words}`"))
        .unwrap_or_default();
    let _ = writeln!(
        text,
        "Model candidates of knowledge-base release {release}{searched}: {} — nobody here has run \
         any of them. The first {}, the most downloaded first:",
        listing.matched,
        listing.lines.len()
    );
    for line in &listing.lines {
        let _ = writeln!(text);
        let _ = writeln!(
            text,
            "not yet tested  {}  ({})",
            line.repo,
            word(&line.slot)
        );
        if let Some(base) = &line.base {
            let _ = writeln!(text, "  made from:  {base}");
        }
        let builds: Vec<String> = line
            .builds
            .iter()
            .map(|build| format!("{} {}", build.quant, gib(build.bytes)))
            .collect();
        let _ = writeln!(text, "  builds:     {}", builds.join(", "));
        let licence = &line.licence;
        let _ = writeln!(
            text,
            "  licence:    tagged `{}`{} by its uploader; the terms shown are {}, class {}",
            licence.tag,
            licence
                .name
                .as_deref()
                .map(|name| format!(" (`{name}`)"))
                .unwrap_or_default(),
            licence.spdx,
            word(&licence.class)
        );
        if let Some(says) = &licence.says {
            let _ = writeln!(text, "  restricts:  {says}");
        }
        let _ = writeln!(
            text,
            "  gated:      {}",
            match line.gated {
                Gated::No => "no",
                Gated::Auto => "yes: its terms are accepted on the hub, with your own account",
                Gated::Manual => "yes: a person approves each request, on the hub",
            }
        );
    }
    if listing.unreadable > 0 {
        let _ = writeln!(text);
        let _ = writeln!(
            text,
            "{} lines of the list did not read and were passed over.",
            listing.unreadable
        );
    }
    let _ = writeln!(text);
    let _ = writeln!(
        text,
        "`fire plan --model <repository>` plans one, shown as not yet tested; a setup of it asks \
         for the consent untested_model."
    );
    text
}

/// What the command says when no server of this root holds the ledger.
fn no_server() -> CliError {
    CliError {
        code: ExitCode::StateLocked,
        message: "no `fire serve` of this state root answers with its ledger: models are loaded \
                  and unloaded by the server that serves them (`fire serve`)"
            .to_owned(),
        holder_pid: None,
        reason: None,
    }
}

/// `fire models load|unload <model> [--wait] [--timeout <s>]`.
pub(crate) fn run(global: &GlobalArgs, command: &ModelsCommand) -> Result<Report, CliError> {
    let root = root(global)?;
    let (load, model, wait, timeout) = match command {
        ModelsCommand::Load {
            model,
            wait,
            timeout,
        } => (true, model, *wait, *timeout),
        ModelsCommand::Unload {
            model,
            wait,
            timeout,
        } => (false, model, *wait, *timeout),
    };
    if fire_server::writers::ModelName::new(model).is_none() {
        return Err(CliError::usage(
            "a model is named by its id, as `fire status` prints it: letters, digits, `.`, `_` \
             and `-`",
        ));
    }
    let served = served::of_root(&root, "residency").ok_or_else(no_server)?;
    let verb = if load { "load" } else { "unload" };
    let (_, mut view) = served.post(&format!("/fire/v1/models/{model}/{verb}"), None, false)?;
    let mut code = ExitCode::Ok;
    let mut reason = None;
    if wait {
        (view, code, reason) = follow(&served, model, load, Duration::from_secs(timeout))?;
    }
    let text = match instance_of(&view, model) {
        Some(instance) => instance_line(instance),
        None => format!("{model}: not in the server's ledger"),
    };
    if code != ExitCode::Ok {
        // The load did not happen: the class of the refusal, and the view's own word for it.
        return Err(CliError {
            code,
            message: text,
            holder_pid: None,
            reason,
        });
    }
    Ok(Report::new(&view, text))
}

/// Follows the view until the load or the unload has ended, or `timeout` has passed.
fn follow(
    served: &Served,
    model: &str,
    load: bool,
    timeout: Duration,
) -> Result<(Value, ExitCode, Option<&'static str>), CliError> {
    let until = Instant::now() + timeout;
    loop {
        let view = served.get("/fire/v1/residency")?;
        let Some(instance) = instance_of(&view, model) else {
            return Ok((view, ExitCode::Ok, None));
        };
        let state = instance["state"].as_str().unwrap_or_default();
        let refused = instance["load_refused"].as_str();
        if load {
            if state == "ready" {
                return Ok((view, ExitCode::Ok, None));
            }
            if state != "starting"
                && let Some(refused) = refused
            {
                let (code, reason) = match refused {
                    "NO_ROOM" => (ExitCode::Overloaded, "NO_ROOM"),
                    "LOADING" => (ExitCode::Overloaded, "LOADING"),
                    "LOAD_FAILED" => (ExitCode::EngineUnavailable, "LOAD_FAILED"),
                    _ => (ExitCode::EngineUnavailable, "MEMORY_NOT_AVAILABLE"),
                };
                return Ok((view, code, Some(reason)));
            }
            if state == "degraded" {
                return Ok((view, ExitCode::EngineDegraded, Some("DEGRADED")));
            }
        } else if !matches!(state, "ready" | "starting" | "stopping") {
            return Ok((view, ExitCode::Ok, None));
        }
        if Instant::now() >= until {
            return Ok((view, ExitCode::Overloaded, Some("LOADING")));
        }
        std::thread::sleep(served::FOLLOW);
    }
}

/// The view's instance of `model`.
pub(crate) fn instance_of<'a>(view: &'a Value, model: &str) -> Option<&'a Value> {
    view["instances"]
        .as_array()?
        .iter()
        .find(|instance| instance["model"] == model)
}

/// One instance's line (D-F15-50): `<slot> <model>: <resident|on demand>, <state>` and what the
/// view says beside it.
pub(crate) fn instance_line(instance: &Value) -> String {
    let mut line = format!(
        "{} {}: {}, {}",
        instance["slot"].as_str().unwrap_or_default(),
        instance["model"].as_str().unwrap_or_default(),
        if instance["residency"] == "resident" {
            "resident"
        } else {
            "on demand"
        },
        instance["state"].as_str().unwrap_or("not said")
    );
    if let Some(in_flight) = instance["in_flight"].as_u64().filter(|count| *count > 0) {
        let _ = write!(line, ", in flight {in_flight}");
    }
    if let Some(since) = instance["idle_since"].as_str() {
        let _ = write!(line, ", idle since {since}");
    }
    if let Some(cause) = instance["unloaded"]["cause"].as_str() {
        let _ = write!(line, ", last unloaded {}", cause.replace('_', " "));
    }
    if let Some(refused) = instance["load_refused"].as_str() {
        let _ = write!(line, ", load refused {refused}");
    }
    line
}

/// One device's line (D-F15-50): `<device>: <held> of <budget> held`, and what is free now
/// where the machine said.
pub(crate) fn device_line(device: &Value) -> String {
    let gib = |bytes: u64| {
        // A size is far below the point where a 64-bit integer stops fitting a double exactly.
        #[allow(clippy::cast_precision_loss)]
        let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
        format!("{gib:.2} GiB")
    };
    let mut line = format!(
        "{}: {} of {} held",
        device["device"].as_str().unwrap_or_default(),
        gib(device["held_bytes"].as_u64().unwrap_or_default()),
        gib(device["budget_bytes"].as_u64().unwrap_or_default()),
    );
    if let Some(free) = device["free_now_bytes"].as_u64() {
        let _ = write!(line, ", {} free now", gib(free));
    }
    line
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn an_instance_and_a_device_are_said_in_one_line_each() {
        let instance = json!({
            "service_id": "svc_x", "model": "model.one", "slot": "stt",
            "residency": "on_demand", "state": "stopped", "in_flight": 0,
            "unloaded": { "at": "2026-11-17T10:00:00Z", "cause": "by_hand" },
            "load_refused": "NO_ROOM"
        });
        assert_eq!(
            instance_line(&instance),
            "stt model.one: on demand, stopped, last unloaded by hand, load refused NO_ROOM"
        );
        let device =
            json!({ "device": "ram", "budget_bytes": 8_u64 << 30, "held_bytes": 1_u64 << 30 });
        assert_eq!(device_line(&device), "ram: 1.00 GiB of 8.00 GiB held");
        let device = json!({ "device": "ram", "budget_bytes": 8_u64 << 30, "held_bytes": 0,
                             "free_now_bytes": 4_u64 << 30 });
        assert_eq!(
            device_line(&device),
            "ram: 0.00 GiB of 8.00 GiB held, 4.00 GiB free now"
        );
    }
}

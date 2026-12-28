// SPDX-License-Identifier: Apache-2.0
//! `fire brain list`, `fire brain test` and `fire brain set` (spec F07, D-F07-19; spec F15 M1).
//!
//! The commands hold no logic: they read the knowledge base through `fire-brain`'s knowledge
//! source, open a brain through its registry, and print what came back.

use std::fmt::Write as _;
use std::path::PathBuf;

use fire_brain::brain::BrainKind;
use fire_brain::catalogue::BrainCatalogue;
use fire_brain::context::{BlockName, ContextBlocks, PromptRef};
use fire_brain::knowledge::{JsonSource, KnowledgeSource};
use fire_brain::schema::{ActionSchema, Enumerations};
use fire_brain::selection::BrainSelection;
use fire_brain::{BrainCall, OpenContext, SentRecord, Validator, block_on};
use fire_state::{Os, ProcessEnv, RelPath, StateDir, layout};
use fire_types::{Config, RunState};
use serde::Serialize;
use serde_json::Value;

use crate::build_info;
use crate::cli::{BrainKindArg, BrainSetArgs, GlobalArgs};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// The enumerations the check call offers. Fire's own, not the knowledge base's: this is a probe
/// of the brain, so it must not depend on any article being present.
const CHECK_SLOT: &str = "check";
const CHECK_FIRST: &str = "check.first";
const CHECK_SECOND: &str = "check.second";
const CHECK_REASON: &str = "check.none-fits";

/// The document `fire brain test --json` prints.
#[derive(Debug, Serialize)]
struct TestReport {
    brain: Value,
    passed: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    action: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    usage: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent: Option<SentRecord>,
}

/// The document `fire brain set --json` prints.
#[derive(Debug, Serialize)]
struct SetReport {
    brain: BrainSelection,
    stored: bool,
    root: String,
}

/// `fire brain list`: the knowledge base's brains, and which one is chosen.
pub(crate) fn list(global: &GlobalArgs, kb_source: Option<&PathBuf>) -> Result<Report, CliError> {
    let source = knowledge(global, kb_source)?;
    let catalogue = BrainCatalogue::read(source.0.as_ref()).map_err(|error| CliError {
        code: ExitCode::KbUnavailable,
        message: error.to_string(),
        holder_pid: None,
        reason: None,
    })?;
    // The document is the one the local API serves for `GET /fire/v1/brain`, written in one
    // place (spec F12, D-F12-22): the command prints what the resource returns.
    let facts = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )
    .map_or_else(
        |_| fire_brain::catalogue::Facts::new(),
        |resolved| {
            fire_server::documents::brain::machine_facts(
                &resolved.root,
                build_info::VERSION,
                &catalogue,
            )
        },
    );
    let selected = read_config(global)
        .ok()
        .flatten()
        .and_then(|config| BrainSelection::chosen(&config));
    let report = fire_server::documents::brain::list_from(&catalogue, source.1, &facts, selected);
    let text = list_text(&report);
    Ok(Report::new(&report, text))
}

/// `fire brain test`: one constrained call, validated like any other.
pub(crate) fn test(
    global: &GlobalArgs,
    kind: Option<BrainKindArg>,
    show_sent: bool,
    answer: Option<&str>,
) -> Result<Report, CliError> {
    let schema = ActionSchema::build(RunState::Plan, check_enumerations());

    // The diagnostic path: check an answer against the schema without calling anything.
    if let Some(answer) = answer {
        return check_answer(&schema, answer);
    }

    let selection = if let Some(kind) = kind {
        BrainSelection::of(BrainKind::from(kind))
    } else {
        let config = read_config(global)?.unwrap_or_default();
        crate::live::selection(&config)
    };
    let live = crate::live::enabled() && selection.kind == BrainKind::Local;
    let brain = if live {
        let resolved = crate::machine::resolve(
            global.state_dir.as_deref(),
            global.scope.map(Into::into),
            Os::current(),
            &ProcessEnv,
        )?;
        crate::live::open(&resolved.root, &selection, true).map_err(str::to_owned)
    } else {
        fire_brain::open(&selection, OpenContext::new()).map_err(|error| error.to_string())
    }
    .map_err(|message| CliError {
        code: ExitCode::BrainUnavailable,
        message,
        holder_pid: None,
        reason: None,
    })?;
    let info = brain.info();
    let (schema, goal) = if live {
        live_check(schema)
    } else {
        (
            schema,
            "A check: answer with one action from the list, choosing the first candidate."
                .to_owned(),
        )
    };
    let call = BrainCall::new(RunState::Plan, PromptRef::new("check"), schema)
        .with_context(ContextBlocks::new().with(BlockName::Goal, "fire brain test", &goal));

    match block_on(brain.decide(call)) {
        Ok(output) => {
            let action = output.action.to_json();
            if live && (action["slot"] != CHECK_SLOT || action["candidate"] != CHECK_FIRST) {
                return Err(CliError {
                    code: ExitCode::BrainInvalidOutput,
                    message: "the local brain did not choose the first test candidate".to_owned(),
                    holder_pid: None,
                    reason: None,
                });
            }
            let report = TestReport {
                brain: serde_json::to_value(&info).unwrap_or(Value::Null),
                passed: true,
                action: Some(action),
                usage: serde_json::to_value(output.usage).ok(),
                sent: show_sent.then_some(output.sent),
            };
            let text = test_text(&report, info.kind);
            Ok(Report::new(&report, text))
        }
        Err(error) => Err(CliError {
            code: brain_exit_code(error.code()),
            message: error.to_string(),
            holder_pid: None,
            reason: None,
        }),
    }
}

/// Whether an endpoint's address may be used (spec F19, D-F19-21): `https`, or `http` to this
/// machine's loopback address — a controller's agent on the same machine — and nothing else.
fn check_base_url(url: &str) -> Result<(), CliError> {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return Ok(());
    }
    let refused = || {
        CliError::usage(format!(
            "--base-url {url} is refused: an endpoint is reached over https, or over http only on \
             this machine's loopback address"
        ))
    };
    let Some(rest) = lower.strip_prefix("http://") else {
        return Err(refused());
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.contains('@') {
        return Err(refused());
    }
    let host = match authority.strip_prefix('[') {
        Some(bracketed) => bracketed.split(']').next().unwrap_or_default(),
        None => authority
            .rsplit_once(':')
            .map_or(authority, |(host, _)| host),
    };
    let loopback = host == "localhost"
        || host
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback());
    if loopback { Ok(()) } else { Err(refused()) }
}

/// The key a controller hands over in a file (spec F19, D-F19-21): read once, its surrounding
/// white space dropped. The file is the controller's and is left as it is.
fn read_key_file(file: &std::path::Path) -> Result<fire_state::SecretValue, CliError> {
    let text = std::fs::read_to_string(file).map_err(|error| {
        CliError::usage(format!(
            "the key file {} cannot be read: {error}",
            file.display()
        ))
    })?;
    let key = text.trim();
    if key.is_empty() || key.contains(['\r', '\n']) {
        return Err(CliError::usage(format!(
            "the key file {} holds no key on one line",
            file.display()
        )));
    }
    Ok(fire_state::SecretValue::new(key))
}

/// `fire brain set`: stores the choice in the settings, under the single-writer lock. With
/// `--key-file` the key goes into the secret store under the name the selection holds, and only
/// the name goes into the settings (spec F19, D-F19-21; D-F07-19).
pub(crate) fn set(global: &GlobalArgs, args: &BrainSetArgs) -> Result<Report, CliError> {
    if args.key_file.is_some() && args.kind != BrainKindArg::Byok {
        return Err(CliError::usage(
            "--key-file is for a brain with your own key: `fire brain set byok`",
        ));
    }
    if args.kind == BrainKindArg::Byok
        && let Some(url) = &args.base_url
    {
        check_base_url(url)?;
    }
    let key = args.key_file.as_deref().map(read_key_file).transpose()?;
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    layout::check_writable(&resolved.root)?;
    let lock = crate::writer::acquire(&resolved.root, "brain set", build_info::VERSION)?;
    let dir = StateDir::new(&resolved.root);
    let path = RelPath::new(layout::files::CONFIG)?;
    let mut config: Config = dir.read_json(&path)?.unwrap_or_default();

    let mut selection = BrainSelection::of(BrainKind::from(args.kind));
    if let Some(id) = &args.brain_id {
        selection = selection.with_brain_id(id);
    }
    if let Some(provider) = &args.provider {
        selection = selection.with_provider(provider);
    }
    if let Some(model) = &args.model {
        selection = selection.with_model(model);
    }
    if let Some(base_url) = &args.base_url {
        selection = selection.with_base_url(base_url);
    }
    if let Some(key) = &key {
        // An endpoint that names no provider is a compatible one: its key is kept under that
        // word.
        let name = selection
            .key_ref
            .clone()
            .unwrap_or_else(|| fire_brain::selection::key_ref_for(COMPATIBLE));
        selection.key_ref = Some(name.clone());
        let mut store = fire_state::FileSecretStore::open_for_write(&dir, &lock)?;
        fire_state::SecretStore::set(&mut store, &fire_state::SecretName::new(&name)?, key)?;
    }
    selection.write(&mut config);
    dir.write_json(&lock, &path, &config, fire_state::Scrub::Secrets)?;

    let report = SetReport {
        root: resolved.root.display().to_string(),
        brain: selection,
        stored: true,
    };
    let text = format!("brain: {}", report.brain.summary());
    Ok(Report::new(&report, text))
}

/// The key name of an endpoint that names no provider: one that speaks the common
/// chat-completions shape.
const COMPATIBLE: &str = "compatible";

/// The enumerations of the check call: three identifiers Fire invented for this one purpose.
fn check_enumerations() -> Enumerations {
    Enumerations::new()
        .with_slot(CHECK_SLOT, [CHECK_FIRST, CHECK_SECOND])
        .with_reasons([CHECK_REASON])
}

/// This diagnostic tests whether the embedded model can follow an actual selection
/// instruction. A schema-valid question to the user would not demonstrate that.
fn live_check(mut schema: ActionSchema) -> (ActionSchema, String) {
    for action in fire_brain::action::ALL_ACTIONS {
        if action != fire_brain::ActionName::ProposeSlot {
            schema = schema.without(action);
        }
    }
    let goal = format!(
        "Use propose_slot for slot {CHECK_SLOT}. The candidates in order are {CHECK_FIRST}, {CHECK_SECOND}. Choose the first candidate. Give a reason in at most six words."
    );
    (schema, goal)
}

/// `--answer`: run one answer through the validator and report what it decided.
fn check_answer(schema: &ActionSchema, answer: &str) -> Result<Report, CliError> {
    match Validator::new(schema).validate_text(answer) {
        Ok(action) => {
            let report = TestReport {
                brain: Value::Null,
                passed: true,
                action: Some(action.to_json()),
                usage: None,
                sent: None,
            };
            let text = format!("the answer is valid: {}", action.name());
            Ok(Report::new(&report, text))
        }
        Err(invalid) => Err(CliError {
            code: ExitCode::BrainInvalidOutput,
            message: format!(
                "the answer was refused: {invalid} (nothing changed; the brain selects, Fire acts)"
            ),
            holder_pid: None,
            reason: None,
        }),
    }
}

/// Where the knowledge base is, and what it is called in the report.
fn knowledge(
    global: &GlobalArgs,
    kb_source: Option<&PathBuf>,
) -> Result<(Box<dyn KnowledgeSource>, String), CliError> {
    if let Some(folder) = kb_source {
        return Ok((
            Box::new(JsonSource::new(folder)),
            folder.display().to_string(),
        ));
    }
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    // The release the knowledge-base client holds, which `fire kb sync` accepted and verified. Its
    // store is not a folder of loose files, so it is opened through the client rather than read
    // from a path.
    let kb = fire_kb::Kb::open(&resolved.root).map_err(|error| CliError {
        code: ExitCode::KbUnavailable,
        message: format!(
            "no knowledge base is available in {}: {error}; run `fire kb sync` first, or pass \
             --kb-source <dir> to read a compiled one",
            resolved.root.display()
        ),
        holder_pid: None,
        reason: None,
    })?;
    let release = kb.release().map_err(|error| CliError {
        code: ExitCode::KbNotSynced,
        message: format!(
            "no knowledge-base release has been accepted yet: {error}; run `fire kb sync` first, \
             or pass --kb-source <dir> to read a compiled one"
        ),
        holder_pid: None,
        reason: None,
    })?;
    let shown = format!("release {} of the knowledge base", release.release());
    Ok((Box::new(crate::knowledge::ReleaseKnowledge::new(kb)), shown))
}

/// The settings, when there is a state root with some.
fn read_config(global: &GlobalArgs) -> Result<Option<Config>, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    let dir = StateDir::new(&resolved.root);
    let path = RelPath::new(layout::files::CONFIG)?;
    Ok(dir.read_json(&path)?)
}

/// The exit code for one of `fire-brain`'s error codes.
fn brain_exit_code(code: &str) -> ExitCode {
    match code {
        "brain_invalid_output" => ExitCode::BrainInvalidOutput,
        "brain_rate_limited" => ExitCode::BrainRateLimited,
        "brain_auth" => ExitCode::BrainAuth,
        "brain_timeout" => ExitCode::BrainTimeout,
        _ => ExitCode::BrainUnavailable,
    }
}

fn list_text(report: &fire_server::documents::BrainList) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "knowledge base: {}", report.source);
    match &report.selected {
        Some(selected) => {
            let _ = writeln!(text, "chosen:         {}", selected.summary());
        }
        // Nothing stored is no choice: Fire plans with no brain until one is made (D-F12-96).
        None => {
            let _ = writeln!(
                text,
                "chosen:         nothing yet: Fire plans with no model until a brain is chosen \
                 (`fire brain set`)"
            );
        }
    }
    for brain in &report.brains {
        let _ = writeln!(text);
        let _ = writeln!(text, "{} — {}", brain.id, brain.title);
        let _ = writeln!(
            text,
            "  kind:     {}   licence: {} ({})",
            brain.kind,
            brain.licence,
            if brain.commercial {
                "commercial use allowed"
            } else {
                "not for commercial use"
            }
        );
        if let Some(minimum) = &brain.minimum {
            let meets = match brain.meets_minimum {
                Some(true) => "met",
                Some(false) => "not met",
                None => "not checked yet",
            };
            let _ = writeln!(text, "  needs:    {minimum} ({meets})");
        }
        if let Some(limits) = &brain.limits {
            let _ = writeln!(text, "  limits:   {}", limits.trim());
        }
        let _ = writeln!(
            text,
            "  checked:  {}",
            if brain.evaluated {
                "passed Fire's evaluation"
            } else {
                "not yet through Fire's evaluation"
            }
        );
    }
    if !report.below_minimum.is_empty() {
        // Said once, at the end, where a reader who skipped the cards still sees it: which
        // brains this machine cannot run, and which are left to choose from.
        let remaining: Vec<&str> = report
            .brains
            .iter()
            .filter(|brain| brain.meets_minimum != Some(false))
            .map(|brain| brain.id.as_str())
            .collect();
        let _ = writeln!(text);
        let _ = writeln!(
            text,
            "this machine is below what these need: {}",
            report.below_minimum.join(", ")
        );
        let _ = writeln!(
            text,
            "the ones that remain: {}; or no model at all, which takes the knowledge base's              defaults",
            if remaining.is_empty() {
                "none".to_owned()
            } else {
                remaining.join(", ")
            }
        );
    }
    text.trim_end().to_owned()
}

fn test_text(report: &TestReport, kind: BrainKind) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "brain:   {kind}");
    let _ = writeln!(
        text,
        "leaves this machine: {}",
        if kind.leaves_machine() { "yes" } else { "no" }
    );
    if let Some(action) = &report.action {
        let _ = writeln!(text, "answer:  {action}");
    }
    let _ = write!(text, "check:   passed (the answer validated)");
    if let Some(sent) = &report.sent {
        let _ = write!(text, "\n\nwhat was sent to the brain:\n{}", sent.rendered());
    }
    text
}

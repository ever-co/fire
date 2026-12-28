// SPDX-License-Identifier: Apache-2.0
//! `fire attach`, `fire attachment` and `fire detach` (spec F19, D-F19-10, D-F19-26, D-F19-27).
//!
//! Each act — attach, change, rotate, detach — is one function over the state root and the held
//! lock (D-F19-38). The command line calls it in one-shot mode; `fire serve`'s `Host` calls the
//! same function for the local API's routes (D-F12-58).
//!
//! The controller token exists in one place: the answer of the attach or the rotation that
//! minted it, or the new owner-only file `--controller-token-out` names (D-F19-5, D-F19-36).
//! Fire keeps its SHA-256 in `attachment.json`, and nothing else anywhere.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use fire_state::{SecretValue, StateDir, StateError, StateLock};
use fire_types::attachment::{
    ActedBy, Attached, Attachment, AttachmentChange, AttachmentLogLine, AttachmentOp,
    AttachmentProblem, AttachmentRequest, AttachmentView, CONTROLLER_TOKEN_PREFIX, Controller,
    ControllerPolicy, ControllerToken, Labels, LicencePolicy, ListenExtra, PolicyChange,
    UpdatesPolicy,
};
use fire_types::kb::Sha256Hex;
use fire_types::kb::model::Restriction;
use fire_types::{AttachmentId, Config, InstallRecord, RebootPolicy, RiskySteps, Timestamp};
use subtle::ConstantTimeEq;

use crate::build_info;
use crate::cli::{AttachArgs, AttachmentCommand, GlobalArgs, OnOff, PolicyPart};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// Random bytes in a controller token: as many as in every Fire token.
const TOKEN_BYTES: usize = 32;

/// What a writer says when another process holds the state root and serves no route for this.
const BEFORE_OR_AFTER: &str = "the machine is attached, changed or detached by the server \
                               that holds the state root, or by this command before it starts \
                               or after it stops";

// ── the acts ─────────────────────────────────────────────────────────────────

/// A conflict of D-F19-31: exit 47 with its reason.
fn conflict(reason: &'static str, message: impl Into<String>) -> CliError {
    CliError {
        code: ExitCode::Conflict,
        message: message.into(),
        holder_pid: None,
        reason: Some(reason),
    }
}

/// A request or change that does not read: exit 2 with its reason (D-F19-10).
pub(crate) fn refused(problem: &AttachmentProblem) -> CliError {
    CliError {
        code: ExitCode::Usage,
        message: problem.to_string(),
        holder_pid: None,
        reason: Some(problem.reason()),
    }
}

/// A controller token that does not match, or an ended one: exit 41, with nothing more said
/// (D-F12-11).
pub(crate) fn unauthorised() -> CliError {
    CliError {
        code: ExitCode::Unauthorised,
        message: "the controller token is not this attachment's".to_owned(),
        holder_pid: None,
        reason: None,
    }
}

/// A new controller token: the prefix and 64 hexadecimal characters from the operating system's
/// random source.
fn mint() -> Result<SecretValue, CliError> {
    let mut bytes = [0_u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|error| {
        CliError::from(StateError::Random {
            reason: error.to_string(),
        })
    })?;
    let mut token = String::with_capacity(CONTROLLER_TOKEN_PREFIX.len() + TOKEN_BYTES * 2);
    token.push_str(CONTROLLER_TOKEN_PREFIX);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(SecretValue::new(&token))
}

/// The SHA-256 of a token, as the attachment keeps it.
pub(crate) fn digest(token: &str) -> Sha256Hex {
    let mut text = String::with_capacity(64);
    for byte in fire_router::keys::digest(token) {
        let _ = write!(text, "{byte:02x}");
    }
    text.parse()
        .unwrap_or_else(|_| unreachable!("a digest is 64 hexadecimal characters"))
}

/// Whether `presented` is the controller token of `attachment`: hashed, then compared in
/// constant time (D-F12-10).
pub(crate) fn is_controller(attachment: &Attachment, presented: &str) -> bool {
    let presented = digest(presented.trim());
    bool::from(
        presented
            .as_str()
            .as_bytes()
            .ct_eq(attachment.controller_token_sha256.as_str().as_bytes()),
    )
}

/// The machine id of the root.
fn machine_id(dir: &StateDir) -> Result<fire_types::MachineId, CliError> {
    let rel = fire_state::RelPath::new(fire_state::layout::files::INSTALL)?;
    dir.read_json::<InstallRecord>(&rel)?
        .map(|record| record.machine_id)
        .ok_or_else(|| {
            StateError::NotInitialised {
                root: dir.root().to_path_buf(),
            }
            .into()
        })
}

/// The person's settings.
pub(crate) fn config(dir: &StateDir) -> Result<Config, CliError> {
    let rel = fire_state::RelPath::new(fire_state::layout::files::CONFIG)?;
    Ok(dir.read_json::<Config>(&rel)?.unwrap_or_default())
}

/// The person's settings with the parts an attachment holds in force (spec F19, D-F19-4): what
/// a reader that knows only `config.json` reads instead — the update mode (D-F19-18). Never
/// written back: the file keeps the person's own.
pub(crate) fn config_in_force(dir: &StateDir) -> Result<Config, CliError> {
    let mut config = config(dir)?;
    let policy = fire_types::effective_policy(&config, current(dir)?.as_ref());
    config.updates.mode = policy.updates.value;
    Ok(config)
}

/// Whether the attachment holds the update mode: a release is then applied with the
/// controller's token (D-F19-18). `None`: not attached, or the attachment leaves updates to the
/// person.
pub(crate) fn holding_updates(dir: &StateDir) -> Result<Option<Attachment>, CliError> {
    Ok(current(dir)?.filter(|attachment| {
        attachment.policy.updates == Some(fire_types::attachment::UpdatesPolicy::Managed)
    }))
}

/// `SETTING_MANAGED` (47, D-F19-19): a setting the attachment holds is the controller's to
/// set through its policy, and a person changes the policy or detaches instead.
pub(crate) fn setting_managed(setting: &str, attachment: &Attachment) -> CliError {
    conflict(
        "SETTING_MANAGED",
        format!(
            "{setting} is held by {}'s policy on this machine: `fire attach --change` changes the \
             policy, and `fire detach` gives the setting back",
            attachment.controller.name
        ),
    )
}

/// The attachment when it states the sharing switch (D-F19-19, D-F19-25).
pub(crate) fn holding_sharing(dir: &StateDir) -> Result<Option<Attachment>, CliError> {
    Ok(current(dir)?.filter(|attachment| attachment.policy.share_results.is_some()))
}

/// The attachment, when there is one.
pub(crate) fn current(dir: &StateDir) -> Result<Option<Attachment>, CliError> {
    Ok(fire_state::attachment::read(dir)?)
}

/// The public view of the root's attachment (D-F19-8), with the extra listener as `closed`
/// unless a server says otherwise.
pub(crate) fn view(dir: &StateDir) -> Result<AttachmentView, CliError> {
    Ok(AttachmentView::of(
        &config(dir)?,
        current(dir)?.as_ref(),
        None,
    ))
}

/// Writes the attachment and its log line.
fn record(
    dir: &StateDir,
    lock: &StateLock,
    attachment: &Attachment,
    op: AttachmentOp,
    by: ActedBy,
) -> Result<(), CliError> {
    fire_state::attachment::write(dir, lock, attachment)?;
    fire_state::attachment::append(
        dir,
        lock,
        &AttachmentLogLine::of(attachment, op, by, attachment.changed_at),
    )?;
    note(dir, lock, attachment, op, by);
    Ok(())
}

/// The act in the telemetry cursor (D-F19-24, D-F19-49): what was done, by which token, to which
/// attachment and revision — never a label, the controller's name or anything of the token. A
/// controller that reads the feed sees that its attachment changed, and reads the attachment for
/// the rest. The event is a note: an act that could not be noted still stands.
fn note(dir: &StateDir, lock: &StateLock, attachment: &Attachment, op: AttachmentOp, by: ActedBy) {
    let data = serde_json::json!({
        "op": op,
        "by": by,
        "attachment_id": attachment.attachment_id,
        "revision": attachment.revision,
        "attached": op != AttachmentOp::Detach,
    });
    if let serde_json::Value::Object(data) = data {
        let _ = fire_telemetry::events::note(
            dir,
            lock,
            fire_types::telemetry::TelemetryEventKind::Attachment,
            data,
        );
    }
}

/// Attaches the machine (D-F19-7): refused while attached, with `ALREADY_ATTACHED` — a second
/// controller detaches the first on purpose, never by accident. Returns the attachment and its
/// new controller token, which exists nowhere else.
pub(crate) fn attach(
    dir: &StateDir,
    lock: &StateLock,
    request: &AttachmentRequest,
    by: ActedBy,
) -> Result<(Attachment, SecretValue), CliError> {
    request.check().map_err(|problem| refused(&problem))?;
    if let Some(now) = current(dir)? {
        return Err(conflict(
            "ALREADY_ATTACHED",
            format!(
                "this machine is attached to {} already; `fire detach` ends that attachment \
                 first",
                now.controller.name
            ),
        ));
    }
    let token = mint()?;
    let now = Timestamp::now();
    let mut policy = request.policy.clone();
    normalise(&mut policy);
    let attachment = Attachment {
        schema_version: fire_types::SCHEMA_VERSION,
        attachment_id: AttachmentId::generate(),
        machine_id: machine_id(dir)?,
        controller: request.controller.clone(),
        labels: request.labels.clone(),
        policy,
        telemetry_to_controller: request.telemetry_to_controller.unwrap_or(true),
        listen_extra: request.listen_extra.clone(),
        controller_token_sha256: digest(token.expose()),
        attached_at: now,
        changed_at: now,
        changed_by: by,
        revision: 1,
        extra: std::collections::BTreeMap::new(),
    };
    if attachment.listen_extra.is_some() {
        crate::machine_key::ensure(dir, lock)?;
    }
    record(dir, lock, &attachment, AttachmentOp::Attach, by)?;
    Ok((attachment, token))
}

/// The licence restrictions sorted, each once: the order a request gave them in means nothing.
fn normalise(policy: &mut ControllerPolicy) {
    if let Some(licences) = &mut policy.licences {
        licences.restrictions.sort_unstable();
        licences.restrictions.dedup();
    }
}

/// The attachment, or `NOT_ATTACHED`.
fn attached(dir: &StateDir) -> Result<Attachment, CliError> {
    current(dir)?.ok_or_else(|| {
        conflict(
            "NOT_ATTACHED",
            "this machine is not attached to a controller",
        )
    })
}

/// Changes the attachment (D-F19-7): the fields given replace those fields, the policy's parts
/// given replace those parts and a part given as `null` goes back to the person's setting. The
/// revision rises by one and the change is recorded with who made it.
pub(crate) fn change(
    dir: &StateDir,
    lock: &StateLock,
    change: &AttachmentChange,
    by: ActedBy,
) -> Result<Attachment, CliError> {
    change.check().map_err(|problem| refused(&problem))?;
    let mut attachment = attached(dir)?;
    if let Some(controller) = &change.controller {
        attachment.controller.clone_from(controller);
    }
    if let Some(labels) = &change.labels {
        attachment.labels.clone_from(labels);
    }
    if let Some(policy) = &change.policy {
        attachment.policy = policy.applied_to(&attachment.policy);
        normalise(&mut attachment.policy);
    }
    if let Some(telemetry) = change.telemetry_to_controller {
        attachment.telemetry_to_controller = telemetry;
    }
    if let Some(extra) = &change.listen_extra {
        attachment.listen_extra.clone_from(extra);
    }
    attachment.changed_at = Timestamp::now();
    attachment.changed_by = by;
    attachment.revision += 1;
    // The key the extra listener's certificate is made from, on first need (D-F19-53).
    if attachment.listen_extra.is_some() {
        crate::machine_key::ensure(dir, lock)?;
    }
    record(dir, lock, &attachment, AttachmentOp::Change, by)?;
    Ok(attachment)
}

/// Rotates the controller token (D-F19-7): the old one ends with this write, the new one is
/// returned and exists nowhere else.
pub(crate) fn rotate(
    dir: &StateDir,
    lock: &StateLock,
    by: ActedBy,
) -> Result<(Attachment, SecretValue), CliError> {
    let mut attachment = attached(dir)?;
    let token = mint()?;
    attachment.controller_token_sha256 = digest(token.expose());
    attachment.changed_at = Timestamp::now();
    attachment.changed_by = by;
    attachment.revision += 1;
    record(dir, lock, &attachment, AttachmentOp::Rotate, by)?;
    Ok((attachment, token))
}

/// Detaches the machine (D-F19-26, D-F19-41): every data-plane key the controller token made is
/// revoked, the `detach` line is written, and then `attachment.json` — and with it the token's
/// digest — is removed. All under one held lock; the file goes last, so that a detach cut off
/// half-way is finished by detaching again. Not attached: `None`, and nothing is written.
pub(crate) fn detach(
    dir: &StateDir,
    lock: &StateLock,
    by: ActedBy,
) -> Result<Option<Attachment>, CliError> {
    let Some(mut attachment) = current(dir)? else {
        return Ok(None);
    };
    for key in revocable(dir, attachment.attachment_id)? {
        fire_router::keys::revoke(dir, lock, key)?;
    }
    attachment.changed_at = Timestamp::now();
    attachment.changed_by = by;
    fire_state::attachment::append(
        dir,
        lock,
        &AttachmentLogLine::of(&attachment, AttachmentOp::Detach, by, attachment.changed_at),
    )?;
    fire_state::attachment::remove(dir, lock)?;
    note(dir, lock, &attachment, AttachmentOp::Detach, by);
    Ok(Some(attachment))
}

/// The live keys the controller token of `attachment_id` made (`AR-F11-F19-1`).
pub(crate) fn revocable(
    dir: &StateDir,
    attachment_id: AttachmentId,
) -> Result<Vec<fire_types::KeyId>, CliError> {
    Ok(fire_router::keys::list(dir)?
        .into_iter()
        .filter(|key| {
            key.is_live()
                && key.made_by == Some(ActedBy::Controller)
                && key.attachment_id == Some(attachment_id)
        })
        .map(|key| key.key_id)
        .collect())
}

// ── the command line ─────────────────────────────────────────────────────────

/// The state root, which has to be there.
fn root(global: &GlobalArgs) -> Result<PathBuf, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        fire_state::Os::current(),
        &fire_state::ProcessEnv,
    )?;
    if !fire_state::inspect(&resolved.root)?.initialised {
        return Err(StateError::NotInitialised {
            root: resolved.root,
        }
        .into());
    }
    Ok(resolved.root)
}

/// The root's lock, or the refusal that says another process holds it and serves nothing for
/// this (exit 4, D-F19-10).
fn locked(root: &Path, purpose: &str) -> Result<crate::writer::Writer, CliError> {
    fire_state::layout::check_writable(root)?;
    crate::writer::acquire(root, purpose, build_info::VERSION)
        .map_err(|error| CliError::from(error).when_locked(BEFORE_OR_AFTER))
}

/// Who acts: the controller when its token file is given and matches, the admin token's holder
/// otherwise — whoever can write the state root holds that token.
fn acting(dir: &StateDir, token_file: Option<&Path>) -> Result<ActedBy, CliError> {
    let Some(file) = token_file else {
        return Ok(ActedBy::Admin);
    };
    let presented = read_token_file(file)?;
    let Some(attachment) = current(dir)? else {
        return Err(unauthorised());
    };
    if is_controller(&attachment, presented.expose()) {
        Ok(ActedBy::Controller)
    } else {
        Err(unauthorised())
    }
}

/// The controller token from the file the controller keeps it in.
pub(crate) fn read_token_file(file: &Path) -> Result<SecretValue, CliError> {
    let text = std::fs::read_to_string(file).map_err(|error| {
        CliError::usage(format!(
            "the controller token file {} cannot be read: {error}",
            file.display()
        ))
    })?;
    Ok(SecretValue::new(text.trim()))
}

/// The new file a controller token is written to (D-F19-5, D-F19-36): created new — an existing
/// file is a usage error and nothing is changed — and its owner's alone before a byte is written.
pub(crate) struct TokenFile {
    path: PathBuf,
    file: Option<File>,
}

impl TokenFile {
    /// Creates the empty file, owner-only.
    pub(crate) fn create(path: &Path) -> Result<Self, CliError> {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let file = options.open(path).map_err(|error| {
            if error.kind() == std::io::ErrorKind::AlreadyExists {
                CliError::usage(format!(
                    "{} exists: a controller token is written only into a new file. Nothing \
                     was changed",
                    path.display()
                ))
            } else {
                CliError::usage(format!(
                    "the controller token file {} cannot be created: {error}. Nothing was \
                     changed",
                    path.display()
                ))
            }
        })?;
        let made = Self {
            path: path.to_path_buf(),
            file: Some(file),
        };
        // On Windows the list a user root's folder is given (D-F01-36), before the token is in it.
        #[cfg(windows)]
        fire_state::AccessGuard::make(&fire_engines::confine::UserRootAccess, path).map_err(
            |error| {
                CliError::usage(format!(
                    "the controller token file {} cannot be made its owner's alone: {error}. \
                     Nothing was changed",
                    path.display()
                ))
            },
        )?;
        Ok(made)
    }

    /// Writes the token into the file and keeps it.
    pub(crate) fn fill(mut self, token: &SecretValue) -> Result<(), CliError> {
        let written = self.file.take().map_or(Ok(()), |mut file| {
            file.write_all(token.expose().as_bytes())
                .and_then(|()| file.write_all(b"\n"))
                .and_then(|()| file.sync_all())
        });
        let path = std::mem::take(&mut self.path);
        written.map_err(|error| CliError {
            code: ExitCode::Failed,
            message: format!(
                "the controller token could not be written to {}: {error}",
                path.display()
            ),
            holder_pid: None,
            reason: None,
        })
    }
}

impl Drop for TokenFile {
    /// A file that was never filled is removed: the command failed and changed nothing.
    fn drop(&mut self) {
        if self.file.take().is_some() && !self.path.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// `fire attach …`.
pub(crate) fn run(global: &GlobalArgs, args: &AttachArgs) -> Result<Report, CliError> {
    if args.headless && !args.yes && !args.change && !args.rotate_token {
        return Err(CliError::usage(
            "--headless asks nobody, so attaching needs --yes with it",
        ));
    }
    let root = root(global)?;
    let dir = StateDir::new(&root);
    if args.rotate_token {
        return rotate_command(&root, &dir, args);
    }
    if args.change {
        return change_command(&root, &dir, args);
    }
    let request = request_of(args)?;
    request.check().map_err(|problem| refused(&problem))?;
    // The file is made before anything else, so that a file that exists changes nothing.
    let out = args
        .controller_token_out
        .as_deref()
        .map(TokenFile::create)
        .transpose()?;
    if !args.yes && !Asker::Terminal.agrees(&summary(&request), &request.controller.name) {
        return Err(CliError::usage(
            "nothing was attached: nobody agreed. In a script, --yes answers for whoever runs it",
        ));
    }
    // While `fire serve` holds the root, the server attaches (D-F19-10).
    if let Some(server) = crate::served::of_root(&root, FEATURE) {
        let body = serde_json::to_value(&request).unwrap_or_default();
        let (_, answer) = server.post("/fire/v1/attachment", Some(&body), true)?;
        let attached: Attached = from_answer(answer)?;
        let token = SecretValue::new(attached.controller_token.as_deref().unwrap_or_default());
        return shown(attached.attachment, &token, out);
    }
    let lock = locked(&root, "attach")?;
    let (attachment, token) = attach(&dir, &lock, &request, ActedBy::Admin)?;
    let view = AttachmentView::of(&config(&dir)?, Some(&attachment), None);
    shown(view, &token, out)
}

/// The feature a server names when it serves the attachment's routes.
const FEATURE: &str = "attachment";

/// A server's answer read as the document it is.
fn from_answer<T: serde::de::DeserializeOwned>(answer: serde_json::Value) -> Result<T, CliError> {
    serde_json::from_value(answer).map_err(|error| CliError {
        code: ExitCode::Failed,
        message: format!("the Fire server answered a document this command cannot read: {error}"),
        holder_pid: None,
        reason: None,
    })
}

/// The token a command run as the controller presents to the server: the file's, when given.
fn bearer(token_file: Option<&Path>) -> Result<Option<SecretValue>, CliError> {
    token_file.map(read_token_file).transpose()
}

/// The answer of an attach or a rotation: the token on a line of its own, or into the file.
pub(crate) fn shown(
    view: AttachmentView,
    token: &SecretValue,
    out: Option<TokenFile>,
) -> Result<Report, CliError> {
    let name = view
        .controller
        .as_ref()
        .map_or_else(String::new, |c| c.name.clone());
    let id = view
        .attachment_id
        .map(|id| id.to_string())
        .unwrap_or_default();
    let revision = view.revision.unwrap_or_default();
    let (document, text) = if let Some(out) = out {
        let path = out.path.display().to_string();
        out.fill(token)?;
        (
            Attached {
                attachment: view,
                controller_token: None,
            },
            format!(
                "Attached to {name} ({id}, revision {revision}). The controller token was \
                 written to {path}, and nowhere else: Fire keeps its digest, not the token."
            ),
        )
    } else {
        let text = format!(
            "Attached to {name} ({id}, revision {revision}).\n{}\nThis controller token is shown \
             once: Fire keeps its digest, not the token.",
            token.expose()
        );
        (
            Attached {
                attachment: view,
                controller_token: Some(token.expose().to_owned()),
            },
            text,
        )
    };
    Ok(Report::new(&document, text))
}

fn rotate_command(root: &Path, dir: &StateDir, args: &AttachArgs) -> Result<Report, CliError> {
    let out = args
        .controller_token_out
        .as_deref()
        .map(TokenFile::create)
        .transpose()?;
    let (attachment_revision, token, view) =
        if let Some(server) = crate::served::of_root(root, FEATURE) {
            let as_controller = bearer(args.controller_token_file.as_deref())?;
            let (_, answer) = server.post_as(
                "/fire/v1/attachment/controller-token",
                None,
                true,
                as_controller.as_ref(),
            )?;
            let rotated: ControllerToken = from_answer(answer)?;
            let view: AttachmentView = from_answer(server.get("/fire/v1/attachment")?)?;
            (
                view.revision.unwrap_or_default(),
                SecretValue::new(&rotated.controller_token),
                view,
            )
        } else {
            let lock = locked(root, "attach")?;
            let by = acting(dir, args.controller_token_file.as_deref())?;
            let (attachment, token) = rotate(dir, &lock, by)?;
            let view = AttachmentView::of(&config(dir)?, Some(&attachment), None);
            (attachment.revision, token, view)
        };
    if let Some(out) = out {
        let path = out.path.display().to_string();
        out.fill(&token)?;
        return Ok(Report::new(
            &serde_json::json!({ "attachment": view }),
            format!(
                "The controller token was rotated (revision {attachment_revision}): the old one \
                 has ended, and the new one was written to {path}."
            ),
        ));
    }
    let text = format!(
        "The controller token was rotated (revision {attachment_revision}): the old one has \
         ended.\n{}\nThis controller token is shown once: Fire keeps its digest, not the token.",
        token.expose()
    );
    Ok(Report::new(
        &ControllerToken {
            controller_token: token.expose().to_owned(),
        },
        text,
    ))
}

fn change_command(root: &Path, dir: &StateDir, args: &AttachArgs) -> Result<Report, CliError> {
    let change = change_of(args)?;
    change.check().map_err(|problem| refused(&problem))?;
    let view = if let Some(server) = crate::served::of_root(root, FEATURE) {
        let as_controller = bearer(args.controller_token_file.as_deref())?;
        let body = serde_json::to_value(&change).unwrap_or_default();
        let (_, answer) = server.post_as(
            "/fire/v1/attachment/change",
            Some(&body),
            false,
            as_controller.as_ref(),
        )?;
        from_answer::<AttachmentView>(answer)?
    } else {
        let lock = locked(root, "attach")?;
        let by = acting(dir, args.controller_token_file.as_deref())?;
        let attachment = change_fn(dir, &lock, &change, by)?;
        AttachmentView::of(&config(dir)?, Some(&attachment), None)
    };
    let text = format!(
        "The attachment was changed (revision {}, by {}).\n{}",
        view.revision.unwrap_or_default(),
        view.changed_by.map_or("", ActedBy::as_str),
        view_text(&view)
    );
    Ok(Report::new(&view, text))
}

// `change` is the act; the command's own function is named for the flag.
use change as change_fn;

/// `fire detach`.
pub(crate) fn detach_command(
    global: &GlobalArgs,
    token_file: Option<&Path>,
) -> Result<Report, CliError> {
    let root = root(global)?;
    let dir = StateDir::new(&root);
    let before = current(&dir)?.map(|attachment| attachment.controller.name);
    let view = if let Some(server) = crate::served::of_root(&root, FEATURE) {
        let as_controller = bearer(token_file)?;
        let (_, answer) = server.post_as(
            "/fire/v1/attachment/detach",
            None,
            false,
            as_controller.as_ref(),
        )?;
        from_answer::<AttachmentView>(answer)?
    } else {
        let lock = locked(&root, "detach")?;
        let by = match token_file {
            Some(file) if current(&dir)?.is_some() => acting(&dir, Some(file))?,
            _ => ActedBy::Admin,
        };
        detach(&dir, &lock, by)?;
        AttachmentView::of(&config(&dir)?, None, None)
    };
    let text = match before {
        Some(name) => format!(
            "Detached from {name}. Its token and the keys it made no longer work; Fire keeps \
             serving on this machine, and its settings are the person's again."
        ),
        None => "Not attached.".to_owned(),
    };
    Ok(Report::new(&view, text))
}

/// `fire attachment [show|log]`: reads, takes no lock.
pub(crate) fn show(
    global: &GlobalArgs,
    command: Option<&AttachmentCommand>,
) -> Result<Report, CliError> {
    let root = root(global)?;
    let dir = StateDir::new(&root);
    match command.unwrap_or(&AttachmentCommand::Show) {
        AttachmentCommand::Show => {
            let view = view(&dir)?;
            let text = view_text(&view);
            Ok(Report::new(&view, text))
        }
        AttachmentCommand::Log => {
            let lines = fire_state::attachment::lines(&dir)?;
            let mut text = String::new();
            for line in &lines {
                let _ = writeln!(
                    text,
                    "{}  {:<7} by {:<10} {}  revision {}  {}",
                    line.at,
                    op_word(line.op),
                    line.by.as_str(),
                    line.attachment_id,
                    line.revision,
                    line.controller.name
                );
            }
            if lines.is_empty() {
                text.push_str("This machine was never attached to a controller.");
            }
            Ok(Report::new(
                &serde_json::json!({ "lines": lines }),
                text.trim_end().to_owned(),
            ))
        }
    }
}

const fn op_word(op: AttachmentOp) -> &'static str {
    match op {
        AttachmentOp::Attach => "attach",
        AttachmentOp::Change => "change",
        AttachmentOp::Rotate => "rotate",
        AttachmentOp::Detach => "detach",
    }
}

// ── the flags ────────────────────────────────────────────────────────────────

/// The request the flags, or the `--request` document, make.
fn request_of(args: &AttachArgs) -> Result<AttachmentRequest, CliError> {
    if let Some(file) = &args.request {
        return request_from_file(file);
    }
    let Some(name) = &args.name else {
        return Err(CliError::usage(
            "attaching needs --name <controller> or --request <file>",
        ));
    };
    Ok(AttachmentRequest {
        controller: Controller { name: name.clone() },
        labels: labels_of(&args.label)?,
        policy: policy_of(args)?,
        telemetry_to_controller: args.telemetry_to_controller.map(OnOff::on),
        listen_extra: listen_extra_of(args)?,
    })
}

/// The `AttachmentRequest` document a controller wrote into `file` (D-F19-10, D-F19-20).
pub(crate) fn request_from_file(file: &Path) -> Result<AttachmentRequest, CliError> {
    let text = std::fs::read_to_string(file).map_err(|error| {
        CliError::usage(format!(
            "the attachment request {} cannot be read: {error}",
            file.display()
        ))
    })?;
    let value: serde_json::Value = serde_json::from_str(&text).map_err(|error| CliError {
        reason: Some("BODY_INVALID"),
        ..CliError::usage(format!(
            "the attachment request {} is not JSON: {error}",
            file.display()
        ))
    })?;
    AttachmentRequest::read(value).map_err(|problem| refused(&problem))
}

/// The change the flags make.
fn change_of(args: &AttachArgs) -> Result<AttachmentChange, CliError> {
    let policy = policy_of(args)?;
    let mut parts = PolicyChange {
        risky_steps: policy.risky_steps.map(Some),
        reboot: policy.reboot.map(Some),
        updates: policy.updates.map(Some),
        licences: policy.licences.map(Some),
        share_results: policy.share_results.map(Some),
    };
    for part in &args.unset {
        match part {
            PolicyPart::RiskySteps => parts.risky_steps = Some(None),
            PolicyPart::Reboot => parts.reboot = Some(None),
            PolicyPart::Updates => parts.updates = Some(None),
            PolicyPart::Licences => parts.licences = Some(None),
            PolicyPart::ShareResults => parts.share_results = Some(None),
        }
    }
    let listen_extra = if args.no_listen_extra {
        Some(None)
    } else {
        listen_extra_of(args)?.map(Some)
    };
    Ok(AttachmentChange {
        controller: args.name.clone().map(|name| Controller { name }),
        labels: (!args.label.is_empty())
            .then(|| labels_of(&args.label))
            .transpose()?,
        policy: (parts != PolicyChange::default()).then_some(parts),
        telemetry_to_controller: args.telemetry_to_controller.map(OnOff::on),
        listen_extra,
    })
}

/// `--label key=value`, each key once.
fn labels_of(given: &[String]) -> Result<Labels, CliError> {
    let mut labels = Labels::new();
    for pair in given {
        let Some((key, value)) = pair.split_once('=') else {
            return Err(CliError::usage(format!(
                "--label takes key=value, not `{pair}`"
            )));
        };
        if labels.insert(key.to_owned(), value.to_owned()).is_some() {
            return Err(CliError::usage(format!("the label `{key}` is given twice")));
        }
    }
    Ok(labels)
}

/// The policy's parts the flags state.
fn policy_of(args: &AttachArgs) -> Result<ControllerPolicy, CliError> {
    Ok(ControllerPolicy {
        risky_steps: args.risky_steps.map(Into::into),
        reboot: args.reboot.map(Into::into),
        updates: args.updates.map(Into::into),
        licences: args
            .accept_licences
            .as_deref()
            .map(licences_of)
            .transpose()?,
        share_results: args.share_results.map(OnOff::on),
    })
}

/// `--accept-licences none|plain,non-commercial,revenue-capped,territorial` (D-F19-10).
pub(crate) fn licences_of(list: &str) -> Result<LicencePolicy, CliError> {
    if list.trim() == "none" {
        return Ok(LicencePolicy::none());
    }
    let mut policy = LicencePolicy::none();
    for word in list.split(',').map(str::trim) {
        match word {
            "plain" => policy.accept = true,
            "non-commercial" => policy.restrictions.push(Restriction::NonCommercial),
            "revenue-capped" => policy.restrictions.push(Restriction::RevenueCapped),
            "territorial" => policy.restrictions.push(Restriction::Territorial),
            other => {
                return Err(CliError::usage(format!(
                    "--accept-licences takes none, or a comma list of plain, non-commercial, \
                     revenue-capped and territorial; `{other}` is none of them"
                )));
            }
        }
    }
    policy.restrictions.sort_unstable();
    policy.restrictions.dedup();
    Ok(policy)
}

/// `--listen-extra <address>[:<port>]` and its host names.
fn listen_extra_of(args: &AttachArgs) -> Result<Option<ListenExtra>, CliError> {
    let Some(given) = &args.listen_extra else {
        if !args.listen_extra_hostname.is_empty() {
            return Err(CliError::usage(
                "--listen-extra-hostname needs --listen-extra",
            ));
        }
        return Ok(None);
    };
    let (address, port) = if let Ok(socket) = given.parse::<std::net::SocketAddr>() {
        (socket.ip(), Some(socket.port()))
    } else if let Ok(address) = given.parse::<std::net::IpAddr>() {
        (address, None)
    } else {
        return Err(CliError {
            reason: Some("EXTRA_ADDRESS_REFUSED"),
            ..CliError::usage(format!(
                "--listen-extra takes an IP address, with :<port> if wanted ([…]:<port> for \
                 IPv6), not `{given}`"
            ))
        });
    };
    Ok(Some(ListenExtra {
        address,
        port,
        hostnames: args.listen_extra_hostname.clone(),
    }))
}

// ── what a person is shown ───────────────────────────────────────────────────

/// What a person attaching in a terminal is shown (D-F19-10): what the controller will be able to
/// do — D-F19-6's table in sentences — the policy and the extra address.
pub(crate) fn summary(request: &AttachmentRequest) -> String {
    let name = &request.controller.name;
    let policy = &request.policy;
    let mut text = format!(
        "Attaching this machine to {name} gives {name} a token of its own. With it, {name} can:\n\
         - read what Fire shows: its status, runs, models, settings and the attachment;\n\
         - plan, approve, resume, cancel and undo setup runs, and make and revoke the keys of \
         the model endpoint;\n\
         - change its own policy and labels, rotate its token, and detach.\n"
    );
    if request.telemetry_to_controller.unwrap_or(true) {
        text.push_str(
            "- read the metrics and the telemetry feed: counts, timings and resource use, never \
             a prompt or an answer.\n",
        );
    }
    if policy.updates == Some(UpdatesPolicy::Managed) {
        let _ = writeln!(
            text,
            "- apply releases of Fire it hands over, which only it may then do; each is checked \
             as any release is, and never one older than this."
        );
    }
    let _ = writeln!(
        text,
        "Through Fire it can never run anything but a step of a reviewed recipe, install an older \
         Fire, or read what Fire never records.\n\nIts policy:"
    );
    let _ = writeln!(
        text,
        "  risky steps   {}",
        match policy.risky_steps {
            Some(RiskySteps::Auto) => {
                "approved without a click when a review would show them (a system prompt still \
                 asks in user scope)"
            }
            Some(RiskySteps::Ask) => "asked for each time",
            None => "your setting",
        }
    );
    let _ = writeln!(
        text,
        "  restarts      {}",
        match policy.reboot {
            Some(RebootPolicy::Ask) => "asked for",
            Some(RebootPolicy::Immediate) => "made by Fire when a step needs one",
            Some(RebootPolicy::Delegate) => "made by the controller, in its own window",
            None => "your setting",
        }
    );
    let _ = writeln!(
        text,
        "  updates       {}",
        match policy.updates {
            Some(UpdatesPolicy::Managed) => "applied by the controller only",
            Some(UpdatesPolicy::Person) | None => "your setting",
        }
    );
    let _ = writeln!(
        text,
        "  licences      {}",
        policy
            .licences
            .as_ref()
            .map_or_else(|| "none accepted for you".to_owned(), licences_word)
    );
    let _ = writeln!(
        text,
        "  sharing       {}",
        match policy.share_results {
            Some(true) => "anonymous results shared",
            Some(false) => "nothing shared",
            None => "your setting",
        }
    );
    if let Some(extra) = &request.listen_extra {
        let _ = writeln!(
            text,
            "\nThe model endpoint will also answer on {} over TLS, to a key, and nothing else \
             of Fire will.",
            extra.address
        );
    }
    text.push_str("\nYou can end this at any time with `fire detach`.");
    text
}

fn licences_word(licences: &LicencePolicy) -> String {
    let mut words = Vec::new();
    if licences.accept {
        words.push("plain licences accepted for you".to_owned());
    }
    for restriction in &licences.restrictions {
        words.push(format!("{restriction} allowed"));
    }
    if words.is_empty() {
        "none accepted for you".to_owned()
    } else {
        words.join(", ")
    }
}

/// How the person is asked.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Asker {
    /// At the terminal: standard input and standard error both one. Nobody there: no.
    Terminal,
    /// For tests: the answer, without a terminal.
    #[cfg(test)]
    Answer(bool),
}

impl Asker {
    /// Shows the summary and asks "Attach this machine to <name>? [y/N]".
    pub(crate) fn agrees(self, summary: &str, name: &str) -> bool {
        match self {
            Self::Terminal => {
                use std::io::IsTerminal;
                let stdin = std::io::stdin();
                let mut stderr = std::io::stderr();
                if !stdin.is_terminal() || !stderr.is_terminal() {
                    return false;
                }
                let _ = write!(stderr, "{summary}\n\nAttach this machine to {name}? [y/N] ");
                let _ = stderr.flush();
                let mut answer = String::new();
                stdin.read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes")
            }
            #[cfg(test)]
            Self::Answer(answer) => answer,
        }
    }
}

/// The view for a person.
pub(crate) fn view_text(view: &AttachmentView) -> String {
    let mut text = String::new();
    match (&view.controller, view.attached) {
        (Some(controller), true) => {
            let _ = writeln!(
                text,
                "Attached to {} since {} ({}, revision {}, last changed by {} at {}).",
                controller.name,
                view.attached_at.map(|t| t.to_string()).unwrap_or_default(),
                view.attachment_id
                    .map(|id| id.to_string())
                    .unwrap_or_default(),
                view.revision.unwrap_or_default(),
                view.changed_by.map_or("", ActedBy::as_str),
                view.changed_at.map(|t| t.to_string()).unwrap_or_default(),
            );
            if let Some(labels) = view.labels.as_ref().filter(|l| !l.is_empty()) {
                let pairs: Vec<String> = labels.iter().map(|(k, v)| format!("{k}={v}")).collect();
                let _ = writeln!(text, "Labels: {}", pairs.join(", "));
            }
        }
        _ => text.push_str("Not attached to a controller.\n"),
    }
    let source = |managed: bool| if managed { "attachment" } else { "settings" };
    let p = &view.policy;
    let _ = writeln!(text, "Policy in force:");
    let _ = writeln!(
        text,
        "  risky steps   {:<24} ({})",
        serde_word(&p.risky_steps.value),
        source(p.risky_steps.managed())
    );
    let _ = writeln!(
        text,
        "  restarts      {:<24} ({})",
        serde_word(&p.reboot.value),
        source(p.reboot.managed())
    );
    let _ = writeln!(
        text,
        "  updates       {:<24} ({})",
        serde_word(&p.updates.value),
        source(p.updates.managed())
    );
    let _ = writeln!(
        text,
        "  licences      {:<24} ({})",
        licences_word(&p.licences.value),
        source(p.licences.managed())
    );
    let _ = writeln!(
        text,
        "  sharing       {:<24} ({})",
        if p.share_results.value { "on" } else { "off" },
        source(p.share_results.managed())
    );
    if view.attached {
        let _ = writeln!(
            text,
            "Telemetry to the controller: {}",
            if view.telemetry_to_controller.unwrap_or(true) {
                "on"
            } else {
                "off"
            }
        );
        if let Some(extra) = &view.listen_extra {
            let _ = writeln!(
                text,
                "Extra address: {}{} ({})",
                extra.address,
                extra.port.map(|p| format!(":{p}")).unwrap_or_default(),
                serde_word(&extra.state)
            );
        }
    }
    text.trim_end().to_owned()
}

/// A value's word as it is written in files.
fn serde_word(value: &impl serde::Serialize) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn root() -> (tempfile::TempDir, StateDir) {
        let folder = tempfile::tempdir().unwrap();
        fire_state::init(
            folder.path(),
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::User,
                version: "0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
        )
        .unwrap();
        let dir = StateDir::new(folder.path());
        (folder, dir)
    }

    fn request(name: &str) -> AttachmentRequest {
        AttachmentRequest::read(json!({
            "controller": { "name": name },
            "labels": { "site": "north" },
            "policy": { "risky_steps": "auto", "reboot": "delegate" }
        }))
        .unwrap()
    }

    /// A-F19-2's one-shot half, and the log of D-F19-9: one attach, the digest only, the token
    /// once; a second attach is `ALREADY_ATTACHED`.
    #[test]
    fn an_attach_keeps_the_digest_and_a_second_is_refused() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let (attachment, token) = attach(&dir, &lock, &request("one"), ActedBy::Admin).unwrap();
        assert!(token.expose().starts_with("fire_ctl_"));
        assert_eq!(token.expose().len(), 9 + 64);
        assert_eq!(attachment.revision, 1);
        assert!(is_controller(&attachment, token.expose()));
        assert!(!is_controller(&attachment, "fire_ctl_00"));
        let on_disk = std::fs::read_to_string(folder.path().join("attachment.json")).unwrap();
        assert!(!on_disk.contains(token.expose()));
        assert!(on_disk.contains(attachment.controller_token_sha256.as_str()));

        let again = attach(&dir, &lock, &request("two"), ActedBy::Admin).unwrap_err();
        assert_eq!(again.code, ExitCode::Conflict);
        assert_eq!(again.reason, Some("ALREADY_ATTACHED"));
        assert_eq!(
            fire_state::attachment::lines(&dir).unwrap().len(),
            1,
            "a refused attach writes nothing"
        );
    }

    /// A-F19-6's one-shot half: who changed it, the revision, labels replaced, a `null` part
    /// back to the settings; a rotation ends the old token.
    #[test]
    fn a_change_and_a_rotation_record_who_and_raise_the_revision() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let (_, old) = attach(&dir, &lock, &request("c"), ActedBy::Admin).unwrap();
        let changed = change(
            &dir,
            &lock,
            &AttachmentChange::read(json!({
                "labels": { "pool": "a" },
                "policy": { "risky_steps": null }
            }))
            .unwrap(),
            ActedBy::Controller,
        )
        .unwrap();
        assert_eq!(changed.revision, 2);
        assert_eq!(changed.changed_by, ActedBy::Controller);
        assert_eq!(
            changed.labels,
            Labels::from([("pool".to_owned(), "a".to_owned())])
        );
        assert_eq!(changed.policy.risky_steps, None);
        assert_eq!(changed.policy.reboot, Some(RebootPolicy::Delegate));
        let view = view(&dir).unwrap();
        assert!(!view.policy.risky_steps.managed());
        assert!(view.policy.reboot.managed());

        let (rotated, new) = rotate(&dir, &lock, ActedBy::Admin).unwrap();
        assert_eq!(rotated.revision, 3);
        assert!(!is_controller(&rotated, old.expose()));
        assert!(is_controller(&rotated, new.expose()));
    }

    /// A-F19-20's one-shot half: the controller's keys are revoked and nobody else's; the log
    /// ends with `detach`; a second detach is the same state.
    #[test]
    fn a_detach_revokes_the_controllers_keys_and_is_the_same_twice() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let (attachment, _) = attach(&dir, &lock, &request("c"), ActedBy::Admin).unwrap();
        let person = fire_router::keys::create(&dir, &lock, "person").unwrap();
        let controllers = fire_router::keys::create(&dir, &lock, "consumer").unwrap();
        // The key as the controller's route makes it (`AR-F11-F19-1`).
        let mut store: fire_types::KeyStore = dir
            .read_json(&fire_state::RelPath::new("keys.json").unwrap())
            .unwrap()
            .unwrap();
        for key in &mut store.keys {
            if key.key_id == controllers.key_id {
                key.made_by = Some(ActedBy::Controller);
                key.attachment_id = Some(attachment.attachment_id);
            }
        }
        dir.write_json(
            &lock,
            &fire_state::RelPath::new("keys.json").unwrap(),
            &store,
            fire_state::Scrub::Secrets,
        )
        .unwrap();

        let detached = detach(&dir, &lock, ActedBy::Admin).unwrap().unwrap();
        assert_eq!(detached.attachment_id, attachment.attachment_id);
        let keys = fire_router::keys::list(&dir).unwrap();
        let live = |id| keys.iter().find(|k| k.key_id == id).unwrap().is_live();
        assert!(live(person.key_id));
        assert!(!live(controllers.key_id));
        assert_eq!(current(&dir).unwrap(), None);
        assert_eq!(detach(&dir, &lock, ActedBy::Admin).unwrap(), None);
        let ops: Vec<_> = fire_state::attachment::lines(&dir)
            .unwrap()
            .into_iter()
            .map(|l| l.op)
            .collect();
        assert_eq!(ops, [AttachmentOp::Attach, AttachmentOp::Detach]);
        let changed = change(
            &dir,
            &lock,
            &AttachmentChange::read(json!({ "labels": {} })).unwrap(),
            ActedBy::Admin,
        )
        .unwrap_err();
        assert_eq!(changed.reason, Some("NOT_ATTACHED"));
    }

    #[test]
    fn the_summary_says_what_the_controller_can_do_and_how_to_end_it() {
        let summary = summary(&request("Ops"));
        assert!(summary.contains("Attaching this machine to Ops"));
        assert!(summary.contains("reviewed recipe"));
        assert!(summary.contains("made by the controller"));
        assert!(summary.contains("fire detach"));
        assert!(Asker::Answer(true).agrees(&summary, "Ops"));
        assert!(!Asker::Answer(false).agrees(&summary, "Ops"));
    }

    #[test]
    fn licences_and_addresses_read_from_their_flags() {
        assert_eq!(licences_of("none").unwrap(), LicencePolicy::none());
        let listed = licences_of("territorial,plain,non-commercial").unwrap();
        assert!(listed.accept);
        assert_eq!(
            listed.restrictions,
            [Restriction::NonCommercial, Restriction::Territorial]
        );
        assert!(licences_of("all").is_err());
        assert_eq!(digest("x").as_str().len(), 64);
    }
}

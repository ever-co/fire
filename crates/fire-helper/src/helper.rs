// SPDX-License-Identifier: Apache-2.0
//! The helper: one request, the ten checks in their order, one effect, its ledger lines (spec
//! F04, D-F04-74 and D-F04-75).
//!
//! Nothing here believes the request. It reads the release itself, verifies it with the keys it
//! was given, resolves the one step itself from the verified copy and the values the recipe
//! allows, copies and hashes every artifact it runs, reads the machine itself, and only then
//! acts — through [`System`], which every test replaces with [`crate::FakeSystem`].

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use fire_kb::{Release, TrustedKeys};
use fire_recipe::{digest, read as read_recipe, resolve_step, step_class};
use fire_types::action::{ActionBody, Binding, ParamValue};
use fire_types::confine::firewall_rule_name;
use fire_types::helper::{HELPER_PROTOCOL, HelperOp, HelperRequest, LedgerEvent, LedgerLine};
use fire_types::kb::{ArtifactPin, BundleManifest, TrustLevel};
use fire_types::plan::BuiltinAction;
use fire_types::recipe::{
    OsSetting, Package, ParamType, Recipe, RefKind, RegistryHive, SettingValue,
};
use fire_types::undo::BeforeState;
use fire_types::{ActionCode, SafetyClass, StepKind};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::held::{HeldFile, Hold, TreeBounds, Way, WayError};
use crate::ledger::{Entry, Ledger};
use crate::system::{InstallerFormat, SettingRef, SysError, System};

/// The bounds of the helper's own mechanism. None says anything about a machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HelperLimits {
    /// The largest request the helper reads.
    pub request_bytes: u64,
    /// How long an installer may run before it is ended with everything it started.
    pub installer_timeout: Duration,
    /// The notice the system gives before a restart.
    pub restart_grace: Duration,
}

impl Default for HelperLimits {
    fn default() -> Self {
        Self {
            request_bytes: 1 << 16,
            installer_timeout: Duration::from_mins(30),
            restart_grace: Duration::from_secs(60),
        }
    }
}

/// How one invocation ended, for the binary's exit code (D-F04-74).
#[derive(Debug, Clone, PartialEq)]
pub enum Handled {
    /// The helper's lines are in the ledger; this is the last one.
    Written(Box<LedgerLine>),
    /// The request could not be read; nothing was written.
    Unreadable(String),
}

/// A refusal of one of the checks, before any effect.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Refusal {
    code: ActionCode,
    detail: String,
    class: Option<SafetyClass>,
}

fn refuse(code: ActionCode, detail: impl Into<String>) -> Refusal {
    Refusal {
        code,
        detail: detail.into(),
        class: None,
    }
}

/// What the checks left the effect to act on.
struct Checked {
    class: SafetyClass,
    body: ActionBody,
    /// The helper's own copy of each artifact the action runs, by pin id.
    copies: BTreeMap<String, PathBuf>,
    /// For `os/firewall`: the engine's program, as this machine names it.
    program: Option<PathBuf>,
    /// The state root's way, held from check 2 until the effect is made (D-F04-169).
    _root: Way,
    /// For `os/firewall`: the program the rule names, held with the way to it.
    held_program: Option<HeldFile>,
}

/// One helper, for one invocation.
pub struct Helper<'a, S: System> {
    /// The keys a release of a channel must be signed with: the ones compiled into the
    /// binary. A test passes the keys of the release it signed.
    pub keys: &'a dyn Fn(fire_types::Channel) -> TrustedKeys,
    /// The operating system.
    pub system: &'a mut S,
    /// The helper's folder.
    pub ledger: &'a Ledger,
    /// The account that asked, as the system names it (D-F04-76).
    pub user: String,
    /// Now, in seconds since the Unix epoch.
    pub now: i64,
    /// This build's version, for a release's `min_fire_version`.
    pub fire_version: &'a str,
    /// The helper's bounds.
    pub limits: HelperLimits,
    /// The lowest trust a release may be verified at (spec F04, D-F04-113). The binary sets
    /// `BuiltIn`, always; only the command's development stand-in of the operating system,
    /// whose every effect is a `FakeSystem` in a folder, sets `Development`.
    pub accept: TrustLevel,
}

impl<S: System> Helper<'_, S> {
    /// Reads the request at `path` and carries it out, or refuses it, writing every line to
    /// the ledger.
    pub fn handle(&mut self, path: &Path) -> Handled {
        let request = match read_request(path, self.limits.request_bytes) {
            Ok(request) => request,
            Err(why) => return Handled::Unreadable(why),
        };
        let written = match request.op {
            HelperOp::Apply | HelperOp::Restart => self.apply(&request),
            HelperOp::Inverse => self.inverse(&request),
        };
        match written {
            Ok(line) => Handled::Written(Box::new(line)),
            Err(error) => Handled::Unreadable(format!("the ledger could not be written: {error}")),
        }
    }

    fn entry(&self, request: &HelperRequest, line: LedgerEvent) -> Entry {
        Entry {
            user: self.user.clone(),
            root: request.state_root.clone(),
            run_id: request.run_id,
            journal_seq: request.journal_seq,
            op: request.op,
            line,
            step: request.step.clone(),
            class: None,
            before: None,
            appeared: Vec::new(),
            code: None,
            detail: None,
        }
    }

    fn refused(&self, request: &HelperRequest, refusal: Refusal) -> std::io::Result<LedgerLine> {
        let mut entry = self.entry(request, LedgerEvent::Refused);
        entry.class = refusal.class;
        entry.code = Some(refusal.code);
        entry.detail = Some(refusal.detail);
        self.ledger.append(entry)
    }

    /// Checks 1 to 8 (D-F04-75): the same for an apply and an inverse.
    fn check(&mut self, request: &HelperRequest) -> Result<Checked, Refusal> {
        // 1. The request reads, within its size, in this protocol.
        if request.protocol != HELPER_PROTOCOL {
            return Err(refuse(
                ActionCode::RecipeInvalid,
                format!("the request is of protocol {}", request.protocol),
            ));
        }
        // 2. The state root is a folder and nothing on its way is a link. Its way is held from
        // here until the effect is made, so what was checked is what is used (D-F04-169).
        // A firewall rule names a path after the check: its way is held against renaming. Every
        // other action only reads through the way (D-F04-169).
        let firewall = request.step.recipe.as_str() == BuiltinAction::Firewall.as_str();
        let hold = if firewall { Hold::Named } else { Hold::Read };
        let root = Way::open(Path::new(&request.state_root), hold)
            .map_err(|why| refuse(ActionCode::PathRefused, format!("the state root: {why}")))?;
        // The built-in firewall rule is no step of a recipe: its own checks (D-F10-68).
        if firewall {
            return firewall_checked(request, root);
        }
        // 3. The release, verified here, from the bytes on disk, with the helper's own keys.
        let release = self.release(&root, request.release)?;
        // 4. The recipe, read and checked from that copy; the step it names.
        let recipe = recipe_of(&release, request)?;
        let (variant, phase, id) = (
            request.step.variant.as_deref().unwrap_or_default(),
            request
                .step
                .phase
                .ok_or_else(|| refuse(ActionCode::RecipeInvalid, "the request names no phase"))?,
            request.step.id.as_deref().unwrap_or_default(),
        );
        let step = fire_recipe::find_step(&recipe, variant, phase, id).ok_or_else(|| {
            refuse(
                ActionCode::RecipeInvalid,
                "the recipe has no such step in that variant and phase",
            )
        })?;
        if step.kind() != request.step.kind {
            return Err(refuse(
                ActionCode::RecipeInvalid,
                "the step is not of the kind the request says",
            ));
        }
        // 5. The class: the helper does nothing a person can do as themselves.
        let class = step_class(step, &recipe.subject, &release)
            .map_err(|finding| refuse(finding.code, finding.detail))?;
        if class < SafetyClass::S3 {
            return Err(Refusal {
                code: ActionCode::ClassNotAllowed,
                detail: format!(
                    "the step is of class {}, which needs no administrator",
                    class.as_str()
                ),
                class: Some(class),
            });
        }
        if (request.op == HelperOp::Restart) != (step.kind() == StepKind::Reboot) {
            return Err(refuse(
                ActionCode::RecipeInvalid,
                "a restart is asked for a `reboot` step, and for nothing else",
            ));
        }
        let with_class = |refusal: Refusal| Refusal {
            class: Some(class),
            ..refusal
        };
        // 6. The values: each one the recipe allows.
        allowed(&recipe, &release, &request.bindings).map_err(with_class)?;
        // 7. The action: resolved here, and compared with what Fire resolved.
        let action = resolve_step(
            &recipe,
            variant,
            phase,
            id,
            &request.bindings,
            &release,
            request.n,
        )
        .map_err(|finding| with_class(refuse(finding.code, finding.detail)))?;
        let own = digest(std::slice::from_ref(&action));
        if own != request.action_sha256 {
            return Err(with_class(refuse(
                ActionCode::ActionsChanged,
                "the action the helper resolved is not the one it was asked for",
            )));
        }
        // 8. The artifacts: copied into the helper's own folder, and the copy is checked.
        let mut copies = BTreeMap::new();
        if let ActionBody::Installer { pin, .. } = action.body() {
            let copy = self.copy(&root, request, pin).map_err(with_class)?;
            copies.insert(pin.id.clone(), copy);
        }
        Ok(Checked {
            class,
            body: action.body().clone(),
            copies,
            program: None,
            _root: root,
            held_program: None,
        })
    }

    /// Reads and verifies release `number` of the state root held by `root`: every file read
    /// once, within its bound, through the held way, into memory (D-F04-75 check 3, D-F04-169).
    fn release(&self, root: &Way, number: u64) -> Result<Arc<Release>, Refusal> {
        let not_verified = |why: String| refuse(ActionCode::ReleaseNotVerified, why);
        let folder = root
            .folder(&Path::new("kb").join("releases").join(number.to_string()))
            .map_err(|why| not_verified(why.into()))?;
        let limits = fire_kb::Limits::default();
        let mut files = folder
            .read_tree(TreeBounds {
                file_bytes: limits.max_file_bytes,
                total_bytes: limits.max_unpacked_bytes,
                entries: limits.max_entries,
            })
            .map_err(|why| not_verified(why.into()))?;
        let manifest_bytes = files.remove("manifest.json").ok_or_else(|| {
            not_verified("the manifest could not be read: it is not there".to_owned())
        })?;
        let signature = files
            .remove("manifest.json.minisig")
            .and_then(|bytes| String::from_utf8(bytes).ok());
        let manifest: BundleManifest = serde_json::from_slice(&manifest_bytes)
            .map_err(|error| not_verified(format!("the manifest does not read: {error}")))?;
        let floor = self
            .ledger
            .floor(manifest.channel)
            .map_err(|error| not_verified(format!("the floor could not be read: {error}")))?;
        let verified = fire_kb::verify(fire_kb::Request {
            manifest_bytes: &manifest_bytes,
            signature_text: signature.as_deref(),
            keys: &(self.keys)(manifest.channel),
            channel: manifest.channel,
            now: self.now,
            floor,
            fire_version: self.fire_version,
            content: fire_kb::Content::Files(files),
            limits: fire_kb::Limits::default(),
        })
        .map_err(|reason| not_verified(reason.to_string()))?;
        let accepted = match self.accept {
            TrustLevel::BuiltIn => verified.trust == TrustLevel::BuiltIn,
            TrustLevel::Development => true,
        };
        if !accepted {
            return Err(not_verified(
                "the release is trusted for development only, which never reaches an elevated step"
                    .to_owned(),
            ));
        }
        let release = Release::load(
            verified.manifest.clone(),
            verified.manifest_sha256.clone(),
            &verified.files,
        )
        .map_err(|error| not_verified(error.to_string()))?;
        self.ledger
            .raise(verified.manifest.channel, verified.manifest.release)
            .map_err(|error| not_verified(format!("the floor could not be written: {error}")))?;
        Ok(release)
    }

    /// Copies one stored artifact, through the held way and within its pin's size, into the
    /// helper's work folder, and checks the copy against its pin. The copy is what runs.
    fn copy(
        &self,
        root: &Way,
        request: &HelperRequest,
        pin: &ArtifactPin,
    ) -> Result<PathBuf, Refusal> {
        let stored = request.artifacts.get(&pin.id).ok_or_else(|| {
            refuse(
                ActionCode::ParamUnresolved,
                format!("the request names no stored file for `{}`", pin.id),
            )
        })?;
        let relative = relative_path(stored).map_err(|why| refuse(ActionCode::PathRefused, why))?;
        let source = root.file(&relative).map_err(|why| match why {
            WayError::Missing(why) => refuse(ActionCode::WriteFailed, why),
            WayError::Refused(why) => refuse(ActionCode::PathRefused, why),
        })?;
        let work = self
            .ledger
            .dir()
            .join("work")
            .join(format!("{}-{}", request.run_id, request.journal_seq));
        let _ = fire_state::atomic::remove_folder(&work);
        fs::create_dir_all(&work)
            .map_err(|error| refuse(ActionCode::WriteFailed, error.to_string()))?;
        let copy = work.join(format!(
            "installer.{}",
            pin.format.as_deref().unwrap_or("bin")
        ));
        let write_failed =
            |error: std::io::Error| refuse(ActionCode::WriteFailed, error.to_string());
        // At most one byte more than the pin states is copied: a larger file is refused below.
        let mut out = fs::File::create(&copy).map_err(write_failed)?;
        let reader = source.reader().map_err(write_failed)?;
        std::io::copy(&mut reader.take(pin.bytes.saturating_add(1)), &mut out)
            .map_err(write_failed)?;
        out.sync_all().map_err(write_failed)?;
        drop(out);
        drop(source);
        // The copy is measured and hashed: it is what runs.
        let (size, digest) = measure(&copy).map_err(write_failed)?;
        if size != pin.bytes {
            return Err(refuse(
                ActionCode::SizeMismatch,
                format!("the copy of `{}` is not the size its pin states", pin.id),
            ));
        }
        if digest != pin.sha256 {
            return Err(refuse(
                ActionCode::DigestMismatch,
                format!("the copy of `{}` is not the content its pin states", pin.id),
            ));
        }
        Ok(copy)
    }

    fn apply(&mut self, request: &HelperRequest) -> std::io::Result<LedgerLine> {
        let checked = match self.check(request) {
            Ok(checked) => checked,
            Err(refusal) => return self.refused(request, refusal),
        };
        let result = self.carry(request, &checked);
        // The installer that just ran may still be held a moment by another process looking
        // at it; `remove_folder` waits for that on Windows.
        let _ = fire_state::atomic::remove_folder(
            &self
                .ledger
                .dir()
                .join("work")
                .join(format!("{}-{}", request.run_id, request.journal_seq)),
        );
        result
    }

    /// Checks 9 and 10, then the effect and its line.
    fn carry(&mut self, request: &HelperRequest, checked: &Checked) -> std::io::Result<LedgerLine> {
        // 9. The machine, read again here, is what Fire recorded.
        let before = match before_of(&*self.system, &checked.body, &self.user) {
            Ok(before) => before,
            Err(error) => {
                return self.refused(
                    request,
                    Refusal {
                        code: ActionCode::CheckFailed,
                        detail: error.to_string(),
                        class: Some(checked.class),
                    },
                );
            }
        };
        if before != request.before {
            return self.refused(
                request,
                Refusal {
                    code: ActionCode::BeforeChanged,
                    detail: "the machine is not as Fire read it before asking".to_owned(),
                    class: Some(checked.class),
                },
            );
        }
        // A rule of that name for another program is not Fire's to replace (D-F10-68).
        if matches!(checked.body, ActionBody::Firewall { .. })
            && before.as_ref().and_then(|before| before.existed) != Some(false)
        {
            return self.refused(
                request,
                Refusal {
                    code: ActionCode::DestExists,
                    detail: "a firewall rule of that name is there already".to_owned(),
                    class: Some(checked.class),
                },
            );
        }
        // Fire installs, upgrades and downgrades nothing it did not put there (D-F04-81).
        if let ActionBody::Pkg { packages, .. } = &checked.body
            && let Some(name) = elsewhere(before.as_ref(), packages)
        {
            return self.refused(
                request,
                Refusal {
                    code: ActionCode::DestExists,
                    detail: format!("`{name}` is installed at another version"),
                    class: Some(checked.class),
                },
            );
        }
        // 10. The intent, then the effect, then how it ended.
        let mut intent = self.entry(request, LedgerEvent::Intent);
        intent.class = Some(checked.class);
        intent.before.clone_from(&before);
        self.ledger.append(intent)?;
        let (line, appeared, code, detail) = self.effect(checked);
        let mut end = self.entry(request, line);
        end.class = Some(checked.class);
        end.before = before;
        end.appeared = appeared;
        end.code = code;
        end.detail = detail;
        self.ledger.append(end)
    }

    #[allow(clippy::type_complexity, clippy::too_many_lines)] // One arm per kind.
    fn effect(
        &mut self,
        checked: &Checked,
    ) -> (
        LedgerEvent,
        Vec<Package>,
        Option<ActionCode>,
        Option<String>,
    ) {
        let failed = |code: ActionCode, error: &dyn std::fmt::Display| {
            (
                LedgerEvent::Failed,
                Vec::new(),
                Some(code),
                Some(error.to_string()),
            )
        };
        match &checked.body {
            ActionBody::Pkg { manager, packages } => {
                let before = match self.system.installed_all(*manager) {
                    Ok(before) => before,
                    Err(error) => return failed(ActionCode::ExitUnexpected, &error),
                };
                if let Err(error) = self.system.install(*manager, packages) {
                    return failed(ActionCode::ExitUnexpected, &error);
                }
                let appeared = self
                    .system
                    .installed_all(*manager)
                    .map(|after| added(&before, &after))
                    .unwrap_or_default();
                (LedgerEvent::Done, appeared, None, None)
            }
            ActionBody::Installer {
                pin,
                args,
                exit_codes,
            } => {
                let Some(format) = pin.format.as_deref().and_then(InstallerFormat::of) else {
                    return failed(ActionCode::StepKindNotBuilt, &"an installer of this format");
                };
                let Some(copy) = checked.copies.get(&pin.id) else {
                    return failed(ActionCode::WriteFailed, &"the installer was not copied");
                };
                let manager = format
                    .is_package()
                    .then(|| self.system.file_manager(format).ok())
                    .flatten();
                let before = manager
                    .and_then(|manager| self.system.installed_all(manager).ok())
                    .unwrap_or_default();
                let exit = match self.system.run_installer(
                    copy,
                    format,
                    args,
                    self.limits.installer_timeout,
                ) {
                    Ok(exit) => i64::from(exit),
                    Err(SysError::TimedOut) => {
                        return failed(ActionCode::RunTimeout, &SysError::TimedOut);
                    }
                    Err(error) => return failed(ActionCode::ExitUnexpected, &error),
                };
                let appeared = manager
                    .and_then(|manager| self.system.installed_all(manager).ok())
                    .map(|after| added(&before, &after))
                    .unwrap_or_default();
                if exit_codes.ok.contains(&exit) {
                    (LedgerEvent::Done, appeared, None, None)
                } else if exit_codes.reboot_required.contains(&exit) {
                    (
                        LedgerEvent::Done,
                        appeared,
                        None,
                        Some(RESTART_NEEDED.to_owned()),
                    )
                } else {
                    let retry = exit_codes.retry.contains(&exit);
                    (
                        LedgerEvent::Failed,
                        appeared,
                        Some(ActionCode::ExitUnexpected),
                        Some(format!(
                            "the installer ended with {exit}{}",
                            if retry { "; trying again may work" } else { "" }
                        )),
                    )
                }
            }
            ActionBody::OsSetting { .. } => {
                let done = match setting_of(&checked.body) {
                    Some(Change::Member(group)) => self.system.set_member(&group, &self.user, true),
                    // Only the account that asked lingers through it (D-F04-142).
                    Some(Change::Lingering(account)) if account == self.user => {
                        self.system.set_linger(&account, true)
                    }
                    Some(Change::Lingering(_)) => Err(SysError::NotHere(
                        "lingering for another account than the one that asked".to_owned(),
                    )),
                    Some(Change::Value(setting, Some(value))) => {
                        self.system.set_setting(&setting, &value)
                    }
                    Some(Change::Value(_, None)) => {
                        Err(SysError::NotHere("a setting with no value".to_owned()))
                    }
                    None => Err(SysError::NotHere("a setting of this kind".to_owned())),
                };
                match done {
                    Ok(()) => (LedgerEvent::Done, Vec::new(), None, None),
                    Err(error) => failed(ActionCode::WriteFailed, &error),
                }
            }
            ActionBody::Reboot { .. } => match self.system.restart(self.limits.restart_grace) {
                Ok(()) => (LedgerEvent::Done, Vec::new(), None, None),
                Err(error) => failed(ActionCode::ExitUnexpected, &error),
            },
            ActionBody::Firewall { program } => {
                let Some(path) = &checked.program else {
                    return failed(ActionCode::PathRefused, &"the program was not checked");
                };
                let name = firewall_rule_name(program);
                if let Err(error) = self.system.add_firewall_rule(&name, path) {
                    return failed(ActionCode::WriteFailed, &error);
                }
                // The folders above the state root were not held against renaming: the name
                // the rule was given must still lead to the program checked (D-F04-169).
                if checked
                    .held_program
                    .as_ref()
                    .is_some_and(|held| !held.still_named())
                {
                    let _ = self.system.remove_firewall_rule(&name);
                    return failed(
                        ActionCode::PathRefused,
                        &"the program's path led elsewhere while the rule was added; the rule was \
                          taken away",
                    );
                }
                (LedgerEvent::Done, Vec::new(), None, None)
            }
            _ => failed(
                ActionCode::StepKindNotBuilt,
                &"an action the helper does not carry out",
            ),
        }
    }

    fn inverse(&mut self, request: &HelperRequest) -> std::io::Result<LedgerLine> {
        let checked = match self.check(request) {
            Ok(checked) => checked,
            Err(refusal) => return self.refused(request, refusal),
        };
        let _ = fire_state::atomic::remove_folder(
            &self
                .ledger
                .dir()
                .join("work")
                .join(format!("{}-{}", request.run_id, request.journal_seq)),
        );
        let lines = self.ledger.about(&request.run_id, request.journal_seq)?;
        let class = checked.class;
        let ended = |helper: &Self, line: LedgerEvent, code: Option<ActionCode>, detail: &str| {
            let mut entry = helper.entry(request, line);
            entry.class = Some(class);
            entry.code = code;
            entry.detail = Some(detail.to_owned());
            helper.ledger.append(entry)
        };
        // Only what was done for this account and this state root is undone for them.
        if lines.iter().any(|line| {
            line.op == HelperOp::Apply
                && (line.user != self.user || line.root != request.state_root)
        }) {
            return ended(
                self,
                LedgerEvent::UndoFailed,
                Some(ActionCode::UndoFailed),
                "the effect was made for another account or another state root",
            );
        }
        let last_effect = lines.iter().rev().find(|line| {
            line.op == HelperOp::Apply
                && matches!(
                    line.line,
                    LedgerEvent::Intent | LedgerEvent::Done | LedgerEvent::Failed
                )
        });
        let Some(effect) = last_effect.cloned() else {
            return ended(
                self,
                LedgerEvent::Undone,
                None,
                "nothing was done, so nothing is undone",
            );
        };
        if lines
            .iter()
            .any(|line| line.seq > effect.seq && line.line == LedgerEvent::Undone)
        {
            return ended(self, LedgerEvent::Undone, None, "it was already undone");
        }
        // What was there before is the ledger's, never the request's.
        let before = lines
            .iter()
            .find(|line| line.line == LedgerEvent::Intent && line.seq <= effect.seq)
            .and_then(|line| line.before.clone());
        let undone = self.undo(&checked.body, before.as_ref(), &effect);
        match undone {
            Ok(()) => ended(self, LedgerEvent::Undone, None, "undone"),
            Err(error) => ended(
                self,
                LedgerEvent::UndoFailed,
                Some(ActionCode::UndoFailed),
                &error.to_string(),
            ),
        }
    }

    fn undo(
        &mut self,
        body: &ActionBody,
        before: Option<&BeforeState>,
        effect: &LedgerLine,
    ) -> Result<(), SysError> {
        match body {
            ActionBody::Pkg { manager, packages } => {
                let added = if effect.line == LedgerEvent::Done {
                    effect.appeared.clone()
                } else {
                    // The install was cut short: what it added is what was absent before and
                    // is there now at the pinned version.
                    absent_before(before, packages)
                };
                self.remove_added(*manager, &added)
            }
            ActionBody::Installer { pin, .. } => {
                let format = pin.format.as_deref().and_then(InstallerFormat::of);
                match format {
                    Some(format) if format.is_package() => {
                        let manager = self.system.file_manager(format)?;
                        self.remove_added(manager, &effect.appeared)
                    }
                    _ => Err(SysError::NotHere(
                        "an installer is undone by its variant's own steps, not by the helper"
                            .to_owned(),
                    )),
                }
            }
            ActionBody::OsSetting { .. } => {
                let existed = before.and_then(|before| before.existed).ok_or_else(|| {
                    SysError::Io("the ledger does not say what was there before".to_owned())
                })?;
                match setting_of(body) {
                    Some(Change::Member(group)) => {
                        self.system.set_member(&group, &self.user, existed)
                    }
                    Some(Change::Lingering(account)) => self.system.set_linger(&account, existed),
                    Some(Change::Value(setting, _)) => {
                        let previous = if existed {
                            before
                                .and_then(|before| before.value.as_ref())
                                .and_then(|value| serde_json::from_value(value.clone()).ok())
                        } else {
                            None
                        };
                        if existed && previous.is_none() {
                            return Err(SysError::Io(
                                "the ledger does not hold the value that was there".to_owned(),
                            ));
                        }
                        self.system.restore_setting(&setting, previous.as_ref())
                    }
                    None => Err(SysError::NotHere("a setting of this kind".to_owned())),
                }
            }
            // Only a rule that was not there before is taken away.
            ActionBody::Firewall { program } => match before.and_then(|before| before.existed) {
                Some(false) => self
                    .system
                    .remove_firewall_rule(&firewall_rule_name(program)),
                Some(true) => Ok(()),
                None => Err(SysError::Io(
                    "the ledger does not say whether the rule was there before".to_owned(),
                )),
            },
            // A restart has no inverse, and is not one.
            _ => Ok(()),
        }
    }

    /// Removes what an install added and is still at the version it added it at.
    fn remove_added(
        &mut self,
        manager: fire_types::recipe::PkgManager,
        added: &[Package],
    ) -> Result<(), SysError> {
        let names: Vec<String> = added.iter().map(|package| package.name.clone()).collect();
        let now = self.system.installed(manager, &names)?;
        let still: Vec<String> = added
            .iter()
            .filter(|package| {
                now.get(&package.name)
                    .and_then(Option::as_deref)
                    .is_some_and(|version| version == package.version)
            })
            .map(|package| package.name.clone())
            .collect();
        if still.is_empty() {
            return Ok(());
        }
        self.system.remove(manager, &still)
    }
}

/// What an installer's exit code said beside "it worked": the run waits for a restart.
pub const RESTART_NEEDED: &str = "restart_needed";

/// A setting an action changes, as the system layer takes it.
enum Change {
    /// The account that asked joins a group.
    Member(String),
    /// A setting gets a value. `None`: the step states none, and nothing is set.
    Value(SettingRef, Option<SettingValue>),
    /// The account's lingering is turned on (D-F04-142).
    Lingering(String),
}

fn setting_of(body: &ActionBody) -> Option<Change> {
    let ActionBody::OsSetting {
        setting,
        key,
        value,
        hive,
    } = body
    else {
        return None;
    };
    Some(match setting {
        OsSetting::GroupMember => Change::Member(key.clone()),
        OsSetting::Lingering => Change::Lingering(key.clone()),
        // The plan the step names is the value; there is one active plan.
        OsSetting::PowerPlan => Change::Value(
            SettingRef {
                setting: *setting,
                key: String::new(),
                hive: None,
            },
            Some(SettingValue::Text(key.clone())),
        ),
        _ => Change::Value(
            SettingRef {
                setting: *setting,
                key: key.clone(),
                hive: *hive,
            },
            value.clone(),
        ),
    })
}

/// Makes a setting of the person's own profile — class S2 — as the person, on `system` (spec
/// F04, D-F04-110). No helper, no ledger: the person's own process changes what is theirs.
pub fn set_personal(system: &mut dyn System, body: &ActionBody) -> Result<(), SysError> {
    match setting_of(body) {
        // Lingering is tried as the person first (D-F04-142): a policy that refuses it is the
        // system's answer, and the helper is then asked.
        Some(Change::Lingering(account)) => system.set_linger(&account, true),
        Some(Change::Value(setting, Some(value))) if setting.hive != Some(RegistryHive::Hklm) => {
            system.set_setting(&setting, &value)
        }
        _ => Err(SysError::NotHere(
            "a setting that is not of the person's own profile".to_owned(),
        )),
    }
}

/// Puts back a setting of the person's own profile as `before` says it was (spec F04,
/// D-F04-110): its value, or taken out when there was none. `setting` is the setting's word
/// as an undo record spells it; a registry value of the person's profile is under their hive.
pub fn restore_personal(
    system: &mut dyn System,
    setting: &str,
    key: &str,
    before: Option<&BeforeState>,
) -> Result<(), SysError> {
    let kind: OsSetting = serde_json::from_value(serde_json::Value::from(setting))
        .map_err(|_| SysError::NotHere(format!("a setting called `{setting}`")))?;
    // Lingering is put back as it was: off, when it was off before (D-F04-142).
    if kind == OsSetting::Lingering {
        let was = before.and_then(|before| before.existed).unwrap_or(false);
        return system.set_linger(key, was);
    }
    let hive = (kind == OsSetting::RegistryValue).then_some(RegistryHive::Hkcu);
    let existed = before.and_then(|before| before.existed).unwrap_or(false);
    let previous: Option<SettingValue> = if existed {
        before
            .and_then(|before| before.value.as_ref())
            .and_then(|value| serde_json::from_value(value.clone()).ok())
    } else {
        None
    };
    if existed && previous.is_none() {
        return Err(SysError::Io(
            "the undo record does not hold the value that was there".to_owned(),
        ));
    }
    system.restore_setting(
        &SettingRef {
            setting: kind,
            key: key.to_owned(),
            hive,
        },
        previous.as_ref(),
    )
}

/// What an action would change, read now: the `before` of its undo record (D-F04-74). Fire
/// calls it as the user before it asks; the helper calls it again before it acts. `None`: the
/// kind records none.
pub fn before_of(
    system: &dyn System,
    body: &ActionBody,
    account: &str,
) -> Result<Option<BeforeState>, SysError> {
    Ok(match body {
        ActionBody::Pkg { manager, packages } => {
            let names: Vec<String> = packages
                .iter()
                .map(|package| package.name.clone())
                .collect();
            let installed = system.installed(*manager, &names)?;
            let value: serde_json::Map<String, Value> = installed
                .into_iter()
                .map(|(name, version)| (name, version.map_or(Value::Null, Value::String)))
                .collect();
            Some(BeforeState {
                value: Some(Value::Object(value)),
                ..BeforeState::default()
            })
        }
        ActionBody::OsSetting { .. } => match setting_of(body) {
            Some(Change::Member(group)) => Some(BeforeState {
                existed: Some(system.member(&group, account)?),
                ..BeforeState::default()
            }),
            // Whether the account lingers now; a system that does not say is not guessed at.
            Some(Change::Lingering(account)) => Some(BeforeState {
                existed: Some(system.lingering(&account)?.ok_or_else(|| {
                    SysError::NotHere(
                        "whether the account keeps running after it signs out is not known"
                            .to_owned(),
                    )
                })?),
                ..BeforeState::default()
            }),
            Some(Change::Value(setting, _)) => {
                let now = system.setting(&setting)?;
                Some(BeforeState {
                    existed: Some(now.is_some()),
                    value: now.map(|value| json!(value)),
                    ..BeforeState::default()
                })
            }
            None => None,
        },
        ActionBody::Firewall { program } => {
            let rule = system.firewall_rule(&firewall_rule_name(program))?;
            Some(BeforeState {
                existed: Some(rule.is_some()),
                value: rule.map(Value::String),
                ..BeforeState::default()
            })
        }
        _ => None,
    })
}

/// The first package that is installed at another version than the one asked for.
fn elsewhere<'a>(before: Option<&BeforeState>, packages: &'a [Package]) -> Option<&'a str> {
    let installed = before?.value.as_ref()?.as_object()?;
    packages
        .iter()
        .find(|package| {
            installed
                .get(&package.name)
                .and_then(Value::as_str)
                .is_some_and(|version| version != package.version)
        })
        .map(|package| package.name.as_str())
}

/// The packages that were absent before.
fn absent_before(before: Option<&BeforeState>, packages: &[Package]) -> Vec<Package> {
    let installed = before
        .and_then(|before| before.value.as_ref())
        .and_then(Value::as_object);
    packages
        .iter()
        .filter(|package| {
            installed
                .is_some_and(|installed| installed.get(&package.name).is_none_or(Value::is_null))
        })
        .cloned()
        .collect()
}

/// What is installed after and was not before, with its version.
fn added(before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) -> Vec<Package> {
    after
        .iter()
        .filter(|(name, _)| !before.contains_key(*name))
        .map(|(name, version)| Package {
            name: name.clone(),
            version: version.clone(),
        })
        .collect()
}

/// Reads a request within its bound: through a way held from the volume's root, and at most one
/// byte more than the bound, so that a file that grows while it is read is still refused
/// (D-F04-169). Every reason it cannot be read is said, and nothing is written: there is no key
/// to write it under.
pub fn read_request(path: &Path, bound: u64) -> Result<HelperRequest, String> {
    let unreadable = |why: &dyn std::fmt::Display| format!("the request could not be read: {why}");
    let path = std::path::absolute(path).map_err(|error| unreadable(&error))?;
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(unreadable(&"the path names no file"));
    };
    let held = Way::open(folder, Hold::Read)
        .and_then(|way| way.file(Path::new(name)))
        .map_err(|why| unreadable(&why))?;
    let bytes = held
        .read(bound)
        .map_err(|error| unreadable(&error))?
        .ok_or_else(|| format!("the request is larger than {bound} bytes"))?;
    serde_json::from_slice(&bytes).map_err(|error| format!("the request does not read: {error}"))
}

/// The size of the file at `path` and the SHA-256 of its bytes, read in pieces.
fn measure(path: &Path) -> std::io::Result<(u64, String)> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut piece = vec![0_u8; 1 << 16];
    let mut size = 0_u64;
    loop {
        let read = file.read(&mut piece)?;
        if read == 0 {
            break;
        }
        hasher.update(&piece[..read]);
        size += read as u64;
    }
    Ok((size, hex(&hasher.finalize())))
}

fn recipe_of(release: &Release, request: &HelperRequest) -> Result<Recipe, Refusal> {
    let entry = release
        .recipe(request.step.recipe.as_str())
        .ok_or_else(|| {
            refuse(
                ActionCode::RecipeInvalid,
                format!("the release holds no recipe `{}`", request.step.recipe),
            )
        })?;
    let recipe = read_recipe(entry).map_err(|finding| refuse(finding.code, finding.detail))?;
    if let Some(finding) = fire_recipe::check(&recipe, release).into_iter().next() {
        return Err(refuse(finding.code, finding.detail));
    }
    Ok(recipe)
}

/// Check 6: every value is one its parameter allows (D-F04-75).
fn allowed(recipe: &Recipe, release: &Release, bindings: &[Binding]) -> Result<(), Refusal> {
    for binding in bindings {
        let out = |why: &str| {
            refuse(
                ActionCode::ParamOutOfRange,
                format!("`{}` {why}", binding.name),
            )
        };
        let param = recipe
            .params
            .get(&binding.name)
            .ok_or_else(|| out("names no parameter of the recipe"))?;
        let fits = match (&binding.value, param.kind, param.reference) {
            (ParamValue::Enum(value), ParamType::Enum, _) => param
                .values
                .as_ref()
                .is_some_and(|values| values.contains(value)),
            (ParamValue::Int(value), ParamType::Int, _) => param
                .range
                .is_some_and(|range| (range.min..=range.max).contains(value)),
            (ParamValue::Bool(_), ParamType::Bool, _) => true,
            (ParamValue::FirePath(path), ParamType::Ref, Some(RefKind::FirePath)) => {
                relative_path(path).is_ok()
            }
            (ParamValue::Artifact(id), ParamType::Ref, Some(RefKind::Artifact)) => {
                release.artifact(id.as_str()).is_some()
            }
            _ => false,
        };
        if !fits {
            return Err(out("holds a value its parameter does not allow"));
        }
    }
    Ok(())
}

/// A path relative to a root, with forward slashes, that stays under it.
fn relative_path(path: &str) -> Result<PathBuf, String> {
    let refused = || format!("`{path}` is not a path under the state root");
    if path.is_empty() || path.contains('\\') || path.contains(':') {
        return Err(refused());
    }
    let relative = PathBuf::from(path);
    if relative
        .components()
        .any(|part| !matches!(part, Component::Normal(_)))
    {
        return Err(refused());
    }
    Ok(relative)
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// What the helper checks of the built-in `os/firewall`, in place of checks 3 to 8 (spec F10,
/// D-F10-68): it is no step of a recipe, so there is no release to verify it against. The rule
/// it adds only blocks, and only a program of the person's own state root: the program must be
/// a file under `engines/`, reached through no link, ending `.exe`; the rule's name is the
/// helper's own, from the program; the action must be the one Fire resolved.
fn firewall_checked(request: &HelperRequest, root: Way) -> Result<Checked, Refusal> {
    let class = SafetyClass::S3;
    let with_class = |code: ActionCode, detail: String| Refusal {
        code,
        detail,
        class: Some(class),
    };
    if request.op == HelperOp::Restart {
        return Err(with_class(
            ActionCode::RecipeInvalid,
            "a restart is asked for a `reboot` step, and for nothing else".to_owned(),
        ));
    }
    let program = request.program.as_deref().ok_or_else(|| {
        with_class(
            ActionCode::RecipeInvalid,
            "the request names no program".to_owned(),
        )
    })?;
    // An inverse takes a rule away even when the program has gone since.
    let (path, held) = firewall_program(&root, program, request.op != HelperOp::Inverse)
        .map_err(|why| with_class(ActionCode::PathRefused, why))?;
    let action = fire_recipe::firewall_rule(program, request.n);
    if digest(std::slice::from_ref(&action)) != request.action_sha256 {
        return Err(with_class(
            ActionCode::ActionsChanged,
            "the action the helper resolved is not the one it was asked for".to_owned(),
        ));
    }
    Ok(Checked {
        class,
        body: action.body().clone(),
        copies: BTreeMap::new(),
        program: Some(path),
        _root: root,
        held_program: held,
    })
}

/// The program a firewall rule may name: a file under the state root's `engines/` folder,
/// reached through no link, whose name ends `.exe`. Its path as the system resolves it, and the
/// file held with the way to it until the rule is added (D-F04-169). `present`: it must be there
/// now; otherwise a program that has gone is named by its path, and only what is there of its
/// way is checked.
fn firewall_program(
    root: &Way,
    program: &str,
    present: bool,
) -> Result<(PathBuf, Option<HeldFile>), String> {
    let relative = relative_path(program)?;
    if relative.components().next() != Some(Component::Normal("engines".as_ref())) {
        return Err(format!("`{program}` is not under the engines' folder"));
    }
    let is_exe = relative
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("exe"));
    if !is_exe {
        return Err(format!("`{program}` is not a program file"));
    }
    match root.file(&relative) {
        Ok(held) => Ok((held.resolved(), Some(held))),
        Err(WayError::Missing(_)) if !present => Ok((root.path().join(&relative), None)),
        Err(WayError::Missing(why)) => Err(format!("`{program}` could not be read: {why}")),
        Err(WayError::Refused(why)) => Err(format!(
            "`{program}` is reached through a link, or is not a file: {why}"
        )),
    }
}

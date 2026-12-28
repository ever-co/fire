// SPDX-License-Identifier: Apache-2.0
//! `keep_as`: a `run` step whose working folder becomes a folder Fire keeps (spec F04,
//! D-F04-176).
//!
//! The program is started as any step's is, confined to its working folder (D-F04-91). When
//! it ends as `expect` says, that folder is given a record of what made it and a manifest of
//! what it holds, and is renamed to `keep_as`, whole or not at all. Nothing of it is a program.

use std::collections::BTreeMap;
use std::fs;
use std::time::Duration;

use fire_state::RelPath;
use fire_types::action::{Action, ActionBody};
use fire_types::recipe::RunExpect;
use fire_types::service::ResolvedValue;
use fire_types::{ActionCode, KbRef, Object, OwnedKind, OwnershipChange, PathKind, UndoAction};
use serde_json::{Value, json};

use super::unpack::{manifest_of, unpacked_around, write_folder_manifest};
use super::{End, Executor, Failure, Hands, Planned, Stopped, object, run};

/// The record a kept folder holds of what made it: the program by its path and its digest, and
/// the arguments and the environment it was started with, as the action states them.
pub(crate) const KEPT_RECORD: &str = ".fire-kept.json";

/// What a `run` step that keeps its folder is started with.
struct Kept<'a> {
    bin: &'a str,
    args: &'a [ResolvedValue],
    env: &'a BTreeMap<String, ResolvedValue>,
    timeout_s: Option<u32>,
    expect: Option<&'a RunExpect>,
    keep_as: &'a str,
}

impl<'a> Kept<'a> {
    fn of(body: &'a ActionBody) -> Option<Self> {
        match body {
            ActionBody::Run {
                bin,
                args,
                env,
                timeout_s,
                expect,
                keep_as: Some(keep_as),
            } => Some(Self {
                bin,
                args,
                env,
                timeout_s: *timeout_s,
                expect: expect.as_ref(),
                keep_as,
            }),
            _ => None,
        }
    }
}

fn failure(code: ActionCode, detail: impl Into<String>) -> Failure {
    Failure {
        code,
        detail: detail.into(),
        keep: false,
        untouched: false,
    }
}

impl Executor<'_> {
    /// A `run` step with `keep_as` (D-F04-176): in place when a folder at `keep_as` holds the
    /// record of the same program, by its digest, started with the same arguments and
    /// environment; `DEST_EXISTS` when anything else is there; otherwise the five writes, with
    /// the undo record `remove_path`, then the program, then the folder moved into place.
    pub(super) fn kept_run(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(kept) = Kept::of(action.body()) else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "not a `run` action that keeps its folder",
            ));
        };
        let kept = &kept;
        let root = self.setup.dir.root();
        let Ok(target) = RelPath::new(kept.keep_as).map(|path| path.under(root)) else {
            return Ok(End::failed(
                ActionCode::PathRefused,
                "the folder to keep is not one under the state root",
            ));
        };
        // The program's digest, from the manifest of the folder it was unpacked into: what
        // says the folder was made by this program and no other.
        let digest = unpacked_around(root, kept.bin).and_then(|(folder, file)| {
            let manifest = manifest_of(&root.join(&folder))?;
            manifest
                .files
                .into_iter()
                .find(|listed| listed.path == file)
                .map(|listed| listed.sha256)
        });
        let Some(digest) = digest else {
            return Ok(End::failed(
                ActionCode::PathRefused,
                "the program is not a file of an unpacked artifact",
            ));
        };
        let record = json!({
            "program": kept.bin,
            "program_sha256": digest.to_string(),
            "args": kept.args,
            "env": kept.env,
        });
        if fs::symlink_metadata(&target).is_ok() {
            let found = fs::read(target.join(KEPT_RECORD))
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok());
            return Ok(if found.as_ref() == Some(&record) {
                End::already(object(&[("dest", json!(kept.keep_as))]))
            } else {
                End::failed(
                    ActionCode::DestExists,
                    "the folder to keep exists and its record does not name this program and \
                     these arguments",
                )
            });
        }
        let texts = kept
            .args
            .iter()
            .map(|value| self.text(value))
            .collect::<Result<Vec<_>, _>>()
            .and_then(|args| {
                kept.env
                    .iter()
                    .map(|(name, value)| self.text(value).map(|text| (name.clone(), text)))
                    .collect::<Result<BTreeMap<_, _>, _>>()
                    .map(|env| (args, env))
            });
        let (args, env) = match texts {
            Ok(texts) => texts,
            Err(finding) => return Ok(End::failed(finding.code, finding.detail)),
        };
        let planned = Planned {
            inverse: UndoAction::RemovePath {
                path: kept.keep_as.to_owned(),
                kind: PathKind::Dir,
            },
            before: None,
            owned: (
                OwnedKind::Dir,
                kept.keep_as.to_owned(),
                OwnershipChange::Created,
            ),
        };
        let made_from = KbRef::from(kept.bin);
        self.effect(action, step, planned, hands, &mut |this, hands| {
            this.keep(
                kept,
                (&args, &env),
                (&made_from, &digest, &record),
                &target,
                step,
                hands,
            )
        })
    }

    /// Runs the program in its working folder, kept for the caller, and moves the folder into
    /// place with its record and its manifest once the program ended as `expect` says.
    fn keep(
        &self,
        kept: &Kept<'_>,
        (args, env): (&[String], &BTreeMap<String, String>),
        (made_from, digest, record): (&KbRef, &fire_types::kb::Sha256Hex, &Value),
        target: &std::path::Path,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<Object, Failure> {
        let place = run::Place {
            dir: self.setup.dir,
            lock: self.setup.lock,
            run: self.setup.run,
            step,
        };
        let scratch = RelPath::new(&run::scratch_of(&place))
            .map(|path| path.under(self.setup.dir.root()))
            .map_err(|_| {
                failure(
                    ActionCode::PathRefused,
                    "a path of the step is not one under the state root",
                )
            })?;
        let seconds = kept
            .timeout_s
            .unwrap_or(self.setup.limits.run_timeout_default_s);
        let ended = run::run(
            &place,
            &run::Program {
                bin: kept.bin,
                args: args.to_vec(),
                env: env.clone(),
                timeout: Duration::from_secs(u64::from(seconds)),
                expect: kept.expect,
                confine: run::Confine::Step,
                keep_folder: true,
                reads: Vec::new(),
                // What its values name, shared with the engines' account (spec F19, D-F19-80).
                handed: self.handed(kept.args, kept.env),
            },
            &self.setup.limits,
            hands.cancel,
        );
        let clean = || {
            let _ = fs::remove_dir_all(&scratch);
        };
        if let Some(code) = ended.code {
            clean();
            return Err(failure(code, ended.detail));
        }
        // The record and the manifest, then the folder whole into its place.
        let written = |error: std::io::Error| {
            failure(
                ActionCode::WriteFailed,
                format!("the kept folder could not be written: {}", error.kind()),
            )
        };
        let placed = serde_json::to_vec_pretty(record)
            .map_err(std::io::Error::other)
            .and_then(|bytes| fs::write(scratch.join(KEPT_RECORD), bytes))
            .and_then(|()| write_folder_manifest(&scratch, (made_from, digest), &[]))
            .and_then(|manifest| {
                target
                    .parent()
                    .map_or(Ok(()), fs::create_dir_all)
                    .and_then(|()| fs::rename(&scratch, target))
                    .map(|()| manifest)
            });
        let manifest = match placed {
            Ok(manifest) => manifest,
            Err(error) => {
                clean();
                return Err(written(error));
            }
        };
        let mut outputs = ended.outputs;
        for (name, value) in [
            ("dest", json!(kept.keep_as)),
            ("files", json!(manifest.files.len())),
            (
                "bytes",
                json!(manifest.files.iter().map(|file| file.bytes).sum::<u64>()),
            ),
        ] {
            outputs.insert(name.to_owned(), value);
        }
        Ok(outputs)
    }
}

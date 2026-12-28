// SPDX-License-Identifier: Apache-2.0
//! `py_env`: a Python environment, built by a tool in a folder of the step's and moved into
//! place with its record and its manifest (spec F04, D-F04-86, D-F04-163 … D-F04-166).
//!
//! The tool is started through the launcher as a `run` step's program is, confined as a build
//! (`Confine::Build`: a step's writes, and the network it fetches the lock's packages from).
//! The packages are the tool's to fetch and to check against the lock's hashes; Fire checks the
//! tool's program, hands it the lock the release ships, and accounts for what it built: every
//! file with its digest, the interpreter its one program, so that a start checks it as it
//! checks an unpacked engine's program (F10, D-F10-100).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_state::RelPath;
use fire_types::action::{Action, ActionBody, EnvRecord, PyEnvArg};
use fire_types::kb::ArtifactPin;
use fire_types::{ActionCode, KbRef, Object, OwnedKind, OwnershipChange, PathKind, UndoAction};
use serde_json::json;

use super::unpack::{self, manifest_of, write_folder_manifest};
use super::{End, Executor, Failure, Hands, Planned, Stopped, object, run, service::shipped};

/// The record a built environment names what it was built from in (D-F04-163).
pub(crate) const ENV_RECORD: &str = ".fire-env.json";

/// Where an environment's interpreter is, on this system (D-F04-163).
pub(crate) const fn interpreter() -> &'static str {
    if cfg!(windows) {
        "Scripts/python.exe"
    } else {
        "bin/python"
    }
}

/// What stands at an environment's place.
enum Standing {
    /// Nothing.
    Absent,
    /// An environment built from the same lock, tool and Python.
    Same,
    /// Something else, which is not Fire's to remove.
    Other,
}

fn standing(target: &Path, record: &EnvRecord) -> Standing {
    if fs::symlink_metadata(target).is_err() {
        return Standing::Absent;
    }
    let found = fs::read(target.join(ENV_RECORD))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<EnvRecord>(&bytes).ok());
    match found {
        Some(found)
            if found.lock == record.lock
                && found.lock_sha256 == record.lock_sha256
                && found.tool == record.tool
                && found.tool_sha256 == record.tool_sha256
                && found.python == record.python
                && found.interpreter == record.interpreter
                && found.interpreter_sha256 == record.interpreter_sha256 =>
        {
            Standing::Same
        }
        _ => Standing::Other,
    }
}

/// Whether anything under `folder` is a link (D-F04-165). A folder that cannot be read is
/// answered as holding one: what is not known is not taken for none.
#[cfg(test)]
fn holds_link(folder: &Path) -> bool {
    holds_link_but(folder, &BTreeMap::new())
}

/// Whether anything under `folder` is a link other than `kept`, each a path relative to `folder`
/// with forward slashes and the text it holds: the links an interpreter's archive brought, which
/// are the environment's own (D-F04-174). A link at one of their paths that holds other text is one
/// a tool made. A folder or a link that cannot be read is answered as holding one.
fn holds_link_but(folder: &Path, kept: &BTreeMap<String, PathBuf>) -> bool {
    fn walk(at: &Path, under: &str, kept: &BTreeMap<String, PathBuf>) -> bool {
        let Ok(entries) = fs::read_dir(at) else {
            return true;
        };
        for entry in entries {
            let Ok((kind, path, name)) = entry.and_then(|entry| {
                entry
                    .file_type()
                    .map(|kind| (kind, entry.path(), entry.file_name()))
            }) else {
                return true;
            };
            let Some(name) = name.to_str() else {
                return true;
            };
            let relative = if under.is_empty() {
                name.to_owned()
            } else {
                format!("{under}/{name}")
            };
            if kind.is_symlink() {
                if kept.get(&relative) != fs::read_link(&path).ok().as_ref() {
                    return true;
                }
            } else if kind.is_dir() && walk(&path, &relative, kept) {
                return true;
            }
        }
        false
    }
    walk(folder, "", kept)
}

/// Every link under `folder`, relative to it with forward slashes, with the text it holds: what
/// an interpreter's archive brought, read right after it was unpacked (D-F04-174). A link whose
/// text cannot be read is not listed, so it is not taken for the archive's.
fn links_in(folder: &Path) -> BTreeMap<String, PathBuf> {
    fn walk(at: &Path, under: &str, found: &mut BTreeMap<String, PathBuf>) {
        let Ok(entries) = fs::read_dir(at) else {
            return;
        };
        for entry in entries.flatten() {
            let (Ok(kind), Some(name)) = (
                entry.file_type(),
                entry.file_name().to_str().map(str::to_owned),
            ) else {
                continue;
            };
            let relative = if under.is_empty() {
                name
            } else {
                format!("{under}/{name}")
            };
            if kind.is_symlink() {
                if let Ok(text) = fs::read_link(entry.path()) {
                    found.insert(relative, text);
                }
            } else if kind.is_dir() {
                walk(&entry.path(), &relative, found);
            }
        }
    }
    let mut found = BTreeMap::new();
    walk(folder, "", &mut found);
    found
}

/// At a system root the tool runs as the engines' account, which cannot yet run an interpreter
/// Fire unpacked into the step's folder. A step that pins one is refused there before anything
/// is written, and the refusal says so, until the engines' account may read and run it. `None`:
/// no interpreter is pinned, or the root is one user's.
fn pinned_at_system_root(
    dir: &fire_state::StateDir,
    interpreter: Option<&fire_types::kb::ArtifactPin>,
    interpreter_bin: Option<&str>,
) -> Option<End> {
    let (Some(pin), Some(bin)) = (interpreter, interpreter_bin) else {
        return None;
    };
    system_root(dir).then(|| {
        End::failed(
            ActionCode::PathRefused,
            format!(
                "at a system install the engines' account cannot yet run the pinned interpreter \
                 `{bin}` of `{}` that Fire unpacks into the step's folder: a known gap; an \
                 install for one user builds this environment",
                pin.id
            ),
        )
    })
}

/// Whether `dir` is a root whose install record says `system`: there a step's tool runs as the
/// engines' account (spec F19, D-F19-69).
fn system_root(dir: &fire_state::StateDir) -> bool {
    fire_state::inspect(dir.root())
        .ok()
        .and_then(|inspection| inspection.install)
        .is_some_and(|install| install.scope == fire_types::InstallScope::System)
}

/// The environment's interpreter, relative to its folder: the one an interpreter's archive
/// holds, when the step pinned one (D-F04-174), or the one the tool makes (D-F04-163).
fn interpreter_of(record_bin: Option<&str>) -> &str {
    record_bin.unwrap_or(interpreter())
}

/// Steps 5 and 6 of D-F04-163: what the tool built holds an interpreter and no link; its
/// record and its manifest are written in it, and it is moved to `target`.
fn placed(
    built: &Path,
    target: &Path,
    record: &EnvRecord,
    (program, kept): (&str, &BTreeMap<String, PathBuf>),
) -> Result<fire_types::action::UnpackManifest, (ActionCode, String)> {
    let mut place = built.to_path_buf();
    place.extend(program.split('/'));
    let made = fs::symlink_metadata(&place).is_ok_and(|found| found.file_type().is_file());
    if !made {
        return Err((
            ActionCode::AssertFailed,
            "the environment holds no interpreter".to_owned(),
        ));
    }
    if holds_link_but(built, kept) {
        return Err((
            ActionCode::PathRefused,
            "the environment holds a link its interpreter's archive did not bring, and Fire \
             checks only files an environment holds itself"
                .to_owned(),
        ));
    }
    let written = |error: std::io::Error| (ActionCode::WriteFailed, error.kind().to_string());
    let manifest = serde_json::to_vec_pretty(record)
        .map_err(std::io::Error::other)
        .and_then(|bytes| fs::write(built.join(ENV_RECORD), bytes))
        .and_then(|()| {
            write_folder_manifest(built, (&record.lock, &record.lock_sha256), &[program])
        })
        .map_err(written)?;
    target
        .parent()
        .map_or(Ok(()), fs::create_dir_all)
        .and_then(|()| fs::rename(built, target))
        .map_err(written)?;
    Ok(manifest)
}

/// The interpreter an environment is built on (D-F04-174): its pin, its program inside the
/// environment's folder, and its archive in the store.
struct Base<'a> {
    pin: &'a ArtifactPin,
    bin: &'a str,
    archive: PathBuf,
}

/// The interpreter a step pins, with its SHA-256 and its archive in the store.
type Pinned<'a> = (&'a ArtifactPin, &'a str, fire_types::kb::Sha256Hex, PathBuf);

/// The tool's program in its unpacked folder's manifest: the one its runtime article names
/// (D-F04-173), which the manifest must mark a program, or else the folder's one program.
fn tool_program<'m>(
    manifest: &'m fire_types::action::UnpackManifest,
    named: Option<&str>,
) -> Result<&'m fire_types::action::UnpackedFile, End> {
    let programs: Vec<_> = manifest
        .files
        .iter()
        .filter(|file| file.executable)
        .filter(|file| named.is_none_or(|named| file.path == named))
        .collect();
    match programs.as_slice() {
        [program] => Ok(program),
        _ => Err(End::failed(
            ActionCode::PathRefused,
            match named {
                Some(named) => format!("the tool's folder marks no program `{named}`"),
                None => "the tool's folder does not hold exactly one program".to_owned(),
            },
        )),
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
    /// The interpreter's archive a step pins, from the store, which an earlier step fetched
    /// (D-F04-174). `None`: the step pins none. An archive the store does not hold is the
    /// action's end, `PARAM_UNRESOLVED`.
    fn pinned<'p>(
        &self,
        interpreter: Option<&'p ArtifactPin>,
        bin: Option<&'p str>,
    ) -> Result<Option<Pinned<'p>>, End> {
        let (Some(pin), Some(bin)) = (interpreter, bin) else {
            return Ok(None);
        };
        let (Ok(sha256), Some(stored)) = (
            pin.sha256.parse::<fire_types::kb::Sha256Hex>(),
            fire_store::path_of(self.setup.dir, pin),
        ) else {
            return Err(End::failed(
                ActionCode::ParamUnresolved,
                format!("the interpreter's archive `{}` is not in the store", pin.id),
            ));
        };
        Ok(Some((pin, bin, sha256, self.setup.dir.root().join(stored))))
    }

    /// A `py_env` action (D-F04-163): in place when the folder's record names the same lock,
    /// tool and Python; otherwise the five writes around the build, with `remove_path` of the
    /// folder as its inverse.
    pub(super) fn py_env(
        &mut self,
        action: &Action,
        body: &ActionBody,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let ActionBody::PyEnv {
            env,
            python,
            lock,
            tool,
            tool_folder,
            args,
            program: named,
            interpreter,
            interpreter_bin,
            dest,
        } = body
        else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "not a `py_env` action",
            ));
        };
        if let Some(refused) = pinned_at_system_root(
            self.setup.dir,
            interpreter.as_deref(),
            interpreter_bin.as_deref(),
        ) {
            return Ok(refused);
        }
        let (target, folder) = match (self.under(dest), self.under(tool_folder)) {
            (Ok(target), Ok(folder)) => (target, folder),
            (Err(end), _) | (_, Err(end)) => return Ok(end),
        };
        // The tool's program: the one file its unpacked folder marks as one.
        let Some(manifest) = manifest_of(&folder) else {
            return Ok(End::failed(
                ActionCode::ManifestMismatch,
                "the tool's folder holds no account of what was unpacked",
            ));
        };
        let program = match tool_program(&manifest, named.as_deref()) {
            Ok(program) => program.clone(),
            Err(end) => return Ok(end),
        };
        let Ok(lock_sha256) = lock.sha256.parse() else {
            return Ok(End::failed(
                ActionCode::RecipeInvalid,
                "the lock's pin states no SHA-256",
            ));
        };
        let pinned = match self.pinned(interpreter.as_deref(), interpreter_bin.as_deref()) {
            Ok(pinned) => pinned,
            Err(end) => return Ok(end),
        };
        let record = EnvRecord {
            env: env.clone(),
            lock: KbRef::from(lock.id.as_str()),
            lock_sha256,
            tool: KbRef::from(tool.id.as_str()),
            tool_sha256: program.sha256.clone(),
            python: python.clone(),
            interpreter: pinned
                .as_ref()
                .map(|(pin, ..)| KbRef::from(pin.id.as_str())),
            interpreter_sha256: pinned.as_ref().map(|(_, _, sha256, _)| sha256.clone()),
        };
        match standing(&target, &record) {
            Standing::Same => return Ok(End::already(object(&[("dest", json!(dest))]))),
            Standing::Other => {
                return Ok(End::failed(
                    ActionCode::DestExists,
                    "the destination exists and its record does not name this environment",
                ));
            }
            Standing::Absent => {}
        }
        let lock_bytes = match shipped(self.setup.release, lock.id.as_str()) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::InvalidData => {
                return Ok(End::failed(ActionCode::DigestMismatch, error.to_string()));
            }
            Err(error) => return Ok(End::failed(ActionCode::RecipeInvalid, error.to_string())),
        };
        let bin = format!("{tool_folder}/{}", program.path);
        let planned = Planned {
            inverse: UndoAction::RemovePath {
                path: dest.clone(),
                kind: PathKind::Dir,
            },
            before: None,
            owned: (OwnedKind::Dir, dest.clone(), OwnershipChange::Created),
        };
        let base = pinned.map(|(pin, bin, _, archive)| Base { pin, bin, archive });
        self.effect(action, step, planned, hands, &mut |this, hands| {
            this.build_env(
                (&bin, args, python),
                (&lock_bytes, &record, base.as_ref()),
                (step, &target, dest),
                hands,
            )
        })
    }

    /// Steps 4 to 7 of D-F04-163: the lock's copy, the tool started in the step's folder, what
    /// it made checked and accounted for, and the folder moved into place.
    // The environment's folder made — of an interpreter's archive, when the step pins one —
    // the tool started on it, and what it made checked and moved: one sequence, read in order.
    #[allow(clippy::too_many_lines)]
    fn build_env(
        &self,
        (bin, args, python): (&str, &[PyEnvArg], &str),
        (lock_bytes, record, base): (&[u8], &EnvRecord, Option<&Base<'_>>),
        (step, target, dest): (u64, &Path, &str),
        hands: &mut Hands<'_>,
    ) -> Result<Object, Failure> {
        let root = self.setup.dir.root();
        let place = run::Place {
            dir: self.setup.dir,
            lock: self.setup.lock,
            run: self.setup.run,
            step,
        };
        let scratch_rel = run::scratch_of(&place);
        let under = |relative: &str| {
            RelPath::new(relative)
                .map(|path| path.under(root))
                .map_err(|_| {
                    failure(
                        ActionCode::PathRefused,
                        "a path of the step is not one under the state root",
                    )
                })
        };
        let scratch = under(&scratch_rel)?;
        let lock_file = under(&format!("{scratch_rel}.lock"))?;
        let built = scratch.join("env");
        let cache = scratch.join("cache");
        let clean = || {
            let _ = fire_state::atomic::remove_folder(&scratch);
            let _ = fs::remove_file(&lock_file);
        };
        let written = lock_file
            .parent()
            .map_or(Ok(()), fs::create_dir_all)
            .and_then(|()| fs::write(&lock_file, lock_bytes));
        if let Err(error) = written {
            clean();
            return Err(failure(ActionCode::WriteFailed, error.kind().to_string()));
        }
        // A pinned interpreter is unpacked as the environment's folder, by an unpack's rules
        // and bounds, and its program must be one the archive marks (D-F04-174). The links it
        // brought are the environment's own.
        let mut kept = BTreeMap::new();
        if let Some(Base {
            pin,
            bin: interpreter_bin,
            archive,
        }) = base
        {
            // The step's own folder holds it, so that the tool, confined to that folder, may
            // install into it; the launcher takes the folder as it finds it.
            if let Err(error) = fs::create_dir_all(&scratch) {
                clean();
                return Err(failure(ActionCode::WriteFailed, error.kind().to_string()));
            }
            let unpacked = unpack::unpack_laid(
                &[(archive.clone(), *pin)],
                &unpack::Layout {
                    also_into: None,
                    over: 0,
                    drop_top_folder: false,
                },
                &built,
                &scratch.join("env.unpacking"),
                &self.setup.limits,
                hands.cancel,
                &mut |_| {},
            );
            let manifest = match unpacked {
                Ok(manifest) => manifest,
                Err(refusal) => {
                    clean();
                    return Err(failure(refusal.code, refusal.detail));
                }
            };
            let marked = manifest
                .files
                .iter()
                .any(|file| file.path == *interpreter_bin && file.executable);
            if !marked {
                clean();
                return Err(failure(
                    ActionCode::AssertFailed,
                    format!("the archive holds no such interpreter: `{interpreter_bin}`"),
                ));
            }
            kept = links_in(&built);
        }
        let interpreter_path = {
            let mut path = built.clone();
            path.extend(interpreter_of(base.map(|base| base.bin)).split('/'));
            path
        };
        let text = |path: &Path| path.to_string_lossy().into_owned();
        let texts: Vec<String> = args
            .iter()
            .map(|arg| match arg {
                PyEnvArg::Text(text) => text.clone(),
                PyEnvArg::Python => python.to_owned(),
                PyEnvArg::Dest => text(&built),
                PyEnvArg::Lock => text(&lock_file),
                PyEnvArg::Cache => text(&cache),
                PyEnvArg::Interpreter => text(&interpreter_path),
            })
            .collect();
        let ended = run::run(
            &place,
            &run::Program {
                bin,
                args: texts,
                env: BTreeMap::new(),
                timeout: Duration::from_secs(u64::from(self.setup.limits.env_build_timeout_s)),
                expect: None,
                confine: run::Confine::Build,
                keep_folder: true,
                // The tool's arguments are Fire's own; it is handed nothing else.
                handed: Vec::new(),
                // The lock the tool reads, beside its folder (spec F19, D-F19-69).
                reads: RelPath::new(&format!("{scratch_rel}.lock"))
                    .into_iter()
                    .collect(),
            },
            &self.setup.limits,
            hands.cancel,
        );
        let mut outputs = ended.outputs;
        let fail = |code, detail: &str, outputs: &Object| {
            clean();
            let mut failed = failure(code, detail);
            if let Some(log) = outputs.get("log").and_then(serde_json::Value::as_str) {
                failed.detail = format!("{detail} (its output: {log})");
            }
            failed
        };
        if let Some(code) = ended.code {
            return Err(fail(code, &ended.detail, &outputs));
        }
        if outputs.get("exit") != Some(&json!(0)) {
            return Err(fail(
                ActionCode::ExitUnexpected,
                "the tool did not end with 0",
                &outputs,
            ));
        }
        let program = interpreter_of(base.map(|base| base.bin));
        let manifest = match placed(&built, target, record, (program, &kept)) {
            Ok(manifest) => manifest,
            Err((code, detail)) => return Err(fail(code, &detail, &outputs)),
        };
        clean();
        for (name, value) in [
            ("dest", json!(dest)),
            ("files", json!(manifest.files.len())),
            (
                "bytes",
                json!(manifest.files.iter().map(|file| file.bytes).sum::<u64>()),
            ),
            ("interpreter", json!(program)),
            ("python", json!(python)),
        ] {
            outputs.insert(name.to_owned(), value);
        }
        Ok(outputs)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    /// Spec F04, D-F04-165 (A-F04-76): a folder of files only holds no link; one with a link
    /// anywhere in it does, and is refused before its manifest is written.
    #[test]
    fn an_environment_that_holds_a_link_is_told_from_one_that_does_not() {
        let folder = tempfile::tempdir().unwrap();
        let inside = folder.path().join("lib").join("deep");
        fs::create_dir_all(&inside).unwrap();
        fs::write(inside.join("module.txt"), b"a module").unwrap();
        assert!(!holds_link(folder.path()));
        // A folder that cannot be read is not taken to hold none.
        assert!(holds_link(&folder.path().join("absent")));
        assert_eq!(links_in(folder.path()), BTreeMap::new());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("module.txt", inside.join("python")).unwrap();
            assert!(holds_link(folder.path()));
            // A link an interpreter's archive brought is the environment's own (D-F04-174);
            // one more, which a tool made, is not.
            let brought = links_in(folder.path());
            assert_eq!(
                brought,
                BTreeMap::from([("lib/deep/python".to_owned(), PathBuf::from("module.txt"))])
            );
            assert!(!holds_link_but(folder.path(), &brought));
            // The same path holding other text is a link the tool made.
            fs::write(inside.join("other.txt"), b"another module").unwrap();
            fs::remove_file(inside.join("python")).unwrap();
            std::os::unix::fs::symlink("other.txt", inside.join("python")).unwrap();
            assert!(holds_link_but(folder.path(), &brought));
            fs::remove_file(inside.join("python")).unwrap();
            std::os::unix::fs::symlink("module.txt", inside.join("python")).unwrap();
            assert!(!holds_link_but(folder.path(), &brought));
            std::os::unix::fs::symlink("module.txt", inside.join("python3")).unwrap();
            assert!(holds_link_but(folder.path(), &brought));
        }
    }
}

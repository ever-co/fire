// SPDX-License-Identifier: Apache-2.0
//! `fire keys` (spec F15, D-F15-16): the keys that open the model endpoint.
//!
//! A key's text exists in one place: the output of the `create` that made it. Fire keeps its
//! digest and nothing else, so nothing here can show a key again — not `list`, not a log, not
//! a journal. `create` and `revoke` write the key store and take the single-writer lock like
//! every writer; while another process holds it they do not wait and do not go round it.

use std::fmt::Write as _;

use fire_router::keys::{self, KeysError};
use fire_state::{Os, ProcessEnv, StateDir, StateError, layout};
use fire_types::KeyId;
use fire_types::endpoint::{KeyList as Listed, KeyShown as Shown};

use crate::build_info;
use crate::cli::{GlobalArgs, KeysCommand};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;
use crate::served::Served;

/// What a writer of the key store says when another process holds the state root.
const BEFORE_OR_AFTER: &str = "a key is made or revoked before the server starts or after it \
                               stops: this command does not wait for the lock and does not go \
                               round it";

impl From<KeysError> for CliError {
    fn from(error: KeysError) -> Self {
        match error {
            KeysError::State(state) => Self::from(state),
            KeysError::Name | KeysError::Unknown(_) => Self::usage(error.to_string()),
            other => Self {
                code: ExitCode::Failed,
                message: other.to_string(),
                holder_pid: None,
                reason: None,
            },
        }
    }
}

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

/// `fire keys create|list|revoke`.
pub(crate) fn run(global: &GlobalArgs, command: &KeysCommand) -> Result<Report, CliError> {
    let root = root(global)?;
    let dir = StateDir::new(&root);
    let locked = || -> Result<crate::writer::Writer, CliError> {
        layout::check_writable(&root)?;
        crate::writer::acquire(&root, "keys", build_info::VERSION)
            .map_err(|error| CliError::from(error).when_locked(BEFORE_OR_AFTER))
    };
    // While `fire serve` holds the root, the key is made or revoked by it (spec F15, D-F15-45).
    let ask = |refused: CliError| -> Result<Served, CliError> {
        crate::served::instead_of(&root, &refused, "keys").ok_or(refused)
    };
    match command {
        KeysCommand::Create { name } => {
            // The key as it is shown: the command's own, or the server's answer, which is the
            // same document (F11's `NewKey`), written and never read back into a type.
            let made: serde_json::Value = match locked() {
                Ok(lock) => {
                    serde_json::to_value(keys::create(&dir, &lock, name)?).unwrap_or_default()
                }
                Err(refused) => {
                    ask(refused)?
                        .post(
                            "/fire/v1/keys",
                            Some(&serde_json::json!({ "name": name })),
                            true,
                        )?
                        .1
                }
            };
            let field = |name: &str| made[name].as_str().unwrap_or_default().to_owned();
            // The one place the key's text ever is.
            let text = format!(
                "{}\nkey {} ({}). This is the only time it is shown: Fire keeps its digest, \
                 not the key. Present it as a bearer token to the model endpoint.",
                field("key"),
                field("key_id"),
                field("name")
            );
            Ok(Report::new(&made, text))
        }
        KeysCommand::List => {
            let listed = Listed {
                keys: keys::list(&dir)?.into_iter().map(Shown::from).collect(),
            };
            let mut text = String::new();
            for key in &listed.keys {
                let _ = write!(text, "{}  {}  made {}", key.key_id, key.name, key.created);
                if let Some(at) = key.revoked {
                    let _ = write!(text, "  revoked {at}");
                }
                text.push('\n');
            }
            if listed.keys.is_empty() {
                text.push_str("No key has been made: `fire keys create <name>` makes one.");
            }
            Ok(Report::new(&listed, text.trim_end().to_owned()))
        }
        KeysCommand::Revoke { key_id } => {
            let id: KeyId = key_id
                .parse()
                .map_err(|_| CliError::usage(format!("`{key_id}` is not the id of a key")))?;
            let record: Shown = match locked() {
                Ok(lock) => {
                    keys::revoke(&dir, &lock, id)?;
                    keys::list(&dir)?
                        .into_iter()
                        .find(|record| record.key_id == id)
                        .map(Shown::from)
                        .ok_or_else(|| CliError::usage(format!("no key `{id}` exists")))?
                }
                Err(refused) => {
                    let server = ask(refused)?;
                    if keys::list(&dir)?.iter().all(|record| record.key_id != id) {
                        return Err(CliError::usage(format!("no key `{id}` exists")));
                    }
                    let (_, shown) =
                        server.post(&format!("/fire/v1/keys/{id}/revoke"), None, false)?;
                    serde_json::from_value(shown).map_err(|error| CliError {
                        code: ExitCode::Failed,
                        message: format!("the server's answer could not be read: {error}"),
                        holder_pid: None,
                        reason: None,
                    })?
                }
            };
            let text = format!(
                "key {} ({}) is revoked: it no longer opens the model endpoint.",
                record.key_id, record.name
            );
            Ok(Report::new(&record, text))
        }
    }
}

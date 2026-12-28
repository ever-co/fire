// SPDX-License-Identifier: Apache-2.0
//! How `fire setup` and `fire undo` reach the operating system (spec F04 §11 and §13; spec F15,
//! D-F15-28 … D-F15-30): `fire-helper` behind the system's own prompt, and the resume hooks in
//! the person's own profile — or, for a release trusted for development, the stand-in of the
//! operating system a test keeps in a folder, and otherwise nothing at all.
//!
//! Nothing here decides anything. The order of an effect, its records and its undo are the
//! executor's; the checks of an elevated action are the helper's. What is here is which way
//! there is to the machine, and the stand-in.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_helper::launch::Ended;
use fire_helper::{FakeSystem, Handled, Helper, HelperLimits, Ledger, Native, SettingRef};
use fire_kb::TrustedKeys;
use fire_probe::tool::Ran;
use fire_recipe::{
    Cancel, ContainerEnd, Containers, Elevated, Elevation, InspectedContainer, Personal, Waiting,
};
use fire_types::action::ActionBody;
use fire_types::helper::HelperOp;
use fire_types::kb::TrustLevel;
use fire_types::recipe::{OsSetting, RegistryHive, SettingValue};
use fire_types::undo::BeforeState;
use fire_types::{ContainerRuntime, RunId};
use serde::{Deserialize, Serialize};

use crate::exit::CliError;

/// The account the stand-in's helper acts for: a made-up one, never the person's.
const STANDIN_ACCOUNT: &str = "person";

/// What the stand-in's boot is before a test says otherwise.
const FIRST_BOOT: &str = "boot-1";

/// The ways a run has to the machine.
pub(crate) enum Ways {
    /// The real ones: the helper, when it is installed beside `fire`, and the resume hooks.
    Real {
        /// The helper. `None`: it is not installed, and nothing that needs it is planned.
        helper: Option<RealHelper>,
        /// The resume hooks in the person's own profile, and the boot as the probe reads it.
        hooks: Hooks,
    },
    /// The development stand-in of the operating system (D-F15-30).
    Standin(Box<Standin>),
    /// None: a release trusted for development never reaches the real helper or the real
    /// hooks (spec F04, D-F04-76).
    Nothing,
}

impl Ways {
    /// The ways for this command: the stand-in when one was given — which is accepted only for
    /// a release trusted for development — nothing for such a release without one, and the
    /// real ones otherwise.
    pub(crate) fn open(standin: Option<&Path>, development: bool) -> Result<Self, CliError> {
        match (standin, development) {
            (Some(_), false) => Err(CliError::usage(
                "--os-standin stands in for the operating system, which is accepted only when \
                 the synced release of the knowledge base is one trusted for development; this \
                 one is not",
            )),
            (Some(folder), true) => Ok(Self::Standin(Box::new(Standin::open(folder)?))),
            (None, true) => Ok(Self::Nothing),
            (None, false) => Ok(Self::Real {
                helper: RealHelper::installed(),
                hooks: Hooks(fire_helper::ResumeHooks {
                    program: std::env::current_exe().unwrap_or_else(|_| {
                        PathBuf::from(if cfg!(windows) { "fire.exe" } else { "fire" })
                    }),
                }),
            }),
        }
    }

    /// The way to the helper, when there is one.
    pub(crate) fn elevation(&self) -> Option<&dyn Elevation> {
        match self {
            Self::Real { helper, .. } => helper.as_ref().map(|helper| helper as &dyn Elevation),
            Self::Standin(standin) => Some(standin.as_ref()),
            Self::Nothing => None,
        }
    }

    /// The way to the person's own settings, when there is one (spec F04, D-F04-110).
    pub(crate) fn personal(&self) -> Option<&dyn Personal> {
        match self {
            Self::Real { .. } => Some(&RealPersonal),
            Self::Standin(standin) => Some(standin.as_ref()),
            Self::Nothing => None,
        }
    }

    /// The way to a container runtime, when there is one (spec F04, D-F04-131): the runtime's
    /// own program for the real ways; none through the stand-in, which keeps no runtime.
    pub(crate) fn containers(&self) -> Option<&dyn Containers> {
        match self {
            Self::Real { .. } => Some(&RealContainers),
            Self::Standin(_) | Self::Nothing => None,
        }
    }

    /// What memory is free, when a way other than the probe says it (spec F10, D-F10-140): the
    /// stand-in's readings. The real ways read the probe's, which the supervisor reads itself.
    pub(crate) fn memory(&self) -> Option<&dyn fire_recipe::FreeMemory> {
        match self {
            Self::Standin(standin) => Some(standin.as_ref()),
            Self::Real { .. } | Self::Nothing => None,
        }
    }

    /// The boot and the resume hooks, when there are any.
    pub(crate) fn waiting(&self) -> Option<&dyn Waiting> {
        match self {
            Self::Real { hooks, .. } => Some(hooks),
            Self::Standin(standin) => Some(standin.as_ref()),
            Self::Nothing => None,
        }
    }
}

/// Whether a plan may hold an action that needs an administrator (spec F09, D-F09-75): the
/// helper is installed beside `fire`; or the release is one trusted for development, where the
/// stand-in may stand in for it — and where, without the stand-in, such a list is refused
/// before its first effect (`ELEVATION_UNAVAILABLE`), never handed to the real helper.
pub(crate) fn helper_for_planning(development: bool) -> bool {
    development || RealHelper::installed().is_some()
}

/// The resume hooks in the person's own profile, with the boot read as the probe reads it
/// (spec F02, D-F02-54): one reading of the fact for the document and for a run that waits.
pub(crate) struct Hooks(fire_helper::ResumeHooks);

impl Waiting for Hooks {
    fn boot(&self) -> Result<String, String> {
        fire_probe::boot().ok_or_else(|| "the boot's identity could not be read".to_owned())
    }

    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        self.0.set_hook(run)
    }

    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        self.0.clear_hook(run)
    }
}

/// The person's own settings, changed by this process as the person, through the system
/// layer the helper uses (spec F04, D-F04-110). No test uses it.
pub(crate) struct RealPersonal;

impl Personal for RealPersonal {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        fire_helper::before_of(&Native, body, &fire_helper::invoking_account())
            .map_err(|error| error.to_string())
    }

    fn set(&self, body: &ActionBody) -> Result<(), String> {
        fire_helper::set_personal(&mut Native, body).map_err(|error| error.to_string())
    }

    fn restore(
        &self,
        setting: &str,
        key: &str,
        before: Option<&BeforeState>,
    ) -> Result<(), String> {
        fire_helper::restore_personal(&mut Native, setting, key, before)
            .map_err(|error| error.to_string())
    }
}

// ── the real helper ─────────────────────────────────────────────────────────

/// `fire-helper`, installed beside `fire` or at the system's place, and its ledger under the
/// system state root.
pub(crate) struct RealHelper {
    program: PathBuf,
    ledger: Ledger,
}

impl RealHelper {
    /// The helper beside this program, then at the system's place, by its absolute path and
    /// never through `PATH` (spec F04, D-F04-72; spec F17, D-F17-13). On Linux and macOS a
    /// helper that a program running as the person could replace is not used (D-F17-14).
    /// `None`: none is installed that may be started elevated, and every step that needs an
    /// administrator is `ELEVATION_UNAVAILABLE` at plan time.
    fn installed() -> Option<Self> {
        let program = fire_helper::placed::find(&std::env::current_exe().ok()?).ok()??;
        Some(Self {
            program,
            ledger: Ledger::at(fire_helper::helper_folder().ok()?),
        })
    }
}

impl Elevation for RealHelper {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        fire_helper::before_of(&Native, body, &fire_helper::invoking_account())
            .map_err(|error| error.to_string())
    }

    fn ask(
        &self,
        request: &Path,
        run_id: RunId,
        journal_seq: u64,
        asking: &mut dyn FnMut(fire_types::ElevationPrompt) -> Result<(), String>,
    ) -> Elevated {
        match fire_helper::launch::elevate(&self.program, request, asking) {
            Ended::Declined => Elevated::Declined,
            Ended::Unavailable(why) => Elevated::Unavailable(why),
            Ended::Ran(code) => after_the_helper(code, self.ledger.about(&run_id, journal_seq)),
        }
    }
}

// ── a container runtime ─────────────────────────────────────────────────────

/// How long one call of a runtime's own program may take, but a pull: an `inspect`, a `kill`, an
/// `rm`, the start of a detached container.
const RUNTIME_CALL: Duration = Duration::from_mins(1);

/// How long a pull may take: the bound of an installer (spec F04, D-F04-82), the longest a step
/// of Fire's waits on a program it does not run itself.
const RUNTIME_PULL: Duration = Duration::from_mins(30);

/// How often a running container is asked how it stands.
const RUNTIME_POLL: Duration = Duration::from_millis(250);

/// The container runtime's own program, from the probe's table — at its fixed place, never
/// through the search path — handed argument arrays (spec F04, D-F04-131). Every call is the
/// probe's way of running a system tool, bounded and ended when late. A container is started
/// detached and watched, so what it wrote is read back from the runtime once it ended — its
/// standard output only: `logs` gives the container's standard error on the runtime's own, which
/// the probe's way of running a tool does not read.
///
/// No test runs it: no build machine has a runtime that may be started, and its proof waits for a
/// Linux test machine.
pub(crate) struct RealContainers;

fn runtime_program(runtime: ContainerRuntime) -> Result<PathBuf, String> {
    fire_probe::installed::program(runtime).ok_or_else(|| {
        format!(
            "the runtime `{}` is not at its place on this machine",
            serde_json::to_value(runtime)
                .ok()
                .and_then(|word| word.as_str().map(str::to_owned))
                .unwrap_or_default()
        )
    })
}

/// One call of the runtime: its standard output, or why there is none.
fn runtime_call(
    runtime: ContainerRuntime,
    args: &[&str],
    budget: Duration,
) -> Result<String, String> {
    program_call(&runtime_program(runtime)?, args, &[], budget)
}

/// One call of the program at `program`, with `secrets` in the environment of that one process
/// (spec F10, D-F10-132): its standard output, or why there is none. What it says of a refusal
/// holds the call's first word and nothing the program wrote, so no secret either.
fn program_call(
    program: &Path,
    args: &[&str],
    secrets: &[(&str, &str)],
    budget: Duration,
) -> Result<String, String> {
    match fire_probe::tool::run_with(program, args, secrets, budget) {
        Ran::Output(text) => Ok(text),
        Ran::Absent => Err("the runtime's program is not at its place".to_owned()),
        Ran::Failed => Err(format!(
            "the runtime refused `{}`",
            args.first().unwrap_or(&"")
        )),
        Ran::Late => Err(format!(
            "the runtime did not answer `{}` in time",
            args.first().unwrap_or(&"")
        )),
    }
}

/// A detached start by the runtime's program at `program`: the container's id, which is all it
/// prints.
fn started_by(program: &Path, args: &[String], secrets: &[(&str, &str)]) -> Result<String, String> {
    let words: Vec<&str> = args.iter().map(String::as_str).collect();
    program_call(program, &words, secrets, RUNTIME_CALL).map(|id| id.trim().to_owned())
}

/// The digest an image reference (`<name>@sha256:<digest>`) names.
fn digest_part(reference: &str) -> Option<String> {
    reference
        .trim()
        .split_once('@')
        .map(|(_, digest)| digest.to_owned())
}

impl Containers for RealContainers {
    fn holds(&self, runtime: ContainerRuntime, reference: &str) -> Result<Option<String>, String> {
        // An image that is not there is a refusal of `inspect`: nothing is held.
        let Ok(digests) = runtime_call(
            runtime,
            &[
                "image",
                "inspect",
                "--format",
                "{{range .RepoDigests}}{{println .}}{{end}}",
                reference,
            ],
            RUNTIME_CALL,
        ) else {
            return Ok(None);
        };
        // Matched by the digest, not by the name: a runtime writes a name its own way (a short
        // name for its default registry, say), and the digest is what the pin holds it to.
        let wanted = digest_part(reference);
        let held: Vec<String> = digests.lines().filter_map(digest_part).collect();
        Ok(held
            .iter()
            .find(|digest| Some(*digest) == wanted.as_ref())
            .or_else(|| held.first())
            .cloned())
    }

    fn pull(&self, runtime: ContainerRuntime, reference: &str) -> Result<(), String> {
        runtime_call(runtime, &["pull", reference], RUNTIME_PULL).map(|_| ())
    }

    fn remove_image(&self, runtime: ContainerRuntime, reference: &str) -> Result<(), String> {
        if self.holds(runtime, reference)?.is_none() {
            return Ok(());
        }
        runtime_call(runtime, &["rmi", reference], RUNTIME_CALL).map(|_| ())
    }

    fn run(
        &self,
        runtime: ContainerRuntime,
        (name, args): (&str, &[String]),
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<ContainerEnd, String> {
        let words: Vec<&str> = args.iter().map(String::as_str).collect();
        runtime_call(runtime, &words, RUNTIME_CALL)?;
        let started = std::time::Instant::now();
        let state = || {
            runtime_call(
                runtime,
                &[
                    "container",
                    "inspect",
                    "--format",
                    "{{.State.Running}} {{.State.ExitCode}}",
                    name,
                ],
                RUNTIME_CALL,
            )
        };
        let ended = loop {
            if cancel.is_set() {
                break None;
            }
            if started.elapsed() >= timeout {
                break Some(false);
            }
            let now = state()?;
            let mut words = now.split_whitespace();
            if words.next() == Some("false") {
                let code = words.next().and_then(|code| code.parse::<i64>().ok());
                let output = runtime_call(runtime, &["logs", name], RUNTIME_CALL)
                    .unwrap_or_default()
                    .into_bytes();
                return Ok(ContainerEnd::Exited { code, output });
            }
            std::thread::sleep(RUNTIME_POLL);
        };
        // Ended through the runtime, and waited for — for as long as one call of it may take —
        // until it reports the container stopped. A `kill` that is refused because the container
        // ended meanwhile is no failure; one that leaves it running is.
        let killed = runtime_call(runtime, &["kill", name], RUNTIME_CALL);
        let stopping = std::time::Instant::now();
        while state()?.split_whitespace().next() == Some("true") {
            if stopping.elapsed() >= RUNTIME_CALL {
                return Err(killed.err().unwrap_or_else(|| {
                    "the container was still running after it was ended".to_owned()
                }));
            }
            std::thread::sleep(RUNTIME_POLL);
        }
        Ok(match ended {
            None => ContainerEnd::Cancelled,
            Some(_) => ContainerEnd::TimedOut,
        })
    }

    fn exists(&self, runtime: ContainerRuntime, name: &str) -> Result<Option<String>, String> {
        let Ok(made_from) = runtime_call(
            runtime,
            &[
                "container",
                "inspect",
                "--format",
                "{{.Config.Image}}",
                name,
            ],
            RUNTIME_CALL,
        ) else {
            return Ok(None);
        };
        Ok(digest_part(&made_from))
    }

    fn remove(&self, runtime: ContainerRuntime, name: &str) -> Result<(), String> {
        if self.exists(runtime, name)?.is_none() {
            return Ok(());
        }
        runtime_call(runtime, &["rm", "--force", name], RUNTIME_CALL).map(|_| ())
    }

    fn run_detached(
        &self,
        runtime: ContainerRuntime,
        (_name, args): (&str, &[String]),
        secrets: &[(&str, &str)],
    ) -> Result<String, String> {
        started_by(&runtime_program(runtime)?, args, secrets)
    }

    fn inspect(
        &self,
        runtime: ContainerRuntime,
        name: &str,
    ) -> Result<Option<InspectedContainer>, String> {
        // A container that is not there is a refusal of `inspect`.
        let Ok(text) = runtime_call(runtime, &inspect_args(name), RUNTIME_CALL) else {
            return Ok(None);
        };
        inspected(&text)
            .map(Some)
            .ok_or_else(|| "the runtime's answer about the container cannot be read".to_owned())
    }

    fn stop(&self, runtime: ContainerRuntime, name: &str, grace: Duration) -> Result<(), String> {
        if self.inspect(runtime, name)?.is_none() {
            return Ok(());
        }
        // The runtime waits the grace itself, then ends it; this waits a call's bound beyond.
        let words = stop_args(name, grace);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        runtime_call(runtime, &words, grace + RUNTIME_CALL)?;
        let stopping = std::time::Instant::now();
        while self
            .inspect(runtime, name)?
            .is_some_and(|seen| seen.running)
        {
            if stopping.elapsed() >= RUNTIME_CALL {
                return Err("the container was still running after it was stopped".to_owned());
            }
            std::thread::sleep(RUNTIME_POLL);
        }
        Ok(())
    }

    fn list(&self, runtime: ContainerRuntime, label: &str) -> Result<Vec<String>, String> {
        let words = list_args(label);
        let words: Vec<&str> = words.iter().map(String::as_str).collect();
        let text = runtime_call(runtime, &words, RUNTIME_CALL)?;
        Ok(text
            .lines()
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect())
    }
}

/// `container inspect` of one container, as one JSON document (spec F04, D-F04-150).
fn inspect_args(name: &str) -> [&str; 5] {
    ["container", "inspect", "--format", "{{json .}}", name]
}

/// `stop` with the grace in whole seconds, at least one.
fn stop_args(name: &str, grace: Duration) -> Vec<String> {
    vec![
        "stop".to_owned(),
        "--time".to_owned(),
        grace.as_secs().max(1).to_string(),
        name.to_owned(),
    ]
}

/// `ps` of every container, running or not, carrying one label: one name per line.
fn list_args(label: &str) -> Vec<String> {
    vec![
        "ps".to_owned(),
        "--all".to_owned(),
        "--filter".to_owned(),
        format!("label={label}"),
        "--format".to_owned(),
        "{{.Names}}".to_owned(),
    ]
}

/// The runtime's JSON document of one container: its image's digest, when it started, whether
/// it runs, and its labels. `None`: it is not such a document.
fn inspected(text: &str) -> Option<InspectedContainer> {
    let document: serde_json::Value = serde_json::from_str(text.trim()).ok()?;
    // One runtime answers a list of one document, another the document itself.
    let one = document
        .as_array()
        .and_then(|all| all.first())
        .unwrap_or(&document);
    let state = one.get("State")?;
    Some(InspectedContainer {
        image_digest: one
            .get("Image")
            .and_then(serde_json::Value::as_str)
            .filter(|digest| digest.starts_with("sha256:"))
            .map(str::to_owned),
        started: state
            .get("StartedAt")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned),
        running: state.get("Running").and_then(serde_json::Value::as_bool)?,
        labels: one
            .get("Config")
            .and_then(|config| config.get("Labels"))
            .and_then(serde_json::Value::as_object)
            .map(|labels| {
                labels
                    .iter()
                    .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// What the helper's ledger says of an action once the helper ended with `code`. A ledger that
/// cannot be read says nothing of what the helper did: the action may have begun, so it ends as
/// one that failed after it began, and its undo record is kept (spec F04, D-F04-188).
fn after_the_helper(
    code: i32,
    read: std::io::Result<Vec<fire_types::helper::LedgerLine>>,
) -> Elevated {
    match read {
        Ok(lines) => match lines.into_iter().last() {
            Some(last) => Elevated::Ended {
                line: last.line,
                code: last.code,
                detail: last.detail,
            },
            // `sudo` ends 1 when the person gave no password: nothing was written.
            None if code == 1 => Elevated::Declined,
            None => Elevated::Unavailable(format!(
                "the helper ended with {code} and its ledger says nothing of this action"
            )),
        },
        Err(error) => Elevated::Ended {
            line: fire_types::helper::LedgerEvent::Failed,
            code: None,
            detail: Some(format!(
                "the helper ran, and its ledger could not be read ({error}): what it did is not \
                 known, so the step's undo record is kept for `fire undo`"
            )),
        },
    }
}

#[cfg(test)]
mod ledger_tests {
    use super::*;

    /// Spec F04, A-F04-91 (D-F04-188): a ledger that cannot be read after the helper ran is a
    /// step that may have begun, never one that changed nothing; one that says nothing of the
    /// action is still nothing done.
    #[test]
    fn a_ledger_that_cannot_be_read_is_a_step_that_may_have_begun() {
        use fire_types::helper::LedgerEvent;

        // `Failed` is the helper's word for an effect that began and did not complete: the
        // executor keeps the step's undo record for it.
        let unread = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let Elevated::Ended {
            line: LedgerEvent::Failed,
            detail: Some(detail),
            ..
        } = after_the_helper(0, Err(unread))
        else {
            panic!("an unread ledger is a step that may have begun");
        };
        assert!(detail.contains("could not be read"), "{detail}");
        assert!(matches!(
            after_the_helper(0, Ok(Vec::new())),
            Elevated::Unavailable(_)
        ));
        assert!(matches!(
            after_the_helper(1, Ok(Vec::new())),
            Elevated::Declined
        ));
    }
}

#[cfg(test)]
mod container_tests {
    use super::*;

    /// Spec F10, A-F10-58 (D-F10-132): what starts a container hands its secret to the
    /// runtime's program in that program's environment. The system's own shell stands for the
    /// runtime: it answers the variable its words name. A start that fails says none of it.
    #[test]
    fn a_start_hands_its_secret_to_the_runtimes_program_beside_its_words() {
        let (program, says, fails) = if cfg!(windows) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            (
                Path::new(&root).join("System32").join("cmd.exe"),
                ["/d", "/c", "echo %EXAMPLE_KEY%"],
                ["/d", "/c", "echo %EXAMPLE_KEY% & exit 1"],
            )
        } else {
            (
                PathBuf::from("/bin/sh"),
                ["-e", "-c", "echo \"$EXAMPLE_KEY\""],
                ["-e", "-c", "echo \"$EXAMPLE_KEY\"; exit 1"],
            )
        };
        let secret = "0123456789abcdef";
        let secrets = [("EXAMPLE_KEY", secret)];
        let answered = started_by(&program, &says.map(str::to_owned), &secrets);
        assert_eq!(answered.as_deref(), Ok(secret));
        let refused = started_by(&program, &fails.map(str::to_owned), &secrets).unwrap_err();
        assert!(!refused.contains(secret), "{refused}");
        // Nothing of it stays in Fire's own environment, which every later program is made from.
        assert!(std::env::var_os("EXAMPLE_KEY").is_none());
    }

    /// Spec F04 A-F04-70 (D-F04-150): the arrays of the four calls, as the runtime's command
    /// line takes them; no runtime is started.
    #[test]
    fn the_four_calls_are_the_runtimes_documented_arrays() {
        assert_eq!(
            inspect_args("ever-fire-svc_x"),
            [
                "container",
                "inspect",
                "--format",
                "{{json .}}",
                "ever-fire-svc_x"
            ]
        );
        assert_eq!(
            stop_args("ever-fire-svc_x", Duration::from_millis(10_500)),
            ["stop", "--time", "10", "ever-fire-svc_x"]
        );
        assert_eq!(
            stop_args("ever-fire-svc_x", Duration::ZERO),
            ["stop", "--time", "1", "ever-fire-svc_x"]
        );
        assert_eq!(
            list_args("co.ever.fire.root=abc"),
            [
                "ps",
                "--all",
                "--filter",
                "label=co.ever.fire.root=abc",
                "--format",
                "{{.Names}}"
            ]
        );
    }

    #[test]
    fn a_containers_document_is_read_as_the_runtime_writes_it() {
        let listed = r#"[{"Id":"abc","Image":"sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "State":{"Running":true,"StartedAt":"2026-11-17T10:00:00.123456789Z"},
            "Config":{"Labels":{"co.ever.fire.service":"svc_x","co.ever.fire.root":"0f"}}}]"#;
        let seen = inspected(listed).unwrap();
        assert!(seen.running);
        assert_eq!(
            seen.started.as_deref(),
            Some("2026-11-17T10:00:00.123456789Z")
        );
        assert!(seen.image_digest.unwrap().starts_with("sha256:9f86"));
        assert_eq!(seen.labels["co.ever.fire.service"], "svc_x");
        // The document itself, not in a list; no labels; not running.
        let alone = r#"{"Image":"sha256:00","State":{"Running":false},"Config":{"Labels":null}}"#;
        let seen = inspected(alone).unwrap();
        assert!(!seen.running && seen.labels.is_empty() && seen.started.is_none());
        assert_eq!(inspected("not json"), None);
        assert_eq!(inspected(r#"{"Image":"sha256:00"}"#), None);
    }
}

// ── the development stand-in ───────────────────────────────────────────────

/// The operating system as a test keeps it in a folder (spec F15, D-F15-30): the helper's own
/// library over a `FakeSystem` read from and written back to `system.json`, the boot in `boot`,
/// the hooks in `hooks.json`, the person's answer to the prompt in `prompt`, the helper's ledger
/// in `helper/`, and the keys the release was synced with in `keys/`.
pub(crate) struct Standin {
    dir: PathBuf,
    keys: TrustedKeys,
}

/// One package of the stand-in's system.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoodPackage {
    manager: String,
    name: String,
    version: String,
}

/// One setting of the stand-in's system.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoodSetting {
    setting: OsSetting,
    key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    hive: Option<RegistryHive>,
    value: SettingValue,
}

/// `system.json`: the stand-in's operating system.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Stood {
    #[serde(default)]
    packages: Vec<StoodPackage>,
    #[serde(default)]
    settings: Vec<StoodSetting>,
    #[serde(default)]
    members: BTreeMap<String, Vec<String>>,
    #[serde(default)]
    installer_exit: i32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lingering: Option<bool>,
    /// Every call of the write half it received, in order, as the fake records it.
    #[serde(default)]
    calls: Vec<String>,
}

fn standin_error(what: &str, error: impl std::fmt::Display) -> CliError {
    CliError::usage(format!("--os-standin: {what}: {error}"))
}

/// `memory.json`: what the stand-in says is free now (spec F10, D-F10-140), read at each start.
/// A member it does not state is the probe's reading; no file at all is the probe's readings.
#[derive(Debug, Clone, Default, Deserialize)]
struct StoodMemory {
    #[serde(default)]
    total_bytes: Option<u64>,
    #[serde(default)]
    available_bytes: Option<u64>,
    #[serde(default)]
    cards: Option<BTreeMap<String, u64>>,
}

impl fire_recipe::FreeMemory for Standin {
    fn system(&self) -> (Option<u64>, Option<u64>) {
        let stood = self.stood_memory().unwrap_or_default();
        if stood.available_bytes.is_some() {
            return (stood.total_bytes, stood.available_bytes);
        }
        let read = fire_probe::system_memory();
        (read.total_bytes, read.available_bytes)
    }

    fn cards(&self) -> Result<BTreeMap<String, u64>, String> {
        if let Some(cards) = self.stood_memory().and_then(|stood| stood.cards) {
            return Ok(cards);
        }
        Ok(fire_probe::os::free_gpu_memory()
            .into_iter()
            .map(|(device, bytes)| (device.to_string(), bytes))
            .collect())
    }
}

impl Standin {
    /// The stand-in's `memory.json`, when it has one that reads.
    fn stood_memory(&self) -> Option<StoodMemory> {
        let bytes = std::fs::read(self.file("memory.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn open(dir: &Path) -> Result<Self, CliError> {
        if !dir.is_dir() {
            return Err(CliError::usage(format!(
                "--os-standin: {} is not a folder",
                dir.display()
            )));
        }
        let keys = TrustedKeys::from_dir(&dir.join("keys"))
            .map_err(|error| standin_error("the keys of the release in `keys/`", error))?;
        Ok(Self {
            dir: dir.to_path_buf(),
            keys,
        })
    }

    fn file(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    fn stood(&self) -> Result<Stood, String> {
        match std::fs::read(self.file("system.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| error.to_string()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Stood::default()),
            Err(error) => Err(error.to_string()),
        }
    }

    /// The stand-in's system as the helper's fake.
    fn system(&self) -> Result<(FakeSystem, Stood), String> {
        let stood = self.stood()?;
        let mut system = FakeSystem::new();
        for package in &stood.packages {
            system.packages.insert(
                (package.manager.clone(), package.name.clone()),
                package.version.clone(),
            );
        }
        for setting in &stood.settings {
            system.settings.push((
                SettingRef {
                    setting: setting.setting,
                    key: setting.key.clone(),
                    hive: setting.hive,
                },
                setting.value.clone(),
            ));
        }
        system.members.clone_from(&stood.members);
        system.installer_exit = stood.installer_exit;
        system.lingering = stood.lingering;
        system.boot_id = self.boot_now();
        Ok((system, stood))
    }

    /// Writes the fake back, with the calls it received appended to the ones before.
    fn keep(&self, system: &FakeSystem, mut stood: Stood) -> Result<(), String> {
        stood.packages = system
            .packages
            .iter()
            .map(|((manager, name), version)| StoodPackage {
                manager: manager.clone(),
                name: name.clone(),
                version: version.clone(),
            })
            .collect();
        stood.settings = system
            .settings
            .iter()
            .map(|(setting, value)| StoodSetting {
                setting: setting.setting,
                key: setting.key.clone(),
                hive: setting.hive,
                value: value.clone(),
            })
            .collect();
        stood.members.clone_from(&system.members);
        stood.lingering = system.lingering;
        stood
            .calls
            .extend(system.calls.iter().map(|call| format!("{call:?}")));
        let mut bytes = serde_json::to_vec_pretty(&stood).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        std::fs::write(self.file("system.json"), bytes).map_err(|error| error.to_string())
    }

    fn boot_now(&self) -> String {
        std::fs::read_to_string(self.file("boot"))
            .ok()
            .map(|text| text.trim().to_owned())
            .filter(|text| !text.is_empty())
            .unwrap_or_else(|| FIRST_BOOT.to_owned())
    }

    fn hooks(&self) -> Vec<RunId> {
        std::fs::read(self.file("hooks.json"))
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn keep_hooks(&self, hooks: &[RunId]) -> Result<(), String> {
        let bytes = serde_json::to_vec(hooks).map_err(|error| error.to_string())?;
        std::fs::write(self.file("hooks.json"), bytes).map_err(|error| error.to_string())
    }

    /// What the person answers the system's prompt: `approve` unless `prompt` says otherwise.
    fn prompt(&self) -> String {
        std::fs::read_to_string(self.file("prompt"))
            .map(|text| text.trim().to_owned())
            .unwrap_or_default()
    }

    fn now() -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|elapsed| i64::try_from(elapsed.as_secs()).ok())
            .unwrap_or_default()
    }
}

impl Elevation for Standin {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        let (system, _) = self.system()?;
        fire_helper::before_of(&system, body, STANDIN_ACCOUNT).map_err(|error| error.to_string())
    }

    fn ask(
        &self,
        request: &Path,
        run_id: RunId,
        journal_seq: u64,
        asking: &mut dyn FnMut(fire_types::ElevationPrompt) -> Result<(), String>,
    ) -> Elevated {
        let prompt = self.prompt();
        if prompt == "unavailable" {
            return Elevated::Unavailable(
                "the stand-in was told that no prompt can be shown".to_owned(),
            );
        }
        // The stand-in's prompt is the system's: it says so before it asks, as the launcher
        // does (spec F04, D-F04-148).
        if let Err(why) = asking(fire_types::ElevationPrompt::System) {
            return Elevated::Unavailable(format!(
                "nobody was asked, because the run could not write down how: {why}"
            ));
        }
        if prompt == "decline" {
            return Elevated::Declined;
        }
        let (mut system, stood) = match self.system() {
            Ok(found) => found,
            Err(why) => return Elevated::Unavailable(format!("the stand-in's system: {why}")),
        };
        let op = fire_helper::read_request(request, HelperLimits::default().request_bytes)
            .map(|asked| asked.op)
            .ok();
        let keys = self.keys.clone();
        let source = move |_: fire_types::Channel| keys.clone();
        let ledger = Ledger::at(self.dir.join("helper"));
        let mut helper = Helper {
            keys: &source,
            system: &mut system,
            ledger: &ledger,
            user: STANDIN_ACCOUNT.to_owned(),
            now: Self::now(),
            fire_version: crate::build_info::VERSION,
            limits: HelperLimits::default(),
            // Everything this helper changes is the fake in the stand-in's folder
            // (D-F04-113); the real binary accepts nothing but a built-in release.
            accept: TrustLevel::Development,
        };
        if let Handled::Unreadable(why) = helper.handle(request) {
            return Elevated::Unavailable(why);
        }
        if let Err(why) = self.keep(&system, stood) {
            return Elevated::Unavailable(format!("the stand-in's system: {why}"));
        }
        let last = match ledger.about(&run_id, journal_seq) {
            Ok(lines) => lines.into_iter().last(),
            Err(error) => return Elevated::Unavailable(error.to_string()),
        };
        let Some(last) = last else {
            return Elevated::Unavailable("the helper wrote nothing for this action".to_owned());
        };
        // A restart the helper carried out is a new boot of the stand-in.
        if op == Some(HelperOp::Restart) && last.line == fire_types::helper::LedgerEvent::Done {
            let next = format!("{}-restarted", self.boot_now());
            if let Err(error) = std::fs::write(self.file("boot"), next) {
                return Elevated::Unavailable(error.to_string());
            }
        }
        Elevated::Ended {
            line: last.line,
            code: last.code,
            detail: last.detail,
        }
    }
}

impl Personal for Standin {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        Elevation::before(self, body)
    }

    fn set(&self, body: &ActionBody) -> Result<(), String> {
        let (mut system, stood) = self.system()?;
        fire_helper::set_personal(&mut system, body).map_err(|error| error.to_string())?;
        self.keep(&system, stood)
    }

    fn restore(
        &self,
        setting: &str,
        key: &str,
        before: Option<&BeforeState>,
    ) -> Result<(), String> {
        let (mut system, stood) = self.system()?;
        fire_helper::restore_personal(&mut system, setting, key, before)
            .map_err(|error| error.to_string())?;
        self.keep(&system, stood)
    }
}

impl Waiting for Standin {
    fn boot(&self) -> Result<String, String> {
        Ok(self.boot_now())
    }

    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        let mut hooks = self.hooks();
        if !hooks.contains(&run) {
            hooks.push(run);
        }
        self.keep_hooks(&hooks).map(|()| true)
    }

    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        let mut hooks = self.hooks();
        hooks.retain(|hook| *hook != run);
        self.keep_hooks(&hooks)
    }
}

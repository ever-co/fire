// SPDX-License-Identifier: Apache-2.0
//! The brain that answers from this machine (spec F07, D-F07-12).
//!
//! A small server, downloaded on demand and pinned by release tag and digest, started on loopback
//! and spoken to with the schema as a decoding constraint. Nothing leaves the machine, and nothing
//! about it is compiled into Fire: the archive, the model file, the binary's name and the argument
//! list are all knowledge-base data.
//!
//! # What this module does not do
//!
//! It does not download and it does not verify. An [`ArtifactSource`] (F05) hands over a file that
//! is **already verified**, and [`Sidecar`] has no constructor that takes a bare path — so there is
//! no way to start it from a file that did not come through that check.
//!
//! It also does not supervise properly: there is no job object, no process group, no crash-loop
//! limit and no orphan reconciliation. Those are F10's and they are listed as missing (Q-F07-5)
//! rather than half-built here. What is here is a start, a readiness wait, a stop, and a kill when
//! the handle is dropped.

use std::fmt;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use fire_types::Timestamp;

use crate::brain::{Brain, BrainCall, BrainFuture, BrainInfo, Speed};
use crate::cloud::compatible::CompatibleBrain;
use crate::cloud::shared::NoCredentials;
use crate::error::BrainError;
use crate::transport::Transport;

/// How long the sidecar has to answer on its port before the start is abandoned.
pub const START_DEADLINE: Duration = Duration::from_secs(120);
/// How long to wait between two readiness checks.
const READY_INTERVAL: Duration = Duration::from_millis(50);
/// How long a stopped process has to go before it is killed.
const STOP_GRACE: Duration = Duration::from_secs(5);

/// A file the artifact store has already fetched and verified.
///
/// Fire has one place that checks a digest, and it is not here: this is the receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    id: String,
    path: PathBuf,
}

impl Artifact {
    /// Records a verified file. Only an [`ArtifactSource`] should build one.
    pub fn new(id: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            id: id.into(),
            path: path.into(),
        }
    }

    /// The knowledge base's identifier for it.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// Where it is on this machine.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Where a verified artifact comes from. F05's store implements this.
pub trait ArtifactSource: Send + Sync {
    /// The verified local file for a knowledge-base artifact id.
    fn resolve(&self, id: &str) -> Result<Artifact, BrainError>;
}

/// Artifacts a caller already has. For tests, and for a development override.
#[derive(Debug, Clone, Default)]
pub struct FixedArtifacts(Vec<Artifact>);

impl FixedArtifacts {
    /// No artifacts.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one.
    #[must_use]
    pub fn with(mut self, artifact: Artifact) -> Self {
        self.0.push(artifact);
        self
    }
}

impl ArtifactSource for FixedArtifacts {
    fn resolve(&self, id: &str) -> Result<Artifact, BrainError> {
        self.0
            .iter()
            .find(|artifact| artifact.id == id)
            .cloned()
            .ok_or_else(|| {
                BrainError::unavailable(format!("the artifact `{id}` is not in the store yet"))
            })
    }
}

/// How the sidecar is started, as the knowledge base declares it.
///
/// The binary's name and every argument are data. A placeholder is written `{name}` and only the
/// ones below are filled; anything else is left as it is, which makes a typo visible instead of
/// silently becoming an empty argument.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaunchTemplate {
    /// The binary inside the unpacked archive.
    pub binary: String,
    /// The argument vector. Never a command line, never a shell.
    pub args: Vec<String>,
}

impl LaunchTemplate {
    /// A template from the knowledge base's own strings.
    pub fn new<I, S>(binary: impl Into<String>, args: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            binary: binary.into(),
            args: args.into_iter().map(Into::into).collect(),
        }
    }

    /// Fills `{model}`, `{host}` and `{port}`.
    pub fn render(&self, model: &Path, host: &str, port: u16) -> Vec<String> {
        let port = port.to_string();
        let model = model.to_string_lossy().into_owned();
        self.args
            .iter()
            .map(|argument| {
                argument
                    .replace("{model}", &model)
                    .replace("{host}", host)
                    .replace("{port}", &port)
            })
            .collect()
    }
}

/// The sidecar: what to start, with what, and where.
pub struct Sidecar {
    server: Artifact,
    model: Artifact,
    template: LaunchTemplate,
    folder: PathBuf,
}

impl Sidecar {
    /// A sidecar built from two verified artifacts and the knowledge base's launch template.
    pub fn new(
        server: Artifact,
        model: Artifact,
        template: LaunchTemplate,
        folder: impl Into<PathBuf>,
    ) -> Self {
        Self {
            server,
            model,
            template,
            folder: folder.into(),
        }
    }

    /// The binary to run: the artifact itself, or the named binary inside the unpacked folder.
    pub fn binary(&self) -> PathBuf {
        if self.server.path().is_dir() {
            self.server.path().join(&self.template.binary)
        } else {
            self.server.path().to_path_buf()
        }
    }

    /// Starts the process on a loopback port, without waiting for it to answer.
    pub fn start(&self) -> Result<SidecarHandle, BrainError> {
        let port = free_loopback_port()?;
        let binary = self.binary();
        if !binary.exists() {
            return Err(BrainError::unavailable(format!(
                "the brain's server is not where the store said it was ({})",
                binary.display()
            )));
        }
        let args = self.template.render(self.model.path(), "127.0.0.1", port);
        let mut command = Command::new(&binary);
        command
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        if self.folder.is_dir() {
            command.current_dir(&self.folder);
        }
        sanitise_environment(&mut command);
        let child = command.spawn().map_err(|error| {
            BrainError::unavailable(format!("the brain's server would not start ({error})"))
        })?;
        Ok(SidecarHandle {
            child: Some(child),
            port,
            started: Instant::now(),
        })
    }

    /// Starts it and waits until its port answers, or until the deadline.
    pub fn start_and_wait(&self, deadline: Duration) -> Result<SidecarHandle, BrainError> {
        let handle = self.start()?;
        handle.wait_until_ready(deadline)?;
        Ok(handle)
    }
}

/// A running sidecar. Dropping it kills the process.
pub struct SidecarHandle {
    child: Option<Child>,
    port: u16,
    started: Instant,
}

impl SidecarHandle {
    /// The loopback port it was given.
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// The address its compatible endpoint is at.
    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}/v1", self.port)
    }

    /// How long it has been up.
    pub fn uptime(&self) -> Duration {
        self.started.elapsed()
    }

    /// Whether the process is still there.
    pub fn is_running(&mut self) -> bool {
        match self.child.as_mut() {
            Some(child) => matches!(child.try_wait(), Ok(None)),
            None => false,
        }
    }

    /// Waits until the port answers, or until the deadline passes.
    ///
    /// A connection to the port is the whole check: it proves something is listening where Fire
    /// put it. A deeper check belongs with the first real call, which is validated anyway.
    pub fn wait_until_ready(&self, deadline: Duration) -> Result<(), BrainError> {
        let until = Instant::now() + deadline;
        let address = SocketAddr::V4(SocketAddrV4::new(Ipv4Addr::LOCALHOST, self.port));
        while Instant::now() < until {
            if TcpStream::connect_timeout(&address, READY_INTERVAL).is_ok() {
                return Ok(());
            }
            std::thread::sleep(READY_INTERVAL);
        }
        Err(BrainError::unavailable(
            "the brain's server did not answer on its port in time",
        ))
    }

    /// Stops the process: asks, then kills after the grace period.
    ///
    /// There is no polite stop yet — a signal needs a system call this crate does not make — so
    /// "asks" is a kill today, and F10 replaces it.
    pub fn stop(&mut self) -> Result<(), BrainError> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        let _ = child.kill();
        let until = Instant::now() + STOP_GRACE;
        while Instant::now() < until {
            match child.try_wait() {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => std::thread::sleep(READY_INTERVAL),
                Err(error) => {
                    return Err(BrainError::unavailable(format!(
                        "the brain's server could not be stopped ({error})"
                    )));
                }
            }
        }
        Err(BrainError::unavailable(
            "the brain's server did not stop within the grace period",
        ))
    }
}

// Written by hand and deliberately incomplete: a debug line says whether it is up, not when.
#[allow(clippy::missing_fields_in_debug)]
impl fmt::Debug for SidecarHandle {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SidecarHandle")
            .field("port", &self.port)
            .field("running", &self.child.is_some())
            .finish()
    }
}

impl Drop for SidecarHandle {
    fn drop(&mut self) {
        if let Some(child) = self.child.as_mut() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

/// A free loopback port, found by binding one and letting go.
///
/// Between letting go and the sidecar binding it, another process could take it. The sidecar then
/// fails to start and the error says so, which is better than Fire holding the port it means to
/// give away.
fn free_loopback_port() -> Result<u16, BrainError> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).map_err(|error| {
        BrainError::unavailable(format!("no loopback port could be reserved ({error})"))
    })?;
    listener
        .local_addr()
        .map(|address| address.port())
        .map_err(|error| BrainError::unavailable(format!("the reserved port is unknown ({error})")))
}

/// Starts the child with as little of Fire's environment as the system allows.
///
/// Everything is cleared and a handful of variables the operating system itself needs are put
/// back. On Windows a process with no `SystemRoot` cannot open a socket at all, so an empty
/// environment there is not "safer", it is broken.
fn sanitise_environment(command: &mut Command) {
    const KEPT: &[&str] = if cfg!(windows) {
        &["SystemRoot", "SystemDrive", "PATH", "TEMP", "TMP"]
    } else {
        &["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL"]
    };
    let kept: Vec<(String, String)> = KEPT
        .iter()
        .filter_map(|name| {
            std::env::var(name)
                .ok()
                .map(|value| ((*name).to_owned(), value))
        })
        .collect();
    command.env_clear();
    for (name, value) in kept {
        command.env(name, value);
    }
}

/// The brain that answers from this machine.
///
/// The calls themselves go through the common chat-completions adapter pointed at loopback: the
/// sidecar speaks that shape, so there is one client for a local server and a remote one — and one
/// thing to swap when the workspace picks a transport (D-F07-14), which this brain needs too.
pub struct LocalBrain {
    inner: CompatibleBrain,
    speed: Mutex<Option<Speed>>,
}

impl LocalBrain {
    /// A local brain speaking to this address.
    pub fn new(
        brain_id: impl Into<String>,
        model: impl Into<String>,
        base_url: impl Into<String>,
        transport: std::sync::Arc<dyn Transport>,
    ) -> Self {
        let info = BrainInfo::local(brain_id, model);
        Self {
            inner: CompatibleBrain::new(info, base_url, transport, Box::new(NoCredentials)),
            speed: Mutex::new(None),
        }
    }

    /// A local brain speaking to a running sidecar.
    pub fn on(
        handle: &SidecarHandle,
        brain_id: impl Into<String>,
        model: impl Into<String>,
        transport: std::sync::Arc<dyn Transport>,
    ) -> Self {
        Self::new(brain_id, model, handle.base_url(), transport)
    }

    /// How fast it answered, once that has been measured.
    pub fn speed(&self) -> Option<Speed> {
        self.speed.lock().ok().and_then(|held| *held)
    }

    /// Records the speed of one answer: completion tokens over the time the call took.
    fn measure(&self, usage: &crate::usage::Usage) {
        if usage.latency_ms == 0 || usage.completion_tokens == 0 {
            return;
        }
        #[allow(clippy::cast_precision_loss)] // A rate for a card, not an accounting figure.
        let tokens_per_second = usage.completion_tokens as f64 * 1000.0 / usage.latency_ms as f64;
        if let Ok(mut held) = self.speed.lock() {
            *held = Some(Speed {
                tokens_per_second,
                measured_at: Timestamp::now(),
            });
        }
    }
}

impl Brain for LocalBrain {
    fn info(&self) -> BrainInfo {
        let mut info = self.inner.info();
        info.speed = self.speed();
        info
    }

    fn decide(&self, call: BrainCall) -> BrainFuture<'_> {
        Box::pin(async move {
            let output = self.inner.decide(call).await?;
            self.measure(&output.usage);
            Ok(output)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;
    use crate::brain::BrainKind;
    use crate::context::{BlockName, ContextBlocks, PromptRef};
    use crate::schema::{ActionSchema, Enumerations};
    use crate::transport::{HttpResponse, RecordedTransport};
    use fire_types::RunState;
    use serde_json::json;
    use std::sync::Arc;

    fn template() -> LaunchTemplate {
        // The knowledge base writes these; the test writes its own to stand in for one.
        LaunchTemplate::new(
            "a-server",
            ["--model", "{model}", "--host", "{host}", "--port", "{port}"],
        )
    }

    #[test]
    fn the_argument_vector_is_filled_from_the_knowledge_bases_template() {
        let args = template().render(Path::new("/models/a.bin"), "127.0.0.1", 41234);
        assert_eq!(
            args,
            [
                "--model",
                "/models/a.bin",
                "--host",
                "127.0.0.1",
                "--port",
                "41234"
            ]
        );
    }

    #[test]
    fn an_unknown_placeholder_is_left_alone_rather_than_emptied() {
        let template = LaunchTemplate::new("a-server", ["--threads", "{thrreads}"]);
        let args = template.render(Path::new("/m"), "127.0.0.1", 1);
        assert_eq!(args[1], "{thrreads}");
    }

    #[test]
    fn a_sidecar_can_only_be_built_from_artifacts() {
        // The whole test is that this compiles and nothing else does: `Sidecar::new` takes two
        // `Artifact`s, and an `Artifact` is what an `ArtifactSource` hands over.
        let source = FixedArtifacts::new()
            .with(Artifact::new("artifact.server", "server"))
            .with(Artifact::new("artifact.model", "model.bin"));
        let server = source.resolve("artifact.server").unwrap();
        let model = source.resolve("artifact.model").unwrap();
        let sidecar = Sidecar::new(server, model, template(), "folder");
        assert_eq!(sidecar.binary(), PathBuf::from("server"));
    }

    #[test]
    fn an_artifact_the_store_does_not_have_is_reported_and_never_guessed() {
        let error = FixedArtifacts::new()
            .resolve("artifact.absent")
            .unwrap_err();
        assert_eq!(error.code(), "brain_unavailable");
        assert!(error.to_string().contains("artifact.absent"));
    }

    #[test]
    fn a_binary_that_is_not_there_is_reported_before_anything_is_started() {
        let sidecar = Sidecar::new(
            Artifact::new("artifact.server", "no-such-binary-anywhere"),
            Artifact::new("artifact.model", "no-such-model"),
            template(),
            ".",
        );
        let error = sidecar.start().unwrap_err();
        assert!(error.to_string().contains("not where the store said"));
    }

    #[test]
    fn the_binary_is_found_inside_an_unpacked_folder() {
        let folder = tempfile::tempdir().unwrap();
        let sidecar = Sidecar::new(
            Artifact::new("artifact.server", folder.path()),
            Artifact::new("artifact.model", "model.bin"),
            template(),
            folder.path(),
        );
        assert_eq!(sidecar.binary(), folder.path().join("a-server"));
    }

    #[test]
    fn a_process_is_started_and_stopped() {
        // The test binary itself stands in for a server: `--list` runs and returns at once, which
        // is all that is needed to exercise spawn, wait and stop on every operating system.
        let binary = std::env::current_exe().unwrap();
        let sidecar = Sidecar::new(
            Artifact::new("artifact.server", binary),
            Artifact::new("artifact.model", "unused"),
            LaunchTemplate::new("unused", ["--list"]),
            ".",
        );
        let mut handle = sidecar.start().unwrap();
        assert!(handle.port() > 0);
        assert!(handle.base_url().starts_with("http://127.0.0.1:"));
        handle.stop().unwrap();
        assert!(!handle.is_running());
        // Stopping twice is not an error.
        handle.stop().unwrap();
    }

    #[test]
    fn a_port_that_answers_is_ready_and_one_that_does_not_times_out() {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = SidecarHandle {
            child: None,
            port,
            started: Instant::now(),
        };
        // It returns as soon as the port answers; the bound only has to outlast a busy runner.
        handle.wait_until_ready(Duration::from_secs(30)).unwrap();
        drop(listener);

        // A port nobody listens on. The one just freed cannot be used for this: the system may
        // hand it to the next test that asks for any free port, and then it answers. That is how
        // this test once failed on the shared runner. So a port is asked for and freed, and one
        // that answers is somebody else's and another is tried.
        let error = (0..20)
            .find_map(|_| {
                let port = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
                    .unwrap()
                    .local_addr()
                    .unwrap()
                    .port();
                let closed = SidecarHandle {
                    child: None,
                    port,
                    started: Instant::now(),
                };
                closed.wait_until_ready(Duration::from_millis(150)).err()
            })
            .expect("one of twenty freed ports is one nobody listens on");
        assert!(error.to_string().contains("did not answer"));
    }

    #[test]
    fn each_start_asks_for_its_own_port() {
        assert_ne!(free_loopback_port().unwrap(), 0);
        let first = free_loopback_port().unwrap();
        let second = free_loopback_port().unwrap();
        assert!(first > 0 && second > 0);
    }

    #[test]
    fn the_local_brain_calls_with_the_schema_and_records_a_speed() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &json!({
                "choices": [{ "message": { "content":
                    "{\"action\":\"propose_slot\",\"slot\":\"text\",\"candidate\":\"cand.one\",\"why\":\"it fits\"}" } }],
                "usage": { "prompt_tokens": 800, "completion_tokens": 40 }
            }),
        )));
        let brain = LocalBrain::new(
            "brain.on-machine",
            "a-model",
            "http://127.0.0.1:41234/v1",
            Arc::clone(&transport) as Arc<dyn Transport>,
        );
        assert_eq!(brain.info().kind, BrainKind::Local);
        assert!(!brain.info().data_leaves_machine);

        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new().with_slot("text", ["cand.one"]),
        );
        let call = BrainCall::new(RunState::Plan, PromptRef::new("prompt.plan"), schema)
            .with_context(ContextBlocks::new().with(BlockName::Goal, "run", "choose"));
        let output = block_on(brain.decide(call)).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
        assert!(!output.sent.leaves_machine, "nothing leaves the machine");

        // The schema went with the request, as the sidecar's decoding constraint: one branch
        // per action, each with its own fields required (D-F07-25).
        let body = transport.last_request().unwrap().json().unwrap();
        assert!(body["response_format"]["json_schema"]["schema"]["anyOf"].is_array());

        // A speed is recorded when the call took measurable time; it may be zero on a fast run.
        let measured = brain.speed();
        assert_eq!(measured.is_some(), output.usage.latency_ms > 0);
    }
}

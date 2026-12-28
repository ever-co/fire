// SPDX-License-Identifier: Apache-2.0
//! The way from a supervisor to a container runtime (spec F10, D-F10-81, D-F10-101).
//!
//! An instance that runs as a container is started, looked at, stopped and removed through
//! [`ContainerCalls`], which the caller hands the supervisor. The calls are typed: this crate
//! writes no word of a runtime's command line — the one function that writes every `run` array
//! a runtime is handed is F04's (`fire_recipe::exec::InstanceContainers` wraps a run's
//! `Containers` as this trait) — and it starts no runtime itself. A test hands a recording one.

use std::collections::BTreeMap;
use std::time::Duration;

use fire_state::SecretValue;
use fire_types::ContainerRuntime;
use fire_types::service::InspectedContainer;

/// The label that names the state root a container was started from: the SHA-256, in
/// hexadecimal, of the root's real path (D-F10-81, D-F10-105).
pub const ROOT_LABEL: &str = "co.ever.fire.root";

/// The label that names the instance a container runs.
pub const SERVICE_LABEL: &str = "co.ever.fire.service";

/// One folder of the machine a container is given (D-F10-104).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    /// The folder or file on this machine, as an absolute path.
    pub source: String,
    /// Where it appears inside the container: an absolute path there.
    pub target: String,
    /// Whether the container may only read it.
    pub read_only: bool,
}

/// What a container instance is started as, every value already text (D-F10-103, step 5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContainerStart {
    /// The container's name: `ever-fire-<service_id>`.
    pub name: String,
    /// Its labels, `key` to `value`.
    pub labels: BTreeMap<String, String>,
    /// The image by its digest: `<image>@sha256:<digest>`.
    pub reference: String,
    /// The port on the loopback address of this machine, and the port inside it is published
    /// to. On the loopback address only.
    pub publish: (u16, u16),
    /// The folders it is given.
    pub mounts: Vec<Mount>,
    /// Whether it is given every card.
    pub gpus: bool,
    /// Its shared-memory size, in mebibytes (D-F10-124). `None`: the runtime's default.
    pub shm_mib: Option<u32>,
    /// Its environment values, by name. The secret is none of them.
    pub env: BTreeMap<String, String>,
    /// The start's secret, by the name of each variable the definition puts it in (D-F10-132).
    /// It is apart from `env` because a runtime's command line is read by every user of the
    /// machine: whoever writes that line names the variable and leaves the value out, and hands
    /// the value to the runtime's program in its own environment.
    pub secrets: BTreeMap<String, SecretValue>,
    /// The arguments after the image, element for element.
    pub args: Vec<String>,
    /// The user and group its process runs as, `<uid>:<gid>`: the engines' account at system
    /// scope (spec F19, D-F19-70). `None`: the image's own.
    pub user: Option<String>,
    /// The ids of the groups its process is in beside its own: the account's device groups
    /// (spec F19, D-F19-74). Empty without a user.
    pub groups: Vec<u32>,
}

/// The way to a container runtime for an instance (D-F10-101). The runtime's own program is
/// the probe's, never one from the search path; what each call asks is the runtime's
/// documented command line, written outside this crate.
pub trait ContainerCalls {
    /// The digest the runtime holds for the image `reference`. `None`: it holds none.
    fn holds(&self, runtime: ContainerRuntime, reference: &str) -> Result<Option<String>, String>;

    /// Starts the container, detached, never pulling, and says the runtime's id of it once it
    /// started. It is not watched.
    fn start(
        &self,
        runtime: ContainerRuntime,
        container: &ContainerStart,
    ) -> Result<String, String>;

    /// The container `name` as the runtime reports it. `None`: there is no such container.
    fn inspect(
        &self,
        runtime: ContainerRuntime,
        name: &str,
    ) -> Result<Option<InspectedContainer>, String>;

    /// Asks the runtime to stop the container `name`, waiting at most `grace` before it ends
    /// it, and until the runtime reports it ended. One that is not there is no failure.
    fn stop(&self, runtime: ContainerRuntime, name: &str, grace: Duration) -> Result<(), String>;

    /// Removes the container `name`, ending it first. One that is not there is no failure.
    fn remove(&self, runtime: ContainerRuntime, name: &str) -> Result<(), String>;

    /// The names of every container carrying the label `label` (`key=value`), running or not.
    fn list(&self, runtime: ContainerRuntime, label: &str) -> Result<Vec<String>, String>;
}

/// The value of [`ROOT_LABEL`] for the state root at `root`: the SHA-256, in hexadecimal, of
/// its real path as the system gives it — the same root reached by another spelling has the
/// same label.
pub fn root_label(root: &std::path::Path) -> String {
    use sha2::{Digest, Sha256};
    use std::fmt::Write as _;

    let real = std::fs::canonicalize(root).unwrap_or_else(|_| root.to_path_buf());
    let digest = Sha256::digest(real.to_string_lossy().as_bytes());
    let mut text = String::with_capacity(64);
    for byte in digest {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// The name a container instance is given (D-F10-81).
pub fn name_of(id: fire_types::ServiceId) -> String {
    format!("ever-fire-{id}")
}

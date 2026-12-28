// SPDX-License-Identifier: Apache-2.0
//! `container`, and the `fetch` of an image (spec F04, D-F04-87, D-F04-131).
//!
//! What a runtime is asked is an argument array this module writes, and nothing else: a runtime
//! is started by the [`Containers`](crate::Containers) the command hands the executor, from the
//! probe's table, never from the search path. The array never holds a privileged container, the
//! host's network or processes, an added capability, a relaxed security option or the runtime's
//! own socket — nothing here can write one — and a port is published on the loopback address
//! only.

use std::collections::BTreeMap;
use std::time::Duration;

use fire_types::action::PublishedPort;
use fire_types::kb::ArtifactPin;
use fire_types::recipe::{ContainerDevice, RunExpect};
use fire_types::{ActionCode, ContainerRuntime, Object, RunId};
use serde_json::json;

use super::End;
use crate::effects::{Cancel, ContainerEnd, Containers, Limits};

/// The label every container Fire starts carries, with the run's id: what tells a person — and
/// a later sweep — which run a container is of.
pub(crate) const RUN_LABEL: &str = "co.ever.fire.run";

/// The image a pin names, by its digest: `<image>@sha256:<digest>`, and the digest a runtime
/// must then hold (`sha256:<digest>`). The digest is the pin's own; an image that names another
/// is refused, never pulled.
pub(crate) fn reference(pin: &ArtifactPin) -> Result<(String, String), String> {
    let Some(image) = pin.image.as_deref() else {
        return Err(format!("the pin `{}` is not a container image", pin.id));
    };
    let digest = format!("sha256:{}", pin.sha256);
    let (name, stated) = match image.split_once('@') {
        Some((name, stated)) => (name, Some(stated)),
        None => (image, None),
    };
    if stated.is_some_and(|stated| stated != digest) || name.is_empty() || name.starts_with('-') {
        return Err(format!(
            "the pin `{}` names an image that is not the one its digest pins",
            pin.id
        ));
    }
    Ok((format!("{name}@{digest}"), digest))
}

/// The name a container of a run's action is given: one per action of a run, the same on every
/// attempt, so that a kept one is found again.
pub(crate) fn name_of(run: RunId, n: u32) -> String {
    format!("ever-fire-{run}-{n}")
}

/// One folder of the machine a container is given.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Volume {
    /// Its absolute place on this machine.
    pub(crate) source: String,
    /// Where it appears inside the container.
    pub(crate) target: String,
    /// Whether the container may only read it.
    pub(crate) read_only: bool,
}

/// What a container is started with, every value already text.
pub(crate) struct Spec<'a> {
    pub(crate) runtime: ContainerRuntime,
    pub(crate) name: &'a str,
    /// Its labels, `key` to `value`: a step's names its run, an instance's its root and itself.
    pub(crate) labels: Vec<(String, String)>,
    pub(crate) reference: &'a str,
    pub(crate) ports: &'a [PublishedPort],
    /// Each folder: its absolute place on this machine, where it appears inside, and whether
    /// it is only read.
    pub(crate) volumes: Vec<Volume>,
    pub(crate) devices: &'a [ContainerDevice],
    pub(crate) gpus: bool,
    /// The shared-memory size, in mebibytes (spec F10, D-F10-124). `None`: the runtime's
    /// default, and nothing is said of it.
    pub(crate) shm_mib: Option<u32>,
    pub(crate) env: BTreeMap<String, String>,
    /// The variables whose value is a secret: named here, and nothing more. The runtime's
    /// program takes each value from its own environment (spec F10, D-F10-132).
    pub(crate) secrets: Vec<&'a str>,
    pub(crate) args: Vec<String>,
    /// The user and group the container's process runs as, `<uid>:<gid>` (spec F19,
    /// D-F19-70, D-F19-75). `None`: the image's own.
    pub(crate) user: Option<&'a str>,
    /// The ids of the groups it is in beside its own: the account's device groups (spec F19,
    /// D-F19-74).
    pub(crate) groups: &'a [u32],
}

/// The argument array of `<runtime> run` (D-F04-87): started detached and watched, never pulled
/// here, named and labelled — a step's with its run, an instance's with its root and itself
/// (F10, D-F10-101); with no network unless it publishes a port, and then only on the loopback
/// address; each folder of Fire's, read-only where it is only read; the two device words; every
/// NVIDIA card the runtime's own way; the shared-memory size a definition states (F10,
/// D-F10-124); each environment value as one element; each secret's variable by its name alone
/// (F10, D-F10-132); the image by its digest; then the arguments. Every `run` array a runtime
/// is handed is written here.
pub(crate) fn arguments(spec: &Spec<'_>) -> Vec<String> {
    let mut args: Vec<String> = ["run", "--detach", "--pull", "never", "--name", spec.name]
        .map(str::to_owned)
        .to_vec();
    if let Some(user) = spec.user {
        args.push("--user".to_owned());
        args.push(user.to_owned());
        for group in spec.groups {
            args.push("--group-add".to_owned());
            args.push(group.to_string());
        }
    }
    for (key, value) in &spec.labels {
        args.push("--label".to_owned());
        args.push(format!("{key}={value}"));
    }
    if spec.ports.is_empty() {
        args.extend(["--network", "none"].map(str::to_owned));
    }
    for port in spec.ports {
        args.push("-p".to_owned());
        args.push(format!("127.0.0.1:{}:{}", port.host, port.container));
    }
    for mount in &spec.volumes {
        args.push("-v".to_owned());
        let mut volume = format!("{}:{}", mount.source, mount.target);
        if mount.read_only {
            volume.push_str(":ro");
        }
        args.push(volume);
    }
    for device in spec.devices {
        args.push("--device".to_owned());
        args.push(
            match device {
                ContainerDevice::Dri => "/dev/dri",
                ContainerDevice::Kfd => "/dev/kfd",
            }
            .to_owned(),
        );
    }
    if spec.gpus {
        match spec.runtime {
            ContainerRuntime::Podman => {
                args.extend(["--device", "nvidia.com/gpu=all"].map(str::to_owned));
            }
            _ => args.extend(["--gpus", "all"].map(str::to_owned)),
        }
    }
    if let Some(size) = spec.shm_mib {
        args.push("--shm-size".to_owned());
        args.push(format!("{size}m"));
    }
    for (name, value) in &spec.env {
        args.push("-e".to_owned());
        args.push(format!("{name}={value}"));
    }
    for name in &spec.secrets {
        args.push("-e".to_owned());
        args.push((*name).to_owned());
    }
    args.push(spec.reference.to_owned());
    args.extend(spec.args.iter().cloned());
    args
}

/// What stands before a container is started (D-F04-131), as the action's end when it is not
/// started: a kept one of its name made from the image's digest is in place, one made from
/// another is `DEST_EXISTS`; an image the runtime does not hold by the pin's digest is
/// `PARAM_UNRESOLVED` — its `fetch` comes first. `None`: it is started.
pub(super) fn standing(
    containers: &dyn Containers,
    runtime: ContainerRuntime,
    (reference, digest): (&str, &str),
    name: &str,
    remove: bool,
) -> Option<End> {
    if !remove {
        match containers.exists(runtime, name) {
            Ok(None) => {}
            Ok(Some(made_from)) if made_from == digest => {
                return Some(End::already(super::object(&[("container", json!(name))])));
            }
            Ok(Some(_)) => {
                return Some(End::failed(
                    ActionCode::DestExists,
                    "a container of that name was made from another image",
                ));
            }
            Err(why) => return Some(End::failed(ActionCode::CheckFailed, why)),
        }
    }
    match containers.holds(runtime, reference) {
        Ok(Some(held)) if held == digest => None,
        Ok(_) => Some(End::failed(
            ActionCode::ParamUnresolved,
            "the runtime does not hold the image by the pin's digest: its `fetch` comes first",
        )),
        Err(why) => Some(End::failed(ActionCode::CheckFailed, why)),
    }
}

/// One container run, watched (D-F04-131).
pub(super) struct Watch<'w> {
    pub(super) containers: &'w dyn Containers,
    pub(super) runtime: ContainerRuntime,
    pub(super) name: &'w str,
    pub(super) arguments: &'w [String],
    pub(super) seconds: u32,
    pub(super) place: &'w super::run::Place<'w>,
    pub(super) expect: Option<&'w RunExpect>,
    pub(super) limits: Limits,
}

impl Watch<'_> {
    /// Starts the container and watches it until it ends, its time is up or `cancel` is set;
    /// what it wrote is judged as a `run` step's output is.
    pub(super) fn watched(&self, cancel: &Cancel) -> End {
        let ended = self.containers.run(
            self.runtime,
            (self.name, self.arguments),
            Duration::from_secs(u64::from(self.seconds)),
            cancel,
        );
        let mut end = match ended {
            Ok(ContainerEnd::Exited { code, output }) => {
                let judged =
                    super::run::judged(self.place, code, &output, self.expect, &self.limits);
                let mut end = match judged.code {
                    None => End::ok(Object::new(), None),
                    Some(code) => End::failed(code, judged.detail),
                };
                end.outputs.extend(judged.outputs);
                end
            }
            Ok(ContainerEnd::TimedOut) => End::failed(
                ActionCode::RunTimeout,
                "the container was still running when its time was up, and was ended",
            ),
            Ok(ContainerEnd::Cancelled) => End::failed(
                ActionCode::Cancelled,
                "stopped while the container ran; the container was ended",
            ),
            Err(why) => End::failed(ActionCode::SpawnRefused, why),
        };
        end.outputs.insert("container".to_owned(), json!(self.name));
        end
    }
}

/// The runtime's kind as an undo record keeps it, and back.
pub(crate) fn word_of(runtime: ContainerRuntime) -> String {
    crate::finding::word(&runtime)
}

pub(crate) fn runtime_of(word: &str) -> Option<ContainerRuntime> {
    [ContainerRuntime::Docker, ContainerRuntime::Podman]
        .into_iter()
        .find(|runtime| word_of(*runtime) == word)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use fire_types::action::ContainerMount;
    use serde_json::json;

    fn pin(image: &str) -> ArtifactPin {
        serde_json::from_value(json!({
            "id": "example.image", "kind": "container-image", "image": image,
            "bytes": 5, "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "licence": "Apache-2.0", "supply_chain": "hashed-archive"
        }))
        .unwrap()
    }

    #[test]
    fn an_image_is_named_by_the_pins_digest_and_no_other() {
        let digest = "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
        let (reference, held) = reference(&pin("registry.example/engine")).unwrap();
        assert_eq!(reference, format!("registry.example/engine@{digest}"));
        assert_eq!(held, digest);
        // The same digest written into the image is the same image.
        assert_eq!(
            super::reference(&pin(&format!("registry.example/engine@{digest}")))
                .unwrap()
                .0,
            reference
        );
        // Another digest, or a name that would read as an option, is refused.
        assert!(super::reference(&pin("registry.example/engine@sha256:00")).is_err());
        assert!(super::reference(&pin("--privileged")).is_err());
    }

    fn spec<'a>(
        runtime: ContainerRuntime,
        ports: &'a [PublishedPort],
        mounts: &'a [ContainerMount],
        devices: &'a [ContainerDevice],
    ) -> Spec<'a> {
        Spec {
            runtime,
            name: "ever-fire-run-3",
            labels: vec![(
                RUN_LABEL.to_owned(),
                "run_01JD3W5N8Q0000000000000002".to_owned(),
            )],
            reference: "registry.example/engine@sha256:ab",
            ports,
            volumes: mounts
                .iter()
                .map(|mount| Volume {
                    source: format!("/state/{}", mount.source),
                    target: mount.target.clone(),
                    read_only: mount.read_only,
                })
                .collect(),
            devices,
            gpus: true,
            shm_mib: None,
            env: [("EXAMPLE_LEVEL".to_owned(), "2".to_owned())].into(),
            secrets: Vec::new(),
            args: vec!["--example".to_owned(), "4".to_owned()],
            user: None,
            groups: &[],
        }
    }

    #[test]
    fn the_argument_array_is_the_one_the_spec_writes_and_nothing_wider() {
        let mounts = [ContainerMount {
            source: "models/example".to_owned(),
            target: "/models".to_owned(),
            read_only: true,
        }];
        let devices = [ContainerDevice::Dri, ContainerDevice::Kfd];
        let quiet = arguments(&spec(ContainerRuntime::Docker, &[], &mounts, &devices));
        assert_eq!(
            quiet,
            [
                "run",
                "--detach",
                "--pull",
                "never",
                "--name",
                "ever-fire-run-3",
                "--label",
                "co.ever.fire.run=run_01JD3W5N8Q0000000000000002",
                "--network",
                "none",
                "-v",
                "/state/models/example:/models:ro",
                "--device",
                "/dev/dri",
                "--device",
                "/dev/kfd",
                "--gpus",
                "all",
                "-e",
                "EXAMPLE_LEVEL=2",
                "registry.example/engine@sha256:ab",
                "--example",
                "4",
            ]
        );
        // A published port is on the loopback address, and the container then has a network.
        let ports = [PublishedPort {
            host: 18080,
            container: 8080,
        }];
        let serving = arguments(&spec(ContainerRuntime::Podman, &ports, &[], &[]));
        assert!(
            serving
                .windows(2)
                .any(|pair| pair == ["-p", "127.0.0.1:18080:8080"])
        );
        assert!(!serving.iter().any(|arg| arg == "none"));
        // Podman gives the cards its own way.
        assert!(
            serving
                .windows(2)
                .any(|pair| pair == ["--device", "nvidia.com/gpu=all"])
        );
        // Nothing the spec forbids is ever written.
        for written in [quiet, serving] {
            for forbidden in [
                "--privileged",
                "--cap-add",
                "--security-opt",
                "--pid",
                "--ipc",
                "--rm",
            ] {
                assert!(!written.iter().any(|arg| arg == forbidden), "{forbidden}");
            }
            assert!(!written.iter().any(|arg| arg.contains("docker.sock")));
            assert!(!written.iter().any(|arg| arg == "host"));
            // Without a user, the image's own: no `--user`, and no group.
            assert!(!written.iter().any(|arg| arg == "--user"));
            assert!(!written.iter().any(|arg| arg == "--group-add"));
        }
        // F19's A-F19-32 (D-F19-70): the engines' account's ids, right after the name.
        let as_account = arguments(&Spec {
            user: Some("999:998"),
            ..spec(ContainerRuntime::Docker, &[], &[], &[])
        });
        assert_eq!(
            as_account[4..8],
            ["--name", "ever-fire-run-3", "--user", "999:998"]
        );
        assert!(!as_account.iter().any(|arg| arg == "--group-add"));
        // F19's A-F19-36 (D-F19-74): one `--group-add` for each device group, after the user.
        let with_groups = arguments(&Spec {
            user: Some("999:998"),
            groups: &[109, 44],
            ..spec(ContainerRuntime::Podman, &[], &[], &[])
        });
        assert_eq!(
            with_groups[6..12],
            [
                "--user",
                "999:998",
                "--group-add",
                "109",
                "--group-add",
                "44"
            ]
        );
        // Groups are the account's: without a user none is written.
        let groups_alone = arguments(&Spec {
            groups: &[109],
            ..spec(ContainerRuntime::Docker, &[], &[], &[])
        });
        assert!(!groups_alone.iter().any(|arg| arg == "--group-add"));
    }

    /// F10's A-F10-53 (D-F10-124): a stated shared-memory size, in mebibytes, after the cards
    /// and before the environment; none stated, none written.
    #[test]
    fn a_stated_shared_memory_size_is_written_and_none_is_not() {
        let with_shm = arguments(&Spec {
            shm_mib: Some(2048),
            ..spec(ContainerRuntime::Docker, &[], &[], &[])
        });
        let at = with_shm.iter().position(|arg| arg == "--shm-size").unwrap();
        assert_eq!(with_shm[at + 1], "2048m");
        assert_eq!(with_shm[at - 2..at], ["--gpus", "all"]);
        assert_eq!(with_shm[at + 2], "-e");
        assert!(
            !arguments(&spec(ContainerRuntime::Podman, &[], &[], &[]))
                .iter()
                .any(|arg| arg.starts_with("--shm"))
        );
    }

    /// F10's A-F10-58 (D-F10-132): a secret's variable is named, after the values and before the
    /// image, and no `=` follows it: both runtimes then take the value from their own
    /// environment.
    #[test]
    fn a_secrets_variable_is_named_and_never_given_a_value() {
        for runtime in [ContainerRuntime::Docker, ContainerRuntime::Podman] {
            let written = arguments(&Spec {
                secrets: vec!["EXAMPLE_KEY"],
                ..spec(runtime, &[], &[], &[])
            });
            let at = written.iter().position(|arg| arg == "EXAMPLE_KEY").unwrap();
            assert_eq!(
                written[at - 3..at + 2],
                [
                    "-e",
                    "EXAMPLE_LEVEL=2",
                    "-e",
                    "EXAMPLE_KEY",
                    "registry.example/engine@sha256:ab"
                ]
            );
        }
    }

    #[test]
    fn a_runtime_is_kept_by_its_word() {
        for runtime in [ContainerRuntime::Docker, ContainerRuntime::Podman] {
            assert_eq!(runtime_of(&word_of(runtime)), Some(runtime));
        }
        assert_eq!(runtime_of("lxc"), None);
    }
}

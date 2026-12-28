# F10 — plan

How [spec.md](spec.md) is built. One new crate, `fire-engines`, synchronous, with one module that may call the
operating system; two new modules in `fire-types`; and one program for tests that is never shipped.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (addition) | — | none new |
| `fire-engines` | `fire-types`, `fire-state`, `fire-probe` (for the one reading of system memory), `fire-kb` with its default features off, `fire-net` for the loopback client the probes use (`AR-F03-4`, F11's request) | `serde`, `serde_json`, `thiserror`, `sha2`, `getrandom` (the per-start secret); `windows` on Windows and `libc` elsewhere, both already in the workspace; `tempfile` in tests only |
| `fire-standin-engine` (new, a library and a binary; `publish = false`, not a member of any release build; a dependency of tests only, D-F10-39) | the standard library only | none |

The `windows` dependency gains the features for job objects, process creation with attributes, process memory
counters and socket options. No crate links a vendor kit (D-F17-4): both families of targets already link
these through the toolchains the pipeline carries.

## Modules of `fire-types`

| Module | Contents |
|---|---|
| `service` | `ServiceDefinition` and its parts (following `service.schema.json`), `ServiceRecord`, `MemoryClaim`, `ServiceState`, `ServiceStatus`, `PidRecord`, `ExitReport`, `StartError` |
| `measure` | `ProcessSample`, `SampleScope`, `LoadSample`, `LoadReport` |

## Modules of `fire-engines`

| Module | Contents |
|---|---|
| `os` | the only module that calls the system: containment, creation time of a process, memory counters, processor time, the exclusive socket option. `#![allow(unsafe_code)]`, a reason at every use |
| `launch` | `LaunchSpec`, `launch`, `Child` (wait, poll, ask, stop, end), `Exit`; the only module that names the standard library's process type, and only for Linux and macOS (D-F10-30) |
| `program` | `VerifiedProgram` and its one way in, the check against an unpack manifest |
| `env` | the environment built from nothing: the closed base set per system, the folders pointed into the instance, the reserved names |
| `net` | `loopback_listener`, choosing a free port, "is this port held by someone else", the check of D-F10-16 |
| `definition` | reading a `ServiceDefinition` for an engine from the release; what each absent field means (spec §3.3) |
| `record` | `service.json`, `pid.json`, the instance's folder, through `fire-state` |
| `probe` | asking a `ready` or `proof` probe over the loopback client, with the secret; comparing the answer as the schema allows |
| `start` | the ten steps of the start, in order; `StartError`; the retry on a taken port |
| `state` | `ServiceState`, the closed table of moves |
| `restart` | counting ends inside ten minutes, the doubling pause, `degraded` |
| `stop` | ask, wait, make certain; ending everything when the supervisor is dropped or signalled |
| `reconcile` | the triple check of `pid.json` when a supervisor opens |
| `log` | the two log files, the redactor, the cut, the rotation; the signal match over the output's end |
| `sample` | `ProcessSample`, `load_begin` and `load_end`, `LoadReport` |
| `supervisor` | `Supervisor`: `open`, `register`, `start`, `stop`, `unregister`, `status`, `list`, `upstream`, `sample`, `shutdown` |
| `limits` | `Limits` |

## The functions other crates call

```text
VerifiedProgram::verify(&StateDir, &RelPath, &UnpackManifest, program) -> Result<VerifiedProgram, VerifyError>
launch(&StateDir, &StateLock, VerifiedProgram, &LaunchSpec, &Limits) -> Result<Child, LaunchError>
                                                                                // F04's `run`, and the supervisor (D-F10-31, D-F10-32)
  Child .wait(timeout) .wait_or_end(timeout) .ask(signal) .stop(signal, grace) .end() .poll()
        .id() .started() .log() .captured()
net::loopback_listener(port) -> io::Result<TcpListener>                         // F12

Supervisor::open(&StateDir, &StateLock, &dyn ReleaseFiles, Purpose, Limits) -> Supervisor   // reconciles first (D-F10-42)
  .reconciled() -> &[Reconciliation]                                             // what opening found
  .register(ServiceSpec, RunId, kb_release) -> Result<ServiceId, SupervisorError>
  .start(ServiceId, &AtomicBool) -> Result<Started { port, port_attempts, proven, loopback_checked, load }, SupervisorError>
  .restart(ServiceId, &AtomicBool)          .stop(ServiceId)          .unregister(ServiceId)
  .tend()                                                                        // sees ends, restarts within the limit (D-F10-43)
  .status(ServiceId) -> Option<ServiceStatus>   .list() -> Vec<ServiceStatus>    .record(ServiceId)
  .upstream(ServiceId) -> Option<Upstream>                                       // F11 only
  .sample(ServiceId) -> Option<ProcessSample>
  .load_begin(Option<ServiceId>) -> LoadMark   .load_end(&LoadMark, Option<ServiceId>) -> LoadSample
  .shutdown()                                                                    // also on drop
SupervisorError::start_failure() -> Option<&StartFailure>                        // the closed codes of D-F10-17
```

`Purpose` is `Run` or `Serve`; it decides whether D-F10-19's restarts are made. `ResolvedService` is what F04's
`resolve` produces from a definition and a recipe's parameters.

## The stand-in engine

A program of about three hundred lines, standard library only, that a fixture service definition starts. It
takes its port, its number of sequences, its context and a path as arguments, the secret from its environment,
and listens on `127.0.0.1`. It answers a readiness route, a completions route with a fixed stream of tokens,
and a route that reports what it was started with. Switches in its arguments make it: exit with a given code
before it is ready, print a given line first, never become ready, be ready and fail its proof, bind every
address, ignore the request to end, start a child of its own, hold a given amount of memory, spin a processor.
It exists so that every failure of spec §6 and of the path test can be made on any machine in a second, with no
download and no model. It is built by the workspace's tests and is in no release.

## Phases, and what can run beside what

1. **Types first** (with F04's, under F01): `service`, `measure`, their schemas, the
   contract points against `FIRE_KB_SCHEMA_DIR`.
2. **The launcher** — `os` (containment), `launch`, `env`, and the stand-in engine. It needs phase 1 only and
   unblocks F04's `run`. It runs beside F04's model half and F05's store.
3. **The start** — `net`, `definition`, `record`, `probe`, `start`, `state`, `log`. It needs the loopback
   client of `fire-net`.
4. **Staying up and going down** — `restart`, `stop`, `reconcile`, `supervisor`. After this F04's `service`
   kind and F11's router can be built against the real thing.
5. **Measuring** — `sample`, the report. It can be built beside phase 4 and is what F06 needs.
6. **Wiring** — `fire serve` opens the supervisor (with F12); the `services` resource; `fire status`.

Gate of each phase: its acceptance criteria on Windows, `cargo test -p
fire-engines`, the discipline tests, and clippy for the host, `x86_64-unknown-linux-gnu` and
`aarch64-apple-darwin`. The Linux and macOS paths of `os` are compiled and linted by the gate and **run** only
when the pipeline has a runner of that family; the spec says which acceptance that leaves unproven, by name.

## Details that matter

- **Created contained.** On Windows the process is created with the job in its attribute list, not assigned
  afterwards; on Linux the group and the parent-death request are made between the fork and the program, and
  the parent's id is compared again afterwards, so that a parent that died in between is noticed.
- **The secret** is a value of F01's `SecretValue` from the moment it is made; its debug output is
  `[redacted]`; it is registered with the redactor before the process is created.
- **One reading of memory.** `sample` calls the probe's function for available and total memory; it has no
  counter of its own for them.
- **Time.** Every duration is measured on the monotonic clock; every timestamp written is F01's `Timestamp`.
- **The signal match** reads at most `signal_scan_bytes` from the end of the redacted log, so that a line with
  an identity in it cannot become part of a report.

## What is deliberately not here

No lookup of a process by name, port or window. No adoption of a running process. No service of the operating
system. No container. No firewall rule (M4 adds one, through the helper only: §10.3). No reading of a graphics
card. No interpretation of any figure. Each is named in spec §2 with the milestone that builds it.

## M4 — an engine off the network, and a `run` step's writes (spec §10.3)

| Where | What |
|---|---|
| `fire_types::service` | `NetworkUse`, `Hardening.network`, `ServiceSpec.network`, `PidRecord.confinement`, `ServiceStatus.confinement` |
| `fire_types::confine` | `Confinement`, `Sandbox`, `ConfineNote`, `expected(system, kind, network)` — pure, every system |
| `fire_types::action` | `ActionPreview.confinement` |
| `fire_engines::confine` | the request (`Confine`), the Landlock rule set per version and the macOS profiles as plain values |
| `fire_engines::os::landlock` | the Landlock calls (Linux): the version, the rule set, the two calls in the child |
| `fire_engines::launch` | `LaunchSpec.confine`; macOS through `/usr/bin/sandbox-exec`; `Child::confinement` |
| `fire_engines::os::windows` | a `run` step created at low integrity, its folder labelled low |
| `fire_engines::supervisor` | the request from the record; `FirewallReader`; `pid.json` and the status carry what was applied |
| `fire_recipe` | resolve copies `network`; a `run` asks for its folder and writes `sandbox`; `os/firewall` |
| `fire_helper` | the firewall rule's read and write halves, `FakeSystem`'s, the action and its inverse |
| `fire-cli` | `fire status` prints the confinement; `fire plan` prints the expected one |

1. **Types, Linux, macOS, status**, the schemas and the view's generated files with them.
2. **Windows: a step at low integrity**.
3. **Windows: the firewall rule**.

Gate of each: the workspace's, the discipline test (the third `unsafe` file of `os` named, with its reason),
clippy for the host, `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`, the six cross-builds.

## M4 — a program per system (spec §10.1)

`fire_types::service::ProgramPath` (`One` or `PerSystem`), read untagged; the generated schema; the copy of the
signed schema follows the knowledge base's commit with `KR-53`. Nothing in `fire-engines` changes: an instance's
record holds the one path F04 chose (D-F04-103). Built together with F04's half.

## M6 — several engines, of several kinds, at once (spec §11)

| Where | What |
|---|---|
| `fire_types::service` | `LoadReport.beside`, `ServiceExec.container` (following `R-F-M6-9`), `PidRecord` for a container (its name, the image's digest, its start), the reserved names of D-F10-80 |
| `fire_types::confine` | the note `CONTAINER_NETWORK`; `expected` gains the container's row |
| `fire_types::measure` | `SampleScope::Container` (D-F10-81) |
| `fire_engines::supervisor` | `DeviceMemoryReader` and step 3 per pool (D-F10-76); `held()`; the order of resident starts; `beside` in the report; the release with its card reader (D-F10-78); a container's start, stop and reconciliation by label (D-F10-81) |
| `fire_engines::launch` | nothing new for a Python environment's interpreter: it is a `VerifiedProgram` from its environment's manifest |
| `fire_recipe` (F04) | `py_env` and its manifest (`AR-F04-M6-1`); `Containers` gains four calls (`AR-F04-M6-2`) |
| `fire_probe` (F02) | `os::free_gpu_memory()` for every vendor (`AR-F02-M6-1`) |
| `fire-cli` | `fire engines verify` (`AR-F15-M6-2`); the supervisor's thread answers F11's `load`, `unload`, `held` (with F12) |

1. **Types** with the rest of M6's, under F01.
2. **The card check, `held()`, one start at a time, the report**. Needs nothing new for
   NVIDIA cards (`free_gpu_memory` reads them since M4); for the other vendors, F02's `AR-F02-M6-1` — without it
   their cards answer "unknown" and the recording fake carries the tests.
3. **The release**. Needs nothing new: the card's process list is F02's since M4.
4. **A Python environment's program**, after F04's `py_env` (D-F04-143; the
   knowledge base's `KR-45`) and its manifest (`AR-F04-M6-1`).
5. **Containers on Linux**, after `AR-F04-M6-2`; compiled for Linux only, its tests over the
   recording `Containers` on every system.

Gate of each: the workspace's; the discipline test (no engine name, no runtime's command text outside F04's
real `Containers`); clippy for the host, `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`; the six
cross-builds.

| Risk | What is done about it |
|---|---|
| A card's free memory is read through a vendor library that hangs | the probe's own rule: a helper thread with a deadline, "unknown" past it (F02) |
| Serialised starts make a person wait for one load behind another | the wait is the honest one (Q-F10-12); the endpoint says `LOADING` with a `Retry-After` past `cold_wait` |
| A container left behind by a hard kill | the label names the state root, the reconciliation stops and removes only containers carrying it |
| A Python environment's modules are changed after install | not detected at a start, by design (D-F10-79); `fire engines verify` finds it, and the knowledge base's lock pins every wheel by hash at install |

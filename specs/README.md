# Ever Fire specs (F01–F20)

Behaviour is written here before it is built ([AGENTS.md](../AGENTS.md), "Spec first"). This file is the index:
which spec owns what, what it depends on, and when it is built. The decisions behind the split come from the
design; where a spec had to choose something the design left open, it says so as an open question with the
default it applied.

**Status.**

- **M0 to M4** — written and built: F01, F15, F17 and F20 for M0; F02, F03, F07 and F08 for M1; F05, F06, F09,
  F12 and F13 for M2; F04, F10 and F11 for M3, with the M4 sections of F02, F04 and F10. Proofs on real hardware
  other than a Windows x86-64 machine wait for a test machine of each family.
- **M5** — F12 §9 (the page served from the binary, its session, the first writing routes) and F13 §9 (the setup
  view, complete); built.
- **M6 (Fire's side)** — F11 §11 (every route, the four adapter shapes, media, jobs, residency), F10 §11 (several
  engines of several kinds), F06 §16 (every model type's cost, benchmark, calibration and tuning) and F09 §16 (a
  plan of several slots); built, its path run end to end on a real machine.
- **M7** — F14 (the dashboard), F16 (the desktop app), F17 §9 (releases per channel, installers and bundles, the
  per-user service, self-update with rollback, uninstall) and F18 (local telemetry, stats sharing, the ingest,
  measured priors); built, but for signing with the release signing keys and the code-signing certificates.
- **M8** — F19 (managed mode) and F20 §8 (the release checklist, the threat model), with F15 §9 indexing the new
  commands; written, being built.
- **Also written:** F09 §19 (a real brain's evaluation record for the knowledge base's brain gate, the failure
  set's format, and the evaluation set's new machines) and F20 §9 (the end-to-end suite in four tiers, and what the
  pipeline covers).
- **The knowledge base's requests** — the requests of its specs K11 to K18, triaged at the end of this file and
  decided in the specs it names; the table there marks what is built. The candidates tier (group C) is made
  concrete in F01 §8, F03 §12.4, F05 §11.3, F06 §18.3, F09 D-F09-142, F12 §10, F13 D-F13-99, F15 D-F15-61 and
  F18 D-F18-54; F03 §13, what a word this Fire does not know may cost, is built.

## How a spec is laid out

Each spec is a folder `Fnn-<slug>/` with two files:

| File | Holds |
|---|---|
| `spec.md` | what and why: numbered decisions `D-Fnn-k`, what it does per operating system, acceptance criteria `A-Fnn-k`, open questions `Q-Fnn-k`, each with the default applied |
| `plan.md` | how: types, crates, phases |

A spec keeps its F-number for life. When behaviour changes, the spec changes in the same pull request.

## Conventions every spec follows

- **Only what Fire works with is named.** Engines, runtimes and models that Fire installs are named plainly, and
  only where a spec needs them. Other products are not mentioned.
- **Nothing engine-specific in code.** A spec that needs a fact about an engine, driver, model or threshold names
  the knowledge-base file that must carry it instead of a constant.
- **Types** live in `fire-types` and are the single schema source (JSON Schema out, TypeScript out). A shared type
  grows additively; a breaking change is a new schema major.
- **Routes:** the control plane is under `/fire/v1/…`, the data plane under `/v1/…`. **Ids** are
  `<prefix>_<ULID>`.
- **State** is files under the state root, written through `fire-state` only.
- **Tests:** unit tests beside the code; recorded machine profiles drive planning tests, so a plan can be checked
  without the hardware; anything that changes a machine is tested against the simulated executor first.
- **Docs:** every spec ships its page in `docs/` in the same pull request as the behaviour.
- **Platforms:** every spec states what it does on Windows, Linux and macOS, on x86-64 and ARM64. "Not on this
  platform" is a stated decision with a reason, never an omission.

## Milestones

| Milestone | Name | Ends when |
|---|---|---|
| M0 | Foundations | the `fire` binary builds for six targets, and the state root is created and locked correctly |
| M1 | Probe, knowledge base, brains | the machine is described, the knowledge base is verified, a brain answers |
| M2 | A plan, and nothing else | `fire plan` prints a plan and changes nothing |
| M3 | The first path, end to end | one platform installs, serves, measures, tunes and undoes |
| M4 | Every platform, for text | the same path runs on every hardware family |
| M5 | The setup experience | a person completes setup in the browser |
| M6 | Every model type | text, embeddings, speech, image and video through one endpoint |
| M7 | Dashboard, desktop app, installers, updates, telemetry | signed installers, self-update, the dashboard |
| M8 | Ever One, hardening, release | managed mode, the release checklist |

## Boundaries at a glance

| ID | Spec | Owns (paths) | Depends on | Milestone |
|---|---|---|---|---|
| F01 | [State, journal and undo](F01-state-journal-undo/spec.md) | `crates/fire-types`, `crates/fire-state`, `schemas/` | — | M0 (undo exercised in M3) |
| F02 | Machine probe | `crates/fire-probe` | F01 | M1 (all vendors by M4) |
| F03 | [Knowledge-base client](F03-knowledge-base-client/spec.md) | `crates/fire-kb`, `crates/fire-types/src/kb/`, `schemas/kb/`, the `fire kb` commands | F01 | M1 |
| F04 | [Recipe engine and typed actions](F04-recipe-engine/spec.md) | `crates/fire-recipe`, `crates/fire-helper`, `crates/fire-types/src/recipe.rs`, `crates/fire-types/src/action.rs` | F01, F03, F05, F10 | M3 (elevated steps M4) |
| F05 | [Model catalog, store and downloads](F05-model-catalog-store/spec.md) | `crates/fire-store`, `crates/fire-types/src/catalog.rs`, `crates/fire-types/src/kb/model.rs` | F01, F03 | M2 (downloads M3, adoption M4) |
| F06 | [Estimator, benchmarks and tuning](F06-estimator-benchmarks-tuning/spec.md) | `crates/fire-estimate`, `crates/fire-bench`, `crates/fire-types/src/estimate.rs`, `crates/fire-types/src/kb/policy.rs`, `crates/fire-types/src/kb/priors.rs` | F02, F03, F05; F11 for benchmarks | M2 (benchmarks M3, other model types M6) |
| F07 | [Brains](F07-brains/spec.md) | `crates/fire-brain` | F01, F03 | M1 |
| F08 | [Ever sign-in and the hosted setup brain](F08-sign-in/spec.md) | `crates/fire-auth`, `services/setup-brain` | F07 | M1 |
| F09 | [Agent loop and evaluation harness](F09-agent-loop/spec.md) | `crates/fire-agent`, `crates/fire-eval`, the `fire plan` command | F02, F03, F05, F06, F07; F04 from M3 | M2 (execution M3) |
| F10 | [Engine supervision](F10-engine-supervision/spec.md) | `crates/fire-engines`, `crates/fire-standin-engine` (tests only, never shipped), `crates/fire-types/src/service.rs`, `crates/fire-types/src/measure.rs` | F01, F02, F03 | M3 (adopted services and containers M4) |
| F11 | [Local endpoint and router](F11-local-endpoint/spec.md) | `crates/fire-router`, `crates/fire-types/src/endpoint.rs` | F01, F03, F10 | M3 (text), M6 (all routes) |
| F12 | [Local API and server](F12-local-api/spec.md) | `crates/fire-server` | F01, F09, F11 | M2 (grows each milestone) |
| F13 | [Setup view](F13-setup-view/spec.md) | `apps/web`, but for `apps/web/src/dashboard` | F12 | M2 (minimal), M5 (complete) |
| F14 | [Dashboard](F14-dashboard/spec.md) | `apps/web/src/dashboard` | F12, F18 | M7 |
| F15 | [CLI](F15-cli/spec.md) | `crates/fire-cli` | F12 (F01 only in M0) | M0 (grows each milestone) |
| F16 | [Desktop app](F16-desktop-app/spec.md) | `apps/desktop` | F12, F13, F15, F17 | M7 |
| F17 | [Installers, signing and updates](F17-installers-signing-updates/spec.md) | `packaging/`, `crates/fire-update`, `crates/fire-launch`, `crates/xtask`, `.github/workflows/ci.yml` | F01, F15 | M7 (pipeline skeleton M0) |
| F18 | [Telemetry and stats sharing](F18-telemetry/spec.md) | `crates/fire-telemetry`, `crates/fire-types/src/telemetry.rs`, `services/stats-ingest` | F01, F02, F06 | M7 (sampling M3) |
| F19 | [Ever One integration and managed mode](F19-ever-one-managed/spec.md) | attachment and policy in `fire-server` / `fire-cli`; the fake controller in `tests/controller` | F04, F12, F15, F17, F18 | M8 (headless flags M3) |
| F20 | [Documentation and release readiness](F20-docs-release-readiness/spec.md) | `apps/docs`, `docs/`, `scripts/demo-*`, `scripts/e2e`, `apps/e2e` and `crates/fire-fuzz` (never shipped), the release checks of `crates/xtask` | all | M0 → M8 |
| F21 | [Fire Live boot image](F21-live-usb/spec.md) · [plan](F21-live-usb/plan.md) | `packaging/live`, `apps/desktop` | F03, F05, F16, F22, F23 | Live |
| F22 | [Local setup on live media](F22-live-brain/spec.md) · [plan](F22-live-brain/plan.md) | `fire-cli`, `fire-store`, `fire-brain` | F03, F05, F07, F09 | Live |
| F23 | [USB creator](F23-usb-creator/spec.md) · [plan](F23-usb-creator/plan.md) | `apps/creator` | F21 media format | Live |

No two specs own the same path, so each can be built on its own branch. `fire-types` is the one shared crate: a
change to it goes in as a small "types first" pull request under F01 that the others then consume.

---

## F01 — State, journal and undo

**Scope.** The shared types (`fire-types`: ids, the install record, settings, run, plan, journal, undo and
ownership records, with their JSON Schemas) and the one layer that touches the state root (`fire-state`):
directory layout per install scope and operating system, atomic file writes, the single-writer lock, the run store
(`run.json`, `plan.json`, `journal.jsonl`, `undo.jsonl`), the ownership manifest, undo-record capture and replay,
the redactor every write passes through, the admin token file, and access to the operating system's keychain with
the headless fallback.
**Not here.** What a step does (F04); what a plan contains (F09); metrics files (F18); knowledge-base files (F03).
**Depends on.** Nothing. **Milestone.** M0; undo and uninstall are proven in M3.

## F02 — Machine probe

**Scope.** `fire-probe`: the fast and full probes, the fact catalogue per operating system and vendor (GPU memory,
driver, compute capability, CPU features and core types, memory type and speed, storage, power, virtualisation,
Linux guests on Windows, containers), the quick measurements (memory bandwidth, disk read, GPU budget sanity,
optional download speed), the generic readers for model files and model stores driven by knowledge-base scan
specs, stable device ids, coded warnings, privacy rules, and golden-file tests from real machines.
**Not here.** The class, tags and usable-memory rules — those are knowledge-base data evaluated by F03. Estimation
(F06). Anything that writes outside a temp file.
**Depends on.** F01. **Milestone.** M1 for the first three machines; every vendor and the edge cases (hybrid
graphics, guests, containers, virtual machines, Windows on ARM) by M4.

## F03 — Knowledge-base client

**Scope.** `fire-kb`: fetch a bundle for the channel and schema major, verify signature, roles, policy,
anti-rollback, expiry, the archive hash, the unpack limits and every file hash, unpack atomically through
`fire-state`, expose the compiled indices as typed data, evaluate predicates, derive the profile summary from the
class rules, build and cache the lexical index, and serve the retrieval stages (filter, structured lookup, search,
token budget). Also the offline and expired behaviour, the development override (`--kb-source <dir>`), the host
allowlist that F05 enforces, the knowledge base's shapes in `fire-types` with the cross-repository drift test, and
the `fire kb` commands. The **bundle format contract** is written down in [spec.md](F03-knowledge-base-client/spec.md)
§3 as the normative statement of what Fire accepts, so the two repositories can be checked against one text.
**Not here.** Writing the knowledge base, its validator and compiler (they live in the knowledge-base repository;
this spec defines the contract they meet). Executing recipes (F04). Downloading an artifact (F05) — this spec
hands over the pin and the allowlist. The machine profile's content (F02); facts come through a trait.
**Depends on.** F01. **Milestone.** M1. **Built in M1:** everything above, the network transport included
(Q-F03-1). It is a pure-Rust client over a Rust TLS stack with its roots compiled in, shared with
F07 and F08 as `fire-net`; the six cross-builds link it and a CI step proves it opens a real connection.

## F04 — Recipe engine and typed actions

**Scope.** `fire-recipe`: the recipe model and its validator, variant selection, parameter resolution, the executor
for every step kind (`fetch` … `reboot`), safety-class computation, consent flags, the approval hand-off for S3
and S4, failure handling (declared alternatives, retry limits, plan amendment), undo-record production, and
resuming after a reboot. `fire-helper`: the elevated binary, its own re-verification of the knowledge-base
signature and artifact hashes, and how it is started per operating system.
**Not here.** Choosing which recipe to run (F09). Process supervision behind the `service` step (F10). Download
mechanics behind `fetch` (F05). Benchmark mechanics behind `benchmark` (F06).
**Depends on.** F01, F03, F05, F10. **Milestone.** M3 for S0–S2 steps; `fire-helper`, S3/S4 and reboot-resume in
M4. **Built in M3** ([spec.md](F04-recipe-engine/spec.md)): the step kinds a path with no elevation needs —
`fetch`, `unpack`, `run`, `write_file`, `service`, `probe`, `http_check`, `benchmark`, `wait` — and the one
built-in action that fetches a slot's model. The spec also carries the milestone's path test and the one list
of its new exit codes. **M4** ([spec.md](F04-recipe-engine/spec.md) §11): `fire-helper` (one verified
action per invocation, its own check of the release and the pins, a ledger only it writes), the S3/S4 hand-off,
the remaining step kinds, explicit rollback, `switch_variant`, restart and resume, the `tar.zst`/`tar.xz`
readers, the `run` sandbox and system scope — every system effect behind a trait with a recording fake, the
runtime proofs waiting for a test machine of each family.

## F05 — Model catalog, store and downloads

**Scope.** `fire-store`: the content-addressed artifact and model store, downloads by artifact id (ranged,
resumable, hashed while streaming, size-capped, host-allowlisted, bandwidth cap), gated-model handling with the
user's own hub token, disk planning, the catalog view over the knowledge base's model entries, adoption of files
found by the probe (link or reference, never move or delete, de-duplicate by size and hash), and garbage
collection of unreferenced blobs.
**Not here.** Model metadata itself (knowledge base). Whether a model fits or how fast it is (F06). Reading other
tools' stores (F02 produces the inventory; this spec consumes it).
**Depends on.** F01, F03. **Milestone.** M2 for the catalog; M3 downloads; M4 adoption.

## F06 — Estimator, benchmarks and tuning

**Scope.** `fire-estimate`: the memory planner (weights, per-layer cache, state, buffers, margins; placements
including partial offload and several GPUs), the speed estimator with its three evidence levels, the ranking (hard
filters and the utility), all parameterised from knowledge-base policy. `fire-bench`: the benchmark client per
model type, the calibration run and coefficient solver, the tuning loop with its time box and cache key, and the
result-row writer.
**Not here.** Policy values, priors, grids and benchmark inputs (knowledge base). Deciding among ranked candidates
(F09). Uploading rows (F18).
**Depends on.** F02, F03, F05; F11 for benchmarks through Fire's endpoint. **Milestone.** M2 planner, estimator and
ranking; M3 benchmarks, calibration, tuning; M6 the other model types.

## F07 — Brains

**Scope.** `fire-brain`: the `Brain` trait; the local brain (fetch, start and stop of the pinned sidecar,
constrained calls, speed measurement); the cloud adapters and the adapter for the common chat-completions API
shape; the per-model capability records; output validation; streaming for display and loop detection; the "none"
brain; context minimisation and the "what is sent" record; cost and token accounting.
**Not here.** Sign-in (F08). What is asked and when (F09). The brain catalogue's content and its evaluation
results (knowledge base).
**Depends on.** F01, F03. **Milestone.** M1.

## F08 — Ever sign-in and the hosted setup brain

**Scope.** `fire-auth`: the device grant and the loopback flow against Ever's identity provider, token storage,
refresh, sign-out. The contract of the hosted setup-brain gateway (`services/setup-brain`): limits keyed on
account and device, the rate-limit behaviour Fire relies on, and what it logs.
**Not here.** Where the gateway runs and which model serves it; this spec defines the interface and a reference
implementation. Any other use of the Ever account.
**Depends on.** F07. **Milestone.** M1.

## F09 — Agent loop and evaluation harness

**Scope.** `fire-agent`: the run state machine and its side states, run kinds, context building per call, the
per-slot plan step, the validator, the fallback chain (retry → knowledge-base default → question), plan rendering
data, the re-estimate checkpoint, question handling, limits, and resumability. `fire-eval`: the simulated
executor, the scripted user, scoring, the gate, and the CI wiring on the knowledge-base side.
**Not here.** Any effect (F04), any estimate (F06), any model call mechanics (F07), rendering (F13).
**Depends on.** F02, F03, F05, F06, F07; F04 from M3. **Milestone.** M2 up to review; M3 execution to publish.

## F10 — Engine supervision

**Scope.** `fire-engines`: launching a process from a knowledge-base service definition, job objects / process
groups, port allocation, environment sanitisation, readiness with liveness watching, crash-loop limits, log
capture, memory claims and the view of memory other software holds, orphan reconciliation at start, external
(adopted) services through declared control commands, and the container run path where a runtime exists.
Keeping an engine off the network and a `run` step's writes in its folder (Landlock, a macOS profile, a
Windows firewall rule through the helper and low integrity; M4, §10.3).
Also the one launcher every program from an artifact is started through, and the three measurements the
estimator is given: a process's memory, how busy the machine was, and what one load cost.
**Not here.** Request routing and load-on-demand decisions (F11). Installing the engine (F04).
**Depends on.** F01, F02 (the one reading of free memory), F03. **Milestone.** M3 for services Fire starts
itself ([spec.md](F10-engine-supervision/spec.md)); adopted services, the container run path and the memory
other software holds on a graphics card in M4.

## F11 — Local endpoint and router

**Scope.** `fire-router`: the model registry, dispatch by `model`, the four adapter shapes, media helpers, the
video job store, served-context enforcement, API keys and the keyless-loopback option, usage counters, and the
residency manager.
**Not here.** Route mappings and workflows per engine (knowledge base). Process control (F10). The control API
(F12).
**Depends on.** F01, F03 (the adapter, and the one network crate), F10. **Milestone.** M3 for chat, completions and
the list of models, through the `passthrough` adapter, with data-plane keys, mounted on F12's own listener
([spec.md](F11-local-endpoint/spec.md)); M6 for embeddings, rerank, audio, images, video and realtime, the
other three adapter shapes and the residency manager; the keyless-loopback option in M7.

## F12 — Local API and server

**Scope.** `fire-server`: the listener, the `/fire/v1` resources, runs with idempotency keys, the event stream and
its event types (including the canvas card types F13 renders), admin-token and launch-token auth, `Host` and
`Origin` checks, LAN exposure with TLS, the OpenAPI document, embedding the web assets, and mounting F11.
**Not here.** Behaviour behind the resources (each owning spec). UI (F13, F14).
**Depends on.** F01, F09, F11. **Milestone.** M2 (status, machine, knowledge base, brain, catalog, runs, events);
extended by each later milestone.

## F13 — Setup view

**Scope.** The setup experience in `apps/web`: timeline, canvas cards, the intent picker, slot toggles, catalog
browsing with estimates and overrides, plan review and editing, S3/S4 approval, progress, benchmark and tuning
charts, the "what is sent to the brain" panel, the stats-sharing switch with payload preview, re-run, and the
small-viewport rule.
**Not here.** Any decision logic or engine knowledge. The dashboard pages (F14). The window shell (F16).
**Depends on.** F12. **Milestone.** M2 a minimal read-only plan view; M5 complete.

## F14 — Dashboard

**Scope.** The dashboard pages in `apps/web`: overview, models, services, GPU and system, usage, benchmarks, runs,
connect, settings.
**Not here.** Sampling and storage of metrics (F18). Setup (F13).
**Depends on.** F12, F18. **Milestone.** M7. **M7** ([spec.md](F14-dashboard/spec.md)): the dashboard is the second area of F13's application; it decides nothing, draws a button only where
a document `offers` the act, is live by events and never polls, and draws each chart from a series the server
reduced, with the same figures in a table beside it. What it needs of F05, F09, F11, F12, F13, F15 and F18 is
asked by number in its §6 and listed at the end of this file.

## F15 — CLI

**Scope.** `fire`: `serve`, `probe`, `kb`, `brain`, `plan`, `setup`, `status`, `models`, `engines`, `bench`,
`runs`, `undo`, `keys`, `open`, `install`, `update`, `uninstall`, and the `state` commands; JSON output for every
read; line-delimited JSON progress; typed exit codes; the headless flags a controller uses; interactive prompts
for intent, consent and approval in a terminal.
**Not here.** Logic — the CLI calls the local API, or the same crates in one-shot mode when no server runs.
**Depends on.** F12 (F01 only in M0). **Milestone.** M0 (`--version`, `state`, a `probe` stub), then each milestone
adds its commands.

## F16 — Desktop app

**Scope.** The Tauri shell: a window on the local server, the tray, starting and stopping the per-user service,
the launch-token hand-off, system-browser sign-in, notifications (approval needed, reboot needed, setup done), and
the restricted command set exposed to the page.
**Not here.** UI pages (F13, F14). Packaging and signing (F17).
**Depends on.** F12, F13, F15, F17. **Milestone.** M7. **M7** ([spec.md](F16-desktop-app/spec.md)): a shell in a Cargo workspace of its own that links no Fire crate but `fire-types` and
`fire-net`'s loopback client; it drives the service through `fire service`, gets the window's launch address from
`fire open --no-browser`, and keeps the window on Fire's own origin. The restricted command set is decided as
**none for Fire's page** and five argument-free commands for the shell's own pages. Built by the pipeline for
Windows and Linux within D-F17-4; the macOS shell needs a Mac. What it needs of F04,
F12, F13, F15, F17 and F20 is asked by number in its §6 and listed at the end of this file.

## F17 — Installers, signing and updates

**Scope.** Build targets and bundles per operating system and architecture, the one-line installers, install
scopes and service registration, `release.json` and its signature, platform code signing and notarisation, the
updater (`fire-update`: check, verify, anti-rollback, atomic swap, health check, rollback), channels,
managed-update mode, and uninstall of Fire itself.
**Not here.** Knowledge-base updates (F03). Engine, driver and model updates — those are runs (F09, F04).
**Depends on.** F01, F15. **Milestone.** M7; the unsigned build pipeline and the manifest shape exist from M0.
**M7** ([spec.md](F17-installers-signing-updates/spec.md) §9): two signed documents per release
(`release.json`, `bundles.json`) and a pointer per channel, published as release assets on every push;
`sequence` the release base plus the commit count; a `dev` key that signs `edge` alone, the release signing keys for `beta` and
`stable`, and development trust (`--from`, `--update-keys`, `--unsigned`) so everything works unsigned in
development; the one-line installers' download mode and `fire install` with its `install.json`; NSIS, AppImage,
`.deb` and `.rpm` from the pipeline, the macOS desktop bundle waiting for a Mac; the per-user service (a logon
task through `fire-launch.exe`, a systemd user unit, a launchd agent); the updater's checks, preflight, swap,
and a watchdog run from the previous release that commits or rolls back; `fire uninstall`; exit codes 18, 25,
26, 48.

## F18 — Telemetry and stats sharing

**Scope.** `fire-telemetry`: GPU and system sampling, request and token counters, day files and roll-ups, the
metrics and cursor feeds, the anonymous result record (scrub, preview, send, receipts, the switch), and the ingest
service (`services/stats-ingest`: validation, outlier rejection, the daily pull request into the knowledge base).
**Not here.** Benchmark execution (F06). Dashboard charts (F14). Sending anything to a controller — a controller
pulls (F19).
**Depends on.** F01, F02, F06. **Milestone.** M7; basic sampling from M3 so benchmarks can record memory.
**Written** ([spec.md](F18-telemetry/spec.md)): samples every 10 s for 24 hours, minutes for 30 days, events
with a cursor and a gap marker, the metrics and series routes; only benchmark result rows are shared, on by
default, with an opt-out, but never before the switch has been shown, never a backlog, scrubbed to a coarse fingerprint,
previewed as the exact bytes and kept as receipts; the ingest keeps no address and opens one pull request a day
on `ever-co/fire-kb`; rows become `measured` priors through the knowledge base's generator (`KR-80` … `KR-82`);
exit code 27.

## F19 — Ever One integration and managed mode

**Scope.** Fire's side of the contract: the attachment resource, policy flags (`risky_steps`, `updates`, `reboot`,
licences), system-scope headless install, reboot delegation, the external-brain option, binding an extra address
when attached, and a **fake controller** test suite that proves every managed flag works without Ever One.
**Not here.** Any Ever One code, protocol or vocabulary.
**Depends on.** F04, F12, F15, F17, F18. **Milestone.** M8; the headless flags are usable from M3. **M8**
([spec.md](F19-ever-one-managed/spec.md)): the attachment and its log, a controller token beside the admin
token, one effective policy over the person's settings, approval by policy of a reviewed plan, restarts a
controller makes, managed updates with anti-rollback, a data-plane-only extra address with TLS on the machine key,
detaching, the system service as the administrator account, and twelve fake-controller scenarios; no exit code
claimed. What it needs of F01, F04, F07, F09, F11, F12, F14, F15, F16, F17 and F18 is asked by number in its §9
and listed at the end of this file.

## F20 — Documentation and release readiness

**Scope.** The docs site structure (what Fire is, the three brains, setup walkthrough, the endpoint, platforms and
engines with their status, privacy and what is shared, troubleshooting, the API reference, the CLI, state on
disk, building from source), the per-milestone docs duty, the milestone demo scripts, licence headers, the
third-party licence inventory, the release checklist, and the pairing-readiness checks.
**Not here.** Knowledge-base articles (the knowledge-base repository). Marketing pages.
**Depends on.** All. **Milestone.** M0 through M8. **M8** ([spec.md](F20-docs-release-readiness/spec.md) §8):
the release checklist with `cargo xtask release-check`, the public threat model, the hardening review, fuzzing on
the pinned toolchain, the history scan, the third-party notices, licence headers, the pairing-readiness checks, and
the rule that nothing is published without a maintainer. **The end-to-end suite** (§9): four tiers — every change,
nightly, a release candidate's machines, a person — with the browser suite (`apps/e2e`), the recording-drift gate,
the packages installed by the distributions' tools, a real service manager in a container, and real engines on
the processor at night.

---

## Requests the M3 specs make of other specs

F04, F10 and F11 change no other spec. What each needs from a neighbour is a numbered request in its own §9,
for the receiving spec to take up in its own text and code. Requests to the knowledge base are numbered
`KR-1` … `KR-19` across the three.

| Receiving spec | Requests | Where |
|---|---|---|
| F01 | `AR-F01-1` … `AR-F01-9`: additions to `fire-types` and a third outcome of the undo replay, made before any M3 code. **Taken up:** spec F01, D-F01-24 … D-F01-30, all but `AR-F01-6`, which is a test of F04's executor | F04 §9, F10 §9, F11 §9 |
| F02 | `AR-F02-1`: one reading of free memory, shared | F10 §9 |
| F03 (and `fire-net`) | `AR-F03-1` … `AR-F03-5`: the matcher for captured output, the `installed` facts, the services index and the signal lookup, the loopback client, a streamed download | F04 §9, F10 §9, F11 §9 |
| F05 | `AR-F05-1` … `AR-F05-6`: the store's `fetch` and `remove`, partial downloads, a development source, a rate cap, one way to remove a model | F04 §9 |
| F06 | `AR-F06-1` … `AR-F06-8`: the plan's serving facts, the benchmark's entry, what is done with a load report and a timing, the tuning rows as a document | F04 §9, F10 §9, F11 §9 |
| F07 | `AR-F07-1`: the brain's sidecar through the recipes and the launcher | F04 §9, F10 §9 |
| F09 | `AR-F09-1` … `AR-F09-10`: one selection of a variant, the recorder, the events of execution, `active.json`, the run's own listener, a pin's absent fields | F04 §9, F10 §9, F11 §9 |
| F12 | `AR-F12-1` … `AR-F12-10`: mounting the endpoint, the services and keys resources, the exclusive listener, the lock, the tuning rows | F04 §9, F10 §9, F11 §9 |
| F13 | `AR-F13-1`, `AR-F13-2`: the action list and the tuning chart in the plan view | F04 §9 |
| F15 | `AR-F15-1` … `AR-F15-3`: `fire setup`, `fire undo`, `fire keys`, the new exit codes | F04 §9, F10 §9, F11 §9 |

## Requests the M5 specs make of other specs

F12 §9 and F13 §9 change no other spec; what they need is listed once, in F12 §9.6.

| Receiving spec | Requests |
|---|---|
| F01 | `AR-F01-22` `RunRecord.request_sha256`; `AR-F01-23` the undo report as a shared type |
| F04 | `AR-F04-2` the helper's launcher says how the person will be asked (`system` or `terminal`) — answered by D-F04-148 |
| F09 | `AR-F09-24` a question card answered through the run machine; `AR-F09-25` the events `elevation_requested`, `progress`, `waiting_reboot`, `approved`; `AR-F09-26` the review states its grant and the consents it needs — answered by F09 §17, D-F09-111 … D-F09-114 |
| F11 | `AR-F11-1` per-origin CORS on the data plane moves to M7 |
| F15 | `AR-F15-6` `fire open`; `AR-F15-7` `fire setup`, `fire undo`, `fire keys` as clients of a server that writes |
| knowledge base | `KR-63` a title and a summary for each workload |

## Requests the M6 specs make of other specs

F06 §16, F09 §16, F10 §11 and F11 §11 are written together. They number their requests `AR-Fnn-M6-k`, so that
they cannot collide with those of the M5, M7 and M8 specs written beside them, and number what they ask of
the knowledge base `R-F-M6-1` … `R-F-M6-20` across the four.

| Receiving spec | Requests | Where |
|---|---|---|
| F01 | `AR-F01-M6-1`: the M6 types — routes, `cold`, jobs, the residency view, `active.json`'s `residency` and `devices`; F06's, F09's and F10's beside them — answered by F01 D-F01-43 … D-F01-47; the knowledge base's shapes Fire keeps a copy of the schema for follow with K07's schema | F11 §11.12 |
| F02 | `AR-F02-M6-1`: `os::free_gpu_memory()` (D-F02-24) for every vendor's card, not NVIDIA's alone | F10 §11 |
| F03 (`fire-net`) | `AR-F03-M6-1`: a body from a reader, a WebSocket opening, an answer into a file | F11 §11.12 |
| F04 | `AR-F04-M6-1`, `AR-F04-M6-2`: `py_env` and its manifest; four more calls of `Containers` | F10 §11 |
| F12 | `AR-F12-M6-1` … `AR-F12-M6-7`: the route table, form bodies, `conflict` and `MEDIA_TYPE_NOT_ALLOWED` on the data plane, the realtime upgrade, the OpenAPI routes, `load` and `unload` on the supervisor's thread, the residency routes | F11 §11.12 |
| F15 | `AR-F15-M6-1` … `AR-F15-M6-3`: residency in `fire status`, `fire models load` and `unload`, `fire engines verify`, `--slots` on `fire plan` and `fire setup` | F11 §11.12, F10 §11, F09 §16 |
| Knowledge base | `R-F-M6-1` … `R-F-M6-7` (adapters, jobs, fixtures), `R-F-M6-8` … `R-F-M6-10` (rows beside other engines, containers, proofs), `R-F-M6-11` … `R-F-M6-17` (serving, coefficients, slot policy, benchmarks), `R-F-M6-18` … `R-F-M6-20` (residency policy, recipes per slot, a workload's slot) | F11 §11.12, F10 §11, F06 §16.6, F09 §16 |

---

## Requests the M7 apps specs make of other specs (F14, F16)

F14 and F16 change no other spec. They number their requests `AR-<receiving spec>-F14-k` and
`AR-<receiving spec>-F16-k`, so that they cannot collide with those of the other specs written beside them;
each is stated in full in the asking spec's §6, with the shape proposed.

| Receiving spec | Requests | Where |
|---|---|---|
| F04 | `AR-F04-F16-1`: the graphical administrator's prompt on macOS for a helper started by a process with no terminal | F16 §6 |
| F05 | `AR-F05-F14-1`: the store's inventory as one document, and one way to remove a model; `AR-F05-F14-2`: a new models folder applies to new downloads | F14 §6.4 |
| F09 | `AR-F09-F14-1`: the alert `ENGINE_UPDATE_AVAILABLE` | F14 §6.4 |
| F11 | `AR-F11-F14-1`: access without a key, for requests with neither `Origin` nor `Sec-Fetch-Site` only; `AR-F11-F14-2`: the allowed origins of the data plane; `AR-F11-F14-3`: a session opens the residency routes | F14 §6.4 |
| F12 | `AR-F12-F14-1` … `AR-F12-F14-12`: `capabilities`, `Status.alerts`, the `status` and `services` events, service acts and logs, the store, benchmarks, settings, the update, sharing, series and usage routes, `offers` on every document a person can act on; `AR-F12-F16-1`: `POST /fire/v1/shutdown` (admin only); `AR-F12-F16-2`: `Status.server_id` | F14 §6.2, F16 §6 |
| F13 | `AR-F13-F14-1`: the frame with its two areas, and the components the dashboard reuses; `AR-F13-F16-1`: the page in a window (the no-session sentence, links in a new browsing context) | F14 §6.4, F16 §6 |
| F15 | `AR-F15-F14-1`: the commands behind the dashboard's acts; `AR-F15-F16-1`: `fire open --no-browser --json`; `AR-F15-F16-2`: `fire service …`; `AR-F15-F16-3`: `fire stop` | F14 §6.4, F16 §6 |
| F17 | `AR-F17-F16-1` … `AR-F17-F16-5`: the shell as a `desktop` artifact updated with `fire`, the layout, the per-user service as the shell drives it, the installer's sign-in entry and identity, the `desktop` job and signing | F16 §6 |
| F18 | `AR-F18-F14-1` … `AR-F18-F14-4`: the series document and its development source, the usage document, the `sample` event, the sharing documents | F14 §6.3 |
| F20 | `AR-F20-F16-1`: `docs/desktop.md` and the desktop workspace in the licence inventory | F16 §6 |

F17 and F18 ask of them in turn — `AR-F14-40` of F14, `AR-F16-40` and `AR-F16-41` of F16 — and where they
name a command or a route these specs need (`fire service`, the update and series routes), F14 and F16 use their
names; F16 §6 says which of its requests are already met.

## Requests the M8 specs make of other specs (F19, F20 §8)

F19 and F20 §8 change no other spec but F15, whose §9 indexes the new commands. They number their requests
`AR-<receiving spec>-F19-k` and `AR-<receiving spec>-F20-k`; each is stated in full in F19 §9 or F20 §8.10.

| Receiving spec | Requests | Where |
|---|---|---|
| F01 | `AR-F01-F19-1` … `AR-F01-F19-4`: the attachment's types and `effective_policy`, its two files and the `fire_ctl_` prefix, the machine key, the policy and approval fields; `AR-F01-F20-1`: `BenchRecord.machine_id` | F19 §9, F20 §8.10 |
| F04 | `AR-F04-F19-1`: the hook kind `service` | F19 §9 |
| F07 | `AR-F07-F19-1`: `fire brain set byok --key-file` | F19 §9 |
| F09 | `AR-F09-F19-1`, `AR-F09-F19-2`: approval by policy and the grant a run is planned at; `restart_by` on `waiting_reboot` | F19 §9 |
| F11 | `AR-F11-F19-1`, `AR-F11-F19-2`: the router on a second listener, who made a key; `location: local` | F19 §9 |
| F12 | `AR-F12-F19-1` … `AR-F12-F19-4`: the controller token, the attachment's routes, the extra listener, carrying a waiting run at start; `AR-F12-F20-1`: `/fire/v1/peers` reserved | F19 §9, F20 §8.10 |
| F14 | `AR-F14-F19-1`: the "Attached to" part, managed settings | F19 §9 |
| F15 | `AR-F15-F19-1`: the commands and flags — taken up in F15 §9 (D-F15-33) | F19 §9 |
| F16 | `AR-F16-F19-1`: the shell on a machine-wide Fire | F19 §9 |
| F17 | `AR-F17-F19-1`: the installer's flags, the system service, the managed update gate, detach at uninstall; `AR-F17-F20-1`: the notices in every package | F19 §9, F20 §8.10 |
| F18 | `AR-F18-F19-1`: the controller token on the feeds, the effective sharing | F19 §9 |

Asked of F19 by F17 and F18 and answered in F19 §9: F17's `AR-F19-40` and F18's `AR-F19-41`.

---

## The knowledge base's requests (K11 … K14) — the triage

The knowledge base grew from four engines to thirteen engines and guides (its specs K11 and K12), gained a tier
of model candidates nobody has run (K13) and priors derived from open measurements (K14). **Every new engine is
install-only**: none can serve a model until Fire carries out what its recipe needs. The four specs wrote those
needs down as 48 numbered requests. This section is Fire's answer to each: taken as asked, taken in another
shape, or declined, with the spec and decision it becomes, its size and its place in the order. The decisions
themselves are in the specs named; this is the index. The requests are those of `ever-co/fire-kb`'s K11 §3,
K12 §5, K13 §12 and K14 §2 to §7, with its `DECISIONS.md` K-19 and K-35 to K-42.

**Counts.** 48 requests: **33 taken as asked, 11 taken in another shape, 4 declined.** The table below also lists
`R-K13-8` and `R-K13-9`, both taken, which these counts leave out.

| | Taken | Changed | Declined |
|---|---|---|---|
| K11 (16) | 1, 4, 8, 11, 12, 13, 15 | 2, 3, 5, 7, 9, 14 | 6, 10, 16 |
| K12 (18) | 1, 2, 3, 5, 7, 9, 10, 12, 13, 14, 15, 17 | 4, 6, 8, 16, 18 | 11 |
| K13 (7) | 1 … 7 | | |
| K14 (7) | 1 … 7 | | |

**Sizes.** S: one small pull request in one crate. M: one pull request across two or three crates, with its
tests. L: several pull requests, its own spec section first.

### The groups, in the order of what they are worth

| Group | Makes real | Requests | Waits on |
|---|---|---|---|
| **A1** | An engine Fire starts itself serves a model that is a folder, from an archive, an environment or a container | R-K11-1, 2, 3, 8; R-K12-3, 5, 6, 7, 8, 9, 10, 13, 18 | the first schema pull request on the knowledge base (F01 §7) |
| **A2** | An install a person already has is found, adopted in place and served through | R-K12-1, 2, 4 | A1's types; its own spec section; the second schema pull request |
| **B** | Data that cannot mislead: a known-bad build kept off without banning its engine, switches that stay off, a prior that says what it rests on, the size term, the card table, the fill label, a processor build beside a card | R-K11-6, 11, 15; R-K14-1, 2, 3, 4, 6, 7 | nothing for the estimator half; A1's types for the recipe half |
| **C** | A model outside the curated set is planned and installed as "not yet tested", and is never a default | R-K13-1 … 7 | nothing: the knowledge base's schema for it is merged |
| **D** | The rest: a fit rule for experts read from disk, tuning beyond one knob, tensor types, a card build proven on its card, more facts, a job's result by name, reranking, `7z`, a format of an engine's own | R-K11-4, 5, 7, 9, 12, 13, 14; R-K12-12, 14, 15, 16, 17; R-K14-5 | B's card table for R-K11-7; the second schema pull request |

*Built of A1:* the types, the unpack's two shapes, a prefixed value, `{state_dir}`,
a build that is a folder — stored, planned, laid out, handed to a program and to a container, undone — and
`py_env` with a named program and a pinned interpreter.
`fire_recipe::Capabilities::not_built` is the list of what is read and not carried out yet.

Inside A1, in this order, each a pull request on the full gate: the types; the unpack's two
shapes; a prefixed value and the instance's own folder; a build that is a folder, through the store, the recipe,
the supervisor and a container; `py_env` with a named program and a pinned interpreter; a program that carries
its own interpreter and the files a start is handed; a container's shared memory and whether the runtime gives
it the cards; a folder a step makes. Then one new engine's serve, in the shape its recipe will have, end to end
on the stand-in path (F04 A-F04-86).

### Every request

A `K` number is a specification of the knowledge base, in its own repository. `K11` requests are `R-K11-n`, `K12`
requests `R-K12-n`, and so on. "Becomes" names the decision; a decision
marked *outline* is stated here and made concrete by its group's own spec pull request before its code.

| Request | Asks for | Verdict | Becomes | Size | Group |
|---|---|---|---|---|---|
| R-K11-1 | an unpack that lays one archive over another | taken, **built** | F04 D-F04-170 (`over`) | M | A1 |
| R-K11-2 | a Python interpreter as the program, a script as its argument | changed: no new kind of start — a program of any unpacked folder may be an instance's program today, and every file a start is handed is now checked as the program is | F10 D-F10-120 | S | A1 |
| R-K11-3 | a model folder made by a step; a build of several files | changed: two things. A build of several files is a folder the store lays out (taken); a folder a step makes is the step's kept working folder, handed over by a path parameter, not by a new parameter kind | F05 D-F05-34, F04 D-F04-175; F04 D-F04-176 (`keep_as`) | L; M | A1 |
| R-K11-4 | a fit rule for an engine that reads experts from disk | taken, *outline* | F06 D-F06-96 | L | D |
| R-K11-5 | `bmi2` among the processor's flags; a named shared library's presence | changed: `bmi2` as asked (**built**); a library is looked for only when a scan specification of the release names it, never from a list in code; the shape made concrete for K16's `R-K16-2` | F02 D-F02-75, D-F02-83 | S; M | D |
| R-K11-6 | a signed feed checked as a pin's source, or the level's meaning stated | declined as a check; the meaning is stated: the pin's author verified a feed, Fire verifies the digest | F05 D-F05-35 | S | B |
| R-K11-7 | an AMD card's gfx target on Windows as a fact | changed: laid over the probe's facts from the release's card table, by the lookup of R-K14-3 | F03 D-F03-49 | S | D |
| R-K11-8 | a program path per system and architecture, or an unpack that drops one top folder | taken, the second form, **built** | F04 D-F04-171 (`drop_top_folder`) | S | A1 |
| R-K11-9 | a proof that a card build runs on the card | changed: no pattern over a log; after its proof a start compares the card's own list of processes with the claim | F10 D-F10-126, *outline* | M | D |
| R-K11-10 | a device selector for the whisper.cpp and stable-diffusion.cpp servers | declined: it is data today — a definition's `devices` (F10 D-F10-63) names the variable per backend, for any engine | — | — | — |
| R-K11-11 | a known-bad subject narrower than the engine | taken; and an engine's `known_bad` is **not a gate** from now on | F03 D-F03-47; F04 D-F04-177 (`guards`); F06 D-F06-99 | S; M | B |
| R-K11-12 | serve parameters a tuning can vary | taken, *outline* | F06 D-F06-97 | M | D |
| R-K11-13 | a model's tensor types as data, checked before a load | taken, *outline* | F05 D-F05-39 | M | D |
| R-K11-14 | a result row says which drafting was on | changed: a row states every knob that was not at its default, by name; nothing in Fire knows what drafting is | F06 D-F06-97, F18 D-F18-54, *outline* | S | D |
| R-K11-15 | switches that must stay off, as data | taken | F04 D-F04-178 | M | B |
| R-K11-16 | a source archive at a commit as a pin | declined: no digest is published for one, and nothing is built on the user's machine; such an engine waits for a release that carries its server | F04 §23.4 | — | — |
| R-K12-1 | `external` services: an existing install adopted | taken, *concrete* (F10 §12.4); replaces D-F10-82's deferral | F10 D-F10-125, D-F10-130, F09 D-F09-144 | L | A2 |
| R-K12-2 | what a scan finds, as facts | taken, *concrete* for the scan and liveness (F02 §15); F03's `found` *outline* | F02 D-F02-73, F03 D-F03-51 (`found`) | M | A2 |
| R-K12-3 | an address and a port as one value | taken, as the typed pair the recipe schema promised, **built** | F04 D-F04-172 | M | A1 |
| R-K12-4 | a model named in another program's store | changed: found by its digest, not by a table of names; a request's `model` is rewritten to the store's name | F05 D-F05-38, D-F05-45 … D-F05-47 (*concrete*: F05 §13), F10 D-F10-131, F11 D-F11-118 | M | A2 |
| R-K12-5 | `py_env`: the tool's program by name | taken, **built** | F04 D-F04-173 | S | A1 |
| R-K12-6 | an environment that holds its interpreter | changed, **built**: the second way asked for, and only it — the interpreter is a pin Fire unpacks, the tool installs over it; a link the tool makes is still refused | F04 D-F04-174 | M | A1 |
| R-K12-7 | a model build stored as a folder | taken, **built** | F05 D-F05-34, F04 D-F04-175, F10 D-F10-123 | L | A1 |
| R-K12-8 | a program that carries its own interpreter | changed: two of the reserved names only, and only as a folder inside the program's own unpacked folder | F10 D-F10-121 | S | A1 |
| R-K12-9 | whether the container runtime can give a container the cards | taken | F02 D-F02-74 | M | A1 |
| R-K12-10 | a container's shared-memory size | taken, **built** | F10 D-F10-124 | S | A1 |
| R-K12-11 | a model inside its engine's image; a format word for a PyTorch checkpoint | declined, both: a planned model is bytes Fire verified, and a serialisation that runs code when opened is never a build | F05 D-F05-37 | — | — |
| R-K12-12 | a job's result fetched by a name the status states | taken, **built** for a completed job's named result, tested on the stand-in | F11 D-F11-119 | S | D |
| R-K12-13 | a model of several files in named folders | taken, **built**: it is R-K12-7 — a folder's paths may hold folders — with the adapter's `workflow`, which exists | F05 D-F05-34 | — | A1 |
| R-K12-14 | `7z` archives | implemented with bounded methods and streaming extraction | F04 D-F04-179 | M | D |
| R-K12-15 | Fire's rerank route mapped to an engine's own | taken, *outline* | F11 D-F11-120 | M | D |
| R-K12-16 | a format word for hipfire's files | changed: one word for any engine's own format, `own`, as the engine article already says | F05 D-F05-36 | S | D |
| R-K12-17 | the ROCm version and access to the compute device node, as facts | taken, **built** (F02 §14; `KR-FPROBE-3`, `4`) | F02 D-F02-76 | M | D |
| R-K12-18 | a path under Fire's roots as an environment value or argument | changed: it exists (F04 D-F04-45: a `ref: fire_path` parameter written as one whole value). What was missing is a folder the program may write: the instance's own, `{state_dir}` | F10 D-F10-122 | S | A1 |
| R-K13-1 | read the candidates tier on demand, its archive's hash checked | taken | F03 D-F03-50, D-F03-54 … D-F03-57 | M | C |
| R-K13-2 | a candidate is never a default | taken | F09 D-F09-142; F06 D-F06-100; F05 D-F05-41 | M | C |
| R-K13-3 | say "not yet tested", and "as its uploader tagged it" | taken | F13 D-F13-99, F15 D-F15-61, F12 D-F12-144 | S | C |
| R-K13-4 | download a build like a pin, with a consent of its own | taken | F05 D-F05-40, D-F05-41 | M | C |
| R-K13-5 | plan one, with or without `like` | taken | F06 D-F06-98, D-F06-101 | M | C |
| R-K13-6 | `fire plan --model <hub repository>` | taken | F15 D-F15-61, F09 D-F09-142 | S | C |
| R-K13-7 | a run log and a shared row name what ran | taken; the shared row waits for the knowledge base's row schema (`KR-FCAND-3`) | F18 D-F18-54 | S | C |
| R-K13-8 | say what a candidate's licence is and what it restricts, before asking anything | taken | F05 D-F05-42, D-F05-43; F13 D-F13-99 | M | C |
| R-K13-9 | a parameter named only in an argument that is not taken is not used (the knowledge base's answer to `KR-FCAND-1`) | taken | F04 (`AR-F04-FCAND-1`); F06 D-F06-101 | S | A1 |
| R-K14-1 | say what a prior rests on, without an address | taken, **built** | F06 D-F06-93, F13 D-F13-98 | S | B |
| R-K14-2 | `source_refs` read typed | taken, **built** | F03 D-F03-48 | S | B |
| R-K14-3 | the card lookup that states a rated bandwidth | taken, **built** | F03 D-F03-49 | M | B |
| R-K14-4 | the size term of the estimate | taken, **built** | F06 D-F06-92 | M | B |
| R-K14-5 | installed memory, and what firmware holds back, as facts | taken, **built** (F02 §14; `KR-FPROBE-1`) | F02 D-F02-77 | M | D |
| R-K14-6 | the fill label | taken, **built** | F06 D-F06-94, F13 D-F13-98 | M | B |
| R-K14-7 | a `backend: cpu` candidate planned in system memory beside a card | taken, **built** | F06 D-F06-95 | M | B |
| R-K14-8 | a finer id of a card as a probed fact | taken, *outline*; not counted above | F03 §12.3, with F02's facts | S | D |

### R-K13-9

| Request | Asks for | Verdict | Becomes | Size | Group |
|---|---|---|---|---|---|
| R-K13-9 | a parameter named only in a conditional argument that is not taken is not used, and is not refused for having no value (the knowledge base's K-52) | taken, **built** | F04 D-F04-184 | S | C |

It is what lets a candidate of the unverified tier be served: a candidate states no layer count and is only
ever placed whole.

### The requests of K15

The knowledge base's K15 (driver articles, their checks and by-hand instructions, proof variants) asks ten
more things, `R-K15-1` … `R-K15-10` (its spec, §7). They are not in the counts above. **Ten requests: seven taken as asked, three taken in another shape, none
declined whole** — two halves are declined, and said in the row.

| Request | Asks for | Verdict | Becomes | Size | Group |
|---|---|---|---|---|---|
| R-K15-1 | a driver's `update` recipe offered in the review, never planned | taken, *outline* | F09 D-F09-145 | L | D |
| R-K15-2 | a policy that does not approve a derived driver or system change | taken, and for every S3 or S4 variant that is not `verified` | F19 D-F19-78 | M | **B** |
| R-K15-3 | a pin by the digest the maker prints (`sha512`); a pin by code signature | changed: `sha512` taken, *outline*; a pin by a publisher's signature is not taken (a trust root per publisher) | F04 D-F04-180 | M | D |
| R-K15-4 | a distribution's driver by its own tool, or a `pkg` shape for a branch | changed: the `pkg` shape, *outline*; running the distribution's tool is declined (a program Fire neither pins nor previews) | F04 D-F04-181 | M | D |
| R-K15-5 | `gpus[].driver.vulkan_api` wherever Vulkan is `ok` | taken, **built**: it was read already (D-F02-39); now a tested invariant, and Fire's fixtures that broke it corrected (the evaluation machines are the knowledge base's) | F02 D-F02-78 (1) | S | D |
| R-K15-6 | facts: the `video` group, whether the compute node opens, a kernel version that compares | taken, **built** (F02 §14; `KR-FPROBE-2`, `3`); the kernel version in another shape: `os.kernel` already compares by `ver_gte`, now tested on distributions' release strings | F02 D-F02-78 (2) (with D-F02-76) | M | D |
| R-K15-7 | `plan.workload` as a plan fact | taken, *outline* | F03 D-F03-52 | S | D |
| R-K15-8 | several comparisons on one answer; a string member read as JSON; folded words | taken, *outline* | F04 D-F04-182 | M | D |
| R-K15-9 | a Windows driver's packaging and provider as facts | taken, **built** (F02 §14; `KR-FPROBE-5`) | F02 D-F02-78 (3) | M | D |
| R-K15-10 | the pattern subset where the knowledge base can hold it | changed: not a grammar in the schema but one list of accepted and refused patterns that both repositories test, with the grammar stated beside it | F04 D-F04-183 | S | **B** |
| R-K15-11 | `VARIANT_NONE` names the nearest variant's first unmet condition, with the fact's value | taken as asked; nearest = fewest unmet conditions, then the recipe's order; no new member, nothing in the knowledge base's schema | F04 D-F04-186 | S | built |

*For the knowledge base.* R-K15-2 and R-K15-10 are the two that keep data from misleading, so they
go with group B: until D-F19-78 is built, K10's gate is what reports a derived S3 or S4 variant on a default
path, and nothing in Fire holds it. R-K15-3, 5, 6, 7, 8 and 9 each need a member or a fact path in the
knowledge base's schema before Fire can read it; they join the second schema pull request (F01 §7.2). The
two declined halves: a pin checked by a publisher's code signature, and a step that runs a distribution's
driver tool. Until R-K15-10's list exists, the cross-repository check on every pull request that writes a
pattern stays the guard.

### A request of K16

| Request | Asks for | Verdict | Becomes | Size | Group |
|---|---|---|---|---|---|
| R-K16-2 | the shape of a scan specification that names a shared library, and the fact it gives a predicate | taken, **built**: `kind: shared-library` with a `library` list of `{ os, file }`; the fact `found.libraries` (and `found.libraries_missing`); the schema first (`KR-FPROBE-7`, `8`) | F02 D-F02-83 | M | D |

### Fire's requests for tuning beyond threads (F06 §21)

Fire asks the knowledge base for R-F06-1 … R-F06-9 (F06 §21.4): a tuning knob's `answer`, `memory`, `when` and
`check`; the llama.cpp serve recipe's parameters for the cache type, flash attention, the batches and drafting
from the text itself; the expert bytes per layer; a draft model as a part of a build; a test of several streams
at once; and the row's `conditions.knobs` (its own R-K11-14). Fire reads the four fields first,
then the knowledge base states them. It asks F18 for `AR-F18-TUNE-1`: a record measured in a configuration that
is not the plan's says so, and `fire share` holds it back until the row can state its knobs (F06 D-F06-111).

### Fire's request for drafting in a result row (F06 §22)

Fire asks the knowledge base for R-F06-10: an engine article's `drafting`, by service definition, and the result
row's `conditions.drafting`. Fire reads the first and writes it in its own record (F06 D-F06-114); until the row
states the second, a record in which tokens were drafted is not shared (F18 D-F18-55).

### What the knowledge base's schema gains

Fire's recipe, service, adapter and pin types are closed mirrors of the knowledge base's `schema/1`
(F03 D-F03-24, F04 D-F04-5): a shape exists in Fire only once that schema states it. So each accepted shape is
also a request back, `KR-FREQ-n`, stated exactly in F01 §7.2. They are written into the knowledge base by one
schema-only pull request per batch — additive, optional members and the validator's shape checks, no content —
and Fire's copy of the schema is refreshed from the merged commit in the types-first pull request that reads
them. The first batch (`KR-FREQ-1` … `14`) is group A1's and the recipe half of B's; the second is A2's and D's.
The order across the two repositories is as always: the schema, then Fire reading it, then the knowledge base's
content that uses it.

*The probe's facts of group D* (`R-K12-17`, `R-K14-5`, `R-K15-6`, `R-K15-9`) and one fact of Fire's own gap
review (Windows' code-integrity policy, F02 D-F02-79) are a batch of their own, `KR-FPROBE-1` … `6`, stated in
F02 §14 (D-F02-82) and written into the knowledge base by one schema-only pull request before Fire reads them.

### Answers to the knowledge base

For the authors of the requests. Fire does not edit the knowledge base's specs; this is where to read
what changed.

**Declined.**

- **R-K11-6, a signed feed checked at download.** A pin is a digest and Fire checks the digest against the
  signed release; a feed adds nothing to that check and would add a second trust root, a key per publisher,
  that Fire would have to rotate. `supply_chain: signed-feed` means the pin's author verified the feed when the
  pin was written. *Asked of the knowledge base:* say so in the schema's description of the level.
- **R-K11-10, device selectors for two more servers.** Nothing is missing in Fire: a definition's `devices`
  block names, per backend, how the program numbers devices and the variable the selector is handed in, and the
  supervisor fills it for any engine. *Asked of the knowledge base:* write the block on the two definitions —
  each backend's own variable, read from the pinned build.
- **R-K11-16, a source archive at a commit as a pin.** The hosts policy leaves those paths out because no
  digest is published for them, and nothing is built on the user's machine. An engine
  whose server is not in its release stays a guide until a release carries it.
- **R-K12-11, a model inside its engine's image; a word for a PyTorch checkpoint.** A model Fire plans is
  bytes it fetched and compared with a pin; a model that arrives inside an image has no pin of its own, no
  licence block of its own and no size the memory plan can read. And a format that runs code when it is opened
  is never a build, whoever opens it (the same rule the candidates tier states). Kokoro's server stays a guide.

**Taken in another shape.**

- **R-K11-2.** No "interpreter" kind of service. An install variant unpacks the interpreter's archive like any
  other, `exec.bin` names the interpreter, and the script is an argument written as a `ref: fire_path`
  parameter. Fire checks the script against its unpack's manifest before every start, as it checks the program.
  An engine's install need not follow a runtime's: its own variant fetches and unpacks both pins, and an unpack
  that is already in place records nothing.
- **R-K11-3.** `ref: model_folder` hands a service a build's folder. A folder *made by a step* is not a
  parameter kind: the `run` step that makes it states `keep_as: <path>`, and a `ref: fire_path` parameter with
  that path hands it on.
- **R-K11-5.** A library's presence is a fact only for a library a scan specification of the release names
  (`kind: shared-library`), so that which libraries matter stays knowledge.
- **R-K11-7.** The gfx target comes from the release's card table by the same lookup as the rated bandwidth:
  a `cards` row may state `amd_gfx`, and the summary carries it where the probe reports none.
- **R-K11-9.** No log pattern: an engine's wording changes with every build. The card's own list of processes
  is compared with the claim after the proof.
- **R-K11-14.** A row carries the knobs that were not at their default, by name and value. A reader that
  wants plain rows asks for rows with none.
- **R-K12-4.** No table of names in the knowledge base: a model in the engine's store is the curated model
  whose pin has the same SHA-256, and the name is read from the store.
- **R-K12-6.** Only the pinned interpreter. A tool that fetches an interpreter of its own would make a
  download no pin names, and the release's pins are the one list a download may come from.
- **R-K12-8.** `PYTHONHOME` and `PYTHONPATH` only, each one folder inside the unpacked folder that holds the
  program, written as a `ref: fire_path` parameter. The other four reserved names stay refused.
- **R-K12-16.** The word is `own`, for any engine, not a word per engine: Fire never opens such a file, and
  only the engines the build names load it.
- **R-K12-18.** Already there for a path Fire's recipes made. Added: `{state_dir}`, a folder of the instance's
  own that its program may write.

## The knowledge base's requests of K16 (its test catalogue)

The knowledge base's spec K16 asks five things of Fire (`R-K16-1` … `R-K16-5`). Three are answered here;
`R-K16-2` (a scan specification that names a shared library) is answered above, and `R-K16-4` (each leg's run
log kept) is not decided yet.

| Request | What | Decision | Where | Size |
|---|---|---|---|---|
| R-K16-1 | name the model of each slot, so a run's downloads are its own decision | taken | F09 D-F09-146, F15 D-F15-62, F12 D-F12-146 | S |
| R-K16-5 | say "test build" where the release in use is named | taken: Fire does not refuse one (only `--kb-keys` can accept it), it names it | F03 D-F03-61, F15 D-F15-63, F12 D-F12-146 | S |
| R-K16-3 | say what a benchmark's unmet requirement does to a setup | taken, **built**: the figures count for nothing, the setup is not held | F06 D-F06-104; F13 | S |

## The knowledge base's request of K18 (a model that is a folder)

The knowledge base's spec K18 asks six things of Fire. Two are made concrete here; `R-K18-2` (the path inside the
container that `{model_dir}` becomes, stated in the plan's review) and `R-K18-4` to `R-K18-6` are not decided yet.

| Request | What | Decision | Where | Size |
|---|---|---|---|---|
| R-K18-1 | device nodes for a container service, as a `container` step has them | taken: the same closed list, checked on the host before the runtime is asked; the account's device groups open them | F10 D-F10-128 | S |
| R-K18-3 | a secret file in a form the definition states | taken, **built**: the text before the secret and how the file's name ends | F10 D-F10-142 | S |

## The knowledge base's requests of K17 (candidates that are folders)

The knowledge base's spec K17 (rule A decided) asks five things of Fire.

| Request | What | Decision | Where | Size |
|---|---|---|---|---|
| R-K17-1 | read `folder` on a candidate's build: a pin per file, the build's folder | taken | F01 D-F01-61, F05 D-F05-44 | M |
| R-K17-2 | the formats `safetensors` and `mlx`, the slot `embeddings` on a candidate | taken | F01 D-F01-61 | S |
| R-K17-3 | how a folder build's label meets a quantisation floor | answered: by its place on `quant_ladder`, which the knowledge base sets; **no Fire change** | F06 D-F06-102 | — |
| R-K17-4 | plan a folder candidate's memory: the folder's weights, and the cache from `arch` | taken | F06 D-F06-103 | S |
| R-K17-5 | an archive of folder lines of its own | taken | F03 D-F03-62 | S |

And what a plan says of a folder candidate no engine serves: F09 D-F09-147.

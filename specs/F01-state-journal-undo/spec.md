# F01 — State, journal and undo

**Status:** written for M0. Built in M0: the types, the state root, files, lock, journal, undo replay against
fake effects, the redactor, the admin token, the secret-store trait with its file fallback. Amended for M3, types
first: the additions specs F04, F10 and F11 asked for (D-F01-24 … D-F01-30). Proven with real effects in M3 (undo)
and M7 (uninstall).

**Owns:** `crates/fire-types`, `crates/fire-state`, `schemas/`.
**Depends on:** nothing.

## 1. Why

Ever Fire has no database. Everything it knows about one machine — what is installed, what a run decided, what it
changed and how to change it back — is a file under one folder, the **state root**. Three promises of the product
rest on those files:

- a run can be **audited** (the plan and the journal say what happened and why),
- a run can be **resumed** after a crash or a reboot (every transition is on disk before it takes effect),
- a run can be **undone**, and Fire can be **uninstalled** without touching anything it did not create.

Those promises only hold if every writer follows the same discipline. So one crate, `fire-state`, is the only
code that touches the state root, and one crate, `fire-types`, defines every record that is written there.

## 2. Scope

**In.** Shared types and their JSON Schemas; ids; the state root per install scope and operating system; the
layout and its version; atomic JSON files; the single-writer lock; append-only JSONL files; the run store; the
ownership manifest; undo-record capture and reverse replay; the redactor; the admin token file; the secret store.

**Out.** What a recipe step does and the real undo effects (F04). What a plan means and how it is chosen (F09,
F06). The machine profile's content (F02 adds its type to `fire-types` through a types-first pull request).
Knowledge-base files under `kb/` (F03). Metrics files (F18). The server's run lock, which is in-process (F09, F12).

## 3. Decisions

### Types (`fire-types`)

**D-F01-1 — One crate of types, no behaviour.** `fire-types` holds data definitions, their serialisation and
their JSON Schemas. It reads no file, no environment variable and no clock except to stamp a new id. Parsing and
formatting of its own types is not "behaviour".

**D-F01-2 — Ids are `<prefix>_<ULID>`.** One Rust type per kind, so a run id cannot be passed where a machine id
is expected.

| Kind | Prefix | Type |
|---|---|---|
| machine | `mch_` | `MachineId` |
| run | `run_` | `RunId` |
| plan | `pln_` | `PlanId` |
| service | `svc_` | `ServiceId` |
| installed model | `mdl_` | `ModelId` |
| benchmark | `bch_` | `BenchmarkId` |
| data-plane key | `key_` | `KeyId` |
| job of the model endpoint (M6, D-F01-44) | `job_` | `JobId` |
| one start of a `fire serve` (M7, D-F01-50) | `srv_` | `ServerId` |

The ULID part is 26 characters of Crockford base 32. Output is always upper case. Parsing accepts either case and
normalises it; the prefix must match exactly and in lower case. A wrong prefix, a wrong length or a character
outside the alphabet is a typed error that names the expected prefix. Ids of knowledge-base things (engines,
models, recipes, artifacts) are the knowledge base's own slugs and are carried as `KbRef`, an opaque string.

**D-F01-3 — Shared vocabulary.** Closed enumerations, serialised as the strings shown:

| Type | Values |
|---|---|
| `SafetyClass` | `S0` read · `S1` contained · `S2` user-scope · `S3` system · `S4` disruptive (ordered: a later class is riskier) |
| `InstallScope` | `user` · `system` |
| `Channel` | `stable` · `beta` · `edge` |
| `Intent` | `fastest` · `faster` · `balanced` · `smarter` · `smartest` |
| `StepKind` | `fetch` · `unpack` · `link` · `py_env` · `container` · `run` · `write_file` · `os_setting` · `pkg` · `installer` · `service` · `probe` · `http_check` · `benchmark` · `ask` · `wait` · `reboot` |
| `RunKind` | `setup` · `resetup` · `change` · `tune` · `update` · `undo` · `uninstall` |
| `RunState` | `WELCOME` · `KB_SYNC` · `BRAIN_SELECT` · `BRAIN_CHECK` · `PROBE` · `FILTER` · `INTENT` · `PLAN` · `VALIDATE` · `REVIEW` · `EXECUTE` · `BENCH` · `TUNE` · `VERIFY` · `PUBLISH` · `DONE` · `WAITING_APPROVAL` · `WAITING_REBOOT` · `PAUSED_BRAIN` · `ROLLING_BACK` · `FAILED` · `CANCELLED` |
| `RunStatus` | `not_started` · `in_progress` · `waiting_approval` · `waiting_reboot` · `paused` · `succeeded` · `failed` · `cancelled` |

`StepKind` is the closed vocabulary of what a recipe step may be. It is defined here because the journal names it;
what each kind does is F04.

**D-F01-4 — The records.** Each is one JSON document or one JSONL line. Field lists are in
[plan.md](plan.md); the generated schemas in `schemas/` are the exact contract.

| Record | File | Purpose |
|---|---|---|
| `InstallRecord` | `fire.json` | scope, Fire version, channel, `machine_id`, created, layout version |
| `Config` | `config.json` | listen address, models folder, intent, sharing, updates, policy |
| `RunRecord` | `runs/<run_id>/run.json` | kind, state, status, intent, constraints, brain, policy, idempotency key, timestamps |
| `Plan` | `runs/<run_id>/plan.json` | the plan in outline: slots, steps with safety classes, residency, totals, approval |
| `JournalRecord` | `runs/<run_id>/journal.jsonl` | one line per transition, brain call, step, result or undo |
| `UndoRecord` | `runs/<run_id>/undo.jsonl` | one line per effect: the inverse action and the captured before-state |
| `OwnershipRecord` | `ownership.jsonl` | one line per file, folder, service, setting or package Fire created, changed or removed |
| `LockHolder` | `lock.json` | who holds the single-writer lock: pid, purpose, version, since when |
| `ReleaseManifest` | `release.json` (not in the state root) | F17's release manifest; typed here because types have one home |

**D-F01-5 — Every object names its machine.** `InstallRecord` creates the `machine_id` once; `RunRecord` and
`Plan` carry it. Nothing is keyed "the machine". This keeps pairing of several machines an addition, not a
rewrite.

**D-F01-6 — Additive growth and unknown fields.** A type grows by adding optional fields. Readers ignore fields
they do not know. The two long-lived documents, `fire.json` and `config.json`, also **keep** unknown fields when
they are rewritten, so an older binary (after an update is rolled back) does not erase what a newer one wrote. An
unknown value of a closed enumeration is an error: it means the file was written by a newer schema major.
Removing or renaming a field, or changing its meaning, raises `SCHEMA_VERSION`.

**D-F01-7 — Schema version.** `fire_types::SCHEMA_VERSION` is `1`. Every top-level document carries
`schema_version`. A reader accepts its own major and older ones it knows how to read; a newer one is a typed
error, never a guess.

**D-F01-8 — Timestamps** are UTC, RFC 3339, with millisecond precision and a `Z` suffix
(`2026-11-13T10:04:11.250Z`). Local time is never written.

**D-F01-9 — JSON Schemas are generated and checked in.** `schemas/<name>.schema.json` is generated from the Rust
types. A test fails when a checked-in schema differs from what the code generates; the same test rewrites the
files when `FIRE_UPDATE_SCHEMAS=1` is set. Other repositories copy these files; they never hand-write them.
`schemas/vocabulary.schema.json` carries the shared enumerations and id patterns for consumers that need only
those.

**D-F01-10 — TypeScript types** are generated from the same source when `apps/web` exists (M2). Nothing is built
for it in M0.

### The state root (`fire-state`)

**D-F01-11 — Where the state root is.**

| | User scope (default) | System scope |
|---|---|---|
| Windows | `%USERPROFILE%\.ever\fire` | `%ProgramData%\Ever\Fire` |
| Linux | `$XDG_DATA_HOME/ever-fire`, or `~/.local/share/ever-fire` when the variable is unset, empty or not absolute | `/var/lib/ever-fire` |
| macOS | `~/Library/Application Support/Ever Fire` | `/Library/Application Support/Ever Fire` |

The Windows user root is outside `AppData` on purpose: writes there can be redirected for a process started from
a packaged host, which would split the state between tools. Other Unix systems follow the Linux row.

An explicit root overrides the table: the `--state-dir` flag first, then the `FIRE_STATE_DIR` environment
variable. An override is how tests, demos and throw-away roots work, and how a controller places the root. The
scope comes from `--scope`, then `FIRE_SCOPE`, then the install record of an existing root, then `user`.

**D-F01-12 — The layout has a version.** `LAYOUT_VERSION` is `1` and is written into `fire.json`. Initialising a
root creates the root folder, `lock`, `fire.json`, `config.json` with defaults, `admin.token`, `ownership.jsonl`,
`runs/` and `tmp/`. Every other folder of the layout is created by the feature that first needs it, through
`fire-state`. `fire.json` is written last, so its presence means the root is complete; initialising a root that a
crash left half-made completes it and keeps what is already there. Initialising a root that is already
initialised changes nothing and succeeds. A root whose layout version is newer than the binary is opened for
reading only; a write is refused with a typed error. On Linux and macOS a root folder that Fire creates is
readable only by its owner (mode `0700`); a folder that already exists is left as it is.

```text
<state root>/
  fire.json            install record
  config.json          settings
  admin.token          control-plane token, owner-only
  secrets.json         headless secret store, owner-only (only when the file backend is used)
  lock                 the single-writer lock (an OS lock is held on this file)
  lock.json            who holds it
  active.json          what is configured now (F09)
  ownership.jsonl      everything Fire created or changed
  keys.json            data-plane key ids and hashes (F11)
  machine/             the machine profile and calibration (F02, F06)
  kb/                  knowledge-base releases, trust record, index cache (F03)
  runs/<run_id>/       run.json, plan.json, plan.<n>.json, journal.jsonl, undo.jsonl, logs/, backup/
  engines/  envs/      installed engines and environments (F04)
  models/  downloads/  the model store (F05)
  services/<id>/       supervised service instances: service.json, pid.json or container.json, logs/ (F10)
  jobs/<job_id>/       a job the model endpoint keeps: job.json, output; owner-only (F11, M6)
  bench/  telemetry/   results and metrics (F06, F18)
  tmp/                 scratch space, safe to delete when no process holds the lock
```

**D-F01-13 — Paths.** Callers name a file by a path relative to the state root. `fire-state` refuses an absolute
path, a `..` component, a drive or root prefix and an empty path. In records, a path inside the state root is
stored relative, with forward slashes, on every operating system; a path outside it is stored as it is.

**D-F01-14 — A JSON file is replaced atomically.** The bytes are written to a new temporary file in the same
folder, flushed to the disk, and renamed over the target. On Linux and macOS the folder is then flushed too, so
the rename itself survives a power loss. On Windows the rename replaces the target in one step; if another
process holds the target open, the rename is retried for up to one second before it fails. A reader therefore
sees the old file or the new file, never a mixture. A crash can leave a temporary file behind; they are named
`.<target>.<pid>.<n>.tmp` and are swept when the lock is next taken.

**D-F01-15 — One writer at a time.** A process that wants to write takes the single-writer lock: an exclusive
operating-system lock on the file `lock`, which the system releases by itself when the process dies. The holder
then writes `lock.json` with its pid, purpose, Fire version and start time, and removes it on release. A second
process is refused at once with a typed error that carries the holder's pid when `lock.json` can be read.
`lock.json` without a held lock is a leftover of a crashed process: it is reported as stale and overwritten by the
next holder. Reads need no lock. The lock is on a separate file from the holder record because on Windows a
locked file cannot be read by another process.

Write access in the API is tied to the lock: the functions that write take a reference to the held lock, so code
that has not taken it does not compile.

**D-F01-16 — Append-only JSONL.** A record is appended as one line in a single write and flushed to the disk
before the call returns. When a file is opened for appending, a last line that is incomplete or is not valid JSON
is cut off and the number of bytes dropped is reported: it can only be a write that a crash interrupted. A reader
without the lock skips such a last line and says so. An invalid line that is **not** the last one is corruption
and is a typed error naming the line.

**D-F01-17 — The run store.** A run is a folder `runs/<run_id>/`.

- `run.json` is rewritten atomically on every state change.
- `plan.json` is the current plan. When a new plan replaces it, the old one is first copied to `plan.<n>.json`
  (`n` counts from 1), then `plan.json` is replaced atomically; there is never a moment without a plan file.
- `journal.jsonl` carries a `seq` that starts at 1 and rises by exactly 1 per record within the run. Opening a
  journal reads the last valid `seq`; a gap or a step backwards in an existing file is a typed error.
- `undo.jsonl` carries its own `seq` the same way; a journal record points to its undo record with `undo_ref`.

**D-F01-18 — The ownership manifest.** `ownership.jsonl` gets one line whenever Fire creates or changes a file,
a folder, a service, a setting or a package, with the run that did it, and one line when it removes one. The
current set is what remains after replaying the file. Uninstall removes that set and nothing else.

**D-F01-19 — Undo is recorded before it is needed and replayed in reverse.** An effect appends its undo record
(the inverse action and the captured before-state) before the effect is applied, so a crash between the two leaves
an undo record for something that did not happen — which the inverse action must tolerate — and never an effect
with no record. Undoing a run walks its undo records from the last to the first, hands each to an effect handler
(a trait; the real handlers are F04), and journals the outcome of each. Records that the journal already shows as
undone are skipped, so an interrupted undo continues where it stopped. A record marked irreversible is not
attempted; it is listed in the report. Replay stops at the first failure and reports it.

**D-F01-20 — Everything written passes the redactor.** Two levels:

| Level | Removes | Applied to |
|---|---|---|
| secrets | values registered as secrets, bearer tokens and `Authorization` values, common API-key shapes and Fire's own five token prefixes (D-F01-53), signed-token shapes, credentials inside URLs, values of fields named like a credential | every JSON and JSONL write, without exception |
| secrets and identity | all of the above, plus the user's home folder (replaced by `~`) and the machine's host name (replaced by `<host>`) | the free-text fields of run records (`constraints`, `brain`), plans (each slot's `why`) and journals (`outputs`, `brain`, `message`); step logs; and everything meant to leave the machine |

Settings, the install record, undo records and the ownership manifest get the first level only: they hold real
paths because undo and uninstall need them. Ids, enumerations and timestamps never go through the identity pass,
so a machine whose host name happens to equal a state or an intent cannot corrupt a record. Two files are written
by a dedicated owner-only writer and not by the redactor, because their content **is** a secret: `admin.token`
and `secrets.json`.

**D-F01-21 — The admin token.** `admin.token` holds one line: `fire_adm_` followed by 64 hexadecimal characters
from the operating system's random source. It is created with initialisation and readable only by its owner.
Reading it on Linux and macOS fails with a typed error if the file is readable by the group or by others.

**D-F01-22 — Secrets live in the operating system's keychain, with a file fallback.** One trait, `SecretStore`
(get, set, delete by name), four backends:

| Backend | Where | Used when |
|---|---|---|
| Windows credential store | per-user credentials named `ever-fire/<name>` | Windows, a signed-in user |
| macOS keychain | generic passwords, service `Ever Fire`, account `<name>` | macOS, a signed-in user |
| Linux secret service | items with attributes `service=ever-fire`, `name=<name>` over the session bus | Linux with a running secret service |
| file | `secrets.json` in the state root, owner-only, not encrypted | headless and system scope, or when no keychain answers |

M0 builds the trait, the file backend and an in-memory backend for tests. The three keychain backends are
designed here and not built yet: each needs code that the build pipeline cannot yet link or test
(D-F17-4), or direct system calls (Q-F01-9). A secret value is held in a type whose debug output is `[redacted]`.
Code that reads a secret registers its value with the redactor, which then removes that exact value from
everything written.

**D-F01-23 — No unsafe code in these two crates.** Both forbid it. Everything above is built on the standard
library's file, lock and permission interfaces.

### M3: the types the first path is built on

Several crates import these types. Each type is named once, with its meaning, its unit and what its absence means: **unknown is never zero, never empty and never
`false`**. They answer the requests `AR-F01-1` … `AR-F01-9` of specs F04, F10 and F11.

**D-F01-24 — A journal line names its step by id and by phase, and a line that does not still reads.**
`StepRef` gains `id` — the step's id in its recipe, which `on_failure` and the knowledge base's run log are keyed
by — and `phase`: `steps`, `verify` or `rollback`. `n` is the step's position **in the list its phase names**,
from 1; `n` alone could not say whether the second step is of `steps` or of `verify`. `variant` becomes optional.

| Field | Absent means |
|---|---|
| `id` | not recorded: the line was written before M3, or the step is a built-in action, which is no step of a recipe. Never an empty string |
| `phase` | not recorded, for the same two reasons. A reader must not take it for `steps` |
| `variant` | the step is a built-in action, which has no variant. Never an empty string |

A line written by M0 to M2 holds `recipe`, `variant`, `n` and `kind` and nothing else. It reads, and written back
it is the same line: nothing is added to it.

**D-F01-25 — Two inverses change: an artifact is removed, and a service is an instance.** `UndoAction` gains
`remove_artifact { artifact }`: the artifact Fire fetched into its store, named by the id of its pin and never by
a path. `drop_reference` stays what it was — a file Fire did not create, never touched — because a fetched
artifact is the opposite case. `UndoAction::Service` now carries `operation` as the closed list a `service` step
has (`register`, `start`, `stop`, `restart`, `unregister`) and `service` as a `ServiceId`, `svc_<ULID>`: the
**instance**. A definition's slug in its place does not read (spec F10, D-F10-8). *What old data does:* no
`service` undo record was ever written — nothing before M3 carried out a step — so no line on any disk changes
meaning.

**D-F01-26 — A plan says what it does not have by leaving it out.** Four changes to `plan.json`, one rule:

| Field | Now | Absent means |
|---|---|---|
| `PlanSlot.variant` | optional | the release carries no recipe for the engine on this machine, so there is no variant to name (D-F09-43) |
| `PlanStep.variant` | optional | the step is a built-in action |
| `Plan.actions_sha256` | new, optional: 64 lower-case hexadecimal characters | no action list was written for this plan — every plan made before M3. It is not "nothing to compare": a plan without a digest is one the executor has not been shown and does not carry out (D-F04-20) |
| `PlanStep.undo` | gains the member `kept` | — |

A plan step is a recipe's or a built-in action's, and `recipe` says which: a recipe id, or the name of a member
of `BuiltinAction` — `store/model` today — which no recipe id can be, because a recipe id begins with an article
id and an article id has a dot in it (D-F04-38). `PlanStep::builtin()` is the one reading of that. `UndoKind::Kept`
says that Fire derives the inverse and a default undo does **not** apply it (D-F04-26): a person who is shown
`auto` for a five-gibibyte model would be told something that does not happen.

*What old data does:* M2 wrote `"variant": ""` for a slot whose engine had no recipe, because the field could not
be absent. An empty string there reads as absent, and is not written back.

**D-F01-27 — An undo record can be kept, and "open" has one reading.** The replay knew "undone", "failed" and
"irreversible". It gains **kept**: the inverse was not applied, on purpose.

- *Who says so.* `UndoEffects::apply` returns `Applied::Undone` or `Applied::Kept`. The handler decides, not the
  replay: it knows what the record's effect made and what the undo was asked to remove. The same handler, asked
  to remove what an earlier replay kept, answers `Undone` for the same record.
- *How it is written.* One journal line of kind `undo`, with the result `skipped` and `outputs.kept: true`,
  pointing at the record with `undo_ref`. `JournalRecord::is_kept_undo()` is the one reading of that line, and
  `mark_kept()` the one way to write it. A skipped undo line without the output is an irreversible record.
- *Once.* A record is said to be kept unless the journal's last word on it already is that. Ten default undos
  write one line.
- *It stays open for a replay.* A kept record is handed to the handler again by every later replay. The first
  that answers `Undone` is journalled `ok`, and from then on the record is never handed out again.
- *The report.* `UndoReport.kept` lists the kept records. A kept record does not make a replay incomplete.

`fire_state::undo::standing(run)` reads, from the run's two files and without a lock, where every record stands:

| Standing | When | Is it an open effect? |
|---|---|---|
| `undone` | the journal's last undo line for the record says `ok` | no |
| `kept` | it says kept | **no**: a file in the store rests on nothing a run installed, so it holds no earlier run back (D-F04-25) |
| `irreversible` | the record's action is `irreversible` | **no**: it can never be applied, so waiting for it would hold every earlier run back for ever |
| `open` | there is no undo line for it, or the last one says `failed` | yes |

A run **has open effects** exactly while one of its records is `open`; `UndoStanding::has_open_effects()` is the
one function that says so, and the order rule of D-F04-25 is stated in its terms. A kept record whose removal
then **failed** is `open`, not `kept`: what is on disk is no longer known to be the whole thing that was kept. A
default undo after that keeps it again and says so again.

*What old data does:* a journal without a kept line reads as before; the fold gives `open`, `undone` and
`irreversible` exactly as the replay of M0 did.

**D-F01-28 — A total nobody worked out is absent.** `PlanTotals.reboots` and `PlanTotals.minutes` are optional,
and absent means *not worked out*. `reboots: 0` means the plan was checked and needs none. `minutes` is whole
minutes, `[low, high]`; `[0, 0]` is not an estimate and is never written. `download_bytes`, `disk_bytes` and
`elevations` stay figures, because they are sums Fire computes.

*What old data does.* Every `plan.json` and `review.json` written by M2 holds `"minutes": [0, 0]` and
`"reboots": 0`, which no step of that milestone computed. Nothing takes no time, so `[0, 0]` can only be that
marker: a document that holds it states no duration, and a `reboots` of nought beside it is the same marker and
states no count. A `reboots` of nought beside a real duration, or beside none, is a count and is kept. So an old
run reads, and reads as what it meant. A file that is **served** is served as its bytes (D-F09-37), so a view
still receives the old pair from an old run and must show it as not estimated, which the setup view does.

**D-F01-29 — The layout names three more places.** `runs/<run_id>/logs/` holds each step's captured output and
`runs/<run_id>/backup/` the content a `write_file` step replaced, one file per undo record, named by the
record's `seq`; `fire_state::runs` names both (`LOGS_DIR`, `BACKUP_DIR`). `backup/` is one of the run's records:
an undo never removes it. `services/<service_id>/` holds `service.json`, `pid.json` while a process runs, and
`logs/` (spec F10, D-F10-26). Each is created by the feature that first writes there.

**D-F01-30 — Which types are closed.** D-F01-6 stands for every record of Fire's own, the new ones included:
`active.json`, `keys.json`, `service.json`, `pid.json`, a load report, a request's timing — a reader ignores a
field it does not know. A type that **follows a closed object of the knowledge base's signed schema** is closed
instead: a recipe and its parts, a service definition and its parts, an adapter (D-F04-5, D-F10-9). There an
unknown field is a mistake, and where the schema and the type disagree **the schema wins**. Because such a type
refuses what it does not name, its whole set of properties is a contract point (`ContractPoint::Object`),
compared for equality in both directions; and those contract points are compared on every run against a copy of
the signed schema kept in `crates/fire-types/tests/kb/schema-1/`, so the comparison never skips. One type can be
written and not read: an `Action` (D-F04-16) and the document that holds a new key.

**D-F01-31 — Record files: one line per record, and a file that only grows.** Some of what Fire keeps is
neither a document that is replaced whole nor a journal of what was done: it is what was observed, in the
order it was observed. `fire_state::RecordFile` is that kind of file, and it is deliberately small — no
sequence numbers, no transitions, no inverse. `append` takes the lock, makes the folder when it is not
there, writes one record as one line and flushes it to the disk before it returns; a last line that an
earlier write left unfinished is cut off by the next `append` and left out by `read`, exactly as the
journal's reader does (D-F01-9), and reading never changes the file. A whole line that does not read as the
record is `Corrupt`, with its line. Credentials are scrubbed from a line as from everything else.

**Benchmark ownership (AR-F01-F20-1).** Each new line in `bench/results.jsonl` names the machine of
the state root, including measurements outside a run. A line written before this field existed
belongs to the local machine. Reading it leaves the file and the stored bytes served by F12 intact.
This local identifier is never part of the anonymous result row (F18).

**Which files are of this kind:** `bench/results.jsonl` (F06, D-F06-29), and no other today. A file joins
this list here before anything writes it. **An undo never names a record file** (F04, D-F04-26): records
only grow, removing a setup does not remove what was measured, and uninstall removes the file with the
state root.

### M4: system scope, and the helper's folder

**D-F01-32 — A system root is owner-only on every system, and the helper keeps its own folder there** (spec
F04, D-F04-93).

- *Windows.* The system root (D-F01-11) is created by `fire-helper` with a protected access list: SYSTEM and the
  Administrators group have full control, inherited by everything below, and nobody else has anything. The
  account of the system service (M7) is added when it exists. Every open of a system root checks the list; one
  that grants anyone else any right is refused with exit 6, `permission_denied`, reason `ACCESS_TOO_WIDE`. This
  lifts "system scope is not supported on Windows" of §4.
- *Linux and macOS.* The system root is owned by root, or by the service account F17 creates, with mode `0700`
  and files `0600`; every open checks the owner and the mode, as the token's check does (D-F01-21).
- *No unsafe code here* (D-F01-23). `fire-state` takes a trait, `AccessGuard` (`make`, `check`). The Unix
  implementation is in `fire-state`, over `std::os::unix::fs`; the Windows one is in `fire-helper`'s `sys`
  module, which may call the system directly (Q-F01-9); `fire-cli` hands it in. Tests use a fake.
- *The helper's folder.* `helper/` under the system root, whatever scope Fire itself runs in: `ledger.jsonl`
  (what the helper did, with what it read before), `trust.json` (the newest release it verified per channel),
  `work/` (the copies it runs, removed when it ends). Only an administrator or root writes it; everyone may read
  it. It is not one of a run's records: no undo names it, and uninstall (F17) removes it after applying the
  ledger's open entries.
- *A run's `helper/`.* `runs/<run_id>/helper/<journal_seq>.json` holds the request Fire wrote for an elevated
  action. It is one of the run's records (D-F04-26).
- *The undo record of an elevated effect* keeps its meaning: `safety` S3 or S4 says that undoing it needs the
  same rights, and the replay's handler sends it to the helper, which trusts its own ledger and not the record
  (spec F04, D-F04-75). `UndoAction` gains `remove_link`, `remove_hook`, `remove_image`, `remove_container` and
  `rollback`, and `OwnedKind` gains `link`, `hook`, `image` and `container` (`AR-F01-20`), types
  first.

**D-F01-33 — The access guard.** `fire_state::AccessGuard` (`make`, `check`) and
`layout::init_guarded(root, options, guard)`: at system scope the root is given its owner-only access
before anything is written in it and checked when it is complete (`StateError::AccessTooWide`, exit 6);
at user scope no guard is used. On Linux and macOS a missing guard is `OwnerOnlyModes` — the root folder at
mode `0700`, refused when it is a link or grants the group or others anything. On Windows the guard is
`fire_helper::SystemRootAccess`: SYSTEM and the Administrators group take ownership and full control,
inheritance from above is cut, and the check reads the security descriptor the system's own tool saves
(by identifiers, so a translated account name changes nothing) and refuses an allowing entry for anyone
else. Changing a folder's owner needs an administrator, so on Windows a system root is made by the helper,
elevated; until that operation exists `fire state init --scope system` stays `unsupported_platform` there
and no test touches an access list. `FakeGuard` records and can refuse, for every host's tests.

### M4: an inverse that writes lines of its own

**D-F01-34 — The replay opens the journal for each line it writes** (spec F04, D-F04-137). An inverse may journal
lines of its own: a variant's own `rollback` steps are carried out when the replay reaches their record, each
with its `step` and `result` lines in the run's journal. A journal held open across `UndoEffects::apply` keeps the
number of its last line and would write the replay's `undo` line under a number those lines already took, so
`replay` opens the journal once to repair a torn last line, then opens it again for each line it appends and
closes it. The order is unchanged: the inverse's own lines, then the replay's line for the record. *Proven by:*
`undo::tests::an_inverse_that_journals_its_own_lines_is_not_overtaken` — every line numbered in order, the
journal read whole.

**D-F01-35 — `plan.json` gains its alternates** (`AR-F01-20`; F04 D-F04-138). `Plan.alternates`, a list of
`Alternate { recipe, step, alt, variant, actions, actions_sha256 }` — `actions` the previews of the alternate's
list numbered from 1 — and `Plan.alternates_sha256`. Both are optional and left out when there is none, so every
plan written before reads as it did and is written with the same bytes; `schemas/plan.schema.json` and the local
API's description are generated again.

### M4: a user root's access list on Windows

**D-F01-36 — A user root whose folder `fire state init` creates is given an access list of its own; an existing
root keeps its list** (with F10's D-F10-86: a root on a second volume would inherit the volume's list — every
signed-in account may modify, every local user may read, `admin.token` included — and the account could not
label a step's folder there).

- *What.* On Windows, at user scope, when the call creates the root's folder: before anything is written in it, the
  folder is given F10's `confine::own_list` — the account, SYSTEM and the Administrators group, full control,
  inherited by everything below, nothing from above. That is the list the account's own profile folder has, so
  the default root (D-F01-11) is unchanged, and a root on another volume is no wider than it. On a volume that
  keeps no access lists nothing is set and the root works without it (a `run` step there is refused, F10
  D-F10-87).
- *How.* `layout::init_guarded` at user scope calls the guard's `make` only on a root folder this call created, and
  never `check`; `fire_engines::confine::UserRootAccess` is the guard (the system calls are F10's, so this crate
  stays without unsafe code, D-F01-23); `fire state init` hands it in on Windows at user scope. Linux and macOS are
  unchanged (mode `0700` on a folder Fire creates).
- *An existing root is not changed* — not at init, not at a run. A folder that existed before keeps the access its
  owner gave it, as on Linux and macOS (D-F01-12). The defect needs no repair of the root: a `run` step's folder
  carries its own list (D-F10-86). Changing the list of a whole existing tree (engines, models of many gigabytes,
  folders a person may have shared on purpose) is a change to the person's files that no run asked for; an
  explicit owner-only list and its check for a user root are not built yet (§4).
- *Proven by:* `layout::tests::a_user_root_this_call_creates_is_given_its_access_and_not_checked` (with
  `FakeGuard`), and F10 §10.5's case run on a root on a second volume.

### M4: a system root on Windows, made by an administrator

**D-F01-40 — On Windows a system root is made, and used, by a process that is an administrator; the command
line hands in the helper's access list** (replaces the last sentence of D-F01-33). Without it, `fire state init
--scope system` would stay refused on Windows (exit 7): the command would never hand
`fire_helper::SystemRootAccess` to `layout::init_guarded`.

- *Who makes it.* A system root is SYSTEM's and the Administrators group's alone (D-F01-32): a process that is no
  administrator cannot read it once it is made. So a root made for such a process — through the helper and its
  prompt — would be one it cannot open; and the helper carries out one action of a run per start (F04 D-F04-74),
  while the root comes before any run. A system root is therefore made by the process that will use it, which
  runs as an administrator: an elevated terminal, a controller (F19), the system service (M7) — F04 D-F04-93's
  "who uses a system root". That process gives the folder its access list itself, with the helper's library code;
  no prompt is shown, because none is needed.
- *How.* `fire state init` at system scope on Windows asks a trait, `commands::state::SystemRoot`, whether this
  process is an administrator — `fire_helper::launch::administrator()`, which on Windows reads the token's
  mandatory label from `whoami /groups /fo csv /nh` by its identifier (high, `S-1-16-12288`, or above), so a
  translated system reads the same — and for the access list (`fire_helper::SystemRootAccess`). Yes: the root is
  created, given its list before anything is written in it, and checked when complete (D-F01-33); a list wider
  than its owners is exit 6. No: exit **6 `permission_denied`**, before anything is created, with the sentence
  that a system root on Windows is SYSTEM's and the Administrators group's alone and is made and used from a
  terminal started with "Run as administrator". Exit 7 is not returned for it (F15 D-F15-42). A user root
  is handed D-F01-36's list through the same function, as before. Linux and macOS
  are unchanged: the folder's mode is the rule, and a root made by an account that may not write there is the
  system's own refusal, exit 6.
- *Tests* never touch an access list (D-F01-33): the command's logic runs over a fake (`Told`, with `FakeGuard`)
  on every host, the token's reading is a parser tested on text, and the binary's test of a refusal skips itself
  when run elevated. The check on every open of a system root, not only at `init`, is D-F01-54.
- **A-F01-24** On Windows (the logic over the fake, on any host): a process that is no administrator is refused
  with 6 and nothing is created, and the access list is not asked; an administrator's root is given its list and
  checked (`make`, then `check`), and one too wide is refused with 6; a user root, and a system root on Linux,
  ask nothing. The token's reading: high and system levels are an administrator, medium and below are not, a
  member of the Administrators group at medium level is not, and text with no label is not.

### M5: what the local API's writing routes need of the types

**D-F01-41 — A run keeps the digest of the request that created it, and an operation has a typed id**
(`AR-F01-22`; spec F12, D-F12-61, D-F12-62). `RunRecord.request_sha256` is the SHA-256 of the canonical JSON of
the request that created the run (`Sha256Hex`), optional, beside `idempotency_key`: a second request with the same
key is answered with that run only when its digest is this one. A run made before it, or by a command with no key,
has none, and reads as before. `OperationId` (`op_<ULID>`) is a typed id like the others, for the long operations
the local API accepts and follows (a sync, a measurement, a sign-in, an undo); it names no file — an operation lives
in the server's memory.

**D-F01-42 — The undo report and the key list are shared types** (`AR-F01-23`; spec F15, D-F15-20 and D-F15-22;
spec F12, D-F12-62 and D-F12-63). What `fire undo --json` prints is `fire_types::UndoReport` (`reason?` an
`ActionCode`, `runs[]` of `RunUndone` with `undone`, `already_undone`, `kept` of `UndoKept`, `irreversible`, `left`
of `UndoLeft`, `unregistered`, `failed?` of `UndoStopped`), byte for byte the document the command printed before;
an undo the local API carries holds it as its operation's `result`. What `fire keys list --json` prints is
`fire_types::KeyList` of `KeyShown` (`key_id`, `name`, `created`, `revoked?`), which `GET /fire/v1/keys` answers.
Both have their schema under `schemas/` (`undo-report`, `key-list`). The command and the route print one document
each, because there is one type.

- **A-F01-25** `run::tests::the_request_digest_is_optional_and_kept` and
  `undo::tests::an_undo_report_round_trips_and_leaves_out_what_is_absent`; the schema drift test; `fire-cli`'s
  undo tests unchanged but for the reason's type.

### M6: every model type, the types first (`AR-F01-M6-1`)

F11 §11, F10 §11, F06 §16 and F09 §16 ask for their types together under this spec, so that the router, the
engines and residency, and the plans start from one `fire-types`. Everything here is additive: every new member is optional and says what its absence means, every
document of M3 to M5 reads and is written back byte for byte, and no behaviour changes.

**D-F01-43 — The route table is a property of `Route`, kept beside the endpoint's documents.** `Route` stays
where M3 defined it, in `service` beside the knowledge base's adapter that lists it, and `endpoint` re-exports
it with its table: `Route::ALL`, `as_str`, `paths()` (each `RoutePath { method, path, body }`, the one that
names the model first; `videos` has four, its job read, fetched and removed at `/v1/videos/{job_id}`, the one
variable segment, `JOB_ID_SEGMENT`), `body_kind()` and `slot()` (`None` for `models`). `BodyKind` is `json`,
`multipart`, `none`, `upgrade`; `RouteMethod` is `GET`, `POST`, `DELETE`, its own list rather than the recipe's
`HttpMethod`, which is the knowledge base's closed list of what a check may send. `ModelState` gains `cold`,
appended; `ModelCardFire` gains `routes[]` and `residency` (`ResidencyMode`: `resident`, `on_demand`), both
absent on a card of M3; `ActiveConfig` gains `residency { idle_unload_s? }` and `devices[] { device,
budget_bytes }` (`DeviceBudget`), both absent in a file published before M6; `RequestTiming` gains
`load_wait_ms?`, `convert_ms?` and `job?`. `RefusalReason` gains the sixteen reasons of F11 §11.3, appended,
with `ALL` and `as_str`; the router's answer table (`fire-router` `answers.rs`) carries their rows as §11.3
states them — a class `conflict` (47, 409, `invalid_request_error`) for `JOB_NOT_DONE` — because its match is
exhaustive, and no route reaches them until the router serves them. *Why a re-export:* moving `Route`
would rename it for every reader of the adapter; one type has one table either way.

**D-F01-44 — A job is a record on disk and a document on the wire, and both use Fire's words.** `JobId`
(`job_<ULID>`) joins D-F01-2's table. `JobRecord` is `jobs/<job_id>/job.json`: `job_id`, `route`, `model`,
`slot`, `key_id?` (absent: the run's own key), `state` (`JobState`: `queued`, `running`, `done`, `failed`,
`cancelled`), `created`, `updated`, `finished?`, `output? { bytes, content_type, sha256 }` (`JobOutput`) and
`error?` (`JobError`: `ENGINE_FAILED`, `ENGINE_RESTARTED`, `JOB_TIMEOUT`, `OUTPUT_TOO_LARGE`,
`UPSTREAM_INVALID`, `RESULT_NAME_REFUSED`, `CANCELLED`, each with a sentence). The record contains
neither the request nor the name the engine gave its output (D-F11-119). The
document `POST /v1/videos` and `GET /v1/videos/{job_id}` answer is `JobDocument`: `id`, `object` (`video`),
`model`, `status`, `created_at`, and `completed_at?` and `error? { code, message }` (`JobFailure`) when there
are. *Decided here:* `status` uses `JobState`'s words, not another vocabulary — the document is Fire's own
(D-F11-47), and one job has one set of states; times are seconds since 1970, as a model card's `created`.
The layout gains `jobs/` (`fire_state::layout::files::JOBS`, `JOB_RECORD`, `JOB_OUTPUT`), created by the
router with its first job.

**D-F01-45 — What residency and several engines need, typed.** `ResidencyView` (`GET /fire/v1/residency`):
`idle_unload_s?`, `devices[]` (`DeviceLedger`: `device`, `budget_bytes`, `held_bytes`, `free_now_bytes?`) and
`instances[]` (`InstanceResidency`: `service_id`, `model`, `slot`, `residency`, `state` — the supervisor's
`ServiceState` — `claim?`, `in_flight`, `last_used?`, `idle_since?`). *Decided here:* four members beyond
F11 §11.1's list, because D-F11-53, D-F11-54, D-F11-58 and F10's D-F10-78 each say "the administrator's view
says why": `unloaded? { at, cause, for_model? }` (`UnloadCause`: `idle`, `room`, `by_hand`), `load_refused?` (the
`RefusalReason` the last request for its load got), `start_error?` (the start's own `StartError` behind
`LOAD_FAILED`) and `notes[]` (`ResidencyNote`: `RELEASE_UNOBSERVED`). An instance whose definition claims
nothing has `claim` absent, never an empty claim. For F10 §11: `HeldMemory { devices[] { device, held_bytes,
claims[] { service_id, bytes } }, unclaimed[] }` is what `Supervisor::held()` answers and the ledger reads;
`LoadReport` gains `beside[]` and `cards_before[] { device, free_bytes? }` (*decided here:* the reading of
each card of the claim before a start, absent where the probe could not read it — how "the view of that
device was unknown" is said, D-F10-76); `StartFailure` gains `device?` beside its two figures;
`SampleScope::Container`; `ConfineNote::ContainerNetwork`, and `Launched::Container` with its row in
`confine::expected` (on Linux nothing applied, `NOT_ASKED` and `CONTAINER_NETWORK`; elsewhere no container is
started); `ContainerRecord` (`services/<service_id>/container.json`: `name`, `image`, `digest`, `started` as
the runtime wrote it, `port`, `fire_pid`, `at`, `confinement?`) in place of a `PidRecord` for an instance whose
processes are the runtime's.

**D-F01-46 — What the plans of several slots need, typed; two members stay as they are.** For F06 §16:
`TestKind::{ALL, as_str, higher_is_better}`; `SlotEstimate { level, metric, figure, first_audio_ms?, basis[] }`
with `SlotBasis` (the row, its coefficient and each `ScaleRatio { of, plan, reference }`, `ScaleOf`:
`active_params`, `pixels`, `steps`, `frames`), carried by `RankedCandidate.estimate?` and
`FilteredCandidate.estimate?`; `MemoryPlan.working_set[]` (`WorkingSetEvidence`, kept apart as the buffers are)
and `DeviceMemory.working_set_bytes?`; `RankRequest.reserved[]` (`MemoryClaim`s); the five reason codes,
appended after the others so that no older code's order moves; `Absent::NoDuration` for a benchmark; a
calibration's speed entry `metric?` (absent: `tg`) and `working_sets[]` (`WorkingSetCalibration`). For F09
§16: `Plan.residency.rule?` and `PlanStep.shared_by[]`. `RankedCandidate.speed` and `MemoryPlan`'s text
members (`context`, `context_native`, `layers`, `layers_on_best_device`) are made optional by the estimator
(F06 D-F06-76), not here: a candidate of a slot without context or tokens has no honest value for them, and
every one of their some sixty readers is in the estimator's crates. A plan of `text` writes them as before.

**D-F01-47 — The knowledge base's new shapes are read first where Fire's copy of its schema does not stand
in the way, and the rest follow with K07's schema.** K07 (`R-K07-1`) asks Fire's types to follow every
shape of its §9. The shapes in open objects are here, typed to K07's text: a model entry's `serving` (`Serving`:
`max_input_tokens?`, `width?`, `height?`, `pixels?`, `sizes[]`, `steps?`, `frames?`, `request{}`, `working_set[]`
of `WorkingSetTerm { id, gib? | bytes_per_pixel?, basis, rows?, note?, extra }`), an artifact's `parts[]`
(`ModelPart { role, artifact }`), the modalities `embedding` and `score`, the five coefficients
(`asr_rtf_reference`, `tts_rtf_reference`, `tts_ttfa_reference_ms`, `img_s_reference`, `vid_s_reference`) and
the three references (`reference_pixels`, `reference_steps`, `reference_frames`), an intent's `slots{}`
(`SlotPolicy { speed_floor?, speed_cap?, task? }`), the quality policy's `metric_kinds{}` (`MetricKind`:
`higher`, `complement_of_100`), a workload's `slot?`, and `ResidencyPolicy` (`rules[]` of `ResidencyRule { id,
when, resident[], on_demand[], idle_unload_s? }`, following `policy-residency.schema.json`, which exists).
Their contract points disagree with a schema older than K07's on exactly four points — `Modality`,
`PriorCoefficient`, `WorkloadPolicy` and `QualityPolicy`; that comparison runs only by hand
(`FIRE_KB_SCHEMA_DIR`). The shapes
whose schema file this repository keeps a byte copy of (`crates/fire-types/tests/kb/schema-1/`) — the
adapter's `why`, `accepted_fields`, `media_parts` and `jobs`; a service's `exec.container`; `expect.body`; a
proof's `multipart`; a recipe's `ref: model_part`; a buffer term's `slots`; a benchmark profile's `request`; a
pin's `media`; a result row's `engines_beside` — and `fire-eval`'s gate case `slots` wait: a type that names a
member the copy does not state fails the comparison every build runs, and the copy is never edited by hand.
They follow in one more types change, made from K07's schema commit as the copy is always refreshed (the
copy's README): D-F01-48. *Not here, because they are not types:* the reserved names of F10's D-F10-80 (a table
of `fire-engines`), the limits of F11's
D-F11-59 (`fire-router`'s `Limits`), `RunRequest.slots` (`fire-server`, with `AR-F15-M6-3`) and the stand-in
engine's modes (the router's).

- **A-F01-26** `endpoint::tests::a_route_has_one_slot_one_path_and_one_body_kind`,
  `an_active_config_of_m3_reads_without_devices_or_residency`, `a_model_card_of_m3_reads_and_writes_as_before`,
  `a_job_record_holds_no_field_of_the_request`, `every_new_word_is_written_as_the_spec_names_it`,
  `the_residency_view_says_what_is_held_where_and_why_a_model_is_not_loaded`;
  `calibration::tests::an_older_plan_and_calibration_read_as_before`;
  `kb::bench::tests::the_direction_of_every_test_kind_is_stated`; the round trips of each module's new members;
  the schema drift tests, and the OpenAPI document regenerated with the view's generated types.

**D-F01-48 — The held-back shapes are typed, and a shape whose behaviour another spec owns is refused by name
until it is built.** The copy holds K07's schema byte for byte and the types name every shape D-F01-47 held
back, so a release that states them reads, and every contract point agrees with the knowledge base's schema
(the hand comparison, `FIRE_KB_SCHEMA_DIR`: none disagrees). A member that is read and not acted on would be a
silent change, so where a shape asks Fire for behaviour not built yet, the reader that meets it says so instead
of acting as if it were absent:

| Shape | Read by, until it is built | Built by |
|---|---|---|
| a service's `exec.container` (`bin` is optional: exactly one of the two, as `recipe check` holds) | `resolve` refuses to register it, `STEP_KIND_NOT_BUILT` on `exec.container` | F10 §11 |
| a probe's `multipart`, and an `expect.body` on a probe | *built* (F10 D-F10-97): asked and compared at every start | F10 §11 |
| a check's `expect.body` (`http_check`), and its `multipart` | *built* (F04 D-F04-152): resolved into the action and compared; `recipe check` holds it never beside `json` | F04 |
| `ref: model_part` | the parameter is unresolved, `PARAM_UNRESOLVED`: the recipe is not offered | F04, with the knowledge base's `R-K07-11` |
| a buffer term's `slots` | the estimator gives the term no size (`BUFFERS_UNKNOWN`), as for a member it does not read | F06 §16 |
| a benchmark profile's `request`, a row's `engines_beside` | typed; the M5 benchmark sends no `request` member and states `engines_beside` absent | F06 §16 |
| a gate case's `slots` | `fire-eval` refuses a gate whose case plans slots other than the gate's | F09 §16 |
| the adapter's `why`, `accepted_fields`, `media_parts`, `jobs`; a pin's `media` | typed, read by the router as F11 §11 builds it | F11 §11 |

### M7: a server's id

**D-F01-50 — A server's start has an id of its own.** `ServerId` (`srv_<ULID>`) joins D-F01-2's table. A
`fire serve` makes one when it starts and keeps it in memory only: it names no file and is never written to the
state root. `Status.server_id` and the answer to a launch token carry it (F12, `AR-F12-F16-2`), and `fire open
--json` prints it (`AR-F15-F16-1`), so that the desktop app (F16 D-F16-5) can tell the server it opened a
session on from one started since without comparing process ids, which the system reuses. It is the only type
the desktop app adds here; the documents that carry it are the server's (`fire-server`).

- **A-F01-28** `ids::tests::every_kind_has_its_own_prefix` (with `srv`) and the round trip of a `ServerId`.

### M7: a release, an install and an update, the types first (`AR-F01-40`)

F17 §9 asks for its types in one additive pull request before any code reads them. Every new member is optional
or has a default, and every document of M0 to M6 reads and is written back byte for byte.

**D-F01-49 — What a release, an install and an update are, as types.** In `release`: `ReleaseManifest` gains
`layout_version?` (absent means 1, `layout()`), `ArtifactKind` gains `launcher`; `BundlesManifest`
(`bundles.json`) with `BundleArtifact`, `BundleKind` (`package`, `bundle`) and `BundleFormat` (`tar_gz`, `zip`,
`nsis`, `app_zip`, `dmg`, `appimage`, `deb`, `rpm`); the channel's pointer `latest.json` is `ReleasePointer` —
F17 calls it `LatestPointer`, a name the knowledge base's pointer already has in `kb`, so the Rust name differs
and the file's name does not; `release_tag` and `rolling_tag`. The canonical form the two signed documents are
signed in (`signed_bytes`, `canonical_json`: keys sorted, no space, the top-level `signatures` left out) is
defined here, beside the documents, so the pipeline that signs and the updater that verifies call one function
(F17 D-F17-19). A new module `update`: `InstallManifest` (`install.json`) with `InstallMethod`, `ReleaseTrust`,
`InstalledFile`, `InstalledHelper`, `InstalledService` and `ServiceKind`; `ServiceRegistration`, what
`fire service status` prints; the records under `update/` — `TrustFloors` (`trust.json`), `AvailableRelease`
(`available.json`) with `UpdateApplies`, `UpdateHistoryLine` (`history.jsonl`) with `UpdateOutcome`,
`WatchState` (`watch.json`), `CheckRecord` (`check.json`: when the last check ended, the pointer's digest, why it
failed — F17 D-F17-52); and `UpdateStatus`, the document of `GET /fire/v1/update`, with `RunningRelease`,
`UpdateFailure`, `UpdateProgress`, `UpdatePhase`, `InstallSummary`, `HelperSummary` and `UpdateOffer`.
`Config.updates` gains `check` (default true) and `health_timeout_seconds` (default 300). `Channel` is ordered
(stable, beta, edge) so it can key the floors. Each document has its schema under `schemas/` (`bundles`,
`release-pointer`, `install-manifest`, `service-registration`, `update-trust`, `update-available`,
`update-check`, `update-history-line`, `update-watch`, `update-status`). *Not here:* the layout's `update/` and `logs/serve.log`
folders are created by the code that first writes them (F17's updater and `serve --service`), as every folder
but the root's own is (D-F01-12).

- **A-F01-27** `release::tests::a_manifest_of_m4_reads_with_layout_one_and_writes_back_as_it_was`,
  `the_bundles_example_and_the_pointer_example_parse`,
  `the_signed_bytes_sort_keys_drop_space_and_leave_out_the_signatures`;
  `update::tests::the_install_manifest_example_round_trips_and_keeps_what_it_does_not_know`,
  `every_word_is_written_as_the_spec_names_it`, `the_floors_are_per_channel_and_zero_when_unknown`,
  `a_check_record_says_when_and_why`,
  `an_update_status_and_a_history_line_round_trip`;
  `config::tests::an_updates_section_of_m6_reads_with_the_new_defaults`; the schema drift test.

### M7: telemetry and stats sharing, the types first (`AR-F01-42`)

F18 §3.1 asks for its types before any code reads them. Every new member is optional or has a default, and every
document of M0 to M6 reads and is written back as it was.

**D-F01-51 — Telemetry and stats sharing, as types.** A new module `telemetry`: the local records — `Sample` with
`CpuReading`, `MemoryReading`, `DeviceReading`, `ServiceReading`, `StorageReading`; `Minute` with `ModelMinute`,
`StatusCounts` and `Buckets` (the bounds `TIME_BUCKETS_MS`, `SPEED_BUCKETS_TPS`); `TelemetryEvent` with
`TelemetryEventKind`; `UsageDocument` with `UsageDay` and `Quantiles`; `SeriesDocument` with `SeriesMetric` and
`SeriesSource` — and what may leave the machine: `ShareEnvelope` (`ever-fire/share@1`, at most 50 rows) with
`ShareKb`, `ShareRow` (the knowledge base's result row less `row_id`, `submitted`, `source`, `source_url` and
`licence`, closed), `ShareAnswer`, `ShareRefusal`, the codes `RowRefusal`, `EnvelopeRefusal`, `NotShared`,
`SendFailure`, and what stays: `SharePreview`, `Receipt`, `SharedState`, `SharingStatus` with `SharingOffer`,
`LastExchange` and `DecidedBy`. `Config.sharing` gains `shown_at`, `on_since`, `decided_by` and `endpoint` (read by
a build that is not a release build only); `Config.telemetry` (`TelemetrySettings`: `sample_seconds` 10,
`samples_hours` 24, `minutes_days` 30, `events_days` 30) is written only when it differs from its default.
`BenchRecord.kb` (`RecordKb`: channel, release, trust) states the release a record was made under (`AR-F06-41`).
`PriorBasis` reads `measured` first (`AR-F06-42`). The layout names `telemetry/samples`, `telemetry/minutes`,
`telemetry/events`, `telemetry/shared/receipts.jsonl` and `telemetry/shared/state.json`; each folder is made by
the code that first writes it (D-F01-12). Each document has its schema under `schemas/` (`telemetry-sample`,
`telemetry-minute`, `telemetry-event`, `telemetry-series`, `telemetry-usage`, `sharing-status`,
`share-envelope`, `share-row`, `share-answer`, `share-refusal`, `share-preview`, `share-receipt`, `share-state`).

- **A-F01-29** `telemetry::tests::a_sample_writes_only_the_figures_it_has`,
  `a_gap_line_has_a_null_seq_and_no_moment`,
  `a_share_row_is_closed_and_has_none_of_the_five_fields_the_ingest_fills`,
  `the_status_classes_are_written_as_the_spec_names_them`, `every_series_metric_is_named_as_the_query_names_it`;
  `config::tests::an_empty_document_gets_every_default`;
  `kb_schema_drift::the_shared_row_is_the_signed_row_less_the_five_fields_the_ingest_fills`; the schema drift
  test.

### M7: what may be asked of a thing a document describes

**D-F01-52 — `Act`, and `offers` on the three documents a person acts on.** The closed vocabulary `Act`
(`start`, `stop`, `restart`, `load`, `unload`, `remove`, `revoke`) names what a person may ask of something a
document describes, and `offers: Vec<Act>` on `ServiceStatus`, `InstanceResidency` and `KeyShown` lists what the
server would accept for it now, in that order (F12 `AR-F12-F14-12`; F14 D-F14-8). It is absent when empty, so every
document written before reads and is written back as it was. The types decide nothing: what is offered is the
server's to say, and every builder of these documents outside it leaves the list empty. `Config` gains
`endpoint` (`EndpointSettings`: `keyless_loopback`, off; `cors_origins`, none), the model endpoint's two settings of
F14's Connect page (F11 `AR-F11-F14-1`, `AR-F11-F14-2`), written only when one differs from its default.

- **A-F01-30** the round trips of the three documents with and without `offers`; the schemas, the OpenAPI document
  and the view's generated files regenerated.

### M8: every credential Fire holds, through every writer

**D-F01-53 — The redactor knows each of Fire's own credentials by its prefix.** Fire makes five kinds of
credential, each `fire_<kind>_` followed by 64 hexadecimal characters: the admin token `fire_adm_` (D-F01-21), the
launch and session tokens `fire_lch_` and `fire_ses_` (F12 D-F12-14, D-F12-15), a data-plane key `fire_key_` (F11
D-F11-8) and the controller token `fire_ctl_` (F19 D-F19-5). All five are in the redactor's table of key shapes,
beside the providers' shapes, and the table is public as `redact::FIRE_TOKEN_PREFIXES`. A credential that reaches
free text by a route nobody registered — a person's paste into a constraint, an engine's output, a brain's
answer — is then removed by its shape, as a provider's key is. Each crate that makes one of the five checks in a
test that its prefix is in the table, so a sixth kind cannot be added without it. *Reason:* `add_secret` is
called where a secret is read; a token that arrives another way is caught only by its shape.

- **A-F01-31** One test makes, at run time, a credential of each kind — the admin, launch, session and controller
  tokens, a data-plane key, a provider's key and a hub token — and writes a line holding all of them through
  every writer of `fire-state`: a document at each level and one with free-text fields, a record file, the
  ownership manifest, a run created and saved, a plan replaced and approved, a journal and an undo record, the
  attachment and its log. It then reads every file under the root and finds none of the credentials, nor any of
  their bodies without the prefix. The engine log's writer (F10 D-F10-22) has the same test over its lines.

### M8: system scope, the types first and the check at every open (`AR-F01-43`)

**D-F01-54 — A system root is checked at every open, not only at `init`** (F17 §9.9). Every command that resolves a root at system scope checks it before it reads or writes anything in it,
through the same `AccessGuard::check` that `init` uses (D-F01-33): on Linux and macOS the root folder is not a
link, grants the group and others nothing, and is owned by root or by the account that opens it — a root another
account owns is refused, since the system service, which is root, would otherwise trust that account's files; on
Windows the access list grants nobody but SYSTEM and the Administrators group (D-F01-40). A refusal is exit 6
`permission_denied`, reason `ACCESS_TOO_WIDE`, before the lock is taken. The opener's account is handed in by the
command line (`fire_helper`, which may call the system; this crate stays without unsafe code, D-F01-23). A root
the machine's stand-in stands for (F17 D-F17-73) is checked by the stand-in's guard. User roots are unchanged
(D-F01-36). *Reason:* the system service starts at boot as root and reads `config.json`, the attachment and the
runs from this folder; a check at `init` alone leaves a root changed afterwards unchecked. *Amended by F19
D-F19-63:* on Linux and macOS a system root of mode `0710` whose group is the engines' account's passes too, so
that an engine started as that account may pass through to its own folders; every entry of such a root gives
others nothing (F19 D-F19-62).

**D-F01-55 — The service kinds of system scope** (`AR-F01-43`, F17 D-F17-67). `ServiceKind` gains
`systemd_system`, `launchd_daemon` and `windows_service`; the schemas are generated again. A types-first change
with the code that first writes them.

- **A-F01-32** A system root whose folder grants its group anything, or is owned by another account, is refused
  with 6 and `ACCESS_TOO_WIDE` by a command that only reads it (`fire status --scope system`) and by one that
  writes it, before the lock is taken — through the Unix guard on a folder of the test's own, and through a fake
  guard on every host.

## 4. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| User root | `%USERPROFILE%\.ever\fire` | `$XDG_DATA_HOME/ever-fire` or `~/.local/share/ever-fire` | `~/Library/Application Support/Ever Fire` |
| System root | `%ProgramData%\Ever\Fire` | `/var/lib/ever-fire` | `/Library/Application Support/Ever Fire` |
| Atomic replace | rename that replaces the target; retried while another process holds it open | rename, then flush the folder | rename, then flush the folder |
| Flush to disk | file contents flushed before the rename; the rename is recorded by the file system's own journal; there is no folder flush | file and folder flushed | file and folder flushed |
| Lock | exclusive lock on `lock`; other processes cannot read a locked file, hence `lock.json` | advisory exclusive lock on `lock` | advisory exclusive lock on `lock` |
| Owner-only files | user scope: the file inherits the access list of the user profile (the user, the system, administrators); a root whose folder `fire state init` creates elsewhere is given that list (D-F01-36). An explicit owner-only access list, and its check on read, are not built yet | mode `0600`, checked on read; a root folder Fire creates is `0700` | mode `0600`, checked on read; a root folder Fire creates is `0700` |
| Host name for the redactor | the system's host name | the system's host name | the system's host name |
| Keychain | credential store (not built yet) | secret service (not built yet) | keychain (not built yet) |

Nothing differs between x86-64 and ARM64.

**Not on a platform, on purpose:** there is no folder flush on Windows (the system offers none for a rename
through the standard interfaces; see Q-F01-3). System scope on Windows under `%ProgramData%` is readable by every
local user by default, so system scope is **not supported on Windows until the owner-only access list is built**;
M0 refuses to create `admin.token` there. *M4:* D-F01-32 builds that list through
`fire-helper`, and D-F01-40 makes the root from a process that runs as an administrator.

## 5. Acceptance criteria

- **A-F01-1** Every id type round-trips through its string form and through JSON; a string with another kind's
  prefix, a short ULID or an invalid character is refused with an error naming the expected prefix.
- **A-F01-2** Every record in D-F01-4 round-trips through JSON; `fire.json` and `config.json` keep a field they
  do not know when rewritten; an unknown enumeration value is refused.
- **A-F01-3** The schema test fails when a file in `schemas/` differs from the generated schema, when one is
  missing, and when `schemas/` holds a schema file the code does not generate.
- **A-F01-4** State-root resolution returns the paths of D-F01-11 for all six operating-system and scope pairs
  (tested on any host with an injected environment), honours `XDG_DATA_HOME` only when absolute, and gives an
  override precedence over both.
- **A-F01-5** A path that is absolute, contains `..` or is empty is refused before any file is touched.
- **A-F01-6** Initialising an empty folder creates exactly the entries of D-F01-12; a second initialisation
  changes no file; a root with a newer layout version is refused for writing with a typed error.
- **A-F01-7** After an atomic write the target holds the new bytes and no temporary file remains; a simulated
  failure before the rename leaves the old content intact.
- **A-F01-8** While one holder has the lock, a second attempt in the same process and in another process fails
  at once with an error carrying the first holder's pid; after release the second attempt succeeds; a leftover
  `lock.json` without a held lock is reported as stale and does not block.
- **A-F01-9** A JSONL file whose last line is cut in the middle is repaired on open (the partial line is removed,
  the earlier records are intact, the dropped byte count is reported); an invalid line in the middle is an error
  naming its line number.
- **A-F01-10** Journal `seq` values are 1, 2, 3 … across close and reopen; a file with a gap is refused.
- **A-F01-11** Replacing a plan twice leaves `plan.json`, `plan.1.json` and `plan.2.json`, each with the right
  content.
- **A-F01-12** Undo replay calls the fake handler for records in reverse order, skips an irreversible record and
  reports it, stops at a failing record, and a second replay continues after the last undone record.
- **A-F01-13** The ownership manifest's current set drops an entry after its removal line.
- **A-F01-14** The redactor removes each shape of D-F01-20 from plain text and from nested JSON, leaves ordinary
  text and numbers untouched, and replaces the home folder (in both separator styles, ignoring case on Windows)
  and the host name only at the second level. A journal entry loses identity in its free text while an undo
  record keeps its real path, and a run record on a machine whose host name equals a run kind still reads back.
  No test writes a real secret.
- **A-F01-15** The admin token has the stated shape; on Linux and macOS its mode is `0600` and reading a file
  with wider permissions fails.
- **A-F01-16** The file secret store returns what was set, forgets what was deleted, survives a reopen, and its
  file is owner-only on Linux and macOS; a secret's debug output never shows the value.
- **A-F01-17** `cargo test --workspace` passes on Windows and on Linux; the crates build for all six targets
  (F17).
- **A-F01-18** A journal line written before M3 reads, states no `id` and no `phase`, and is the same line when
  written back; a built-in step's reference has no `variant` member.
- **A-F01-19** `remove_artifact` round-trips; a `service` inverse whose `service` is not an instance id, or whose
  operation is outside the list, is refused.
- **A-F01-20** A plan written by M2 — an empty variant, `minutes: [0, 0]`, `reboots: 0` — reads with all three
  absent, and written back states none of them; a `reboots` of nought beside a real duration stays nought.
- **A-F01-21** A kept record is journalled once as `undo`, `skipped`, `kept: true`; is listed in
  `UndoReport.kept`; does not make the replay incomplete; is handed to the handler again by a later replay and is
  journalled `ok` when that one removes it. A run whose only standing record is kept has no open effect; a run
  with an open record has one.
- **A-F01-22** The contract points of the recipe, the service definition, the adapter and the pin agree with the
  copy of the signed schema on every run, and with the knowledge base's checkout when `FIRE_KB_SCHEMA_DIR` names
  one; every recipe, service definition and adapter of a real compiled release reads through its closed type and
  comes back out as it went in.
- **A-F01-23** The sources of the modules `recipe`, `action`, `service`, `measure` and `endpoint` name no engine,
  model, service or option that a real release names, and no source of the workspace but `fire_recipe::resolve`
  names the constructor of an `Action` (`crates/fire-types/tests/discipline.rs`).

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F01-1** | Should identity (home folder, host name) be removed from **every** file, including settings and undo records? | No. Those files need real paths to work, and they never leave the machine. Identity is removed from run records, journals, logs and anything that can be shared; secrets are removed everywhere. |
| **Q-F01-2** | The design lists one file, `lock`. Is a second file acceptable? | Yes: `lock` is the lock, `lock.json` names the holder. A locked file cannot be read on Windows, so the holder's pid needs its own file. |
| **Q-F01-3** | How durable must a rename be on Windows? | Contents are flushed before the rename; the rename itself relies on the file system's journal. A write-through rename needs a direct system call, which these crates do not make (D-F01-23). Revisit if a power-loss test in M3 loses a rename. |
| **Q-F01-4** | Is the file secret store encrypted? | No. In headless mode there is no user secret to derive a key from; the protection is the owner-only permission, the same as for `admin.token`. |
| **Q-F01-5** | Does initialising the state root create `admin.token`, or does the server create it on first start? | Initialisation creates it, so the install is complete and checkable before any server runs. A controller that supplies its own token (F19) replaces the file. |
| **Q-F01-6** | Unknown enumeration values: tolerate or refuse? | Refuse. A silent fallback could turn an unknown safety class into a weaker one. |
| **Q-F01-7** | Which API-key shapes does the redactor know? | A fixed table of common prefixes and the generic shapes of D-F01-20, in code because it is a safety net, not install knowledge. The table can be extended at run time (the brain catalogue will add provider patterns in F07). |
| **Q-F01-8** | May other crates read files under the state root directly for speed (large model files, logs)? | They get the path from `fire-state` and may stream large files themselves; every JSON and JSONL record goes through `fire-state`. |
| **Q-F01-9** | Unsafe code is forbidden in these two crates. What about the rest of the workspace? | The workspace denies it by default; a crate that must call the operating system directly (probe, helper, keychains) allows it in one small, named module with a reason at every use. |
| **Q-F01-10** | The secrets pass runs over every string, including knowledge-base slugs. A slug shaped like an API key (for example one that starts with a known key prefix and is long) would be replaced. | Keep the pass on everything: a leaked key costs more than a refused slug. The knowledge base's validator must refuse an id that the redactor would change; this is handed to the knowledge-base tools as a requirement. |
| **Q-F01-11** | Which keychain backends are built in M0? | None. The trait, the file backend and the in-memory backend are built. The Windows backend links without a vendor kit but needs direct system calls, so it comes as a change of its own; the macOS and Linux backends wait for a way to link and test them. |

## 7. The knowledge base's requests (K11 to K14) — the shapes

The knowledge base's specs K11 to K14 ask 48 things of Fire; `specs/README.md` holds the triage of all of
them. This section is the part of it that is this spec's: the shapes `fire-types` gains for the first group
(A1, "an engine Fire starts itself serves a model that is a folder", and the recipe half of group B), and what
the knowledge base's schema must state before Fire may read them.

### 7.1 Decisions

**D-F01-56 — The schema states a shape before a type reads it, and one pull request on each side carries a
batch.** The recipe, the service definition, the adapter and the pin are closed mirrors of the knowledge
base's signed schema (F03 D-F03-24, F04 D-F04-5), compared on every run with the copy in
`crates/fire-types/tests/kb/schema-1/`. So a batch of shapes lands in this order, and in no other:

1. one schema-only pull request on the knowledge base: optional members, and the validator's checks of their
   shape. No recipe, definition or article uses them yet, so every Fire already built reads the release as it
   did;
2. one types-first pull request here: the eleven copied files replaced from that merged commit (copied, never
   edited; the folder's README names the commit), the types of §7.2, the generated schemas, and the contract
   points of `kb::schema::contract_points`. A member is read and carried; what it *does* is the owning
   spec's, in the pull requests that follow;
3. the knowledge base's content that uses a shape, once the Fire that carries it out is merged (a
   release compiled from the content's branch is planned by a Fire built from `develop` with no
   `RECIPE_INVALID`).

**D-F01-57 — Until a member's behaviour is built, selection passes over a variant that states it.** A type
that reads a member whose executor is not merged yet would otherwise carry out a recipe wrongly — an unpack
that ignores `over`, a service started without its prefix. Each member of §7.2 is therefore named in
`fire_recipe::select`'s list of what this build carries out (`Capabilities`), absent at first: a variant, or
the definition it registers, that states it is passed over with `STEP_KIND_NOT_BUILT` and a sentence naming
the member, exactly as a step kind that is not built is (F04 D-F04-97). The pull request that builds a member
takes it off the list. *Reason:* the types and the behaviour then need not land together, and an early
release that uses a member is refused, not misread.

**D-F01-58 — Fire's own records grow by optional members, written only when stated.** `ActionBody::Unpack`
gains `over` and `drop_top_folder`; `ActionBody::Run` gains `keep_as`; `ActionBody::PyEnv` gains `program`,
`interpreter` and `interpreter_bin`; `ParamValue` gains `ModelFolder`; `ResolvedValue` gains
`{ "prefix": "…", "then": <a resolved value> }` and `{ "stored_folder": "<pin id>" }`; `ServiceRef` gains
`{state_dir}`; `RecordedContainer` gains `shm_mib`; `UnpackManifest` gains `over_sha256` and
`drop_top_folder`; `CatalogArtifact` gains `folder`; and, for the folder of a build (F04 D-F04-175),
`ActionBody` gains `StoreModelFolder`, the built-ins `store/model_folder` and the inverses
`remove_model_folder { artifact, folder }`. Each is absent where it is not stated, so every action,
manifest and record written before keeps its canonical bytes and its digest
(`fire-recipe`'s `tests/fixtures_unchanged.rs` holds every recorded resolution of M3 to M8 unchanged). Each of
these lands in the pull request that builds its member's behaviour, not in the types-first one: a record gains
a member when something writes it.

### 7.2 What the knowledge base's schema gains — the first batch

Each row is a member Fire will read, the file of `schema/1` that must state it, and the request it answers.
All are optional; a release that states none is read as today.

| Id | File, member | Shape | Answers |
|---|---|---|---|
| `KR-FREQ-1` | `recipe.schema.json`, `step_unpack.over` | a list of one to four `artifact_ref`, unique, none of them `artifact` or a member of `also` | R-K11-1 |
| `KR-FREQ-2` | `recipe.schema.json`, `step_unpack.drop_top_folder` | the constant `true` | R-K11-8 |
| `KR-FREQ-3` | `recipe.schema.json`, `$defs/prefixed`; an item of `argv`; a value of `env` | `{ "prefix": <literal>, "ref": <param_ref> }`, both required, closed. `prefix`: 1 to 64 characters of `[A-Za-z0-9._:=/@,+-]`. A conditional element's `then` stays a `value` | R-K12-3 |
| `KR-FREQ-4` | `recipe.schema.json`, `param.ref` | the word `model_folder` | R-K12-7, R-K11-3 |
| `KR-FREQ-5` | `recipe.schema.json`, `step_py_env.interpreter`, `step_py_env.interpreter_bin` | an `artifact_ref`; a path relative to the environment's folder (`$defs/folder_path`: components of `[A-Za-z0-9 ._-]`, each starting with a letter, a digit or an underscore, joined by `/`; at most 256 characters; no reference). Each requires the other | R-K12-6 |
| `KR-FREQ-6` | the runtime article's schema, `py_env.program`; `{interpreter}` among the placeholders of `py_env.args` | a path relative to the tool's unpacked folder, as `interpreter_bin` is written | R-K12-5, R-K12-6 |
| `KR-FREQ-7` | `recipe.schema.json`, `step_run.keep_as` | a `fire_path` | R-K11-3 |
| `KR-FREQ-8` | the model entry's schema, `artifacts[].folder` | a list of 1 to 512 `{ "path": <relative path>, "artifact": <pin id> }`, closed; `path` as `interpreter_bin` is written, at most eight components, unique without regard to letter case; exactly one entry's `artifact` is the build's own `artifact`; never with `parts` | R-K12-7, R-K12-13 |
| `KR-FREQ-9` | `service.schema.json`, `$defs/service_ref` | the member `{state_dir}` | R-K12-18 |
| `KR-FREQ-10` | `service.schema.json`, `exec.container.shm_mib` | a whole number, 1 to 1,048,576 | R-K12-10 |
| `KR-FREQ-11` | `machine-profile.schema.json`, the fact `os.container.gpu_vendors` | a list of the words of the fact table's card vendors, unique; or `null` | R-K12-9 |
| `KR-FREQ-12` | `recipe.schema.json`, `variant.guards` | a list of one to eight article ids of type `fix`, unique | R-K11-11 |
| `KR-FREQ-13` | `article-engine.schema.json`, `pinned_off` | a list of one to sixteen closed objects: exactly one of `arg` (a literal an argument array would hold) and `env` (an environment name); `value`, optional, the one literal the switch may be given; `why`, required, a short text | R-K11-15 |
| `KR-FREQ-14` | the model entry's schema, `artifacts[].issues` | a list of one to eight `{ "engine": <engine id>, "fix": <fix id> }`, closed, `engine` one of the build's `engines` | R-K11-11 |

What the knowledge base's validator checks beside the shapes is its own to decide; what Fire checks again,
because a release is data and not a promise, is in the owning decisions (F04 §23, F05 §11, F10 §12).

*Not in this batch,* and asked with group A2 and group D: the fact root `found` and its facts; the pin
format `7z`; the model format `own`; `jobs.result_at` on an adapter; a row's `conditions.knobs`; the facts of
F02 D-F02-75 to D-F02-77; a `cards` row's `amd_gfx`; an engine's `tensor_types` and `fit`.

### 7.3 Acceptance

- **A-F01-33** (D-F01-56 … D-F01-58) The contract test compares every new member with the copied schema and
  with the type's generated schema, in both directions; a recipe, a definition and a model entry that state
  each member read and write back byte for byte; one that states an unknown member beside them is refused;
  every action, manifest and record written before reads and serialises to its old bytes; and `select` passes
  over a variant stating each member with `STEP_KIND_NOT_BUILT` naming it.

## 8. The candidates tier — the shapes

The types of group C (the triage in `specs/README.md`); what each shape does is the owning spec's: F03 §12.4, F05 §11.3, F06 §18.3,
F09 D-F09-142.

### 8.1 Decisions

**D-F01-59 — The tier's shapes are the knowledge base's, read as it states them.** Two files join the copied
schema, from the commit the folder's README names: `candidate.schema.json` and `manifest.schema.json`.

- `kb::manifest`: `BundleManifest` keeps a top-level `candidates` as written, and `candidates()` reads it as
  `CandidatesBlock` with its `CandidatesArchive`s (F03 D-F03-56). The block and an archive are compared with
  the schema as closed objects.
- `kb::candidate` (new): `CandidateLine`, `CandidateLicence`, `CandidateBuild`, `Gated`, `CandidateArch` — a
  line of `candidates/hub/<xx>.jsonl`, closed as the schema is closed: a line with a member this Fire does
  not know is not read, because a member added to a build (the parts of a split file, when they come) is
  not one a reader may pass over. Its words are the shared lists: the licence class, the restriction, the
  slot, the format.
- `candidate` (new; Fire's own): `Untested` and `UntestedLicence`, what a document shows of a tier candidate
  (F12 D-F12-144), and `TakenCandidates`, the record `kb/candidates/taken.json`.
- `estimate`: the note codes `NOT_YET_TESTED`, `CONTEXT_CACHE_NOT_COUNTED`, `SIZE_CLASS_ASSUMED`.

**D-F01-60 — `untested_model` is a consent flag once the knowledge base's schema says so.** `ConsentFlag`
mirrors `common.schema.json`'s `consent_flag`. The word is asked of the knowledge base first, then read
here, then raised (F05 D-F05-41).

**D-F01-62 — On Windows a machine folder is the administrators' from the first folder down.** *Amends D-F01-32,
D-F01-40 and D-F01-54.* Every account may make a folder in `%ProgramData%`, and the owner of a folder may always
change its access list. So the helper's folder and a system root are made, and a system root is opened, only where
each folder Fire has there (`Ever`, `Ever\Fire`, `Ever\Fire\helper`) is no link and is owned by SYSTEM, the
Administrators group or the built-in administrator. They are looked at from the top, each opened once, without
following a link. For a system root elsewhere it is the root itself.

- Here and in D-F01-11, `%ProgramData%` means the machine's data folder. Read `ProgramData` from the machine's
  `ProfileList` in the registry. Resolve its usual `%SystemDrive%` prefix from the drive of the machine's registered
  `SystemRoot`. Neither value comes from process variables. Use the same answer for the default system root, the
  helper's ledger and the check of the folders above them. If it cannot be determined, refuse to use those folders.
  An explicit state directory still chooses the state root and never moves the ledger.
- A missing folder is made. An empty one another account owns is made anew. Never replace a reparse point or an
  unreadable folder. Any other is refused: the helper says which
  folder and why and does nothing, and a system root is `ACCESS_TOO_WIDE`.
- Count object-specific and conditional grants on a system root, including those for its children alone. Check
  the result after changing permissions. An unrecognized entry fails the check.
- Before running an elevated request, read back the helper folder's access list after setting it. An explicit
  grant to another account can survive when Windows replaces the grants for the named accounts. Only the
  administrators may write. Others may read and execute. Include grants for children alone. Stop before
  resetting any child if the folder fails. Check the resulting access on each immediate item too, before
  trusting the ledger or the release floor. An unreadable list, a link or an unknown grant fails the check.
- Once a folder has its access list, what already lies in it is looked at: an entry another account owns, or a link, is
  refused the same way and is not taken over. A root whose list was right already is not looked through.
- Nothing is removed but an empty folder, and the refusal names what to look at. `docs/approvals-and-restarts.md` says
  what a person does then.

The descriptor is read as text (`fire-helper`, `descriptor.rs`), so every system's tests read it. Linux and macOS are
unchanged: only root writes in the folders above theirs (D-F01-32, D-F01-54).

### 8.2 What is asked of the knowledge base

| Id | What | Why |
|---|---|---|
| `KR-FCAND-1` | `engine.llama-cpp/serve`: a default for `gpu_layers`, which the service uses only in a split; or `arch.layers` on a candidate's line | a candidate without `like` states no layers, so a plan of it cannot state `plan.layers_on_device`, and the recipe is refused with `PARAM_UNRESOLVED` (F06 D-F06-101). **Answered:** neither (the knowledge base's K-52); it asks Fire instead (`R-K13-9`) not to count a parameter as used where the argument that names it is not taken, which is `AR-F04-FCAND-1` |
| `KR-FCAND-2` | `consent_flag` gains `untested_model` (schema only) | F05 D-F05-41. **Merged** (the knowledge base's K-53) |
| `KR-FCAND-3` | a result row may name a model's file by `model.hub: { repo, revision, file, sha256 }` instead of a curated id | F18 D-F18-54; without it a run of a candidate cannot be shared, and so cannot be the evidence `R-K13-7` wants |

### 8.3 Acceptance

- **A-F01-34** The contract test compares the block, an archive, a line, its licence block, a build and
  `arch` with the copied schema as closed objects, in both directions, and every enumeration of them; a
  line of each licence class reads and writes back byte for byte; a line with an unknown member, a build
  with one, and a class this Fire has no word for are each refused as that line; a manifest with the block
  reads and writes back byte for byte, and one whose block is of another schema reads as a manifest and
  refuses as a tier.

## 9. Candidates that are folders — the line's new members

The knowledge base's spec K17 (rule A decided, about 28,000 folder lines) makes folders candidates of the tier:
safetensors and MLX repositories, for text and for embeddings. It asks five things of Fire (`R-K17-1` …
`R-K17-5`).

**D-F01-61 — A build may be a folder, of two more formats, for one more slot** (`R-K17-1`, `R-K17-2`). Once
the knowledge base's candidate schema states them (K17's order, its step 2), the copy here gains them and
the types read them: a build's `folder`, every file of it as `{ path, bytes, sha256 }` in the paths' byte
order, its first weights file being the build's own `file` and listed in it once (the rule of a curated
folder build, F05 D-F05-34); the formats `safetensors` and `mlx`; the slot `embeddings` on a line. The line
stays closed: a member or a word this Fire does not know costs that line, which is passed over and counted
(F03 D-F03-58), never the tier. A line whose build is one file is read as it is today.

- **A-F01-36** (D-F01-62) Test a relocated data folder, the system drive prefix, and an unavailable or relative
  machine path. In a Windows child process, change the folder and drive variables and check that the default system
  root and the ledger keep their paths. The owner is read from the text of a descriptor, by short name and by identifier. On Windows:
  its own folder passes, a link to it does not, and neither does a folder that holds a link; the folders looked at are
  Fire's three in the machine's data folder, from the top, and elsewhere the one named (`fire-helper`, its tests). With
  a second account: waits for a Windows test machine.
- **A-F01-37** (D-F01-62) The helper accepts the ordinary administrator and read-only grants on its folder
  and files. Adding an explicit write grant for a different account fails, including a grant only for children,
  an object-specific grant and a conditional grant. Use descriptor text alone on every system. No test needs
  to change a machine folder's permissions.
- **A-F01-35** The contract test compares `folder` and its file, the two formats and the slot with the copied
  schema; a folder line of each format reads and writes back byte for byte; a line with a format of a newer
  schema is passed over and counted, and the lines beside it read.

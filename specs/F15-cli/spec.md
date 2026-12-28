# F15 — CLI

**Status:** M0 is specified in full (§3–§6). §7 outlines the later milestones, and §8 to §16 specify their
commands.

**Owns:** `crates/fire-cli` (the `fire` binary, also built as `ever-fire`).
**Depends on:** F01 in M0; F12 from M2 (the CLI then calls the local API).

## 1. Why

The CLI is the surface a terminal user, a script and a controller all drive. It must be predictable for a
machine before it is pleasant for a person: every read has a JSON form, every failure has a number, and a command
never does more than its name says. In M0 it is also the only way to see that the foundations work: it shows the
build, creates the state root, and demonstrates the lock.

## 2. Scope

**In.** The `fire` binary, its global flags, the command tree, output rules, exit codes.
**Out.** Logic. From M2 a command calls the local API when a server runs, or the same crates in one-shot mode
when none does; it never re-implements them.

## 3. Decisions (M0)

**D-F15-1 — One program, `fire`.** Sub-commands, not separate programs. `fire` with no command prints help and
exits with code 2. The crate also builds the same program as `ever-fire`, the name `ever fire` starts: the same
commands, output and exit codes, and its help shows the name it was started by. The packages and installers place
`fire` only (spec F17).

**D-F15-2 — Global flags.** They may appear before or after the command.

| Flag | Environment | Meaning |
|---|---|---|
| `--state-dir <dir>` | `FIRE_STATE_DIR` | use this state root instead of the default for the scope (D-F01-11) |
| `--scope user\|system` | `FIRE_SCOPE` | install scope; default: the scope recorded in the state root, otherwise `user` |
| `--json` | — | print exactly one JSON document on standard output, for success and for failure |

**D-F15-3 — Output.** Without `--json`, results are short text for a person on standard output and errors are
one line on standard error starting with `fire:`. With `--json`, standard output carries exactly one JSON
document followed by a newline; on failure that document is `{"error": {"code", "exit_code", "message", …}}`.
JSON field names are `snake_case`. Fields are only ever added. Colours and progress bars are never written when
standard output is not a terminal; M0 writes none at all.

**D-F15-4 — Exit codes are typed.** A script can branch on the number without reading text.

| Code | Name (`error.code`) | Meaning |
|---|---|---|
| 0 | — | success |
| 1 | `failed` | an unexpected failure (a bug, or an input/output error with no better class) |
| 2 | `usage` | the command line, or an environment variable it reads, is wrong |
| 3 | `state_not_initialised` | the command needs a state root and there is none at the resolved path |
| 4 | `state_locked` | another process holds the single-writer lock; `holder_pid` is in the JSON |
| 5 | `state_unsupported` | the state root was written by a newer Fire (layout or schema), or a file in it is corrupt |
| 6 | `permission_denied` | the state root cannot be read or written with the caller's rights |
| 7 | `unsupported_platform` | the command is not available on this operating system or scope yet |
| 10 | `plan_incomplete` | a plan was made and leaves a slot undecided: nothing met what was asked for on this machine; the output says why and what would (spec F09, D-F09-33) |
| 11 | `pick_refused` | a model picked with `--model` did not pass the checks; the plan printed is the one from before the pick and is not a plan for that model (spec F09, D-F09-39) |
| 13 | `cancelled` | the run was stopped by the user (final in M3: D-F15-13) |
| 14 | `step_failed` | an action failed while a run was carried out (D-F15-13) |
| 15 | `undo_incomplete` | an undo was refused or stopped (D-F15-13) |
| 16 | `approval_needed` | the run stopped before its first effect (D-F15-13; first proposed as 11, which shipped as `pick_refused`) |
| 12 | `reboot_needed` | the run waits for the machine to restart, or for a new sign-in; it goes on after it (M4, D-F15-27; spec F04, D-F04-84) |
| 17 | `elevation_needed` | an action needs an administrator and the system's prompt was declined or could not be shown; nothing of that action happened and the run can be carried on (M4, D-F15-27; spec F04, D-F04-79) |
| 18 | `update_rolled_back` | an update of Fire was applied, failed its health check, and the release before it is serving again (M7, spec F17 D-F17-48; claimed by the spec, not built) |
| 19 | reserved | later run outcomes |
| 20 | `kb_not_synced` | no knowledge base has been synced yet (F03) |
| 21 | `kb_integrity` | a knowledge-base release was refused; `error.reason` says which check failed (F03) |
| 22 | `kb_unavailable` | the knowledge base could not be fetched, or this build trusts no key for its channel; `error.reason` says which (F03) |
| 23–24 | §8 | `artifact_integrity`, `download_unavailable` (M3, spec F04 D-F04-40) |
| 25 | `release_integrity` | a release of Fire itself was refused; `error.reason` says which check failed (M7, spec F17 D-F17-48; claimed by the spec, not built) |
| 26 | `release_unavailable` | no release of Fire could be had; `error.reason` says why (M7, spec F17 D-F17-48; claimed by the spec, not built) |
| 27 | `sharing_unavailable` | the stats ingest could not be reached or refused for now, or no ingest is open for this build; `error.reason` says which (`OFFLINE`, `TIMEOUT`, `HTTP_STATUS`, `CONNECTION_NOT_SECURED`, `INGEST_RATE_LIMITED`, `INGEST_UNAVAILABLE`, `INGEST_NOT_OPEN`) and the rows stay queued (M7, spec F18 D-F18-22, D-F18-24; built: `fire share send`) |
| 28–29 | reserved | integrity and fetching |
| 30 | `brain_unavailable` | the brain could not be reached, or none is configured (F07) |
| 31 | `brain_invalid_output` | the brain's answer failed Fire's validation; nothing changed (F07) |
| 32 | `brain_rate_limited` | the brain's budget is spent for now (F07, F08) |
| 33 | `brain_auth` | the brain refused the credentials, or there are none (F07, F08) |
| 34 | `brain_timeout` | the brain did not answer within the deadline (F07) |
| 35 | reserved | this machine does not meet the brain's minimum; needs the probe (F02, F09) |
| 36 | reserved | was a second `kb_unavailable`; the knowledge-base client defines that condition as 22, and one name means one code, so the number is retired and not reused |
| 37 | `auth_failed` | signing in did not work, for a reason that is not about credentials (F08) |
| 40 | `server_unreachable` | a command needed the server of this state root and none answered as one; `error.reason` is `SERVER_NOT_ANSWERING` or `NOT_THIS_ROOTS_SERVER` (M5, D-F15-44) |
| 41–45 | reserved | the classes the local server refuses a request with (spec F12, D-F12-19); each gets its member when a command is that client |
| 46 | `listen_failed` | `fire serve` could not listen; `error.reason` says why (spec F12, D-F12-19) |
| 47 | `conflict` | the local API refused a request that cannot be carried out with things as they are now: another operation is carried, a key was used for another request, a run is not in a state that takes it; `error.reason` says which, and `holder` names what holds the machine (M5, spec F12 D-F12-70, D-F12-78) |
| 48 | `service_failed` | Fire's per-user service could not be registered, started or stopped; `error.reason` says why (M7, spec F17 D-F17-48; claimed by the spec, not built) |
| 49 | reserved | server and API |

Reserved codes get their names in the milestone that first returns them; a number is never reused. The codes M3
proposes — inside 11–19 and 23–29, and in 50–59 for the engine and the endpoint — are listed once, in spec F04
(D-F04-40), and get their rows here with the milestone that first returns them.

**D-F15-5 — `fire --version`** (also `-V`) prints one line:
`fire <version> (<commit>, <target>, <profile>)` — for example
`fire 0.3.0 (a1fcc0e2b3c4, x86_64-unknown-linux-gnu, release)`. `fire version` prints the same, and
`fire version --json` prints `{"name", "version", "commit", "target", "profile", "channel",
"schema_version", "layout_version"}`. The commit is taken at build time from `FIRE_GIT_COMMIT` if set, otherwise from the
repository, otherwise it is `unknown`; a build from a source archive without a repository must succeed. The
channel is `edge` unless the build sets `FIRE_CHANNEL`. `fire --version` always prints the plain line, also
with `--json`.

**D-F15-6 — `fire state`** (same as `fire state show`) reads and never writes. It reports:

| Field | Meaning |
|---|---|
| `root` | the resolved state root |
| `root_source` | `flag`, `env` or `default` |
| `scope` | `user` or `system` |
| `exists` | the folder exists |
| `initialised` | `fire.json` is present and readable |
| `layout_version` | from `fire.json`; absent when not initialised |
| `supported_layout_version` | what this binary writes |
| `install` | the install record, when initialised |
| `lock` | `{ "state": "free" \| "held" \| "stale", "holder": { "pid", "purpose", "version", "since" } }` |

It succeeds (code 0) for a root that does not exist: "not there yet" is an answer, not a failure.

**D-F15-7 — `fire state init`** creates the state root (D-F01-12) under the single-writer lock and prints the
report of D-F15-6 plus `created: true|false`. It is safe to repeat. It fails with code 4 if another process holds
the lock, 5 if the root is newer than the binary, 6 if the folder cannot be created — and, at system scope on
Windows, 6 from a process that is no administrator (D-F15-42; it was 7 until M4, F01 §4).

**D-F15-8 — `fire state hold [--seconds <n>]`** is a diagnostic command: it takes the single-writer lock with the
purpose `hold`, prints one line (or one JSON document) saying so, keeps the lock for `n` seconds (default 30,
maximum 3600) and releases it. It exists so the lock can be seen from two terminals before `fire serve` exists.
It needs an initialised root (code 3 otherwise) and is refused with code 4 while another holder has the lock. Its
help text says it is a diagnostic. When `fire serve` arrives (M2) the command stays for troubleshooting.

**D-F15-9 — `fire probe` is a stub in M0.** It prints `{"stub": true, "os": "<os>", "arch": "<arch>"}` with
`--json`, and one line saying it is a stub otherwise. Nothing else: no hardware fact is read. `os` is `windows`,
`linux` or `macos`; `arch` is `x86_64` or `aarch64`. Spec F02 replaces it and removes `stub`.

**D-F15-10 — Reads never take the lock and never create anything.** `fire --version`, `fire version`,
`fire state`, `fire probe` leave the disk untouched.

**D-F15-11 — The JSON shapes of M0 are defined by this spec** and live in `fire-cli`. When F12 defines `/status`
(M2), the shared parts move into `fire-types` and the CLI prints the API's own types.

## 4. Per operating system

The commands behave the same on Windows, Linux and macOS, on x86-64 and ARM64. Differences come only from F01:
the default state root, and system scope on Windows (from M4 an administrator's,
D-F15-42). The Windows binary is `fire.exe`, a
console program; it needs no installed runtime. `--state-dir` accepts either slash style on Windows.

## 5. Acceptance criteria (M0)

- **A-F15-1** `fire --version` prints one line with version, commit, target triple and profile, and exits 0. The
  binary builds from a copy of the source that has no repository data, and then reports `unknown`.
- **A-F15-2** `fire version --json` is one valid JSON document with the fields of D-F15-5.
- **A-F15-3** `fire state --json --state-dir <empty temp folder>/x` reports `exists: false`,
  `initialised: false`, `lock.state: "free"`, exits 0 and creates nothing.
- **A-F15-4** `fire state init --state-dir <temp>` creates the entries of D-F01-12 and exits 0; a second run
  exits 0 with `created: false` and changes no file.
- **A-F15-5** With `fire state hold` running in one process, a second `fire state hold` exits 4, and with
  `--json` its document has `error.code = "state_locked"` and `error.holder_pid` equal to the first process's
  pid; `fire state --json` shows `lock.state = "held"` with the same pid; after the first process ends, a new
  `fire state hold` succeeds.
- **A-F15-6** `fire state hold` on a root that is not initialised exits 3.
- **A-F15-7** `fire probe --json` prints exactly `stub`, `os` and `arch`.
- **A-F15-8** An unknown command or flag exits 2.
- **A-F15-9** Every command with `--json` prints one line that parses as JSON, for success and for failure.
- **A-F15-10** The integration tests run the built binary and use only temporary state roots.

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F15-1** | With `--json`, does an error go to standard output or standard error? | Standard output, as the one JSON document; a controller reads one stream and the exit code. |
| **Q-F15-2** | Is `fire state hold` acceptable in a released binary? | Yes, as a labelled diagnostic. It changes nothing but the lock. |
| **Q-F15-3** | Should `fire state` fail when the root does not exist? | No. It exits 0 and says `exists: false`; commands that need the root return code 3. |
| **Q-F15-4** | Short commit length in `--version`. | Twelve characters. |
| **Q-F15-5** | Does the CLI read a configuration file of its own? | No. Flags and environment only; settings live in `config.json` in the state root. |
| **Q-F15-6** | What does a holder that is killed leave behind? | Its `lock.json`. The system has released the lock, so `fire state` reports the lock as `stale` (free, with the old holder's record) and the next holder replaces the record. |

## 7. Later milestones (outline)

Each row is extended into decisions and acceptance criteria in the section that specifies it.

| Milestone | Commands | Notes |
|---|---|---|
| M1 | `fire probe` (real, `--fast`), `fire kb sync\|status`, `fire brain list\|test\|set`, `fire auth login\|logout\|status` (with `signin` and `signout` as aliases) | F02, F03, F07, F08; codes 30–37 are named above; `--kb-source <dir>` for development |
| M2 | `fire serve`, `fire status`, `fire plan --intent …`, `fire runs list\|show`, `fire models`, `fire engines`, `fire open` | the CLI becomes a client of the local API; one-shot mode when no server runs; `--events ndjson` for progress; codes 40–49 |
| M3 | `fire setup`, `fire undo`, `fire bench`, `fire keys`, `--headless`, `--yes`, `--idempotency-key`, `--policy`, `--intent`, `--slots`, `--brain` | interactive prompts for intent, consent and approval in a terminal; codes 10–19 |
| M4 | `--reboot self\|delegate`, system scope, `--accept-licences` | exercised by the fake controller (F19) |
| M7 | `fire install`, `fire update`, `fire uninstall`, `fire service` | F17 |
| M8 | `fire attach`, `fire attachment`, `fire detach`, `--headless`, `--idempotency-key`, `--reboot delegate`, `--controller-token-out`, `--controller-token-file`, `fire brain set byok --key-file`, `fire install --attach-request` | F19; written in §9 (the label and the token file are `--label` and `--controller-token-out`, F19 D-F19-5, D-F19-10) |

## 8. M3 — plan, setup, undo, keys and status

This section answers `AR-F15-1` … `AR-F15-4` (from F04, F10, F11 and the executor). D-F15-12 and the exit
codes' final rows come with it; `fire setup`, `fire undo` and `fire keys` come with the parts that carry a
run out and serve an endpoint.

**D-F15-12 — `fire plan` prints the action list.** After the slots and the downloads, one line per action
of `review.actions`: its number, its kind, what it is about (the artifact, the folder, the program, the
service), its class, the consent flags it needs, and how it is undone; then the digest of the list as
`plan.json` records it. A plan that lists no action says why in one sentence — a slot is undecided, the
engine has no recipe, or the plan was made by an earlier build — and prints no digest. With `--json` the
output is the review document, which carries `actions`, and nothing is added beside it.

**D-F15-13 — The exit codes of M3 are final, and a code's exit depends on when it happens.** The rows that
D-F15-4 listed as proposed are these, with the numbers of F04's D-F04-40; a number is never reused.

| Code | Name (`error.code`) | Meaning |
|---|---|---|
| 13 | `cancelled` | the run was stopped by the user; what it had finished is still there |
| 14 | `step_failed` | an action failed while the run was being carried out; `reason` is the `ActionCode` |
| 15 | `undo_incomplete` | an undo was refused or stopped; `reason` says why |
| 16 | `approval_needed` | the run stopped before its first effect: the plan is not approved, a consent it needs was not given, or the list is not the one that was approved; `reason` is the `ActionCode` |
| 23 | `artifact_integrity` | what arrived or what is on disk is not what the release pins |
| 24 | `download_unavailable` | an artifact could not be fetched; the run can be resumed |
| 50 | `engine_start_failed` | the engine's process did not become ready |
| 51 | `engine_unavailable` | no engine is serving what was asked for |
| 52 | `engine_degraded` | the engine was stopped after restarting too often |

*The rule, by phase.* F04 §3.3 gives every `ActionCode` one exit code, and for the codes of a recipe that
cannot be offered that code is 10. That is the exit of a command that **makes a plan**. A plan is not
incomplete once it is being carried out, so:

- **While a plan is made** (`fire plan`, and `fire setup` up to `REVIEW`): the code's own exit — 10 for a
  recipe that is not offered whole.
- **Before the first effect of a run** (`fire setup` between `REVIEW` and the first `step` line of this
  call): 16 `approval_needed` for `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` and `ACTIONS_CHANGED`; any other
  refusal keeps the code's own exit — 23 for a folder that is no longer what was unpacked, 10 for a list
  this build cannot finish.
- **While it is carried out** (from the first `step` line on): 14 `step_failed`, with the `ActionCode` as
  `reason`, for every code — except those whose own exit says more: integrity 23, download 24, cancelled 13,
  the engine's 50, an undo's 15.

The rule is one function beside `ActionCode::exit_code`, `ActionCode::exit_code_executing`, and the command
that carries a run calls it and nothing else.

**D-F15-14 — `fire setup`** (`AR-F15-1`, `AR-F15-4`). It makes a plan as `fire plan` does, or takes up an
interrupted run (F09, D-F09-52), asks for approval, and carries the run to `DONE`.

| Flag | Meaning |
|---|---|
| `--intent <intent>` | the intent the plan serves; asked for in a terminal when absent |
| `--model <model>` | a pick, checked as `fire plan --model` checks it |
| `--model <model>`, `--brain <kind>`, `--fast` | as `fire plan` takes them (D-F15-19) |
| `--profile <file>` | plan for a recorded profile and stop at `REVIEW`: a profile of another machine is never carried out. The one exception is a release trusted for development, where the profile is the test's machine and the plan is carried out (D-F15-19) |
| `--yes` | approve the plan without asking |
| `--consent <flag>` | give one consent flag; repeatable. A flag the plan does not need is refused as usage |
| `--new` | start a new run although an interrupted one exists |
| `--events ndjson` | write the run's events to standard output, one JSON document per line |
| `--artifact-source <dir>` | take every artifact from a folder; accepted only when the synced release is of development trust, and refused otherwise before anything is planned |

It prints the plan as `fire plan` does, then each action as it starts and ends, then — when the run tuned —
the tuning rows as a table, and the outcome in one line. It holds the single-writer lock for its whole life;
while a server holds it, it is refused with 4 `state_locked` and the sentence that the server has to be
stopped first (F04, D-F04-41).

**D-F15-15 — `fire undo [<run>] [--models] [--all]`.** With no run: the newest run that has open effects.
`--all`: every such run, newest first. `--models` also removes the model files a default undo keeps, and is
the only way they are removed (F04, D-F04-26). It prints what was undone, what was kept with the files that
hold it, and what could not be undone. It exits 15 when the order refuses it or a record could not be
applied.

**D-F15-16 — `fire keys create|list|revoke`, and the lock** (`AR-F15-3`). `list` reads and takes no lock.
`create` and `revoke` write the key store and take the single-writer lock like every writer. **While `fire
serve` holds the lock they do not wait and do not go round it**: they exit 4 `state_locked` with the
holder's process id and say that keys are made before the server starts or after it stops. That stays so
until the control plane has routes for keys, when the same commands become clients of the running server.
A command that needs an engine and finds none exits 51.

**D-F15-17 — `fire status` shows the service instances** (`AR-F15-2`). In one-shot mode, for every
registered instance: its slot, its definition, its state and, when it is running, its address; and whether
a run is waiting to be resumed. A degraded instance makes the command exit 52, an instance that failed to
start 50; the document is printed either way.

**D-F15-18 — A `--json` document is one a server could serve byte for byte.** `fire plan --json` prints the
review document exactly as `review.json` holds it and as `GET` of that run's review returns it; `fire
status --json` and `fire undo --json` print the documents their routes will. A command adds no field of its
own around a stored document; an error is the one `{"error": …}` document of D-F15-3, with `reason` beside
`code` when a run names one.

**D-F15-19 — `fire setup` in detail.**

- *What it prints.* As text: the plan as `fire plan` prints it, without that command's closing sentence;
  then one line for every state the run enters and one line per action, begun when the action starts and
  ended when it ends; then the outcome in one line. With `--events ndjson` standard output holds the run's
  events and no text. With `--json` it prints one document when it ends — the run's record, as `run.json`
  holds it — after the events when both are asked for. A failure is the one line, or the one `{"error": …}`
  document, of D-F15-3, with the `ActionCode` as `reason`.
- *`--brain` and `--fast`* are taken as `fire plan` takes them: the plan is made by the same function.
- *`--profile`.* A profile of another machine is planned for and never carried out: the command prints the
  plan, says that nothing was carried out, and exits as `fire plan` does. **For a release trusted as
  development the plan is carried out**: that trust exists for a release a contributor built and signed,
  and the path test of F04 §7 needs the same machine on whatever machine runs it. A release trusted against
  the keys compiled into Fire never is.
- *The intent is not asked for in a terminal yet.* With no `--intent` and no interrupted setup to carry on,
  the command is a usage error that says so. The approval **is** asked for in a terminal.
- *The consents are not stored.* `Plan.approval` holds who and when; a setup that is carried on needs its
  consents given again, and without them exits 16.
- *An incomplete plan* is shown as `fire plan` shows it, exits 10 or 11, and nothing is asked.
- *A cancel.* An interrupt is a cancel (D-F15-24).

**D-F15-20 — `fire undo` in detail.** `<run>` is a run id, with or without `runs/` before
it; one that is no run of the root is a usage error. With no run and nothing to undo the command exits 0 and
says so; with `--models`, a run with a kept record counts as having something to undo. The document of
`--json` is `{"runs": [{"run_id", "undone", "already_undone", "kept": [{"undo_ref", "artifact", "files"}],
"irreversible", "unregistered", "failed": {"undo_ref", "reason"}}]}`, newest run first. It is defined in
`fire-cli` until the local API has a route for an undo, when it moves beside the other shared documents
(D-F15-11, D-F15-18). A record that could not be applied exits 15 with the document printed; an order that
refuses the undo exits 15 with the error document and `reason: UNDO_OUT_OF_ORDER`.

**D-F15-21 — Rows 51 and 52.** The rows 51 and 52 are in `exit.rs`, in `docs/cli.md` and in the help text
with their names. They, and the 50 of D-F15-17, are returned by a command that asks a running server (D-F15-25,
D-F15-51).

**D-F15-22 — `fire keys` in detail.** `create <name>` prints the key's text on a line of
its own and then one line that names the key and says it is shown once; with `--json` it prints F11's
`NewKey`, which is the one document that ever holds the text. `list` prints, for each key, its id, its name,
when it was made and when it was revoked; its document is `{"keys": [{"key_id", "name", "created",
"revoked"}]}` — never the text, and not the digest either. `revoke <key_id>` prints the key as `list` shows
it. A name that is no name and an id that is no key are usage errors. `create` and `revoke` take the lock
with the purpose `keys`; refused, they exit 4 with the holder's process id and the sentence that a key is
made or revoked before the server starts or after it stops. `list` takes no lock.

**D-F15-23 — `fire status` in one-shot mode, from the files.** It reads the state
root and takes no lock. The document is `{"root", "lock": {"state", "holder_pid", "purpose"}, "active",
"instances": [{"service_id", "slot", "definition", "engine", "model", "run_id", "kb_release", "configured",
"running", "pid", "port"}], "interrupted_run"}`. `active` is `active.json` as it is; `configured` says
whether `active.json` names the instance; `interrupted_run` is the run `fire setup` would carry on
(F09, D-F09-60). **`running` is what the files can say and no more**: the instance has a process record
written by the process that holds the lock now. A record left by a Fire that has ended is no running
engine, because an engine is contained by the process that started it. Whether a running instance is ready,
degraded or failed to start is its owner's knowledge, so this mode exits 0 and never 50 or 52; those are
returned when the command asks a running server, with the control plane's route for the instances.

**D-F15-24 — An interrupt is a cancel.** `fire
setup` and `fire undo` watch for an interrupt, a termination signal and a closing console through F10's
one handler (`fire_engines::interrupt`). `fire setup` sets the run's cancel when the flag is set: the action
in hand ends as cancelled, every engine the run started is stopped, the run is `CANCELLED` and the command
exits 13 `cancelled` with the run's files as they are. `fire undo` reads the flag between two runs and
then exits 13, saying how many runs were undone: one run's undo is replayed whole. Before a setup has a
plan to carry out, an interrupt ends the command as the system ends any.

**D-F15-25 — `fire status` asks the server that holds the state root** (replaces the last two
sentences of D-F15-23). A holder of the lock that serves the local API says where:
`LockHolder.listening` is the loopback port, written by `fire serve` when it takes the lock
(`StateLock::acquire_listening`). When the lock is held by such a process, `fire status` reads the admin
token through `fire-state` and asks it `GET /fire/v1/status` and `GET /fire/v1/services` on that port through
`fire_net::loopback`. The document then has `server: {"port", "models"}` — every model that is set up as the
endpoint serves it, `serving` or the reason — and each instance its `state` as the server says. It exits 52
when an instance is degraded (its state, or a model's reason `DEGRADED`), 50 when a model's reason is a
start's own code (anything but the endpoint's `STARTING`, `RESTARTING`, `NOT_RUNNING`, `DEGRADED`,
`NOT_REGISTERED` and `ON_DEMAND`), and 0 otherwise; the document is printed either way. A server that does not
answer leaves the reading of the files, which still says who holds the lock. With no server, it is the
one-shot reading of D-F15-23. The token is in the request and in nothing the command prints. *Amended by F12
D-F12-90:* `server` gains `state`, the server's `Status.state` (`setting_up` and `tuning` while it carries a run).

**D-F15-26 — `fire setup --download-rate <bytes per second>`.** Every download of
the run is held to that many bytes a second (the store's rate cap). Like `--artifact-source`, it is accepted
only when the synced release is one trusted for development and refused as usage otherwise, before anything
is planned: it exists so that a test can catch a download in the act — row X7 of F04 §7. A rate of nought is
a usage error.

### M4: elevation, restarts and system scope

**D-F15-27 — The flags and the two exit codes of F04 §11** (`AR-F15-5`).

| Flag | On | Meaning |
|---|---|---|
| `--max-class <S2\|S3\|S4>` | `fire setup` | the highest class an action of the run may have (default `S2`, as M3). `S3` allows changes that need an administrator — each still asked for by the system's prompt, one per action; `S4` also allows a restart. An attended review asks the same question per class instead (F04, D-F04-78) |
| `--reboot <ask\|later\|now>` | `fire setup` | what happens when the run has to wait for a restart. `ask` (the default with a terminal): the person is asked whether to restart now; `later` (the default without one): Fire never restarts the machine, sets the resume hook, exits 12; `now`: Fire asks the helper to restart after the system's notice — accepted only with `--max-class S4` |
| `--resume <run_id>` | `fire setup` | carry on exactly that run — what a resume hook runs. A run that is not interrupted and not waiting is a usage error |
| `--scope system` | every command (D-F15-2) | system scope is supported on Windows once its access list is built (F01, D-F01-32); built in M4 for a process that runs as an administrator (D-F15-42, F01 D-F01-40) |

Exit codes, claimed in D-F15-4's table: **12 `reboot_needed`** and **17 `elevation_needed`**. Under the rule of
D-F15-13 both keep their own number in every phase: `ELEVATION_DECLINED` and `ELEVATION_UNAVAILABLE` are 17
before the first effect and while a run is carried out; a run that waits for a restart ends 12 wherever it is.
`RELEASE_NOT_VERIFIED` is integrity, 23; `BEFORE_CHANGED` is a step that failed, 14. `exit.rs`, `docs/cli.md`
and the help text carry both rows.

**D-F15-28 — The flags of D-F15-27 in detail** (F09 §12).

- `--max-class <S2|S3|S4>` is on `fire plan` as well as `fire setup`: the plan is made at that grant (F09,
  D-F09-75), so `fire plan` shows the variant a grant would select before anything is approved. On `fire setup`
  it is written into the approval with the consents (F09, D-F09-76); on a run that is carried on it adds to what
  the approval granted and never takes from it. `S0` and `S1` are usage errors: the default is already S2.
- `--reboot <ask|later|now>`: `later` is the default without a terminal and `ask` with one; `now` without
  `--max-class S4` (or an approval that granted S4) is a usage error, before anything is planned. `ask` asks once
  when the run has to wait, "Restart the computer now? [y/N]", and a yes is `now`. `now` asks the helper for the
  restart (`op: restart`, F04 D-F04-84) after the run has written that it waits; the command still exits 12,
  since the restart is the system's and comes after the notice. Through the stand-in the restart is recorded
  and the stand-in's boot changes; nothing else is done.
- `--resume <run_id>`: the run must be a setup of this root that is interrupted or waiting (D-F09-60); any
  other run, and one that is no run at all, is a usage error that names what it found. It cannot be given with
  `--new`, `--intent` or `--model`. It is what a resume hook runs, with no other flag.

**D-F15-29 — `fire undo` reaches the helper and the hooks** (F09, D-F09-77). The undo hands the inverses the
same way to `fire-helper` and the same resume hooks as `fire setup`, so an elevated record is undone through the
helper (`op: inverse`, one prompt per record) and a waiting run's hook is cleared. `--os-standin` is accepted as
on `fire setup`.

**D-F15-30 — A development stand-in for the operating system** (`--os-standin <dir>`, on `fire setup` and
`fire undo`). Accepted only when the synced release is trusted for development, as `--artifact-source` is
(D-F15-14) — refused as usage otherwise, before anything is planned. It exists so that an elevated or restarting
plan can be carried through the built binary on a machine where nothing may be elevated, installed or restarted.
In `<dir>`:

| File | What it is |
|---|---|
| `system.json` | the operating system as the helper's `FakeSystem` holds it — packages by manager, settings, group members, lingering, the installer's exit code — read before and written after every call, with every call it received appended to `calls` |
| `boot` | this boot's identity, one line; a test changes it to make a restart |
| `hooks.json` | the resume hooks that are set, by run |
| `prompt` | `approve` (absent: approve), `decline` or `unavailable`: what the person answers the system's prompt |
| `helper/` | the helper's ledger and floor (F01, D-F01-32) |
| `keys/` | the public keys the release was synced with (`--kb-keys`), which the stand-in's helper verifies the release against |

Elevation through it is `fire_helper::Helper` — the binary's own checks, ledger and inverse — over that
system, with the development keys the release was synced with; the helper's library accepts such a release only
when told to (`Helper::accept`, F04 D-F04-113), which the real binary never is. Waiting through it reads the boot
from `boot` and records hooks in `hooks.json`. Without `--os-standin`, a release trusted for development never
reaches the real helper: every elevated action is `ELEVATION_UNAVAILABLE` (17) before any record, and no prompt
is shown. The real helper, the real prompt and a real restart are not reached by any test yet: they wait for a
test machine.

- **A-F15-15** `--max-class S1`, `--reboot now` without S4, `--resume` of a run that is done or of no run,
  `--resume` with `--new`, and `--os-standin` on a release that is not for development are each usage errors with
  their reason; `fire plan --max-class S4` and `fire setup --max-class S4` select the same variant.

### M4: what the model is for (F06 §13, F09 D-F09-81)

**D-F15-31 — `--workload <NAME>` on `fire plan` and `fire setup`.** What the model will be used for, by the name
the synced release gives it (`chat`, `coding`, `agent` in the knowledge base's first release with workloads).
Absent: the release's default workload. It is a constraint of the run (F09 D-F09-81): a resumed setup keeps the
one it started with, so `--resume` conflicts with it as it does with `--intent`. A name the release does not
define is a usage error (exit 2) that lists the names it does, checked before anything is written; a release
with no workloads refuses any name the same way. `fire plan` prints, under the intent, "for <workload> (quality
judged on <task>)" when the ranking states them; a model kept out by the workload's floor prints its reason as
every other kept-out model does.

- **A-F15-16** `fire plan --workload coding` on a release that defines it ranks for it and says so; `--workload
  nonsense` exits 2 naming the defined ones and writes no run; `fire setup --resume <run> --workload chat` is a
  usage error.

### M4: a variant's own way back (F04 D-F04-137)

**D-F15-32 — `fire undo` derives a run's list again, and `--profile <file>`.** When an undo reaches a variant's
`rollback` record (F04 D-F04-132), the command makes the run's approved list again exactly as `fire setup` does
when it carries a run on: the release the run was planned on (another in use: exit 15, `UNDO_FAILED`, "the approved
list changed"), this machine probed again at full depth, the calibration, the grant the run's approval recorded,
and the helper as planning sees it; then it compares the list with the plan's `actions_sha256` and hands it to the
executor. It does this only for a run that holds such a record, so every other undo probes nothing. `--profile
<file>` reads the list for a recorded machine profile instead; as on `fire setup`, it is accepted only when the
synced release is one trusted for development (otherwise exit 2), which is how the path test undoes a run planned
for a recorded machine. The text says "carried out the rollback steps of <recipe> (variant <v>)" for the record;
`fire plan` and `fire setup` list a variant's rollback actions apart, under "how this is undone".

- **A-F15-17** `fire setup` of a variant that declares rollback steps shows them under "how this is undone" and
  records the variant's way back without carrying it out; `fire undo --profile <the recorded machine>` carries it
  out through the stand-in's helper, with its `step` and `result` lines and no undo record of its own.

### M4: what an undo leaves, system scope on Windows, the device a plan is for

Three decisions close three gaps: an undo that leaves something behind must not print "cannot be undone" and exit
0 as if it were whole, `fire state init --scope system` on Windows hands in the helper's access list instead of
being refused (exit 7), and a flag chooses a card other than the knowledge base's best one.

**D-F15-40 — An undo that leaves what the plan did not say it would is not whole: exit 15, `UNDO_IRREVERSIBLE`,
and each record named.** A record whose inverse is `irreversible` (F01 D-F01-27) is never applied. Whether
leaving it is a failure depends on what the person approved, not on the record:

- *Approved as irreversible.* The run's review — its action list, and the alternates' lists the approval covers
  (F01 D-F01-35) — showed the action that made the record with `undo: irreversible` before approval: an installer
  with no inverse Fire derives (F04 D-F04-82; the Visual C++ runtime, which the knowledge base's K04 marks so), a
  step the recipe states `irreversible`. The undo reports it — `irreversible` in the document, "cannot be undone:
  undo record N (recipe), left in place as the plan said before it was approved" — and it is **no failure**.
- *Not shown so.* Any other irreversible record: the record's step is no action the approved lists showed as
  irreversible, it names no step, or the run's review cannot be read or lists no actions. The undo goes on —
  every other record is taken back — and then the command exits **15 `undo_incomplete`**. The document
  says why at its top, `reason: "UNDO_IRREVERSIBLE"`, and each run lists what it left under `left`:
  `[{"undo_ref", "step"?, "reason"}]`, `reason` being the record's own. The text says "not taken back: undo record
  N of <recipe> (<reason>). The plan did not say this would be left, and it is still on the machine".
- *A record that could not be applied* says more and wins: `reason: "UNDO_FAILED"`, exit 15, as D-F15-20 says.

The exit code is the existing 15 — "an undo was refused or stopped; `reason` says why" — and the reason is the
existing `UNDO_IRREVERSIBLE` (F04 §3.3): no number is added. `irreversible` keeps its meaning (every record that
can never be applied) and `left` and `reason` are added beside it (D-F15-3: fields are only ever added). An
irreversible record is no open effect (D-F01-27), so a later `fire undo` without a run does not find the run again;
`fire undo <run>` names what it left again, and exits 15 again, for as long as it is there.

**D-F15-41 — `--device <id>` on `fire plan` and `fire setup`** (F09 D-F09-110). The plan is made for that device of
the machine, by the stable id `fire probe` gives it (`gpu:pci:…`, `gpu:uuid:…`, or `cpu`, the class rules' fallback)
instead of the knowledge base's best one. An id the machine does not have, or a card no `best_device` rule claims,
is a usage error (exit 2) whose sentence names the ids the machine has, checked before a run exists, as an unknown
`--workload` is (D-F15-31). The device is a constraint of the run: a setup that is carried on keeps it, so
`--resume` conflicts with `--device` as with `--intent`; `fire undo` derives a run's list again on it (D-F15-32).
The text of the plan starts with `device: <id>, as --device asked (not the knowledge base's best one)`; with
`--json` the review is printed as it is stored (D-F15-18) and the device is in `run.json`'s `constraints`.

**D-F15-42 — `fire state init --scope system` on Windows** (F01 D-F01-40; replaces "7 for system scope on Windows"
in D-F15-7). From a process that runs as an administrator the root is made with
its access list and checked; from any other the command exits **6 `permission_denied`** before anything is
created, saying that a system root is SYSTEM's and the Administrators group's alone and is made, and used, from a
terminal started with "Run as administrator". Exit 7 is not returned for it.

- **A-F15-18** Through the built binary and the stand-in engine: an undo that reaches an irreversible record the
  review showed as irreversible exits 0 and lists it under `irreversible` and not under `left`; one the review did
  not show so exits 15 with `reason: UNDO_IRREVERSIBLE`, names it under `left` with its step and reason, has taken
  everything else back, and `fire undo <run>` names it again.
- **A-F15-19** `fire plan --device <an id the machine lacks>` exits 2 naming the machine's ids and writes no run;
  `--device cpu` plans and keeps `device` in `run.json`'s constraints; `fire setup --resume <run> --device …` is a
  usage error. (`fire state init --scope system` on Windows from a process that is no administrator: F01 A-F01-24.)

### Acceptance criteria (M3)

- **A-F15-11** `fire plan` on the first path prints its thirteen actions with class, consent, downloads and
  undo, and the digest; `fire plan --json` is byte for byte the run's `review.json`.
- **A-F15-12** Every row of D-F15-13 is in `exit.rs`, in `docs/cli.md` and in the help text, with one name.
- **A-F15-13** `ActionCode::exit_code_executing` gives 14 for every code whose own exit is 10, 14 or 16, and
  the code's own exit for 13, 15, 23, 24 and 50; a test lists every member.
- **A-F15-14** (with the run) `fire setup` without approval exits 16 and writes nothing but the plan; `fire
  keys create` while a server holds the lock exits 4 and names the holder.

## 9. M8 — managed mode (F19)

Written with spec F19 (`AR-F15-F19-1`). The commands are F19's in behaviour and this spec's in form;
their rows are here so the command tree has one index.

**D-F15-33 — The commands and flags of managed mode.** F19 defines each; the table says where.

| Command or flag | On | Meaning | F19 |
|---|---|---|---|
| `fire attach` (`--name`, `--label`, `--risky-steps`, `--reboot`, `--updates`, `--accept-licences`, `--share-results`, `--telemetry-to-controller`, `--listen-extra`, `--listen-extra-hostname`, `--controller-token-out`, `--yes`; or `--request <file>`; `--change`, `--rotate-token`, `--controller-token-file`) | — | attach this machine to a controller, change the attachment, rotate the controller's token | D-F19-10 |
| `fire attachment [show\|log]` | — | the attachment and its log; reads, takes no lock | D-F19-10 |
| `fire detach [--controller-token-file <file>]` | — | end the attachment; not attached is exit 0 | D-F19-26 |
| `--headless` | `fire setup`, `fire undo`, `fire attach`, `fire detach`, `fire install`, `fire update`, `fire uninstall` | never ask on a terminal; what would be asked is the policy's or the command's exit | D-F19-14 |
| `--idempotency-key <key>` | `fire setup` | a run that holds the key is carried on, never started twice | D-F19-15 |
| `--reboot delegate` | `fire setup` | a fourth value beside D-F15-27's: a controller restarts the machine, and Fire's service or the controller carries the run on | D-F19-16 |
| `--controller-token-file <file>` | `fire update`, `fire attach --change`, `fire detach` | act as the controller | D-F19-6, D-F19-18 |
| `--key-file <file>` | `fire brain set byok` | the controller's key for its own compatible endpoint, read once into the secret store | D-F19-21 |
| `--attach-request <file>`, `--controller-token-out <file>` | F17's `fire install` | attach while installing; where the token goes | D-F19-20 |
| `--share-results on\|off` | F17's `fire install` | the person's own sharing switch, decided by a flag (F18 D-F18-10, its `AR-F19-41`) | D-F19-20, D-F19-25 |

The defaults of `--reboot`, of the grant a run is planned at and of the approval on `fire setup` come from the
effective policy (F19 D-F19-4, D-F19-11) when no flag is given; a flag given wins. **No exit code is claimed** (F19
D-F19-31): the refusals use 2 `usage`, 4 `state_locked`, 12 `reboot_needed`, 16 `approval_needed`, 25
`release_integrity` (F17's), 41 `unauthorised` and 47 `conflict` (F12 D-F12-70), with the reasons F19 lists. No
number is added to D-F15-4's table: 41 is reserved there for the server's `unauthorised` class, and the first
command that returns it (`--controller-token-file` with a token that does not match) gives it its member in
`exit.rs` and its row in `docs/cli.md`, as F12 does for 47. `docs/cli.md` lists the commands.

- **A-F15-20** Every command and flag of D-F15-33 is in the command tree, the help text and `docs/cli.md`;
  `--headless` with a terminal attached asks nothing.

## 10. M5 — `fire open` (F12 §9)

**D-F15-43 — `fire open [--no-browser]`** (`AR-F15-6`, `AR-F15-F16-1`; F12 D-F12-54, D-F12-75, D-F12-76). Opens the
setup page of the server of this state root. The port is the one the lock's holder names (`LockHolder.listening`,
D-F15-25), else the settings' (3473 by default): a server nobody has written to holds no lock. The command reads
the admin token through `fire-state`, asks the port to prove that it is this root's server (F12 D-F12-75), and only
then mints a launch token with the admin token and makes `http://127.0.0.1:<port>/#launch=<token>`:

- without `--no-browser` it hands the address to the system's opener and prints that the page was opened (with
  `--json`: `{"opened": true, "base_url", "expires_in_s"}`); when no opener can be started it prints the address
  on a line of its own, saying that it works once and for one minute (`--json`: `{"opened": false, "address",
  "base_url", "expires_in_s"}`);
- with `--no-browser` it starts nothing and prints the address (`--json`: `{"address", "base_url",
  "expires_in_s"}`) — the document the desktop shell reads through a pipe (F16 D-F16-5). `server_id` joins it with
  `AR-F12-F16-2` (M7).

The address is printed only where the person asked for it or no opener could take it. A root that does not exist
exits 3; the command takes no lock and writes nothing. *Amended by F12 D-F12-95:* `--port <n>` names the port
instead — the one a `fire serve` that has not written yet printed — and is proven like any other.

**D-F15-44 — Exit 40 is `server_unreachable`** (the row reserved in D-F15-4). The command needed a server of this
root and none answered as one: `error.reason` is `SERVER_NOT_ANSWERING` (nothing answered on the port, or not with
HTTP) or `NOT_THIS_ROOTS_SERVER` (something answered and could not prove it holds this root's admin token; the token
was not sent to it).

- **A-F15-21** `fire open --no-browser --json` against `fire serve` of the root prints an address whose fragment's
  token opens one session; against a closed port it exits 40 `SERVER_NOT_ANSWERING`; against a squatter that cannot
  prove itself it exits 40 `NOT_THIS_ROOTS_SERVER` and the squatter receives no token (F12 A-F12-41).

## 11. M5 — a command asks the server that holds its state root (F12 §9.13)

**D-F15-45 — `fire setup`, `fire undo` and `fire keys create|revoke` ask the server that holds the root**
(`AR-F15-7`; F12 D-F12-60). Once the setup page has written, `fire serve` keeps the lock until it ends, so the lock
refuses these commands with 4. When it refuses one of them and its holder is a live process with the purpose
`serve` that names a port (`LockHolder.listening`, D-F15-25), the command:

1. asks that port to prove it is this root's server (F12 D-F12-75); one that cannot is sent nothing, and the
   refusal 4 stands as it was, with the holder's pid;
2. reads `GET /fire/v1/status` with the admin token; unless `api_features` names its feature — `runs_write` for
   `fire setup`, `undo` for `fire undo`, `keys` for `fire keys` — the refusal 4 stands (an M4 server writes
   nothing);
3. asks the server, as below, and prints what it would have printed itself.

A flag that says how the machine is reached — `--profile`, `--artifact-source`, `--os-standin`, `--download-rate`,
`--brain` and `--fast` of `fire setup`, `--os-standin` and `--profile` of `fire undo` — is the server's: the server
carries the command with the ones it was started with, so the command refuses each as usage (2) before it asks
anything, with the sentence that the server of this root carries it.

- *`fire setup`.* With `--resume <run>`, or without `--new` when a setup was interrupted (D-F09-60), `POST
  /fire/v1/runs/{run}/resume`. Otherwise `POST /fire/v1/runs` with `--intent`, `--workload`, `--model`,
  `--max-class` and `--device`, under an `Idempotency-Key` the command draws; the command follows the planning
  until the server would plan again (`setup.offers` holds `plan`) and reads the review. A plan that is not one to
  carry out is printed and exits as `fire plan` does (10, 11); a run that waits for a question exits 10 and one
  that waits for its brain 30, each with the sentence that the setup page answers it (`fire open`). Then the
  approval, asked as the command asks it (`--yes` or a yes at the terminal, every consent the review
  lists given with `--consent`, else 16 before anything is sent; D-F15-14), is `POST …/approval` with the plan's digest, the
  consents and `--reboot` (`now`, else `later`). The command follows the run until the server would plan again,
  prints each line of the run's journal as it prints its own (`--events ndjson`: each run event), and exits as it
  would for the run's end: 0 `DONE`, 12 `WAITING_REBOOT`, the failed action's code for `FAILED`, 13 `CANCELLED`.
  An interrupt of the command is `POST …/cancel`; it then follows the run to its end.
- *`fire undo`.* The runs to undo are chosen as the command chooses them (D-F15-15), read without the lock; each
  is `POST …/runs/{run}/undo` with `--models`, followed (`Status.operation`) until it ends. The document is the
  operations' `result`s, and the text and the exit (0, or 15 with its `reason`) are the command's own, from that
  document and the runs' undo records; a failed operation exits with its error's `exit_code`.
- *`fire keys create <name>`* is `POST /fire/v1/keys` under an `Idempotency-Key` the command draws, and `revoke` is
  `POST …/{key_id}/revoke`; the answer is the command's document. `fire keys list` reads files and needs no lock.

*Following* is reading `GET /fire/v1/status` and the run's files about five times a second: a command is no page,
and reads no stream (D-F12-64 serves the stream to a page). The admin token goes only to the port that proved
itself, and is in no line the command prints.

**D-F15-46 — `fire status` asks for the proof before it sends the token** (F12 D-F12-75). Before the
admin token goes to the lock holder's port, `fire status` asks that port's `/health` with a challenge; without the
proof it sends nothing more, and reads the files as when no server answers.

- **A-F15-22** (D-F15-45) Through the binary, beside `fire serve` on the stand-in after the page has written: `fire
  keys create` makes a key through the server; `fire setup --yes --consent …` plans and carries a run to `DONE`
  through it and exits 0; `fire undo --all` undoes it through it; `fire setup --os-standin …` is 2; beside a server
  that cannot prove itself the commands exit 4, and it is sent no token.
- **A-F15-23** (D-F15-46) `fire status` against a lock holder whose port answers without the proof sends no token
  and reports no `server`.

## 12. M6 — residency on the command line (F11 §11.12's `AR-F15-M6-1`)

**D-F15-50 — `fire status` shows each slot's residency and state, and the ledger's devices.** When the server that
holds the root proved itself (D-F15-46) and serves `residency` (F12 D-F12-104), the document's `server` gains
`residency`: the `ResidencyView` as served. The text gains one line per instance — `<slot> <model>: <resident|on
demand>, <state>` and, where the view has them, `in flight <n>`, `idle since <time>`, `last unloaded <cause>`,
`load refused <REASON>` — and one per device — `<device>: <held> of <budget> held` with `, <free> free now` where
the machine said. Sizes are printed as `fire plan` prints them. A server without the feature, or no server, prints
as D-F15-25 says. The exit code does not change: a `cold` model is not a failure.

**D-F15-51 — `fire models load <model>` and `fire models unload <model>`.** Each finds the server that holds the
root as D-F15-45 does (the proof first, then the token), and is refused 4 with the holder's pid when there is no
server that proves itself or it does not serve `residency` — the ledger is the server's, in its memory, and
there is nothing to load without it. Then `POST /fire/v1/models/<model>/load` (or `unload`), and the command
prints the instance's line of D-F15-50 from the view it was answered with. `--wait` follows `GET
/fire/v1/residency` about five times a second until the instance is `ready` (load) or no longer holds its claim
(unload), or the load was refused or failed — exit 0, or the refusal's class's code (`MEMORY_NOT_AVAILABLE` 51,
`NO_ROOM` 45, `LOAD_FAILED` 51) with the view's reason — for at most `--timeout <s>` (default 600), past which it
exits 45 with `LOADING`. A model not configured is the server's `404` (44); while a run is carried, its `409` (47).
`--json` prints the view.

- **A-F15-25** (D-F15-50) Beside `fire serve` on the stand-in with an on-demand slot: `fire status` lists the slot
  as `on demand, cold`, then `ready` once a request loaded it; the device line holds the budget; a server without
  `residency` prints no residency.
- **A-F15-26** (D-F15-51) `fire models load <model> --wait` exits 0 and the instance is ready; `fire models unload
  <model> --wait` exits 0 and it is cold; an unknown model exits 44; with no server, 4.

## 13. M6 — `fire engines verify` (F10 §11's `AR-F15-M6-2`)

**D-F15-55 — `fire engines verify [<service_id>]`: every file of an engine's manifest, by its hash.** A start checks
an engine's program by its digest and every other file of its folder by its size (F10 D-F10-48); a Python
environment is tens of thousands of files, which no start reads whole (F10 Q-F10-14). This command does: for each
registered instance — or the one named — it finds the manifest above the program, as a start does, and compares
every file it lists by size and SHA-256.

- *What differs* is listed per file: `missing`, `not_a_file` (a folder, or a link), `size` (with both sizes),
  `digest`, or `unreadable`; a program whose folder holds no manifest is one line, `.fire-manifest.json` `missing`.
  A file the folder holds and the manifest does not list is not a difference: a step may write beside what it
  unpacked (a configuration), and that file is the step's, not the archive's.
- *A container instance* is listed with `checked: false`: its image is compared with its pin by the runtime at every
  start (F10 D-F10-103), which this command does not ask.
- *Text:* one line per instance — `<service_id> <definition>: <files> files, <size> read, same` or `…, <n> differ`
  — then one indented line per file that differs. *`--json`:* `{ "engines": [ { "service_id", "definition",
  "kind": "program" | "container", "folder", "files", "bytes", "checked", "differs": [ { "file", "why",
  "expected_bytes"?, "found_bytes"? } ] } ] }`.
- *Exit:* 0 when nothing differs (no instance at all is 0, with an empty list); 23 `artifact_integrity` with
  `reason: MANIFEST_MISMATCH` when a file differs; 44 `not_found` for a `<service_id>` no instance has; 3 when there
  is no state root.
- It reads files only: it takes no lock, asks no server, and changes nothing. It may run beside `fire serve`.

**D-F15-56 — The check is `fire-engines`', the start's reading of a manifest made whole.**
`fire_engines::verify_folder(dir, folder, manifest)` answers the files that differ, with how many were read and
their bytes; `fire_engines::manifest_above(dir, program)` finds the folder and its manifest as a start does
(D-F10-48). Nothing else reads a manifest for this.

- **A-F15-30** (D-F15-55) On a root that holds an instance of an unpacked engine and one of a Python environment's
  interpreter (their folders and manifests written by the test): `fire engines verify --json` exits 0 and lists
  both with every file counted; one byte of a file that is not the program changed exits 23 with that file
  `digest`; a file removed is `missing`; `fire engines verify <another id>` exits 44; a root that does not exist
  exits 3. Unit tests: each kind of difference, over a folder a test made.

## 14. M7 — `fire serve --telemetry-replay <dir>` (F18's `AR-F15-42`)

**D-F15-57 — Recorded card readings stand in for the cards** (F18 D-F18-48). `fire serve --telemetry-replay
<dir>` makes the sampler read the folder's recorded readings in place of the machine's cards, in a loop, and every
sample says `replayed`. Accepted only when the build or the synced release is trusted for development, as
`--os-standin` (D-F15-30); otherwise a usage error (2) before anything is served.

- **A-F15-31** (D-F15-57) F18's A-F18-22.

## 14. M8 — a command asks its server once more when its request came too late

**D-F15-60 — Once more, at once, on `408`.** A command that asks the server of its root (D-F15-45, D-F15-46,
D-F15-51) and is answered `408` — the server's `REQUEST_TIMEOUT`: the request did not arrive whole inside the
header deadline (F12 D-F12-16) — sends the same request once more, on a new connection, without waiting: the
server answered, so it is there, and the request was not read. Only a request that is safe to send twice is sent
again:

- a `GET` — the proof of `/health` (F12 D-F12-75), the status a command reads and follows, the residency, the
  services;
- a `POST` under an `Idempotency-Key` — `POST /fire/v1/runs` of `fire setup`, `POST /fire/v1/keys` of `fire keys
  create` — sent again under the same key, so that a server that did read the first one answers the second with
  the same run or key (F12 D-F12-61).

Every other `POST` (a resume, an approval, a cancel, an undo, a revoke, a load or an unload, a shutdown, a launch
token) is not sent again: its `408` is the command's error, exit 45 with `REQUEST_TIMEOUT`. A `408` of
this server does mean that nothing was read, but a command keeps to what is safe whatever answered, so that no later
route that answers `408` after acting can make a command act twice. A second `408` is the command's error too: one
more is enough for a thread that started late or a request that waited behind a crowd, and a command does not keep
a crowded machine busier. Nothing else is asked again — not a refusal, not a server that stopped answering (40).

- **A-F15-35** (D-F15-60) `served` unit tests against a listener of the test's on a real socket: a `GET` answered
  `408` then `200` is the `200`, on two connections; a keyed `POST` is sent again with the same key; an unkeyed
  `POST` answered `408` is exit 45 and nothing connects again; `408` twice is exit 45. The proof of `/health` and
  `fire status`'s reads go through the same rule.

## 15. The knowledge base's requests — a model named by its repository

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. One decision is this spec's.

**D-F15-61 — `fire plan --model <hub repository>`, and the untested ones** (`R-K13-6`, `R-K13-3`).

- `--model` takes, beside a model's id, a hub repository as `owner/name`, optionally `owner/name:<label>`
  for one build: looked up as F09 D-F09-142 says. A name in neither tier is exit code 2 with the sentence
  that says so; nothing is read from the hub. On `fire plan` and on `fire setup` alike.
- `--untested`, on `fire plan` and `fire setup`: the tier candidates taken on this machine are listed after
  every curated one. It chooses none.
- `--licence-use <class>[,…]`: switches on, for this run, a licence class that is off by default
  (F05 D-F05-43).
- `fire models --untested [--search <words>] [--limit <n>]`: the tier itself, most downloaded first on the
  tier's own scale, then by repository: per line the repository, what it was made from, the builds' labels
  and sizes, the licence class and whether it is gated. `--search` keeps the lines whose repository or base
  holds every word, without regard to letter case. `--limit` is 20 unless given. Nothing is ranked and
  nothing is fetched but the tier.
- `fire kb sync --candidates` fetches the tier of the release in use (F03 D-F03-57); `fire kb status`
  says whether the release has a tier, how many candidates and builds, the day it was read from the hub,
  whether it is on the disk, and how many candidates are taken and how many of those are stale.

Wherever a tier candidate is printed, text and `--json`, it begins "not yet tested" and carries its licence
block as F13 D-F13-99 lists it, in the terminal's words: the tier's sentence, "tagged … by its uploader",
what the licence restricts, and the step its class asks, with the flag to give for it. `fire setup` asks for
`untested_model` like any consent (`--consent untested_model`), and for the class's flags. No new exit
code: a tier this build cannot read, or that is not on the disk on a metered line, is exit code 20 with the
reason `CANDIDATES_UNREADABLE` or `CANDIDATES_NOT_FETCHED`; an archive that is not the one the manifest
signed is 21 (`CANDIDATES_MISMATCH`), as a bundle that is not is.

- **A-F15-36** Over the stand-in path: `fire plan --model <a tier candidate's repository>` on a root whose
  release has a tier prints the plan with "not yet tested" and the licence block, and `--json` carries
  `untested`; the same with its base, another letter case and a label; `fire setup` of it without
  `--consent untested_model` ends 16 `CONSENT_MISSING` before any request, and with it fetches the build
  from the development source, serves it and proves it; `fire models --untested --search` lists it; a name
  in neither tier is exit 2.

## 16. The knowledge base's requests — a model per slot, and a test build named

**D-F15-62 — `--model [<slot>=]<name>`, repeatable, on `fire plan` and `fire setup`** (`R-K16-1`; the
behaviour is F09 D-F09-146). A plain name is the text slot's. `--resume` keeps the models the run started
with, as it keeps its device, and takes no `--model`. The help text names the form; `docs/cli.md` gives the
example of three slots. The local API takes the same as `models` (F12 D-F12-146).

**D-F15-63 — `fire kb status` says when the release in use is a test build** (`R-K16-5`; F03 D-F03-61). The
status prints a line `test build:` after the one that says who signed it, and `--json` carries
`test_build: true`; a release that is not one prints no such line and carries no such member.

- **A-F15-37** `fire plan --slots text,embeddings --model text=<a> --model embeddings=<b> --json` plans
  both as the person's choice; `--model embeddings=<b> --model embeddings=<c>` exits 2 and writes nothing;
  `fire kb status` over the knowledge base's test build prints its `test build:` line, and over another
  release prints no such line.

**D-F15-64 — Account for each device's memory in a plan.** In the text review, show each device's
usable allocation after the reserved margin, alongside the margin and spare space. Give the
weights and the separate allocations for context cache, fixed state, buffers and working set on
that device. Show other slots' reservations separately from this slot. A shared memory pool
appears once. Do not infer the cache from parameter count or multiply it by context again.
Keep the warning for unknown buffers. A known zero on a second device differs from an unknown
allocation. An amount below the displayed GiB resolution must not look like zero.
This changes no ranking, approval, launch, budget, or JSON field.

- **A-F15-38** Check a sliced budget with other slots, a positive sub-MiB allocation, zero and
  unknown buffers, fixed state without a cache, a working set, and an exhausted budget. The
  usable figure excludes the margin. Allocation details never charge another slot to this model.

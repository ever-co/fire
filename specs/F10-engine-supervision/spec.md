# F10 — Engine supervision

**Status:** written for M3, "the first path, end to end". Built in M3: the one launcher every program Fire
starts goes through; a service definition as a type that follows the signed schema; registering an instance;
starting it contained, on a loopback port Fire chooses, with the plan's values and a secret of its own; waiting
for readiness while watching the process; the proof; the closed set of states; restart limits; stopping by the
handle Fire holds; what happens when Fire itself ends; logs; and the three measurements the estimator needs —
a process's memory, how busy the machine was, and what one load cost. **Not built in M3**, each named in §2:
services Fire does not start itself, containers, the view of memory on graphics cards, and anything registered
with the operating system. The later milestones' sections — §10 (M4), §11 (M6's several engines of several
kinds at once, and M7's and M8's additions) and §12 — are built, except D-F10-126 (§12.2) and D-F10-128 (§12.3),
which are specified and not built. It is read with [F04](../F04-recipe-engine/spec.md) and
[F11](../F11-local-endpoint/spec.md), which drive it.

**Owns:** `crates/fire-engines`; in `crates/fire-types`: `service` and `measure`.
**Depends on:** F01 (the state root, the lock, the redactor), F02 (the one reading of free memory), F03 (the
service definitions and the troubleshooting signals of the verified release). F04, F06, F09, F11 and F12 call it.

## 1. Why

An inference engine is somebody else's program: large, fast-moving, and written to be started by a person at a
terminal. Fire starts it on a machine whose owner did not read its manual. Four things follow, and each is a
way products of this kind have hurt their users:

- **A server that says it is ready and is not.** A health route can answer while the model is still loading,
  after the process has died behind a proxy, or over a build that loads and emits nonsense. So readiness is
  waited for *while the process is watched*, and a start is not a success until a real request has answered
  (D-F10-15).
- **A process that outlives the thing that started it,** holding gigabytes on a machine whose user closed the
  window an hour ago. So a child is contained when it is created, and ends when Fire ends (D-F10-11,
  D-F10-21).
- **A process that restarts for ever.** A crash loop on a loaded machine has frozen whole computers. So
  restarts are counted and stop (D-F10-19).
- **A program started with something other than what was planned.** The plan says one sequence and sixteen
  thousand tokens; the engine's own default says four sequences sharing one context. F04 refuses a recipe that
  does not pass the plan's values (D-F04-15); this spec records what the process was really started with, and
  measures what it really took, so that the next plan rests on a measurement and not on a proposal (D-F10-2).

This crate knows what a process, a port, a signal and a log are. It knows no engine: not a name, not an
option, not a route, not a line of any program's output. What to start and how to tell that it works is the
service definition, which is data in the signed release.

## 2. Scope

**In (M3).** `fire-engines`: the launcher; the service definition's type; instances and their records; the
start sequence of §4; states; restart limits; stop; the end of Fire and the reconciliation after it; logs;
`ProcessSample`, `LoadSample`, `LoadReport`; the loopback listener with exclusive use that F12 was waiting for
(Q-F12-9).

**Not in M3, on purpose.**

| Not built | Why not now | Comes with |
|---|---|---|
| A service whose lifecycle is `external` — an engine that has its own service and is driven through declared commands | it is adoption: Fire would be stopping and starting software it did not install, which is class S2 or S3 and needs the previous settings recorded for undo | M4 |
| Starting an engine as a container | it needs a container runtime Fire did not install and cannot bound; no engine of the first path needs it | M4 |
| Registering anything with the operating system: a service, a login item, a scheduled task | M3 changes nothing machine-wide (D-F04-2); an engine runs exactly as long as the `fire` process that started it | M7, with the installers |
| What other software holds on a graphics card | the first path has no card; the reading is vendor-specific and belongs with the probe's vendor work | M4 |
| Adopting a process that outlived Fire | Fire no longer holds its containment or its secret; it is ended, not adopted (D-F10-21, Q-F10-2) | revisited with the per-user service, M7 |
| Keeping an engine from reaching the network | it is a firewall rule, which is a machine-wide change | M4, with the helper (§10.3) |
| Continuous sampling, and metrics files | F18 owns them; M3 samples when it is asked | M7 |

**Out, always.** What a service definition says (the knowledge base). Installing the engine (F04). Deciding
which model a request goes to, and when one is loaded or unloaded (F11). What a measurement means for an
estimate (F06).

## 3. The names, once

### 3.1 Types that cross a crate boundary

All in `fire-types`. A figure the operating system did not give is absent; it is never nought.

| Type | Meaning | Unit | Absent means |
|---|---|---|---|
| `ServiceDefinition` | one service as `service.schema.json` defines it, field for field | — | an optional field of the schema that is missing; D-F10-9 says what Fire does for each |
| `ServiceId` | F01's id, `svc_<ULID>`: one registered **instance** of a definition, for one slot and one model | — | — |
| `ServiceRecord` | the instance as it was registered: `{ service_id, definition, engine, slot, model, artifact, run_id, kb_release, registered, exec { bin, args[], env{} }, ready[], proof[], stop, restart, serve, claim?, api }` | `exec.bin` relative to the state root; `args` resolved, with the port and the secret left as placeholders | `claim` absent: the definition says `memory_claim: none`, or the plan stated no memory |
| `MemoryClaim` | what the plan says the instance will hold: `[{ device, pool, bytes }]` | bytes | — |
| `ServiceState` | `registered`, `starting`, `ready`, `stopping`, `stopped`, `exited`, `degraded` (D-F10-18) | — | — |
| `ServiceStatus` | the instance now: `{ service_id, definition, engine, slot, model, state, since, pid?, port?, restarts, upstream_auth, last_exit?, load?, log }` | `restarts` counts those inside the last ten minutes | `pid`, `port` absent: no process is running |
| `PidRecord` | `{ pid, started, exe, port, fire_pid, at }`: enough to recognise a process as one Fire started | `started` is the system's own creation time of that process | — |
| `ExitReport` | how a process ended: `{ at, code?, signal?, by, phase, fixes[], log }` | `code` is the exit code as the system reports it | `code` absent: it was ended by a signal or by Fire, and no code exists; `fixes` empty: no article's signal matched |
| `StartError` | the closed list of D-F10-17 | — | — |
| `ProcessSample` | `{ at, scope, resident_bytes?, resident_peak_bytes?, private_bytes?, cpu_ms?, source{} }` (D-F10-23) | bytes; milliseconds of processor time | the system does not offer that counter, or refused it |
| `LoadSample` | `{ at, window_ms, logical_processors, cpu_busy_percent?, cpu_other_percent?, memory_total_bytes?, memory_available_bytes? }` (D-F10-24) | per cent of the time of all logical processors together, 0 to 100; bytes | the counter could not be read, or the window was too short to mean anything |
| `LoadReport` | one start, measured: `{ service_id, spawned, ready_at, load_ms, proof_ms?, before, during, process, available_before_bytes?, available_after_bytes? }` (D-F10-25) | milliseconds; bytes | `proof_ms` absent: the definition has no proof |

One type here is **not** in `fire-types`, because it is not a document: `Upstream`, where the router reaches
an instance — a loopback address, a port, and the secret to present when the definition takes one. It holds
F01's `SecretValue`, is `fire-engines`' own, and is never serialised.

### 3.2 Who writes what, who reads it, and where the bytes are

| Document | Bytes live in | Written by | Read by | Served |
|---|---|---|---|---|
| the service definition | `kb/releases/<n>/index/services.json` | F03, when a release is verified | F04, to resolve it; this crate, for its type | never rewritten |
| `ServiceRecord` | `services/<service_id>/service.json` | this crate at `register`, once; never rewritten | this crate at every start; F11 (`api`, `serve`); F12 | the file's bytes, untouched |
| `PidRecord` | `services/<service_id>/pid.json` | this crate after a spawn; removed at stop | this crate, when it opens (D-F10-21) | never |
| the per-start secret | memory; and a file under the instance's folder only when the definition asks for one | this crate | the engine; F11 through `Upstream` | never; never journalled; registered with the redactor |
| the engine's output | `services/<service_id>/logs/engine.log` and its rotations | this crate, through the redactor | a person; F12 later; this crate for D-F10-17's signals | redacted when written |
| `ServiceStatus` | memory | this crate | F11's registry, F12's `services` resource, F09's events | built when asked |
| `LoadReport` | the `result` line of the `start` action, `outputs.load`; and memory | this crate returns it; F04 writes the line | F06, to write result rows; F09 | the journal line, untouched |
| `ProcessSample`, `LoadSample` | returned by a call | this crate | F06 | — |

### 3.3 What a service definition's optional fields mean when absent

The schema leaves these optional. Each is a request to the knowledge base to require it (`KR-11`); until then:

| Field | When absent |
|---|---|
| `ready[].timeout_s` | the bound `ready_timeout_default` of D-F10-27, and the status says the definition stated none |
| `stop.grace_s` | the bound `stop_grace_default`; never "no grace" |
| `restart.max_in_10_min`, with `policy: on-failure` | no restart is made, as if the policy were `never`: an unstated limit is not "unlimited" |
| `proof` | the start is ready after `ready` alone, and `ServiceStatus` says the instance was never proven |
| `memory_claim` | as `none`: nothing is checked before the start, and the status says so |
| `hardening` | shown as "not stated" in the preview; see D-F10-10 for the one value that is refused |

## 4. Decisions

### What the milestone was given

**D-F10-1 — The engine's server is a child process Fire owns.** It is bound to the loopback address, on a port
Fire chooses, with the arguments the recipe gives — **the number of sequences served at once among them,
because the engine of the first path defaults to four that share one context, while a plan is for one**. It is
checked for health, its output is captured under the state root, it is stopped through the handle Fire got
when it started it and never by a name, and it is not left running after `fire` exits, unless the user asked
for a service — and services are not built before M4. *Reason:* a process Fire did not contain is a process
Fire cannot promise to end, and a process started with its own defaults is not the plan a person approved.

**D-F10-2 — The first load is measured, and a measurement replaces a proposal.** Every speed Fire shows today
rests on a prior marked `proposal`, and the engine's working buffer is a proposal of half a gibibyte whose own
note says the first recorded load replaces it. So every start produces a `LoadReport` (D-F10-25): what the
process holds, how long the load took, and what the machine was doing. F06 owns the benchmark and the result
row; this spec defines what F06 is given, and takes no decision about what the figures mean. *Reason:* an
unmeasured number lands hardest on the smallest machine — it is what keeps an eight-gibibyte laptop from being
offered anything.

**D-F10-3 — A measurement taken on a busy machine is evidence of the load.** On the machine of the first path
one plan's estimated speed moved twenty-five-fold with what else the machine was doing. So nothing in this
crate returns a figure about a process without a `LoadSample` beside it, and what counts as "busy" is not
decided here: the sample states percentages and bytes, and the thresholds are knowledge-base data (`KR-12`).
*Reason:* a row that does not say how busy the machine was will be read as a fact about the hardware.

### The crate

**D-F10-4 — One crate, and only the holder of the lock supervises.** `fire-engines` is synchronous and has no
runtime. `Supervisor::open` takes the state root and a reference to the held single-writer lock (D-F01-15), so
a process that has not taken the lock cannot start, stop or register anything, and there is at most one
supervisor per state root. In M3 that process is the one-shot `fire setup` for the length of its run, or
`fire serve` for as long as it serves.

**D-F10-5 — One launcher.** Every program Fire starts that came from an artifact — an engine's server, a
recipe's `run` step, and from M3 the local brain's sidecar — is started by `fire_engines::launch`. The
launcher takes a `VerifiedProgram`, which can be made only by checking a file against an unpack manifest
(D-F04-33): a path is not enough to start something. Two places of the workspace start a program of the
operating system itself and stay as they are: the probe's readers on macOS and the sign-in's opening of the
browser. A test over the workspace's sources holds that list closed (A-F10-2): a third use of the standard
library's process type fails it, and so does the brain's own once it has moved (`AR-F07-1`).

**D-F10-6 — No engine knowledge in code.** The crate's sources hold no engine name, no option string, no route,
no port number, and no pattern for anything a program prints. A test reads them (A-F10-3).

**D-F10-7 — Calls to the operating system are in one module, each with its reason.** Containment, the creation
time of a process, its memory counters and the exclusive-use socket option have no safe interface in the
standard library. The workspace denies unsafe code; this crate allows it in the module `os` only, as the probe
does in its own (F01, Q-F01-9), and nothing above that module sees a handle or a pointer.

### The definition and the instance

**D-F10-8 — A definition is the knowledge base's; an instance is Fire's.** A recipe names a service by the
definition's slug. Registering makes an instance with a new `ServiceId`, bound to one slot, one model file and
the run that registered it. Two instances of one definition can exist: the same engine serving two models.
Every interface of this crate takes a `ServiceId`; the definition's slug is a `KbRef` and appears only inside a
`ServiceRecord`. F01's `UndoAction::Service` carries the instance's id.

**D-F10-9 — The definition follows the signed schema, and M3 starts only `managed` ones.** The type requires
what `service.schema.json` requires and refuses a field it does not name. A definition whose lifecycle is
`external` is registered by nobody in M3: F04 does not offer a recipe that would (`STEP_KIND_NOT_BUILT`), and a
direct call is `LIFECYCLE_NOT_BUILT`.

**D-F10-10 — What is launched, exactly.**

- *The program:* `exec.bin`, resolved by F04 to a path under the state root, and checked against its unpack
  manifest immediately before every start (`MANIFEST_MISMATCH`).
- *The arguments:* the array F04 resolved (D-F04-13), with two placeholders filled in at this moment and at no
  other: the port (D-F10-12) and, where the definition asks for it, the per-start secret (D-F10-13). The array
  is handed to the system as an array.
- *The environment:* built from nothing, never inherited. It holds a short, closed set of names each system
  needs for a program to run at all; the home, cache, configuration and temporary folders pointed **into the
  instance's own folder**, so that what a program caches is under the state root and goes when the instance
  does; and the definition's own `env`. A definition may not set a name that changes what code a process loads
  or where it finds programs (`ENV_RESERVED`). No proxy setting, no credential and nothing of the user's shell
  reaches the child.
- *The working folder:* the instance's folder. *Input:* none. *Output:* D-F10-22.
- *Hardening:* the definition's `hardening` is shown in the preview as the knowledge base states it. A
  `managed` definition that states `self_update: on` is refused (`HARDENING_REFUSED`): an engine that replaces
  its own files is no longer the artifact that was pinned, and the next start would refuse it anyway.

### The start

A start is these steps in this order; the first that fails is the answer, and what was started is ended
before the answer is given.

| Order | Step | Decision |
|---|---|---|
| 1 | the program matches its manifest | D-F10-10 |
| 1a | the plan's device is mapped to the engine's selector, when the record names one | D-F10-63 |
| 2 | the machine's load is sampled, for the report | D-F10-25 |
| 3 | the claim fits what is free now | D-F10-14 |
| 4 | a port and a secret are chosen | D-F10-12, D-F10-13, D-F10-110 |
| 5 | the process is created, already contained | D-F10-11 |
| 6 | `pid.json` is written | D-F10-21 |
| 7 | ready, while the process is watched | D-F10-15 |
| 8 | the port answers on the loopback address only | D-F10-16 |
| 9 | the proof | D-F10-15 |
| 10 | the report is completed; the state is `ready` | D-F10-25 |

**D-F10-11 — A child is contained when it is created, and everything it starts is contained with it.**

- *Windows:* the process is created inside a job object that ends its members when its last handle closes,
  and from which a member cannot break away. Fire holds the only handle. When Fire's process ends — for any
  reason, a kill included — the system closes the handle and ends the engine and anything the engine started.
- *Linux:* the process is created in a session and group of its own and asks the kernel, before it runs the
  engine's program, to be sent the kill signal when its parent ends; a signal to the group reaches what it
  started. A program that leaves its group on purpose is outside this, and the spec says so.
- *macOS:* a group of its own. The system has no signal for a parent's end, so an engine survives a **hard
  kill of Fire** until the next `fire` command opens the supervisor and ends it (D-F10-21). Every end Fire can
  observe — a normal exit, an interrupt, a terminal that closes — stops its children first (Q-F10-1).

The process is never created first and contained afterwards: between the two it could start something that
escapes.

**D-F10-12 — The port is Fire's choice, on the loopback address.** Fire asks the system for a free port on
`127.0.0.1`, closes that socket and gives the number to the engine through the `port` reference of its
arguments; a definition with no such reference cannot be started (`PORT_NOT_TAKEN`), because Fire would not
know where the engine listens. Between the two moments another program can take the port. So when a process
ends before it is ready and Fire then finds the port held by someone else, the start is made again on another
port, at most `port_attempts` times, and the journal says so; this is not reported as a failure of the engine.
An end for any other reason is not retried here: masking a crash as a port problem would hide the crash. The
port is in `pid.json` and in `ServiceStatus` for the admin, and nowhere a client of the endpoint can see it.

**D-F10-13 — A secret per start, where the engine can take one.** An engine's port is reachable by every
program on the machine and, through a browser, by any page that guesses the number; the engine has none of
the checks Fire's own listener has (F12, §3). So where a definition says how its server takes a credential,
Fire makes 256 random bits for each start, hands them to the engine the way the definition says — an
environment value, or a file under the instance's folder readable only by its owner — and the router presents
them on every request. The secret is never an argument (another user can read a process's arguments), never in
`service.json`, never in a journal, and is registered with the redactor. A definition that takes no credential
is started without one; `ServiceStatus.upstream_auth` is then `none` and the preview says that the engine's
port is open to local programs (Q-F10-4, `KR-10`).

**D-F10-14 — The plan's claim is checked against the machine as it is now.** A plan was made against free
memory at one moment; a start happens at another. Before the process is created, the bytes the plan claims in
system memory are compared with what the system says is available now — read by the same function the probe
uses, so that "available" has one meaning (`AR-F02-1`). Less than the claim is `MEMORY_NOT_AVAILABLE`, with
both figures, and no process is created: loading anyway is how a shared machine starts to swap. A figure the
system did not give is not treated as enough or as too little: the start goes on and the report says the view
was unknown. A claim on a graphics card is not checked in M3 (§2), and the status says so.

**D-F10-15 — Ready is waited for while the process is watched, and a start is proven.** Each `ready` probe of
the definition is asked on the loopback address, with the secret, until its expectation holds or its time is
up (`READY_TIMEOUT`). Between two askings the process is looked at: one that has ended ends the wait at that
moment (`EXITED_BEFORE_READY`), not at the timeout. A refused connection is "not yet". When every `ready`
probe holds, each `proof` probe is made once — a real request, whose body is a file of the release — and one
that does not hold is `PROOF_FAILED`. The proof is made on **every** start, not only inside a run: a server
restarted at three in the morning is as able to load and answer nonsense as one started during setup.

**D-F10-16 — That the engine listens on the loopback address only is verified, not trusted.** The address an
engine binds is one of its arguments, written by a recipe's author. After readiness Fire tries to reach the
same port on the machine's own non-loopback address. A connection that opens is `NOT_LOOPBACK`: the process is
ended and the start fails. A machine with no such address passes with a note. The check sees one address and
not every interface, and the spec says so; it catches the common mistake, a server bound to every address.

**D-F10-17 — Why a start fails.** `StartError` is closed; each code has one sentence. They end a command with
exit code 50 `engine_start_failed` (D-F04-40) and the code as `reason` — except the two names F04 uses too,
`MANIFEST_MISMATCH` and `CANCELLED`, which keep the exit code they have everywhere (D-F04-42, D-F10-29).

| Code | When |
|---|---|
| `LIFECYCLE_NOT_BUILT`, `HARDENING_REFUSED`, `ENV_RESERVED`, `PORT_NOT_TAKEN` | the definition cannot be started by this build |
| `MANIFEST_MISMATCH` | the program is not the one that was unpacked |
| `MEMORY_NOT_AVAILABLE` | the claim exceeds what is free now |
| `SPAWN_REFUSED` | the system would not create the process; the system's own code is carried, and nothing is worked around |
| `PORT_UNAVAILABLE` | every attempt found its port taken by someone else |
| `EXITED_BEFORE_READY` | the process ended while loading; carries an `ExitReport` |
| `READY_TIMEOUT`, `PROOF_FAILED`, `NOT_LOOPBACK` | it ran and was not usable; the process was ended |
| `DEVICE_NOT_FOUND` | the device the plan was made for is not among those the machine lists now (D-F10-63); no process was created |
| `CANCELLED` | the caller's cancel flag was set |

An `ExitReport` carries the exit code or the signal as the system gave it, and `fixes`: the ids of the
release's troubleshooting articles that apply to this machine and whose declared signal — an exit code, or a
pattern over the last part of the captured output, matched by F03's bounded matcher — matched. That a process
ran out of memory is therefore the knowledge base's sentence, with the article's id; this crate holds no
pattern for it. The recipe's declared alternatives are what F09 can do next (D-F04-29).

### Running and stopping

**D-F10-18 — The states are closed, and so are the moves.**

| State | Means | May move to |
|---|---|---|
| `registered` | the record exists; nothing has been started | `starting` |
| `starting` | a process exists and is not ready | `ready`, `exited`, `stopping` |
| `ready` | ready and proven; requests may be routed to it | `exited`, `stopping` |
| `stopping` | Fire is ending it | `stopped` |
| `stopped` | ended because Fire was asked to | `starting` |
| `exited` | ended by itself, or failed to start; carries the report | `starting`; `degraded`, when that end was as many as its limit allows (D-F10-44) |
| `degraded` | ended by itself more often than its limit allows; not started again until asked | `starting`, on an explicit request, which clears the count |

A move that is not in the table is refused and changes nothing. A test walks every pair (A-F10-9).
Unregistering is allowed from `registered`, `stopped`, `exited` and `degraded`.

**D-F10-19 — Restarts are the definition's, they are counted, and a run never restarts.** While `fire serve`
serves, an instance that ends by itself is started again when its definition says `on-failure`, after a pause
that doubles from `restart_pause` up to `restart_pause_max`, and only while fewer than `max_in_10_min` such
ends lie inside the last ten minutes. One more is `degraded`: no further start, the reason in the status, and
exit code 52 for a command that asks. Inside a run — from `EXECUTE` to `PUBLISH` — nothing is restarted by
this crate: an engine that dies during a benchmark must fail that measurement, and what follows is the
recipe's alternative and F09's decision, not a silent second start.

**D-F10-20 — A stop is asked for, waited for, and then made certain.** In order: the state becomes `stopping`;
the process is asked to end — on Linux and macOS with the signal the definition names, sent to its group; on
Windows with the console's break event where one can be delivered, and otherwise not at all; Fire waits the
definition's `grace_s`; then everything in the containment is ended, whether or not the asking worked; Fire
waits until the system reports the process gone, at most `kill_wait`; `pid.json` and the secret's file are
removed; the state becomes `stopped`. Fire stops what it holds a handle to. It never looks a process up by
name, by port or by window, and has no code path that could end a process it did not start.

**D-F10-21 — When Fire ends, its engines end; and when Fire could not see itself end, the next Fire cleans
up.** Dropping the supervisor, an interrupt, a termination signal and a closing console all run D-F10-20 for
every instance before the process exits. A hard kill is covered by the containment on Windows and Linux
(D-F10-11). For the rest there is `pid.json`: when a supervisor opens, for every record it reads the system's
view of that process id. Only if a process exists **and** its creation time equals the recorded one **and**
its program is the recorded file under this state root is it one Fire started; it is then ended, because Fire
no longer holds its containment or its secret. On any mismatch the record is stale — the id was reused by
something else — and is removed without touching any process. `pid.json` is written after the process exists,
since the id is not known before; on Windows and Linux the containment covers the instant between the two.

**D-F10-22 — Output is captured, bounded, redacted and never trusted.** Standard output and standard error go,
line by line as they arrive, through F01's redactor at its identity level into
`services/<service_id>/logs/engine.log`. A line longer than `log_line_bytes` is cut; the file rotates at
`log_rotate_bytes` and `log_files` are kept. What Fire itself did to the instance, with each reason, is in
`supervisor.log` beside it. Nothing this crate decides is read out of an engine's output, except the match of
D-F10-17, whose result is the id of an article the release carries. The output is never put into a prompt by
this crate.

### Measuring

**D-F10-23 — `ProcessSample`: what a process holds, with the counter each figure came from.**

| Field | Meaning |
|---|---|
| `resident_bytes` | memory of the process that is in physical memory now, pages backed by a file included |
| `resident_peak_bytes` | the highest value of the above the system recorded since the process started |
| `private_bytes` | memory only this process holds — not backed by a file and not shared |
| `cpu_ms` | processor time the process has used since it started, all threads together |
| `scope` | `process`: the engine's own process. `tree`: it and everything it started. Stated because the systems differ in which they can report |
| `source` | per field, the name of the system counter it was read from |

A model's weights are usually mapped from their file, so they are in `resident_bytes` and not in
`private_bytes`; `private_bytes` is therefore close to what an engine holds beyond its weights, which is the
figure the buffers proposal stands in for. **The systems do not count alike** — one counts private memory that
was written to disk, another only what is resident — so two samples are comparable only where their `source`
agrees. F06 does every subtraction; this crate reports and does not interpret.

**D-F10-24 — `LoadSample`: what the machine was doing, over a stated window.**

| Field | Meaning |
|---|---|
| `window_ms` | the length of time the sample covers. A window shorter than `load_window_min` gives no percentages |
| `logical_processors` | how many the percentages are of |
| `cpu_busy_percent` | the share of all logical processors' time that was not idle, by every program on the machine, the engine included |
| `cpu_other_percent` | the same, less the share the named instance's own processes used in that window. Absent when no instance was named or its time could not be read. Not below nought |
| `memory_available_bytes`, `memory_total_bytes` | what the system says a new program could take without pushing others out, and what is installed; the probe's own reading (`AR-F02-1`) |

A sample is taken between two marks — `load_begin(of)` and `load_end(mark)` — so that a caller can bracket
exactly the work it measures. There is no field that says "busy": whether twenty per cent is busy is a
threshold, and thresholds are knowledge-base data.

**D-F10-25 — `LoadReport`: one start, measured.** `before` is a sample of the window just before the process
is created, when the engine uses nothing, so its `cpu_busy_percent` is all other programs. `load_ms` runs from
the creation of the process to the moment the last `ready` probe held; the proof is timed apart, as
`proof_ms`. `during` brackets the load, naming the instance. `process` is taken straight after the proof.
`available_before_bytes` and `available_after_bytes` are the machine's available memory at those two moments.
The report is returned by `start`, kept in `ServiceStatus.load`, and written by F04 into the `result` line of
the `start` action, so it is on disk whether or not anything reads it that day.

### Records and bounds

**D-F10-26 — An instance's folder.** `services/<service_id>/` holds `service.json`, `pid.json` while a process
runs, `logs/`, the folders the environment points at, and the secret's file where one is asked for.
`register` creates it — one effect, whose inverse is `unregister` (D-F04-17) — and `unregister` removes it
whole after stopping anything that runs. `service.json` is written once and never rewritten; a changed
parameter is a new instance. (*Amended by D-F10-61:* a tuning that keeps another configuration of the
instance rewrites it, as an effect of the run with its inverse.)

**D-F10-27 — Limits bound the mechanism.** One value, `Limits`, with these defaults. None says anything about
an engine; each is used only where the definition is silent or to bound Fire's own waiting.

| Limit | Default |
|---|---|
| `port_attempts` | 3 |
| `ready_poll` — between two askings of a `ready` probe | 250 ms |
| `ready_ask` — how long one asking may take before the process is looked at again (D-F10-49) | 2 s |
| `probe_body_bytes` — the most of a probe's answer that is read | 1 MiB |
| `ready_timeout_default` — a probe that states no `timeout_s` | 180 s |
| `stop_grace_default` — a definition that states no `grace_s` | 10 s |
| `kill_wait` | 30 s on Windows, 5 s on Linux and macOS |
| `restart_pause`, `restart_pause_max` | 1 s, 30 s |
| `log_line_bytes`, `log_rotate_bytes`, `log_files` | 8 KiB, 8 MiB, 4 |
| `signal_scan_bytes` — how much of the output's end is matched against signals | 64 KiB |
| `load_window`, `load_window_min` | 1 s, 500 ms |

**D-F10-28 — The loopback listener with exclusive use.** `fire_engines::net::loopback_listener(port)` binds
`127.0.0.1` so that no second program can bind the same port beside it, on every system. F12 asked for this
when it recorded that the standard library cannot (Q-F12-9); F12's own listener uses it from M3.

**D-F10-29 — The shapes of the types.** §3.1 names the types; what it leaves open is fixed here.

- *What F04 hands over.* `register` takes a `ServiceSpec`: the definition, the engine, the slot, the model, the
  file, `exec`, `ready`, `proof`, `stop`, `restart`, `serve`, `claim` and `api`, with every parameter of the
  registering recipe resolved. `ServiceRecord` is that spec with the instance's id, the run, the release and the
  time beside it, as one flat document. It is the one shape the two crates hand each other.
- *A value only a start has* is not text. In `exec.args` and `exec.env` a JSON string is always text, used as it
  is; the port and the secret are written `{ "late": "{port}" }`, `{ "late": "{upstream_key}" }` and
  `{ "late": "{upstream_key_file}" }`. A parameter's value may hold a brace, so a string that merely looks like a
  reference must never be taken for one. `ServiceRef::of` is the one function that tells a definition's own
  reference from a parameter of the recipe.
  *Added by F04's model half:* a value may also be `{ "path": … }`, a place under the state root that a
  start renders as it renders `bin`, or `{ "stored": … }`, which a start refuses (F04's D-F04-45, `AR-F10-1`).
  *Asked by F04's executor, and answered:* that `register` takes the instance's id from its caller (`AR-F10-5`: D-F10-57) and that the loopback client's `ask` sees a cancel (`AR-F10-6`: D-F10-58); `AR-F10-3` and `AR-F10-4` are answered by the launcher, the supervisor and the client.
- *`serve`* is `{ context?, sequences }`: what the engine is started to serve. `context` absent: the slot has
  none.
- *`PidRecord.started`* is `{ ticks, clock }`, the count exactly as the system gave it and the clock it is of
  (`windows_filetime`, `linux_boot_ticks`, `unix_micros`). It is an identity and not a time: two readings name
  one process only when both members are equal, and nothing is converted, so nothing is lost to rounding.
- *`ExitReport.by`* is `itself` or `fire`; *`phase`* is `starting` (before ready, the proof included), `ready`
  or `stopping`.
- *`StartFailure`* is a `StartError` with what its code carries: the `ExitReport` for `EXITED_BEFORE_READY`,
  the system's own code for `SPAWN_REFUSED`, both figures for `MEMORY_NOT_AVAILABLE`. Each is absent for every
  other code.
- *The table of D-F10-18* is `ServiceState::may_move_to`, in `fire-types`, beside the list it is about; F11
  reads the same list.
- *The adapter* is typed here too (`AdapterDefinition`, following `adapter.schema.json`), because a service's
  `api` and an engine's adapter share two enumerations and must not come to list them twice.
- *Two names shared with F04.* `MANIFEST_MISMATCH` and `CANCELLED` are codes of a start and of an action. One
  name has one exit code (D-F04-42): a run that stops on them ends with 23 and 13, and D-F10-17's "exit code
  50" holds for the other eleven.
- *What the signed schema now requires.* The knowledge base took `KR-11`: `ready[].timeout_s` and
  `stop.grace_s` are required, `restart.max_in_10_min` is required with `on-failure`, and a managed definition
  states `exec`, `stop`, `restart`, `hardening` and `api`. The type follows the schema: a probe and a stop
  policy cannot be read without their bound. Of §3.3's rows, the first two can therefore not arise from a
  release that validates; the others stand.

### The launcher, the containment and the stand-in engine

Each of these narrows a decision above; where it changes one, it says which.

**D-F10-30 — On Windows the process is created by the system-call module, with the job in the creation's
attribute list.** The standard library's process type cannot pass a creation attribute on the stable
toolchain. Creating the process suspended and assigning it afterwards would leave a moment in which a kill of
Fire leaves a suspended child outside any job. So on Windows `launch` does not use the standard library's
process type at all: `os` makes the creation call itself, and the job is one of two attributes of that call.
The other names the only handles the child inherits — its empty input and its output — so no other handle of
Fire, the job's own least of all, can reach it. The process type is named in `launch` for Linux and macOS
only. *Reason:* D-F10-11's "never created first and contained afterwards", with no moment left over.
**What "an array" means there:** Windows hands a program one string, which the program splits. Every argument
is written in the encoding the system's own splitting rules undo, so a program that follows those rules
receives the array element for element; no interpreter sees the string, so `%`, `^` and `&` are ordinary
characters. A program that splits its string by rules of its own is outside this, and no engine of the first
path does.

**D-F10-31 — A check is good for one launch.** `launch` takes the `VerifiedProgram` by value and uses it up
(the plan passed a reference). A second start needs a second check, so "checked immediately before every
start" is a property of the types and not of a caller's care. On Windows the program's file is held open,
shared for reading only, from the check until the process exists: nothing can write to it or replace it in
between. Linux and macOS offer no such hold; there the check is made as late as it can be, and D-F04-33's
"what this is and is not" stands unchanged.

**D-F10-32 — The launcher takes the state root and its lock.** `launch(&StateDir, &StateLock,
VerifiedProgram, &LaunchSpec, &Limits)`. The working folder and the log are paths relative to the state root,
the program is a file under it, and the redactor is the state root's. A-F10-4 therefore holds for the launcher
as it does for the supervisor: without a held lock nothing can be started, because it does not compile.

**D-F10-33 — The environment's closed set, by name.** Copied from Fire's own environment, because they are
facts about the machine and a program cannot open a socket without the first: on Windows `SystemRoot`,
`SystemDrive`, `windir`. Given one fixed value: on Linux and macOS `PATH`, the system's own two folders —
because where it is absent some C libraries search the working folder first. The folders of §5, each made by
the launcher inside the folder the program was given. **Linux also gets the temporary folder**: A-F10-5 asks
for it on every system, and §5's row said only "the home and the three base folders"; the row is amended.
Reserved (`ENV_RESERVED`), the same on every system and compared without regard to case: `PATH`, `PATHEXT`,
`COMSPEC`, every name beginning `LD_` or `DYLD_`, and every name Fire sets itself on any system. A name that is
empty or holds `=` or a NUL is refused too. All of it is refused before a folder is made.

**D-F10-34 — A containment does not outlive its first process.** When the launched program is seen to have
ended by itself, everything it started is ended at that moment, on every system. *Reason:* an engine whose
server has died is `exited`, and a `run` step whose program has returned is over; what either left running
would be a process nothing is watching.

**D-F10-35 — A grace is for a process that was asked.** D-F10-20 says Fire asks and then waits `grace_s`.
Where no asking can be delivered — Windows when the child does not share a console with Fire, and the `kill`
signal on any system — the wait is skipped and the certain end is made at once. *Reason:* a process that was
not told has nothing to do with the time, and ten seconds per stop would be paid by the person waiting.

**D-F10-36 — On Linux and macOS a group is signalled only while its leader is uncollected.** A process id is
the system's to give out again once its process has been waited for, and a signal to a group names the group
by its leader's id. So the launcher looks whether the child has ended without collecting it, signals the
group, and collects last. Until then the id is the child's own. On Windows the same holds through the handle:
while it is open the id is not given out again. *Reason:* D-F10-20's "no code path that could end a process it
did not start" has to hold for an id that was reused, too.

**D-F10-37 — What the launcher says of an end.** `Exit { at, code?, signal?, by }`. `code` is the program's
own exit code — on Windows the unsigned 32-bit value, which is why the type is 64 bits wide — and is absent
when Fire ended the process for certain, because the code the system then records is Fire's and not the
program's. `by` is `fire` when this handle asked or ended it. `Exit::into_report` adds what only a caller
knows — the phase, the log's path, the matched articles — and gives an `ExitReport`.

**D-F10-38 — The launcher's capture is the bounded one.** One file; the first half of `keep_bytes` is written
as it arrives, the last half is held in memory and written when the output ends, and one line between them
says how many bytes were dropped (D-F04-39's `log_bytes`). A line longer than `log_line_bytes` is cut and
counted, not marked. A second launch into the same file adds to it. Rotation and `supervisor.log` (D-F10-22)
extend this module.
*What is lost on a hard kill of Fire:* the last half, which was still in memory.

**D-F10-39 — The stand-in engine is a crate of its own, with a library and a program.**
`fire-standin-engine`, no dependency, never shipped: it may appear in `[dev-dependencies]` and nowhere else,
and a test holds that. A test of another crate cannot be handed the path of this crate's program by the build,
so `fire_standin_engine::binary()` asks the build tool for it, building it when it is not built. It ends by
itself after ten minutes whatever it was told, so that a test that fails to end it leaves nothing behind for
long. To ignore a request to end it needs one call the standard library does not offer; that call is in its
own small module with its reason, under the same rule as `os`.

*Amended (M4).* A test that starts the stand-in engine itself — not through the
supervisor, which chooses its ports as D-F10-12 says — starts it with `fire_standin_engine::Listening`: the
program is told `--port 0`, binds a port the system chooses and keeps it, and writes the line
`standin: listening on port <n>`; the test waits for that line, an event, bounded by `LISTEN_WITHIN`, and never
polls with a pause. *Reason:* a test that chooses a port by binding it, gives it up, hands its number to the
program and asks the ready route until it answers leaves a window: between the giving up and the program's bind
another process can take the port, and the tests of the router, the server's endpoint and the benchmark use one
credential, so the ready route could be answered by **another test's** stand-in engine — one told to close before
it answers (two router tests are), or one that test then ends. Either makes the router's loopback `begin` or
`head` fail, which it reports as `UpstreamClosed`, a 502. Every read a test makes of the stand-in's answer is
bounded too, so that a stand-in that never answers fails its test instead of hanging it.

**D-F10-40 — Two things the Linux containment does not do, said plainly.** The parent-death request names the
**thread** that started the child: when that thread ends the child is ended, even if Fire lives on, so the
supervisor starts its children from a thread that lives as long as it does. And a hard kill of Fire ends the
engine's own process only: the kernel signals the child, not the child's group, so a process the engine
started lives on until it notices. Every end Fire can observe signals the whole group.

### The supervisor

**D-F10-41 — The loopback client has no TLS stack behind it.** `fire-net` gains `loopback` (`AR-F03-4`): one
request to `127.0.0.1` and a port, with no name to resolve, no proxy, no redirect followed, a bounded read and
an end to every wait. The crate's HTTPS client becomes its default feature `https`; `fire-engines` takes
`fire-net` with that feature off. *Reason:* the TLS stack compiles C for its target, which a machine without
that target's compiler cannot do, and the crate that starts programs must be checked for Linux and macOS on
the machine it is written on (A-F10-21).

**D-F10-42 — The release reaches the supervisor through a door, not a dependency.** `Supervisor::open(&StateDir,
&StateLock, &dyn ReleaseFiles, Purpose, Limits)`. `ReleaseFiles` has two questions: the bytes of a file of a
release, which is the body of a probe; and the ids of the troubleshooting articles whose signal matches an
exit code or the end of the output, whose default answer is "none". Whoever opens a supervisor holds the
verified release and answers through F03's reader. This crate reads no release and has no pattern of its own
(D-F10-6); when F03 gives the matcher (`AR-F03-3`) the caller's answer carries it, and nothing here changes.

**D-F10-43 — The supervisor has no thread.** An instance that ends by itself is seen, and started again where
its definition says so, when `tend()` is called; `status` and `list` call it first. A restart made by `tend`
waits for readiness like any start, so the caller's thread is busy for that long. *Reason:* a thread would
need the lock for longer than the caller holds it, and on Linux a child is ended with the thread that started
it (D-F10-40): one thread, the caller's, is the one that can be reasoned about.

**D-F10-44 — `degraded` can be reached, and the limit says which end it is.** The table of D-F10-18 had no
move into `degraded`. Every end by itself is `exited` first; `exited` may now move to `degraded`, and nothing
else may. An instance is started again while the ends by itself inside the last ten minutes are **fewer than**
`max_in_10_min`; the end that makes them as many is `degraded` (A-F10-13, E6). A restart whose start fails is
one more end against the same limit. The description of `max_in_10_min` in `fire-types` said "how many ends are
restarted", which is one more than that; it is amended, and the schemas are regenerated. An explicit start of
a `degraded` instance clears the count.

**D-F10-45 — What `register` refuses, and what it cannot.** Before a folder exists: a reserved environment
name (`ENV_RESERVED`); no `{port}` among the arguments and environment values (`PORT_NOT_TAKEN`); and, with no
code in the closed list because a resolved instance should never show them, an artifact that was not turned
into a path (`AR-F10-1`), the secret as an argument, a path that leaves the state root, a probe whose
expectation still names a parameter, and no `ready` probe. **`LIFECYCLE_NOT_BUILT` and `HARDENING_REFUSED` are
not raised by this crate:** a `ServiceSpec` carries neither the lifecycle nor the hardening of its definition,
so F04's resolve, which has the definition, is where they are refused.

**D-F10-46 — A path under the state root is rendered at a start, and an artifact is refused (`AR-F10-1`).** A
`ResolvedValue::Path` becomes this machine's absolute path with its own separators at the moment the process
is created, exactly as `exec.bin` does, and is never written into the record. A `ResolvedValue::Stored` is
refused at `register` and again at a start. **What a `path` may be (`AR-F10-2`):** any path relative to the
state root — no `..`, no absolute path, no drive — whatever its first folder is. A recipe's root is one such,
and `store/`, where the store keeps a verified model's file, is another; `register` and `start` accept both
alike, and neither asks whether the file is there: an engine that cannot open its model says so itself, and
that is `EXITED_BEFORE_READY` with its output.

**D-F10-47 — The secret, exactly.** Thirty-two bytes from the system's random source, written as sixty-four
hexadecimal characters, made anew for every start. It exists when the definition hands one to the engine or
says requests present one. It reaches the engine as an environment value, or as the file `upstream.key` in the
instance's folder (a definition may state another form of that file, D-F10-142), written through F01's atomic writer as readable by its owner only; never as an argument,
which `register` refuses. It is known to the redactor the engine's output goes through before the process
exists. `Upstream` carries it only when the definition's `api.auth` says requests present it.
**A known limit on Windows.** "Readable by its owner only" is the file's mode on Linux and macOS (`0600`,
from its creation). On Windows F01's writer changes nothing yet: `upstream.key` has the access list of its
folder, which under a user's profile is the user, the system and the administrators (F01 §4). An explicit
owner-only access list is not built yet; until it is, a definition that takes its secret as
a file is no better protected on Windows than the state root itself, and one that takes it as an environment
value does not touch the disk at all.

**D-F10-48 — A program's manifest is the nearest one above it.** `exec.bin` is a path under the state root;
the folder it was unpacked into is the nearest folder above it that holds `.fire-manifest.json`. Whatever the
check then finds — a file that is not listed, not marked as a program, changed, or no manifest at all — is
`MANIFEST_MISMATCH`.

**D-F10-49 — One asking of a readiness probe is short.** A connection is given `ready_poll` to open and the
whole asking `ready_ask`; then the process is looked at again. *Reason, found by a test:* a port taken by
another program that accepts connections and never answers kept an engine that had already ended from being
noticed until the probe's whole time was up. And on Windows a closed port is not refused at once — the system
tries again for about two seconds — so without the short connection time every "not yet" would cost two
seconds. A proof is asked once, with its whole time.

**D-F10-50 — The machine's other address is found through its own name.** The check of D-F10-16 needs one
address of the machine that is not the loopback one. It is taken from the machine's own name, which the system
answers without a socket that could be asked to receive anything — binding one to find the address could raise
a firewall prompt. A machine whose name leads to no such address passes, and `Started.loopback_checked` says
that the check was not made.

**D-F10-51 — A sample is of the engine's own process on every system.** §5 said `tree` on Windows, from the
job. The job gives processor time for the tree and not the working set, so the figures of one sample would
have had two scopes; the sample is `process` everywhere, and the row is amended. On macOS only the resident
size is read, and the machine's processor time is not, so a load sample there has no percentages: absent, not
nought.

**D-F10-52 — The reconciliation, per system.** On Windows the process is opened by its recorded id and the
three checks and the end are made through that one handle, which names the process for good. On Linux and
macOS the checks and the signal to the process's group are separate calls, with nothing between them the
system offers to close. A process that was told to end and is not reported gone keeps its record, so the next
supervisor looks again; every other finding removes the record, and the secret's file with it. A record whose
program is not a file under this state root names nothing Fire started from it, and nothing is touched: the
path must be relative to the state root, the file must be there, and — **followed through every link** — it
must still be under the state root's own real path. The systems compare programs by the files they really
are, so without the last a link inside the state root that leads out of it would make a program outside it
count as Fire's.

**D-F10-53 — Stopping what does not run changes nothing, and a start that fails is `exited`.** `stop` on an
instance with no process is not an error and makes no move. A start that fails at any step — before a process
existed or after — leaves the instance `exited`, with how the process ended where there was one.

After a forced stop, Windows can report the parent gone while its job is still draining. Check
both under the same bounded wait, pausing between checks. If a stop cannot be confirmed, retain
the handle, the running record and the memory claim in `stopping`. A further stop or tuning
restart may finish that stop without entering `stopping` twice. After Windows accepts the
termination request, a retry resumes waiting. It must not report Fire's termination code as
an exit code from the engine. Observing the late exit completes
the requested stop as `stopped`. It counts as neither a crash nor an automatic restart. Never
start a replacement before the previous instance has been confirmed gone.

- **A-F10-61** With a stand-in runtime that refuses to confirm a stop, the trial cannot start
  another engine. A retry succeeds once stopping works. In a separate run, a late exit observed by
  the supervisor finishes the stop, records the stopping phase and permits a fresh start.
  Simulate a Windows job whose main process has exited but whose last member is still present.
  The wait must require both observations, including when the deadline has already arrived.
  A retry keeps the original observation of whether the parent had already exited.

**D-F10-54 — How output is kept is the launch's choice.** `LaunchSpec.keep_bytes` becomes `capture`: `Bounded
{ keep_bytes }` for a `run` step (D-F10-38) or `Rotating { rotate_bytes, files }` for an engine. A rotating log
is `engine.log`, then `engine.log.1` and so on; `files` are kept in all, the one being written included.
`supervisor.log` beside it has one line for each thing Fire did to the instance.

**D-F10-55 — The exclusive listener.** On Windows `loopback_listener` sets the system's exclusive option
before the bind. On Linux and macOS the system refuses a second bind of one address and port as it is, the
reuse option included, so the standard library's listener is the exclusive one. A control test that expected a
plain listener on this Windows machine to be taken over by a second socket asking to reuse the port found that
it was not; the exclusive option is kept, because the system documents cases in which it is.

**D-F10-56 — One reading of memory, with one exception said plainly (`AR-F02-1`).**
`fire_probe::system_memory()` gives installed and available memory; the probe's Windows and Linux readers take
both from it, and so does every start. On macOS the probe reads installed memory from the system's own command
and states no available memory; the function gives the same installed figure from the system interface and,
like the probe, no available one — so a claim is not checked there, and the report says the view was unknown.

**D-F10-57 — An instance's id can exist before the instance (`AR-F10-5`).** `Supervisor::reserve()` gives a
new id and touches nothing: no folder, no record, no instance. `register_as(id, spec, run, release)` makes the
instance under that id, and is refused with nothing changed (`NotRegistrable`) when an instance already has
it. `register(spec, run, release)` is the two in one call and behaves as before. `unregister(id)` of an id
nobody has — reserved and never registered, or already removed — succeeds and changes nothing. So a caller
that has to write down what it is about to do, with its inverse, before it does it (F04, D-F04-59) can: the
id is in its record first, and the inverse tolerates an effect that never happened.

**D-F10-58 — The loopback client's `ask` can be given up (`AR-F10-6`).** `fire_net::loopback::ask_unless(port,
request, limits, cancel)` is `ask` with the caller's cancel flag: looked at before the connection is opened
and at least every `CANCEL_POLL` (100 ms) while the answer is waited for; a set flag is
`LoopbackError::Cancelled`, which is neither a timeout nor an answer. `begin`, `head` and `read` take the wait
of one call each, and a caller with a flag looks at it between two calls: they need no such form.

**D-F10-59 — Being asked to end is a flag, and the stop is in order (D-F10-21).**
`fire_engines::interrupt::watch()` registers the system's handler and returns a flag. On Linux and macOS the
handler is a signal handler for the interrupt, the termination signal and a hang-up, and its whole body is one
store to an atomic. On Windows it is the console's handler — called by the system on a thread of its own, for
an interrupt, a break, a closing console, a logoff and a shutdown — which sets the flag and, for the three
after which the system ends the program as soon as the handler returns, waits up to four seconds for
`interrupt::finished()`. Whoever holds the supervisor reads the flag on its own thread and calls `shutdown()`
there: each engine is asked to end, given its grace, and ended for certain (D-F10-20). The same flag is the
cancel of a start that is in progress. `interrupt::ask(&child)` asks a child the caller started to end the way
the system would — a break event to the group it leads, or the termination signal — and takes the handle, not
a number. The `unsafe` of all this is in `os/windows.rs` and `os/unix.rs`, each use with its reason; a test
holds that the signal handler's body is that one store and that no other file registers a handler.

**D-F10-60 — The one reading of the machine's load also serves a probe.** `fire_engines::MachineLoad` is
D-F10-24's reading over a window of this program's own work, with this program as the named instance:
`cpu_other_percent` is every other program's share. It is what a probe is handed so that its measurements
carry their load (F02, D-F02-35). A window shorter than `load_window_min` is lengthened to it before it is
ended. This program's own processor time is read in `os`, as an engine's is.

**D-F10-61 — A tuning starts an instance in another configuration of itself, and the one it keeps
replaces the record** (F06 D-F06-41; D-F10-26 amended). Two calls serve `TUNE`, both refused
with nothing changed when the specification is not of the instance's own definition, engine, slot, model
and file, or could not be registered (`check_spec`): a tuning varies how an instance is started, never what
it is.

- `Supervisor::restart_as(id, spec, cancel)` stops the instance and starts it **once** from `spec` in place
  of its record — the ten steps, its readiness and its proof included, its load measured. The record is not
  changed: the next start is from it again. A process of such a start that outlives its Fire is a process of
  the instance, and the reconciliation of D-F10-21 ends it as any other.
- `Supervisor::retune(id, spec)` stops the instance and writes `service.json` again, whole and atomically,
  with the same id, run, release and registration time and the new specification; the in-memory record
  follows. The caller has written down what the record held, with its inverse, first: a run replaces it as
  the built-in `tune/keep`, whose undo record `restore_file` puts the registered document back (F04,
  D-F04-70). An instance whose folder is gone has no record to put back, and that inverse then changes
  nothing.

*D-F10-26 amended:* `service.json` is written by `register`, and rewritten only by a tuning that keeps
another configuration of the instance. A changed parameter of a **plan** — a declared retry — is still a new
instance (F04, D-F04-67); the configuration a tuning kept is the same instance, tuned, so `active.json`
keeps naming it and `fire serve` starts it as it was measured.

## 5. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Containment | a job object the process is created in; ends with its last handle | a session and group; the kernel's parent-death signal | a group |
| Fire is killed hard | the engine ends at once | the engine ends at once | the engine lives until the next `fire` command ends it |
| Asking a process to end | the console's break event where it can be delivered; otherwise only the certain end | the definition's signal, to the group | the same |
| The certain end | the job is ended | the kill signal, to the group | the same |
| Recognising a process as Fire's | id, creation time, program path | id, start time from the process table, program path | id, start time, program path |
| `resident_bytes`, `private_bytes` | the working set; the private commit | resident set; resident anonymous memory | resident size; the physical footprint |
| `scope` of a sample | `process` (D-F10-51) | `process` | `process` |
| Folders the environment points into the instance | the profile, the two application-data folders, the two temporary ones | the home, the three base folders and the temporary folder (D-F10-33) | the home and the temporary folder |
| A program the system will not start | `SPAWN_REFUSED` with the system's code | the same | the same; a quarantined program is not un-quarantined (Q-F04-8) |

Nothing differs between x86-64 and ARM64. **Not on a platform, on purpose:** on macOS an engine is not ended at
the instant Fire is killed hard, because the system offers nothing to build that on without a second process
(Q-F10-1).

## 6. Acceptance criteria

Every criterion is a test. "The stand-in engine" is the small program of this workspace that listens where it
is told and can be told to fail in each way; it is never shipped.

- **A-F10-1** The contract points of `ServiceDefinition` agree with `service.schema.json`
  (`FIRE_KB_SCHEMA_DIR`) and with the type's generated schema; an unknown field is refused.
- **A-F10-2** The shipped sources of the workspace name the standard library's process type in
  `fire_engines::launch` and in the closed list of D-F10-5, and nowhere else. Asserted by a test that reads
  the sources; the list is in the test, with the reason for each entry.
- **A-F10-3** The sources of `fire-engines` hold no engine name, no option string, no route, no port number
  and no pattern over a program's output; unsafe code appears in the module `os` only.
- **A-F10-4** Without a held lock nothing can be registered, started or stopped: it does not compile.
- **A-F10-5** The stand-in engine's process is started with exactly the argument array of its record plus the
  port; its environment holds none of the test's own variables — a proxy setting and a marker variable set in
  the test are both absent — and its home, cache and temporary folders are inside the instance's folder.
- **A-F10-6** A definition that sets a reserved environment name, states `self_update: on`, or has no `port`
  reference is refused before any process exists.
- **A-F10-7** After a start, one port is listening for the instance; it accepts a connection on `127.0.0.1`
  and refuses one on the machine's other address. A stand-in engine told to bind every address is ended and
  the start is `NOT_LOOPBACK`.
- **A-F10-8** With a definition that takes a secret, a request to the engine's port without it is refused by
  the stand-in engine and one through `Upstream` is served; the secret is in no file but the one the
  definition asked for, in no journal line and in no log.
- **A-F10-9** `ServiceState`'s moves equal the table of D-F10-18 for every pair, and a move outside it changes
  nothing.
- **A-F10-10** A stand-in engine that exits while loading ends the wait in less than a second with
  `EXITED_BEFORE_READY`, its exit code, and the id of the fixture article whose signal it printed. One that
  never becomes ready is ended at its `timeout_s` with `READY_TIMEOUT`. One that is ready and fails its proof
  is ended with `PROOF_FAILED`.
- **A-F10-11** With the port taken by the test between the choice and the start, the start succeeds on a
  second port and says so; with every attempt taken it is `PORT_UNAVAILABLE`. A stand-in engine that exits
  for another reason is not started a second time.
- **A-F10-12** A claim above the machine's available memory is `MEMORY_NOT_AVAILABLE` with both figures and no
  process; with the reading replaced by "unknown" the start proceeds and the report says the view was unknown.
- **A-F10-13** While serving, a stand-in engine that is killed is started again after its pause; killed
  `max_in_10_min` times it becomes `degraded` and is not started again; inside a run it is never restarted.
- **A-F10-14** After `stop`, no process of the instance exists, `pid.json` and the secret's file are gone, and
  a stand-in engine that ignores the request is ended after `grace_s`. A stand-in engine that starts a child
  of its own leaves no child.
- **A-F10-15** When the supervising process is ended normally, by an interrupt, and — on Windows and Linux —
  by a hard kill, no process of any instance exists one second later.
- **A-F10-16** Reconciliation: a `pid.json` naming a live process of the test with another creation time, and
  one naming it with another program path, each leave that process alive and are removed; one naming a real
  orphan of the stand-in engine ends it.
- **A-F10-17** A line of output holding the home folder and a bearer token is in the log with both replaced.
  The log rotates at its size and keeps its number of files.
- **A-F10-18** A `LoadReport` of a real start has `load_ms` above nought, a `before` whose window is at least
  `load_window_min`, a `process` whose every present field names its `source`, and no field that is nought
  because it could not be read: a counter removed in the test is absent in the result.
- **A-F10-19** With a second program of the test spinning one processor, `cpu_other_percent` rises by about
  one processor's share and `cpu_busy_percent` does too; with the stand-in engine spinning instead,
  `cpu_busy_percent` rises and `cpu_other_percent` does not.
- **A-F10-20** `loopback_listener` refuses a second bind of the same port on every system, the reuse option
  set on the second socket included.
- **A-F10-21** `cargo clippy -p fire-engines` is clean for the host, `x86_64-unknown-linux-gnu` and
  `aarch64-apple-darwin`; the six cross-builds link it.

## 7. The path test: the steps this spec answers for

The steps and the failures are numbered in [F04 §7](../F04-recipe-engine/spec.md); this table says what is
observed of the supervisor at each. After every failure `fire undo` is run and the listing compared, as there.

| # | Observed of the supervisor |
|---|---|
| E4, at the start of the service | one process whose program is under the state root; one listening port, on `127.0.0.1` and not on the machine's other address; `pid.json` holding that process id; `ready`, then the proof; a `LoadReport` in the action's `result` line with `load_ms`, `before`, `during` and `process` |
| E5, after `fire setup` has exited | no process of the instance; no `pid.json`; no secret's file; the logs and `service.json` still there, until undo removes the instance |
| E6, `fire serve` | the instance `active.json` names is started by the server and is `ready` in `GET /fire/v1/services`. The test ends the engine's process: the next status is `exited`, then `starting`, then `ready`. Ended as often as the fixture's limit allows: `degraded`, no further process, and F11 answers 503. An interrupt to `fire serve`, and on Windows and Linux a hard kill, leave no process |
| X4 | the port taken before the bind: a second start on another port, with the journal saying why; the run does not fail |
| X5 | the process ends while loading: `EXITED_BEFORE_READY` in less than a second, the exit code, the log's path; exit code 50 |
| X6 | a claim above what is free: `MEMORY_NOT_AVAILABLE`, both figures, no process ever created. A process that dies at load printing a fixture article's signal: that article's id in `fixes` |
| X7 | `fire` killed during a run that had started the engine: no process of the instance a second later on Windows and Linux; on macOS none after the next `fire` command. A `pid.json` left behind that names an unrelated process does not get that process ended |
| X10 | one byte of the program changed: `MANIFEST_MISMATCH`; no process created |

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F10-1** | On macOS nothing ends a child when its parent is killed hard. Should Fire start a small watcher process that does? | No in M3: the next `fire` command ends the orphan (D-F10-21), and every end Fire can observe stops its children. A watcher is a second process to contain, sign and explain; it is revisited with the per-user service in M7. |
| **Q-F10-2** | The design has Fire adopt a child that outlived it. | It is ended instead. Fire no longer holds the containment or the secret, so it could not route to it safely or promise to stop it. Adoption returns with a service that is meant to outlive a command. |
| **Q-F10-3** | A definition may leave out `timeout_s`, `grace_s` and the restart limit. | Fire's own bounds for the first two, no restart for the third (§3.3), each shown. Asked of the knowledge base as `KR-11`: require them. |
| **Q-F10-4** | A definition that takes no credential leaves the engine's port open to every program on the machine. Refuse it? | No: it is started, and the preview and the status say the port is open to local programs. Refusing would rule out engines that offer no such option. Asked of the knowledge base as `KR-10`. |
| **Q-F10-5** | Should the proof be made on every start, or only inside a run? | Every start (D-F10-15). It costs one short request and is the only thing that tells a loaded server from a working one. |
| **Q-F10-6** | A claim just above what is free: refuse, or start and watch? | Refuse (D-F10-14). The comparison is plain arithmetic with no margin of Fire's own; the plan's headroom is the knowledge base's and was already kept when the plan was made. |
| **Q-F10-7** | An engine could reach the network: to fetch a model by itself, to report usage. | Not prevented in M3 (§2). The definition's `hardening` is shown, self-update is refused, and the recipe is reviewed; a firewall rule is a machine-wide change. *M4 (§10.3):* kept off it by Landlock and a profile without an administrator, and on Windows by a firewall rule through the helper for a definition that states `network: none`. |
| **Q-F10-8** | On Windows a process cannot be sent a signal. Is the break event worth the trouble? | Yes where it can be delivered, because some servers write their state on it; the certain end follows either way, so a stop never depends on it. |
| **Q-F10-9** | `tree` on Windows and `process` elsewhere: should the samples be made alike by summing children by hand on Linux and macOS? | No in M3: the field says which it is, and an engine's server is one process. A sum that misses a child would be a figure that looks whole. |
| **Q-F10-10** | Where does continuous sampling of a running engine belong? | F18, in M7. M3 samples when F06 asks. |
| **Q-F10-11** | A start reads the body of a probe from the release in use only (F12, D-F12-45). After `fire kb sync` moves the knowledge base to another release, an instance registered under the earlier one whose probe has a body cannot be started. Should an earlier release be readable through the manifest check? | Not in M3. The instance is re-registered by the run that follows a sync; until then `fire serve` says `RELEASE_UNREADABLE` for it and serves the rest. |

## 9. What this spec needs from its neighbours

**To F01.** `AR-F01-7` `fire-types` gains `service` and `measure` with the types of §3.1 and their schemas; the
layout's line for `services/` names `service.json`, `pid.json` and `logs/`; `ServiceId`'s description says it
is an instance, and `UndoAction::Service.service` is that id.

**To F02.** `AR-F02-1` The probe offers its reading of available and total system memory as one function this
crate calls, so that the figure a plan was made against and the figure a start is checked against are the same
counter. The index's dependency line for F10 gains F02.

**To F03.** `AR-F03-3` A typed read of `index/services.json` for one engine, and the lookup of troubleshooting
articles by signal over an exit code and a piece of text, returning ids.

**To F04.** Nothing beyond what F04's own spec states: it resolves a definition and calls `register`, `start`,
`stop`, `unregister`; it starts every `run` step through `launch`.

**To F06.**

- `AR-F06-3` The result-row writer takes a `LoadReport` and a pair of `LoadSample`s; what a busy machine does
  to a row — kept, marked, not shared, not allowed to replace a prior — is F06's rule over the knowledge
  base's thresholds.
- `AR-F06-4` The plan's memory per device reaches a `ServiceRecord` as `MemoryClaim`; F06 says which bytes of a
  memory plan are the claim.
- `AR-F06-5` What replaces the buffers proposal is computed by F06 from `private_bytes`, the model entry and
  the plan; this crate gives the sample and its `source`.

**To F09.**

- `AR-F09-6` A run stops every instance it started before it ends, whatever the outcome, and treats the death
  of an instance during `BENCH`, `TUNE` or `VERIFY` as that step's failure.
- `AR-F09-7` `RunEventKind` gains `service_state { service, state }`, read from the journal lines of the
  `service` actions.

**To F12.**

- `AR-F12-2` `GET /fire/v1/services` (every `ServiceStatus`) and `GET /fire/v1/services/{service_id}`
  (`service.json`, its bytes), with the admin token or a session.
- `AR-F12-3` `fire serve` takes the lock with the purpose `serve`, opens the supervisor, starts what
  `active.json` names, and stops it when it ends (D-F12-5 already says the server is the writer from M3).
- `AR-F12-4` The listener is bound through `loopback_listener` (Q-F12-9 closes).
- `AR-F12-5` `/health` and `/ready` (Q-F12-2): `ready` is true when every instance `active.json` names as
  resident is `ready`.

**To F15.** `AR-F15-2` `fire status` shows the instances and their states in one-shot mode; exit codes 50 and
52 in `exit.rs`, the docs and the help text together.

**To F07.** `AR-F07-1` (shared with F04) The local brain's sidecar is started through this crate.

**To the knowledge base.** The numbering continues from F04's.

- `KR-10` `service.schema.json`: the references `{port}` and `{upstream_key}` are named; the second is allowed
  only as an environment value or as a file the definition names; `api` gains `auth` (`none`, `bearer`), which
  tells the router how to present it.
- `KR-11` `ready[].timeout_s` and `stop.grace_s` are required; `restart.max_in_10_min` is required when the
  policy is `on-failure`; a `managed` definition must state `hardening.self_update: off`.
- `KR-12` The fact path gains the root `load` (`load.cpu_other_percent`, `load.memory_available_bytes`), so
  that a benchmark profile's `require` can say what a run needs of the machine; `result-row.schema.json`'s
  `conditions` gains `cpu_other_percent` and `memory_available_gib`.
- `KR-13` A result row can carry what a load held and cost: `resident_bytes`, `private_bytes`,
  `resident_peak_bytes` and their `source`, beside the `load` test's milliseconds; and the context and the
  number of sequences the engine was started with.
- `KR-14` An engine's buffer term can state `basis: measured` with the number of rows behind it, so that the
  proposal has something to be replaced by.
- `KR-15` A runtime article can carry a service definition: the brain's sidecar has none today, and its own
  article says the schema has no place for one.
- `KR-62` (M4, D-F10-65) Every `managed` service definition states `hardening.network` — a validator rule, as
  `KR-11` made `self_update` one — and the first engine's `llama-server` states `none`: it is started with
  `--offline` and only serves. Until it does, Fire asks for `none` where nothing is stated (Linux, macOS) and
  adds no firewall rule (Windows).

## 10. After M3

- **M4.** `external` services and their declared control commands; containers; the memory other software holds
  on a card; keeping an engine off the network.

### 10.1 M4 — a program per system (the knowledge base's `R-K01-1`)

**D-F10-62 — `exec.bin` may name one program per operating-system family.** The first engine's archives keep
the server at the archive's root on Windows (`llama-server.exe`) and in a folder named after the build on Linux
and macOS, without a suffix; a definition has had one path, so only Windows could be served. A definition now
states either one path, as before, or an object with a path for each family it serves:

```yaml
exec:
  bin:
    windows: "{engine_dir}/server.exe"
    linux: "{engine_dir}/build-{pin.build}/server"
    macos: "{engine_dir}/build-{pin.build}/server"
```

The members are `windows`, `linux` and `macos`, each optional, at least one; another member is refused, as any
unknown field of a definition is. In Fire's types `ServiceExec.bin` is `ProgramPath`: `One(FirePath)` or
`PerSystem { windows, linux, macos }`, read untagged, so a definition of today reads to `One` and writes back
byte for byte. Which path an instance runs is chosen once, when F04 registers it, for the profile the plan is
for (F04, D-F04-103); `RecordedExec.bin` stays one path relative to the state root, so the launcher, the
manifest check of D-F10-10 and every record are what they were. *Rejected:* one definition per variant — the
index names one definition per service id, and a second file would repeat every other field for one string.

- **A-F10-22** A definition reads with `bin` as one path and as an object; the object round-trips; an empty
  object, an unknown member and a member that is not a path are refused; a definition of today reads and writes
  byte for byte.

The copy of the signed schema follows the knowledge base's commit that adds `ProgramPath` (`KR-53`, F04).

What only a machine proves: that the Linux and macOS servers stand at the paths the knowledge base states and
start under the launcher. That waits for Linux and macOS test machines.

### 10.2 M4 — the device a plan runs on, and a check of the process the run started

The knowledge base's `R-K02-3` and `R-K02-6`, and F02's D-F02-53. An engine handed no device uses
every card it sees, numbered in an order of its own; a plan is made for one card. This section is how the one
card is named to the engine, and why nothing else is.

**D-F10-63 — A definition states, per backend, how its engine numbers devices and how one is selected; a start
maps the plan's device to that selector, or refuses.** A definition may state `devices`, keyed by the priors'
backends (the knowledge base's `backend` vocabulary, as a recipe variant states it):

```yaml
devices:
  cuda13: { order: runtime, identifier: uuid, env: CUDA_VISIBLE_DEVICES }
  vulkan: { order: loader, identifier: vulkan_index, env: GGML_VK_VISIBLE_DEVICES }
  metal:  { order: single }
```

| Member | Values | Meaning |
|---|---|---|
| `order` | `loader`, `runtime`, `platform`, `single` | how the engine numbers devices: the Vulkan loader's list, the vendor runtime's own order, the platform's list, or one device only. For a person and the brain; Fire acts on `single` alone: nothing is ever selected. |
| `identifier` | `uuid`, `vulkan_index`, `none` | what the selector takes. `uuid`: the vendor's id as the probe reads it (`gpus[].uuid`, NVIDIA's `GPU-…`). `vulkan_index`: the device's position in the Vulkan loader's list, read at the start and found by the profile's `gpus[].vulkan_uuid`. `none`: the engine exposes nothing to select one device by. Required unless `order` is `single`. |
| `env` | an environment name | where the selector is handed. Required with `uuid` and `vulkan_index`; never a reserved name (D-F10-10), and never a name the definition's own `env` states. |

In the types: `ServiceDefinition.devices: BTreeMap<Backend, DeviceSelect>`, absent when empty, so a definition
of today reads and writes byte for byte. Which device and which key are F04's to resolve when the instance is
registered (D-F04-117); the record carries the result as `ServiceSpec.device: Option<DeviceChoice>` — the
plan's stable device id, the backend, the identifier kind, the key (the UUID, or the Vulkan UUID) and `env` —
absent when nothing is selected, so every record of today reads as it was.

A start of an instance whose record names a device has one more step, **1a**, after the manifest and before
anything is sampled or created. The supervisor reads what the machine lists **now** through its `DeviceReader`:
by default the probe's own reading (`fire_probe::gpu::device_identifiers`, ten seconds at most); a test hands a
recording fake through `Supervisor::read_devices_with`:

- `uuid`: the vendor library's list of UUIDs, read as the probe reads it. The value handed is the key itself;
  the runtime then sees that one device and numbers it 0.
- `vulkan_index`: the Vulkan loader's list, read in a child process (F02, D-F02-57). The value handed is the
  position, in decimal, of the device whose Vulkan UUID is the key. The engine is started with the loader
  environment that reading was made with — `VK_LOADER_LAYERS_DISABLE=~implicit~` — so its loader lists the
  devices the reading listed, in the same order: an implicit layer may reorder them (a device-selection layer
  does), and an engine's environment, built from nothing, finds other layers than the person's own.
- A key the list does not hold, or a list that could not be read: **`DEVICE_NOT_FOUND`**, a new
  `StartError` ("the device the plan was made for is not among those the machine lists now"), before the
  process exists. No device number is ever taken from the profile's order, and none is guessed.

The value is added to the process's environment under `env`; it is not a secret and the supervisor's log says
which device was handed and how, never a path. *Why at the start and not in the plan:* a UUID is stable, a
position in the loader's list is not — a driver, a card or a layer moves it — and `fire serve` starts the same
record weeks later. So the record keeps the stable identifier and every start maps it again.

**D-F10-64 — The readiness wait fails at the first end, and a run's check is made of the process the run
started** (`R-K02-6`). The research behind the request waited on a server a system manager restarted by itself
and failed the step at the third restart. Here: (1) the wait for `ready` already ends at the process's first
end (`EXITED_BEFORE_READY`, D-F10-15), and a run never starts a process again by itself (D-F10-19): the limit
is none, which is stricter than three; (2) what a check made later in a run sees is now the supervisor's
count: `Supervisor::status` tends the instance first, so it states an end and the starts it made by itself
(`ServiceStatus.restarts`), and F04's `http_check` reads it before it asks (D-F04-119). An answer is never
taken from a process other than the one whose start was proven.

- **A-F10-23** A definition reads with `devices` and writes it back; an unknown backend, order or identifier, a
  `uuid` or `vulkan_index` without `env`, and an `env` the definition's own `env` also states are refused; a
  definition without `devices` reads and writes byte for byte. A record without `device` starts as before and
  the reader is never asked. With a recording reader: `uuid` hands the key under `env`; `vulkan_index` hands the
  position of the matching Vulkan UUID with the loader variable; a key the reader does not list and a reader
  that could not read are `DEVICE_NOT_FOUND`, and no process is created; a reserved name, or one the
  definition's `env` states, as the selector's variable is `ENV_RESERVED` at `register`.
- **A-F10-24** An instance whose process ended is `exited` in its status, and its `restarts` count the starts
  the supervisor made by itself in the window; a run's supervisor makes none.

What only a machine proves (it waits for test machines with these cards): that a two-card NVIDIA machine serves on the planned card through its UUID; that
the Vulkan position Fire reads is the one the engine's `GGML_VK_VISIBLE_DEVICES` takes, on a machine with a
card beside processor graphics and on one with two cards; that the loader variable changes nothing else the
engine needs. Nothing here has run on a card.

### 10.3 M4 — an engine off the network, and what a `run` step may write

F04's `AR-F10-20`, designed in F04's D-F04-91 and D-F04-92; this section fixes what those two leave
open and how each is reported. The knowledge base took `KR-49` (its K04, D-K04-10): a
service definition's `hardening` may state `network: none | loopback | any` — `none`, its processes open no
connection though they may listen on their port; `loopback`, they connect to each other on the loopback
address; `any`, they connect beyond the machine; absent, not stated. The rule of F04 §11 holds: on the build
machine nothing is elevated and no firewall is touched; every effect on the system is behind a trait or is the
launch of a test's own stand-in engine.

**D-F10-65 — The definition's statement reaches the record, and decides what a start asks for.**

- *Types.* `fire_types::service::NetworkUse` (`none`, `loopback`, `any`); `Hardening.network:
  Option<NetworkUse>`; `ServiceSpec.network: Option<NetworkUse>`, which F04's resolve copies from the definition
  when it registers an instance (D-F10-45 amended: the record carries this one member of the hardening). Absent
  in both is "not stated", and a definition and a record of today read and write byte for byte. The copy of the
  signed schema's `article-engine.schema.json` gains `network`, and the contract points gain the enumeration and
  the hardening's new property.
- *What a start asks of the launcher:*

  | `network` | asked |
  |---|---|
  | `none`, or not stated | listen on its own port, on the loopback address; open no connection |
  | `loopback` | listen on its own port; connect to the loopback address only |
  | `any` | nothing: the definition says it needs the network |

  *Not stated is asked as `none`:* an engine is kept off the network unless its definition says it needs it.
  An engine that needs it and does not say so fails its start where it is seen — it cannot bind or connect,
  and that is `EXITED_BEFORE_READY` or `READY_TIMEOUT` with its log — and is never widened in silence. The
  knowledge base is asked to state `network` on every service (`KR-62`).
- *A `run` step* asks for no network at all, and for writes inside its working folder only (D-F04-91). No
  recipe can ask for more. An engine's writes are not confined in M4 (D-F10-72).

**D-F10-66 — Linux: Landlock, set in the child before its program runs.**

- *In Fire, before the process exists:* the kernel's Landlock version is read
  (`landlock_create_ruleset` with the version flag); the rule set for what is asked is made for that version,
  and its rules are added — the working folder, opened as a path only; `/dev/null`; the port. *In the child,
  between its creation and its program*, after the group and the parent-death request of D-F10-11: two system
  calls, no new privileges and `landlock_restrict_self`, which allocate nothing. Neither can be undone by the
  program, and everything it starts inherits them. A refusal of either there ends the child before its program
  runs: `SPAWN_REFUSED` — a program is never started unconfined after the version said it could be confined.
- *An engine:* the network rules (version 4, kernel 6.7 and later) handle binding and connecting over TCP, with
  one rule: binding its own port. No filesystem rule. `loopback` is not confined (`LOOPBACK_BY_PORT`): the
  rules name ports, not addresses, so "to the loopback address only" cannot be said.
- *A `run` step:* the filesystem rules handle every right that writes — writing a file, removing a file or a
  folder, making a file, a folder, a link, a socket, a pipe or a device; renaming across folders from version
  2; truncating from version 3 — with two rules: all of them beneath the working folder, and writing and
  truncating `/dev/null`. The network rules, from version 4, handle binding and connecting with no rule: no TCP
  at all. Reading and running files are not handled, so they are not confined.
- *What the version allows, said, never passed in silence:* no Landlock (a kernel older than 5.13, or Landlock
  switched off at boot) — nothing is applied, `LANDLOCK_UNAVAILABLE`; versions 1 to 3 — writes confined, the
  network not, `LANDLOCK_NO_NETWORK`; whenever the network is confined, `TCP_ONLY`: the rules cover TCP, and UDP
  and other protocols are not confined. The start or the step goes on, and the fact is in its record (D-F10-70).
- The calls are in `os/landlock.rs`, the module's third file allowed `unsafe`, each use with its reason; the
  rule set to be made is a plain value computed by a function every system compiles and tests.

- The verified live device query (F22 D-F22-5) uses the step rules plus `WRITE_FILE`
  on each checked DRM render node, so a Vulkan driver can open it read/write.
  Open the path without following the last link and check the character device on the
  descriptor used for the rule. Leave the TCP rules unchanged. A recipe step, environment
  build or ordinary engine gains no additional rights from this query.

**D-F10-67 — macOS: a profile, through `/usr/bin/sandbox-exec`.**

- The launcher starts `/usr/bin/sandbox-exec -p <profile> -D FOLDER=<the working folder's real path> <program>
  <arguments…>`; the tool applies the profile to itself and replaces itself with the program, so the process —
  its id, its group, its creation time — is the one D-F10-11 contains, and the program the reconciliation reads
  is the engine's. The profile's text is Fire's own and fixed; its only values are the port, as digits, and the
  folder, through the parameter, so nothing is escaped or joined. Everything the program starts inherits it.
- *An engine, `none`:* every outgoing connection over IP refused, the system's name-resolution socket refused,
  binding refused except `localhost:<port>`. *`loopback`:* the same, with outgoing connections to `localhost`
  allowed and binding on `localhost` at any port.
- *A `run` step:* writing refused except beneath the working folder, `/dev/null` and the system's per-user
  temporary folders (`/private/var/folders`); every outgoing connection over IP and the name-resolution socket
  refused; binding refused.
- *The tool is absent* (its maker marks it deprecated): the program is started without it,
  `SANDBOX_TOOL_MISSING`, and that is said.

**D-F10-68 — Windows: an engine through a firewall rule; a `run` step at low integrity.**

- *An engine's network* (D-F04-92, D-F04-102). Windows offers no way without an administrator to keep a program
  off the network while Fire still reaches it on the loopback address. The rule is an outgoing block rule of the
  system's firewall for the engine's program, by its path, every profile and every protocol, named
  `Ever Fire <service_id>` — class S3, added by `fire-helper` and recorded in its ledger, removed by undo. It is
  added for a definition that states `network: none` and for nothing else: not when `network` is not stated
  (D-F04-102), and not for `loopback` until the Windows machine shows that the firewall leaves loopback traffic
  alone, as it is documented to. *The helper's check* for this action is not a recipe's step, because the rule
  is not one: the program must be a file under the requesting state root's `engines/` folder, reached through no
  link, ending `.exe`; the rule's name is the helper's own from the instance; a block rule for a file of the
  person's own folder gives nobody anything, and the system's prompt is the person's approval.
- *What a start says of it:* at every start the supervisor reads, as the person, whether a rule of that name
  blocks that program (`FirewallReader`, handed in as the device reader is; the command's real one is the
  helper's read half). In place: `firewall`. Not there: `none`, `FIREWALL_RULE_ABSENT`. Not readable: `none`,
  `FIREWALL_UNKNOWN`.
- *A `run` step* (D-F04-91): created with a copy of Fire's own token at low integrity
  (`CreateProcessAsUserW`, with the same job and handle list as D-F10-30), after its working folder is given
  the low label — no writing up, inherited by what is made in it — which a process may set at or below its own
  level without a privilege. It may then write only where a low process may: its working folder, and the low
  places the system gives every low process (`AppData\LocalLow`, the low temporary folder, the registry's
  `AppDataLow`). Its network is not confined: `NETWORK_NOT_ON_THIS_SYSTEM`. (*Amended by D-F10-86 and
  D-F10-87:* the folder is first given an access list of its own, so that it can be labelled on any NTFS volume;
  a folder that still cannot be labelled is `CONFINEMENT_UNAVAILABLE`, not `SPAWN_REFUSED`.)

**D-F10-69 — How the plan carries the firewall rule** (with F04). A built-in action `os/firewall`, class S3,
consent by class like every S3 action (D-F04-78), placed by F04's resolve right after the `register` of a
service whose definition states `network: none`, when the plan is for Windows. Its body names the instance and
the program; its undo record is `remove_firewall_rule { name }`; it goes to the helper with `op: apply` and is
undone with `op: inverse`, as D-F04-99's elevated path does. Without a grant of S3, or without the helper, it is
not in the list, and the review says that the engine's network will not be confined and why.

**D-F10-70 — What was applied is a fact, recorded where the process is.** `fire_types::confine::Confinement`:
`network` and `writes`, each a `Sandbox` (`landlock`, `profile`, `firewall`, `low_integrity`, `none`); `notes`,
the closed codes of what is less than whole (`NOT_ASKED`, `NETWORK_NEEDED`, `NETWORK_NOT_STATED`,
`LOOPBACK_BY_PORT`, `LOOPBACK_UNPROVEN`, `LANDLOCK_UNAVAILABLE`, `LANDLOCK_NO_NETWORK`, `TCP_ONLY`,
`SANDBOX_TOOL_MISSING`, `FIREWALL_RULE_ABSENT`, `FIREWALL_UNKNOWN`, `NETWORK_NOT_ON_THIS_SYSTEM`, `LOW_FOLDERS`),
each once and in that order; and `landlock_abi`, the version the kernel reported (nought: none). The launcher's `Child::confinement()` returns what it applied, not what was
asked. It is written into `pid.json` (`PidRecord.confinement`), so `fire status` reads it from the record the
running Fire wrote; `ServiceStatus.confinement` carries it while a process runs; a `run` step's `result` line
carries it as `sandbox` (D-F04-91's word); the supervisor's log has one line for it. Absent in an older
`pid.json` is "not recorded", never "confined".

**D-F10-71 — The review says which confinement applies, per engine and per system.** The same table, as a pure
function every crate compiles (`fire_types::confine::expected(system, kind, network)`), gives what a plan's
`run` actions and each service's start will be confined by on the plan's system, and the program an action
starts (`LaunchPreview`) carries it as `confinement`; `fire plan` and the review print it, and what the kernel or
the tool then refuses is a `note` of the real start. On Linux the expectation is Landlock "where the kernel offers it (6.7 or later
for the network)": the plan is made from a profile, not from the kernel the start will meet.

**D-F10-72 — What stays unconfined, said once.** Reads, on every system. An engine's writes (an engine writes
its own caches into its instance's folder, and confining that is not asked in M4). On Linux: UDP and every
protocol but TCP, `loopback` engines, and kernels older than 5.13 (writes) or 6.7 (network). On macOS: what the
tool cannot be had for. On Windows: an engine whose definition does not state `none`, or whose plan had no S3
grant or no helper; a `run` step's network; the low places every low process may write.

**D-F10-73 — Proven where.** On the build machine (Windows): the policy, the Landlock rule set for each version,
and the profiles' text, by unit tests that every system runs; a `run` step at low integrity, for real, through
the stand-in engine told to write inside and outside its working folder; the firewall action through the
helper's library over `FakeSystem` and the parser of the system's answer over recorded text; the supervisor's
reading through a recording reader; `pid.json`, the status and the result line. In the pipeline: the Landlock
code and the profile compile and pass the lints for the six targets; the Linux tests that apply Landlock run in
the pipeline's Linux job and assert the fact the kernel there gives — confined, or `LANDLOCK_UNAVAILABLE`. On real
test machines, which it waits for: a Linux kernel with Landlock version 4 or later (an engine that cannot connect out and still
serves Fire; a step that cannot write outside its folder); a Mac (both profiles, and that the tool still
exists); a Windows machine with the helper installed (the rule added at a real prompt, the engine unable to
connect out and still served on the loopback address, the rule removed by undo).

- **A-F10-25** A definition reads with `hardening.network` and writes it back; another word is refused; a
  definition and a record without it read and write byte for byte; F04's resolve copies it into
  `ServiceSpec.network`.
- **A-F10-26** `expected` gives, for each system, kind and `network`, the row of D-F10-65 … D-F10-68.
- **A-F10-27** The Landlock rule set for versions 0 to 6: what is handled and which rules, for an engine
  (`none`, `loopback`, `any`) and for a step; version 0 applies nothing and says `LANDLOCK_UNAVAILABLE`; 1 to 3
  say `LANDLOCK_NO_NETWORK`. *(Runs on Linux, where the kernel has Landlock:)* a stand-in engine started as a
  step cannot write outside its folder and can inside it, and cannot connect to a listener of the test; started
  as an engine it binds its port and serves the start, and cannot connect out.
- **A-F10-28** The profiles as text: the port as digits, the folder through its parameter only, nothing of a
  recipe in them; without the tool the program is started directly with `SANDBOX_TOOL_MISSING`.
- **A-F10-29** *(Runs on Windows.)* A stand-in engine started as a step at low integrity writes inside its
  working folder and is refused writing into a folder of the test beside it; its confinement says
  `low_integrity`.
- **A-F10-30** Over `FakeSystem`: the firewall action adds one rule, writes `intent` and `done`, and its inverse
  removes it; a program outside `engines/`, reached through a link, or not ending `.exe` is refused with no
  call; the system's answer is read over recorded text. A start with a recording reader says `firewall` when
  the rule is there and `FIREWALL_RULE_ABSENT` when it is not.
- **A-F10-31** `pid.json` holds the confinement the launcher applied; `ServiceStatus` and `fire status` show
  it; a `run` step's `result` line holds `sandbox`; an older `pid.json` reads, with nothing said of it.

What only a machine proves is D-F10-73's last sentence. Nothing here has run on Linux with Landlock, on a Mac
or against a real firewall.

**D-F10-74 — The request, the report, Landlock, the profile and the low-integrity step.**

- *The request* is `fire_engines::Confine` — `Nothing` (a program a test starts for itself), `Engine { network,
  port }`, `Step` — a member of `LaunchSpec`; the supervisor asks `Engine` from the record and this start's
  port, F04's `run` asks `Step`. *The report* is `Child::confinement()`.
- *The rule set and the profiles are values*: `confine::landlock_plan(abi, confine)` and
  `confine::macos_profile(confine)`, tested as data and as text on every system; `os/landlock.rs` makes the rule
  set and sets it in the child; on macOS `launch` starts the tool. Only the one folder of a step, its
  `/dev/null` and an engine's port are named.
- *Windows' step:* `os::windows::create` labels the working folder low (`S:(ML;OICI;NW;;;LW)`, set with
  `SetNamedSecurityInfoW`, which passes it on to the home and temporary folders the launcher already made
  inside) and creates the process with `CreateProcessAsUserW` from a copy of Fire's own token at
  `S-1-16-4096`, with the same job and handle list. *Proven on a Windows machine:* the stand-in engine, as a step,
  writes in its folder and in the home folder inside it, and is refused a folder beside it
  (`a_step_at_low_integrity_writes_inside_its_folder_and_not_beside_it`).
- *Windows' engine* without a firewall rule: its confinement is the expected one without a rule —
  `FIREWALL_RULE_ABSENT` for `none` — which is true while nothing adds one (D-F10-75 adds it).
- *macOS and a server bound to every address:* under the profile such a bind is refused, so the start fails as
  `EXITED_BEFORE_READY` before D-F10-16's check could say `NOT_LOOPBACK`: stricter, and said here.
- *The tests whose stand-in holds a connection to the test* state `network: loopback` in their definitions, as
  a real definition must; a `run` step's program, which can state nothing, holds a socket's file on Linux and
  macOS (`--hold unix:PATH`), which no confinement here refuses. A step's report is written to its output
  (`REPORT_ENV=-`) and read back from its log: a step may write nowhere else.
- *The stand-in engine* gains `--write LABEL PATH` and `--connect LABEL ADDRESS`, which say a label and
  never the path, because what a program says is redacted.

**D-F10-75 — Windows' firewall rule.**

- *The rule's name* is `fire_types::confine::firewall_rule_name(program)`: `Ever-Fire-` and a 64-bit FNV-1a
  number of the program's path relative to the state root, so one program has one rule however many instances
  run it, and the name holds nothing to quote. Its description names the program. Two state roots on one
  machine whose engines sit at the same relative path would share a name: the second is refused
  (`DEST_EXISTS`), which the review then shows; this is said, not solved.
- *The action* is `ActionBody::Firewall { program }`, the built-in `os/firewall` (`BuiltinAction::Firewall`),
  carried out as a setting of the machine (`StepKind::OsSetting`), class S3, undo `auto`, made by
  `fire_recipe::firewall_rule(program, n)` — the one function both the plan and the helper use, so the
  digests agree. **D-F10-69 amended:** F09 places it right *before* the recipe that registers the engine (the
  program is the registered spec's `exec.bin`), so the rule is there at the engine's first start; it is
  placed only when the plan is for Windows, the definition states `network: none`, the grant reaches S3 and
  the helper is there. Otherwise the plan has no such action and the review says `FIREWALL_RULE_ABSENT`.
- *The executor* carries it as every elevated action (D-F04-99): the `step` line; `before` read as the person
  (`firewall_rule` of the helper's read half: whether a rule of that name is there, and the program it
  names) — a rule there is in place and nothing is asked; the undo record `remove_firewall_rule { name }`
  of class S3; the ownership line (`setting`, `firewall:<name>`); the request, which carries the program in
  a new optional member `HelperRequest.program`; the helper; the `result` line.
- *The helper's checks* for it (in place of checks 3 to 8): the state root is a plain folder; the request
  names a program; it is under `engines/`, reached through no link, ends `.exe` and is a file (an inverse
  does not need the file to be there still); the action the helper makes with `firewall_rule` has the
  request's digest. Then check 9, the before-state, and a rule already of that name is `DEST_EXISTS`. The
  effect adds the rule; the inverse removes it only when the ledger says it was not there before.
- *The system layer*: `System::firewall_rule(name)` (read), `add_firewall_rule(name, program)`,
  `remove_firewall_rule(name)`; `FakeSystem.firewall` and its two calls; on Windows the firewall's own
  interface (`INetFwPolicy2`, `INetFwRule`), so nothing depends on a tool's text or the system's language;
  elsewhere `NotHere`.
- *At each start* the supervisor reads the rule through its `FirewallReader` (default: the same interface,
  read only, in `os/windows.rs`; a test hands a recording one): a rule of that name blocking the instance's
  own program is `firewall`; none, or one for another program, `FIREWALL_RULE_ABSENT`; unreadable,
  `FIREWALL_UNKNOWN`. That is what `pid.json`, the status and the supervisor's log hold.
- *Not proven:* the firewall's interface, the rule at a real prompt, that the engine then cannot connect out
  and is still served on the loopback address, and that undo removes it — that waits for a Windows test
  machine. No test reads or changes the firewall of the machine it runs on.
- **M6.** Several instances with a residency policy, loaded and unloaded at F11's request. Written in §11.
- **M7.** An engine that outlives a command, as a per-user service; continuous sampling (F18).

### 10.4 M4 — a card found by its bus address (the knowledge base's `R-K06-3`, F04 D-F04-145)

**D-F10-85 — A start finds a card named by its bus address in the Vulkan loader's list** (amends D-F10-63). A
record whose `DeviceChoice.key_kind` is `bus_address` was planned before the Vulkan loader was installed (F04
D-F04-145): its key is the card's bus address, not its Vulkan UUID. Step 1a then reads, through the
`DeviceReader`, each listed device's bus address in the loader's order (`DeviceReader::bus_addresses`; by
default the probe's Vulkan reading in a child, F02 D-F02-57, which reads `VK_EXT_pci_bus_info`), compares
addresses in the probe's normal form (`0000:01:00.0`, lower case), and hands the position of the one that
matches, as for a Vulkan UUID, with the same loader variable. A list that cannot be read — no loader still, a
reading that failed, a reader that does not read addresses — or no device at that address, or a device that
reports none, is `DEVICE_NOT_FOUND` before any process exists, and the supervisor's log says which. A bus
address with a selector that takes `uuid` is refused the same way: there is no UUID to hand. The record is
never rewritten with the Vulkan UUID once it is known: the address is as stable as the UUID for a card that
stays in its slot, and a record that changed under a running Fire would not be the one the plan approved.

- *Not changed:* a record keyed by a UUID or a Vulkan UUID is mapped exactly as D-F10-63 says; the default
  reader's `list` is the same.
- **A-F10-38** With a recording reader: a record keyed by bus address is handed the position of the listed
  device at that address (in another letter case too) with the loader variable; no device at it, a device that
  reports no address, or a reader that cannot read addresses is `DEVICE_NOT_FOUND` and starts nothing; a record
  keyed by a Vulkan UUID is mapped as before.

*Not proven:* a real loader's addresses; that waits for Linux test machines with two cards.

*Where it lives:* `DeviceReader::bus_addresses` (by default "not read", so a reader of today needs no change),
`fire_probe::gpu::device_bus_addresses` (the Vulkan list's `pci_address`, normalised), step 1a choosing the
list by `key_kind`; the log says `found by its bus address`. A-F10-38 is `tests/supervisor.rs`
`a_card_named_by_its_bus_address_is_found_there_in_the_loaders_list`.

### 10.5 M4 — a `run` step's folder on a second volume

On Windows, a state root on a second volume (`D:\`) makes the first `run` step (the engine's `--version`) fail
with `SPAWN_REFUSED`, the system's code 5, unless the step's folder is given its own access list; the same run
with the root under the profile passes. *The cause:* setting a folder's mandatory label needs the
right to change its owner (`WRITE_OWNER`). In the profile the account has full control; the root of a second
volume gives every signed-in account `Modify` only (`Authenticated Users: (OI)(CI)(M)`), which holds no
`WRITE_OWNER`, and what Fire makes there inherits that. So D-F10-74's label alone is refused (5), and D-F10-68
alone would report every refusal as `SPAWN_REFUSED`. Without elevation, on a folder of a test's own with that
list the system's own tool cannot set the label either.

**D-F10-86 — A step's folder is given its own access list, then the label.** The launcher has just made the
step's working folder, so the account owns it, and an owner may always change a folder's access list (the right
`WRITE_DAC` comes with ownership, unless an `OWNER RIGHTS` entry says otherwise). Before the label,
`os::windows::create` gives the folder `confine::own_list(<account>)` —
`D:P(A;OICI;FA;;;<account>)(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)`: the account, SYSTEM and the Administrators group,
full control, inherited by everything below, nothing from above — with `SetNamedSecurityInfoW` (the access list,
protected), which passes it on to the home and temporary folders the launcher already made inside. Full control
carries `WRITE_OWNER`, and the label is then set as before. Nobody is given more than the profile's own list gives;
on a second volume the entries for every signed-in account and for every local user are gone from the step's
folder. The account is read from Fire's own token (`TokenUser`), which is the low token's account too. The folder
is the step's own and is removed with it, so nothing is journalled or undone for it beyond the step. This works on
every existing root of an NTFS volume, and needs no change to the root (F01, D-F01-36).

**D-F10-87 — A folder that cannot confine is `CONFINEMENT_UNAVAILABLE`, and the step is refused.** Before the
list, the volume is asked whether it keeps access lists (`GetVolumeInformationByHandleW`, the flag
`FILE_PERSISTENT_ACLS`); then the list and the label are set. What stands in the way is a `confine::FolderLack`:

| Lack | Found | The fix the message names |
|---|---|---|
| `no_access_lists` | the volume keeps no access lists (FAT, exFAT) | put the state root on an NTFS volume (`--state-dir`) |
| `change_access` | the access list was refused (5): the account is not the owner, or an `OWNER RIGHTS` entry withholds `WRITE_DAC` | put the state root in a folder the account creates and owns, or give it full control |
| `set_label` | the label was refused (5) under the list Fire gave | the same |

Any other error stays the system's: `SPAWN_REFUSED` with its code. The launcher's `LaunchError::Unconfinable
{ folder, lack, system }` names the folder relative to the state root (D-F01-13); F04's `run` reports it as
`CONFINEMENT_UNAVAILABLE` (exit 14: a step that cannot be carried out here, not an engine's start), with the
folder, the fact, the fix and the system's code in its detail. **The step is refused, never offered unconfined:**
D-F10-68's rule that a program is never started at a level it was not to run at stands. Running a recipe's
program unconfined with the person's consent would be a new consent (D-F04-78) for a case whose fix is moving the
state root, which the message says; it is not offered in M4, and a machine that needs it is a decision of its own.

- **A-F10-39** *(Runs on Windows, without elevation.)* A state root whose access list gives the account `Modify`
  only — every signed-in account `M`, SYSTEM and the Administrators group `F`, protected, as a second volume's
  root: the system's tool cannot label a folder made there; the stand-in engine started there as a step runs at
  low integrity, writes in its folder and is refused a folder beside it. A root whose list also holds an
  `OWNER RIGHTS` entry of `Modify`: the step is `Unconfinable`, `change_access`, the system's code 5, with the
  folder, `WRITE_DAC` and the fix in its message, and the program never ran. On every system: `own_list` names
  the three principals and nobody else; each lack says its right and its fix; a refusal that carries a lack is
  told apart from the system's own; F04's `run` maps it to `CONFINEMENT_UNAVAILABLE`.

*Not proven:* a volume without access lists — the Windows build machine has none; only the volume's flag is read, and only
its absence is acted on — and Fire run elevated, where a folder's owner is the Administrators group, which the
list gives full control too.

## 11. M6 — several engines, of several kinds, at once

M6 serves every model type (F11 §11). For this crate that means: a speech engine, an image engine and a text
engine under one supervisor, started and stopped as F11's residency manager asks; a claim on a graphics card
checked like a claim on main memory (here rather than in M4, because several engines on one card
is where it starts to matter); memory reported as given back only when it is; and the two kinds of program that
engines of other model types are commonly shipped as — a program of a Python environment, and, on Linux, a
container. The rule of F04 §11 holds: every
effect on the system is behind a trait with a recording fake, and what needs a card or another system waits
for a test machine of that kind.

**D-F10-76 — A claim on a card is checked before a start, as a claim on main memory is.** Step 3 of a
start (D-F10-14) compares each device of the claim with what that device has free now:

| The claim's pool | Compared with | Read by |
|---|---|---|
| `ram`, `unified` | the system's available memory | `fire_probe::system_memory()` (D-F10-56), as before |
| `vram` | the card's free memory, by its stable id | the entry for that id of `fire_probe::os::free_gpu_memory()` — the reading the speed measurement already takes (F02, D-F02-24), which reads NVIDIA cards only today and is extended to every vendor by `AR-F02-M6-1` — through a `DeviceMemoryReader` handed to the supervisor as the device reader is (default: the probe's; a test's: a recording fake). No entry for the id is "unknown" |

Less than the claim is `MEMORY_NOT_AVAILABLE`, carrying the device and both figures. A card whose free memory
the probe cannot read now — the driver gives no figure, the reading timed out — is neither enough nor too
little: the start goes on and the report says the view of that device was unknown, exactly as D-F10-14 does for
main memory. *Reason:* on a card shared by several engines, or with a desktop and a browser drawing on it, the
memory the plan saw is the least reliable figure Fire has; checking it costs one reading and saves a load that
fails half-way.

**D-F10-77 — One supervisor holds every instance, and starts them one at a time.** Nothing in the supervisor
was for one instance only: instances are keyed by `ServiceId`, each with its own port, secret, folder, restart
count and log. M6 states what several make visible:

- *One start at a time.* A start takes the supervisor (`&mut self`), and the thread that owns it (F12,
  D-F12-39) serves load requests in the order they came. Two loads at once would each be checked against memory
  the other is about to take (D-F10-76) and each would measure the other's work in its `LoadReport`. At
  `fire serve`'s start, the resident instances are started in the order of `active.json`, each waited for
  before the next.
- *What is held.* `Supervisor::held()` gives, per device, the sum of the claims of the instances that are
  `starting`, `ready` or `stopping`, with each instance's claim beside it — the facts F11's ledger keeps
  (F11, D-F11-52). The supervisor does not decide whether a load fits: that is the ledger's and D-F10-76's.
- *An end is one instance's.* A crash, a restart and `degraded` are per instance; one engine's end changes
  nothing of another's, and its claim is released when its memory is given back (D-F10-78).
- *A load beside others says so.* `LoadReport` gains `beside[]`: the ids of the instances that were running
  while it loaded. `before.cpu_busy_percent` then counts their idle work as "other programs", which it is; the
  row says how many engines were beside it (`R-F-M6-8`), so that F06 can tell a load measured alone from one
  measured among others.

**D-F10-78 — Memory is given back when the system says so, not when the stop is asked.** A stop already waits
until the process is gone (D-F10-20). For an instance whose claim names a card, a stop asked by F11's manager
ends with a **release** that is complete when the card's list of processes (F02, D-F02-50 and D-F02-60) no
longer names the instance's process — looked at every `release_poll`, for at most `release_wait`. A card whose
list cannot be read (`null`), or a wait that ends first, completes the release at the end of the process with
the note `RELEASE_UNOBSERVED` in the supervisor's log and the admin's view: Fire does not claim to have seen
what it could not. *Reason:* a driver can free a dead process's memory a moment after the process is gone,
and the next engine's check of the card (D-F10-76) would then fail for a reason that is about to stop being
true.

**D-F10-79 — The program an instance runs is one of three kinds, and it is checked the same way.**

| Kind | What `exec.bin` names | Checked against | Systems |
|---|---|---|---|
| unpacked | a program of an archive (as since M3) | the nearest `.fire-manifest.json` above it (D-F10-48) | all |
| a Python environment's | the interpreter of an environment a `py_env` step made (F04, D-F04-143; the knowledge base's `KR-45`), under that environment's folder | the manifest the `py_env` step writes for the environment, in the same format as an unpack's, with the interpreter marked as a program (`AR-F04-M6-1`) | all |
| container | no program: `exec.container` names the image by its pin (`R-F-M6-9`) | the image's digest, as the runtime reports it, against the pin (D-F04-131's `holds`) | Linux (D-F10-81) |

For the first two the launcher, the containment, the environment built from nothing and every step of a start
are what they were. *What the check of a Python environment is, and is not.* As for an unpacked engine
(D-F04-33), the program is checked immediately before every start; the modules it loads are not — they are to
an interpreter what libraries are to a native program. The environment's home and caches are inside the
instance's folder (D-F10-10), so a person's own packages are not on its path.

**D-F10-80 — The names that change what an interpreter loads are reserved.** `ENV_RESERVED` (D-F10-33) gains,
on every system and without regard to case: `PYTHONPATH`, `PYTHONHOME`, `PYTHONSTARTUP`, `PYTHONUSERBASE`,
`PYTHONEXECUTABLE`, `PYTHONPLATLIBDIR`. *Reason:* the rule of D-F10-10 — no name that changes what code a
process loads — said `LD_` and `DYLD_` for the loaders of native programs; these are the same thing for the
interpreter, and a definition could otherwise point a verified interpreter at unverified code.

**D-F10-81 — A container is an instance on Linux, and nowhere else in M6.**

- *Start:* through F04's `Containers` trait (D-F04-131), which gains `run_detached`, `inspect`, `stop` and
  `list` (`AR-F04-M6-2`). The container is named `ever-fire-<service_id>` and carries two labels:
  `co.ever.fire.root=<the SHA-256, in hexadecimal, of the state root's real path>` and
  `co.ever.fire.service=<service_id>` (beside D-F04-139's `co.ever.fire.run` of a step's container); the image
  is given by its digest; its one port is published on `127.0.0.1` only, at
  the port Fire chose (D-F10-12), to the port inside that the definition states; the model's file is mounted
  read-only and the instance's folder read-write, and nothing else of the machine; the device selector of
  D-F10-63 is an environment value inside, with the cards given by D-F04-131's words. Readiness, the proof and
  the loopback check are the same steps against the published port.
- *Containment is the runtime's, not Fire's.* A job object or a process group holds no container, so a hard
  kill of Fire leaves it running. When a supervisor opens, it lists the containers carrying this state root's
  label and stops and removes them — the reconciliation of D-F10-21 by the runtime's own records, never by a
  name alone.
- *What is not measured:* a container's `ProcessSample` has every counter absent, and its `scope` is the new
  `SampleScope::Container`, which says why (its processes are the runtime's, not Fire's children); the claim
  is still checked and counted.
- *Network:* a container is started on the runtime's default network and is **not** confined in M6; its
  confinement says so with the new note `CONTAINER_NETWORK` (D-F10-70's closed list grows by one), and the
  review shows it (D-F10-71's table grows by its row).
- *Why Linux only.* On Windows and macOS a container runs inside a virtual machine the runtime manages: its
  ports, its cards and its memory are that machine's, and neither a claim nor a card can be checked from
  outside it. A definition whose only way to run is a container is offered there by no plan (F04's variant
  selection, by its predicates), and F04's resolve, which has the definition (D-F10-45), refuses it there
  with `LIFECYCLE_NOT_BUILT`.

**D-F10-82 — `external` services stay out until M7.** Driving an engine a person already runs as a
service of their own is adoption: Fire would stop and start software it did not install, and its previous
settings must be recorded for undo. That belongs with the per-user service and the adoption Q-F10-2 already
moves to M7; M6 serves every model type with engines Fire starts itself.

**D-F10-83 — Every kind of engine proves its start with a request of its own kind.** Nothing in this crate
changes: a definition's `proof` is a request of the release, with its body. What M6 asks is that every
service definition of a slot other than `text` states one — an embedding of a word, a transcription of a
second of the fixture recording, a short sentence spoken, the smallest image at the fewest steps the model
allows (`R-F-M6-10`) — because an image server that answers its health route over a model that will not load
is exactly what D-F10-15 is for. Until a definition states one, its instance is started and its status says it
was never proven, as before.

**D-F10-84 — Limits, added.** `release_poll` 250 ms, `release_wait` 10 s.

- **A-F10-32** With a recording device-memory reader: a claim on a card above its free memory is
  `MEMORY_NOT_AVAILABLE` with the device and both figures and no process; an unreadable card proceeds with the
  view unknown; a claim on unified memory is compared with the system's available memory.
- **A-F10-59** (D-F10-141) A claim on shared memory with a floor, of a process and of a container: a byte above
  what the floor leaves is `MEMORY_NOT_AVAILABLE` with the claim, what is available, what has to stay and how much
  to free, with no process or container made and the sentence in the instance's log; at exactly that much it
  starts; after the available memory falls, the floor is worked out again and another engine that runs is named
  with what it holds; once `short_bytes` more is available the same instance starts; an unknown view goes on; a
  claim without a floor is refused and started exactly as before. A setup keeps the floor out of the room it
  estimates again for, and its message says what to free.
- **A-F10-33** Two load requests sent at once start one after the other; `held()` per device equals the sum of
  the claims of the instances starting, ready or stopping; one instance's end leaves the other ready; a
  `LoadReport` taken beside another instance names it in `beside`.
- **A-F10-34** With a recording card reader: a stopped instance's release completes when its process leaves the
  card's list, not before; with a list that stays `null`, at the process's end with `RELEASE_UNOBSERVED`; with
  the process still listed after `release_wait`, the same note.
- **A-F10-35** An interpreter of a Python environment whose manifest marks it as a program is started through
  the launcher and contained; one byte of it changed is `MANIFEST_MISMATCH`; each name of D-F10-80, in any
  case, is `ENV_RESERVED` at `register`.
- **A-F10-36** Over a recording `Containers`: a container instance is run with its name, its two labels, the image
  by digest, the port on `127.0.0.1` only and the two mounts; it is stopped with its grace; a supervisor that
  opens with a labelled container of its root stops and removes it and leaves one of another root alone; its
  confinement holds `CONTAINER_NETWORK`; on Windows and macOS such a definition is `LIFECYCLE_NOT_BUILT`.
- **A-F10-37** `cargo clippy -p fire-engines` is clean for the host, `x86_64-unknown-linux-gnu` and
  `aarch64-apple-darwin` with the container path compiled on Linux only.

What only a machine proves (it waits for test machines of each kind): that a card's memory is given back as its list says, on NVIDIA, AMD and Intel
cards, on Windows and Linux; that a speech, an image and a text engine run side by side on one card within
their claims; that a container engine is served on a Linux machine with a runtime and a card; that a Python
environment's engine runs on a Mac. Nothing here has run on a card.

*What this section needs from its neighbours* (numbered `…-M6-k`, as in F11 §11.12):

- `AR-F02-M6-1` `fire_probe::os::free_gpu_memory()` (D-F02-24) answers for every vendor whose library the full
  probe reads free memory from — not NVIDIA's alone, as today — keyed by the stable ids `gpu::assemble` builds,
  each reading with the probe's deadline; a card whose library gives no figure has no entry.
- `AR-F04-M6-1` `py_env` itself (D-F04-143), and its effect writes the environment's
  manifest in the unpack format beside `.fire-env.json`, the interpreter marked as a program, so that D-F10-48
  finds it.
- `AR-F04-M6-2` `Containers` gains `run_detached`, `inspect`, `stop` and `list` by label; the fake records
  them; the command's real one uses the runtime's own program, as D-F04-131 does.
- `AR-F15-M6-2` `fire engines verify [<service_id>]`: every file of an engine's manifest checked by hash, with
  what differs listed — the whole check D-F10-79 does not make at every start.
- To the knowledge base: `R-F-M6-8` a result row's `conditions` gain `engines_beside`, how many other engines
  were loaded while it was measured; `R-F-M6-9` `service.schema.json`'s `exec` gains `container { image, port,
  gpus? }`, the image as a pin's id and the port the server listens on inside; `R-F-M6-10` every service
  definition of a slot other than `text` states a `proof` that is a request of its own route.

| # | Question | Default applied |
|---|---|---|
| **Q-F10-12** | Should two loads be allowed at once when their claims are on different devices? | No in M6: one load at a time keeps every check and every `LoadReport` about one load; a machine with two cards and two on-demand engines pays one load's wait. |
| **Q-F10-13** | A container's network is not confined. Refuse a container definition that states `network: none`? | No: it is started, and the confinement and the review say `CONTAINER_NETWORK`. Confining it needs an internal network and a relay of Fire's own, which is M7's at the earliest. |
| **Q-F10-14** | Should a Python environment be checked whole at every start? | No: the interpreter is, as an engine's program is (D-F10-79); a whole environment is tens of thousands of files, and checking it is `fire engines verify`'s, run by a person or by a run. |

### 11.1 The card check, `held()`, the release

**D-F10-90 — The readers a supervisor is handed, added.** Beside the memory and device readers (D-F10-56,
D-F10-63), two traits with the probe's reading as the default and a recording fake in every test:

| Trait | Says | Default |
|---|---|---|
| `DeviceMemoryReader::free()` | each card's free memory now, by its stable id — `Err` when nothing could be read | `fire_probe::os::free_gpu_memory()` (`AR-F02-M6-1`, F02 D-F02-70) |
| `CardProcesses::listed(device)` | the process ids the card lists now — `None` when its list cannot be read (D-F02-50's rule: unknown is never none) | `fire_probe::os::gpu_process_ids()` (F02 D-F02-71) |

**D-F10-91 — Step 3, per pool.** The claim's `ram` and `unified` parts are summed and
compared with the system's available memory, as before; each `vram` part is compared with the free memory the
reader gives for its device. The first device whose figure is below its part is `MEMORY_NOT_AVAILABLE` with
`device`, `claimed_bytes` and `available_bytes`, before any process exists. A device the reader does not list,
or a reader that fails, is unknown for that device and the start goes on. `LoadReport.cards_before` holds, in
the claim's order, each card's figure as read (absent where unknown).

**D-F10-140 — What a run does with `MEMORY_NOT_AVAILABLE`, and the readings it hands its supervisor** (F09
D-F09-164). The supervisor answers as D-F10-91 says and decides nothing more. The run
reads `device`, `claimed_bytes` and `available_bytes` from the action's `result` line, ranks the slot again with
the room on that device limited to what was free, and either starts the same model placed to fit — which the
next start checks again here — or stops with the figures; it never starts what step 3 refused. The supervisor a
run opens reads free memory through the readings the run hands the executor (`Executor::with_memory`: the
system's available memory and each card's free memory, which reach `read_memory_with` and
`read_card_memory_with`); without them it reads the probe's, as before. The development stand-in of the
operating system (F15 D-F15-30) gives them from a file of its folder (`memory.json`), read at each start, so a
test says what is free without touching the machine's memory; nothing else reads that file, and a release not
trusted for development never reaches it.

**D-F10-141 — A claim on memory the system lives in keeps the floor the knowledge base states, at every
start** (F06 D-F06-113). Where a graphics processor shares the system's memory, a plan made from the memory
that was available left the knowledge base's margin free, and a start hours later may find that memory taken.
An engine that then takes its claim leaves the system nothing: on such a machine that is a freeze and not a
failed allocation. So a part of the claim may carry that margin (`floor`: an amount in bytes, a share of what is
available in hundredths of a per cent, and what the thresholds keep on top), and step 3 of a process and of a
container asks for both:

- The floor is worked out from the memory available **at that moment**: the larger of the amount and the share,
  and the headroom. The start goes on when the claim fits in what is left, and at exactly that much it fits.
- Below it the start is `MEMORY_NOT_AVAILABLE` before any process exists, with `claimed_bytes` and
  `available_bytes` as before and three figures more: `kept_bytes`, what has to stay available; `short_bytes`,
  how much more has to become available before the same start is not refused (the share grows with it, so it is
  worked out for that amount); and `held_bytes`, what the other instances Fire runs claim of that memory.
- What to free is said in one sentence with those figures, the same in the instance's log and in the run's
  error: stop another engine Fire runs, when one holds some of it, or close programs that use memory.
- *What stays as it was.* A claim without a floor is compared as D-F10-91 says. That is every claim on the
  processor's path, on a card's own memory, under a class rule that answers from the total, and in every record
  written before this decision. A view that is unknown is still neither enough nor too little.
- *Known limits.* The check is one reading before the start: what takes memory while the engine loads is not
  seen. An engine that reserves a share of the device of its own accord takes more than its claim
  (`R-K18-4`), and the floor protects only what the claim says.

**D-F10-92 — `held()`.** `Supervisor::held()` sums, per device named by a claim, the parts
of every instance that is `starting`, `ready` or `stopping`; `claims` lists each instance's part in the order the
instances were registered (their ids sort by time). An instance in those states whose record states no claim is
in `unclaimed`. Because a stop with its release is one call of the thread that owns the supervisor (D-F10-93),
an instance is `stopping` — and held — until its release has completed.

**D-F10-93 — `Supervisor::unload(id)`: a stop, then the release.** It stops as `stop` does
(D-F10-20); then, when the record's claim names a card, it asks `CardProcesses::listed` for each such card every
`release_poll` until no list names the process that ran, for at most `release_wait`. `Released { observed }`:
`true` when every card was seen not to list it (or the claim names no card), `false` — with the line
`RELEASE_UNOBSERVED` in the supervisor's log — when a list could not be read or still named the process when the
wait ended. The process id is the one the stop ended; the wait looks at nothing else. `stop` itself is
unchanged: a run's stops and `shutdown` do not wait for a release.

**D-F10-94 — `Supervisor::load(id)`: a start that counts its failure.** An on-demand start asked by F11's
manager (D-F11-54) is `start`, and on a failure the end is counted against the instance's limit as an end by
itself is (D-F10-19), without a pause and without a restart: the next load is asked for by the next request.
At the limit the instance is `degraded`; a definition that states no limit (`max_in_10_min` absent) has a limit of one failed load, since a limit not stated is never "unlimited" (D-F10-19). Before the process exists, `beside` is set to the instances that are
`ready` then, in id order: a load is never beside itself, and one asked while nothing else runs says so by an
empty list.

**D-F10-95 — The reserved names of D-F10-80.** `PYTHONPATH`, `PYTHONHOME`, `PYTHONSTARTUP`,
`PYTHONUSERBASE`, `PYTHONEXECUTABLE`, `PYTHONPLATLIBDIR` join `ENV_RESERVED`'s table in `env.rs`, compared
without regard to case, on every system: a definition that states one is refused at `register`, before an
instance exists. This much needs no `py_env`.

**D-F10-96 — Limits.** `release_poll` 250 ms and `release_wait` 10 s join `fire_engines::Limits`.

- **A-F10-40** (D-F10-94) Over a recording supervisor: an on-demand load that fails counts one end and is not
  started again by `tend`; at its limit the instance is `degraded`; a load beside a ready instance names it in
  `beside`, and one alone names none.

**D-F10-97 — A probe may send a form and expect an answer that is not JSON** (the knowledge base's K07,
D-K07-13 and D-K07-15; F01 D-F01-48 names both as refused until built). Two shapes of a
definition's `ready` and `proof`, asked at every start like any other probe:

- *`http.multipart`* — a form (`multipart/form-data`, RFC 7578), part by part in the order of their names: a
  written value as text (a number with every digit it was written with), and an artifact as a file — the bytes
  of the pin the release ships in its bundle (`kb_file`), read through `ReleaseFiles::artifact` and checked
  against the pin's size and SHA-256 before they are sent, named by the pin's id. The boundary is drawn from the
  system's random bits at each asking and is one no part holds. A probe states `body_ref` or `multipart`, never
  both (the knowledge base's validator holds it). An artifact the release does not ship, or not as pinned, is
  the release's error and the start does not go on.
- *`expect.body`* — `{ content_type, min_bytes }`: the status, then the answer's media type compared on type
  and subtype without regard to case and without its parameters, then at least `min_bytes` of its body — read
  no further than that, so an answer of audio or an image is never held whole. Never beside `json`.

A recipe's resolve records such a probe as the definition states it (its artifacts by their pins) and does not
refuse it. The stand-in engine gains two routes for the tests, `/standin/form` (each part's name and length) and
`/standin/audio` (1,044 bytes of `audio/wav`).

- **A-F10-41** (D-F10-97) Through the supervisor and the stand-in engine: a proof that sends a form of a written
  value and a shipped artifact holds, the engine having received the artifact's bytes whole; a proof that
  expects `audio/wav` of at least 1,044 bytes holds, and one that expects 1,045 or `audio/mpeg` is
  `PROOF_FAILED`; a form naming an artifact the release does not ship ends the start, and nothing is left running. Unit
  tests: the form's parts and boundary; the media-type and length comparison.

### 11.2 A Python environment's program, a container instance

With F04's `py_env` (F04 §20). The acceptance criteria are §11's A-F10-35 and A-F10-36, as amended here.

**D-F10-100 — A Python environment's interpreter is an engine's program, checked as one** (D-F10-79).
Nothing of the supervisor changes: a definition's `exec.bin` names the interpreter under `envs/` (one path, or one
per system: `bin/python` and `Scripts/python.exe`); the nearest manifest above it is the environment's
(F04 D-F04-151, D-F04-163), so the start's step 1 finds and checks it as it finds an unpacked engine's program, and
one byte of it changed is `MANIFEST_MISMATCH`. The launcher, the environment built from nothing — the names of
D-F10-80 refused at `register` (D-F10-95) — and the containment are what they are for any program. *Proven* with
the stand-in engine: F04's `py_env` copies it as the interpreter of an environment, and a definition whose `bin`
is that copy is registered, started, ready and proven (A-F10-35).

**D-F10-101 — The supervisor reaches a runtime through `fire_engines::ContainerCalls`, typed, never by words.**
Six calls — `holds`, `start`, `inspect`, `stop`, `remove`, `list` — the first and the last four as F04's
`Containers` has them (D-F04-131, D-F04-150), and `start(runtime, &ContainerStart)` in place of `run_detached`:
`ContainerStart { name, labels, reference, publish: (loopback port, inside port), mounts, gpus, env, args }`
(and `secrets`, D-F10-132).
The words of `<runtime> run` are written by F04's container module — the one function that writes every `run`
array a runtime is handed (D-F04-87's rules: detached, never pulled, no privilege, a port on `127.0.0.1` only) —
and the call goes through `Containers::run_detached`: `fire_recipe::exec::InstanceContainers` wraps any
`Containers` as `ContainerCalls`. `InspectedContainer` moves to `fire_types::service` (F04's name is kept as a
re-export). *Reason:* `fire-engines` holds no option string and no address (its discipline test), and a run's
steps and a supervisor's instances reach one runtime through the same `Containers`.

**D-F10-102 — A container instance's record.** `RecordedExec` gains `container: Option<RecordedContainer {
runtime, image, reference, port, gpus }>` — the runtime the profile reports first (F04's `runtime`), the image's
pin, `<image>@sha256:<the pin's digest>`, the port the server listens on inside, whether it is given the cards — and
`bin` is then empty and not written. A record holds exactly one of the two (`register` refuses otherwise). For a
container, `{port}` is optional and is the inside port where a value names it; `{upstream_key}` is one whole
environment value, as a program's is, and reaches the container by its variable's name (D-F10-132; it was refused at
`register` before), and `{upstream_key_file}` is the secret's file in the instance's folder, mounted (D-F10-104). F04's
resolve makes the record on Linux where the profile reports a runtime Fire starts; elsewhere than Linux it refuses the
definition with `LIFECYCLE_NOT_BUILT`, and with no runtime the variant is passed over at selection
(`STEP_KIND_NOT_BUILT`).

**D-F10-103 — A container instance's start** (the ten steps of §4, for this kind).

- *Step 1, the image:* `holds(runtime, reference)` must be the pin's digest; none held, or another, is
  `MANIFEST_MISMATCH` — the image is pulled only by a `fetch` of its pin (F04 D-F04-87), never by a start.
- *Steps 1a, 2 and 3*, as for a program: the device's selector, the load before, the claim against what is free.
- *Step 4:* a loopback port Fire chooses, and the secret when the definition takes one, in its file.
- *Step 5, the container:* named `ever-fire-<service_id>`, labelled `co.ever.fire.root=<the root's hash>` and
  `co.ever.fire.service=<service_id>`. One of that name already there is removed first when it carries this root's
  label (a leftover of this instance) and is `SPAWN_REFUSED` otherwise (it is not Fire's). The runtime is asked
  to start it, published on `127.0.0.1:<port>` to the inside port, with the mounts of D-F10-104, the device's
  selector and the definition's values as environment values, the cards when `gpus` is `all`, and the
  definition's arguments after the image. A refusal is `SPAWN_REFUSED`, with the runtime's sentence in the
  supervisor's log.
- *Step 6:* `container.json` (`ContainerRecord`) with the digest and the start time `inspect` reports, in place of
  `pid.json`.
- *Step 7, ready:* the probes against the port; between two askings `inspect` — a container that no longer runs is
  `EXITED_BEFORE_READY` (its exit code is not known: absent).
- *Steps 8 and 9:* the loopback check and the proof, against the port, as for a program.
- *Step 10, the report:* its `ProcessSample` has every figure absent and `scope: container` (D-F10-81); its
  confinement is `expected(linux, container)`: `NOT_ASKED` and `CONTAINER_NETWORK`.

On every failure after step 5 the container is stopped and removed before the answer, and `container.json` goes
with it.

**D-F10-104 — What a container sees of the machine.** Each path under the state root a value of the definition
names (the model's file, a file a step wrote) is mounted read-only at `/fire/<path>` and handed as that path; the
instance's folder is mounted read-write at `/fire/instance`, and the secret's file is handed inside it. Nothing
else. The root inside, `/fire`, is `fire_types::service::CONTAINER_ROOT`.

**D-F10-105 — Running, stopping, the release, a supervisor that opens.**

- *Tending:* `inspect` says it no longer runs — it ended by itself (exit code absent), restarted as its policy says.
- *Stopping:* `stop(name, grace)`, then `remove(name)`; `container.json` is removed.
- *The release* (D-F10-93): a container's processes are the runtime's, and Fire knows none of their ids, so a claim
  that names a card completes with `observed: false` and `RELEASE_UNOBSERVED`; one that names no card is
  `observed: true`, as for a program.
- *Status:* no `pid`.
- *Opening* (D-F10-81's reconciliation): for each runtime a registered container instance names, `list` by this
  root's label; each container listed whose `inspect` labels name this root is stopped and removed, and said in
  `reconciled()`; one of another root is never touched. A `container.json` left behind is removed.
- *The root's hash* is the SHA-256, in hexadecimal, of the state root's real path as the system gives it.

**D-F10-106 — Linux only, at the edges** (amends A-F10-37). The supervisor's container path makes no system call —
everything is behind `ContainerCalls` — so it is compiled on every system and A-F10-36 runs on the build machine.
A supervisor is handed `ContainerCalls` only by `fire serve` and by a run's executor on Linux; one that has none
refuses a container instance's start with `LIFECYCLE_NOT_BUILT`, as F04's resolve refuses the definition elsewhere.

*A-F10-35 and A-F10-36 in the tests:* A-F10-35 is `fire-recipe/tests/py_env.rs`
`an_environments_interpreter_is_an_engine_checked_as_one` (the stand-in as the tool and as the engine; one byte
changed is `MANIFEST_MISMATCH`; the reserved names are D-F10-95's unit tests). A-F10-36 is
`fire-engines/tests/containers.rs` over a recording `ContainerCalls` whose `start` starts the stand-in engine on the
published port in the runtime's place: the name, the two labels, the image by digest, the port on `127.0.0.1` only,
the mounts; ready and proven; stopped with its grace and removed; a supervisor that opens with a labelled container
of its root stops and removes it and leaves another root's alone; `CONTAINER_NETWORK`; an image not held is
`MANIFEST_MISMATCH` with nothing started; no `ContainerCalls` is `LIFECYCLE_NOT_BUILT`. F04's half —
`InstanceContainers` writes the array word for word, a definition on Windows is `LIFECYCLE_NOT_BUILT` — is
`fire-recipe/tests/containers.rs`.

**Not proven here (it waits for test machines):** a real runtime starting a real image with a card on a Linux
machine; a real Python environment's interpreter serving on Linux, macOS and Windows.

### 11.3 A proof's form field read from a file of the release (F04 §21)

**D-F10-107 — A probe's form may send the text of a file of the release** (amends D-F10-97; F04's D-F04-167; the
knowledge base's D-K07-41). The knowledge base's schema gives a definition's `ready` and `proof` the form of a
recipe's request, so a probe's `http.multipart` reads the same three shapes: a written value, an artifact, and
`{ text_ref: <path> }`. The supervisor reads that file through `ReleaseFiles::body`, as it reads a `body_ref`, and
sends it as a plain field (no file name, no content type) with its bytes as they are — nothing substituted, a
brace a brace. A file the release does not carry, or one that is not UTF-8, is the release's error
(`SupervisorError::Release`) and the start does not go on. F04's `check` holds a definition's `text_ref` as it
holds a recipe's (D-F04-168). The stand-in engine's form route also answers the text of each part that came as a
plain field (`{"parts":{…},"fields":{"<name>":"<text>"}}`), so a test sees what arrived.

- **A-F10-42** (D-F10-107) Through the supervisor and the stand-in engine: a proof whose form sends an artifact and
  a `text_ref` holds, the engine having received the file's whole text — braces, quotes and a line break — as a
  field of the file's length, and the artifact as a file, not a field; a `text_ref` the release does not carry,
  or a file that is not UTF-8, ends the start with nothing running.

### 11.4 M7 — an engine's live sample, and its state moves as events (F18's `AR-F10-40`)

**D-F10-108 — The live sample reaches the sampler through the owning thread** (F18 D-F18-49). `fire serve`'s
supervisor lives on one thread (D-F12-47), which says what the instances are after every look; it now also takes
`Supervisor::sample` of each running instance then and keeps it, with its moment, beside their states. F18's
sampler reads that, and a sample older than its tick counts as none.

**D-F10-109 — Every state move is a `service` event** (F18 D-F18-50). The supervisor writes one event per move,
with the instance, the two states and a closed reason word, through `fire_telemetry::events::note` on the root
whose lock it holds. Nothing in it names a process, a port or a path.

- **A-F10-43** (D-F10-108) F18's A-F18-23.
- **A-F10-44** (D-F10-109) F18's A-F18-24.

### 11.5 M8 — a number another program answers beyond the loopback address

Step 4 asks for a port free on the loopback address (D-F10-12), and a number another program holds on
another address is free there. When the engine is given that number, step 8 reaches the other program's server
on the machine's other address and reads it as the engine (D-F10-16); the stand-in engine, which binds the loopback
address only, then ends `NOT_LOOPBACK`. A CI runner that keeps a server of its own on its container's address, on a
port the system chose, shows it, and a user's machine can hold such a listener too — a program bound to its network
address — so the start has to guard against it.

**D-F10-110 — A number another program answers beyond the loopback address is not given to the engine** (amends
D-F10-12, makes D-F10-16 hold). Step 4 makes step 8's check once on the chosen number, before the engine exists:
whatever answers on the machine's other address then is not the engine, and that number is passed over for another,
with a note in the supervisor's log, as many times as a taken port is tried again (`port_attempts`, then
`PORT_UNAVAILABLE`). `Started.port_attempts` still counts the starts made, so a number passed over is not in it. Step 8 then
reads an answer there as the engine's. Left open: a program that starts listening on the number between step 4 and
step 8; the window is the engine's load, and nothing seen asks for more. The check costs one connection to the
machine's own address, refused at once, or `ready_poll` where nothing answers at all. How the other address is found
is a seam of the supervisor (`other_address_with`), so a test gives a second loopback address — a listener there
raises no firewall prompt.

- **A-F10-45** (D-F10-110) `tests/supervisor.rs`: `a_port_another_program_answers_on_a_second_address_is_not_given_to_the_engine`
  (everywhere: `127.0.0.2` stands for the other address, a listener holds the first number the chooser gives) and,
  on Linux, `..._on_the_machines_own_address_...` (the address D-F10-50 finds): the engine starts
  on another number, the check is made, the note names the number passed over. Without step 4's check both end
  `NOT_LOOPBACK`. `bound_to_every_address_is_ended` still holds.

### 11.6 M8 — an engine under an account of its own, in system scope (F19)

**D-F10-111 — The launcher may change the user, and the supervisor decides when** (F19 D-F19-62, D-F19-64).
`LaunchSpec` gains `run_as`: a user and group, or none. With one, on Linux and macOS the child's group and user are
set before its program and its extra groups dropped, ahead of D-F10-11's and D-F10-66's own steps in the child;
Windows is §11.7. The supervisor sets it only for an engine of a root at system scope, from
the `EngineAccount` it was opened with or handed (`Supervisor::run_engines_as`), after it carried out the plan of
F19 D-F19-62 for the instance's folder; at user scope it reads no account and the launch is as before. `PidRecord`
gains `account` (F19 D-F19-62). The stand-in engine gains `--read LABEL PATH`, which says `read` or `could not
read` with the label and never the path, as `--write` does (D-F10-74). Proven as F19 D-F19-64 says. After that
plan the supervisor carries out F19 D-F19-79's for the `path` values the start hands the engine — a model's file
is the store's, which D-F19-62's plan does not reach — for a container instance as for a program. On Windows
the launcher is handed the state root beside the folder, so that a step's folder is made low (D-F10-86) through
handles reached from the root, and never by its path a second time (F19 D-F19-77).

### 11.7 M8 — the account on Windows, for steps, builds and containers, and shown (F19)

**D-F10-112 — Who `run_as` reaches, and how on Windows** (amends D-F10-111; F19 D-F19-68 … D-F19-71).

- `RunAs` gains `name`, the account's name. On Windows the launcher uses `run_as` too: it logs the account
  on without a password and creates the program with its token, as F19 D-F19-68 says, in the same job, with the
  same handles and flags; a step's or a build's token is made low as D-F10-68's is, and its folder's list names the
  account instead of Fire's own. Linux and macOS are as D-F10-111 says.
- A `run` step's and a build's program get `run_as` from `fire_engines::StepAccount::prepare`, which looks the account
  up at a system root, carries out F19 D-F19-69's plan for the step's folder and gives the folder back once the
  program has ended (`StepAccount::give_back`); a build's folder is checked in the give-back's own walk
  (`StepAccount::give_back_checked`, F19 D-F19-76). The launcher itself is unchanged by it.
- `ContainerStart` gains `user`, `<uid>:<gid>`, which fire-recipe's `run` array writes as `--user` after `--name`;
  the supervisor sets it, with `HOME`, as F19 D-F19-70 says. `ContainerRecord` gains `account`.
- `ServiceStatus` gains `account` (F19 D-F19-71), kept with the running start beside its confinement.
- The stand-in engine gains `--ids`, which says the user and group it runs as (`standin: ids <uid> <gid>`, from
  `/proc/self` on Linux; `standin: ids unknown` elsewhere). Proven as F19 D-F19-72 says.

**D-F10-113 — The launcher sets a child's groups, and a container's** (amends D-F10-111; F19 D-F19-74,
D-F19-75). `RunAs` gains `groups`, at most two group ids. On Linux and macOS the launcher changes the child's
identity itself, in the child, ahead of D-F10-11's and D-F10-66's steps: `setgroups` with those groups (none drops
every group, as before), `setgid`, `setuid`. The standard library's `gid` and `uid` are not used for it:
they drop every group. A system that refuses `setgroups` (`EPERM`) is let through only where the start changes
nothing of who the child is — the user and the group are the starting process's own, real and in effect, and
there is no group to give; a test that starts a child as its own account — and that is decided before the
fork (`RunAs::changes_nothing_for`). In every other case the refusal ends the start (`SPAWN_REFUSED`): a kernel
that refuses the groups and allows the user (a user namespace that denies `setgroups`) would otherwise run the
child as the account's user in the groups of Fire's own account. `ContainerStart` gains `groups`,
which fire-recipe's `run` array writes as one `--group-add` each after `--user`; a `container` step's array is
given `--user` and `--group-add` by `StepAccount::for_mounts` (F19 D-F19-75). Windows is unchanged.

## 12. The knowledge base's requests — what an instance may be started with

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. §12.1 is specified in full;
§12.2 is outlined. The shapes are F01 §7.2's.

### 12.1 Scripts, interpreter folders, a state folder, a model folder, shared memory

**D-F10-120 — An interpreter may be the program, and every file a start is handed is checked as the program
is** (`R-K11-2`; changed). Nothing new is needed to *start* an engine whose server is a script: `exec.bin` is a
program of any unpacked folder under Fire's roots — it never had to be of the engine's own archive — and the
script is an argument written as a `ref: fire_path` parameter, which a start hands over as this machine's
path (F04 D-F04-45). What changes is the check. Before every start, beside the program (D-F04-33, D-F10-48):

- each argument and each environment value of the instance's record that is a path — whole, or after a
  prefix (F04 D-F04-172) — and names an **ordinary file** with an unpack's manifest above it is compared with
  that manifest: a file the manifest does not list, changed bytes and a link are each `MANIFEST_MISMATCH`,
  with the reason a program's check gives;
- a path that names a folder, a stored file (verified by the store) or a file under the instance's own
  folder is handed over as before.

So a script cannot be changed between its unpack and a start without the start saying so, and a definition
cannot forget to ask for the check.

*In the supervisor:* the check runs in the supervisor right after the program's (D-F10-48), on every
attempt. A path value that names nothing yet is handed over as before (the engine says what it lacks), and so is
one with no manifest above it. A listed link is checked as the file it ends at (F04 D-F04-185). The failure is
`MANIFEST_MISMATCH` with the file and how it differs, in the failure's `detail` and the instance's log (D-F10-129).
*Not covered:* a container start (D-F10-81, D-F10-102), whose program is the image's, pinned by its digest. A
handed file is hashed whole at every start, as the program is. That is cheap for the scripts and small files it is
for. If a large handed file ever appears, the hash is to be kept per device, file id, size and modification time,
and computed again only when one of them changes. *What it does not check:* the modules a script imports, which are to an
interpreter what libraries are to a native program (D-F10-79). *What the interpreter may read* is what any
engine may: an engine's reads are not confined, its network is (D-F10-65), and its home and caches are its
instance's folder (D-F10-10). *Order of installs:* none is needed between an engine and a runtime — an
engine's own install variant fetches and unpacks the interpreter's pin, and an unpack that is in place
records nothing.

**D-F10-121 — A program that carries its own interpreter may be told where it is** (`R-K12-8`; changed;
amends D-F10-80 and D-F10-95). Of the reserved names, two — `PYTHONHOME` and `PYTHONPATH` — may be set by a
definition, each to exactly one value: a `ref: fire_path` parameter whose path is a folder **inside the
unpacked folder that holds `exec.bin`** (the folder of the program's own manifest). Checked at `register`:
any other value — text, a prefixed value, a folder of another unpack, of an environment or of the instance —
is `ENV_RESERVED`, as today. The other four names stay refused whatever their value. *Reason:* the rule of
D-F10-80 is that a definition must not point a verified interpreter at unverified code; a folder of the same
verified archive is not that. A list of folders (`PYTHONPATH` with a separator) is not offered: one folder
was asked for, and a joined list would be a value Fire has to split to check.

*In the supervisor:*
- *The check.* `supervisor::interpreter_homes` accepts each of the two names only when its value is a whole
  `path`: no text, nothing after a prefix, no late value such as `{state_dir}`. The path must be strictly inside
  the folder of the manifest above `exec.bin`. It, and every folder between it and the unpack, must be a folder
  on disk, each read without following a link: a link standing where a folder should be is refused, never
  followed, as for the program itself.
- *What is not checked.* The files under such a folder, an interpreter's library, are trusted as the rest of the
  unpack is. They are not hashed at each start, as a handed file now is (D-F10-120). That is how the program's
  own libraries are treated (D-F10-79).
- *When it runs.* At `register`, `restart_as` and `retune`, beside `env::check`, and again at every start.
- *Refused.* A container instance setting either name is `ENV_RESERVED`.
- *Reaching the process.* At a start the two values leave the definition's environment and reach the launcher apart, in
  `LaunchSpec.interpreter`. The launcher adds them after building the environment, and refuses there any other name.
  Every other reserved name stays refused at both places.

**D-F10-122 — `{state_dir}`: a folder of the instance's own that its program may write** (`R-K12-18`;
changed). A fourth reference of a definition's own: `services/<service_id>/state/`, made before the first
start, readable and writable by the account the instance runs as and by no other, kept across restarts and
removed with the instance. It stands as one whole argument or environment value, or after a prefix, and is
filled in at the start like `{upstream_key_file}`; in a container it is the same folder, mounted read-write.
*What already existed:* a path under Fire's roots as an argument or an environment value — a `ref: fire_path`
parameter written as one whole value — for a folder a recipe's own steps made.

*In the supervisor:* `record::state_dir`, `services/<service_id>/state`. A start of an instance that names
the folder makes it first (mode `0700` on Linux and macOS; on Windows it inherits the state root's access
list, which is its owner's alone) and never empties it; a stop leaves it, and `unregister` removes it with
the instance's folder. At system scope the account's plan gains it as a folder of the account's own
(`account::plan`, beside the secret's file; F19 D-F19-62). In a container it is `/fire/instance/state`:
inside the instance's own folder, which is already mounted read-write. **Not proven:** the engines' account
writing it on a real system-scope install, on each system (not yet run on real hardware).

**D-F10-123 — An instance may be handed its model as a folder** (`R-K12-7`). A record's
`{ "path": "store/folders/<id>" }` (F04 D-F04-175, F05 D-F05-34) is handed over as this machine's path, like
any path. `ServiceSpec.artifact` stays the build's main pin. For a container instance (D-F10-81) the folder
is what is mounted read-only in the model's place, and the value names its path inside. A folder is not
compared with anything at a start: its files are the store's, verified when stored and when laid out.

*In the supervisor:* nothing new carries a folder — it is a `path` like any other, whole or after a
literal, in an argument or an environment value, and a container is given it by the mount every `path` gets:
read-only, once, at `/fire/store/folders/<id>`. What is new is what a start refuses: a record that still
holds `{ "stored_folder": … }` was never turned into a path, and is not registrable, as one that holds
`{ "stored": … }` is not. The stand-in engine has `--load-file LABEL FOLDER`: it reads the file `LABEL`
under `FOLDER` before it listens and ends if it cannot, so a test's start is ready only when the engine found
every file of its model under the one path it was handed. **Not proven:** a real engine loading the folder,
and a container runtime mounting one (not yet run on real hardware).

**D-F10-124 — A container instance states its shared memory** (`R-K12-10`). `exec.container.shm_mib` is
handed to the runtime as the container's shared-memory size, through `Containers::run_detached`, and is
recorded (`RecordedContainer.shm_mib`). Absent: the runtime's default. It is never the host's own shared
memory, and it is not added to the claim: what an engine holds beside its model is its article's buffer
terms (F06), and a definition that states a size for which no term accounts is the knowledge base's to
correct.

*In the supervisor:* `RecordedContainer.shm_mib`, written only when the definition states one, so every
record without it keeps its bytes; `ContainerStart.shm_mib`; and in the one place a runtime's `run`
array is written (`fire-recipe` `exec/container.rs`), `--shm-size <n>m` after the cards and before the
environment, for Docker and Podman alike. `check` already holds the size to the schema's bound.
`Member::SharedMemory` is off the not-built list. **Not proven:** a runtime on a Linux machine giving a
container that size (not yet run on real hardware).

- **A-F10-50** (D-F10-120) With the stand-in engine unpacked beside a text file its manifest lists: a start
  handed that file as an argument, as a prefixed argument and as an environment value succeeds; with one byte
  of the file changed each is `MANIFEST_MISMATCH` and no process is made; a file the manifest does not list is
  refused; a folder and a stored file are handed over unchecked.
- **A-F10-51** (D-F10-121) `PYTHONHOME` set to a folder inside the program's unpacked folder is accepted and
  reaches the process as an absolute path; set to text, to a folder of another unpack and to the instance's
  folder it is `ENV_RESERVED`; `PYTHONSTARTUP` is `ENV_RESERVED` whatever it is set to.
- **A-F10-52** (D-F10-122, D-F10-123) `{state_dir}` reaches the stand-in engine as a folder it can write, is
  the same folder after a restart and is gone after `unregister`; a folder of several files reaches it as one
  path under which it reads each file; over a recording `Containers`, the folder and the state folder are
  mounted, the first read-only.
- **A-F10-53** (D-F10-124) Over a recording `Containers`: a definition's `shm_mib` is in the call and the
  record; absent, neither names one.

**D-F10-129 — A start that refuses its program says which file and how.** The program check of a start
(D-F04-33, D-F10-48, and D-F04-185 for links) answers `MANIFEST_MISMATCH`, and says which file of the
folder differs, and how: the reason — the file, relative to the unpacked folder, and the
difference (`missing`, `not_a_file`, `size`, `digest`, `not_a_link`, `link_target`) — is written to the
instance's supervisor log and carried in the start's failure as `StartFailure.detail`, which a run's journal
holds in the action's `start` output. A `run` step already said it in its failure's detail.

- **A-F10-55** (D-F10-129) A start whose program's folder holds a changed file is refused with
  `MANIFEST_MISMATCH`, and the failure and the supervisor's log name the file and the difference.

### 12.2 Outlined

**D-F10-125 — `external` services: registered without being started** (`R-K12-1`; outline; replaces
D-F10-82's deferral). An `external` definition has no `exec`. Registering one
records an instance whose address is the one the scan found answering (F02 D-F02-73) — a loopback address
only — and whose process is not Fire's: no launch, no containment, no port of Fire's choosing, no secret.
`ready` and `proof` are asked of that address; `start`, `stop` and `restart` are `LIFECYCLE_NOT_BUILT` until
a definition can declare how its owner's service is asked to do them, and Fire changes no setting of the
install until every changed setting is recorded for undo. Unregistering forgets the instance and touches
nothing else. Scope `system` is class S3 at registration, as the knowledge base's validator already
computes. §12.4 makes this concrete: an engine already installed is adopted in place, with consent.

**D-F10-126 — A start on a card says whether the card is used** (`R-K11-9`; changed; outline; not built).
After the proof of a start whose claim names a card, the card's own list of processes (F02 D-F02-50,
D-F02-60) is read as D-F10-78 reads it: the instance's process listed with memory is the proof; not listed is
the start failure `CARD_NOT_USED`, which a variant's `on_failure` can answer with another variant; a list
that cannot be read is the note `CARD_USE_UNOBSERVED`, never a failure. No pattern over an engine's log is
read: its words change with every build. **Not provable without a card** (it waits for a test machine).

**D-F10-127 — Declined: device selectors for more servers** (`R-K11-10`). D-F10-63 already reads, for any
definition, how its program numbers devices per backend and the variable the selector is handed in. The two
definitions lack the block; that is content.

### 12.3 Device nodes for a container instance (the knowledge base's `R-K18-1`)

A `container` step can be given a card's device nodes (`devices: [dri, kfd]`, F04 D-F04-131); a container instance
could be given all cards or none (`gpus`, D-F10-102), which is how NVIDIA's runtime hook hands a card. AMD's and
Intel's images take the device nodes themselves — the vLLM image for an AMD card needs `/dev/kfd` and `/dev/dri` —
so they cannot be served as container instances without them (the knowledge base's K18, §6).

**D-F10-128 — A container instance may be given device nodes** (`R-K18-1`; amends D-F10-102 and D-F10-103; not
built).

- *The field.* `exec.container.devices` in a definition: the same closed list a `container` step states
  (`fire_types::recipe::ContainerDevice`: `dri` — the folder `/dev/dri`, every card's direct-rendering and render
  nodes; `kfd` — `/dev/kfd`, the compute node of AMD's driver), each at most once. Absent or empty: none, and the
  record is written as before. It is recorded (`RecordedContainer.devices`) and is part of what the instance is,
  as its image is.
- *To the runtime* (D-F10-103, step 5): one `--device <node>` per entry, after the mounts and before the cards'
  option, exactly as a `container` step's (`exec::container`'s one way of writing a `run`). `gpus` and `devices`
  may stand together.
- *The machine must have them.* Before the runtime is asked, each node is looked up on the host (`/dev/dri` a
  folder, `/dev/kfd` a character device); one that is not there refuses the start as `DEVICE_NOT_FOUND`
  (D-F10-63's code), naming the node, and nothing is run — the runtime's own error for a missing node is not
  read. The probe's facts say the same before a plan is made (F02 D-F02-76: `os.compute_device_access` is
  `file_absent` without `/dev/kfd`); a definition's `when` is the knowledge base's to key on them.
- *Who may open them.* At system scope the container's process is the engines' account (F19 D-F19-70) with the
  card's device groups it is in (`--group-add`, F19 D-F19-74) — `render` owns the render nodes and, on the
  distributions Fire runs on, `/dev/kfd`; `video` the others. So the account's groups are what let the process open
  the nodes it is handed; Fire adds no other group and no capability. At user scope no account and no group is
  given: the image's own user opens them as the runtime maps it (the vLLM image runs as root inside).
- *Not given.* Any other node, a node by a path a definition writes, `--privileged`, a capability.
- *Proven where.* Over the recording runtime on every system: the `run` array with `--device` per entry in the
  definition's order, beside `--user` and `--group-add` at a system root; a definition without `devices` gives the
  array as before; a record carries `devices`. On Linux, in the pipeline's container (no card there): a container
  instance naming `kfd` on a machine without `/dev/kfd` is `DEVICE_NOT_FOUND` and the runtime is never asked.
  *Waiting for a test machine:* an AMD card, a runtime and the vLLM image serving through the nodes.

- **A-F10-54** (D-F10-128) A definition reads and writes `exec.container.devices`; an unknown node and one named
  twice are refused when it is read. Over the recording runtime: the `run` array has `--device /dev/dri` and
  `--device /dev/kfd` after the mounts, in that order; with the engines' account, `--user` and `--group-add` are
  there too; without `devices`, the array is unchanged; `RecordedContainer.devices` says what was asked. A node the
  host does not have (a seam stands for the host in the test) is `DEVICE_NOT_FOUND`, naming it, with no call to the
  runtime. *(The pipeline's Linux container.)* `kfd` is `DEVICE_NOT_FOUND` there, the runtime never asked.

### 12.4 An engine already on the machine

An engine a person installed and runs is used where it is, as a service Fire did not start, and never driven:
this makes D-F10-125 concrete — adopted in place, with consent. Models found on the disk are F05 §13.

**D-F10-130 — An `external` instance is registered at the address the scan found answering, and Fire never
starts, stops, updates or removes what it did not install** (makes D-F10-125 concrete; `R-K12-1`).

- *What may be registered.* A definition of `lifecycle: external`, which has no `exec`, for an install the
  probe found (F02 D-F02-73): the scan item its engine article names in `adopt.scan`, with `running: true` and
  an `endpoint` on the loopback address. Otherwise `register` is refused, naming why: `EXTERNAL_NOT_FOUND` (no
  such install), `EXTERNAL_NOT_RUNNING` (found, not answering: Fire does not start it), or
  `EXTERNAL_NOT_LOOPBACK` (its address is another host's, which Fire never sends to).
- *The instance.* Its address is the endpoint found; it has no process of Fire's, no launch, no containment,
  no port of Fire's choosing and no secret (`auth: none` is the install's own state). The record says
  `lifecycle: external` and the scope, so that every reader knows it is not Fire's. Registration asks
  `ready` of the address, as the definition states it; a definition's `proof`, when there is one, is asked
  after it.
- *Who listens on that port is the install's owner, or nothing is asked of it.* Any account of the machine may bind a free loopback port: while the install's server is not
  running, or restarts, another account's program can take its port, answer its `ready` and its proof, and be
  handed every request Fire routes there. So before each start, and before each request is routed to it, the
  owner of every socket listening on that port on the loopback address — or on every address — is read from the
  system: on Linux the `uid` of the listening socket in `/proc/net/tcp` and `/proc/net/tcp6`; on Windows the
  owning process of the listener in the system's TCP table, and the user of that process's token. The instance
  records the accounts its server may run as (`owners`), set when it is registered: in `user` scope the person
  Fire runs as, who must own the install's files; in `system` scope the install's own service account and the
  system's own accounts. A listener of another account is `EXTERNAL_NOT_ITS_OWNER`, naming the port and both
  accounts; in `user` scope a listener that is not the person Fire runs as is refused the same way. **An owner
  that cannot be read refuses too**: a process of another account that Fire may not query, a table that cannot
  be read, and macOS, where the reading is not built, all fail closed. Refused on a route, the instance is not
  reachable for that request; nothing is started or stopped either way.
- *Its known limits:*
  - *A window remains.* Between the owner's reading and the connection that carries a request, the listener can
    change hands. Reading on every request narrows the window to that one request; it does not close it, and
    nothing short of the server proving who it is would.
  - *A listener of the system's own process* — on Windows the kernel's HTTP service, which listens for programs
    as process 4 — has no token to read, so its owner cannot be read and it is refused. An install served that
    way is not reached until its owner can be read another way.
  - *macOS refuses* every external instance until a reader of who listens on a port is built there.
- *Never driven.* `start` of a registered external instance asks `ready` again and reports, starting nothing:
  `EXTERNAL_NOT_RUNNING` when it does not answer. `stop` and `restart` are refused with `EXTERNAL_NOT_FIRES`,
  as are an update and an uninstall of it: Fire changes no file, setting or process of the install. The
  health loop asks `ready` and marks the instance `unreachable` on a failure — never a restart, never a
  release of its memory. Residency (F11) does not load or unload its models; the engine does.
- *Shown as what it is, and trusted for nothing Fire verifies.* Everywhere an instance is shown — the plan's
  review, the status, `fire engines`, the dashboard, the local API — an external one says `external`, with its
  scope and the install's path: "not installed by Fire — Fire does not start, stop or update it". It is never
  shown as a pinned build or a proven start. A request routed to it says which instance answered: its record's
  `source` names the external instance (F11 D-F11-23). Nothing of its program is checked — no pin, no
  manifest, no digest of its files — and that is said, not hidden. What it says of itself is taken as
  its word and labelled so: its version is the one it answers, not a pin's; nothing about its program, its
  libraries or its updates was checked by Fire; its models are the release's only by the digests of its store
  (D-F10-131). A plan that would rest on a fact only Fire's own start proves — a card used (D-F10-126), a
  confinement, a pinned build — does not count an external instance for it.
- *Unregister and undo.* `unregister` forgets the instance and touches nothing else; it is the registration's
  undo, automatic.
- *Consent and class.* Registration changes nothing on the machine and downloads nothing: class S1 for a
  definition of scope `user`, S3 for scope `system` (the knowledge base's validator computes it so; the
  person who is not the administrator is never asked to adopt the system's service).

**D-F10-131 — The models an external instance serves are the ones its own store holds by a pin's digest**
(with F11 D-F11-118; `R-K12-4`). The store of the install — the scan item of kind `model-store` its article
names — is listed by the probe (F02 D-F02-23). A model of the release is served through the instance only
when a file of that store has the SHA-256 of the model's pin, as F05 D-F05-45 reads a found file; the name the
request carries is the one the store's own records give that file (F11 D-F11-118). The registry holds the
pairs, Fire's id and the store's name, read when the instance is registered and again on each `ready` that
follows a change of the store's records. A model the store holds under no pin's digest is reported and not
offered.

- **A-F10-56** (D-F10-130) Over a fake server on a loopback port and a profile that says the install answers
  there: `register` records an external instance at that address and asks `ready`; with `running: false` it is
  `EXTERNAL_NOT_RUNNING`; with no install `EXTERNAL_NOT_FOUND`; an address of another host
  `EXTERNAL_NOT_LOOPBACK`; a listener on its port of an account not among its `owners`, or one whose owner
  cannot be read (a recording reader stands for the system), is `EXTERNAL_NOT_ITS_OWNER` at its start and is
  not routed to; the system's own reading names the test's own account for the test's own listener, on Linux
  and Windows; the status and `fire engines` say `external` with its scope and path, and its version
  as its own word; `start` of a registered instance whose server is gone is `EXTERNAL_NOT_RUNNING` and
  no process is made; `stop`, `restart`, update and uninstall are `EXTERNAL_NOT_FIRES`, and the fake server is
  still answering after each; the health loop marks it `unreachable` and starts nothing; `unregister` leaves the
  fake server untouched.
- **A-F10-57** (D-F10-131) Over a fixture store of the `content_addressed` layout: a model whose pin's digest is
  a file of the store is listed with the store's name; a file of no pin's digest is reported, not offered.
- **Not proven here:** a real install on a machine (not yet run on real hardware): the fake server stands for it.

### 12.5 A container's secret in its environment

**D-F10-132 — A container may be handed its secret in a variable, named in the runtime's command and valued beside
it** (amends D-F10-102 and D-F10-103; built).

*Why.* The publishers' servers for a model folder (the knowledge base's K18) read their key from an environment
variable or from an argument, and none reads a file that holds the key alone. D-F10-102 refused the variable. So a
definition that puts `{upstream_key}` in its `env`, which the signed schema allows and which is right for a program,
could not be registered as a container. The refusal stood on `-e NAME=<value>`: every user of the machine can read the
arguments of the runtime's program. A variable that is only named puts nothing there.

*What is done.*

- `ContainerStart` gains `secrets`: the secret by the name of each variable the definition puts it in. It is typed
  `SecretValue`, so a start that is written out never shows it, and it is never in `env`.
- The one function that writes a `run` array writes `-e NAME` for each, after the other values and before the image.
- `Containers::run_detached` takes the values beside the array, and the real one sets them in the environment of that one
  process, the runtime's program. They are never set in Fire's own environment.
- Every start makes its secret anew (D-F10-13), one after a crash and a tuning's trial included. Fire asks no runtime
  to restart a container, so none comes back with an old one: the container is removed and another is run.
- A runtime's refusal is written to the supervisor's log through a redactor that knows the secret.

*What each runtime does with a name alone* (its own documentation of `run`, read in December 2026):

| | `-e NAME`, set where the runtime's program runs | not set there |
|---|---|---|
| Docker | the container gets that value | the variable is unset in the container |
| Podman | the container gets that value | not set. A name that ends in `*` is every variable that begins so |

So the variable of a container's secret must be letters, digits and underscores, or the definition is refused: the
signed schema's own names are narrower still, and a `*` would hand the container Fire's own environment. The value also
stands in the environment of the runtime's program while that starts the container. A name that program reads for
itself (`DOCKER_HOST`, say) would make the start fail; nothing looks for one.

*Who can read it.*

- *The command line:* nobody. Podman keeps the command a container was made with and shows it in `inspect`; that has the
  name only.
- *The environment of the runtime's program,* while it or a helper it leaves behind runs: the account Fire runs as, and
  the administrator.
- *`inspect`:* a runtime keeps a container's environment, the value with it, until the container is removed, and tells it
  to whoever may ask. For Docker that is the administrator and the members of the `docker` group, which Docker's
  documentation says has the administrator's rights; for Podman it is the account whose containers they are. Each of
  them can already read the secret's file of D-F10-104: the group by mounting the folder, the account as its owner.
- *The server's own process:* what else runs in the container; from the machine, the account the process runs as and
  the administrator.
- *The container's own log,* which the runtime keeps and Fire does not read: a server that prints its settings when it
  starts prints its key there. Whether one does is for its definition to say, with the switch that stops it.

*What else was weighed.* A file of variables (`--env-file`), its owner's alone and deleted after the start: `inspect`
shows the same, and the secret is on the disk for a moment and stays there when Fire is killed in it. A runtime's own
store of secrets: Docker has it for swarm services only, and Podman's is one more thing to create and remove for each
start. A shell in front of the server that reads the file: it is the publisher's image, whose entrypoint Fire does
not replace, and a command line Fire never writes.

*What stays refused,* for a program and a container alike: the secret as an argument, and the secret after a literal
(D-F04-172). `{upstream_key_file}` is as it was, and a definition whose server reads a file should say it. Nothing
changes for a program.

*A server that reads its key from neither* (the knowledge base's `R-K18-3`: a line of a settings file, or an argument).
A variable does not write a file, so this decision gives such a server no key. The secret's file (D-F10-104) could: a
definition would state the text before the secret and how the file's name ends, and Fire would write both where it writes
`upstream.key`. That is a new member of the signed schema, of an instance's record and of what is generated from both, so
it begins in the knowledge base. D-F10-142 builds it.

*Not proven here (it waits for a Linux machine with a runtime):* a real `docker` and a real `podman` handing the variable
on, what `inspect` shows there, and a server of K18 refusing a request without the key. Whether a Docker daemon
that its administrator set to log requests writes a container's environment into its own log is not stated in
its documentation.

- **A-F10-58** (D-F10-132) Over the recording runtime and the stand-in engine, which refuses a request without its key:
  a definition with `{upstream_key}` in its `env` is registered, started, ready and proven; the key is in
  `ContainerStart.secrets` under its variable and in none of the other values, the arguments, the labels or the mounts;
  no file under the state root holds it, with the record, `container.json` and the logs among them, and the record names
  the reference; after the container ends by itself the next one has another key, and the first is refused. A runtime
  that refuses and repeats the key leaves none of it in the log. The secret as an argument, after a literal, or in
  a variable whose name is more than letters, digits and underscores is not registered. The `run` array names the variable
  without `=`, for both runtimes. The command's real call hands a program the value in its environment (the system's
  shell stands for the runtime) and Fire's own environment does not have it.

### 12.6 A secret in a settings file

**D-F10-142 — A definition may state the form of the secret's file: the text before the secret, and how the file's name
ends** (the knowledge base's `R-K18-3`; amends D-F10-47 and D-F10-104; built).

*Why.* A server that reads its key only as an argument or as a line of a settings file took none from Fire:
D-F10-13 refuses the argument, and `{upstream_key_file}` named a file that holds the key alone. Its port stayed open to
every program on the machine. SGLang is one: at 1.0.0 it reads `api-key: <key>` from the file `--config` names,
and only when that name ends in `.yaml` or `.yml`.

*What a definition states.* `exec.key_file: { text_before, name_ends }`, both required, beside an `exec` that uses
`{upstream_key_file}`. It is the same for a program and for a container.

- `text_before` is one to sixty-four characters of printable ASCII without braces. A line break or any other control
  character does not read, so a definition cannot put a setting of its own above the key, and the text is no template.
- `name_ends` is a dot and one to eight lowercase letters or digits. The name Fire writes is `upstream.key` and the
  ending, in the instance's folder: no definition names a folder or another file.

*What is done.*

- The file holds the text, then the secret, and nothing after it. Everything else is D-F10-47's: a new secret at every
  start, the file readable by its owner only, its path handed to the engine and its content never, and at system scope
  the account's own (F19 D-F19-62).
- `clear_running` removes `upstream.key` and every `upstream.key.<ending>` of the instance's folder, so a file that a
  Fire which was killed left behind goes at the next opening, whatever the definition says by then.
  Only endings accepted by `name_ends` are reserved. Keep unrelated files such as
  `upstream.key.yaml.example` even after an interrupted start.
- The redactor knows the secret itself, not the line it stands in, and knows it before the process or the container
  exists. An engine that cannot read its settings and quotes them does not bring the key into `engine.log`, and a runtime
  that repeats them in its refusal does not bring it into `supervisor.log`.
- `RecordedExec` gains `key_file`, written only when the definition states one: every other record keeps its bytes. A Fire
  from before this decision that finds such a record passes the member over, hands the engine `upstream.key` with
  the secret alone, and the engine refuses the name or the content: the start fails, and no port opens without a key.
- A form with nothing that uses `{upstream_key_file}` is `RECIPE_INVALID` in F04's check and refused at `register`.

*What an older Fire does with a release that has the member.* `exec` is a closed object, so that one service does not
read, and the variant that registers it is passed over (`VARIANT_NONE`, with the member's name). The release is synced
and every other engine is planned as before: seen with the Fire from before this decision and a release whose folder
model names the engine. The knowledge base raises its floor all the same (F03 D-F03-55): the Fire that reads the member
is **0.4.0**, and an older one refuses the release (`FIRE_TOO_OLD`) and keeps the one it has.

*What was read of SGLang* (its published package 1.0.0; nothing of it was run):

- The file's settings are merged into the argument list inside the process. No program it starts is given them.
- It logs its arguments when it starts, with the key taken out. A settings file that is no valid YAML could be quoted in
  its own log, which a container's runtime keeps and Fire does not read; a checked text and a hexadecimal key are always
  valid.
- `/health`, `/ready` and `/metrics` answer without the key, so the readiness probe is as before. The completions, the
  models and the routes that empty its cache or end a request ask for it.

*What else was weighed.* A template with the secret anywhere in it: more than any server read so far needs, and a
second place where text and a secret are joined. A text after the secret, for JSON: the same. A list of known formats
(`yaml`, `env`): each is a release of Fire away, and the knowledge base is where an engine's facts live.

*Not proven here:* a real `docker` or `podman`, and SGLang refusing a request without the key.

- **A-F10-60** (D-F10-142) With the stand-in engine told to take its key from a settings file and from nowhere else, as a
  program and over the recording runtime: it is started, ready and proven; it answers with the key and refuses without;
  the file holds the text and the key, has mode `0600` on Linux and macOS, and is the one file under the state root that
  holds the key; the container's arguments name `/fire/instance/upstream.key.yaml` and nothing handed to the runtime
  holds the key; the next start has another key; the file is gone after the stop, after a refused start, and after a
  supervisor opens over one left behind. An engine and a runtime that quote the file leave no key in a log. At system
  scope the account is given that file. A text with a line break, a brace or nothing in it, and an ending that names a
  folder, do not read; a form nothing uses is refused by the check and at `register`. A definition without the member is
  recorded and started as before.

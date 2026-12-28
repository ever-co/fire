# F11 — plan

How [spec.md](spec.md) is built. One new crate, `fire-router`, a library with no listener; one new module in
`fire-types`; and changes in two crates of other specs, which this plan names and does not make.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (addition) | — | none new |
| `fire-router` | `fire-types`, `fire-state` (for `keys.json` and the secret type), `fire-net` (the loopback client) | `serde`, `serde_json`, `thiserror`, `sha2`, `getrandom` (a key's bits); `tempfile` in tests only |
| `fire-net` (addition, F03) | — | none new: the loopback client is the HTTP client the crate already has, configured without TLS, redirects or a proxy |
| `fire-server` (addition, F12) | `fire-router`, `fire-engines` | none new |

`fire-router` does not depend on `fire-engines`: it reaches an instance through its own trait, `Backends`,
which `fire-server` implements over the supervisor. So the router cannot start a process, and its tests need
no real one.

## Modules of `fire-types`

| Module | Contents |
|---|---|
| `endpoint` | `ActiveConfig`, `ActiveSlot`, `KeyRecord`, `KeyStore`, `NewKey`, `ModelCard`, `ModelState`, `RequestTiming`, `AnswerSource`; the two added members of the error document |

## Modules of `fire-router`

| Module | Contents |
|---|---|
| `limits` | `Limits`: every number of D-F11-27 |
| `keys` | making, listing and revoking a key under the lock; the digests F12 compares; the run's key in memory |
| `registry` | `Backends`, `Backend` (state, target, adapter, sequences, context); joining a configuration with the instances' states at the moment of a request |
| `adapter` | reading the engine's adapter from the release or from `service.json`; the conflict; `passthrough`'s path |
| `peek` | reading `model` and `stream` from a copy of a body, with the bound on depth |
| `admit` | per instance: in flight up to `sequences`, the bounded wait, noticing a client that went away |
| `forward` | the request to the engine through the loopback client; the closed lists of headers both ways |
| `relay` | a whole answer, and a stream as it arrives; the last event when an engine fails mid-stream; reading `usage` from a copy of the end |
| `answers` | the table of spec §3.3: one function from a backend's state to an error document; `Fire-Source` |
| `models` | `GET /v1/models` |
| `timing` | `RequestTiming`, `TimingSink`, the ring |
| `router` | `Router::new(configuration, backends, keys, sink, limits)`, `Router::handle(request, client)` |

## The functions other crates call

```text
keys::create(&StateDir, &StateLock, name) -> Result<NewKey>          // F15's command, F12's route
keys::list(&StateDir) -> Result<Vec<KeyRecord>>
keys::revoke(&StateDir, &StateLock, KeyId) -> Result<()>
keys::digests(&StateDir) -> Result<Vec<[u8; 32]>>                    // F12's token comparison

trait Backends { fn lookup(&self, service: ServiceId) -> Backend; }  // implemented in fire-server over the supervisor
Router::new(ActiveConfig, Arc<dyn Backends>, RunKey?, Arc<dyn TimingSink>, Limits) -> Router
Router::handle(&self, DataRequest, &mut dyn ClientStream)            // F12 calls it after its own checks
Router::timings(&self) -> Vec<RequestTiming>                         // F06's client, in the same process
```

`DataRequest` is what F12 hands over once a request is authenticated, routed and read: the route, the key's
id, the body's bytes, the two headers that cross. `ClientStream` is F12's writer: status, the fixed headers,
then a body that is whole or written piece by piece, with F12's write deadline and a way to ask whether the
client is still there.

## What changes in crates this spec does not own

| Crate | Change | Request |
|---|---|---|
| `fire-net` | `LoopbackClient`: plain HTTP to a `127.0.0.1` port taken as a type, a body as a reader, no redirect, no proxy, a first-byte deadline and a silence deadline | `AR-F03-4` |
| `fire-server` | the plane from the path's first segment; token kinds per plane; a body read last; the stream writer; the limits; mounting `Router`; `Backends` over the supervisor (in `fire-cli`'s `serve`, D-F11-38); the keys routes; `active`; `Status` | `AR-F12-6` … `AR-F12-9` |
| `fire-agent` | `active.json` as `ActiveConfig`; the run's own listener from `BENCH` to `VERIFY` | `AR-F09-8`, `AR-F09-9` |
| `fire-cli` | `fire keys` | `AR-F15-3` |

## Phases, and what can run beside what

1. **Types first** (with F04's and F10's, under F01): `endpoint` and its schemas.
2. **Keys and answers** — `limits`, `keys`, `answers`, `models`, `registry` over a backend of the test's own.
   Needs phase 1 only; runs beside F10's launcher and F04's model half.
3. **Forwarding** — `adapter`, `peek`, `admit`, `forward`, `relay`, `timing`, against the stand-in engine
   started directly by the test. Needs the loopback client of `fire-net` and F10's stand-in engine; it does
   not need the supervisor.
4. **Mounting** — with F12: the changes of `AR-F12-6`, then `Router` behind the real listener and
   `Backends` over the real supervisor. This is where the socket tests of spec §6 run.
5. **The run's listener and the path** — with F09 and F15: `fire keys`, the listener of D-F11-26,
   E6 of the path test.

Gate of each phase: its acceptance criteria, `cargo test -p fire-router`, the discipline test, and clippy for
the host, `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`. From phase 4 the gate includes F12's whole
threat-model suite, run against a server with the router mounted: mounting must not loosen one refusal.

## Details that matter

- **A copy is parsed, the original is sent.** `peek` works on a borrowed slice and returns two values; no
  serialiser is ever applied to a request or an answer. A test fails if the crate names one for a body.
- **`usage` from a stream** is read from a copy of the last complete event before the end marker, bounded in
  size; a stream that never states it leaves the counts absent.
- **Admission is per instance**, not per route: a chat request and a completion request to the same engine
  share its sequences.
- **Time** is the monotonic clock; `at` is F01's `Timestamp`.
- **A key in memory** is F01's `SecretValue`; its debug output is `[redacted]`.

## What is deliberately not here

No second listener, no CORS, no keyless access, no rewriting of a body, no token counting, no cache of
answers, no retry of a request to an engine (a completion is not safe to send twice), no file but `keys.json`.
Each is named in spec §2 or §8 with its reason.

## M6 — every model type through one endpoint (spec §11)

How §11 is built. It changes three things of M3 on purpose — a body may be rewritten (`rewrite` only), a
request may ask for a load (on-demand instances only), and the router writes under `jobs/` — and each change has
its own module, so that the discipline tests can keep holding the rest.

### New modules of `fire-router`

| Module | Contents | Decisions |
|---|---|---|
| `routes` | the route table read from `fire_types::endpoint::Route`; `route_of` for every row, the path with a job id | D-F11-39 |
| `form` | the bounded `multipart/form-data` reader: parts by boundary, part headers, the named fields; a form rebuilt with one part replaced | D-F11-40, D-F11-41 |
| `shape` | the public shapes' member names and paths, in one place, for the discipline test | D-F11-60 |
| `rewrite` | the tree that keeps every number's text; `request_map`, `response_map`, `strip_unknown_fields`; an event stream rewritten event by event | D-F11-44 |
| `fill` | timed text (`text`, `srt`, `vtt`, `verbose_json`), `b64_json`, mapped `usage` | D-F11-45 |
| `media` | `audio_to_wav_16k`, `image_to_png`: the decoders behind one function each, the bounds before memory, the panic caught | D-F11-46 |
| `jobs` | `JobRecord` on disk, the job thread (submit, poll, fetch), the reads, removal by key, deadline, size, `job_ttl`, `max_jobs`; the restart rule | D-F11-47 |
| `ws` | the opening with the engine first, the two `101`s, extensions stripped, frames relayed by header, the closes, `max_sessions` | D-F11-48 |
| `residency` | the ledger (devices, budgets, claims held), the choice of what to load and what to unload, least recently used, idle, one load at a time, the waits as tickets | D-F11-50 … D-F11-55 |

`registry` gains `cold` and the routes per model; `answers` gains the reasons of §11.3; `limits` gains the
bounds of D-F11-59; `admit` counts a job and a session as busy; `timing` gains its three members.

### Crates and dependencies

| Crate | Change | Third-party crates added |
|---|---|---|
| `fire-router` | the modules above | pure-Rust decoders under permissive licences — one for each accepted audio format and one image crate with its PNG, JPEG, WebP, GIF and BMP readers, built without their other features; a WebSocket frame header is parsed by hand (two to fourteen bytes) |
| `fire-types` | §11.1's types, under F01's types-first rule (`AR-F01-M6-1`) | none |
| `fire-net` (F03) | a body from a reader; a WebSocket opening; an answer into a file (`AR-F03-M6-1`) | none: the opening is a request and an answer, and SHA-1 for the accept key is the crate's own |
| `fire-server` (F12) | §11.12's `AR-F12-M6-1` … `AR-F12-M6-7` | none |
| `fire-cli` (F12 and F15) | the supervisor thread's `load`, `unload`, tick; `fire models load` and `unload`; `fire status`; `--slots` (`AR-F15-M6-3`) | none |
| `fire-standin-engine` | a mode per body kind: an embedding, a transcription with segments, audio bytes, an image's bytes, a job with a status path, a WebSocket that echoes; each can be told to fail as the M3 modes can | none |

Each decoder's licence is recorded in the third-party inventory (F20) in the same change that adds it, and
`deny.toml` keeps refusing anything that is not permissive.

### The functions other crates call, added

```text
trait Backends {
    fn lookup(&self, service: ServiceId) -> Option<Backend>;            // as in M3 (registry.rs)      
    fn load(&self, service: ServiceId) -> LoadTicket;                   // the supervisor's thread starts it
    fn unload(&self, service: ServiceId) -> ReleaseTicket;              // stops it; completes when F10 says released
    fn held(&self) -> Vec<DeviceHeld>;                                  // F10's held(), for the ledger
}
LoadTicket::wait(deadline) -> Result<(), LoadFailure>                   // an event, never a sleep
Router::residency(&self) -> ResidencyView                               // F12's admin route
Router::load(&self, model) / Router::unload(&self, model)               // the admin's two writing routes
Router::tick(&self, now)                                                // the supervisor thread's timer: idle unloads, job removal
```

### Phases, and what can run beside what

1. **Types first** (with F06's, F09's and F10's M6 types, under F01).
2. **Routes and bodies** — `routes`, `form`, `shape`, the new reasons, `passthrough` on every route, against
   the stand-in engine's new modes. Needs phase 1 and F12's `AR-F12-M6-1` … `-3`.
3. **Rewrite, fill and media** — `rewrite`, `fill`, `media`. Needs phase 2 only; runs beside phase 4.
4. **Jobs and realtime** — `jobs`, `ws`. Needs `AR-F03-M6-1` and F12's `AR-F12-M6-4`.
5. **Residency** — `residency`, `Backends::load|unload|held`, the tick, the admin view. Needs F10's
   `held()` and release (D-F10-92, D-F10-93) and F12's `AR-F12-M6-6`, `-7`.
6. **The path** — M6.1 … M6.8 of spec §11.10, with F09's several slots (F09 §16) and the knowledge base's
   M6 release.

Gate of each phase: the M3 gate (its tests, the discipline test, clippy for the host,
`x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`), F12's threat-model suite against the mounted server
(no refusal loosened, now including a WebSocket opening and a form), and `cargo deny`.

### Risks

| Risk | What is done about it |
|---|---|
| A decoder of a hostile file panics, loops or allocates without bound | bounds read from the header before samples are made; `convert_deadline`; the panic caught at the helper; fuzzing the form reader and each helper over the fixtures in the pipeline's Linux job |
| `rewrite` changes a number or reorders members a client relies on | the tree keeps each number's text and each member's place; A-F11-23 holds seventeen digits |
| A WebSocket relayed as bytes misses a close or a fragmented frame | only frame headers are read, every opcode is relayed, a close is seen in both directions; the stand-in engine's echo mode sends fragments and pings |
| The ledger and the machine disagree after something outside Fire takes memory | both are checked at every load (D-F11-52); the admin's view shows both figures |
| A job's thread outlives its engine | the job thread holds the instance busy, the supervisor's stop ends its connection, the job becomes `failed` with `ENGINE_RESTARTED` or `ENGINE_FAILED` |
| Disk filled by job outputs | `max_job_output_bytes`, `max_jobs`, `job_ttl`; the state root's own disk check (F05) counts `jobs/` |

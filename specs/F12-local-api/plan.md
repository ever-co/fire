# F12 — plan

How [spec.md](spec.md) is built. One new crate, `#![forbid(unsafe_code)]`, synchronous, and one new command in
`fire-cli`.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-server` | `fire-types`, `fire-state`, `fire-probe`, `fire-brain`, `fire-store`, `fire-agent` (the one ranking question, the one projection to an event, the review's type), `fire-telemetry` (the telemetry and sharing documents of spec F18, read through `fire-state`; it opens no socket and starts no process), `fire-kb` **by path with its default features off** (so the TLS stack is not linked, as `fire-estimate` does); `fire-eval` in tests only, to make a real run | `httparse` (the header parser; no dependencies), `subtle` (constant-time comparison; no dependencies), `sha2` (the digest a token is compared by), `getrandom` (launch and session tokens), `schemars` (the OpenAPI schemas), `serde`, `serde_json`, `thiserror`; `tempfile` and `fire-kb`'s `test-support` in tests only |
| `fire-kb` (addition) | — | `schemars`, for a derive on `Status` and `KbPosture` |
| `fire-brain` (addition) | — | `schemars`, for a derive on `BrainSelection` and `BrainKind` |
| `fire-cli` (addition) | `fire-server` | — |

`httparse` and `subtle` are MIT or Apache-2.0 and BSD-3-Clause, pure Rust, and both are already in `Cargo.lock`
through the HTTPS client and the signature verifier: this spec adds no crate to the build.

## Modules of `fire-server`

| Module | Contents |
|---|---|
| `limits` | `Limits`: every number of D-F12-16, with the defaults |
| `error` | `ApiError`, `ErrorClass` (name, number, HTTP status), `Reason`, `ErrorDocument`; the mapping from `StateError`, `KbError`, `ProbeError` and `KnowledgeError` to the codes the commands give |
| `http::request` | `read_request`: the fixed buffer, the deadline, `httparse`; `Request` (method, path, query, the headers the checks read) |
| `http::response` | `Response`, the fixed header set of D-F12-8, the lingering close |
| `guard` | `Authority`: the bound port, the `Host` allow-list, the `Origin` allow-list, the fetch-metadata rule, the credential-in-URL rule |
| `auth` | `Tokens`: the admin digest, launch tokens, sessions; minting, spending, expiry; the constant-time lookup; `Credential`, `Caller` |
| `route` | `Method` (one member), `Reader` (sealed), `Routes`, `Route`, the route templates |
| `view` | `ReadView`: the state root, the build facts, the clock. Holds no lock |
| `documents` | `status`, `machine`, `kb`, `brain`, `catalog`, `ranking`, `runs`: one reader each, over the crates that own the documents; `runs` serves stored text and holds `without_layout` |
| `tail` | where each run's journal has been read up to, and the publishing of its new lines as events |
| `events` | the frame encoder, `Hello`, `EventBus` (bounded per-subscriber queues), the stream loop |
| `openapi` | the document, from `Routes` |
| `server` | `Server::bind`, the accept loop, the connection cap, `ServerHandle` (address, events, stop), the request log |

## Types, in outline

- **`Limits`**: the fields of D-F12-16. `Limits::default()` is the table; tests shorten the deadlines.
- **`ErrorDocument`**: `{ error: { code, exit_code, message, reason?, holder_pid? } }` — field for field the
  document `fire --json` prints.
- **`Status`**: `api_version`, `api_features[]`, `state` (`FireState`), `read_only`, `machine_id`, `scope`,
  `version`, `commit`, `target`, `profile`, `channel`, `schema_version`, `layout_version`.
- **`BrainList`**: `source`, `selected?` (`BrainSelection`), `brains[]` (`BrainRow`: `id`, `title`, `kind`,
  `licence`, `commercial`, `limits?`, `minimum?`, `meets_minimum?`, `evaluated`), `below_minimum[]`.
- **`LaunchToken`**: `launch_token`, `expires_in_s`. **`Session`**: `session_token`, `expires_in_s`.
- **`Hello`**: `api_version`, `heartbeat_s`, `lifetime_s`.
- **`BuildInfo`**: `version`, `commit`, `target`, `profile`, `channel` — handed in by the binary, which is the
  one place that knows them (`fire-cli`'s build script).

## Phases

1. **The boundary**: `limits`, `error`, `http`, `guard`, `auth`, `route`, `server` with one built-in resource
   (`status`) so that every check has something to protect; the threat-model tests over real sockets.
2. **The documents**: `machine`, `kb`, `brain`; the schema derives in `fire-kb` and `fire-brain`; the resource
   tests over a state root synced from a bundle `fire-kb`'s own builder makes.
3. **The stream and the description**: `events`, `openapi`, the checked-in document and its drift test.
4. **`fire serve`**: the command, the exit code, the tests that run the binary and compare each resource with
   its command; the docs page.
5. **With their neighbours**: the catalog route over F05 and F06; the runs routes and the run events over F09.

## What is deliberately not here

No TLS, no HTTP/2, no keep-alive, no request body, no static files, no CORS, no cookies, no configuration of
the listening address, no lock. Each is named in spec §2 with the milestone that builds it.

## M4 (D-F12-52)

The judged catalog's query gains `workload` (`route.rs`, `openapi.rs`); the OpenAPI document and the view's
generated client regenerated.

## M5 — the page, its session, the writing routes (spec §9)

### What goes where

| Where | What | Decision |
|---|---|---|
| `fire-server` `limits` | `max_command_bytes` (16 KiB) beside `max_body_bytes` | D-F12-56 |
| `fire-server` `http::request` | check 3 on the control plane by size; checks 9 to 13w after routing; `Content-Type` read as a closed word | D-F12-56 |
| `fire-server` `guard` | 12w: `Sec-Fetch-Site: same-origin` for a body | D-F12-56 |
| `fire-server` `route` | `Method` gains `Post`; `Writer` (sealed, beside `Reader`): a body type and a function to a `Command`; the second path parameter `{key_id}`; the tokenless page paths | D-F12-53, D-F12-57, D-F12-63 |
| `fire-server` `host` (new) | `Host`, `Command`, `Accepted`, `Refusal`, `Operation`, `SetupState`; `NoHost` | D-F12-57, D-F12-62, D-F12-65 |
| `fire-server` `assets` (new) and `build.rs` | the table generated from `web/manifest.json`, refusing a path outside `assets/` but `index.html`; the page's headers | D-F12-53 |
| `fire-server` `web/` (generated, checked in) | the built page and `manifest.json` | D-F12-53 |
| `fire-server` `documents` | `workloads`, `calibration` (stored), `undo` (the list), `keys` (the list), `status` (`setup`, `operation`, `endpoint.examples`) | D-F12-63, D-F12-65, D-F12-67 |
| `fire-server` `events` | the `operation` and `setup` events, published by the `Host` through `ServerHandle` | D-F12-64 |
| `fire-server` `error` | `conflict` (47), the new reasons, `holder` | D-F12-70 |
| `fire-server` `openapi` | `requestBody`, header parameters, `201`/`202`, the tokenless page paths | D-F12-71 |
| `fire-cli` `commands/serve/host.rs` (new) | the `Host`: one worker thread, the lock at the first write, idempotency, operations, each `Command` mapped onto the command's own function; the setup state worked out after every change | D-F12-57 … D-F12-62, D-F12-65, D-F12-66 |
| `fire-cli` `commands/serve/engines.rs` | stop every instance before a run's first start; read `active.json` again when a run or an undo ends | D-F12-68 |
| `fire-cli` `commands/serve/open.rs` (new) | `--open`: the root created when missing, a launch token minted through the server's own `Tokens`, the `Opener` trait (system, recording fake), the printed fallback | D-F12-54, D-F12-55 |
| `fire-cli` `commands/serve.rs` | `--open`, `--artifact-source`, `--os-standin`, `--download-rate` with their trust rule; `--kb-source`, `--kb-keys` handed to the sync route | D-F12-55, D-F12-59 |
| `fire-types` (F01's "types first", `AR-F01-22`, `AR-F01-23`) | `RunRecord.request_sha256`; the undo report | D-F12-61, D-F12-62 |
| `apps/web` (F13) | `scripts/embed.ts`; the generator reads bodies | D-F12-53, D-F12-71 |

### Order of work

1. **Types first** (F01): `request_sha256`, the undo report. Nothing else waits on F01.
2. **The body and the writers, with a recording `Host`**: every check of D-F12-56 over real
   sockets; every route of D-F12-63 handing over one `Command`; `NoHost` keeping M4's server byte for byte. The
   OpenAPI document regenerated in the same change, so F13 can generate against it at once.
3. **The page** (with F13's `embed`): the manifest, the build script, the headers; the drift check in
   the view's gate.
4. **The `Host`**: the worker, the lock, idempotency, operations, each command over its own
   function; the engines around a run; `--open`; the development flags.
5. **The whole setup through the binary** on the stand-in — the evidence F13 records its
   fixtures from.
6. **Docs**: `docs/local-api.md` (the writing routes, 47, the page and its session, what the browser
   can and cannot be trusted with), `docs/cli.md` (`fire serve --open`).

Specs that touch the same interface: F09's `AR-F09-24` … `AR-F09-26` and F04's `AR-F04-2` are consumed by step 4;
without them, `answers` answers `404` (no `Host` member) and `elevation_requested` is not on the stream — never
stood in for.

### Risks

| Risk | What is done about it |
|---|---|
| The page's build is not byte-for-byte repeatable, so the checked-in copy drifts on every machine | the build is pinned by the lockfile and has no time stamp or absolute path in its output; the drift test runs in the view's gate on Linux and is also run on Windows. If it is not repeatable, the copy is made by the gate and the test compares the manifest's digests instead |
| The `Host` grows into a second run machine | it is a mapping of `Command` onto the commands' own functions and nothing else; a test lists its members against the routes, and a review checks that it decides nothing a command does not |
| A run carried in the server and the engines the server owns step on each other | D-F12-68: everything is stopped before the run's first start and read again when it ends; the path test checks the endpoint before, during and after |
| `sudo` asking on a server's terminal is easy to miss | `elevation_requested` with `prompt: terminal`, drawn by the page as the one alert of the step; the docs say to start `fire serve` from a terminal you can see |
| The lock taken at the first write surprises a person who then runs `fire setup` | the refusal names the server's pid and says the page is changing this machine; `AR-F15-7` removes the surprise |

# F11 — Local endpoint and router

**Status:** written for M3, "the first path, end to end". Built in M3: the model endpoint for text — chat
completions, completions and the list of models — mounted on the local server's own listener; data-plane keys;
the registry of what is configured and whether it can answer; forwarding to the supervised engine with the
bytes untouched, streaming included; admission by the number of sequences the plan was made for; honest
answers when no engine can serve; and what one request leaves behind for the benchmark. **Not built in M3**,
each named in §2: every other route and model type, the other three adapter shapes, loading and unloading on
demand, access without a key, and anything a browser page of another origin could use. It is read with
[F04](../F04-recipe-engine/spec.md) and [F10](../F10-engine-supervision/spec.md). **M6** (§11): every route and
model type, the other three adapter shapes, the media helpers, the job store and the residency manager — built
(§11.13 to §11.17). §12 is outlined.

**Owns:** `crates/fire-router`; in `crates/fire-types`: `endpoint`.
**Depends on:** F01 (the state root, the lock, the secret type), F03 (the adapter of the verified release, and
`fire-net`), F10 (where an instance is reached and what state it is in). F12 mounts it; F06 measures through it;
F09 writes what it reads.

## 1. Why

A person who has set a machine up wants one address to give to the programs that use a model, and wants it to
keep working when the engine behind it is replaced. That address is Fire's, not the engine's:

- **The engine's port is not a product.** It moves on every start, it has none of the checks a local server
  needs against other programs and against web pages, and it speaks whatever that engine speaks this month.
  Fire's endpoint is stable, authenticated, and the same over every engine.
- **An endpoint that hangs is worse than one that says no.** When nothing is set up, when the engine is still
  loading, when it has crashed too often, a client must be told which — at once, with a code — and not be left
  with a refused connection or a request that never returns (D-F11-20).
- **What is measured must be what is used.** A speed measured against the engine directly is a number about
  the engine. The speed a person gets is the one through Fire's endpoint, so that is where F06 measures, and
  this spec says exactly what each request leaves behind for it (D-F11-23).

Fire adds as little as it can on the way through: it does not parse a completion to print it again, and it
does not keep a prompt or an answer anywhere (AGENTS.md rule 6).

## 2. Scope

**In (M3).** `fire-router`: `POST /v1/chat/completions`, `POST /v1/completions`, `GET /v1/models`; the
data-plane key and its store; the registry; the `passthrough` adapter; admission; streaming; the answers of
D-F11-20; `RequestTiming`.

**Not in M3, on purpose.**

| Not built | Why not now | Comes with |
|---|---|---|
| Embeddings, rerank, audio, images, video, realtime, and the two other text shapes some engines also speak | the first path serves one text model; each of the others needs a model type the estimator does not plan yet | M6 |
| The adapters `rewrite`, `submit_poll_fetch`, `ws_proxy`; media helpers; the video job store | no route of M3 needs them | M6 |
| Loading a model when a request arrives, and unloading the least used | one slot, resident; the residency policy has nothing to decide | M6 |
| Access from the loopback address without a key | the design makes it an opt-in for desktop convenience; M3 has no desktop and no switch for it (Q-F11-2) | M7 |
| Any `Access-Control-*` header, so that a page of another origin could call the endpoint | F12 sends none on any path (D-F12-8), and a page that can reach a local model can spend its owner's machine | per-origin, M5 |
| Refusing a request because Fire itself counted its tokens against the served context | counting needs the engine's tokeniser, which is knowledge Fire does not have (D-F11-24) | M6 |
| Keeping usage on disk | F18 owns the files; M3 hands each record to a sink that keeps the last few in memory | M7 |
| More than one request per connection | F12's rule (D-F12-17) stands for both planes | reopened with Q-F12-1 |

**Out, always.** Starting, stopping and restarting an engine (F10). Which engine serves which route, and
under which path (the knowledge base's adapter). The listener, the `Host` and `Origin` checks, and the one
answer to a wrong token (F12). What a benchmark does with a timing (F06).

## 3. The names, once

### 3.1 Types that cross a crate boundary

All in `fire-types`. A figure nobody stated is absent; it is never nought.

| Type | Meaning | Unit | Absent means |
|---|---|---|---|
| `ActiveConfig` | `active.json`: what is configured now. `{ machine_id, run_id, kb_release, at, slots[] }`, each slot `{ slot, engine, model, artifact, service_id, context?, sequences, resident }` | `context` in tokens; `sequences` is how many the engine was started to serve at once | `context` absent: the slot has none. The file absent: nothing is set up |
| `KeyRecord` | one data-plane key as stored: `{ key_id, name, sha256, created, revoked? }`. The key itself is not in it | `sha256` is the digest of the key's text | `revoked` absent: the key is live |
| `KeyStore` | `keys.json`: `{ keys[] }` | — | the file absent: no key was ever made |
| `NewKey` | the one document that holds a key: `{ key_id, name, key }`, given once when it is made | — | — |
| `ModelCard` | one entry of the list of models: `{ id, object, created, owned_by, fire { slot, state, context?, sequences } }` | `created` in seconds since 1970, as clients of this shape expect | `context` absent: as in `ActiveConfig` |
| `ModelState` | `ready`, `starting`, `unavailable` — what a client needs; the reason for the third is in an answer's `reason` | — | — |
| `RequestTiming` | what one request leaves behind (D-F11-23): `{ at, route, model?, key_id?, status, stream, source, in_flight, queued_ms, upstream_first_byte_ms?, total_ms, request_bytes, response_bytes, prompt_tokens?, completion_tokens? }` | milliseconds on the monotonic clock; bytes of body; tokens as the engine's own answer counted them | `upstream_first_byte_ms` absent: the request never reached an engine. A token count absent: the engine's answer did not state one |
| `ErrorDocument` | F12's, with two more members on this plane: `type` and `param` (D-F11-21) | — | — |

### 3.2 Who writes what, who reads it, and where the bytes are

| Document | Bytes live in | Written by | Read by | Served |
|---|---|---|---|---|
| `active.json` | the state root | F09, at `PUBLISH`, atomically; its inverse restores what was there (D-F04-24) | this crate when a server starts; F12 for its status | the file's bytes, untouched, to the admin (`AR-F12-8`) |
| the configuration a run is still proving | memory, as an `ActiveConfig` | F09 | this crate, mounted for that run (D-F11-26) | — |
| `keys.json` | the state root, readable only by its owner | this crate, under the lock, atomically | this crate; F12's token comparison | as a list without digests, to the admin |
| a key | the client's own configuration | — | — | once, in `NewKey`; never again |
| the adapter | `kb/releases/<n>/index/adapters.json`, or `api` in `service.json` | F03; F10 | this crate | never |
| a request's body | memory, for the length of the request | the client | the engine, the same bytes | never stored, never logged |
| an answer's body | not held: forwarded as it arrives | the engine | the client, the same bytes | — |
| `RequestTiming` | memory: the last `timing_ring` records; and whatever the sink does | this crate | F06's benchmark client; F18 later | not served in M3 |

### 3.3 Reasons a request is not served

Each is the `reason` of an error document, beside its class (D-F11-21). The classes and their numbers are
F12's (D-F12-19) and D-F04-40's.

| HTTP | `code` | `reason` | When | `Retry-After` |
|---|---|---|---|---|
| 401 | `unauthorised` | — | F12's one answer; also for an admin or session token on this plane | — |
| 400 | `bad_request` | `LENGTH_REQUIRED`, `BODY_NOT_JSON`, `MODEL_MISSING` | the request itself cannot be read | — |
| 413 | `bad_request` | `BODY_TOO_LARGE` | its body is longer than `max_body_bytes`, judged from the header alone (D-F11-29) | — |
| 404 | `not_found` | `ROUTE_NOT_SERVED` | a path under `/v1` this build does not serve, or one the engine's adapter does not list | — |
| 404 | `not_found` | `MODEL_NOT_CONFIGURED` | the `model` named is not a slot's model | — |
| 503 | `engine_unavailable` | `NOT_CONFIGURED` | nothing is set up for text | — |
| 503 | `engine_unavailable` | `NOT_RUNNING` | the instance is registered or stopped | — |
| 503 | `engine_unavailable` | `STARTING` | the instance is loading | yes |
| 503 | `engine_unavailable` | `RESTARTING` | it ended by itself and its restart is pending | yes |
| 503 | `engine_degraded` | `DEGRADED` | it ended by itself too often and is not started again | — |
| 503 | `overloaded` | `QUEUE_FULL` | every sequence is busy and the wait is full or over | yes |
| 502 | `engine_unavailable` | `UPSTREAM_CLOSED` | the engine closed before it answered | — |
| 504 | `engine_unavailable` | `UPSTREAM_TIMEOUT` | the engine sent nothing within `upstream_first_byte` | — |
| 503 | `engine_unavailable` | `ADAPTER_NOT_BUILT`, `ADAPTER_CONFLICT` | the engine's adapter is a shape M3 does not build, or two places of the release disagree about it | — |

## 4. Decisions

### What the milestone was given

**D-F11-1 — Fire's own endpoint is what clients talk to.** In M3 it serves the text routes in the shape most
local clients already speak — chat completions, completions and the list of models, with streaming — on the
loopback address, under the local server's token rules. The router forwards to the supervised engine, never
makes the engine's own port the product's contract, and says honestly when no engine is running. *Reason:* an
address that changes with the engine, and an engine port with no check in front of it, are the two things a
user must not be handed.

**D-F11-2 — What the estimator measures, it measures here.** Every speed shown so far rests on a proposal.
The first real figures — time to the first token, tokens per second — are taken by F06's client **through
this endpoint**, with a key, over a socket, as any client would. This spec defines what the endpoint leaves
behind for each request (D-F11-23) and takes no part in the benchmark. *Reason:* a figure taken around Fire
is not the figure a person gets.

**D-F11-3 — A timing says how loaded the endpoint was.** A request that waited behind another, or ran beside
one, was measured under that load. So every `RequestTiming` carries how many requests were in flight when it
arrived and how long it waited; how busy the *machine* was is F10's `LoadSample`, which F06 brackets around
what it measures. Neither says whether that was "busy": the thresholds are knowledge-base data (`KR-12`).
*Reason:* a timing with no load beside it is read as a fact about the hardware.

### The listener

**D-F11-4 — The same listener as the control plane.** `/v1/*` is mounted on the socket `fire serve` already
owns; there is no second port. The reasons, in the order they weighed:

1. **One boundary to defend.** F12's threat model — every program on the machine and every open web page can
   reach a loopback port — is as true of a model endpoint as of an admin one: a page that can post to a local
   model spends its owner's machine and reads what it answers. A second listener would need the `Host` check,
   the `Origin` and fetch-metadata checks, the header and connection limits and every test of them a second
   time, and would have them a little differently within a year.
2. **One address to know.** A client is given one base address. A second port is a second number to record,
   to find free, and to explain.
3. **It is what the design and the index already say.** One listener, two surfaces; F12 mounts F11.

What a second listener would have bought is separation, and that is had where it matters instead: by
**credential** (D-F11-5), by **limits** of its own (D-F11-27), and by **route table**. Two things in F12 open
for it and are asked of F12 in §9: a request may now carry a body, on this plane only, and a response may be a
stream that is not the event stream. That is the condition under which F12 said its hand-written HTTP layer
is to be looked at again (Q-F12-1); this spec's position is that it stays, because every reason F12 gave for
it — each limit is ours, one request per connection, no runtime — holds for three more routes, and it is
F12's decision to record.

**D-F11-5 — The two planes are separated by what opens them.** A **data-plane key** opens `/v1/*` and nothing
else. The admin token and a session open `/fire/v1/*` and are **refused on `/v1/*`**, with F12's one answer.
*Reason:* the admin token is the credential that, from M4, can install a driver. A person who pastes a token
into a chat program's settings must not be able to paste that one and have it work; the only token that works
there is one that can ask a model a question and do nothing else. The run's own benchmark needs no exception
(D-F11-9).

**D-F11-6 — F12's checks run first and unchanged.** A request for `/v1/*` passes the connection limit, the
header limit and deadline, `Host`, `Origin` and fetch metadata, and the rule against a credential in the
address, exactly as a request for `/fire/v1/*` does, and is refused by them with the same documents. No
`Access-Control-*` header is sent on this plane either — and one the engine sent is dropped (D-F11-16).

**D-F11-7 — A body is read last, and only where a route takes one.** The order of F12's checks gains its end:
after the token, the path and the method, a route that takes a body requires a `Content-Length`
(`LENGTH_REQUIRED`), refuses one above `max_body_bytes` from the header alone (`BODY_TOO_LARGE`), and only
then reads it, inside `body_deadline`. A request that is not authenticated, or names no route, never has a
byte of its body read. A `Transfer-Encoding` on a request stays refused, as in M2.

### Keys

**D-F11-8 — A data-plane key is 256 random bits, kept as a digest, and shown once.** Its text is `fire_key_`
and 64 hexadecimal characters from the system's random source; its id is F01's `KeyId`. `keys.json` holds the
id, a name the user gave, the SHA-256 of the text and the time; the text is in `NewKey` when the key is made
and nowhere afterwards. A revoked key stays in the file as revoked, so that its id is never given to another.
F12 compares a presented key as it compares every token: hashed, against every live digest, in constant time,
none skipped (D-F12-10). `fire keys create --name <name>`, `fire keys list` and `fire keys revoke <key_id>`
are one-shot commands that take the lock; the same three through the API are asked of F12 (`AR-F12-7`,
Q-F11-8).

**D-F11-9 — A run measures with a key of its own.** While a run benchmarks, tunes and verifies, the router it
mounts holds one more key, made in memory for that run and gone with it. It is never written, never shown,
and opens nothing after the run. *Reason:* the benchmark must go through the endpoint as a client does, and
must not need a key the user made or the admin token.

**D-F11-10 — There is no access without a key in M3.** Not from the loopback address, not for the list of
models, not for a health answer on this plane (Q-F11-2).

### Routes and models

**D-F11-11 — Three routes, exactly.** Paths are compared byte for byte, as F12's are (D-F12-21).

| Route | Body | Answer |
|---|---|---|
| `POST /v1/chat/completions` | the client's JSON | the engine's, forwarded (D-F11-15) |
| `POST /v1/completions` | the client's JSON | the engine's, forwarded |
| `GET /v1/models` | none | Fire's own: `{ object: "list", data: [ModelCard] }`, every configured model with its state |

Any other path under `/v1` is `404` / `ROUTE_NOT_SERVED`. A route is served for a model only if the engine's
adapter lists it; otherwise the same answer.

**D-F11-12 — A model is named by the knowledge base's id, and the registry is two readings joined.** The
`model` a client sends is the model id of a configured slot, as the plan names it. The registry is the
configuration — `active.json`, or the configuration a run is proving — joined with F10's status of each
slot's instance at the moment of the request. Nothing is cached between requests, so an engine that died a
second ago is not `ready` in the next answer. There is no alias, no default model and no matching by part of a
name (Q-F11-5): a `model` that is not configured is `MODEL_NOT_CONFIGURED`, and a body with none is
`MODEL_MISSING`.

**D-F11-13 — The adapter is the release's, and M3 builds one shape.** Which routes an engine serves and under
which path prefix is the engine's adapter: the entry of `index/adapters.json` for the engine when there is
one, otherwise the `api` of the instance's `service.json`. When both are there and differ, the model is not
served (`ADAPTER_CONFLICT`): Fire does not choose between two statements of the knowledge base (`KR-16`). The
one shape built is `passthrough`: the engine is asked at its prefix followed by Fire's own path. Any other
kind is `ADAPTER_NOT_BUILT`.

### Forwarding

**D-F11-14 — Fire reads two fields and changes none.** From a **copy** of the request body Fire reads `model`,
to route, and `stream`, to know how to relay; the copy is parsed with a bound on depth and discarded. A body
that is not a JSON object is `BODY_NOT_JSON`. What is sent to the engine is the client's bytes, the same bytes
in the same order. *Amended by F12 D-F12-94:* one leading UTF-8 byte order mark is skipped before the body is
read, and the engine is sent the body without it.

**D-F11-15 — The answer is the engine's bytes.** Status and body are forwarded as the engine sent them, a
refusal included: when an engine says a request is too long for its context, that is the engine's answer about
that request, and the client gets it unaltered. A header `Fire-Source` says which of the two wrote the answer:
`engine` for a forwarded one, `router` for one of Fire's own. Nothing is parsed and printed again, on either
side — a number written by an engine comes back with every digit it had (the rule of D-F09-37, on this plane).

**D-F11-16 — Headers cross by a closed list.**

| Direction | Passed | Never passed |
|---|---|---|
| to the engine | `Content-Type`, `Accept`, and the `Content-Length` of the body | the client's `Authorization` — Fire's key never reaches an engine — and every cookie, `Origin`, `Host`, and connection header. The per-start secret is added in the way the definition says (D-F10-13) |
| to the client | `Content-Type`; `Content-Length` when the engine gave one | every `Access-Control-*`, `Set-Cookie`, `Server`, and connection header of the engine. F12's fixed headers (D-F12-8) are added, with `Fire-Source` |

**D-F11-17 — The engine is reached through one door, which can only open a loopback address.** The router
asks F10 where the instance is and gets a loopback address, a port and the secret. It connects through
`fire-net`'s loopback client (`AR-F03-4`): plain HTTP, an address that is `127.0.0.1` by its type and not a
string, no redirect followed, and no proxy — a proxy setting in the environment must not send a prompt off
the machine. The router has no other way to open a connection, and a test reads its sources to keep it so
(A-F11-14).

**D-F11-18 — As many requests reach an engine as its plan has sequences.** The memory plan of a slot is for a
number of sequences (`sequences`, one today), and the engine was started for that number (D-F04-15). The
router lets that many requests be in flight to the instance; up to `queue_len` more wait, each at most
`queue_wait`; beyond either the answer is `QUEUE_FULL` with a `Retry-After`. *Reason:* an engine handed more
requests than it has sequences either queues them invisibly or divides its context among them; in both cases
the timing a client sees stops meaning what the plan said.

**D-F11-19 — A stream is relayed as it arrives, and both ends can end it.** When the engine's answer is an
event stream, each read from the engine is written to the client and flushed; nothing is held back for a
whole event or a whole line. The client's write has F12's deadline. A client that goes away — while its
request waits, runs or streams — is noticed within `client_poll`, and the connection to the engine is closed
at once, which is what frees the engine's sequence. An engine that falls silent for `upstream_idle` in the
middle of a stream, or closes without its final event, cannot have its status changed any more: Fire writes
one last event whose data is its error document, and closes **without** the engine's end marker, so that a
client cannot take a cut answer for a whole one.

### Honest answers

**D-F11-20 — When no engine can serve, the answer says which of the reasons it is, at once.** The table of
§3.3 is the contract. Three properties hold for every row:

- it is **Fire's** document, with `Fire-Source: router`, never a refused connection, a reset, or an engine's
  half-written answer;
- it is given without waiting for the engine: a model that is `starting` is not waited for, it is said to be
  starting, with a `Retry-After`;
- it distinguishes what a person must do: nothing is set up (`NOT_CONFIGURED`: run the setup), the engine is
  coming (`STARTING`, `RESTARTING`: wait), the engine will not come by itself (`DEGRADED`, `NOT_RUNNING`:
  look at it).

`GET /v1/models` is served in every one of these states, because it is Fire's own answer: an empty list when
nothing is set up, and otherwise each model with `ready`, `starting` or `unavailable`.

**D-F11-21 — One error document on both planes, with two more members here.** An answer Fire itself writes
on `/v1/*` is F12's document — `{ "error": { "code", "exit_code", "message", "reason"? } }` — with `type` and
`param` added, because clients of this shape read those two. `type` is one of `authentication_error`,
`permission_error`, `invalid_request_error`, `not_found_error` and `service_unavailable_error`, by the class
of `code`; `param` names the field of the body the answer is about, or is null. The message is a fixed
sentence per reason and is built from nothing the client sent (D-F12-13).

**D-F11-22 — The engine's port is never the contract.** It is in no answer on `/v1/*`, in no header, in no
error message, and in no page of the documentation as something to connect to. It is in `pid.json` and in the
admin's view of a service (F10), where the person who runs the machine can see it.

### What a request leaves behind

**D-F11-23 — A request leaves a timing, and never its words.**

| Field | Meaning |
|---|---|
| `in_flight` | how many requests were being served by the same instance when this one arrived |
| `queued_ms` | from the moment the body was read to the moment the request was let through to the engine |
| `upstream_first_byte_ms` | from sending the request to the engine to the first byte of its answer's body |
| `total_ms` | from the moment the body was read to the last byte written to the client |
| `prompt_tokens`, `completion_tokens` | read from the `usage` object of the engine's answer when it has one: in a whole answer, or in the last event of a stream. Fire counts no token itself |
| `source`, `status` | who wrote the answer, and its status |

The record holds no part of the request's or the answer's text, no header and no address. It is handed to a
`TimingSink`; M3's sink keeps the last `timing_ring` records in memory, which is what F06's client reads after
each request of a benchmark to tell Fire's own share of a delay from the engine's. Persisting usage is F18's.

**D-F11-24 — The served context and the sequences are reported, not enforced by counting.** A `ModelCard`
states the context the engine was started with and the number of sequences. A request that exceeds the
context is refused by the engine, and that refusal is forwarded (D-F11-15). Fire does not count a prompt's
tokens in M3: the count is the engine's tokeniser's, and a count of Fire's own would be a second opinion that
is sometimes wrong in each direction.

### The crate

**D-F11-25 — A library with no listener, no process and no engine.** `fire-router` handles a request it is
given: `Router::handle(request, client)`, where `request` is already authenticated, routed and read by F12,
and `client` is where the answer is written. It reaches instances through a trait, `Backends`, that the
server implements over F10's supervisor, so the crate does not link the launcher and can be tested with a
backend of the test's own. It writes one file, `keys.json`. Its sources hold no engine name, no route of any
engine and no field of any engine's answer other than `model`, `stream` and `usage` (A-F11-15).

**D-F11-26 — A run mounts the same router on a listener of its own.** `fire setup` runs with no server. For
`BENCH`, `TUNE` and `VERIFY` it binds F12's server on a port the system chooses, with the router over the
configuration it is proving and the run's key, and closes it when the run ends. So the path a benchmark takes
is the path a client will take, checks included, and a setup never fails because the server's usual port is
taken.

**D-F11-27 — Limits bound the mechanism.** One value, with these defaults; `fire serve` has no flag for them.

| Limit | Default | Past it |
|---|---|---|
| `max_body_bytes` — a request body on this plane | 8 MiB | `413` / `BODY_TOO_LARGE` |
| `body_deadline` | 30 s | `408` / `REQUEST_TIMEOUT` |
| `max_inference_connections` — connections of this plane served at once, inside F12's total | 16 | `503` / `TOO_MANY_CONNECTIONS` |
| `queue_len`, `queue_wait` | 16, 60 s | `503` / `QUEUE_FULL` |
| `upstream_connect` — opening the connection to an engine that is ready | 2 s | `502` / `UPSTREAM_CLOSED` |
| `upstream_first_byte` | 600 s | `504` / `UPSTREAM_TIMEOUT` |
| `upstream_idle` — silence in the middle of a stream | 120 s | the stream is ended as in D-F11-19 |
| `client_poll` | 250 ms | — |
| `retry_after` — what a `Retry-After` says | 5 s | — |
| `json_depth` — nesting accepted when the copy is parsed | 64 | `400` / `BODY_NOT_JSON` |
| `timing_ring` | 256 | the oldest is dropped |

`upstream_first_byte` is long on purpose: on a processor alone, reading a long prompt takes minutes, and a
limit that cut it would turn a slow machine into a broken one.

**D-F11-28 — The shapes of the types.** §3.1 names the types; what it leaves open is fixed here.

- *`RequestTiming.route`* is one of the adapter's route words (`chat`, `completions`, `models`) and is
  **optional**: a request to a path this build does not serve leaves a timing too, and it has no route. The path
  itself is never recorded, and neither is a `model` that is not a configured one: what a client sent stays out
  of the record. `key_id` is absent when no stored key was matched — a refused request, or a run's own key,
  which is never stored (D-F11-9).
- *The reasons of §3.3* are one closed list, `RefusalReason`, and `EndpointErrorBody.reason` is of that type.
- *The error document* is `EndpointErrorDocument { error: EndpointErrorBody }`. The body holds F12's `code`,
  `exit_code`, `message` and `reason` under the same names, then `type` (`ErrorType`, the five words of
  D-F11-21) and `param`, which is always written and is `null` when the answer is about no field. F12's
  `holder_pid` belongs to a class this plane never answers with and is not in it. A test in `fire-server` reads
  one through F12's own type.
- *`KeyRecord.revoked`* is the time the key was revoked; absent, the key is live. *`NewKey`* can be written and
  cannot be read back, and its debug output does not show the key.
- *`active.json` and `keys.json`* carry `schema_version`, as every top-level document of the state root does
  (D-F01-7), and ignore a field they do not know (D-F01-30).
- *`ModelCard.object`* is the one word `model`; `created` is the time the configuration was published.

### The router library

Each of these narrows a decision above; where it changes one, it says which.

**D-F11-29 — The first row of §3.3 is two statuses.** §3.3 gave `400` for all four reasons of a request that
cannot be read; D-F11-27 gave `413` for a body that is too large, which is also what F12 answers for that
reason. `BODY_TOO_LARGE` is `413`; `LENGTH_REQUIRED`, `BODY_NOT_JSON` and `MODEL_MISSING` are `400`. All four
are the class `bad_request`. The row of §3.3 is amended.

**D-F11-30 — Where a stream ends is the transport's to say.** A body is whole when the length the engine
stated is reached, when its last chunk has come, or — where it stated neither — when it closes. The router
names no end marker of any engine (D-F11-25), so D-F11-19's "closes without its final event" is: closes short
of the length or the last chunk it promised. Then, and when an engine falls silent for `upstream_idle`, Fire
writes one last event whose data is its error document and closes. An engine that frames its stream by
closing alone cannot be told from one that was cut; no engine of the first path does.

**D-F11-31 — `usage` is read from a copy of the answer's end.** The last 64 KiB of what was relayed are kept
for the length of the request and then discarded. In a whole answer they are read as one JSON object; in a
stream, the last event whose data is a JSON object with a `usage` member is. From `usage` the two counts are
read when they are whole numbers. Anything else leaves the counts absent — never nought.

**D-F11-32 — What the server and the router hand each other.** `Router::route_of(method, path)` says, before
any body is read, whether a path is one of the three routes, whether it takes a body and how large; that is
what F12 asks between its checks 8 and 9 (D-F12-34). `Router::handle(&DataRequest, &mut dyn ClientStream)`
takes a request that is authenticated, routed and read — the route, the id of the key that opened it, the two
headers that cross, the body's bytes — and writes its answer. `ClientStream` is F12's writer (D-F12-35):
`begin(status, headers, content_length)`, `write(bytes)`, `is_gone()`. `answers::refusal(reason)` gives the
document for a reason, for the two refusals F12 writes on this plane itself.

**D-F11-33 — A client that leaves before any answer leaves no timing.** A timing's `status` is the status
that was sent, and none was. A client that leaves in the middle of an answer leaves one, with what had been
sent.

**D-F11-34 — The stored keys are read at each request.** `keys::digests` reads `keys.json` and gives every
live key's id and digest; F12 calls it per request (D-F12-33). The file is a few hundred bytes per key and
local; a cache would make a revoked key work until it expired.

**D-F11-35 — A request never starts an engine in M3** (D-F12-40). `Backends::lookup` answers what an instance
is now; it has no way to ask for a start.

**D-F11-36 — What "the two statements differ" means.** A `Backend` carries the `api` of the instance's
`service.json` and, when the release has one for the engine, its adapter. They differ when their kinds
differ or their routes are not the same set; the path prefix is the adapter's alone, since `api` has none.
Whoever implements `Backends` reads the release; the router reads no file but `keys.json`.

**D-F11-37 — The loopback client has two uses (`AR-F03-4`).** `fire_net::loopback::ask` reads a whole,
bounded answer: F10's probes. `begin` gives an `Exchange`: the head when it is there, then the body piece by
piece with its chunk framing taken off, each call bounded by a wait so that the caller can look at its client
in between. Dropping the exchange closes the connection, which is what frees the engine's sequence.

**D-F11-38 — `Backends` is implemented by whoever owns the supervisor.** For `fire serve` that is the
command (F12, D-F12-39): one thread holds the supervisor and answers a request thread's question over a
channel. The server crate is handed the router and never sees the supervisor, so it still cannot start a
process. What an answer carries that never changes — the instance's `api`, and the engine's adapter from the
release in use — is read once when the server starts; what changes — the state and the target — is asked at
each request. The states map as: `ready` → `Ready`; `starting` → `Starting`; `exited` with a restart pending →
`Restarting`; `degraded` → `Degraded`; `registered`, `stopping`, `stopped`, and `exited` with no restart
pending → `NotRunning`.

## 5. Per operating system

The router behaves the same on Windows, Linux and macOS, on x86-64 and ARM64: sockets, threads and time from
the standard library, through F12's listener and `fire-net`'s loopback client.

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| Where clients connect | `127.0.0.1`, the server's port | the same | the same |
| `keys.json` protection | the folder's access list, as `admin.token` (F01 §4) | mode `0600`, checked when read | mode `0600`, checked when read |
| A proxy setting in the environment | ignored for the loopback client | ignored | ignored |

**Not on a platform, on purpose:** nothing. **Not on any platform in M3:** the IPv6 loopback address, as for
F12 (Q-F12-5).

## 6. Acceptance criteria

Every criterion is a test. "Over a socket" is a real connection to a real listener on a port the system
chose; "the stand-in engine" is F10's.

- **A-F11-1** Every route of D-F11-11 answers `401` without a key, with the admin token and with a session
  token, and the three answers are identical byte for byte and identical to the answer for a path that does
  not exist. A data-plane key at `/fire/v1/status` is `401`.
- **A-F11-2** With a valid key: another `Host`, another `Origin`, `Sec-Fetch-Site: cross-site` and a key in
  the query are refused exactly as F12 refuses them on its own routes.
- **A-F11-3** No answer on any path of this plane carries a header whose name starts with `access-control-`,
  with a stand-in engine that sends three of them.
- **A-F11-4** A key is 256 bits of the system's randomness in the stated shape; `keys.json` holds its digest
  and not its text; the text appears in the one document that hands it over and in no other output, file or
  log; a revoked key is `401` and its id is not given again.
- **A-F11-5** A `POST` with no `Content-Length`, with one byte above `max_body_bytes`, and with
  `Transfer-Encoding: chunked` is refused from its headers; with a wrong key and ten mebibytes declared, not
  one byte of the body is read.
- **A-F11-6** The bytes the stand-in engine received equal the bytes the client sent, and the bytes the
  client received equal the bytes the engine sent, for a body holding a number with seventeen significant
  digits, an escaped character and unusual spacing. `Fire-Source` is `engine`.
- **A-F11-7** The stand-in engine received no `Authorization` of the client's, no cookie and no `Origin`, and
  did receive its own secret.
- **A-F11-8** A streamed answer's first event reaches the client before the engine has produced its last, and
  ends with the engine's own end marker.
- **A-F11-9** A client that closes in the middle of a stream, and one that closes while queued, each have
  their engine-side connection closed within a second.
- **A-F11-10** An engine that closes in the middle of a stream: the client's last event is Fire's error
  document and there is no end marker. An engine that closes before any byte: `502` / `UPSTREAM_CLOSED`.
- **A-F11-11** With `sequences` at one, a second request sent while the first runs has `queued_ms` above
  nought and `in_flight` at one, and is answered after the first; with `queue_len` at nought it is `503` /
  `QUEUE_FULL` with a `Retry-After`.
- **A-F11-12** For each state of an instance, a completion gets the row of §3.3 for it, at once — within a
  second for an instance that takes ten to load — and `GET /v1/models` answers in every state, an empty list
  on a root where nothing is set up.
- **A-F11-13** An answer of Fire's own on this plane holds `code`, `exit_code`, `message`, `type` and
  `param`, and parses as F12's `ErrorDocument`; its message is the same whatever the client sent.
- **A-F11-14** The sources of `fire-router` open a connection through the loopback client and nowhere else,
  name no process, and write no file but `keys.json`; its manifest names neither `fire-engines` nor any
  client but `fire-net`.
- **A-F11-15** The sources hold no engine name, no route or option of any engine, and no field name of an
  answer other than `model`, `stream` and `usage`.
- **A-F11-16** No answer, header or error message on this plane holds the engine's port.
- **A-F11-17** A `RequestTiming` of a served request has `upstream_first_byte_ms` and `total_ms`, the token
  counts when the engine's answer stated `usage` and no token count when it did not; after a sentence that
  appears nowhere else has been sent as a prompt and returned as an answer, no file under the state root and
  no line of the server's output holds it.
- **A-F11-18** A model whose adapter is not `passthrough`, and one whose two adapter statements differ, are
  each listed as `unavailable` and answer `503` with their reason.
- **A-F11-19** A proxy named in the environment receives no request.
- **A-F11-20** `cargo clippy -p fire-router` is clean for the host, `x86_64-unknown-linux-gnu` and
  `aarch64-apple-darwin`.

## 7. The path test: the steps this spec answers for

The steps and the failures are numbered in [F04 §7](../F04-recipe-engine/spec.md). This is E6 in full, on the
root E4 left set up, and what is observed of the endpoint in the failures.

| # | Step | Observed |
|---|---|---|
| E6.1 | `fire keys create --name path --json` | one document with a key; `keys.json` holds a digest; `fire keys list` shows the id and the name and no key |
| E6.2 | `fire serve --port 0 --json`, then `GET /v1/models` with the key | the configured model, `ready`, with its context and one sequence. Without a key, with the admin token, with a session: three identical `401`s |
| E6.3 | `POST /v1/chat/completions`, not streamed | `200`, `Fire-Source: engine`, the engine's body byte for byte |
| E6.4 | the same, streamed | events as they are produced, then the engine's end marker; no `Access-Control-*` header |
| E6.5 | the hostile requests of A-F11-2 | F12's refusals |
| E6.6 | two requests at once | the second waits and is served; its timing says so |
| E6.7 | the client closes mid-stream | the engine's connection is closed within a second |
| E6.8 | the engine's process is ended by the test | the next completion is `503` / `RESTARTING` with a `Retry-After`; after the restart, `200`; ended as often as the limit allows, `503` / `DEGRADED` with none |
| E6.9 | a `model` that is not configured; `POST /v1/embeddings` | `404` / `MODEL_NOT_CONFIGURED`; `404` / `ROUTE_NOT_SERVED` |
| E6.10 | `fire serve` is ended | the port no longer answers, and no engine is left (F10) |
| after E7 | `fire serve` on the root after `fire undo` | `GET /v1/models` is an empty list; a completion is `503` / `NOT_CONFIGURED`. The key made in E6.1 still opens the endpoint: a key is the user's and not an effect of the run |
| X5, X6 | the engine does not start during `fire setup` | the run's own listener was never asked to route to it: no request reached an engine that was not `ready` |
| X7 | `fire` is killed while the run's listener is up | the port is closed with the process; nothing is left listening |

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F11-1** | When does the model endpoint need a listener of its own? | When it must be reached from another machine: that needs TLS and an address that is not the loopback one (M8), and F12 already says a second listener reopens its HTTP layer. Until then one listener, for the reasons of D-F11-4. |
| **Q-F11-2** | The design allows access from the loopback address without a key, as an opt-in. | Not in M3: no switch exists for it, and "any program on this machine may use the model" is a decision a person should take on a settings page, which M7 has. |
| **Q-F11-3** | Should the admin token open the model endpoint, for convenience? | No (D-F11-5). The inconvenience is one command, `fire keys create`, and it buys that the token a chat program holds cannot change the machine. |
| **Q-F11-4** | A browser application of another origin cannot use the endpoint at all, because no CORS header is ever sent. | Accepted for M3. An allow-list of origins is a setting with a page to change it on (M5); a wildcard is never offered. |
| **Q-F11-5** | Should `model` accept the slot's name, or be optional when one model is configured? | No in M3: one name per model, the knowledge base's id. A request with no `model` is refused rather than guessed. |
| **Q-F11-6** | Fire forwards the engine's answer untouched, so its `model` field is whatever the engine says — for some engines the path of the file. | Untouched (D-F11-15); the service definition makes the engine use the model's id as its served name. Asked of the knowledge base as `KR-17`, and the path test checks it on its fixture. Rewriting the field would mean parsing and printing every event of every stream. |
| **Q-F11-7** | One request per connection costs a client a new connection each time. | Accepted, with F12 (D-F12-17): on the loopback address a connection costs microseconds, and no state is shared between two requests. |
| **Q-F11-8** | Keys through the API as well as through the command? | The command in M3, which takes the lock and so cannot run while `fire serve` does; the three API routes are asked of F12 with its first writing routes. Until they exist a key is made before the server is started, and the docs say so. |
| **Q-F11-9** | Should a request beyond the served context be refused by Fire before the engine sees it? | Not by counting (D-F11-24). When the adapter can name the engine's own counting route, Fire can ask it; that is knowledge-base data no release carries. |
| **Q-F11-10** | `GET /v1/models/{id}`? | Not served in M3; the list holds everything it would say. |

## 9. What this spec needs from its neighbours

**To F01.** `AR-F01-8` `fire-types` gains `endpoint` with the types of §3.1 and their schemas; `active.json`
and `keys.json` get their types.

**To F03.** `AR-F03-4` `fire-net` gains a loopback client: plain HTTP to `127.0.0.1` and a port, the address
taken as a type that cannot be anything else, the answer's body as a reader and not as a whole, no redirect,
no proxy from the environment, and a deadline for the first byte apart from a deadline for silence. It is the
second door of the one network crate; the first refuses plain HTTP and stays as it is.

**To F06.**

- `AR-F06-6` The benchmark client is given the run's listener address and the run's key by F09, and asks as a
  client. Time to first token and tokens per second are F06's definitions over what its own socket sees;
  `RequestTiming` gives it Fire's share and the engine's own counts.
- `AR-F06-7` A request's timing under load — `in_flight` above nought, `queued_ms` above nought — is weighed
  by F06's rule, with F10's `LoadSample`.

**To F09.**

- `AR-F09-8` `active.json` is `ActiveConfig`, written atomically at `PUBLISH` as an effect with its inverse,
  and `sequences` and `context` in it are the values the engine was started with.
- `AR-F09-9` From `BENCH` to `VERIFY` the run mounts the router on a listener of its own (D-F11-26) and
  `VERIFY`'s real generation goes through it.

**To F12.**

- `AR-F12-6` Mounting: the plane is told from the path's first segment; the kinds of token a plane accepts
  (D-F11-5); the end of the order of checks (D-F11-7); a route that takes a body; an answer that is relayed as
  a stream; the limits of D-F11-27 beside its own; `Fire-Source`. This reopens D-F12-2 and D-F12-20 as F12
  foresaw (Q-F12-1); the readers of M2 stay readers.
- `AR-F12-7` `GET /fire/v1/keys`, `POST /fire/v1/keys`, `DELETE /fire/v1/keys/{key_id}`, admin only.
- `AR-F12-8` `GET /fire/v1/active`: `active.json`, its bytes.
- `AR-F12-9` `Status` gains what it said M3 would add: `state` other than `new`, `read_only: false`, the
  endpoint's base address, and the names of the new resources in `api_features`. The OpenAPI document lists
  the three routes with bodies it does not describe: they are the engine's.

**To F15.** `AR-F15-3` `fire keys create|list|revoke`; exit code 51 for a command that needs an engine and
finds none; the docs page for the endpoint, with how a client is pointed at it.

**To the knowledge base.** The numbering continues from F10's.

- `KR-16` An engine's routes are stated in three places today — the article's `api`, the service's `api` and
  the adapter file. One is to be the statement Fire reads and the validator is to hold the others to it.
- `KR-17` A service definition can be given the plan's model id as a value (a `ref` of a kind for it, or a
  fact), so that an engine names the model it serves by that id and no answer carries a path.
- `KR-18` An adapter can name the engine's own route for counting tokens, for the day Fire refuses an
  over-long request itself (Q-F11-9). Not needed for M3.

## 10. After M3

- **M5.** An allow-list of origins, with the setup view's own origin first.
- **M6.** The other routes and model types; the adapters `rewrite`, `submit_poll_fetch` and `ws_proxy`; the
  job store; media helpers; residency — a cold model loaded on a request and the least used unloaded. Written
  in §11.
- **M7.** Access without a key as a setting; usage on disk (F18); the dashboard's key page.
- **M8.** A listener of its own with TLS, for a machine that serves others.

## 11. M6 — every model type through one endpoint

M6 ends when text, embeddings, speech, images and video are served through this one endpoint. This section is
what the router does for that: every route of the knowledge base's vocabulary, the three adapter shapes M3 left
out, the media helpers, the job store, and the residency manager — which models stay loaded, which are loaded
when asked for, which are unloaded to make room, and how memory is counted when several engines share a
machine. What it needs of its neighbours is in §11.9; the estimates, benchmarks and plans of the other model
types are F06 §16 and F09 §16, and several engines under one supervisor are F10 §11. §11.13 to §11.17 say
how it is built.

The vocabulary is the knowledge base's own (`adapter.schema.json`): the four adapter kinds `passthrough`,
`rewrite`, `submit_poll_fetch`, `ws_proxy`; the fourteen route words; the eight slots of `common.schema.json`
(`text`, `embeddings`, `rerank`, `stt`, `tts`, `image`, `video`, `realtime`). This section names no engine.

### 11.1 The names, once

All in `fire-types`, `endpoint`. A figure nobody stated is absent; it is never nought.

| Type | Meaning | Absent means |
|---|---|---|
| `Route` | the fourteen route words, each with its method, its path under `/v1`, its body kind and its slot (D-F11-39). `RequestTiming.route` is of this type | — |
| `BodyKind` | `json`, `multipart`, `none`, `upgrade` | — |
| `ModelState` | gains `cold`: the model is configured to be loaded on demand and is not loaded; a request loads it | — |
| `ModelCard.fire` | gains `routes[]` (the routes this model serves here) and `residency` (`resident`, `on_demand`) | — |
| `ActiveConfig` | gains `residency { idle_unload_s? }` and `devices[] { device, budget_bytes }`: the memory the plan may use on each device, its headroom already taken off (D-F11-52) | `idle_unload_s` absent: nothing is unloaded for being idle. `devices` absent (a file of M3–M5): the ledger has no budget and on-demand loading is refused (D-F11-52) |
| `RequestTiming` | gains `load_wait_ms?` (time a request waited for its model to be loaded), `convert_ms?` (time the media helpers took), `job?` (the job's id) | not waited, not converted, not a job |
| `JobId` | F01's id, `job_<ULID>` | — |
| `JobRecord` | `jobs/<job_id>/job.json`: `{ job_id, route, model, slot, key_id?, state, created, updated, finished?, output? { bytes, content_type, sha256 }, error? }`; `state` is `queued`, `running`, `done`, `failed`, `cancelled` | `key_id` absent: the run's own key made it (D-F11-9). `output` absent: nothing was fetched |
| `JobError` | the closed list a job ends with: `ENGINE_FAILED`, `ENGINE_RESTARTED`, `JOB_TIMEOUT`, `OUTPUT_TOO_LARGE`, `UPSTREAM_INVALID`, `RESULT_NAME_REFUSED`, `CANCELLED` | — |
| `ResidencyView` | the admin's view of the ledger: per device `{ device, budget_bytes, held_bytes, free_now_bytes? }`, per instance `{ service_id, model, slot, residency, state, claim[], in_flight, last_used?, idle_since? }` | `free_now_bytes` absent: the machine did not say. `last_used` absent: never asked |

`Route`, exactly:

| Route word | Method and path | Body | Slot |
|---|---|---|---|
| `chat` | `POST /v1/chat/completions` | `json` | `text` |
| `completions` | `POST /v1/completions` | `json` | `text` |
| `responses` | `POST /v1/responses` | `json` | `text` |
| `messages` | `POST /v1/messages` | `json` | `text` |
| `embeddings` | `POST /v1/embeddings` | `json` | `embeddings` |
| `rerank` | `POST /v1/rerank` | `json` | `rerank` |
| `audio_transcriptions` | `POST /v1/audio/transcriptions` | `multipart` | `stt` |
| `audio_translations` | `POST /v1/audio/translations` | `multipart` | `stt` |
| `audio_speech` | `POST /v1/audio/speech` | `json` | `tts` |
| `images_generations` | `POST /v1/images/generations` | `json` | `image` |
| `images_edits` | `POST /v1/images/edits` | `multipart` | `image` |
| `videos` | `POST /v1/videos`; `GET /v1/videos/{job_id}`; `GET /v1/videos/{job_id}/content`; `DELETE /v1/videos/{job_id}` | `json`; `none` | `video` |
| `realtime` | `GET /v1/realtime?model=<id>`, upgraded to a WebSocket | `upgrade` | `realtime` |
| `models` | `GET /v1/models` | `none` | — |

### 11.2 Who writes what, who reads it, and where the bytes are

| Document | Bytes live in | Written by | Read by | Served |
|---|---|---|---|---|
| a request's body, a converted copy of a medium | memory, for the length of the request | the client; the media helpers | the engine | never stored, never logged |
| `JobRecord` | `jobs/<job_id>/job.json`, readable by its owner only | this crate, atomically, at each change of state | this crate | as Fire's own job document, to the key that made it |
| a job's output | `jobs/<job_id>/output`, readable by its owner only | this crate, streamed from the engine, hashed while written | this crate | its bytes, to the key that made it, until the job is removed (D-F11-47) |
| the ledger | memory of the server | this crate, from the supervisor's answers | this crate; F12's residency view | `ResidencyView`, to the admin |
| `active.json` `residency`, `devices` | the state root | F09 at `PUBLISH` (F09 §16) | this crate when the server starts | with the file (`AR-F12-8`) |

### 11.3 Reasons a request is not served, added

The rows of §3.3 stand. These are added to `RefusalReason`, each with its class:

| HTTP | `code` | `reason` | When | `Retry-After` |
|---|---|---|---|---|
| 404 | `not_found` | `MODEL_DOES_NOT_SERVE_ROUTE` | the model is configured, and its slot is not the route's or its adapter does not list the route | — |
| 404 | `not_found` | `JOB_NOT_FOUND` | no job of that id for this key: never made, made with another key, or removed | — |
| 409 | `conflict` | `JOB_NOT_DONE` | the content of a job that has not finished | yes |
| 415 | `bad_request` | `MEDIA_TYPE_NOT_ALLOWED` | a `multipart` route's body is not a form with a boundary | — |
| 400 | `bad_request` | `MULTIPART_INVALID` | the form cannot be read inside its bounds (D-F11-40) | — |
| 400 | `bad_request` | `FIELD_NOT_SUPPORTED` | a field asks for something Fire does not offer on this route, named in `param` (D-F11-45) | — |
| 415 | `bad_request` | `MEDIA_FORMAT_NOT_SUPPORTED` | a conversion the adapter asks for cannot read this file's format | — |
| 400 | `bad_request` | `MEDIA_NOT_DECODABLE` | the file is not what its own header says | — |
| 413 | `bad_request` | `MEDIA_TOO_LARGE` | decoded, it would pass `max_audio_seconds` or `max_image_pixels` | — |
| 503 | `engine_unavailable` | `LOADING` | an on-demand model was not ready within `cold_wait` | yes |
| 503 | `engine_unavailable` | `LOAD_FAILED` | an on-demand model's start failed; the start's own code is in the admin's view, never here | — |
| 503 | `overloaded` | `NO_ROOM` | the model cannot be loaded now, because what would have to be unloaded is busy | yes |
| 503 | `engine_unavailable` | `MEMORY_NOT_AVAILABLE` | the model cannot be loaded even with every idle on-demand model unloaded | — |
| 503 | `overloaded` | `TOO_MANY_SESSIONS` | a realtime model already holds its adapter's `max_sessions` | yes |
| 502 | `engine_unavailable` | `UPSTREAM_INVALID` | under `rewrite`, or for a job, the engine's answer is not what the adapter says it is | — |
| 503 | `engine_unavailable` | `ADAPTER_INVALID` | the adapter's kind is built and its statement cannot be used: a map, a workflow or a job description this build cannot read, or one that is missing (D-F11-44, D-F11-47) | — |

`ADAPTER_NOT_BUILT` stays, for a kind this build does not know. Two names are the control plane's, so that one
cause has one name on both planes: `MEDIA_TYPE_NOT_ALLOWED` is F12's 415 of `bad_request` (D-F12-70, M5), and
`conflict` is F12's class for a refusal about the state of things (47, 409, D-F12-70) — a job not yet done is
one. On this plane `conflict` is the `type` `invalid_request_error` (`AR-F12-M6-3`). **No new exit code:** every
reason above belongs to a class that has one — `bad_request` 43, `not_found` 44, `overloaded` 45, `conflict` 47,
`engine_unavailable` 51 — and a command that meets one ends with that class's code, as in M3.

### 11.4 Decisions — routes and bodies

**D-F11-39 — Every route of the vocabulary is served, and a route belongs to one slot.** The table of §11.1 is
the contract; paths are compared byte for byte, as before. A request is served when its path is one of the
table's (else `ROUTE_NOT_SERVED`, as in M3), its `model` is configured (else `MODEL_NOT_CONFIGURED`), and that
model's slot is the route's **and** its engine's adapter lists the route (else `MODEL_DOES_NOT_SERVE_ROUTE`,
with `param: "model"`). *Amends D-F11-11*, whose "three routes, exactly" becomes the table, and whose "a route
the adapter does not list is `ROUTE_NOT_SERVED`" becomes the new reason: a person told the path does not exist
looks for a typing mistake; one told this model does not serve it looks for the right model. *Reason for
one slot per route:* a route's body and answer are of one kind, and a model of another kind that happened to
be listed would be asked something it cannot answer.

**D-F11-40 — Where the model is named, per body kind; nothing else is read.** *Amends D-F11-14*, whose rule —
a copy is read, the client's bytes are sent — holds for every kind:

| Body kind | `model` is | Also read |
|---|---|---|
| `json` | the member `model` of a copy, parsed with the depth bound | `stream`; `response_format` on the image and audio routes (D-F11-45) |
| `multipart` | the form field `model` | the form fields `stream` and `response_format`, where the route takes them |
| `upgrade` | the query parameter `model`, the only one the route accepts (`AR-F12-M6-4`) | — |
| `none` (job routes) | the job's own model | — |

`response_format` is read for two uses only: to refuse `url` on an image route, and to choose the format a
`response_fill` builds (D-F11-45); under `passthrough` with no fill it is otherwise left to the engine. A form is
read by a bounded reader that finds the parts by the boundary and reads the headers of each part, and the
content of the parts named `model`, `stream` and `response_format` only. A file part's content is never parsed, except by a
media helper the adapter asks for (D-F11-46). Past `max_multipart_parts`, a part header longer than
`max_part_header_bytes`, a named field longer than `max_field_bytes`, no closing boundary, or a boundary
missing or longer than the standard allows: `MULTIPART_INVALID`. A `multipart` route's body whose type is not
`multipart/form-data` with a boundary is `MEDIA_TYPE_NOT_ALLOWED`; a `json` route still takes any body that
parses as an object, as in M3, whatever its declared type.

**D-F11-41 — A body's bound is its kind's.** A `json` body keeps `max_body_bytes` (8 MiB); a `multipart` body
has `max_upload_bytes` (64 MiB): a long recording or an image to edit is larger than any prompt, and both are
judged from the header alone, before a byte is read (D-F11-7). *Why 64 MiB:* half an hour of speech compressed
the way recorders do is well under it; a lossless file of that length is not, and is refused with the bound in
the message rather than read into memory.

**D-F11-42 — An answer that is not JSON crosses as it is.** Audio, an image, an event stream: status,
`Content-Type`, `Content-Length` and the bytes, as D-F11-15 and D-F11-16 say. The closed list of headers does
not grow. `usage` is read where the answer is JSON or an event stream (D-F11-31) and nowhere else.

### 11.5 Decisions — the four shapes

**D-F11-43 — `passthrough` is unchanged, for every route.** The engine is asked at its prefix followed by
Fire's own path; the bytes cross untouched. It stays the shape every engine is held to first: the other three
exist for engines that cannot be served without them, and an adapter that can be `passthrough` is not asked to
be anything else (`R-F-M6-1`). One thing applies under every kind, `passthrough` included: a media helper the
adapter names in `request_pre` converts its file part (D-F11-46) — a form rebuilt around one converted part is
not a body rewritten, and no member is moved or removed. `strip_unknown_fields`, the third word of
`request_pre`, removes members, so it is read under `rewrite` only (D-F11-44); named by an adapter of another
kind, the model is not served (`ADAPTER_INVALID`).

**D-F11-44 — `rewrite` is the one place Fire writes a body, and it writes only what the adapter maps.** For an
engine whose adapter's kind is `rewrite`:

- *The request* is parsed into a tree that keeps every number as the text it was written with (the rule of
  D-F11-15: a number comes out with every digit it had). `request_map` moves a member from one dotted path to
  another; a member it does not name keeps its place and its bytes. `strip_unknown_fields` removes the top-level
  members the adapter does not list as accepted for that route — a list the adapter does not carry yet
  (`R-F-M6-2`); until it does, an adapter that asks for it is `ADAPTER_INVALID`, because removing members by a
  guess would change a request in silence. The tree is written out once; that is the body the engine gets.
- *The answer* is read the same way and `response_map` applied; in an event stream, each event whose data is a
  JSON object is rewritten on its own, every other line is relayed as it came, and an event is never held back
  for the next. An answer that does not parse is `UPSTREAM_INVALID`, or, in the middle of a stream, Fire's last
  event as D-F11-19 says.
- *What is never done:* a value is never changed, only moved; a member is never invented except by
  `response_fill` (D-F11-45); no route's whole shape is translated into another's (Q-F11-11).

*Amends D-F11-14 and D-F11-15* for this one kind: under `rewrite`, Fire reads and writes the members the
adapter names, and the header `Fire-Source` says `engine` still — the answer is the engine's, rearranged.
*Reason:* some engines speak a shape that is a renaming of the one clients speak; without this, they could not
be served at all, and with it, what Fire touches is a list in the release that a reviewer can read.

**D-F11-45 — `response_fill` builds a client's format from what the engine said, and invents no figure.**

| Fill | Built from | When |
|---|---|---|
| `text`, `srt`, `vtt`, `verbose_json` | the engine's text and its segments — each with a start, an end and a text — after `response_map` has put them at the public shape's names | the client's `response_format` asks for that format and the engine's answer is JSON |
| `b64_json` | the engine's image bytes, in the public shape's `data[]` | the engine answers an image route with the image itself |
| `usage` | figures the engine stated elsewhere in its answer, mapped by `response_map` | never counted: with none stated, `usage` is absent (D-F11-24) |

The formats of timed text are structure — how a time is written in each — and not knowledge of any engine.
An image route's `response_format: url` is `FIELD_NOT_SUPPORTED`, whatever the adapter's kind: Fire hands
images as bytes and serves no address a file could be fetched from later (that would be a second store with no
owner), and an engine's own address in an answer would hand the client the engine's port (D-F11-22). That is
why `response_format` is the third member Fire reads (D-F11-40). A format asked for
that the engine's answer cannot fill — segments asked of an answer that has none — is `UPSTREAM_INVALID`
rather than a document with empty segments.

**D-F11-46 — The media helpers convert in the request, in safe code, inside bounds.** `request_pre` names
them: `audio_to_wav_16k` and `image_to_png`.

| Helper | Reads | Writes |
|---|---|---|
| `audio_to_wav_16k` | WAV (integer or float samples), FLAC, MP3, Ogg Vorbis | WAV, 16 kHz, one channel, 16-bit samples |
| `image_to_png` | PNG, JPEG, WebP, GIF (its first frame), BMP | PNG, 8 bits per channel with alpha |

- *Which file part is converted* is the adapter's to say per route; until it can (`R-F-M6-3`) the helpers
  convert the part named `file` on the `multipart` routes and `image` on `images_edits`, the public shape's
  own names.
- *Bounds before memory.* A decoder states the length or the size from the file's header; a file that would
  pass `max_audio_seconds` or `max_image_pixels` is `MEDIA_TOO_LARGE` before samples are made, and one whose
  header lies is cut at the bound with the same answer. The conversion has `convert_deadline`. A recording is
  mixed to one channel and resampled while it is read (D-F11-122).
- *What is accepted, and what is not.* The decoders are pure Rust under permissive licences (AGENTS.md rule 9);
  a format without such a decoder — AAC in its usual containers, Opus, anything in a video container — is
  `MEDIA_FORMAT_NOT_SUPPORTED`, naming what is accepted, when the adapter asks for a conversion. Where it does
  not, the file goes to the engine as it is, and the engine says what it can read (Q-F11-12).
- *A hostile file* is data: a decoder that fails or panics is `MEDIA_NOT_DECODABLE`; the panic is caught at the
  helper and the server goes on. Memory that cannot be had is no panic, so no decoder is given a length it would
  make room for before it looks (D-F11-121).
- The converted copy is the body the engine gets (a form rebuilt with the same parts in the same order, the one
  part replaced); it is in memory for the length of the request and nowhere else.

**D-F11-47 — `submit_poll_fetch`: a job Fire keeps, for a model that answers later.** For a route whose engine
works as a job — `videos` always, and any route whose adapter says this kind:

1. **Submit.** `POST /v1/videos` is checked as any request (the key, the body, the model, admission). Fire
   makes a `JobId`, writes `job.json` as `queued`, and answers at once with Fire's own document — `{ id,
   object: "video", model, status, created_at }`, `Fire-Source: router`. The engine is then asked, by a thread
   of the job, at the adapter's submit path, with the client's body (rewritten by the adapter's maps when its
   kind says so); its answer's job id is kept in memory only.
2. **Poll.** The engine's status path is asked every `job_poll`, the pause doubling to `job_poll_max`, until the
   adapter's `done` or `failed` condition holds, or `job_deadline` passes (`JOB_TIMEOUT`, and the engine's
   cancel is asked where the adapter names one).
3. **Fetch.** The output is streamed from the engine's result path into `jobs/<job_id>/output`, hashed while it
   is written, cut at `max_job_output_bytes` (`OUTPUT_TOO_LARGE`, and the partial file removed). Then `done`.
4. **Read.** `GET /v1/videos/{job_id}` is the job document (with `completed_at` and `error` when there are);
   `GET …/content` streams the output with its content type, or `JOB_NOT_DONE` with a `Retry-After`;
   `DELETE …` cancels a job that runs (asking the engine's cancel where there is one, else dropping what comes)
   and removes the folder.

- *Which paths and conditions* are the adapter's: `R-F-M6-4` asks for them as data (`jobs { submit, status,
  result, cancel?, id_at, done_when, failed_when, cancelled_when? }`, a value at a dotted path compared with a stated value).
  Without them the kind is `ADAPTER_INVALID`. An engine driven by a **workflow document** — a JSON document of
  the release, the `workflow` member — is submitted that document with the client's fields placed into it at
  the dotted paths `request_map` names, as JSON values; nothing is joined as text.
- *A job is its key's.* `job.json` records the key's id; any other key gets `JOB_NOT_FOUND` for it, the same
  answer as for an id that does not exist, so a job's existence is not readable by another client (the admin
  token opens nothing on this plane, D-F11-5). A job of the run's own key is removed when the run ends.
- *A route that is not `videos`* and whose engine works as a job — an image engine driven by a workflow
  document — is answered in the request: Fire submits, polls and fetches as above, the client waiting as for
  any answer (within `upstream_first_byte`), and the answer is the route's own shape, filled by
  `response_fill` where the adapter says so. No job record is written: the person asked for an answer, not
  for a job.
- *A job occupies a sequence* of its instance from submit to fetch (D-F11-18), and its instance is busy for
  the residency manager the whole time (D-F11-53).
- *What is kept, and for how long.* No prompt and no field of the request is written: `job.json` holds what the
  table of §11.1 lists. The output is the person's own result and is kept, readable by its owner only, until
  it is deleted, or `job_ttl` after the job ended, or when `max_jobs` would be passed (the oldest ended job
  first) — removed when the server starts and once an hour. `fire undo` does not touch it (a job is not an
  effect of a run); `fire uninstall` removes the folder (Q-F11-13).
- *When the server ends,* a job that has not finished cannot finish: its engine ends with the server (D-F10-21).
  At the next start every job that is `queued` or `running` becomes `failed` with `ENGINE_RESTARTED`.

**D-F11-48 — `ws_proxy`: a realtime session is two WebSockets joined, frame for frame.** `GET /v1/realtime`
with `Upgrade: websocket`:

- F12's checks run first and unchanged; the `Origin` check matters most here, because a WebSocket is not held
  by any cross-origin rule of a browser and a page of another origin is refused only by it. The key is in
  `Authorization`, as everywhere on this plane; a key in the query, or in a sub-protocol, is refused.
- Fire opens the engine's WebSocket first, through the loopback client (`AR-F03-M6-1`), at the adapter's prefix
  and path. Only when the engine has answered `101` does Fire answer the client `101`, with its own accept key.
  An engine that refuses is the row of §3.3 for what it did.
- *No extension is negotiated on either side*: `Sec-WebSocket-Extensions` is removed in both directions, so
  every frame is a plain one. A sub-protocol the client offers is offered to the engine, and the engine's
  choice is answered.
- Then the frames cross **as bytes**: the client's frames, masked by the client, are valid frames to the engine;
  the engine's, unmasked, are valid frames to the client. Fire reads each frame's header and nothing of its
  payload — to hold `max_frame_bytes` and to see a close — and sends nothing of its own except, when it ends a
  session, a close frame with a status code that says why (`ws_idle`, `ws_max_session`, a frame too large, the
  engine gone).
- A session counts against the adapter's `max_sessions` for its instance (`TOO_MANY_SESSIONS`) and against
  `max_inference_connections`; it keeps its instance busy for the residency manager. It leaves one
  `RequestTiming` when it ends, with its length and bytes in each direction, and no token count.
- F12's one request per connection holds: the connection *is* the session.

**D-F11-49 — The other two text shapes are served where an engine speaks them, and translated nowhere.**
`responses` and `messages` are routes like any other: forwarded when the text model's adapter lists them,
`MODEL_DOES_NOT_SERVE_ROUTE` when it does not. Fire does not turn one text shape into another in M6 (Q-F11-11).

### 11.6 Decisions — residency

**D-F11-50 — The residency manager decides; the supervisor's thread acts.** The manager is in this crate: the
ledger, the choice of what to load and what to unload, the waits. It acts through `Backends`, which gains two
questions — `load(service) -> LoadTicket` and `unload(service) -> ReleaseTicket` — answered by the thread that
owns the supervisor (D-F12-39, `AR-F12-M6-6`). A ticket is an event a request thread waits on; nothing waits by
sleeping. The router still opens no process and links no supervisor (A-F11-14). *D-F11-35 is replaced:* a
request may ask for a load, of an instance configured to be loaded on demand, and of nothing else.

**D-F11-51 — Resident and on demand are the plan's.** Each slot of `active.json` says `resident`; the plan took
it from the knowledge base's residency policy (F09 §16). A **resident** instance is started when the server
starts (D-F12-43) and is never unloaded by the manager — not for room, not for being idle. An **on-demand**
instance is not started with the server; a request loads it; it is unloaded after `residency.idle_unload_s`
without a request, or to make room for another. A person may load or unload any model through the admin
routes (D-F11-58), and that is the one way a resident one is unloaded while the server runs.

**D-F11-52 — Memory is counted as claims against the plan's budget, device by device.** The ledger holds, for
each device `active.json` names in `devices`, the budget — what the plan was allowed to use there, its headroom
already taken off (F09 §16) — and what is held: the sum of the claims (`MemoryClaim`, D-F06-27) of every
instance that is starting, ready, or stopping and not yet reported gone (D-F10-78). A load is admitted when, on
every device its claim names, what is held plus its claim is within the budget. Then F10's check at the start
(D-F10-14, and its form for a card, D-F10-76) compares the claim with what the machine has free at that moment.

- *Why both.* The ledger is Fire's own count and the only one that is right about Fire's engines: weights read
  from a mapped file are counted by the systems as memory that is available, so the machine's view alone would
  let two engines that each fit alone be loaded together. The machine's view is the only one that sees other
  software. Each catches what the other cannot; neither is relaxed for the other.
- *An instance with no claim* (its definition says `memory_claim: none`) is counted as holding the whole budget
  of every device of the plan: a load that cannot be counted is not loaded beside anything.
- *No budget:* an `active.json` without `devices` (published before M6) loads nothing on demand —
  `MEMORY_NOT_AVAILABLE` — and its resident slots start as before.

**D-F11-53 — Room is made by unloading idle on-demand models, the least recently used first.** When a load
does not fit, the manager takes the on-demand instances that are ready and idle — no request in flight or
waiting, no realtime session, no job running — in the order of their last use, oldest first, and unloads them
one at a time until the load fits. It never unloads a resident instance, a busy one, or one that is starting. A
claim is released when F10 reports its instance's memory given back (D-F10-78), not when the stop is asked. If
the load cannot fit:

- and an on-demand instance that would have been unloaded is busy: `NO_ROOM`, with a `Retry-After`;
- and nothing busy stands in the way: `MEMORY_NOT_AVAILABLE`, without one — the plan's own check should have
  made this impossible (F09 §16), so it means the machine changed under the plan, and the admin's view says so.

*Reason for least recently used:* the model asked for longest ago is the one least likely to be asked for next,
and the rule needs nothing but the times the manager already holds.

**D-F11-54 — A request for a cold model waits for its load; one load runs at a time.** *Amends D-F11-20* for
on-demand models: a request for a model that is `cold`, or whose on-demand load is under way, is not answered
at once. It joins its instance's queue (counted against `queue_len`), asks for the load when none is under way,
and waits up to `cold_wait` for the instance to be ready; past it, `LOADING` with a `Retry-After`. The wait is
what loading on demand means — the alternative, answering `STARTING` to the request that caused the load,
would make every first request fail. A **resident** model that is starting keeps D-F11-20's answer at once.

- *One load at a time per server.* A second load waits behind the first: two loads at once would each be
  checked against memory the other is about to take, and each `LoadReport` would measure the other's work.
- *A client that leaves* while waiting takes nothing with it: the load goes on, and the model then idles out
  if nobody asks.
- *A load that fails* answers every waiting request `LOAD_FAILED`; the start's own code is in the admin's view.
  A failed load is an end of the instance against its limit (D-F10-44), so a model that cannot be loaded
  becomes `DEGRADED` and stops being tried.

**D-F11-55 — Idle is measured from the end of the last use.** The end of a request's answer, of a realtime
session, or of a job's fetch. The supervisor's thread looks on its timer (D-F12-39) and asks the manager which
on-demand instances have been idle longer than `idle_unload_s`; those are unloaded. A request that arrives
during the unload waits for the stop and then for a new load: it is never sent to an instance that is stopping.

**D-F11-56 — Several engines are several instances; nothing in the router knows which engine is which.**
Admission (D-F11-18) is per instance, the ledger per device across all instances, and the order of eviction per
instance. Two slots served by one engine are two instances (D-F10-8), each with its claim. An engine whose own
server holds several models and loads them itself (`one_model_per_process: false`) is still started once per
slot, each start holding one model (`R-F-M6-5`; Q-F11-14).

**D-F11-57 — The list of models says what will happen.** `GET /v1/models` lists every configured model with
`state` — `ready`, `starting`, `cold`, `unavailable` — its routes and its residency. `cold` says a request will
load it. Asking the list never loads anything and never waits.

**D-F11-58 — The admin sees the ledger and can act on it.** Asked of F12 (`AR-F12-M6-7`), admin only:
`GET /fire/v1/residency` (`ResidencyView`), `POST /fire/v1/models/{model}/load` and `POST
/fire/v1/models/{model}/unload`. A resident model unloaded by hand stays unloaded until it is loaded by hand or
the server starts again; a request for it meanwhile is `NOT_RUNNING`, because the person who unloaded it said
so. A load by hand is subject to the ledger like any other.

### 11.7 Decisions — bounds and the crate

**D-F11-59 — Limits, added.** In `Limits`, with these defaults; `fire serve` has no flag for them.

| Limit | Default | Past it |
|---|---|---|
| `max_upload_bytes` — a `multipart` body | 64 MiB | `413` / `BODY_TOO_LARGE` |
| `max_multipart_parts`, `max_part_header_bytes`, `max_field_bytes` | 32, 8 KiB, 64 KiB | `400` / `MULTIPART_INVALID` |
| `max_audio_seconds`, `max_image_pixels` — decoded | 1,800 s, 67,108,864 (8,192 × 8,192) | `413` / `MEDIA_TOO_LARGE` |
| `convert_deadline` | 60 s | `413` / `MEDIA_TOO_LARGE` |
| `cold_wait` — a request waiting for its model's load | 600 s | `503` / `LOADING` |
| `job_poll`, `job_poll_max` | 1 s, 5 s | — |
| `job_deadline` — submit to the engine's `done` | 3,600 s | the job `failed`, `JOB_TIMEOUT` |
| `max_job_output_bytes` | 2 GiB | the job `failed`, `OUTPUT_TOO_LARGE` |
| `job_ttl`, `max_jobs` | 86,400 s, 64 | the job is removed |
| `ws_idle`, `ws_max_session` | 300 s, 3,600 s | the session is closed with a status that says which |
| `max_frame_bytes` | 16 MiB | the session is closed |

`cold_wait` is long for the reason `upstream_first_byte` is (D-F11-27): on a processor a large model takes
minutes to load, and a limit that cut it would turn a slow machine into a broken one.

**D-F11-60 — The discipline test grows by the public shape, and not by any engine.** The paths of §11.1 and the
names of the members Fire writes or reads in the public shapes — the job document, the timed-text formats,
`data[].b64_json`, `response_format` and its values, the form fields `model`, `stream`, `response_format`, `file`,
`image` — are in one module, `shape`, and the test
of A-F11-15 allows those and nothing else. An engine's paths, members and conditions come from the adapter at
run time and are never in the sources. A-F11-14 grows by one file kind: the router writes `keys.json` and
under `jobs/`, and nothing else.

### 11.8 Per operating system

The router, the media helpers, the job store and the WebSocket relay behave the same on Windows, Linux and
macOS, on x86-64 and ARM64: sockets, threads, files and time from the standard library, decoders in safe Rust.

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| `jobs/` protection | the folder's access list, as `keys.json` | mode `0700` for the folder, `0600` for its files | the same as Linux |
| What residency is proven on | a Windows machine, against the stand-in engine with claims of its own choosing, and real engines on the processor | the pipeline's Linux job, against the stand-in engine | nothing until a Mac test machine |

**Not on a platform, on purpose:** nothing. **Unproven for want of a test machine:** a card's memory given
back when an on-demand engine is unloaded and taken by the next one (an NVIDIA, an AMD and an Intel card, on
Windows and Linux); unified memory shared by several engines on a Mac; every model type on ARM64.

### 11.9 Acceptance criteria (M6)

Every criterion is a test; "the stand-in engine" is F10's, which gains a mode per body kind (an embedding, a
transcription with segments, audio bytes, an image's bytes, a job with a status, a WebSocket that echoes).

- **A-F11-21** Every row of §11.1's route table: without a key `401`, identical to the M3 answers; with a key and
  a model of the route's slot, the stand-in engine gets the client's bytes and the client the engine's; with a
  model of another slot, `404` / `MODEL_DOES_NOT_SERVE_ROUTE` with `param: "model"`.
- **A-F11-22** A form with the model in a field after the file part is routed by it; a file part's bytes are
  never parsed (a part that is not valid in any format still reaches a `passthrough` engine whole); past each
  bound of the form, `MULTIPART_INVALID`; a `multipart` route with a JSON body is `MEDIA_TYPE_NOT_ALLOWED`; a
  form one byte above `max_upload_bytes` is refused from its header with nothing read.
- **A-F11-23** Under `rewrite`, the engine receives the mapped body: a moved member at its new path, every
  other member with its bytes, a number of seventeen digits with seventeen; each event of a stream rewritten as
  it arrives; `strip_unknown_fields` without an accepted list is `ADAPTER_INVALID`.
- **A-F11-24** `response_fill`: a transcription in each of `text`, `srt`, `vtt`, `verbose_json` from one engine
  answer with segments, against golden files; an image's bytes as `b64_json`; `usage` absent where the engine
  stated none; `response_format: url` is `FIELD_NOT_SUPPORTED`.
- **A-F11-25** The helpers over fixture files of every accepted format convert to the stated output; an AAC
  file is `MEDIA_FORMAT_NOT_SUPPORTED`; a file whose header promises ten hours is `MEDIA_TOO_LARGE` before its
  samples are made; a truncated and a corrupt file of each format are `MEDIA_NOT_DECODABLE`, and the server
  answers the next request.
- **A-F11-26** A job: submit answers at once with `queued`; the stand-in engine's job runs, is polled, its
  output fetched and hashed; `GET` shows `done`; the content is the engine's bytes; another key gets
  `JOB_NOT_FOUND`, byte for byte the answer for an id that was never made; content before `done` is `JOB_NOT_DONE` with a `Retry-After`; `DELETE` removes
  the folder; an output one byte over its bound fails with `OUTPUT_TOO_LARGE` and leaves no file; after a
  restart of the server a running job is `failed` / `ENGINE_RESTARTED`; an ended job is removed after
  `job_ttl` (the clock is the test's); `job.json` holds no word of the prompt.
- **A-F11-27** A realtime session through the stand-in engine echoes frames both ways byte for byte; an
  extension offered by the client reaches the engine stripped; a page's `Origin` is refused; the
  `max_sessions` plus first is `TOO_MANY_SESSIONS`; a frame over `max_frame_bytes` closes the session with its
  status; the session's `RequestTiming` has its bytes and no token count.
- **A-F11-28** Residency, over the stand-in engine with claims the test states: a cold model is loaded by its
  first request, which is answered after the load and carries `load_wait_ms`; two requests for two cold models
  load one after the other; a load that does not fit unloads the least recently used idle model and not a busy
  one, nor a resident one; with the only candidate busy, `NO_ROOM` with a `Retry-After`; with nothing to
  unload and no room, `MEMORY_NOT_AVAILABLE`; the claim is released only after the supervisor says the memory
  was given back; a model idle past `idle_unload_s` is unloaded and the next request loads it again.
- **A-F11-29** A cold model that does not load within `cold_wait` is `LOADING`; one whose start fails is
  `LOAD_FAILED` for every waiting request, and `DEGRADED` after its limit; a resident model that is starting is
  still `STARTING` at once.
- **A-F11-30** `GET /v1/models` shows `cold` for an on-demand model and loads nothing; with an `active.json`
  of M3 it answers byte for byte as before, and an on-demand load is `MEMORY_NOT_AVAILABLE`.
- **A-F11-31** The discipline tests of A-F11-14 and A-F11-15 pass with the `shape` module and `jobs/`; a test
  over the sources finds no decoder outside the helper module, and the manifest names no decoder crate whose
  licence is not permissive.

### 11.10 The path test for M6: what the endpoint answers for

On this machine (Windows x64, processor only), on a root set up by a run that planned `text`, `embeddings`,
`stt`, `tts` and `image` (F09 §16): `text` and `embeddings` resident, the three others on demand.

| # | Step | Observed |
|---|---|---|
| M6.1 | `fire serve`, `GET /v1/models` | five models; two `ready`, three `cold` |
| M6.2 | a chat completion, an embedding of three sentences | `200` each, the engines' bytes |
| M6.3 | a transcription of the fixture recording, as `srt` | `200`, the first request waits for the speech model's load (`load_wait_ms` above nought), the answer is timed text |
| M6.4 | speech of one sentence | `200`, audio bytes; the speech-to-text model unloaded first if the ledger needs the room, and the admin's view says why |
| M6.5 | an image of the smallest size the model's entry allows | `200`, the image as `b64_json` |
| M6.6 | no request for `idle_unload_s` (the fixture's is short); the test waits for the residency view to show the three `cold`, an event with a deadline, never a sleep | the three on-demand models are unloaded; their claims are released; `cold` again |
| M6.7 | a video job | through the stand-in engine only: a processor cannot make a video in a test's time (video on a card waits for a test machine) |
| M6.8 | a realtime session | through the stand-in engine only, unless the knowledge base's M6 release carries a realtime engine that runs on a processor |

### 11.11 Open questions (M6)

| # | Question | Default applied |
|---|---|---|
| **Q-F11-11** | Should Fire translate between text shapes — serve `messages` from an engine that speaks `chat` only? | No in M6. It is a translator of whole request and answer shapes, streams included, with a second opinion on every field; served only where an engine speaks the shape. |
| **Q-F11-12** | AAC, M4A, Opus and audio in video containers have no decoder in pure Rust under a permissive licence; the ones that exist are under a file-level copyleft licence or are C libraries. | **Licence.** Default: not accepted for conversion (`MEDIA_FORMAT_NOT_SUPPORTED`, naming the formats that are); passed to the engine untouched where no conversion is asked. |
| **Q-F11-13** | How long may a job's output stay on disk? | **Privacy.** Default: until deleted, or 24 hours after the job ended, readable by its owner only, never shared; removed by `fire uninstall`, not by `fire undo`. |
| **Q-F11-14** | An engine that loads and unloads models inside one server of its own: let it, and give it several slots in one process? | Not in M6: one instance per slot, so the ledger counts what it can see. The knowledge base is asked to state such an engine's option that holds one model (`R-F-M6-5`). |
| **Q-F11-15** | Should a request be able to say it will not wait for a cold load? | Not in M6: a client that does not want to wait sets its own timeout and leaves; the load goes on (D-F11-54). |
| **Q-F11-16** | Should a job be readable by every key, as a model is? | No: by the key that made it (D-F11-47). A shared job is a setting a person makes, with a page for it (M7). |

### 11.12 What this section needs from its neighbours

Numbered `…-M6-k` so that they do not collide with the requests of the M5–M8 slices written beside this one.

**To F01.** `AR-F01-M6-1` `fire-types`: `Route`, `BodyKind`, `ModelState::Cold`, the members `ModelCard.fire`
gains, `ActiveConfig.residency` and `.devices`, `RequestTiming`'s three members, `JobId` (prefix `job`),
`JobRecord`, `JobError`, `ResidencyView`, the reasons of §11.3; the layout's line for `jobs/`. All additive.

**To F03.** `AR-F03-M6-1` `fire-net`'s loopback client: a request whose body is written from a reader (a form
rebuilt around a converted part); a WebSocket opening that answers the engine's `101` and its headers, after
which the connection is handed over as two byte streams; a whole answer read into a file with a bound.

**To F12.**

- `AR-F12-M6-1` Routes from `Route`: a path with one variable segment (`/v1/videos/{job_id}`), `GET` and
  `DELETE` on the data plane, and `Router::route_of` answering for all of them before a body is read.
- `AR-F12-M6-2` A `multipart` route's bound is `max_upload_bytes`.
- `AR-F12-M6-3` The data plane answers with D-F12-70's `conflict` (47, 409) for `JOB_NOT_DONE`, its `type`
  `invalid_request_error`, and reuses D-F12-70's `MEDIA_TYPE_NOT_ALLOWED` (415) for a form route's body.
- `AR-F12-M6-4` `/v1/realtime` accepts one query parameter, `model`, and an upgrade to a WebSocket; a key in
  the query stays refused, as every credential in an address is.
- `AR-F12-M6-5` The OpenAPI document lists every route of §11.1, with Fire's own job document described and
  the engines' bodies not.
- `AR-F12-M6-6` The supervisor's thread (D-F12-39) answers `load` and `unload` with tickets, keeps the tick of
  D-F11-55, and starts on demand nothing a request did not ask for. *D-F12-40 is amended*: a request may ask for
  a load of an on-demand instance.
- `AR-F12-M6-7` `GET /fire/v1/residency`, `POST /fire/v1/models/{model}/load`, `POST …/unload`, admin only,
  under the rules of the writing routes M5 builds (the lock's purpose, the body bound, the idempotency key).

**To F15.** `AR-F15-M6-1` `fire status` shows each slot's residency and state and the ledger's devices;
`fire models load|unload <model>` through the server's routes; the docs page of the endpoint lists every route,
the media formats accepted, and how a job is followed.

**To the knowledge base** (numbered across M6's parts of F06, F09, F10 and F11):

- `R-F-M6-1` Every engine's adapter is `passthrough` unless it cannot be; the validator says why for each that
  is not, so the shapes that need Fire to write a body stay few.
- `R-F-M6-2` An adapter states, per route, the request members the engine accepts, for `strip_unknown_fields`;
  the validator refuses `strip_unknown_fields` on an adapter whose kind is not `rewrite` (D-F11-43).
- `R-F-M6-3` An adapter states, per route and helper, which form part a media helper converts.
- `R-F-M6-4` An adapter of kind `submit_poll_fetch` states `jobs { submit, status, result, cancel?, id_at,
  done_when, failed_when, cancelled_when? }`: three paths of the engine, where the engine's job id is in its
  answer, and a dotted path and a value for each condition.
- `R-F-M6-5` A service of an engine whose server can hold several models is defined so that one start holds one
  model; its adapter says `one_model_per_process` accordingly.
- `R-F-M6-6` A model entry of a slot other than `text` states its routes' limits that a client must respect —
  the longest input in tokens for `embeddings` and `rerank`, the image sizes for `image` — so that the docs and
  the model card can say them; Fire does not enforce them, the engine does (D-F11-24's rule).
- `R-F-M6-7` A fixture recording and a fixture image for the path test, as artifacts of the release with their
  hashes, their length in seconds and their size in pixels.

### 11.13 Residency

What §11.6 leaves to the code, and the interface the plan's "functions other crates call" sketches, made exact.

**D-F11-70 — `Backends` gains five questions, each with an answer for a backend of M3.** The trait stays the one
way the router reaches an instance (A-F11-14: it links nothing that starts a program). Added, each with a
default so that every `Backends` written before M6 compiles and behaves as it did:

| Question | Answer | Default |
|---|---|---|
| `load(service) -> LoadTicket` | the supervisor's thread starts the instance; the ticket completes with `Ok(())` when it is ready and proven, or with the start's failure | a ticket completed at once with a failure that carries no code: nothing can be loaded |
| `unload(service) -> ReleaseTicket` | the thread stops the instance and waits for its release (F10, D-F10-78); the ticket completes with `Released { observed }` | a ticket completed at once, `observed: true` |
| `held() -> HeldMemory` | F10's `held()`, as the thread last saw it | nothing held |
| `claim(service) -> Option<MemoryClaim>` | the instance's claim as its record holds it; `None` when its definition claims nothing | `None` |
| `free(devices) -> Vec<DeviceFree>` | what the machine has free now on each device asked, for the admin's view only (`free_now_bytes`) | every device unread |

A **ticket** (`fire_router::Ticket<T>`) is an event: `wait(until)` blocks until it is completed or `until`
passes, and returns the outcome or `None`; whoever completes it (`Completion<T>::complete`) wakes every waiter
and runs, once, every hook registered with `on_done` — after the outcome is set and outside the ticket's own
lock. Nothing in the router waits by sleeping: a wait is on a ticket or on the ledger's condition, in slices of
`client_poll` so that a client that left is seen (D-F11-54).

**D-F11-71 — One load at a time is the ledger's token, held for the load and not for the wait.** The token is
taken by the request (or the admin's load) that finds no load under way, before the fit is checked, and given
back by the load ticket's `on_done` hook — so a request that stops waiting (`cold_wait` passed, the client
left) leaves the load and the token where they are, and the next load starts when this one has ended, not when
its first client gave up. Loads wait for the token in the order they asked (first in, first out). A request for
an instance whose own load is under way joins that load's ticket and asks for nothing.

**D-F11-72 — The fit, exactly.** For each device the claim names, `held_bytes` (from `held()`, the claims of
every instance starting, ready, or stopping and not yet released) plus the claim's bytes there must be at most
that device's `budget_bytes`. An instance `held()` lists as `unclaimed` counts as holding the whole budget of
every device; a load of an instance with no claim fits only when nothing is held anywhere (D-F11-52). A claim
that names a device `active.json` gives no budget for does not fit: the plan and the instance disagree, which is
`MEMORY_NOT_AVAILABLE`. When it does not fit, the candidates of D-F11-53 are counted off in order of last use
(an instance never used is the oldest) until it would fit, and only then is anything unloaded — one at a time,
each waited for until its release completes, and the fit is checked again from a fresh `held()`. Nothing is
unloaded for a load that would not fit after all of them: then `NO_ROOM` when the on-demand instances that are
busy or starting would have made the room, and `MEMORY_NOT_AVAILABLE` otherwise.

**D-F11-73 — What busy is.** A request counts as in flight on its instance from the moment its model is found in
the configuration until its answer has been written or refused: while it waits for a load, for a sequence and
for the engine. `last_used` and `idle_since` are set when the last of them ends. An instance with a request in
flight, a load waiting for it, or a load or an unload of its own under way is busy; the job thread and the
realtime relay (§11.16's `jobs`, §11.17's `ws`) take the same count through `Router::using(service)`, a guard.

**D-F11-74 — The two admin acts, and a resident model.** `Router::load(model)` asks the manager to load the
model's instance exactly as a request would — the token, the fit, the room, the ticket — and returns at once with
what it asked: the load goes on, and its end is in the view (`state`, `load_refused`, `start_error`). The work of
the fit and the room is the caller's thread's; `fire serve`'s `Host` gives it a thread of its own (F12,
D-F12-102). `Router::unload(model)` asks for the unload and returns; the instance's `unloaded` says `by_hand`. A
**resident** instance unloaded by hand is *held down*: a request for it is `NOT_RUNNING` and the tick never loads
it, until a load by hand or the server's next start (D-F11-58). A load by hand of a resident instance is checked
against the ledger when `active.json` gives a budget, and passes it when it gives none (a file of M3–M5), since
its resident slots start as before (D-F11-52); a load by hand of an on-demand instance without a budget is
`MEMORY_NOT_AVAILABLE`, as a request's is.

**D-F11-75 — A failed load.** Every request waiting on the ticket is answered `LOAD_FAILED`; the view keeps the
start's code (`start_error`) and `load_refused: LOAD_FAILED` until the next load of that instance succeeds. The
supervisor's thread counts the failed start as an end of the instance against its limit (F10, D-F10-94), so
after its limit the instance is `degraded`: a request is then `DEGRADED` at once and asks for no load. A later
load by hand clears the count, as an explicit start does (D-F10-19). *Which requests are "waiting"* (so that a
request on a busy machine cannot miss the failure, ask for a second load and wait out `cold_wait`): every request
counted in flight on the instance when the failure is reported —
one waiting on the load, one waiting for the load token, and one still on its way to looking — is answered
`LOAD_FAILED`; the ledger counts the instance's failed loads, and a request compares the count with the one it
found when it was counted in flight. A request counted after the failure is a new one and asks for the load again
(within the limit). *A request that arrives while the load is being asked:* the instance already says it is
starting, and the load's ticket is not yet in the ledger.
A request for an on-demand instance whose load this router holds the token for waits for the ticket and then for
the load, as one that came a moment later does; only a start this router did not ask for is `STARTING` at once.

**D-F11-76 — The tick.** `Router::tick(now)` is called on a timer by whoever owns the engines (F12, D-F12-101).
It unloads each on-demand instance that is ready, idle — nothing in flight, nothing waiting — and whose
`idle_since` is older than `idle_unload_s`, with the cause `idle`; it asks for the unload and does not wait for
it. Without `idle_unload_s` it does nothing. A request that arrives while the unload runs waits for the release
and then loads the instance again (D-F11-55): the manager knows the instance is being unloaded, so the request
is never sent to it.

**D-F11-77 — The list of models of a file of M3, and the view.** With an `active.json` that gives no `devices`
(published before M6), the cards are written as before — no `residency` member, and an on-demand model is
`unavailable`, not `cold` — so the answer is byte for byte the M3 one (A-F11-30); an on-demand model is still not
loaded and a request for it is `MEMORY_NOT_AVAILABLE`. With `devices`, every card says its `residency`, and an
on-demand model that is not loaded, not loading, and not held down is `cold`. `Router::residency()` is the
`ResidencyView`: `devices` in the order of `active.json` with `held_bytes` from `held()` (an unclaimed instance
counts as the whole budget) and `free_now_bytes` from `free()`; `instances` in the order of `active.json`, each
with its claim, its state as `lookup` says it, and the ledger's own facts.

**D-F11-78 — Where the hook sits.** The residency check runs after the model is found in the configuration and
before admission (D-F11-18): an on-demand instance that is not ready is loaded, and waited for, there; a resident
one keeps D-F11-20's answers at once. A request that waited carries `load_wait_ms` in its timing, from the
moment it began to wait to the moment its instance was ready. The routes of §11.14 to §11.17 (forms, jobs, realtime) call
the same one function, `Router::ready_instance`, so that every route meets residency in one place.

**D-F11-79 — What proves it, and what does not.** The library's tests drive the manager over a `Backends` of
their own whose loads and releases the test completes (events, never a sleep), with claims and budgets the test
states (`tests/residency.rs`); the router's tests over the stand-in engine keep proving the forwarding. The
binary's test (`fire-cli/tests/serve_residency.rs`) proves the thread's tickets and the admin routes on the
stand-in. *Not proven here:* a card's memory given back as the ledger is told (not yet run on real hardware).

- A-F11-28 is `tests/residency.rs`: `a_cold_model_is_loaded_by_its_first_request`,
  `two_loads_run_one_after_the_other`,
  `the_least_recently_used_idle_model_is_unloaded_and_no_busy_or_resident_one`,
  `a_busy_candidate_is_no_room_with_retry_after`, `nothing_to_unload_is_memory_not_available`,
  `a_claim_is_released_when_the_supervisor_says_so`, `an_idle_model_is_unloaded_and_loaded_again`.
- A-F11-29: `a_load_past_cold_wait_is_loading`, `a_failed_load_answers_every_waiting_request`,
  `a_resident_model_starting_is_still_starting_at_once`.
- A-F11-30: `the_list_shows_cold_and_loads_nothing`, `an_active_config_of_m3_loads_nothing_on_demand`.

### 11.14 Routes and bodies

What §11.4 and §11.5 leave to the code for the routes and their bodies, made exact.

**D-F11-80 — The table is looked up by method and path, before a body is read.** `Router::route_of(method,
path)` reads `Route::paths()` (F01's table) and answers one of three: `Served { route, method, body, body_bytes,
template, job }`; `MethodNotAllowed { route, allow }` — the path is the table's and the method is not one it
takes, `allow` the `Allow` header's value (`GET, DELETE` for a job's path); or `NotServed`. *Amends M3's
`route_of(path)`*, whose single method per path a job's path does not have. A job's segment is taken as text:
one to sixty-four letters, digits, `_` and `-`, else the path is not the table's; whether it names a job, and
whose, is the job store's (`JOB_NOT_FOUND`, the same answer for an id that was never made). `template` is the
table's path with `{job_id}` in it, which is what the request log writes: a client's path, and so a job's id,
is in no log. `realtime` is the table's and is served by its relay (§11.17).

**D-F11-81 — A form is judged from its header first.** For a `multipart` route the server asks
`fire_router::form::boundary(content_type)` before it reads a byte (`AR-F12-M6-2`, `-3`): a type that is not
`multipart/form-data`, or one with no `boundary`, is `415` / `MEDIA_TYPE_NOT_ALLOWED`; a boundary the standard
does not allow — empty, longer than seventy characters, ending in a space, holding a character outside RFC 2046's
set, or stated twice — is `400` / `MULTIPART_INVALID`. Then the length against `max_upload_bytes` (64 MiB),
from the header alone, as for JSON. *Reason:* a 64 MiB upload refused after it was read is 64 MiB of memory taken
for a request that was never going to be served.

**D-F11-82 — The form reader, exactly.** The body is walked once, in linear time whatever it holds (the
boundary is found by a prefix-table search, not by comparing it at every byte): an optional preamble, then each
part between two delimiters (`CRLF--boundary`), its headers ending at the first empty line, then the closing
delimiter (`--boundary--`); an epilogue is allowed and not read. Each part must have one `Content-Disposition:
form-data` with one `name` (quoted or not, `\` escapes taken off); a `filename` makes it a file part. The fields
`model`, `stream` and `response_format` are read as UTF-8 text, each at most once — a field stated twice is
`MULTIPART_INVALID`, since which one the client meant cannot be told. `MULTIPART_INVALID` too: past
`max_multipart_parts` (32), a part's headers past `max_part_header_bytes` (8 KiB), a named field past
`max_field_bytes` (64 KiB), a part with no disposition or no name, a line that is not a header, no closing
delimiter. A form with no `model` field, or an empty one, is `MODEL_MISSING` with `param: "model"`, as a JSON
body's is. A file part's bytes are not looked at: not their type, not their encoding.

**D-F11-83 — The slot and the adapter, in that order.** After the model is found in `active.json`: its slot
must be the route's (`Route::slot`), else `404` / `MODEL_DOES_NOT_SERVE_ROUTE` with `param: "model"` — said from
the configuration alone, whatever the instance's state. Then, as in M3, the instance's state; then the adapter:
two statements that differ are `ADAPTER_CONFLICT` as before, and a route the statement does not list is
`MODEL_DOES_NOT_SERVE_ROUTE` (*amends* M3's `ROUTE_NOT_SERVED` for it, D-F11-39).

**D-F11-84 — What is forwarded as it is, and what needs more.** `passthrough` is forwarded on every route
whose body is `json` or `multipart`: `chat`, `completions`, `responses`, `messages`, `embeddings`, `rerank`,
`audio_transcriptions`, `audio_translations`, `audio_speech`, `images_generations`, `images_edits`. An adapter
whose kind is `rewrite`, or that names a media helper in `request_pre` or anything in `response_fill`, is carried
out by §11.15 (D-F11-88): forwarding it without the conversion or the fill it asks for would hand the engine a
file it cannot read, or the client a format it did not ask for. `strip_unknown_fields` named by an adapter whose
kind is not `rewrite` is `ADAPTER_INVALID` (D-F11-43). `submit_poll_fetch` is §11.16's and `ws_proxy` §11.17's;
`POST /v1/videos` is always a job, whatever its engine says (D-F11-47).

**D-F11-85 — `response_format: url` on an image route is refused before anything else is asked.** Read from the
JSON body's copy or the form's field, on `images_generations` and `images_edits` only: `400` /
`FIELD_NOT_SUPPORTED` with `param: "response_format"` (D-F11-45), whatever the adapter's kind and before the
instance is looked at. `param` of `FIELD_NOT_SUPPORTED` is always `response_format`: it is the one field Fire
refuses a value of.

**D-F11-86 — `usage` is read where the answer is JSON or an event stream, and nowhere else.** An answer whose
type is neither (`audio/wav`, `image/png`) is relayed with no copy of its end kept, and its timing has no count
(D-F11-42).

**D-F11-87 — The stand-in engine answers every route.** Below its prefix, every `POST` of
the table's paths is a served route: chat-shaped answers for `chat`, `completions`, `responses` and `messages`
(as M3's); `SERVED_EMBEDDING` for `embeddings`; `SERVED_RERANK` for `rerank`; `SERVED_TRANSCRIPTION`, with three
timed segments, for the two `audio` routes that take a form; `SERVED_AUDIO`, a short WAV, as `audio/wav` for
`audio_speech`; `SERVED_IMAGES`, an image as `b64_json`, for the image routes, or the image's own bytes as
`image/png` with `--image-bytes`. `--echo` answers every one of them with the bytes and headers it was sent, and
every failure switch of M3 holds for every one. The job and the WebSocket modes are §11.16's and §11.17's.

- **A-F11-21** is `tests/routes.rs`: `every_route_is_served_for_a_model_of_its_slot` (each forwarded route, the
  engine given the client's bytes and the client given the engine's), `a_model_of_another_slot_does_not_serve_the_route`,
  `a_route_the_adapter_does_not_list_is_not_served_by_that_model`, `a_job_path_is_routed_by_its_id`; and
  `fire-server/tests/endpoint.rs`, `every_route_without_a_key_is_the_one_401_and_a_form_is_judged_from_its_header`.
- **A-F11-22** is `form.rs`'s unit tests
  (`the_model_is_found_after_the_file_part_and_the_file_is_never_parsed`, `past_each_bound_the_form_is_invalid`,
  `a_form_that_cannot_be_read_is_invalid`, `the_boundary_is_judged_from_the_header`,
  `the_boundary_is_found_in_linear_time_whatever_the_body_holds`), `tests/routes.rs`
  (`a_form_is_routed_by_its_field_and_refused_by_its_bounds`: a JSON body on a form route, a form cut short, past
  `max_multipart_parts`, no model) and the server's test above (a form one byte over `max_upload_bytes`, refused
  from its header).

### 11.15 Rewrite, fill and media

D-F11-88 … D-F11-97. What §11.5 leaves to the code for the rewrite, the fills and the media helpers.

**D-F11-88 — What an adapter is carried out as.** `adapter::plan` reads the statement once per request:
`passthrough` and `rewrite` are carried out, each with the media helpers of its `request_pre` and the fills of its
`response_fill`; `submit_poll_fetch` and `ws_proxy` are carried out by §11.16 and §11.17. Moving a member is
`rewrite`'s as removing one is (D-F11-43): a `request_map` or `response_map` stated by an adapter of another kind
is `ADAPTER_INVALID`, as `strip_unknown_fields` is. A map whose path is not the adapter schema's dotted path is
`ADAPTER_INVALID`.

**D-F11-89 — The tree.** `rewrite::parse` reads a JSON text into a tree that keeps the text of every scalar as
it was written — a number with every digit, a string with its escapes — and the bytes of every object and array
nothing touches; depth is bounded at 128. A tree is written back by joining those texts: an untouched value is
the bytes that came, and an object a member left or joined is written without the spaces it had between its
members (its members' values keep theirs). A request that does not parse is `BODY_NOT_JSON`; an answer,
`UPSTREAM_INVALID`. No serialiser is applied: the discipline test still holds every module but `rewrite` and
`fill` to writing no body.

**D-F11-90 — A move never overwrites.** The map's members are applied in the order of their source paths (the
release's map is sorted). A member that is not there moves nothing; nor does one whose destination is already
taken, is reached through what is not an object, or holds an index — an index says where a value is in a list,
not where a new one goes. Such a member keeps its place and its bytes. *Reason:* a value is never changed
(D-F11-44), and overwriting one the client sent at the destination would change it in silence.

**D-F11-91 — `strip_unknown_fields`, after the map.** Under `rewrite`, once the request map has run, the
top-level members the adapter's `accepted_fields` does not list for the route are removed — the list names the
engine's members, which is what the map has made them. With no list for the route, the model is not served:
`ADAPTER_INVALID` (D-F11-44, `R-F-M6-2`).

**D-F11-92 — Only a success is shaped, and a stream event by event.** An engine's answer outside 2xx crosses as it
came, under every kind: it is the engine's refusal. A successful answer is read whole — at most
`max_upload_bytes`, past which it is `UPSTREAM_INVALID` — when a fill applies to it or a `response_map` does and it
is JSON; nothing is written to the client before it is whole, so a failure is still Fire's own answer. A stream
of events under a `response_map` is relayed line by line: a `data:` line whose data is a JSON object is written
mapped as soon as its line is whole, every other line as it came, and the answer has no stated length. `usage`
is read from what the client is sent.

**D-F11-93 — The fills, exactly.** On `audio_transcriptions` and `audio_translations`, when the client's
`response_format` is one the adapter fills and the engine's successful answer is JSON: `text` is the answer's
`text` with the spaces at its ends taken off (`text/plain; charset=utf-8`); `srt` is the segments numbered from
one, each `HH:MM:SS,mmm --> HH:MM:SS,mmm`, its text trimmed, and a blank line (`text/plain; charset=utf-8`);
`vtt` is `WEBVTT`, a blank line, and each segment as `srt`'s with a `.` before the milliseconds and no number
(`text/vtt; charset=utf-8`); `verbose_json` is the answer's `language` and `duration` where it states them, its
`text`, and its segments as `{ id, start, end, text }` with their values as the engine wrote them
(`application/json`). A time is rounded to the millisecond. No text, or segments asked of an answer whose
segments are missing, not a list, or one with a start that is not a number or an end before its start:
`UPSTREAM_INVALID`. On `images_generations` and `images_edits`, when the adapter fills `b64_json` and the engine
answers with an `image/*` type: `{ created, data: [{ b64_json }] }`, `created` being Fire's clock in seconds.
`usage` is what `response_map` moved, and nothing is counted.

**D-F11-94 — The media helpers, exactly.** A file's format is read from its own first bytes: `RIFF…WAVE`,
`fLaC`, `OggS` whose first page holds a Vorbis header, `ID3` or an MPEG audio frame's sync with a layer; for an
image, the image library's reading of the magic bytes, of which PNG, JPEG, WebP, GIF and BMP are read. AAC in
ADTS frames (a frame sync with no layer), an MP4 or M4A file, Opus, any other image format and anything else
are `MEDIA_FORMAT_NOT_SUPPORTED`, naming in the docs what is read (Q-F11-12's default). *Bounds before memory:*
WAV's data length, FLAC's `STREAMINFO` count, and MP3's length from a scan of its frame headers are judged before a
sample is decoded; an image's width times height before a pixel is; Ogg Vorbis states no length and is cut at the
bound as it is read, as is any file whose header lied. Past `max_audio_seconds` or `max_image_pixels`, or past
`convert_deadline` (looked at between chunks of 16,384 samples, and once an image is decoded):
`MEDIA_TOO_LARGE`. A decoder's error, a file that yields no sample, and a decoder's panic — caught at the helper
— are `MEDIA_NOT_DECODABLE`. Audio is mixed to one channel at equal weights and resampled to 16 kHz with a
Hann-windowed sinc whose cut-off is 0.95 of the lower rate's half; samples are written as 16-bit integers. An
image is written as 8-bit RGBA PNG; a GIF gives its first frame; the image library is held to the header's size
and 16 bytes a pixel of allocation.

**D-F11-95 — Which part, and what the engine gets.** The part converted is the adapter's `media_parts[route][helper]`
(`R-F-M6-3`), else the public shape's: `image` for `image_to_png` on `images_edits`, `file` otherwise. A form
without that part is sent as it came: the engine says what it lacks. The form the engine gets is the client's
bytes with that part's content replaced and its `Content-Type` header now the converted one (`audio/wav`,
`image/png`); every other header line of the part, the file name included, and every other part are as they came.
The conversion runs after the instance is ready and before a sequence is taken — it holds no engine — and its
time is the timing's `convert_ms`.

**D-F11-96 — The decoders, and their licences.** Each is pure Rust, built without what it does not need, named in
`media.rs` alone (A-F11-31) and in the workspace manifest with its reason; `deny.toml` holds every crate they
bring in. Until F20's generated notices exist (D-F20-17), this table is the inventory:

| Crate | Reads | Licence | Brings in |
|---|---|---|---|
| `hound` 3.5 | WAV | Apache-2.0 | — |
| `claxon` 0.4 | FLAC | Apache-2.0 | — |
| `nanomp3` 0.2 (`std` only: no layers I and II) | MP3 | MIT OR Apache-2.0 | `nanomp3-core` (MIT OR Apache-2.0) |
| `lewton` 0.10 | Ogg Vorbis | MIT OR Apache-2.0 | `byteorder` (Unlicense OR MIT), `tinyvec` (Zlib OR Apache-2.0 OR MIT) |
| `ogg` 0.8, the package `lewton` itself reads with | the pages of an Ogg file (D-F11-121) | BSD-3-Clause | `byteorder`, as above |
| `image` 0.25 (`png`, `jpeg`, `webp`, `gif`, `bmp`; no threads) | PNG, JPEG, WebP, GIF, BMP; writes PNG | MIT OR Apache-2.0 | `png`, `zune-jpeg`, `zune-core`, `image-webp`, `gif`, `weezl`, `color_quant`, `fdeflate`, `miniz_oxide`, `bytemuck`, `byteorder-lite`, `num-traits` (MIT, Apache-2.0 or Zlib, each), `moxcms`, `pxfm` (BSD-3-Clause OR Apache-2.0), `quick-error` (MIT/Apache-2.0) |

**D-F11-121 — A Vorbis setup header is measured before the decoder reads it.** The helper reads the packets of an Ogg
file itself and hands the decoder one at a time. The setup header's code books are read first and held to what the
packet really holds, and all of a stream's books together to 1,048,576 entries and 16,777,216 numbers: the format's
reference decoder allows a single book no more, and the books in use have a few thousand entries. A header past
that, or cut short, is `MEDIA_NOT_DECODABLE`. The comment header is passed over, because nothing in it is about the
sound, so a file with a broken comment is converted too. A second stream in the same file is played on from its own
headers, each measured the same way. *Test:* `vorbis_setup.rs`'s unit tests, and `media.rs`,
`what_a_vorbis_header_states_is_held_to_what_is_there` and `a_stream_after_the_first_is_played_on_from_its_own_headers`.

**D-F11-122 — A recording is mixed and resampled while it is read.** A decoded sample goes into its frame's mix, the
mix into the resampler, and the source is let go behind it. What is held is the result, 32,000 bytes for each second,
and the few samples of the source the next one is made of. So a recording needs the same memory at any rate and
with any number of channels its file states, and none is refused for either. The result is the one the whole source
gives, and the weights it is made with are kept where the two rates let them come round again, so a long recording
stays far from `convert_deadline`. *Test:* `media.rs`, `a_recording_resampled_as_it_is_read_is_the_one_resampled_whole` and
`what_is_held_of_a_recording_does_not_grow_with_its_rate_or_its_channels`.

**D-F11-97 — The fixtures are ours.** Every file under `crates/fire-router/tests/fixtures/media/` is made from
numbers by the two scripts beside it (Python, and Pillow for the images): a quarter-second tone in WAV (16-bit
stereo at 44.1 kHz, 32-bit float mono at 48 kHz) and in FLAC with verbatim subframes; MPEG-1 Layer III frames of
silence; an Ogg Vorbis stream of silence built from the Vorbis I specification by hand (one codebook, a type-1
floor with no partitions, an unused channel); a 16 × 12 gradient in PNG, JPEG, WebP, BMP and a two-frame GIF; a WAV
and a FLAC whose headers promise ten hours; a PNG whose header states 100,000 × 100,000 pixels; and the first bytes
of an AAC, an M4A, an Opus and a TIFF file. Nothing is downloaded, and no file of anyone else's is copied.

- **A-F11-23** is `tests/bodies.rs`: `under_rewrite_the_engine_gets_the_mapped_body_and_every_other_byte` (a moved
  member at its new path, the others with their bytes, seventeen digits kept),
  `strip_unknown_fields_keeps_the_accepted_members_and_without_a_list_is_adapter_invalid`,
  `a_stream_is_rewritten_event_by_event`; and `rewrite.rs`'s unit tests.
- **A-F11-24** is `tests/bodies.rs`: `a_transcription_is_filled_in_every_timed_text_format` (against
  `tests/golden/`), `segments_asked_of_an_answer_without_them_is_upstream_invalid`,
  `an_image_answered_as_its_bytes_is_handed_as_b64_json`; `fill.rs`'s unit tests
  (`timed_text_matches_its_golden_files`, `image_bytes_become_b64_json`, `usage_is_never_counted`); and §11.14's
  `an_image_is_never_handed_by_an_address`.
- **A-F11-25** is `media.rs`'s unit tests (`every_accepted_recording_becomes_16_khz_mono_16_bit_wav`,
  `every_accepted_image_becomes_png_with_alpha`, `a_format_without_a_decoder_is_not_supported`,
  `a_header_that_promises_ten_hours_is_refused_first`, `a_truncated_or_corrupt_file_of_each_format_is_not_decodable`,
  `a_decoder_that_panics_is_a_file_that_cannot_be_decoded_and_the_next_one_converts`,
  `a_conversion_past_its_deadline_is_too_large`) and `tests/bodies.rs`
  (`a_recording_is_converted_in_the_form_the_engine_gets`, `an_image_to_edit_is_converted_in_its_own_part`: the
  server answers the request after each refusal).
- **A-F11-31**, the decoders' half: `tests/discipline.rs`, `a_decoder_is_named_by_the_helper_module_alone`.
- *Unproven here:* fuzzing the form reader and each helper (plan §Risks) waits for the pipeline's Linux job; a
  real engine's answer under `rewrite` waits for a release that carries one (`R-F-M6-1` keeps them few).

### 11.16 Jobs

D-F11-98 … D-F11-107. What D-F11-47 leaves to the code.

**D-F11-98 — The store.** `Router::with_jobs(root)` keeps the jobs of a state root under its `jobs/` (F01's
layout): one folder per job, `job.json` written whole and atomically at each change of state, `output` once the
output is whole (`output.part` while it is written). Folders are mode `0700` and files `0600` on Linux and macOS;
on Windows they take the state root's access list, as `keys.json` does. `jobs.rs` and `keys.rs` are the crate's
two writers of files (the discipline test, A-F11-31). `job.json` holds the fields of `JobRecord` and nothing of
the request: not its prompt, not a member, not a header. A router without a store — a run's own endpoint — makes
no job: `POST /v1/videos` is `ADAPTER_NOT_BUILT` there.

**D-F11-99 — A submit is answered at once.** `POST /v1/videos` is checked as any request — the key (the server's),
the body, the model, its slot (`video`), its instance ready (a cold one is loaded and waited for, D-F11-78) and its
adapter — and then answered `200` with the job document, `status: queued`, `Fire-Source: router`. The body, with
the adapter's `request_map` applied where it states one, stays in memory for the job's thread and nowhere else.

**D-F11-100 — The adapter a job runs by.** Only the adapter from the release that registered the instance
can describe its job. A later adapter might omit a workflow the instance requires. Its kind
must be `submit_poll_fetch` — a video's engine works as a job (D-F11-47) — and its `jobs` stated, else
`ADAPTER_INVALID`. Its paths are the engine's own, from its root (no `path_prefix`), with `{id}` replaced by the
engine's id of the job, read at `id_at` in the submit's answer: a string or a number of the characters a path holds
as they are (letters, digits, `-._~`), else the job fails `UPSTREAM_INVALID`.

**D-F11-101 — A video's workflow comes from its release.** At setup and when serving again, the instance's
owner resolves the adapter's `workflow` from the verified release of the plan or registration. The router
receives only that instance's declared document. It never opens a path. A missing file, a different release,
an invalid JSON object, duplicate members or ambiguous or missing destinations are `ADAPTER_INVALID`
before a job is created. The document must fit `max_body_bytes`.

For each submit, use a fresh copy. A workflow map fills existing scalar inputs, including indexed ones,
with the JSON scalar at the source path, keeping its spelling. Omitted inputs keep their release defaults.
Only the mapped values enter the workflow. A client cannot supply graph nodes, edges or a replacement
document. A mapped object or array is `FIELD_NOT_SUPPORTED`. Ambiguous input is `BODY_NOT_JSON`.
The resulting body must also fit `max_body_bytes` (`BODY_TOO_LARGE`). The usual job rewrite of D-F11-99
still applies when there is no workflow. A route other than `videos` whose engine works as a job (answered
in the request, D-F11-47) remains `ADAPTER_NOT_BUILT`.

**D-F11-102 — Room.** `max_jobs` counts every job on disk. A submit that would pass it removes the oldest ended
jobs first; when every job there still runs, it is `QUEUE_FULL` with a `Retry-After`, as is a folder that cannot
be made.

**D-F11-103 — The three reads, for the key that made the job.** `GET /v1/videos/{job_id}` is the job document
(`completed_at` and `error` once there are); `GET …/content` is the output with the content type the engine gave
it, `Fire-Source: engine`, once the job is `done` — before, and for a job that ended without one, `JOB_NOT_DONE`
with a `Retry-After` (the document says whether it ever will be); `DELETE …` stops a running job, removes the
folder, and answers the document as it stood (`cancelled` if it ran). Another key, the run's own key for a stored
key's job, an id that was never made, a removed job and a segment that is no id all get one answer, byte for byte:
`JOB_NOT_FOUND`.

**D-F11-104 — The thread is the server's.** The router starts no thread (D-F11-25): a submit leaves a
`PendingJob`, the server takes it after answering (`Router::take_job`) and runs `Router::run_job` on a thread of its
own. The job counts as a use of its instance the whole time (`Router::using`, D-F11-73) and takes a sequence of it
from submit to fetch (D-F11-18), waiting for one up to `job_deadline`; a job whose instance is no longer ready when
its thread starts fails `ENGINE_FAILED`.

**D-F11-105 — The exchanges with the engine.** Submit: `POST` at `submit` with the client's content type and the
body. Status: `GET` at `status`, every `job_poll`, the pause doubling to `job_poll_max`, a wait a `DELETE` wakes;
Check `failed_when`, then the optional `cancelled_when`, then `done_when`. Each compares the value at its path
with a string, a number (as a number) or a boolean. When the engine reports cancellation, keep the finished
record with state `cancelled`, error `CANCELLED` and no output. Never fetch the result or ask the engine to
cancel again. This condition is independent of the optional `cancel` request path. Adapters without it retain
their two conditions. Result: `GET` at `result`, its length judged from the header first, streamed into the folder
and hashed while it is written, cut at `max_job_output_bytes` (`OUTPUT_TOO_LARGE`, the partial file removed).
Cancel: `POST` at `cancel`, where stated, when a running job is deleted or passes `job_deadline` (`JOB_TIMEOUT`).
An answer outside 2xx or a connection that fails is `ENGINE_FAILED`; a status answer that is not JSON,
`UPSTREAM_INVALID`.

**D-F11-106 — Restart and removal.** When a store opens (the server starts), every job `queued` or `running` is
`failed` / `ENGINE_RESTARTED`, and every ended job past `job_ttl` (24 h, Q-F11-13's default) is removed; the
supervisor thread's tick (D-F12-101) removes them again once an hour. `Router::sweep_jobs(now)` is that removal
with a clock a test sets.

**D-F11-107 — What `AR-F03-M6-1` comes to.** Two of its three parts need nothing of `fire-net`: a rebuilt form is
in memory (D-F11-46) and sent as bytes, and an answer is written into a file by the job store from the loopback
client's pieces as they arrive, hashed on the way. Its third part, the WebSocket opening, is §11.17's.

- **A-F11-26** is `tests/jobs.rs`: `a_job_is_queued_at_once_run_polled_fetched_and_hashed` (content before `done` is
  `JOB_NOT_DONE` with a `Retry-After`; the content is the engine's bytes; the record's hash is theirs),
  `a_job_is_its_keys_alone` (byte for byte), `delete_removes_the_folder_and_stops_a_running_job`,
  `an_output_over_its_bound_leaves_no_file` (and a job the engine fails), `a_running_job_fails_when_the_server_starts_again`,
  `an_ended_job_is_removed_after_its_ttl` (the test's clock), `a_job_record_holds_no_word_of_the_prompt`,
  `a_job_needs_a_store_and_an_engine_that_works_as_one`; and on the socket `fire-server/tests/endpoint.rs`,
  `a_job_is_made_followed_fetched_and_deleted_over_the_socket` (the server's own thread runs it).
- *Unproven here:* a real video engine (it waits for a test machine with a card); a job of the run's own key outliving its run cannot happen —
  a run's endpoint keeps no store.

### 11.17 Realtime

D-F11-108 … D-F11-117 (D-F11-115 is a card's routes). What D-F11-48 leaves to the code.

**D-F11-108 — The server hands the router a socket.** `GET /v1/realtime` passes F12's checks unchanged — the
`Origin` check first among them, since a WebSocket is held by no cross-origin rule of a browser — then the key,
then the table; then its query, which must be exactly `model=<id>` (an id of letters, digits, `.`, `_` and `-`;
anything else is `QUERY_NOT_ALLOWED`, and a credential in it is refused before, as every credential in an address
is); then the opening's headers (`Upgrade: websocket`, `Connection` naming `upgrade`, `Sec-WebSocket-Version: 13`,
a `Sec-WebSocket-Key` of sixteen bytes in base 64), else `400` / `MALFORMED_REQUEST`. It then calls
`Router::realtime` with the key's id, the model, the client's key and the sub-protocols it offered, and a
`RealtimeClient`: the server's writer for a refusal, a `101` of its own making, and the connection's bytes each
way. `Sec-WebSocket-Extensions` is never read: it reaches nothing.

**D-F11-109 — The engine first.** After the model's slot (`realtime`), its instance ready (a cold one loaded,
D-F11-78) and its adapter (`ws_proxy`, the route listed — else `ADAPTER_INVALID` or `MODEL_DOES_NOT_SERVE_ROUTE`),
the router counts the session against the adapter's `max_sessions` for the instance — absent, nothing but
`max_inference_connections` bounds it — and past it answers `TOO_MANY_SESSIONS` with a `Retry-After`. It opens
the engine's WebSocket through `fire-net` (`loopback::upgrade`) at the adapter's prefix and Fire's path, with a
key of its own, the engine's secret, and the client's offer of sub-protocols: no query, no extension. An engine
that does not answer in time is `UPSTREAM_TIMEOUT`; one that closes, `UPSTREAM_CLOSED`; one that answers other
than `101`, or with an accept that is not its key's, `UPSTREAM_INVALID`. Only then is the client answered `101`
with Fire's accept of the client's key and the engine's choice of sub-protocol.

**D-F11-110 — Frames cross as bytes.** The relay looks at each side in turn, for five milliseconds at a time, and
writes what one sent to the other as it came: the client's frames, masked, are valid frames to the engine; the
engine's, unmasked, are valid to the client. Each frame's header is read as it goes by — to hold
`max_frame_bytes` (16 MiB) and to see a close — and no payload is. When both sides have sent a close, the session
has ended.

**D-F11-111 — How Fire ends a session.** With a close frame that says why, to each side still there, masked to the
engine as a client's must be: `1001` after `ws_idle` (300 s) with no frame either way or after `ws_max_session`
(3,600 s); `1009` for a frame that states more than `max_frame_bytes`, which is not passed on; `1011` to the client
when the engine went away; `1000` to the engine when the client went away. Fire sends nothing else of its own.

**D-F11-112 — What a session leaves.** One `RequestTiming` when it ends: status `101`, `stream`, the bytes the
client sent the engine as `request_bytes` and the engine's as `response_bytes`, its length as `total_ms`, and no
token count. The session is a use of its instance for the residency manager the whole time (D-F11-73).

**D-F11-113 — The stand-in engine echoes what crossed.** At `/standin/v1/realtime` it answers `101` with the first
sub-protocol offered, refuses an opening that offers an extension (so one that reaches it proves Fire stripped
it), sends a ping before its first answer, and answers each data frame with a binary message in two fragments
whose payload is the received frame's own bytes, header and mask included — a test sees exactly what crossed.

**D-F11-114 — What `AR-F03-M6-1` builds.** `fire_net::loopback::upgrade` (the opening: a request and its answer's
head, every header kept), `Duplex` (the connection afterwards, read with a wait and written whole, with what came
with the head handed on first), `accept_key` and `opening_key` (RFC 6455 §4: SHA-1 and base 64, the crate's own,
tested against the RFC's own example).

- **A-F11-27** is `tests/realtime.rs`: `frames_cross_both_ways_byte_for_byte`,
  `an_extension_is_stripped_on_both_sides`, `one_session_past_max_sessions_is_refused`,
  `a_frame_too_large_closes_the_session_with_its_status`, `an_idle_session_is_closed_with_its_status`, and the
  timing's bytes and absent counts; `ws.rs`'s unit tests (a frame's header read across any split, its payload
  not; a close to an engine masked); `fire-net`'s `the_accept_is_the_rfcs_own`; and on the socket
  `fire-server/tests/endpoint.rs`, `a_realtime_session_opens_over_the_socket_and_a_page_is_refused`.

**D-F11-115 — A card's routes.** `GET /v1/models` lists, on each card of a configuration of M6 (one that states
`devices`), `fire.routes`: the routes of the model's slot that its engine's statement lists — the release's
adapter, or else the instance's `api` — in the table's order (D-F11-57). A configuration of M3 is answered byte for
byte as before, with no `routes`, as with no `residency` (D-F11-77). *Test:* `tests/residency.rs`,
`the_list_shows_cold_and_loads_nothing` (the card's routes) and `an_active_config_of_m3_loads_nothing_on_demand`
(byte for byte).

**D-F11-116 — No credential among the sub-protocols.** The sub-protocols a client offers are handed to the engine
(D-F11-109), and they are the other half of what a page's `new WebSocket(url, protocols)` is given — the place a
client that cannot set `Authorization` puts a key. An opening whose `Sec-WebSocket-Protocol` holds the beginning of
a Fire token (any letter case, `_` written or percent-encoded, as in an address) is refused `400` /
`CREDENTIAL_IN_URL` with the address checks, before the key is looked at and before anything is opened: the key
is exposed, and Fire's key never reaches an engine (D-F11-16). This is what D-F11-48 asks ("a key … in a
sub-protocol, is refused"): without it, a key offered as a sub-protocol would be passed on to the engine. The
reason is the address's, not a new one: its message already says to
treat the credential as exposed. *Test:*
`guard.rs`, `a_credential_in_the_address_is_refused_wherever_it_sits`; on the socket,
`a_realtime_session_opens_over_the_socket_and_a_page_is_refused`.

**D-F11-117 — A frame's header crosses whole.** The relay holds a frame's header back until it is whole and its
length has been held to `max_frame_bytes`; only then does it cross, with the payload after it as that comes. A
frame that is refused sends nothing of itself, whichever reads its header arrived in, and what came before it in
the same read crosses. Fire's own close (D-F11-111) is sent to a side only when what that side was sent ends with
a whole frame; in the middle of an engine's payload, a close would be read as the rest of it, and that side's
connection is only dropped. Passing a header's first bytes on before its length is known would let a close land
inside them. *Test:* `ws.rs`,
`a_header_crosses_only_once_it_is_whole_and_held_to_the_bound`; `tests/realtime.rs`,
`a_frame_too_large_sends_nothing_of_its_header_however_it_arrives`.

## 12. The knowledge base's requests — routes and names

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. The two adapter shapes
need the knowledge base's adapter schema to state them first (F01 D-F01-56). D-F11-119 covers the
named result. D-F11-118 and D-F11-120 are outlines.

**D-F11-118 — A request's `model` is rewritten to the name the engine's own store knows the model by**
(`R-K12-4`; changed). For an instance of an adopted engine that serves from a store of its own, the
registry holds, beside Fire's id of the model, the name read from that store for the file whose digest is the
model's pin (F05 D-F05-38). A request is dispatched by Fire's id as always, and its `model` member is
replaced with that name before it is sent; the answer's `model` is replaced back. A model the store does not
hold under a known digest is not offered through that engine.

**D-F11-119 — A job's result may be fetched by a name its status states** (`R-K12-12`). An adapter may
pair `jobs.result_at`, a dotted path into the completed status answer, with exactly one whole `{result}`
segment in `jobs.result`. The status path must identify the submitted job with `{id}`. An unpaired
field or placeholder, a malformed path or a placeholder on the wrong operation is `ADAPTER_INVALID`
before submission. Existing jobs that fetch by id alone need no new field.

For a result served by a query, pair `result_at` with `result_param` instead of a `{result}`
segment. The parameter name starts with an ASCII letter and holds up to 64 ASCII letters,
digits, underscores or hyphens. Append one query parameter with the checked filename as
its full value. The release supplies a path without a query and the parameter name only.
This form also requires `status_id_at`, a dotted path to the engine job id in the poll.
Whenever this field is set, every poll must identify the submitted job. A missing, invalid
or different id is `UPSTREAM_INVALID` before testing any condition or fetching a result.

Read the name only from the poll that satisfies `done_when`, after checking failure and cancellation. It must be
a JSON string of 1 to 255 ASCII letters, digits or `-._~`, excluding `.` and `..`. If it is missing or
refused, fail the job with `RESULT_NAME_REFUSED` without fetching. The name stays in memory and never
appears in the job record or client response. The usual output size, ownership and digest rules apply.

**D-F11-120 — Reranking through an engine's own route** (`R-K12-15`). The mapped adapter shape
carries the `rerank` route: the engine's path, the members Fire's request's query and documents are sent as,
and where each result's position and score are read from the answer. Fire's own answer shape for the route
does not change.

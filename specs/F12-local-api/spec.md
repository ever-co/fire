# F12 — Local API and server

**Status:** written for M2. Built in M2: the loopback listener, authentication with the admin token and with a
session opened by a one-time launch token, the `Host` and `Origin` checks, the request limits, the four
resources `status`, `machine`, `kb` and `brain`, the release's `catalog` and that catalog judged for this
machine, a run's files under `runs` — its review among them — served as they are stored, the event stream with
its own first event and a run's events read from its journal, the OpenAPI document, and `fire serve`. **Not
built in M2**, each named in §2: binding anything but the loopback address, TLS, the web assets, the model
endpoint, and every request that would change something. **M5's part is §9**: the page served from the binary,
its session handed over in an address's fragment, and the first requests that change something — each handed
to the command that owns the run, so that this crate still writes nothing itself.

**Owns:** `crates/fire-server`, the `fire serve` command.
**Depends on:** F01 (`fire-types`, `fire-state`); F02, F03 and F07 for the documents it serves; F05, F06 and F09
for the resources that wait on them; F11 from M3.

## 1. Why

The browser view, the desktop shell and Ever One all reach Fire on the machine it runs on, and they reach it
the same way: over HTTP on the loopback address. That makes this crate a **security boundary**, and the reason
is not obvious until it is said out loud. A port on `127.0.0.1` is reachable by

- **every process on the machine**, whoever started it, and
- **every web page the user has open**, because a browser will send a request to `localhost` on behalf of any
  page that asks — directly (a cross-site request) or after the page's own host name has been made to resolve
  to `127.0.0.1` (DNS rebinding).

An API that installs drivers and answers to anyone who can open a socket is the worst thing this product could
ship. So the rule of this crate is the rule of the knowledge-base client (F03): **fail closed, and say why.**
Every reason a request can be refused has a name, a stable code and a test, and there is no "could not check,
continue" path.

In M2 the server also carries a property that later milestones give up one resource at a time: **it cannot
change anything.** Not "it has no route that does" — the type a resource is registered with has no way to
express a write (D-F12-20).

## 2. Scope

**In (M2).** The listener on the loopback address. Authentication of every request. The `Host`, `Origin` and
fetch-metadata checks. The limits on header size, body size, connections, streams and time. The resources
`/fire/v1/status`, `/machine`, `/kb`, `/brain`. The event stream `/fire/v1/events`: its framing, its heartbeat,
its lifetime and its first event. The launch token and the session it opens. The OpenAPI document, generated
from the types that serve the responses. `fire serve`.

**Not in M2, on purpose.** Each of these is a decision, not an omission:

| Not built | Why not now | Comes with |
|---|---|---|
| Listening on any address but loopback, and TLS | LAN exposure needs TLS and a key (architecture §16.4); neither exists, and half of one is worse than none | F19, M8 |
| Embedding the web assets | the view is F13's and is not built; serving files is a second attack surface that M2 does not need | F13, M5 |
| Mounting the model endpoint `/v1/*` | there is no engine to route to | F11, M3 |
| Any request that changes something: starting a run, syncing the knowledge base, choosing a brain, probing on demand | M2 is "a plan, and nothing else"; a write needs the writer's lock, idempotency keys and the run machine | F09, M3 |
| `/health` and `/ready` without a token | the design lists them as public; M2 serves **nothing** without a token (Q-F12-2) | F10, M3 |
| Per-origin CORS | off by default in the design; M2 has no switch for it at all | F13, M5 |
| A fallback port and a record of the port in use | it needs a writer, and in M2 the server takes no lock (D-F12-4, Q-F12-4) | F15's client |

**Out, always.** The behaviour behind a resource: what a machine profile holds (F02), what the knowledge base's
status means (F03), which brains exist (F07), what a catalog entry, a run or a run event is (F05, F06, F09).
This crate serves those documents; it defines none of them (D-F12-22). The pages that render them (F13, F14).

## 3. The threat model

Written before the code. Each line is a way the server could be made to answer someone it should not, or to
stop answering someone it should. Each has a control, a decision that fixes it, and a test that fails if the
control is removed; §7 lists the tests.

| # | The attack | The control | Decision | Refusal |
|---|---|---|---|---|
| T1 | A machine on the network connects to the port | The listener binds `127.0.0.1` and nothing else. The address is a constant; no flag, environment variable or settings value reaches it, and a settings file that names another address stops the server from starting | D-F12-3 | start-up: `listen_failed` / `NOT_LOOPBACK` |
| T2 | A local process without the token reads the machine's facts | Every request carries a token; no resource is public, the status and the OpenAPI document included | D-F12-9 | 401 `unauthorised` |
| T3 | A local process guesses the token, one character at a time, from how long a refusal takes | Tokens are 256 random bits; the presented token is hashed and the digest compared in constant time against every live token, with no early exit | D-F12-10 | 401 `unauthorised` |
| T4 | A probe learns which half of its guess was wrong, or which paths exist | A missing, malformed, wrong, expired or spent token is **one answer**, byte for byte, and it is given before the path is looked at | D-F12-11 | 401 `unauthorised` |
| T5 | A web page makes the browser send a request to `localhost` (cross-site request) | A request that carries an `Origin` other than the server's own is refused, as is one whose `Sec-Fetch-Site` says it came from another site. No `Access-Control-*` header is ever sent, so a preflight fails and a response is never readable across origins | D-F12-7, D-F12-8 | 403 `forbidden` / `ORIGIN_NOT_ALLOWED` |
| T6 | A web page's own host name is re-pointed at `127.0.0.1` (DNS rebinding), so the browser thinks the request is same-origin | The `Host` header must be the bound address and port, spelled as `127.0.0.1:<port>` or `localhost:<port>`. It is checked before the token, so a stolen token does not help | D-F12-6 | 403 `forbidden` / `HOST_NOT_ALLOWED` |
| T7 | The token leaks through a URL: a history entry, a proxy log, a `Referer` | A token is accepted in the `Authorization` header only. A request whose address carries anything shaped like a credential is refused whether or not the credential is right | D-F12-12 | 400 `bad_request` / `CREDENTIAL_IN_URL` |
| T8 | The token leaks through the server's own output | No log line, error message or event is built from anything a client sent. A log line holds the route's template, never the address requested; an error message is a fixed sentence | D-F12-13 | — |
| T9 | A launch token is seen in passing and replayed | It opens one session, once, within sixty seconds; it is spent by its first presentation wherever that is, and only the admin token can mint one | D-F12-14 | 401 `unauthorised` |
| T10 | A session outlives the reason it was opened | Sessions live in memory only, end with the process, expire after twelve hours, and cannot mint a launch token or another session | D-F12-15 | 401 `unauthorised` |
| T11 | A request is used to change the machine | A resource is a reader: the registration type has no member for anything but `GET`, a reader is handed no write capability, and the crate never names F01's lock | D-F12-20 | 400 `bad_request` / `METHOD_NOT_ALLOWED` |
| T12 | A huge or endless header block exhausts memory | The request line and headers are read into one fixed buffer; a block that does not end inside it is refused | D-F12-16 | 431 `bad_request` / `HEADERS_TOO_LARGE` |
| T13 | A huge body exhausts memory or disk | M2 reads no body at all: a request that declares one is refused from its headers, and the body is never buffered | D-F12-16 | 413 `bad_request` / `BODY_TOO_LARGE` |
| T14 | A client opens connections and says nothing (slow headers) | The whole header block has one deadline; a connection that misses it is closed | D-F12-16 | 408 `overloaded` / `REQUEST_TIMEOUT` |
| T15 | A client opens more connections than the server can serve | A fixed number of connections is served at once; the next one is answered at once and closed, without a thread | D-F12-16 | 503 `overloaded` / `TOO_MANY_CONNECTIONS` |
| T16 | Event streams are opened and held until nothing else can connect | Streams have their own, smaller cap, a lifetime after which the server ends them, and a write deadline that drops a reader that stopped reading | D-F12-18 | 503 `overloaded` / `TOO_MANY_STREAMS` |
| T17 | A response is embedded, sniffed or framed by another page | Every response says `nosniff`, `no-store`, a same-origin resource policy and a content-security policy that allows nothing | D-F12-8 | — |
| T18 | A handler fails in a way nobody planned for | A panic in a handler is caught at the connection and answered as `failed`; the server keeps serving | D-F12-19 | 500 `failed` |

**What this does not defend against, said plainly.** A process running as the same user can read
`admin.token` — the file's protection is the operating system's, and it is the whole of F01's promise
(D-F01-21). On Windows that protection is the folder's access list, not a per-file one, until one is built.
A process that can read the token is the user, as far as this server can tell. A development server that
forwards requests to this one (§6.3) takes the `Host` and `Origin` checks on itself: they then protect the
forwarder's port, not this one. And the limits of T12 to T16 protect **the server**, not its availability: a
local program that opens every connection the server allows and holds each for as long as the header deadline
lets it keeps everyone else out for as long as it goes on. Every caller is `127.0.0.1`, so there is no address
to hold a quota against. Such a program learns nothing and changes nothing; it can only be in the way, which a
local program can be in cheaper ways.

## 4. Decisions

### The crate and its HTTP stack

**D-F12-1 — One crate, `fire-server`, synchronous, `#![forbid(unsafe_code)]`.** It owns the listener, the
checks, the routes and the stream. It depends on the crates whose documents it serves — `fire-state`,
`fire-probe`, `fire-kb` (without its network feature) and `fire-brain` — and on nothing that can open an
outbound connection or start a process. A test reads the manifest and the sources to keep it so (A-F12-20).

**D-F12-2 — The HTTP stack is the standard library's sockets and a header parser; there is no server
framework and no asynchronous runtime.** The server reads a request with `httparse` — the parser the
mainstream Rust HTTP stack is built on, with no dependencies of its own — over `std::net`, one thread per
connection. Reasons, in the order they weighed:

1. **Every limit of §3 is ours.** T12 to T16 each need a number the server sets and a test that proves it. A
   framework's limits are its own defaults, where it has them at all.
2. **The protocol surface M2 needs is tiny.** `GET` and two bodiless `POST`s, no request body ever, one request
   per connection (`Connection: close`). No pipelining, no keep-alive state, no chunked request decoding — the
   parts of HTTP/1.1 where servers go wrong are the parts M2 does not implement.
3. **The workspace has no asynchronous runtime** and its one HTTP client is blocking for the same reason
   (D-F03-14). A runtime is the largest dependency Fire would carry; a handful of local clients and one event
   stream each do not pay for it.
4. **Nothing new is downloaded.** The parser is already in `Cargo.lock`.

What lost, and why — looked up when this was written, not remembered:

| Considered | Why it lost |
|---|---|
| A small blocking server crate, the long-standing one | Last released in 2022. Its configuration is an address and a TLS setting: no cap on connections, no header limit, no read deadline, so T12, T14 and T15 could not be set, only hoped for |
| A newer small blocking server crate | Maintained and close to what is needed: a connection cap and one global timeout. But header and body limits are internal, a refusal cannot be given before the framework has read the request, and it brings the `http` type crate for a surface of five routes |
| The mainstream asynchronous stack (runtime, HTTP library, router) | The best-audited option and the right one the day the server has TLS, HTTP/2 and many clients. For M2 it is some sixty crates and a runtime bought for five `GET`s; its header limits and connection caps are reachable but only by assembling the pieces by hand, which is the work it was meant to save |
| A blocking wrapper over the mainstream HTTP library | Few users, one maintainer, and it still links most of the asynchronous stack |

The decision is revisited when the server gets a second listener (LAN exposure with TLS, F19) or a request
body: both change the sums (Q-F12-1).

### The listener

**D-F12-3 — Loopback only, by construction.** The listener binds `127.0.0.1` and the address is a constant in
the code. `fire serve` has a `--port` flag and no address flag; no environment variable is read; the settings
value `listen` (`config.json`, default `127.0.0.1:3473`) gives the port only, and if its address part is
anything but `127.0.0.1` or `localhost` the server refuses to start (`listen_failed`, `NOT_LOOPBACK`) rather
than quietly listening somewhere the settings did not say. IPv6 loopback is not bound in M2: one socket, one
`Host` spelling to check (Q-F12-5).

**D-F12-4 — The port.** `--port`, then the port of `listen`, which defaults to 3473. A port
that is taken is `listen_failed` / `ADDRESS_IN_USE`: M2 does not move to another port, because nothing would
tell a client where it went (Q-F12-4). `--port 0` asks the operating system for a free port and is how tests
run; the port in use is in the line `fire serve` prints.

**D-F12-5 — The server takes no lock in M2.** It writes nothing, and reads need no lock (D-F01-15). It must not
hold the single-writer lock, because `fire plan` in another terminal has to take it to write a run's files —
and the server then serves those files. From M3 the server is the writer and holds the lock with the purpose
`serve`. `fire serve` needs an initialised state root and creates nothing: on a root that is not there it
exits with `state_not_initialised`.

### The checks, in the order they run

A request passes these in order; the first that fails is the answer. The order is part of the contract: a
later check never runs for a request an earlier one refused.

| Order | Check | Decision |
|---|---|---|
| 1 | a connection slot is free | D-F12-16 |
| 2 | the header block arrives inside its size and its deadline, and parses | D-F12-16 |
| 3 | no body is declared | D-F12-16 |
| 4 | `Host` | D-F12-6 |
| 5 | `Origin` and `Sec-Fetch-Site` | D-F12-7 |
| 6 | no credential in the address | D-F12-12 |
| 7 | the token | D-F12-9 … D-F12-11 |
| 8 | the path, then the method, then the query | D-F12-21 |

**D-F12-6 — `Host`.** Exactly one `Host` header, equal to `127.0.0.1:<port>` or `localhost:<port>` for the port
actually bound (`localhost` in any letter case). Anything else — another name, another port, no port, a
trailing dot, two headers, none — is `403 forbidden` / `HOST_NOT_ALLOWED`. The request target must be in origin
form (`/path`); an absolute URL in the request line is `MALFORMED_REQUEST`. The check runs before the token, so
that a request arriving under a re-pointed host name is refused **whatever the token says**.

**D-F12-7 — `Origin` and fetch metadata.** A request with an `Origin` header is accepted only if it is exactly
`http://127.0.0.1:<port>` or `http://localhost:<port>`; `null` and everything else is `403 forbidden` /
`ORIGIN_NOT_ALLOWED`. A request with a `Sec-Fetch-Site` header is accepted only if it says `same-origin` or
`none`; browsers send it on requests that carry no `Origin` (an image or a script tag pointed at the port), and
`cross-site` or `same-site` there is the same refusal. A request with neither header is not a browser's
cross-site request and goes on to the token.

**D-F12-8 — No CORS, and responses that cannot be borrowed.** The server never sends an `Access-Control-*`
header, on any path, success or refusal; there is no switch that makes it. Every response carries
`Cache-Control: no-store`, `X-Content-Type-Options: nosniff`, `Cross-Origin-Resource-Policy: same-origin`,
`Content-Security-Policy: default-src 'none'; frame-ancestors 'none'`, `Referrer-Policy: no-referrer` and
`Connection: close`.

### Authentication

**D-F12-9 — Every request is authenticated.** There is no public resource: not `status`, not the OpenAPI
document, not the event stream. The credential is `Authorization: Bearer <token>` and nothing else — no cookie
(a cookie for `127.0.0.1` is sent to every port on the machine, so another local server would receive it), no
query parameter, no custom header.

| Token | Shape | Where it lives | Accepted by |
|---|---|---|---|
| admin | `fire_adm_` + 64 hex (D-F01-21) | `admin.token` in the state root, owner-only; read once when the server starts, through `fire-state`, which refuses a file others can read | every route |
| launch | `fire_lch_` + 64 hex | the server's memory; minted on request | `POST /fire/v1/sessions` only |
| session | `fire_ses_` + 64 hex | the server's memory | every resource and the stream; not the two token routes |

**D-F12-10 — Comparison in constant time.** The presented token is hashed (SHA-256) and the digest is compared
with the digest of **every** live token of the kinds the route accepts, each comparison in constant time and
none skipped after a match. Hashing first makes every comparison the same length whatever was sent.

**D-F12-11 — One answer.** No header, a header that is not `Bearer`, a token of the wrong shape, a wrong token,
an expired session, a spent or expired launch token, and a real token of a kind the route does not accept all
get the same response, byte for byte: `401`, `WWW-Authenticate: Bearer`, and the error document with code
`unauthorised` and one fixed sentence. Authentication runs before routing, so the answer does not depend on
whether the path exists.

**D-F12-12 — Never in a URL.** If the request's address contains a query parameter named like a credential
(`token`, `access_token`, `admin_token`, `launch_token`, `session_token`, `auth`, `authorization`, `key`,
`api_key`, `bearer`, in any letter case) or the prefix of a Fire token anywhere, the request is refused as
`400 bad_request` / `CREDENTIAL_IN_URL`, before the token is looked at and whether or not the header is valid.
The message says to treat that token as exposed. The browser's `EventSource` cannot send a header, so the
stream is read with `fetch`; that is a cost this rule accepts.

**D-F12-13 — Never in output.** The server builds no log line, error message or event from request data. An
error message is a fixed sentence per reason. The request log (`fire serve --log-requests`, off by default)
writes, per request: the method if it is one the server knows, the **template** of the route that matched or
`-`, the status and the reason code. It has no field that could hold a header, a path as sent or a query. Token
values are held in a type whose debug output is `[redacted]` (F01's `SecretValue`).

**D-F12-14 — The launch token.** `POST /fire/v1/launch-tokens`, with the **admin** token, returns
`{"launch_token", "expires_in_s"}` — the one response that holds a token, because handing it over is its
purpose. A launch token is 256 random bits from the operating system, lives sixty seconds, and opens exactly
one session. It is spent by its first presentation: at the session route it opens the session; anywhere else it
is refused and still spent, because a token that turned up in the wrong place has been seen. At most eight are
outstanding; minting a ninth drops the oldest. How a launch token reaches the page is F15's and F16's decision
(`fire open`, the desktop shell); this spec fixes only that it is never in a query string (D-F12-12).

**D-F12-15 — The session.** `POST /fire/v1/sessions`, with a **launch** token, returns
`{"session_token", "expires_in_s"}`. A session token authenticates the resources and the stream for twelve
hours or until the server stops, whichever is first; it is never written to disk. It cannot mint a launch
token or a session. At most sixteen are live; a seventeenth drops the oldest.

### Limits

**D-F12-16 — Every limit has a name, a default and a test.** They are one value, `Limits`, set when the server
is built; `fire serve` uses the defaults and has no flag for any of them.

| Limit | Default | What happens past it |
|---|---|---|
| `max_connections` — connections served at once | 32 | the next is answered `503 overloaded` / `TOO_MANY_CONNECTIONS` from the accepting thread and closed |
| `max_header_bytes` — request line and headers together | 8 192 | `431 bad_request` / `HEADERS_TOO_LARGE` |
| `max_headers` — header lines | 48 | the same |
| `max_body_bytes` — request body | 0 | `413 bad_request` / `BODY_TOO_LARGE`; any `Transfer-Encoding` is the same refusal |
| `header_deadline` — from accept to the end of the header block | 5 s | `408 overloaded` / `REQUEST_TIMEOUT`, then closed |
| `write_deadline` — one write to the client | 10 s | the connection is dropped |
| `max_streams` — event streams open at once | 8 | `503 overloaded` / `TOO_MANY_STREAMS` |
| `stream_lifetime` — how long one stream stays open | 15 min | the server ends it; the client connects again |
| `heartbeat` — silence on a stream | 15 s | a comment line is sent |
| `launch_ttl`, `max_launch_tokens` | 60 s, 8 | D-F12-14 |
| `session_ttl`, `max_sessions` | 12 h, 16 | D-F12-15 |

A refused body is never read into memory; the server answers from the headers, then discards what the client
had already sent — up to one mebibyte, for up to a second — so that the refusal arrives instead of a reset.
A connection refused for want of a slot gets the same courtesy on a thread of its own, for at most eight such
connections at a time; past that it is answered and closed at once.

**D-F12-17 — One request per connection.** Every response says `Connection: close` and the server closes after
it. There is no keep-alive, so there is no second request on a connection to disagree about. A connection that
closes without having sent a byte is not a request: a browser opens connections it never uses, and such a one
is neither answered nor logged. It held a slot until it closed, and the header deadline is what bounds that.

### The event stream

**D-F12-18 — `GET /fire/v1/events` is a server-sent event stream.** `Content-Type: text/event-stream`, no
length, authenticated like every resource. The framing is the standard one, and it is the contract:

```text
id: <n>\n
event: <type>\n
data: <one JSON document on one line>\n
\n
```

`id` counts from 1 per server process. A line that starts with `:` is a comment; the server sends
`: keep-alive` after `heartbeat` of silence, so a reader can tell a quiet stream from a dead one. The first
frame of every stream is the event **`hello`**, whose data is `{"api_version", "heartbeat_s", "lifetime_s"}`:
it tells the reader the stream is open and authenticated and when to expect it to end. `hello` carries **no
`id`**, so it never moves a reader's place in the stream. After `stream_lifetime` the server writes the comment
`: lifetime reached` and closes; the reader connects again. A reader that stops reading is dropped when a write
misses its deadline, and one that falls 256 frames behind is dropped rather than made the reason the others
wait. An event's name is held to lower-case letters, digits, `.`, `_` and `-`, and its data is one JSON document
on one line, so neither can end a line early and begin a frame of its own. `hello` is the only event type this
spec defines: the events of a run are F09's, and the stream carries them, unchanged, once that crate is on
`develop`.

### Errors

**D-F12-19 — One error document, the CLI's.** Every refusal is
`{"error": {"code", "exit_code", "message", "reason"?, "holder_pid"?}}` — the document `fire --json` prints
(D-F15-3). `code` is the class and has one number; `reason` is the stable code of the exact cause, in capitals
like the knowledge base's reason codes. The classes this spec adds take the numbers F15 reserved for the
server (40–49):

| `code` | `exit_code` | HTTP | `reason` |
|---|---|---|---|
| `unauthorised` | 41 | 401 | — |
| `forbidden` | 42 | 403 | `HOST_NOT_ALLOWED`, `ORIGIN_NOT_ALLOWED` |
| `bad_request` | 43 | 400, 405, 413, 431, 505 | `MALFORMED_REQUEST`, `CREDENTIAL_IN_URL`, `METHOD_NOT_ALLOWED`, `QUERY_NOT_ALLOWED`, `QUERY_INVALID`, `BODY_TOO_LARGE`, `HEADERS_TOO_LARGE`, `VERSION_NOT_SUPPORTED` |
| `not_found` | 44 | 404 | — for a path; `MODEL_NOT_IN_CATALOG` for a model the query names and the release does not hold |
| `overloaded` | 45 | 408, 503 | `REQUEST_TIMEOUT`, `TOO_MANY_CONNECTIONS`, `TOO_MANY_STREAMS` |
| `listen_failed` | 46 | — (`fire serve` only) | `NOT_LOOPBACK`, `ADDRESS_IN_USE`, `BIND_FAILED` |

40 stays reserved for "the server could not be reached", which only a client can say (F15). A failure inside
a resource keeps the code the command gives it — `kb_not_synced` (20, HTTP 409), `state_not_initialised`
(3, 409), `state_unsupported` (5, 500), `permission_denied` (6, 500), `kb_unavailable` (22, 503), `failed`
(1, 500) — with the same message, so a client of the API and a reader of the command line see one answer. A
panic in a handler is caught and answered as `failed`.

A build that trusts no key for its channel (D-F03-43) is `kb_unavailable` with the reason `NO_TRUSTED_KEYS`,
HTTP 503 — never a 400: nothing the caller sent is wrong, and the reason is what lets a view tell "this build
cannot use this channel" from "the source could not be reached". No route of this milestone syncs, so no
response carries it yet; the mapping is in place and tested for the first one that does.

### Resources

**D-F12-20 — Read-only by construction.** Three things, each of which would have to be undone on purpose:

1. The method a resource is registered for is a type with **one member**, `Get`. A route for anything else
   cannot be written down.
2. A resource is a `Reader`: a function from a read view of the state root to a document. The view holds no
   `StateLock`, and F01 gives every write under the state root a `&StateLock` parameter (D-F01-15), so a reader
   has nothing to write with. The trait is private to this crate: a resource can only be defined inside it,
   where the next point holds.
3. The crate's sources never name `StateLock`, a file-writing call or a process, and its manifest lists no
   crate that fetches. A test reads both (A-F12-20).

The two token routes are `POST` and are not resources: they belong to the authentication layer, take no body,
and change only the server's memory.

**D-F12-21 — Routing is exact.** A path is compared byte for byte with the table: no decoding, no dot
segments, no trailing slash. Where the table has `{run_id}`, the path must have, in that place, a run id exactly
as F01 writes it — the prefix and the ULID in upper case — and it reaches the reader as a typed `RunId`. Any
other spelling of the same id is a path that is not there, so that one run has one address, and nothing but a
run id is ever joined to the state root's path. An unknown path is `404 not_found`; a known path with another method is
`405 bad_request` / `METHOD_NOT_ALLOWED`; a query string on a route that declares no parameter — every route
but the judged catalog (D-F12-27) — is `400 bad_request` / `QUERY_NOT_ALLOWED`.

**D-F12-22 — A resource returns the document the matching command prints.** The server defines no machine, no
status of the knowledge base and no brain; it calls the crate the command calls and returns the same type.

| Route | Document | Built by | The command that prints it |
|---|---|---|---|
| `GET /fire/v1/status` | `Status` (below) | this crate, from the install record and the build | `fire version --json` and `fire state --json` carry the same fields under the same names |
| `GET /fire/v1/machine` | `fire_types::MachineProfile` | `fire_probe::probe`, fast depth, with the state root, the settings' model folder and the install's machine id | `fire probe --json` |
| `GET /fire/v1/machine/class` | `HardwareClass` | `documents::class::class_of`: the knowledge-base client's summary over the profile's facts, with the release and the rule set it came from, its warnings, and which reading of the machine it is for (D-F12-29) | `fire kb class --json` — the command calls the same function |
| `GET /fire/v1/kb` | `fire_kb::Status` | `Kb::open(root).status(now)`; `kb_not_synced` when nothing was ever accepted | `fire kb status --json` |
| `GET /fire/v1/brain` | `BrainList`: `source`, `selected?`, `brains[]`, `below_minimum[]` | the release's brain catalogue through `fire-brain`'s reader, the stored `BrainSelection`, and each minimum judged against a fast probe through `fire_kb::profile_facts` | `fire brain list --json` |
| `GET /fire/v1/catalog` | `fire_types::Catalog` | `fire_store::catalog` over the release's model entries and artifact pins, as a run reads it; `kb_not_synced` without a release | — (F15's `fire models`) |
| `GET /fire/v1/catalog/models?slot=&intent=&model=` | `fire_types::Ranking` | `fire_agent::Site::ranking`, and for `model` the two lookups of `fire_agent::Board` (D-F12-27) | the ranking behind the plan `fire plan` prints for that intent |
| `GET /fire/v1/runs` | `RunList`: `runs[]`, each a `fire_types::RunRecord` | every `run.json`, oldest first, **as stored** (D-F12-26) | — (F15's `fire runs list`) |
| `GET /fire/v1/runs/{run_id}` | `fire_types::RunRecord` | `run.json`, as stored | — (F15's `fire runs show`) |
| `GET /fire/v1/runs/{run_id}/plan` | `fire_types::Plan` | `plan.json`, as stored; `not_found` until the run has written one | — |
| `GET /fire/v1/runs/{run_id}/review` | F09's `Review` | `review.json`, as stored; `not_found` until the run has written one | `fire plan --json`, byte for byte |
| `GET /fire/v1/runs/{run_id}/journal` | `RunJournal`: `records[]`, each a `fire_types::JournalRecord`, and `total` | the newest 500 lines of `journal.jsonl`, each as stored | — |
| `GET /fire/v1/events` | the stream of D-F12-18 | this crate | — |
| `GET /fire/v1/openapi.json` | the OpenAPI document | this crate | — |
| `POST /fire/v1/launch-tokens` | `LaunchToken` | the authentication layer | — |
| `POST /fire/v1/sessions` | `Session` | the authentication layer | — |

`Status` is this spec's own, as F15 foresaw (D-F15-11): `api_version` (`"v1"`), `api_features[]` (the names of
the resources this server serves, sorted — a client asks for a feature by name instead of guessing from a
version), `state`, `read_only`, `machine_id`, `scope`, `version`, `commit`, `target`, `profile`, `channel`,
`schema_version`, `layout_version`. `state` is the design's vocabulary (`new`, `setting_up`, `ready`,
`degraded`, `tuning`, `updating`, `error`); M2 can set nothing up and always says `new`. `read_only` is `true`
in M2. Active slots, the endpoint, the attachment and the last run are added by the milestones that create them.

The equality between a resource and its command is **tested by running the binary**: the same state root, the
command's JSON and the resource's JSON, compared (A-F12-17). Until F15 moves the commands onto these builders,
`brain` is built twice — once here, once in `fire-cli` — and that test is what holds the two
together.

**D-F12-26 — A stored document is served as it was written, and is never parsed and printed again.** A run's
files are text that another process wrote. A number written as text and read back through a parser can come out
different in its last digit — `…694236` becoming `…69424` is how this was found — and a number that differs
between the file and the wire means the browser and the command show two plans, which is the one thing the
milestone's demonstration exists to rule out. So:

- what is sent is **the file's own bytes with the layout between its tokens removed** — spaces, tabs and line
  breaks outside a string — and nothing else touched: every character of every string and every digit of every
  number leaves as it was stored. That is exactly how `fire plan --json` turns the review into one line
  (D-F09-37), so the two are equal byte for byte;
- a document is still **checked** before it is sent, by parsing a *copy* into the type that owns it. A file
  that does not read is `state_unsupported`, as F01 reports a corrupt file; a file that reads is sent without
  having been through that type;
- the two answers that hold several stored documents — the list of runs and the tail of a journal — are put
  together as text around those documents;
- in the code a stored document is bytes and has no way to become a value (`Stored`), so the mistake cannot be
  made by accident.

A document this server **computes** — the status, the machine, the knowledge base's status, the brains, the
catalog and its ranking — is written out through a value, as every command writes its own, so that a resource
and its command have one layout.

**D-F12-27 — The catalog judged for this machine.** `GET /fire/v1/catalog/models?slot=<slot>&intent=<intent>`
returns F06's `Ranking`: every candidate ranked or kept out, each with its memory plan, its speed estimate and
its evidence level, and every reason.

- *One question.* It is asked through `fire_agent::Site::ranking`, which composes the question the estimator
  is asked (D-F09-36). This crate fills in no field of a `RankRequest`, so the ranking here and the ranking
  behind `fire plan` cannot differ in how they were asked.
- *A model is looked up, not asked for.* `&model=<id>` returns the same `Ranking` reduced to that model with
  the two lookups a run's pick uses: `ranked` holds its best-ranked file (`Board::best_of_model`), or nothing,
  and `filtered` its files that were kept out (`Board::kept_out_of_model`). A model the release does not hold
  is `404 not_found` / `MODEL_NOT_IN_CATALOG`.
- *Nothing ranked is an answer.* An intent no candidate meets is `200` with an empty `ranked` and every
  candidate in `filtered` with its reasons (D-F09-33). It is never a 404 or a 500.
- *Which machine.* The profile the state root holds — `machine/profile.json`, which `fire probe --save`
  writes — and, when it holds none, a fast probe made now. The server never measures: the quick measurements
  take seconds, load the machine and write a scratch file. `fire plan --profile <that file>` plans for the
  same profile, and then the two agree to the last digit; a plan made from a fresh measurement can differ in
  its figures, because the measurement does (Q-F12-12).
- *The query.* `slot` and `intent` exactly once each, `model` at most once, in any order; values are the
  vocabulary's own words and nothing is decoded. Anything else is `400 bad_request` / `QUERY_INVALID`.

**D-F12-28 — A run's events on the stream.** The six events of a run are F09's `RunEvent` (D-F09-38), and the
stream carries them as F09 projects them. A run is made by another process in this milestone, so the server
reads the lines each run appends to its journal — without a lock, looking four times a second and reading a
journal only when its size has changed — and turns each new line into an event with
`fire_agent::events::of_record`, the one place a journal line becomes an event. On the stream the event's name
is the name its type gives it and its data is the event as it serialises: **nothing is added and nothing is
left out**, so no event can carry what a `RunEvent` does not. A line that is a brain call, a search or a note
gives no event. The stream carries what happens **from the moment the server starts**; what happened before is
in the run's documents, and `Last-Event-ID` is not honoured yet (Q-F12-13).

**D-F12-29 — The hardware class is a resource of its own.** `GET /fire/v1/machine/class` returns the document
`fire kb class --json` prints. It is **not** put into `/machine`, for two reasons. `/machine` is the probe's
document and stays equal to `fire probe --json`, which is deliberately free of judgements (D-F03-42). And the
class is a judgement of the knowledge base: the same machine is another class under another rule set, so it
travels with the release and the rule set that derived it and with the warnings the derivation raised — a
document of its own, not a field of someone else's. It is derived by the call a plan is made with, over the
same reading of the machine the judged catalog uses (D-F12-27): the saved profile, or a fast probe. So it is
the class `fire plan --profile <that file>` plans with, which the binary's test checks against the review.

**D-F12-30 — One writer for a document a command and a resource share.** "A resource returns the document its
command prints" holds only while one function writes the document. So where both exist, the function lives in
`fire_server::documents` and the command calls it: the brain list (`brain::list_from`, `brain::machine_facts`)
and the hardware class (`class::class_of`). The same goes for a refusal's sentence: "nothing is synced" on a
build that trusts no key for its channel is written once, in `fire_kb::KbError::sentence_on`, and the command
line and every resource that needs a release take it from there. `probe` and `kb status` already return the
owning crate's own type from one call.

**D-F12-31 — A brain's minimum is served as its terms as well as its sentence.** Each row of the brain list
carries `minimum`, the catalogue's own sentence, and `minimum_terms`: every term as `{fact, comparison,
value}`, with `comparison` one of `equals`, `at_least`, `at_most` and `value` as the knowledge base wrote it.
The fact's name says its unit (`memory.total_bytes`). Turning that into "8 GiB of memory" is presentation and
is the view's; no friendly sentence is written in Rust. `minimum_terms` is absent when a part of the minimum
is one this version cannot judge: a list with a part left out would read as a smaller minimum.

**D-F12-23 — The OpenAPI document is generated from the types that serve.** The route table holds, for each
route, the Rust type of its response; the document's schemas are produced from those types by the generator
that produces `schemas/` (D-F01-9), and the paths from the same table the dispatcher reads. It is served at
`GET /fire/v1/openapi.json` and checked in as `crates/fire-server/openapi/fire-v1.json`; a test fails when the
two differ and rewrites the file under `FIRE_UPDATE_SCHEMAS=1`. Types of other crates gain a schema
for this by a derive, with no change of shape: `fire_kb::Status` and `SummaryWarning`,
`fire_brain::BrainSelection`, and F09's `Review` with everything in it — so the review route is described by
the run machine's own type, while what it sends is still the stored file (D-F12-26). A schema that contains
itself refers to itself by its name in this document, never as `#`, which here would mean the whole
description.

**D-F12-24 — Versioning.** The control plane is `/fire/v1`. Within a version a document only gains fields and
`api_features` only gains names; a client ignores what it does not know.

### `fire serve`

**D-F12-25 — `fire serve [--port <n>] [--log-requests]`.** It resolves the state root (the global flags of
D-F15-2), reads the admin token and the settings, binds, prints **one line** — text, or with `--json` the
document `{"listening", "address", "port", "base_url", "pid", "root", "read_only"}` — and serves until the
process is stopped. The line never holds the token; it says where the token file is. It fails with
`state_not_initialised` (3) without a state root, `permission_denied` (6) when the token file is readable by
others, `state_unsupported` (5) when it is not a token, and `listen_failed` (46) when it cannot listen.

### M3: the model endpoint is mounted

F11 asks this of the server (`AR-F12-6`), F10 asks for the supervisor to have an owner (`AR-F12-3`, `AR-F12-5`),
and both were foreseen here (Q-F12-1). These decisions are the contract of the mounting. Everything of M2 that
they do not name stands as it is.

**D-F12-32 — Two planes on one socket, told apart by the first segment of the path.** `/fire/v1` and what is
under it is the control plane; `/v1` and what is under it is the data plane (D-F11-4). The plane is read from
the path's first segment **at check 3**, because check 3 itself depends on it (D-F12-34: a declared body is
refused there on the control plane only), and it is the only thing read from the path before the token: which
kinds of token a request may present depends on it, and nothing else about the path is looked at until the
token has passed. `/v1` and `/v1/…` are the data plane; `/v1x` is not. A path on neither plane is on the
control plane, whose answer for a path that does not exist is unchanged. A server with no endpoint mounted has
one plane, and treats every request as M2 did, byte for byte. *Amended with the code:* the first text read
the plane after check 6, which would have made check 3 wait for it.

**D-F12-33 — What opens which plane.** The control plane takes the admin token, a session, and a launch token
on its one route, as in D-F12-9. The data plane takes a **data-plane key** and nothing else: a stored key
that is live (`keys.json`, read at each request so that a revoked key stops working at once and a new one
works without a restart), or the key a run made in memory for itself (D-F11-9). The admin token and a session
are refused on the data plane, and a key is refused on the control plane, each with the one answer of
D-F12-11, byte for byte, compared as D-F12-10 says against every live digest of the kinds the plane takes.
There is no access to the data plane without a key, from any address (D-F11-10). A launch token shown at the
data plane is refused like everything else that is not a key, and is spent by having been shown, as it is
wherever it is shown (D-F12-9): a single-use token that survived being sent to the wrong path would not be
single-use. The comparison is one function (`auth::present_key`): the presented text is hashed, compared with
every live digest and with the run's digest — or, where there is no run, with a digest of nothing whose result
is discarded — and the one branch on the outcome is the last line.

**D-F12-34 — The order of checks gains its end, and a body is read last.** Check 3 becomes: *no
`Transfer-Encoding`; and on the control plane no body is declared.* A `Content-Length` on a data-plane request
is not an error at check 3 and nothing of the body is read there. After check 8 — the path, the method, the
query — a route that takes a body runs:

| Order | Check | Past it |
|---|---|---|
| 9 | a `Content-Length` is stated | `400` / `LENGTH_REQUIRED` |
| 10 | it is at most the data plane's `max_body_bytes`, judged from the header alone | `413` / `BODY_TOO_LARGE` |
| 11 | the body arrives inside `body_deadline` | `408` / `REQUEST_TIMEOUT` |

Between 8 and 9 the request takes one of `max_inference_connections` (D-F12-36), so a client cannot hold more
bodies in memory than that. So a request that is not authenticated, or names no route, or uses a method the
route does not take, never has a byte of its body read (D-F11-7). A second `Content-Length` that differs from
the first is `MALFORMED_REQUEST` at check 2, on both planes. A route that takes no body refuses one as the control plane does.
Refusals 9 and 10 are the data plane's document (D-F12-37); 11 is this server's own, as on the control plane.

**D-F12-35 — An answer on the data plane is written through a stream writer.** The router is handed the
writer and decides the status, the headers of its closed list (D-F11-16) and the body. The writer adds the
fixed headers of D-F12-8 and `Connection: close`, and never an `Access-Control-*` header. A body is written
either whole, with its `Content-Length`, or piece by piece with no length, each piece flushed as it is written
and the connection's close being its end — which one request per connection (D-F12-17) makes a complete
framing. Every write has `write_deadline`. The writer can be asked whether the client is still there: a read
of the socket that returns its end, or an error, says it is not.

**D-F12-36 — The data plane's limits sit beside this server's own.** They are F11's (D-F11-27) and one value
of its crate. This server keeps two of them itself: `max_inference_connections`, counted inside
`max_connections` and refused the same way (`TOO_MANY_CONNECTIONS`), and the three of D-F12-34. `max_body_bytes`
of D-F12-16 stays nought for the control plane.

**D-F12-37 — Whose document a refusal is.** Checks 1 to 8 answer on both planes with this server's document
(D-F12-19), unchanged, the one `401` included. What the data plane refuses after them — checks 9 and 10, and
everything the router decides — is F11's document, which is this one with `type` and `param` added
(D-F11-21), and carries `Fire-Source: router`.

**D-F12-38 — Read-only by construction is narrowed, not dropped.** D-F12-20 holds for every resource: one
method, a `Reader`, no lock. The data plane's routes are not resources: they are handed to the router, which
writes one file of its own (`keys.json`, through its key functions) and opens connections only to the loopback
address. *Amended with the code, to the stronger form:* the crate's sources name **neither** `StateLock` nor
the supervisor, no process and no file-writing call, exactly as in M2 — the thread of D-F12-39 lives in the
command, not here. The test of A-F12-20 holds the same list of forbidden names as before; the one assertion of
it that changed is the manifest's list of crates, which gained `fire-router`.

**D-F12-39 — One thread owns the supervisor, for as long as the server lives.** `fire serve` takes the lock
with the purpose `serve` (`AR-F12-3`) and one thread opens F10's supervisor on it, starts every instance
`active.json` names as resident, looks at every instance on a timer so that one that ended is seen and started
again within its limit, and stops everything when the server ends — on an interrupt, a termination signal and
a closing console too. It is one thread and not a pool because on Linux a child is ended with the thread that
started it (D-F10-40). Request threads never touch the supervisor: they ask that thread, through a channel,
what an instance's state is and where it is reached, and wait for the answer at most a bounded time (2 s).
The thread looks at the instance at that moment, so an engine that ended a second ago is not ready in the
answer. *Amended with the code, twice.* The thread lives in `fire-cli`'s `serve` (`commands/serve/engines.rs`)
and the server is handed the router with the `Backends` of that module inside it: the server crate links
nothing that starts a process. And an answer that does not come in time — the thread is in the middle of
starting an instance again, which can take as long as that instance's readiness — is **what the thread last
said of the instance**, which it writes down after every look; `NOT_RUNNING` only for an instance it never
spoke of, and for every instance once the thread has ended. The first text answered `NOT_RUNNING` for all,
which would have taken a healthy engine out of service for as long as another one took to restart.

**D-F12-40 — A request never starts an engine in M3.** F11 names loading on a request as M6's, and
its answers for a model that is not ready are given at once (D-F11-20). So the interface of D-F12-39 has no
"start": a request finds an instance serving, or is told which of the reasons it is not, and how to change
that is the person's — `fire serve` starts what is configured when it starts, and `POST` routes for services
come with the first writing routes.

**D-F12-41 — The hand-written HTTP layer stays (Q-F12-1 is answered).** The condition under which D-F12-2 was
to be looked at again has come: a request body. Each reason given for it still holds with three more routes —
every limit is this server's own, there is one request per connection, there is no runtime — and what is added
is small and bounded: a body read once, of a length known from the header, and an answer written piece by
piece. A framework would be taken on the day the server has TLS or more than one request per connection.

**D-F12-42 — The lock is taken when there is something to own.** `fire serve` takes the lock with the purpose
`serve` when `active.json` names at least one slot, before anything is started, and the owning thread keeps it
until the process ends. When nothing is configured — a normal state — it takes no lock and starts no thread,
as in M2: `fire plan`, `fire kb sync` and a key made by another command still work beside it, and a key made
or revoked then takes effect at the next request. *Reason:* a lock held by a server that owns nothing would
only refuse the command that sets something up. *Consequence, stated:* beside a server that does own an
engine, every command that takes the lock is refused with `state_locked` until the server ends — a key cannot
be made then, and a run cannot publish. The writing routes (`AR-F12-7`) are what lifts that.

**D-F12-43 — What is configured is started when the server starts.** The socket is bound first, so that a port
another program holds is refused before any engine exists. Then, for every slot of `active.json` in order:
an instance that is registered and whose slot is `resident` is started through the supervisor — readiness,
proof and the loopback check, as every start; a slot whose instance is not registered is `NOT_REGISTERED`; a
slot that is loaded on demand is `ON_DEMAND` and is not started, because no request can ask for it (D-F12-40).
A start that fails does not stop the server: the slot carries the start's own code (`EXITED_BEFORE_READY`,
`MEMORY_NOT_AVAILABLE`, …) and the endpoint answers for it as `NOT_RUNNING`. A first start that failed is not
tried again by itself; an instance that became ready and ends later is started again within its limit
(D-F10-19). The first line is printed when every such start has ended one way or the other, and says for each
slot `serves <model>` or `does not serve <model> (<REASON>)`, or that no model is set up; with `--json` the
document carries `endpoint` and `engines` — each slot with `slot`, `model`, `service_id`, `serving` and, when
it is not, `reason`. The engine's port is in neither. Until that line the socket is bound and not yet served:
a client that connects waits.

**D-F12-44 — (replaced by D-F12-50) `fire serve` had no handler for an interrupt, and its engines ended with
its process.** What follows was true of the mounting as first built and is true today of a `fire serve` that
is ended without being asked — its process ended by the system or by a failure. The command
had none in M2 and gains none here: its end is its process's end, however that comes. The engines are contained
by that process (D-F10-21): on Windows they are in a job that the system closes with the process, on Linux each
is ended when the thread that started it ends — which is why that thread lives as long as the server. On
macOS neither exists: an engine outlives a server that was ended, and is ended by the next command that opens
the supervisor, through `pid.json` and the three-way check of D-F10-21. An engine is therefore **ended, not
asked to stop**, when the server is interrupted: its definition's stop signal and grace are used only by an
orderly stop, which nothing triggers yet. A handler that turns an interrupt, a termination signal and a closing
console into that orderly stop needs one `unsafe` module per system and a test that can send each of them; it
is asked for as its own change rather than added here beside the mounting.

**D-F12-45 — A start reads the release in use, and no other.** The body of a probe and an engine's adapter come
from the knowledge base as it is in use when the server starts. A service registered under release N whose
probe has a body is not started once the knowledge base in use is another release (`RELEASE_UNREADABLE`): the
older release may still be on disk, but only the one in use has been loaded through the check of its manifest.
An adapter is read from the release in use whatever release the service was registered under; where it differs
from the instance's own `api`, the model is not served (D-F11-13). The troubleshooting articles a failed start
points to (D-F10-17) are not matched here yet: an exit report of `fire serve` names none.

**D-F12-46 — The command binds, and the server is handed the listener (`AR-F12-4`; Q-F12-9 closes).** The
exclusive listener is F10's (`loopback_listener`), and the server crate cannot depend on the crate that starts
processes. So `fire serve` binds and calls `Server::bind_on(listener, …)`, which refuses a listener that is not
on the loopback address (`NOT_LOOPBACK`). `Server::bind` stays for a caller with no engines; the discipline
test still finds one bind in the server's sources, to the loopback address.

**D-F12-47 — The server is told of the engines; it does not ask (`AR-F12-2`).** Whoever starts the server and
owns the engines hands it an `Engines`: every instance as the owner last saw it, and every model that is set
up with whether it is served. Both are read from what the owning thread wrote down after its last look —
never by asking that thread — so a status never waits for an engine that is starting, and is at most one look
(500 ms) old. `GET /fire/v1/services` is `{ "services": [ServiceStatus…] }`, sorted by id, for the admin token
or a session: the state, the process, the **port** (D-F11-22: the person who runs the machine may see it),
the restarts, the last exit. No type of the document can hold the engine's secret. It is `{ "services": [] }`
on a server that owns none. `GET /fire/v1/services/{service_id}` (`service.json`) is not built: the route
table has one path parameter, a run's.

**D-F12-48 — `GET /fire/v1/active` is the stored document, and the status says what is served (`AR-F12-8`,
`AR-F12-9`).** `active` is `active.json` as it was written (D-F12-21), `not_found` while nothing is set up —
the answer every stored document has before it exists — and refused as corrupt when it does not read as what
it is. `Status` gains `endpoint`: absent on a server that serves no endpoint; otherwise `base_url` (this
server's address and `/v1`, never an engine's) and `models`, one per slot of the configuration, with `slot`,
`model`, `service_id`, `resident`, `serving` and, when it is not serving, `reason` — the endpoint's own word
for a request that names it now (`STARTING`, `RESTARTING`, `NOT_RUNNING`, `DEGRADED`), or what kept it from
being started (`NOT_REGISTERED`, `ON_DEMAND`, the code of the start that failed). `state` is `new` while no
model is set up, `ready` when every model that is set up is served, and `degraded` when one is not.
`read_only` stays `true`: there is no writing route in M3 (D-F15-16). `api_features` gains `active`,
`health`, `ready` and `services`.

**D-F12-49 — `/health` and `/ready` need no token and say nothing else (`AR-F12-5`; Q-F12-2 is answered).**
`GET /health` is `200` when a server is there. `GET /ready` is `200` when every model that is set up **and
kept loaded** is served — with none set up there is nothing to wait for, and it is `200` — and `503` when one
is not. Each answers with a status, the fixed headers and no body, and no media type. They pass checks 1 to 6
like every request, and a launch token shown to them is spent like anywhere; they take `GET` only and no
query; a path that only resembles them is the one `401`. They are the only two paths served without a token.
In the OpenAPI document they are listed apart from the operations (`x-fire-tokenless`): a typed client is not
generated for a status with no body, and every operation of `paths` still needs a token.

**D-F12-50 — `fire serve` ends in order when it is asked to (D-F10-21, D-F10-59).** From before its first
engine is started, an interrupt, a termination signal and a closing console set a flag instead of ending the
process. The command serves on a thread and reads the flag on its own; when it is set: no new connection is
accepted and every stream is ended; then the thread that owns the engines asks each to stop, gives it the
grace its definition states and ends it for certain; then the process exits by itself, with code 0. A start
that is in progress when the flag is set ends with `CANCELLED`. A `fire serve` whose process is ended without
being asked is D-F12-44's case: containment, and on macOS the next command's reconciliation.

**D-F12-51 — A run's measurements are read like its other documents (`AR-F12-10`, `AR-F13-2`).**
`GET /fire/v1/runs/{run_id}/tuning` is the run's `tuning.json`, its bytes untouched (layout removed),
`not_found` until the run has tuned. `GET /fire/v1/runs/{run_id}/bench` is `{ "records": [...] }`: every
record of `bench/results.jsonl` whose `run_id` is the run's, in the order written, each line's bytes as
stored; the run must exist, and a run that measured nothing has an empty list. A torn last line is left out;
a bad line elsewhere is corrupt. Each is a feature of its own (`run_tuning`, `run_bench`), so a page asks
for it by name.

**What these decisions do not yet cover**, by request and by where it is built: the keys routes (`AR-F12-7`), one service's record (`GET /fire/v1/services/{service_id}`, the rest of `AR-F12-2`) and a run's
tuning (`AR-F12-10`). The keys routes are writing routes and are not M3's (D-F15-16).

## 5. Per operating system

The server behaves the same on Windows, Linux and macOS, on x86-64 and ARM64: sockets, threads and time from
the standard library, nothing from the platform.

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| Listening address | `127.0.0.1` | `127.0.0.1` | `127.0.0.1` |
| Token file protection | the folder's access list (F01 §4); a per-file owner-only list is not built yet | mode `0600`, checked when the server starts | mode `0600`, checked when the server starts |
| A port in use | `listen_failed` / `ADDRESS_IN_USE` | the same | the same |
| Stopping `fire serve` | the process is ended; it holds no lock and has written nothing | a signal ends it; the same | a signal ends it; the same |

**Not on a platform, on purpose:** nothing. **Not on any platform in M2:** the IPv6 loopback address
(Q-F12-5), and system scope on Windows, which F01 does not support yet.

## 6. What the other specs get

### 6.1 The catalog (F05, F06)

`GET /fire/v1/catalog` returns F05's `Catalog`, built by `fire_store::catalog` from the release in use.
`GET /fire/v1/catalog/models?slot=&intent=&model=` returns F06's `Ranking` for this machine, asked for as a run
asks (D-F12-27).

**D-F12-52 — The judged catalog takes `workload`** (M4; F06 §13, F09 D-F09-81). An optional
query parameter, the slug of one of the release's `workloads`, passed into the rank request as a run passes it;
absent, the release's default. A name the release does not define is answered as an intent the policy lacks is:
`200`, nothing ranked, every candidate kept out with `WORKLOAD_NOT_IN_POLICY` — the estimator's answer, not a
`400`, because the server does not read the policy. The parameter is checked for its shape only (a slug,
`^[a-z0-9-]{1,48}$`), and a value of another shape, or a second `workload`, is `400 QUERY_INVALID` like any
malformed parameter. The
OpenAPI document is regenerated with it. *Acceptance:* **A-F12-29** `?workload=coding` ranks for the workload
and the document states it; a bad shape is `400`.

### 6.2 Runs, the review and run events (F09)

A run is its four files, and the server returns them as they are stored (D-F12-26):
`GET /fire/v1/runs`, `/runs/{run_id}`, `/runs/{run_id}/plan`, `/runs/{run_id}/review` and
`/runs/{run_id}/journal`. The review is the document `fire plan --json` printed. A run's events reach the
stream through F09's own projection of its journal (D-F12-28). This spec defines no run, no review and no run
event.

### 6.3 The setup view (F13)

Until the server serves the view itself (M5), a page served by a development server is another origin, and
this server refuses it (T5). The development server therefore **forwards** `/fire/v1` to this server, sending
this server's `Host` and no `Origin`; the page then talks to its own origin. The token still has to be
presented: the forwarder adds nothing. The page reads the stream with `fetch`, never `EventSource`
(D-F12-12).

### 6.4 The command line (F15)

`fire serve` is built here. The commands that become clients of the API (`fire status`, `fire open`,
`fire runs`) are F15's; they get the error classes of D-F12-19 and the code 40 that is theirs to name.

## 7. Acceptance criteria

Every criterion is a test. "Over a socket" means a real connection to a real listener on a port the operating
system chose; "the binary" means the built `fire` run as a process against a temporary state root.

- **A-F12-1** (T1) The listener's address is `127.0.0.1` for every way of building a server. Settings that name
  `0.0.0.0`, a LAN address or a host name stop `fire serve` with `listen_failed` / `NOT_LOOPBACK` and exit code
  46. The command line has no flag that takes an address.
- **A-F12-2** (T2) Every route in the table — the status, the OpenAPI document and the stream included —
  answers `401` without a token, over a socket.
- **A-F12-3** (T4) The responses to: no `Authorization`, an empty one, `Basic`, a malformed bearer, a wrong
  admin token, an unknown session token, a spent launch token, a launch token at a resource, and a session
  token at the launch-token route are identical byte for byte — and identical for a path that exists and one
  that does not.
- **A-F12-4** (T3) The comparison visits every live token and returns the same result whether the match is
  first, last or absent; a token that differs in its first character and one that differs in its last are both
  refused through the same code path.
- **A-F12-5** (T6) With the **right admin token**: `Host: attacker.example`, `Host: 127.0.0.1` (no port), the
  wrong port, `localhost.:<port>`, two `Host` headers and no `Host` are each `403` / `HOST_NOT_ALLOWED`;
  `127.0.0.1:<port>`, `localhost:<port>` and `LOCALHOST:<port>` pass.
- **A-F12-6** (T5) With the right admin token: `Origin: http://attacker.example`, `Origin: null`, the right
  host on another port, `https` instead of `http`, and `Sec-Fetch-Site: cross-site` or `same-site` are each
  `403` / `ORIGIN_NOT_ALLOWED`; the server's own origin and `Sec-Fetch-Site: same-origin` pass. An `OPTIONS`
  preflight is refused.
- **A-F12-7** (T5, T17) No response on any path tested here carries a header whose name starts with
  `access-control-`; every response carries the headers of D-F12-8.
- **A-F12-8** (T7) With the right admin token in the header **and** a token in the query, the request is
  `400` / `CREDENTIAL_IN_URL`; with a token in the query only, the same; the message does not repeat the token.
- **A-F12-9** (T8) After every request of this list has been sent to a server that logs requests, neither its
  output nor any response body holds the admin token, a launch token or a session token — except the two
  responses that exist to hand one over.
- **A-F12-10** (T9) A launch token opens one session; presented a second time it is `401`; presented first at a
  resource it is `401` and then also `401` at the session route; after `launch_ttl` it is `401`; only the admin
  token mints one; a ninth outstanding token drops the first.
- **A-F12-11** (T10) A session token reads every resource and the stream; it is `401` at both token routes;
  after `session_ttl` it is `401`; a new server process does not know it.
- **A-F12-12** (T11) `POST`, `PUT`, `PATCH` and `DELETE` on every resource are `405` / `METHOD_NOT_ALLOWED`
  with the right token, and the state root's files are byte-identical before and after the whole test suite
  of this crate runs against it.
- **A-F12-13** (T12) A header block one byte over `max_header_bytes`, and one with `max_headers + 1` lines, are
  `431` / `HEADERS_TOO_LARGE`; a block exactly at the limit is served.
- **A-F12-14** (T13) A request with `Content-Length: 1`, one with ten mebibytes declared and sent, and one with
  `Transfer-Encoding: chunked` are each `413` / `BODY_TOO_LARGE`, and the client receives the refusal.
- **A-F12-15** (T14, T15) A connection that sends half a request line and stops is answered `408` /
  `REQUEST_TIMEOUT` after `header_deadline` and closed. With `max_connections` connections held open, the next
  is `503` / `TOO_MANY_CONNECTIONS` at once; when one is released, the next is served.
- **A-F12-16** (T16) The first frame of a stream is `hello`, framed as in D-F12-18 and with no `id`; an event
  published afterwards arrives with the next `id`; a comment arrives within `heartbeat`; the stream ends with `: lifetime reached` after `stream_lifetime`; with
  `max_streams` streams open the next is `503` / `TOO_MANY_STREAMS`, and an ordinary resource is still served.
- **A-F12-17** (D-F12-22) Against one state root with a synced knowledge base, the binary's
  `fire kb status --json` equals `GET /fire/v1/kb`; `fire brain list --json` equals `GET /fire/v1/brain`;
  `fire probe --json` and `GET /fire/v1/machine` have the same `profile_hash` and `machine_id`; `status` agrees
  with `fire version --json` and `fire state --json` field by field. On a root with no knowledge base,
  `fire kb status --json` and `GET /fire/v1/kb` give the same `error` document.
- **A-F12-18** (D-F12-23) The checked-in OpenAPI document equals the generated one; every route of the table
  is in it and nothing else is; every response of A-F12-17 validates against the schema the document gives
  for its route.
- **A-F12-19** (T18) A reader that panics is answered `500` / `failed`, and the next request is served.
- **A-F12-20** (D-F12-1, D-F12-20) The crate's manifest names no HTTP client, no TLS crate and no
  asynchronous runtime; `fire-kb` is listed without its default features; no source file of the crate names
  `StateLock`, a file-writing call or `std::process::Command`.
- **A-F12-21** (D-F12-25) The binary: `fire serve --port 0 --json` prints one line that parses, with the port
  it listens on; a request with the token from the state root is served; on a root that is not initialised it
  exits 3; while it runs, `fire state hold` on the same root takes the lock.
- **A-F12-22** `cargo clippy -p fire-server` is clean for `x86_64-unknown-linux-gnu` and
  `aarch64-apple-darwin` as well as the host; `cargo test --workspace` passes.
- **A-F12-24** (D-F12-26) For a run the real run machine made, `run.json`, `plan.json` and `review.json` are
  each served as the file's text with its layout removed, compared **as text**; the list of runs and the
  journal are those texts inside their envelopes. With numbers written into each file that a parser would
  print differently (`1e2`, `0.10`, a decimal longer than a double holds), every one of them leaves as it was
  written. A file that does not read as its type is `state_unsupported`.
- **A-F12-25** (the exit demo, through the binary) `fire plan --json` is run for each of the five intents on a
  recorded machine, `fire serve` is started on the same state root, and `GET /fire/v1/runs/{run_id}/review` is
  **byte-identical** to what the command printed — nothing is allowed for. The judged catalog for the same
  intent lists the candidates the review lists, kept out or passed, in the same order and with the same
  record; an intent that ranks nothing is `200` there and exit code 10 with `plan_incomplete` here; and the
  best-ranked file of a named model is the file `fire plan --model` chooses.
- **A-F12-26** (D-F12-27) The judged catalog equals `Site::ranking` for the saved profile, for every intent;
  with `model` it equals the two lookups of `Board`; a model the release does not hold is `404`; a query that
  is not a slot, an intent and perhaps a model is `QUERY_INVALID` and repeats nothing that was sent.
- **A-F12-27** (D-F12-28) A run made while a stream is open — by the harness in the same process, and by
  `fire plan` in another — is told on the stream as exactly the events `of_journal` gives for its journal, in
  order, each framed as D-F12-18 says; a run from before the server started is not replayed; no frame holds
  anything a brain was sent or wrote.
- **A-F12-28** (D-F12-29 … D-F12-31) Through the binary: `GET /fire/v1/machine/class` equals `fire kb class
  --json` — byte for byte for the saved profile, and in everything but the one figure that moves with free
  memory for two probes a moment apart — and its class and release are the ones in the review of a plan made
  for that profile. `GET /fire/v1/brain` equals `fire brain list --json` byte for byte, `minimum_terms`
  included, and every term's fact is named in the sentence beside it. The review route's schema is `Review`;
  no reference in the OpenAPI document points anywhere but at a component.
- **A-F12-23** (a build for another channel) The binary built with `FIRE_CHANNEL=beta`: `status` reports
  `beta`; `kb`, `brain` and `catalog` before a sync are `kb_not_synced`, and `kb` and `brain` equal their
  commands; the hostile requests of §3 get the refusals they get on an `edge` build; and the tests that drive
  the binary pass on it. A test proves what it ran: the channel the server was exercised on is part of the
  record.

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F12-1** | When does the hand-written HTTP layer stop being the right choice? | When the server gets a request body or a second listener with TLS. Either reopens D-F12-2; until then the layer stays small enough to read in one sitting. |
| **Q-F12-2** | The design lists `/health` and `/ready` as needing no token. M2 serves nothing without one. | **Answered in M3 (D-F12-49):** they answer with a status line and no body, so that an unauthenticated caller learns that a server is there, or that what is set up is served, and nothing else. |
| **Q-F12-3** | How does a launch token reach a browser page without being in a URL? | Not decided here; it is F15's (`fire open`) and F16's (the desktop shell, which can hand it over without a URL). This spec fixes what the server refuses: a credential in a query string. A URL fragment never reaches the server, so the server cannot refuse it; a spec that puts the launch token there relies on the sixty seconds and the single use. |
| **Q-F12-4** | The design: "falls to the next free port and records it". | M2 fails on a taken port. Recording the port needs a writer and a file in F01's layout, and no client reads it yet; both arrive with F15's client. |
| **Q-F12-5** | Should the IPv6 loopback address be bound too? | No in M2: one socket and one address to check. `localhost` reaches `127.0.0.1` on every supported system. Revisited if a system resolves `localhost` to `::1` only. |
| **Q-F12-6** | Should the admin token be read again when the file changes (a controller replaces it, Q-F01-5)? | No in M2: it is read once at start, and a replaced token takes effect at the next start. F19 decides what a controller needs. |
| **Q-F12-7** | Should `GET /fire/v1/machine` probe on every request? | Yes: it is what the command does, a fast probe takes well under a second, and only an authenticated caller can ask. A cache arrives with the saved profile (`machine/profile.json`) when a run needs one. |
| **Q-F12-8** | A launch token presented at the wrong route is spent. Could that be used to deny service to the real page? | Only by someone who already has the launch token, who could as well have opened the session. Spending it is the safer of the two failures. |
| **Q-F12-9** | On Windows a second process can bind a port that is already bound if it asks for address reuse and the first socket did not ask for exclusive use. The standard library offers no way to ask. | A known gap, recorded rather than hidden: a program on the same machine could put its own listener on Fire's port and be sent a token. It is closed by setting the exclusive-use option on the listener, which needs a socket option the standard library does not expose and this crate forbids unsafe code; it arrives with F10's port allocation, which needs the same option. Until then the exposure is to a local program that is already running. |
| **Q-F12-11** | On a build that trusts no key for its channel, what does a resource that needs a release say before a sync? | Answered (D-F03-43): the command does not advise a sync that cannot work, and says that this build trusts no key for the channel it was built for. `kb`, `catalog` and the judged catalog give that sentence, with the class `kb_not_synced`; the comparison with the command runs on a build for `beta` as well as `edge`. |
| **Q-F12-12** | `fire plan` measures the machine by default and does not keep the profile it planned for; the server never measures. Which machine is "this machine" for the judged catalog? | The saved profile (`machine/profile.json`) when there is one, otherwise a fast probe. The two agree exactly when the plan was made with `--profile` from that file. For a plan made from a fresh measurement the ranking tells the same story with figures that can differ in what was measured. It is closed for good the day a run keeps the profile it planned for, or `fire plan` saves it — F09's and F15's decision. |
| **Q-F12-13** | A view that joins late, or reconnects: how does it learn what it missed? | From the run's documents: `/runs/{run_id}/journal` holds every line, and an event's `seq` is its line's. The stream itself starts at the moment the server started and does not replay; `Last-Event-ID` is honoured when the server hosts runs (M3) and has their events in order. |
| **Q-F12-10** | A `HEAD` request is refused like any other method, and the refusal has a body, which a response to `HEAD` should not. | Left as it is: every connection is closed after one response, so the extra bytes cannot be taken for a second one. Revisited with keep-alive (Q-F12-1). |

## 9. M5 — the setup experience: the page, its session, and the first writing routes

M5 ends when "a person completes setup in the browser". Before this section the server changes nothing
(D-F12-20), the page is served by a development server in front of it (§6.3), and a run is carried by
`fire setup` in a terminal (F04 D-F04-41). This section is what the server gains so that the
page can be the whole setup: it serves the page itself, hands the page a session without a token in an
address, and takes the first requests that change something — each one handed to the command that owns the
run, so that this crate still links nothing that writes, downloads or starts a process. Everything of §1 to §8
that this section does not name stands. F13 §9 is the page that uses it.

### 9.1 What M5 adds, and what it still leaves out

| Added | Decision |
|---|---|
| The page, compiled into the binary and served at the server's own origin | D-F12-53 |
| The page's own session, handed over in the fragment of the address it is opened at | D-F12-54, D-F12-55 |
| Request bodies on the control plane, and their checks | D-F12-56 |
| Writing routes, each a typed request to the command's `Host` | D-F12-57 … D-F12-59 |
| The lock, taken at the first write | D-F12-60 |
| Idempotency where a request creates something | D-F12-61 |
| Long operations, accepted and followed on the stream, one at a time | D-F12-62 |
| The routes, in one table | D-F12-63 |
| What the stream gains | D-F12-64 |
| What `Status` gains: what the page may do now, and whether the machine changed | D-F12-65, D-F12-66 |
| The endpoint's ready-made commands | D-F12-67 |
| The engines while the server carries a run | D-F12-68 |
| Elevation and restarts when the server carries the run | D-F12-69 |
| One error class more | D-F12-70 |
| The OpenAPI document describes bodies and the page's own paths | D-F12-71 |
| The threats this adds, and their controls | D-F12-72 |

**Not in M5, on purpose:**

| Not built | Why | Comes with |
|---|---|---|
| A provider's API key typed into the page | it would be the first secret to cross the page and this API; `fire brain set byok` keeps the key's name in the settings and the key in the keychain today, and the page names that command (Q-F12-15) | not decided; M7 at the earliest |
| Per-origin CORS on the data plane (F11's Q-F11-4 placed it in M5) | the setup page is now same-origin and needs none; an allow-list of origins is a setting with a page to change it on, which is the dashboard's (F14) | M7 (`AR-F11-1`) |
| The stats-sharing switch and its preview (`/sharing`) | nothing is shared before F18 exists; a switch that sends nothing would be a promise the build does not keep | M7 (F18) |
| `/engines` and `/models` with their verbs, `POST /benchmarks`, `PATCH /settings`, `/profile` | the dashboard's pages (F14); setup changes the machine through a run, and a run's intent is a field of the run | M7 |
| Replaying the stream (`Last-Event-ID`) | a page that connects again reads the run's record and journal again, which hold everything (Q-F12-13 stays) | — |
| Loading a model when a request names it | D-F12-40 stands | M6 |
| LAN exposure, TLS | as before | M8 |

### 9.2 The page

**D-F12-53 — The page is part of the binary, served at the server's own origin, and needs no token.**
`fire-server` serves the built setup view (F13) from bytes compiled into it: `GET /` is the page's
`index.html`, and `GET /assets/<name>` is each file of the build's manifest, by its exact name. Nothing else
is served without a token, and nothing is read from disk at run time: a file a local program could replace is
not a file this server serves. Every file of the build but `index.html` is under `assets/` — the page's icon
too, which M2 put at `/favicon.svg` (F13 D-F13-31 moves it) — and the build script refuses a manifest that
lists any other path, so the tokenless paths are exactly `/` and `/assets/<name>`.

- *Why no token.* A browser's navigation to an address cannot carry a header, and a credential in an address
  is refused (D-F12-12). The page's files hold nothing about the machine: they are the same bytes in every copy
  of this build. What the page reads afterwards is behind the session of D-F12-54, as every resource is.
- *Which checks still run.* Checks 1 to 6, as `/health` and `/ready` pass them (D-F12-49). A re-pointed host
  name is refused (`HOST_NOT_ALLOWED`), and so is a request whose `Sec-Fetch-Site` is `cross-site` or
  `same-site` — another site linking to, framing or loading the page — so the page opens only from an address
  typed or handed to the browser (`none`) or from itself (`same-origin`). `GET` only, no query, no body. A path
  under `/assets/` that is not in the manifest, and `/index.html`, get the one `401`, as a path that only
  resembles `/health` does: no unauthenticated caller learns which paths exist.
- *Headers.* The fixed ones of D-F12-8 except the content-security policy, which for the page and its files is
  `default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self'; connect-src 'self'; base-uri 'none';
  form-action 'none'; frame-ancestors 'none'`, with `Cross-Origin-Opener-Policy: same-origin`. The media type
  is the manifest's. No inline script and no inline style is allowed, so markup set from a string could not
  run even if F13's test missed it (F13 D-F13-15).
- *How the bytes get in.* `pnpm --filter ever-fire-web build` writes `apps/web/dist/`; the view's script
  `embed` copies it to `crates/fire-server/web/` with a `manifest.json` that lists each file's path, media
  type, size and SHA-256, and the copy is checked in like the OpenAPI document (D-F12-23). A build script of
  `fire-server` that reads only that folder turns the manifest into a table of `include_bytes!`. The view's
  gate fails when the checked-in copy is not what a fresh build gives (A-F12-31); a Rust build needs no Node,
  and the six cross-builds embed the same bytes. A copy that is absent is a build with no page: `/` is the one
  `401` and `api_features` does not name `web`.
- `Status.api_features` gains `web`.

*Rejected:* reading the files from a folder beside the binary at run time (a second thing to sign, and a file
another program can swap); building the view from a Rust build script (Node in every Rust build, the
cross-builds included).

**D-F12-54 — The page's session comes in the fragment of the address it is opened at.** The address is
`http://127.0.0.1:<port>/#launch=<launch token>`. A fragment is never sent to a server, a proxy or a log, and a
launch token lives sixty seconds and opens one session (D-F12-14). The page reads the fragment before it does
anything else, removes it from the address bar and from the history entry, presents it at
`POST /fire/v1/sessions` in the `Authorization` header, and keeps the session token in memory only
(F13 D-F13-32). A page opened without a fragment, or reloaded, has no session and says how to open it again.
This answers Q-F12-3 for the page, and with it F13's Q-F13-1: the page presents its own token, and the
forwarder of §6.3 is development tooling from here on.

Who makes the address:

| Who | When | How it reaches the browser |
|---|---|---|
| `fire serve --open` | once, when the server is listening and the first line of D-F12-43 is printed | the system's opener (below); when none can be started, the address is printed on a line of its own with the sentence that it works once and for one minute |
| `fire open` (F15, `AR-F15-6`) | whenever the person asks, for the server of this state root: the port the lock's holder names (D-F15-25's `listening`), and — because a server nobody has written to holds no lock (D-F12-60), which is the first run before the person pressed anything — otherwise the port of the settings (3473 by default). Only a server of this root accepts this root's admin token, so a `401` there is "not this root's server" | the same |
| the desktop shell (F16) | M7 | its own window; no address is shown |

The opener is the system's own, started as a program with an argument array and never through a shell:
`rundll32.exe url.dll,FileProtocolHandler <address>` on Windows, `xdg-open <address>` on Linux,
`open <address>` on macOS, behind a trait with a recording fake for every test. The address is on that
program's command line while it runs, where another program of the same person can read it — and that program
could read `admin.token` as well (§3), so it learns nothing it could not have had; the sixty seconds and the
single use bound the rest.

**D-F12-55 — `fire serve --open` is the first run.** On a state root that does not exist, `fire serve --open`
creates it exactly as `fire state init` does — the person asked for the setup page, and the root is what the
page needs — then serves and opens the page. Without `--open`, D-F12-5 stands and a missing root exits 3.
`--open` stands in for what the installer and the per-user service do in M7 (F17): the exit demo's "without
touching the command line" begins at the page, with this one command run by the operator beforehand
(Q-F12-16).

### 9.3 Writing

**D-F12-56 — A body on the control plane, and its checks.** `max_body_bytes` of D-F12-16 stays nought for
every reader; a writing route takes a body of at most `max_command_bytes` (16 KiB, a field of `Limits`). Check
3 on the control plane becomes *no `Transfer-Encoding`, and no `Content-Length` above `max_command_bytes`* —
judged from the headers, before the token, so a client without a token cannot make the server hold more than
that. After check 8, on the control plane (the data plane keeps D-F12-34's checks 9 to 11):

| Order | Check | Past it |
|---|---|---|
| 9 | a reader: no body is declared | `413 bad_request` / `BODY_TOO_LARGE`, as in M2 |
| 9w | a writing route: a `Content-Length` is stated (`0` where the route takes no body) | `400 bad_request` / `LENGTH_REQUIRED` |
| 10w | the body arrives inside `body_deadline` | `408 overloaded` / `REQUEST_TIMEOUT` |
| 11w | `Content-Type` is `application/json`, with at most `; charset=utf-8` — or absent where the route takes no body | `415 bad_request` / `MEDIA_TYPE_NOT_ALLOWED` |
| 12w | a request that carries `Sec-Fetch-Site` (a browser's) says `same-origin`: `none` is a typed address, which never sends a body | `403 forbidden` / `ORIGIN_NOT_ALLOWED` |
| 13w | the body reads as the route's own closed type: no unknown field, no missing one, every value a word of its vocabulary or a match of its pattern | `400 bad_request` / `BODY_INVALID` |

The message of 13w is the route's fixed sentence and names nothing that was sent (T8). *Amends A-F12-14:* a
request that declares a body of one byte and carries no token is now the one `401`, because check 3 lets a
small body through to the token; a body above 16 KiB is `413` before the token, and any body on a reader,
with the token, is `413` after check 8.

*Why 11w and 12w.* A page of another site cannot send a JSON body without a preflight, which always fails here
because no `Access-Control-*` header is ever sent (D-F12-8); D-F12-7 already refuses a foreign `Origin`. 12w
closes the one shape of browser request that carries neither a foreign `Origin` nor a foreign fetch site. None
is known to exist; the check costs a comparison.

**D-F12-57 — The server still writes nothing: a writing route is a typed request to the `Host`.** D-F12-20 and
D-F12-38 hold: the crate's sources name no `StateLock`, no process and no file-writing call, and it links no
network client. A writing route is a function from its parsed body to a call of `fire_server::Host`, an object
the command hands the server when it builds it, as it hands it `Engines` (D-F12-47):

```text
trait Host: Send + Sync {
    fn command(&self, command: Command) -> Result<Accepted, Refusal>;  // answers within 2 s
    fn operation(&self) -> Option<Operation>;                           // D-F12-62
    fn setup(&self) -> SetupState;                                       // D-F12-65
}
```

`Command` is a closed enum, one member per writing route of D-F12-63, holding typed values only (`RunId`,
`Intent`, a workload's slug, a `SafetyClass`, `ConsentFlag`s, a SHA-256, a key's name). The `Host` is
`fire-cli`'s (`commands/serve/host.rs`): one worker thread, which holds the lock while it works (D-F12-60) and
carries one long operation at a time (D-F12-62) with the crates the commands use. A request thread waits at
most two seconds for the `Host` to accept or refuse a command and never waits for the work. A server built
without a `Host` — every test of §7, and a caller that wants M4's server — has no writing route: each is a path
that is not there (`404`), and `read_only` stays `true`.

*Reason.* This crate is the boundary every page and every local program reaches; the code that downloads,
elevates and starts engines is the run's. Two crates joined by a closed list of typed commands keep A-F12-20 a
test of this one, and a request can only ever ask for a command that has a member.

**D-F12-58 — A writing route can cause what the command line can cause, and no more.** Each `Command` is the
call the matching command makes — `fire kb sync`, `fire probe --save`, `fire brain set`, `fire auth login`,
`fire plan` and `fire setup`, `fire undo`, `fire keys` — with the same checks and the same refusals, because the
`Host` calls those commands' own functions (D-F12-30's rule, extended to writers). A page can do nothing a person
at the terminal could not. In particular an approval names the digest of the action list the page was shown
(`plan.actions_sha256`), never a list: the `Host` carries out the list it resolves itself, and a list with
another digest is `ACTIONS_CHANGED` (D-F09-60).

**D-F12-59 — The development flags of `fire setup` are the server's too, under the same rule.** `fire serve
--artifact-source <dir>`, `--os-standin <dir>` and `--download-rate <n>` are accepted only when the synced
release is trusted for development (D-F15-14, D-F15-26, D-F15-30), and refused as usage before the server binds
otherwise. `fire serve --kb-source <dir> [--kb-keys <dir>]` are `fire kb sync`'s own flags, handed to every sync
the page asks for (`POST /fire/v1/kb/sync`), so that sync takes the release from that folder and, with
`--kb-keys`, trusts it for development, as the command does. On a root with no release yet — the first run,
where the page's first request is the sync — the three flags above are accepted only beside `--kb-keys`, so
the release the page syncs is the development one they need; a sync can then never bring in a release they do
not fit. They let a whole setup — an elevated step through the stand-in's helper, a restart by changing the
stand-in's boot, a download caught in the act — be carried out through the page on a machine where nothing may
be elevated, installed or restarted, and be recorded for F13's tests. A release trusted against the keys
compiled into Fire never meets them.

**D-F12-60 — The lock is taken at the first write and kept.** The `Host` takes the single-writer lock with the
purpose `serve` when it accepts its first command that writes, and keeps it until the server ends; a server
that owns engines holds it from the start, as D-F12-42 says. When another process holds it — a `fire setup` in
a terminal, a resume hook after a restart — the command is refused `409 state_locked` (4) with `holder_pid`, and
the page says that another Fire command is changing this machine and shows that run's events, which the stream
already carries (D-F12-28). *Amends D-F12-42:* a server nobody writes to still takes no lock, so `fire plan` and
`fire setup` beside it work as in M4; once the page has written, they are refused with 4 until the server ends
— or, once F15 makes them clients of a server that serves the writing routes (`AR-F15-7`), they ask it.

**D-F12-61 — Idempotency where a request creates something.** `POST /fire/v1/runs` and `POST /fire/v1/keys`
need an `Idempotency-Key` header of 16 to 64 characters of `A-Z a-z 0-9 _ -`: absent is `400 bad_request` /
`IDEMPOTENCY_KEY_REQUIRED`, another shape `IDEMPOTENCY_KEY_INVALID`. For a run, the key and the SHA-256 of the
body's canonical JSON are written into `run.json` (`RunRecord.idempotency_key` exists; `request_sha256` beside it
is `AR-F01-22`), so a second request with a key some run of the root holds — after a dropped connection, or after
the server restarted — answers `200` with that run's record as it is now when the digest is the same, and
`409 conflict` / `IDEMPOTENCY_KEY_REUSED` when it is not. For a key, the `Host` keeps the idempotency key beside
the data-plane key it made in memory for the life of the server: a retry gets `409 conflict` /
`IDEMPOTENCY_KEY_REUSED`, never a second key and never the first one's text again — a key's text is shown once.
Every other writing route takes no key, because each is defined so that sending it twice reaches the same state:
an approval of a run already approved with the same digest, grant, consents and restart choice is `200` and the
run, and with any of them different `409 conflict` / `ALREADY_APPROVED`; a cancel of a run that has ended, a sync
when the release in use is the newest, a selection of the brain already selected, are each `200` with the
document as it is.

**D-F12-62 — A long operation is accepted, not awaited, and there is one at a time.** A command that takes longer
than a request should — a sync, a measurement, a plan, carrying a run, an undo, a restart — is answered
`202 Accepted` with the document the page follows it by: the run's record for a command on a run, and otherwise
an `Operation`:

| Field | Meaning |
|---|---|
| `op_id` | `op_<ULID>`, made by the `Host` |
| `kind` | `kb_sync`, `profile_save`, `sign_in`, `undo` |
| `state` | `running`, `succeeded`, `failed` |
| `run_id` | for `undo`, the run |
| `started`, `finished` | moments |
| `progress` | while it runs, for `sign_in`: `{ user_code, verification_uri, expires_in_s }` — what the person types and where (F08's device grant) |
| `error` | when it failed: the error document of D-F12-19 — the one the command prints |
| `result` | when it ended well and has one: for `undo`, the report `fire undo --json` prints (D-F15-20, moved into `fire-types` by `AR-F01-23`) |

Operations live in the `Host`'s memory: their effects are files, and a server that restarts has none in hand.
`Status.operation` is the one in hand, or the last that ended. While a long operation or a run is being carried,
a second is refused `409 conflict` / `OPERATION_IN_PROGRESS`, with the `op_id` or `run_id` that holds it in the
error document's new optional field `holder`, beside `holder_pid`. A quick command — a cancel, an answer, a
choice of brain, a key — is answered when it is done: `200`, or `201` for a key.

**D-F12-63 — The routes of M5.** Each needs a token (D-F12-9) and passes the checks of D-F12-56; `feature` is
its name in `api_features`.

| Route | Body | Answer | Calls (owning spec) | `feature` |
|---|---|---|---|---|
| `POST /fire/v1/kb/sync` | none | `202` `Operation` | `fire kb sync` (F03) | `kb_sync` |
| `POST /fire/v1/machine/profile` | none | `202` `Operation`; `machine/profile.json` written as `fire probe --save` writes it, at full depth with the quick measurements | F02 | `profile_save` |
| `GET /fire/v1/machine/calibration` | — | `machine/calibration.json` as stored (D-F12-26); `not_found` until one exists | F06 D-F06-37 | `calibration` |
| `GET /fire/v1/workloads` | — | `Workloads`: the release's `default` and `workloads[]` in its order — `id`, `task`, `min_context?`, `sequences?`, `requires_tools?`, and `title?`, `summary?` where the release states them (`KR-63`); `kb_not_synced` without a release | F06 D-F06-44 | `workloads` |
| `POST /fire/v1/brain/selection` | `{ "kind", "id"? }` | `200` `BrainSelection` as `fire brain set` stores it. A brain this machine is below the minimum of, or one that needs a key or a sign-in it does not have, is `409 conflict` / `BRAIN_NOT_READY` | F07 | `brain_select` |
| `POST /fire/v1/auth/device` | none | `202` `Operation` of kind `sign_in`: the device grant of F08; the tokens go to the keychain through `fire-auth` and never into an answer | F08 | `sign_in` |
| `POST /fire/v1/auth/sign-out` | none | `200` | F08 | `sign_in` |
| `POST /fire/v1/runs` | `RunRequest`: `kind` (`setup`), `intent`, `workload?`, `model?`, `max_class?` (`S2` … `S4`); `Idempotency-Key` | `202` the run's record. The run plans to `REVIEW` as `fire plan` does, for the saved profile — measured and saved first when there is none (D-F12-66) | F09 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/picks` | `{ "slot", "model" }` | `202` the run's record; the pick validated as D-F09-18 says and the review written again | F09 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/answers` | `{ "question", "option" }` | `200` the run's record once the answer is written (`plan::answer`); the `Host` then carries the run on to its review or its next question (`plan::carry_on`), a run being carried that the stream follows. `question` is the card's name as its journal line holds it (the prepared question's id, `free` or `pick`); a card the run does not wait on, another card, or an option the card does not offer is `409 conflict` / `RUN_NOT_IN_STATE` with the refusal's sentence (F09 D-F09-113) | F09 (`AR-F09-24`) | `runs_write` |
| `POST /fire/v1/runs/{run_id}/approval` | `{ "actions_sha256", "consent": [], "reboot": "later" \| "now" }` | `202` the run's record; `Plan.approval` written with the grant the plan was made at and these consents, then the run carried from `EXECUTE` | F09 D-F09-51, D-F09-76 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/cancel` | none | `200` the run's record; the run's cancel set (D-F09-65); it ends `CANCELLED` | F09 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/resume` | none | `202` the run's record; the run carried on (D-F09-60, D-F09-78) | F09 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/restart` | none | `202` the run's record; the helper asked to restart the machine (`op: restart`, D-F04-84) — for a run in `WAITING_REBOOT` whose approval granted S4, and no other | F04 | `runs_write` |
| `POST /fire/v1/runs/{run_id}/undo` | `{ "models": false }` | `202` `Operation` of kind `undo` | `fire undo` (F09 D-F09-53, F15 D-F15-15) | `undo` |
| `GET /fire/v1/undo` | — | `{ "runs": [{ "run_id", "open", "kept", "kept_bytes", "may_undo" }] }`: the runs that still have effects, newest first, with how many records each holds open and kept and the size of the model files kept; `may_undo` is true for exactly the runs the order of F04's D-F04-25 lets be undone now — the page asks for no other | F09 D-F09-53 | `undo` |
| `GET /fire/v1/keys` | — | `{ "keys": [...] }`, as `fire keys list --json` prints it | F11 | `keys` |
| `POST /fire/v1/keys` | `{ "name" }`; `Idempotency-Key` | `201` F11's `NewKey` — besides the two token routes, the one answer of the control plane that holds a secret, shown once | F11 (`AR-F12-7`) | `keys` |
| `POST /fire/v1/keys/{key_id}/revoke` | none | `200` the key as `list` shows it | F11 | `keys` |

The route table gains a second path parameter, `{key_id}`, checked against F11's own pattern for a key's id as
`{run_id}` is checked against F01's (D-F12-21). A command on a run that is not in a state that takes it — an
approval outside `REVIEW`, a resume of a run that is neither interrupted nor waiting, a restart of a run that
does not wait or was not granted S4 — is `409 conflict` / `RUN_NOT_IN_STATE`; the page reads the run again.

*`RunRequest` has the command line's fields and no more* (D-F12-58): `fire plan` and `fire setup` take
`--intent`, `--workload`, `--model` and `--max-class` (F15 D-F15-28, D-F15-31) and no choice of slots. `slots`
joins `RunRequest` with the command line's `--slots` (M6, F09 §16, `AR-F15-M6-3`), not before; a body
that names it in M5 is `BODY_INVALID`. *Since M6 (F09 D-F09-121):* `slots` is a list of the vocabulary's words, in
order, each once; an empty list or one that names a slot twice is `BODY_INVALID`.

*The key routes answer `AR-F12-7`, with two differences, stated.* F11 asked for `GET`, `POST` and
`DELETE /fire/v1/keys/{key_id}`, for the admin token only. Here revoking is `POST …/{key_id}/revoke`, because
every writing route of the control plane is a `POST` that names its verb and passes one set of checks
(D-F12-56); and the three routes take a session as well as the admin token, because the page that makes a key
holds a session (D-F12-54) — and a session is opened only by a launch token the admin token minted (D-F12-14),
so it is the person at this machine, as the admin token is.

What is **not** a route: "which run is the setup in hand", "may this run be approved", "what may the person
press". The `Host` answers those in `Status.setup` (D-F12-65), so the page draws exactly the buttons the server
would accept and decides none of them.

**D-F12-64 — What the stream gains.** Two events of this server's own, beside `hello`:

- `operation` — the `Operation` of D-F12-62, each time its `state` or `progress` changes;
- `setup` — `Status.setup` of D-F12-65, each time it changes, so that a page never polls for what it may do.

And the events of a run grow with F09's types (`AR-F09-25`): `elevation_requested { n, prompt }` — the action
is about to start the helper, and `prompt` is how the person is asked, `system` (a dialog of the operating
system) or `terminal` (the terminal the carrying process has); F04's D-F04-78 named the event. `progress { n,
done, total }` for a download, in bytes, at most four a second per action (D-F09-57 named it). `waiting_reboot {
n, hook, until }`, the reading of the line that writes the wait, with whether the resume hook was set and whether
the run waits for a restart (`boot`) or a new sign-in (`sign_in`) — *amended by F09 D-F09-111*, which adds `n`
and `until`: the line is the waiting action's `result` line, read in the place of `step_finished`, so the page
needs the action's number to draw it, and a group's member waits for a sign-in that "restart" would misname.
`approved { max_class, consent }`, the reading of the line that writes the approval. In the code (F09 D-F09-111 …
D-F09-114, F04 D-F04-148): `elevation_requested` reads a note the executor writes just before the launcher starts
the program that asks, and none is written when nobody is asked; `progress` carries the `seq` of its action's
`step` line. `progress` reads no journal line, so it
reaches the stream only from a run this server carries, which publishes it as it happens; a run another process
carries shows its actions start and end, as in M4. The stream still adds nothing to a `RunEvent` and carries no
words of a question and nothing a brain was sent or wrote (D-F12-28).

**D-F12-65 — `Status` says what the page may do now.** `Status` gains `setup`, which the `Host` writes and the
page reads instead of deciding:

| Field | Meaning |
|---|---|
| `run_id` | the setup run the page is about: the one being carried; else the interrupted or waiting one `fire setup` would carry on (D-F09-60); else the newest setup run in `REVIEW`; else the run that published `active.json`. Absent when the root holds none |
| `waiting` | what that run waits for: `approval`, `question`, `reboot`, `brain`; absent when it waits for nothing |
| `offers` | the commands the `Host` would accept for it now, in this fixed order: `plan`, `pick`, `answer`, `approve`, `cancel`, `resume`, `restart`, `undo`. `plan` is not a command on that run but a new one (`POST /fire/v1/runs`): it is offered whenever the `Host` would accept one — a release synced, no operation and no run being carried, the lock not held by another process — so it is present beside a run in `REVIEW`, `FAILED` or `DONE` alike, and the page does not read it as "the person is at the start" (F13 D-F13-34) |
| `rerun` | D-F12-66 |
| `writer` | `self` when this server holds the lock, `other` with `holder_pid` when another process does; absent when nobody does |

`state` follows the run this server carries: `setting_up` from `EXECUTE` to `PUBLISH` (the run's order is
`EXECUTE`, `BENCH`, `TUNE`, `VERIFY`, `PUBLISH`), except `tuning` while it is in `TUNE` — both are members
`FireState` already has — then what D-F12-48 says. `read_only` is `false` when a `Host` is mounted. `api_features` gains the names of
D-F12-63 that this server serves. `operation` is D-F12-62's. Without a `Host`, `setup` is absent.

**D-F12-66 — The machine a run started from the page plans for, and when to plan again.** A run started through
`POST /fire/v1/runs` plans for the profile saved in the state root; when none is saved, the `Host` measures and
saves one first, in the same operation, exactly as `POST /fire/v1/machine/profile` does. So the judged catalog
the page showed (D-F12-27) and the review the run writes rest on one reading of the machine and agree to the last
digit — Q-F12-12 is closed for every run started here (a `fire plan` in a terminal still measures). `setup.rerun` is present when the hardware has changed since the run that published
`active.json` was planned: the `profile_hash` its journal's `PROBE` line records differs from a fast probe's now.
It holds `reason: PROFILE_CHANGED`, `planned_for` and `now` — two hashes of hardware identity, which say nothing
but that it changed (D-F02-11). The page offers to plan again (F13 D-F13-45). While `rerun` is present, a run
started from the page measures and saves the profile first, as when none is saved: the saved one is the old
machine's.

**D-F12-67 — The endpoint's ready-made commands.** `Status.endpoint` gains `examples[]`: for each model it
serves, one command per shell of the build's operating system — `posix` (`curl`) on Linux and macOS, and on
Windows `powershell` (`curl.exe`, because `curl` alone names another command there) — sending one chat request
to `base_url` with the model's name and the literal placeholder `<key>` where the key goes. They are written by
`fire_server::documents::status` from the build's target and F11's route, so the page builds no command and
holds no knowledge of shells; it puts a key it has just made in place of `<key>`, and nothing else.

**D-F12-68 — The engines while the server carries a run.** Before a run the `Host` carries starts its first
engine, the thread that owns the engines (D-F12-39) stops every instance it supervises: the run's plan replaces
the configuration, and two copies of one model in memory are what no memory plan allows for. The endpoint
answers `NOT_RUNNING` for those models meanwhile, and `Status.state` is `setting_up`. When the run ends —
`DONE`, `FAILED`, `CANCELLED` — or an undo ends, the thread reads `active.json` again and starts what it names
now, as at start (D-F12-43): the new configuration after a publish, the old one otherwise. An interrupt of
`fire serve` cancels the run in hand as `fire setup`'s does (D-F15-24), then ends as D-F12-50 says. A run
carried by another process (D-F12-60) is not one this server sees coming, and nothing is stopped for it: that
is M4's behaviour, unchanged.

**D-F12-69 — Elevation and restarts when the server carries the run.** The `Host`'s worker starts the helper as
`fire setup` does (D-F04-73): on Windows the system's prompt appears on the desktop of the session the server
runs in; on Linux `pkexec` asks through the session's authentication agent when one answers, and otherwise
`sudo` asks on the terminal `fire serve` was started from; on macOS `sudo` asks on that terminal (a dialog is
M7's). `elevation_requested` says which (`prompt`), and the page tells the person where to look; the page never
asks for, carries or sees a password. A server with neither an agent nor a terminal gets
`ELEVATION_UNAVAILABLE` (17) before the action, as a command does. A restart is never the server's own choice:
with `reboot: later` (the default) the run writes the wait and the resume hook and stops (`WAITING_REBOOT`);
`reboot: now`, or `POST …/restart` afterwards, asks the helper after the run has written the wait
(D-F15-28). After the restart the hook carries the run on as `fire setup --resume` does, with no server; the
next `fire serve --open` shows how it went.

**D-F12-70 — Errors: one class more, and the reasons the bodies need.** F15 reserved 40–49 for the server
(D-F15-4); this spec takes **47**:

| `code` | `exit_code` | HTTP | `reason` |
|---|---|---|---|
| `conflict` | 47 | 409 | `OPERATION_IN_PROGRESS`, `IDEMPOTENCY_KEY_REUSED`, `ALREADY_APPROVED`, `RUN_NOT_IN_STATE`, `BRAIN_NOT_READY` |

`bad_request` (43) gains `LENGTH_REQUIRED` (400), `MEDIA_TYPE_NOT_ALLOWED` (415), `BODY_INVALID`,
`IDEMPOTENCY_KEY_REQUIRED`, `IDEMPOTENCY_KEY_INVALID` and `WORKLOAD_NOT_DEFINED` — a run that names a workload
the release does not define, which the command line refuses as usage (D-F15-31) and the API cannot exit with.
A refusal a command already has keeps the command's code and number, at HTTP 409 where it is about the state of
things: `state_locked` (4), `approval_needed` (16, with `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` or
`ACTIONS_CHANGED`), `kb_not_synced` (20). A run's own outcomes — 12, 13, 14, 17, 23, 24, 50 — reach the page
as the run's state and its events, never as the answer to the request that started it, which was accepted.
`exit.rs`, `docs/cli.md`, `docs/local-api.md` and F15's table of codes (D-F15-4, beside 46) gain 47 in the pull
request that first returns it.

**D-F12-71 — The OpenAPI document describes bodies, and the page's own paths.** Each writing operation states
its `requestBody` (the closed type, `additionalProperties: false`), its `Idempotency-Key` header parameter where
it takes one, and each of its answers (`200`, `201`, `202`, and the error document for each refusal). `/` and
`/assets/{name}` are listed under `x-fire-tokenless` with `/health` and `/ready` (D-F12-49). The document stays
generated from the types that serve (D-F12-23); F13's generator learns a request body and a header parameter
(F13 D-F13-51).

**D-F12-72 — The threats M5 adds, and their controls.**

| # | The attack | The control | Decision | Refusal |
|---|---|---|---|---|
| T19 | Another web page makes the browser send a write (cross-site request forgery) | the token is in a header, which another page cannot set; `Origin` and `Sec-Fetch-Site` (D-F12-7, check 12w); a JSON body, which another page cannot send without a preflight that always fails | D-F12-56 | 403 `forbidden`, 415 `bad_request` |
| T20 | The launch token leaks through the address: history, a referrer, a screenshot | it is in the fragment, which no request carries; the page removes it before anything else; `Referrer-Policy: no-referrer`; sixty seconds, one use | D-F12-54 | 401 |
| T21 | A local program replaces the page's code | the page is compiled into the binary; nothing is read from disk | D-F12-53 | — |
| T22 | A request makes Fire carry out something the person was not shown | an approval names only a digest, of a list the `Host` resolves itself; any other list is `ACTIONS_CHANGED`; an elevated action still asks the system | D-F12-58 | 409 `approval_needed` |
| T23 | A script in the page — an injected string — acts with the session | no markup from strings (F13 D-F13-15); a content-security policy with no inline script and no other origin | D-F12-53 | — |
| T24 | Two writers at once: two tabs, a tab and a terminal | one long operation at a time; the lock; idempotency keys | D-F12-60 … D-F12-62 | 409 |
| T25 | A secret crosses the page | only a new data-plane key, once, in the answer that makes it; no route takes a provider's key or a password | D-F12-63, D-F12-69 | — |

*What this does not defend against, said plainly.* A program running as the person can make a launch address
as `fire open` does, because it can read `admin.token` (§3). The page is only as trustworthy as the browser it
runs in: an extension the person installed that can read every page can read this one, and the session the
page holds can change the machine. That is the price of a setup in the browser, and the docs page says so.

### 9.4 Per operating system

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| Opening the page | `rundll32.exe url.dll,FileProtocolHandler <address>` | `xdg-open <address>` | `open <address>` |
| Where the administrator prompt appears | the desktop of the server's session | the session's authentication agent; else the server's terminal | the server's terminal (a dialog in M7) |
| A restart | the helper (`op: restart`) when granted S4 and asked; else the person | the same | the same |
| Carrying on after the restart | the resume hook of D-F04-100, as `fire setup --resume` | the same | the same |

**Unproven here, for want of a test machine:** the opener on Linux and macOS; `pkexec` and `sudo` started from
a server; a real prompt on Windows (a shared build machine may show none, D-F04-2); a real restart and its hook.
The cross-builds compile all of it; the stand-in carries the rest through the built binary on a Windows machine.

### 9.5 Acceptance criteria

- **A-F12-30** (D-F12-53) Over a socket: `GET /` and every file of the manifest are served without a token, with
  the manifest's media type and the page's content-security policy; a path under `/assets/` that is not in the
  manifest, `/index.html`, `/favicon.svg`, `/` with a query and `POST /` are each the one `401` or their check's
  refusal; `Sec-Fetch-Site: cross-site` on `/` is `403`; a foreign `Host` is `403`; no answer carries
  `Access-Control-*`; the build script refuses a manifest that lists a path outside `assets/` but `index.html`.
- **A-F12-31** (D-F12-53) The checked-in `crates/fire-server/web/` equals a fresh `pnpm --filter ever-fire-web
  build` byte for byte (the view's gate); a build of `fire-server` without it serves no page and does not name
  `web`.
- **A-F12-32** (D-F12-54, D-F12-55) Through the binary, with the recording opener: `fire serve --open` on a
  missing root creates it, serves, and hands the opener one address whose fragment is a launch token that opens
  exactly one session; without `--open` a missing root still exits 3; with no opener the address is printed
  once, and no other line of the output holds a token.
- **A-F12-33** (D-F12-56) Each of checks 9 to 13w refuses as its row says, with the right token, and the `Host`
  receives nothing; a body of 16 KiB and one byte is `413` before the token; a write with `Sec-Fetch-Site:
  none` or `cross-site` is `403`; no `BODY_INVALID` message holds a byte of the body. A-F12-14 holds as amended.
- **A-F12-34** (D-F12-57, D-F12-58, D-F12-63) A recording `Host`: every route of D-F12-63 hands it exactly one
  `Command` with the body's typed values; a server built without a `Host` answers every writing route `404` and
  says `read_only: true`; A-F12-20 still passes unchanged.
- **A-F12-35** (D-F12-60 … D-F12-62) Through the binary on a release trusted for development: a run created
  twice with one key is one run (`202`, then `200`), and after the server restarts still one; with another
  body, `409 IDEMPOTENCY_KEY_REUSED`; a key made twice with one idempotency key is one key; a second long
  operation while one runs is `409 OPERATION_IN_PROGRESS` naming the first; while `fire state hold` holds the
  lock, a write is `409 state_locked` with its pid; after the first write, `fire plan` beside the server exits 4.
  `fire serve --os-standin` exits 2 before binding on a root whose release is trusted against the compiled-in
  keys, and on a root with no release unless `--kb-keys` is given (D-F12-59).
- **A-F12-36** (the whole setup through the server) Through the binary, on a release trusted for development
  with `--kb-source`, `--kb-keys`, `--artifact-source` and `--os-standin` on a new root, by requests alone: sync
  (development trust); save the profile; plan at S2 (a
  `with_grant` names an S3 variant); plan again at S4; approve with the digest and the consents; the stand-in's
  prompt approved, with `elevation_requested` and its `prompt` on the stream; `WAITING_REBOOT`; `resume` on the
  same boot still waits; the boot changed; `resume` carries the run to `DONE`; the model is served through
  `/v1`; a key is made and a chat request with it is answered; `undo` puts the state root and the stand-in's
  system back as they were. Every event of the run is on the stream in order, and `Status.setup.offers` at each
  point holds the command the next request was.
- **A-F12-37** (a run's refusals through the server) The same with the prompt declined: the action ends
  `ELEVATION_DECLINED`, the run `FAILED`, and `offers` holds `resume` and `undo`; an approval with a digest that
  is not the plan's is `409 approval_needed` / `ACTIONS_CHANGED`; one without a consent the plan needs,
  `CONSENT_MISSING`; a restart asked of a run granted S2, `409 RUN_NOT_IN_STATE`; a cancel during a download
  ends `CANCELLED`, and the configuration published before is served again (D-F12-68).
- **A-F12-38** (D-F12-65 … D-F12-67) `setup.rerun` is absent on the machine the published run was planned for
  and present when the profile's hash changes (a recorded profile swapped in through the stand-in), and a run
  started then plans for a profile measured anew; `endpoint.examples` holds one command per shell of the build's system, each with `<key>` and the model.
- **A-F12-39** (D-F12-71) The OpenAPI document describes every body and answer of D-F12-63; the checked-in
  document equals the generated one; F13's generator reads it (F13 A-F13-33).

### 9.6 What this section asks of other specs

- `AR-F01-22` `RunRecord.request_sha256`, optional, beside `idempotency_key` (D-F12-61).
- `AR-F01-23` The undo report of D-F15-20 as a type of `fire-types`, so the route and the command print one
  document (D-F12-62).
- `AR-F04-2` The helper's launcher says, before it starts the helper, how the person will be asked (`system` or
  `terminal`), for `elevation_requested` (D-F12-64, D-F12-69). *Answered by F04 D-F04-148.*
- `AR-F09-24` The attended run's answer: a pending question card answered through the run machine with the
  checks of D-F09-20, callable by the `Host`; a run in `PAUSED_BRAIN` carried on by `resume`. *Answered by F09
  D-F09-113:* a run the page starts is attended (`plan::begin`); `plan::answer` writes the answer, and
  `plan::carry_on` carries the run on, for an answered question and for `resume` of a run in `PAUSED_BRAIN`;
  `plan::waiting` says what a run waits on, for `Status.setup.waiting`.
- `AR-F09-25` The events of D-F12-64 — `elevation_requested` with `prompt`, `progress`, `waiting_reboot`,
  `approved` — as members of `RunEventKind`, each the reading of one journal line (`progress` excepted, which
  reads none). *Answered by F09 D-F09-111, D-F09-112;* `waiting_reboot` gains `n` and `until` (D-F12-64, as
  amended). An approval the `Host` writes goes through `RunFiles::approve`, which writes the line.
- `AR-F09-26` The review states the grant the plan was made at (`Review.grant`) and the consent flags its list
  needs, each with the actions that need it (`Review.consents`), so the page counts nothing (F13 D-F13-40).
  *Answered by F09 D-F09-114:* `consents` also names the alternates whose actions need a flag.
- `AR-F11-1` Per-origin CORS on the data plane moves from M5 to M7, with the dashboard's settings (Q-F11-4).
- `AR-F15-6` `fire open`: mint a launch token for the server of this root and open its address (D-F12-54): the
  port the lock's holder names, else the settings' port, since a server nobody has written to holds no lock;
  exit 40 when no server answers, or when the one that answers refuses this root's admin token.
- `AR-F15-7` `fire setup`, `fire undo` and `fire keys` ask a server that names `runs_write`, `undo` or `keys`
  instead of being refused with 4 (D-F12-60). *Answered by F15 D-F15-45.*
- `KR-63` (the knowledge base) Each of `policy/intents.yaml`'s `workloads` states a `title` and a `summary` in
  plain words for a person, so the page names a workload in the release's words (F13 D-F13-38). *Fire reads
  them first:* `fire_types::kb::policy::WorkloadPolicy` gains `title?` and `summary?`, which
  `GET /fire/v1/workloads` copies; the knowledge base's K05 D-K05-9 writes them.

### 9.7 Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F12-14** | Should the page's session survive a reload? | No. It is in memory only, and a reload asks for `fire open` again: keeping it in the browser's storage leaves a credential that outlives the tab (F13 D-F13-12). The desktop shell (M7) hands over a new one without a command. |
| **Q-F12-15** | Should a provider's API key be typed into the page? | Not in M5. It would be the first secret to cross the page and this API; `fire brain set byok` keeps it in the keychain, and the page names that command. |
| **Q-F12-16** | The exit demo says "without touching the command line"; until M7's installer and per-user service, someone has to start `fire serve --open`. | The operator runs it before the person sits down; the demo begins at the page. |
| **Q-F12-17** | Should the server honour `Accept-Language` for its own sentences (refusals, the vocabulary's sentences)? | Not in M5: they are English, and the page marks them `lang="en"` (F13 D-F13-50). Revisited with the first language besides English. |

### 9.8 M4 addendum: the device a plan is for (F09 D-F09-110, F15 D-F15-41)

**D-F12-80 — The plan request, and the judged catalog, may name a device.** The command line takes `--device
<id>` (F15 D-F15-41), so by D-F12-58 `RunRequest` gains `device?`: Fire's stable id of one device of the saved
profile — a card's `gpu:…` or `cpu` — the plan is pinned to instead of the knowledge base's best one. It is
checked as the command checks it, through the same function (`fire_agent::Site::on_device`), before a run is
written: an id the profile does not have, or a card no `best_device` rule claims, is `400 bad_request` with the
reason `DEVICE_REFUSED` and a sentence that names the profile's devices (the command line's usage error, which the
API cannot exit with — as `WORKLOAD_NOT_DEFINED`, D-F12-70). The device is kept in the run's constraints, so
`resume` plans on it. The judged catalog (`GET /fire/v1/catalog/models`, D-F12-27, D-F12-52) takes the same
`device` as a query parameter, so the page ranks for the card it would plan on: its shape is checked
(`^[a-z0-9:.#-]{1,128}$`, with `:` and `#` accepted as `%3A` and `%23` and nothing else decoded), a second one or
another shape is `QUERY_INVALID`, and an id the profile lacks is `DEVICE_REFUSED`. *Built with the route:* both
are M5's (`POST /fire/v1/runs`; the judged catalog's parameter with the page's control, F13 D-F13-60), and the
OpenAPI document is regenerated with them; M4 builds the function they call and the
command line. *Acceptance (M5):* **A-F12-40** a `RunRequest` with a device of the saved profile writes it into
the run's constraints and its review is planned on it; with an id the profile lacks, `400 DEVICE_REFUSED` and no
run; `?device=gpu%3Apci%3A0000%3Ac1%3A00.0` ranks for that card.

### 9.9 Request bodies and the writing routes

**D-F12-73 — A server without a `Host` is M4's, and how the checks after the route are made.**

- *Without a `Host`, M4's server byte for byte.* The routes of D-F12-63 — the writing routes and the four readers
  beside them (`calibration`, `workloads`, `undo`, `keys`) — are mounted only by `Server::with_host`; `NoHost`
  mounts nothing. Check 3 is judged by `max_command_bytes` only with a `Host`: without one any declared body is
  refused before the token, as A-F12-14 has it, and the refusals' sentences, `Status` (no `setup`, no
  `operation`, `endpoint` with no `examples`), `api_features` and the served description (`openapi::read_only()`:
  no writing route, and no class, reason, limit or event only a writer gives) are M4's — but for the schemas of
  `Status` and `EndpointStatus`, which name the optional fields only a server with a `Host` sends (one type
  serves both servers, and a field absent is never sent). A server with no writing
  route reads no body; A-F12-14's amendment is about the server that has one. The checked-in document is the one
  `fire serve` serves with its `Host` (`openapi::document()`); `tests/openapi.rs` compares a server without one
  with `read_only()`, and `tests/writing.rs` one with a `Host` with the checked-in file.
- *The idempotency key is judged after 12w and before 13w*, from its header, before the body is read as a
  document: absent is `IDEMPOTENCY_KEY_REQUIRED`, two headers or another shape `IDEMPOTENCY_KEY_INVALID`. A key
  sent to a route that takes none is not read.
- *A body a route does not take* is `413 BODY_TOO_LARGE` after the route: at 9w for a writing route whose
  `Content-Length` is not `0`, and at check 9 for a reader, a token route, `/health` and `/ready`.
- *What a command answers.* A command on a run answers `202` when the `Host` started work and `200` when the run
  was as asked already (an approval repeated, a cancel of a run that ended, a key some run holds); the body is the
  run's `run.json` as the server reads it, as `GET /fire/v1/runs/{run_id}` serves it. An operation answers `202`
  while it runs and `200` when it had ended (a sync with nothing to do). A `Host` that answers a route with another
  route's document is `500 failed`.
- *A method a path does not answer* is `405`, its `Allow` naming every method of the path (`GET, POST` for
  `/fire/v1/runs` and `/fire/v1/keys`). With a `Host`, `METHOD_NOT_ALLOWED` and `BODY_TOO_LARGE` carry sentences
  that do not say the server reads nothing.
- *Classes.* `ErrorClass` gains `approval_needed` (16, HTTP 409) — a refusal a command already has keeps its
  code — and `conflict` (47, HTTP 409); the error document gains `holder`. A command that meets
  it through the `Host` (§9.11) exits with 47, and `exit.rs`, `docs/cli.md` and F15's table have its row (D-F12-70).
- *Bodies* are closed types of `fire_server::writers` (`BrainChoice`, `RunRequest`, `PickRequest`,
  `ApprovalRequest`, `UndoRequest`, `KeyRequest`), and each slug is a type held to its pattern (`ModelName`,
  `BrainId`, `WorkloadSlug`, `DeviceRef`, `KeyName`), so the description states the pattern and a value outside it
  is `BODY_INVALID`. `consent` and `models` must be sent; `reboot` is `later` when absent. `RunRequest.device` is
  read here (D-F12-80); whether the profile has that device is the `Host`'s check (`DEVICE_REFUSED`). The
  consents reach the `Host` sorted, each once.
- *The judged catalog's `device`* (D-F12-80) is built here, for a server with or without a `Host` (it is a
  reader's): `?device=` is held to `^[a-z0-9:.#-]{1,128}$` after `%3A` and `%23` are read as `:` and `#` — any other
  `%` is `QUERY_INVALID` — and the profile is ranked on it through `Site::on_device`, the function `fire plan
  --device` calls; a device the profile lacks, or no rule claims, is `400 DEVICE_REFUSED`, whose sentence names the
  profile's devices and never the id that was sent. The description of a server without a `Host` therefore lists
  this parameter and `DEVICE_REFUSED` too.
- *The stream's run events* (D-F12-64): the description names every member of `RunEventKind`, the four that
  `AR-F09-25` adds among them, and a test holds the list to that type's schema.
- *The request's digest* (D-F12-61) is the SHA-256 of the canonical JSON — keys sorted, no space — of the body as
  its type reads it, so two spellings of one request have one digest. The server computes it and hands it with the
  key; the `Host` compares it with `RunRecord.request_sha256` (F01 D-F01-41).
- *An operation's id* is `fire_types::OperationId` (F01 D-F01-41). The `Host` publishes `operation` and `setup`
  through `Events::operation` and `Events::setup`, which put a `setup`'s offers in their fixed order, as
  `Status.setup` is.
- *`endpoint.examples`* (D-F12-67) are written only with a `Host`. On Windows the command pipes the body into
  `curl.exe … --data-binary '@-'`: Windows PowerShell 5.1 removes the double quotes inside an argument it hands a
  native program and PowerShell 7 keeps them, so no quoting of an argument works on both, and a piped string
  reaches the program unchanged on both.

**D-F12-74 — `GET /fire/v1/undo` is answered by the `Host`.** `may_undo` is F04's order of undoes
(`fire_recipe::exec::undo_order`) and `kept_bytes` is the store's sizes; this crate reaches the recipe engine only
through `fire-agent` and names it nowhere. So `Host` has a fourth method, `undoable()`, which the route calls as a
reader reads — it takes no lock and changes nothing — and the route, like every route of D-F12-63, exists only with
a `Host`. *Rejected:* `fire-recipe` in this crate's manifest for one list (the manifest is the boundary's, and
`tests/discipline.rs` holds it).

### 9.10 The page in the binary, `fire open`, `fire serve --open`, and the proof that a server is this root's

**D-F12-77 — The page in the binary** (the view's half is `scripts/embed.ts`, which fixes the manifest's shape:
`{"files": [{"path", "media_type", "bytes", "sha256"}]}`, sorted by path).

- *The build script* (`crates/fire-server/build.rs`) reads `web/manifest.json` and nothing else, holds it to the
  rules of `src/page/manifest.rs` — which it includes, so the build and the crate read a manifest with one function —
  and writes a table of `include_bytes!` into `OUT_DIR`. Refused, the build stops: a path that is not `index.html`
  or one plain file name directly under `assets/` (letters, digits, `.`, `_`, `-`; no leading `.`), a path listed
  twice, no `index.html`, a media type outside the four `embed.ts` gives (`text/html`, `text/javascript`,
  `text/css` with `; charset=utf-8`, and `image/svg+xml`), a digest that is not 64 lower-case hexadecimal
  characters, or a file whose size is not the manifest's `bytes`. That each file's SHA-256 is the manifest's is a
  test of the crate (`page::tests`), and that the copy is a fresh build's is the view's gate (`embed --check`).
  No `web/manifest.json`: a build with no page.
- *Served with a `Host` only*, as every route M5 adds (D-F12-73): a server without one serves no page, answers `/`
  with the one `401`, and does not name `web`.
- *The answer* is `200` with the manifest's media type, the fixed headers of D-F12-8 but the content-security
  policy, which is the page's (D-F12-53), and `Cross-Origin-Opener-Policy: same-origin`. `GET` only (`405` naming
  `GET`), no query (`QUERY_NOT_ALLOWED`), no body (`BODY_TOO_LARGE`). The request log names `/` and
  `/assets/{name}`, never the name that was asked for. `/` and `/assets/{name}` are listed under
  `x-fire-tokenless` in the description of a server with a `Host`.

**D-F12-75 — Before it is sent the admin token, a server proves that it holds it, without showing it**
(`AR-F15-F16-1`). `fire open` presents the admin token at `POST /fire/v1/launch-tokens` on a
port read from the lock or the settings (D-F12-54). A program listening there while Fire does not — a squatter —
would be sent that token. So `fire open` first asks `GET /health` with a header `Fire-Challenge: <64 lower-case
hexadecimal characters>`, 32 bytes it drew from the system's random source, and the server answers `200` with
`Fire-Proof: <64 lower-case hexadecimal characters>`:

```text
proof = HMAC-SHA256( key = SHA-256(admin token),
                     "ever-fire identity v1\n127.0.0.1:<the port the server is bound to>\n<challenge>" )
```

`fire open` computes the same from the token it read and compares in constant time; only an equal proof is
followed by the token. Otherwise it exits 40 (`server_unreachable`, F15 D-F15-44) with `NOT_THIS_ROOTS_SERVER`, and
the token was never sent; no answer at all is 40 with `SERVER_NOT_ANSWERING`.

- *Why it holds.* Making the proof needs the key, which is the token's digest; HMAC-SHA256 is a pseudo-random
  function of its key, so proofs for chosen challenges say nothing of it, and a challenge is fresh each time, so
  an old proof is no answer. A squatter that relays the challenge to Fire's real server on another port gets a
  proof over *that* port, which `fire open` — which asked this one — refuses: a server proves only the port it is
  bound to. The key is the digest the server already compares tokens by (D-F12-10), so the server holds nothing
  new, and the key is no credential (presenting it is a wrong token).
- *What it does not change.* `/health` needs no token, says nothing else, and without the header answers exactly as
  before, byte for byte. A header that is not one challenge of that shape — absent, twice, another length or
  case — gets no proof. The proof is a header, so the answer still has no body.
- *Rejected:* checking that the lock's holder is the process listening on the port (a table of sockets per system,
  unsafe code or a parser of another program's output on each; and the first run, where a server nobody has written
  to holds no lock, has no holder to compare with); asking for a launch token and treating a `401` as "not this
  root's" (the token has been sent by then).
- *`fire status`* still presents the token to the lock holder's port without a proof (D-F15-25): there the port is
  held by a live process of this root under the exclusive bind of D-F12-46. Asking it for the proof first is a line
  in that command (`AR-F15-7`, F15 D-F15-46).

**D-F12-76 — `fire serve --open` and `fire open`** (F15 D-F15-43).

- *`fire serve --open`* on a root that does not exist creates it as `fire state init` does (D-F12-55), serves, and —
  once the first line of D-F12-43 is printed — mints one launch token through the server's own `Tokens`
  (`Server::launch_token`, which the process that read the admin token may call; no request is made) and hands
  `http://127.0.0.1:<port>/#launch=<token>` to the opener. Without `--open` a missing root still exits 3. With
  `--json`, when no opener can be started, a second document follows the first line: `{"opened": false,
  "address", "expires_in_s"}`.
- *The opener* is `fire-cli`'s `opener::Opener`: `SystemOpener` is the sign-in's own
  `fire_auth::loopback::open_browser` — `rundll32 url.dll,FileProtocolHandler`, `xdg-open` or `open` with the
  address as one argument, never through a shell, the one place of the workspace that starts a browser (F10's
  discipline test lists the files that may name a process) — and reports only whether it could be started. When it cannot, the address is printed on a line of its own
  with the sentence that it works once and for one minute; no other line holds a token, and with `--json` the
  document holds `address` then and only then.
- *Tests* never start a program: a debug build reads `FIRE_TEST_OPENER` — a file the address is appended to, or
  `fail` for an opener that cannot be started — and a release build does not read it (`cfg(debug_assertions)`).
  This is how A-F12-32 is proven through the binary; the system openers are proven by the cross-builds
  compiling them and by their argument arrays' unit tests, and their runtime on Linux and macOS waits for test
  machines.
- **A-F12-41** (D-F12-75) Over a socket: `/health` with a challenge answers the proof for its own port; with
  none, two, or one of another shape, the answer is M4's, with no proof. Through the binary: `fire open` against
  a fake server that answers `/health` without the proof, with a proof for another port (a relay) or with a wrong
  proof, exits 40 `NOT_THIS_ROOTS_SERVER`, and the fake records no `Authorization` header and no request to
  `/fire/v1/launch-tokens`; against a closed port, 40 `SERVER_NOT_ANSWERING`; against `fire serve` of the root, the
  recording opener receives one address whose token opens exactly one session.

### 9.11 The `Host` of `fire serve`

**D-F12-78 — The `Host`.** `fire serve` mounts `commands/serve/host.rs`'s `ServeHost`; `read_only` is
`false` and the first line says the setup page writes through the server.

- *The lock* (D-F12-60). Every command function that writes under a lock of its own takes it through
  `crate::writer::acquire`, which hands it the lock this process's server holds when it holds that root's, and
  otherwise takes one as before — so the page's commands are the commands' own functions, unchanged (D-F12-58). The
  `Host` takes the lock at the first command that writes, with the purpose `serve` and the port it listens on (so
  `fire status` and `fire open` find it); a server that owns engines takes it at start, as D-F12-42 says, and both
  share it. Refused, the command's own `409 state_locked` with `holder_pid`.
- *Each command over its command's function.* `kb/sync`: `fire kb sync` with the server's `--kb-source` and
  `--kb-keys`. `machine/profile`: `fire probe --save` at full depth. `brain/selection`: `fire brain set`.
  `auth/device`: `fire auth login`'s device grant — which this build answers as the command does, failed, until the
  sign-in has a transport. `auth/sign-out`: `fire auth logout`. `runs/{run}/undo`: `fire undo <run>` with
  `--os-standin`. The keys: the functions `fire keys` calls. `runs`: the planner's `plan::begin` (F09 D-F09-113),
  attended, with the request's key and digest written into `run.json` with what it is asked for. `answers`:
  `plan::answer`, then `plan::carry_on` (`AR-F09-24`). `approval`: after the checks below the `Host` writes
  `Plan.approval` — the person, now, the grant the review states (`Review.grant`, `AR-F09-26`), the consents — and
  carries the run as `fire setup --resume <run> --yes` does, with the consents, the restart choice and the server's
  `--artifact-source`, `--os-standin` and `--download-rate`. `resume`: `plan::carry_on` for a run in `PLAN` or
  `PAUSED_BRAIN`, `fire setup --resume` for the interrupted or waiting run `fire setup` would carry on.
- *The approval's checks*, each before anything is written: the run is in `REVIEW` (else `RUN_NOT_IN_STATE`); the
  digest is the plan's `actions_sha256` (else `409 approval_needed` / `ACTIONS_CHANGED`); every consent the review
  lists is given (else `CONSENT_MISSING`) and none it does not list (`400 BODY_INVALID`); `reboot: now` only for a
  plan made at S4. A run approved before answers `200` when the digest, grant and consents are the same, and `409
  ALREADY_APPROVED` otherwise.
- *A run from the page* answers once its first journal line is written — the request waits up to two seconds for
  it. When no profile is saved, it is measured and saved first, inside the request: the answer is the run's record,
  and the device and the workload are checked against the profile before the run exists, as the command checks
  them. A device the profile lacks is `400 DEVICE_REFUSED`, a workload the release does not define
  `400 WORKLOAD_NOT_DEFINED`, a model its catalog lacks `400 BODY_INVALID`, each before a run is written.
- *One long operation at a time* (D-F12-62): an operation, the planning of a run and the carrying of a run each
  hold the `Host`; another is `409 OPERATION_IN_PROGRESS` with `holder` (the `op_id` or the `run_id`).
- *The engines around a run* (D-F12-68): `serve/slot.rs`'s `EngineSlot` is what the router and `Status` ask; before
  an approved run is carried, or an undo, it stops every instance, and after it reads `active.json` again, tells the
  router (`Router::set_active`) and starts what it names.
- *The development flags* (D-F12-59): `fire serve --kb-source`, `--kb-keys`, `--artifact-source`, `--os-standin`
  and `--download-rate`, the last three refused as usage before the server binds unless the synced release is
  trusted for development, or — with no release yet — beside `--kb-keys`.
- *What the page may do* (D-F12-65) is worked out from the runs, the lock and the release after every command and
  published as `setup`: the run is the one carried, else the interrupted one, else the newest in `REVIEW`, `PLAN` or
  `PAUSED_BRAIN`, else the newest; `waiting` is `approval` (in `REVIEW`, not approved), `question` (an attended run
  waiting on a card), `brain`, `reboot`; `offers` hold `plan`, `approve`, `answer`, `resume` and `undo` exactly when
  the `Host` would accept them. `picks`, `cancel`, `restart`, `setup.rerun` and `BRAIN_NOT_READY` are §9.13's.
- *Exit 47.* The server returns `conflict` (47) through a real `Host`; `exit.rs` names it, and F15's table and
  `docs/cli.md` gain its row (D-F12-70).

### 9.12 The first path through the server

**D-F12-79 — `fire serve --profile <file>`: the machine the page's runs plan for, for a release trusted for
development.** The path a test or a recording takes must be the same on every machine, as `fire setup --profile`
makes it for a command (F15 D-F15-32). With `--profile`, `POST /fire/v1/machine/profile` saves that recorded profile
— as `fire probe --save` would save a measured one, through the same function — instead of measuring this machine,
and every run the page has carried is carried for it (`fire setup --profile`). It is one of D-F12-59's development
flags: refused as usage before the server binds unless the synced release is trusted for development, or, before
any release is synced, beside `--kb-keys`. A release trusted against the keys compiled into Fire never meets it.

- **The first path through the server, as a test.** `crates/fire-cli/tests/path.rs`
  `the_first_path_is_set_up_through_the_server_by_requests_alone`: on the first path's fixture (the evaluation
  release built and signed here, the stand-in engine, the artifacts in a folder), `fire serve --profile
  --artifact-source` is asked, by requests alone, to save the profile (an operation, followed on the stream), make a
  run (planned to its review, `setup.offers` holding `approve`), refuse an approval without the consent its review
  lists (`409 CONSENT_MISSING`, nothing written), carry the approved run to `DONE` (the states after `REVIEW` each
  entered once, in order, every event of the run on the stream in the order of its journal), serve the model
  through `/v1` with a key made by a request (`endpoint.examples` written), undo the run as an operation (the
  model kept, its report in the operation's `result`), and end every engine it started: the run's own and the one
  it started again from `active.json` (D-F12-68). The state root is then as it was but for the kept model, the
  key and the saved profile. *Not covered by this test:* the elevated step and the restart through the stand-in,
  the refusals of A-F12-37 beyond the consent's, and `progress` and `elevation_requested` on the stream
  (`AR-F04-2`).

### 9.13 The rest of the `Host`

What D-F12-78 does not cover is here; D-F12-78 stands.

**D-F12-81 — `picks`, `cancel` and `restart`, carried.** Each is the matching command's own call (D-F12-58); none
answers `501`.

- *`picks`* — the run is a setup run in `REVIEW` that no approval names, and nothing is being carried (else
  `409 RUN_NOT_IN_STATE`, or `OPERATION_IN_PROGRESS`); the slot is one the run plans and the model one the release's
  catalogue holds (else `400 BODY_INVALID`, nothing written). The run is then opened again and the pick made through
  the run machine (`Run::pick`, D-F09-18) with what the run's record says it was asked for — the `fire plan --model`
  of a run that exists — on a thread of its own: `202` the run's record. A pick that passes replaces the plan, so
  the review's `actions_sha256` changes and the page reads the plan again; one that fails leaves the plan as it was
  and the review carries `refused_pick`. `offers` holds `pick` exactly when it holds `approve`.
- *`cancel`* — only a run this server carries from `EXECUTE` on can be cancelled, because only there is there
  something to stop (F13 D-F13-41 draws "Cancel" only while the run is carried): the `Host` sets that run's
  `Cancel` (D-F09-65) — the flag `fire setup` sets on an interrupt — and answers `202` with the record; the executor
  stops at its next look, the supervisor stops what the run started, the run ends `CANCELLED`, and the engines of
  `active.json` are started again (D-F12-68). A run that has ended is `200` as it is (D-F12-61). Any other run — one
  in `REVIEW`, which a new plan simply supersedes, one being planned, one another process carries — is
  `409 RUN_NOT_IN_STATE`. `offers` holds `cancel` while the server carries a run from `EXECUTE` on.
- *`restart`* — the run is in `WAITING_REBOOT`, its approval granted S4 (`Approval::granted`), and nothing is being
  carried (else `409 RUN_NOT_IN_STATE` with a sentence that says which, or `OPERATION_IN_PROGRESS`). It is carried
  as `fire setup --resume <run> --yes --reboot now` carries it: on the boot the run waits on, the executor ends at
  the wait again without writing a line, and the command asks the helper to restart (`op: restart`, D-F04-84,
  through `fire_recipe::exec::restart`). `202` the record. On the stand-in the restart is a new boot id
  (`<boot>-restarted`); on a machine, the machine restarts and the hook carries the run on with no server
  (D-F12-69). A boot that had already changed carries the run on instead, which is what the person wanted.
  `offers` holds `restart` for a run in `WAITING_REBOOT` whose approval granted S4.

**D-F12-82 — `setup.rerun`** (D-F12-66). `planned_for` is the `profile_hash` of the last `PROBE` note of
the run `active.json` names — or of the note a run carried on writes when the machine changed under it — read from
its journal's notes (the planner's own fold does not read a journal that holds lines of execution); `now` is the hardware fingerprint of the
machine now: with `--profile` (a release trusted for development, D-F12-79), the `profile_hash` of the recorded
file as it reads at that moment — so swapping another recorded profile into that file is how the stand-in's
machine changes, and how A-F12-38 and the `setup-rerun` recording change it; otherwise the hash of a fast probe
the `Host` takes once, on a thread of its own, when the server starts (a hardware change is a restart of the
machine, and so of the server), and again from every profile it saves. `rerun` is present when both are known and
differ, and the `setup` event is published when it first becomes known. While it is present, `POST /fire/v1/runs`
measures and saves the profile first, as when none is saved. *Rejected:* a fast probe on every read of `Status`
(it is read on every page load and by every command that asks the server, D-F15-45).

**D-F12-83 — `BRAIN_NOT_READY`** (D-F12-63). Before `fire brain set` is called, by kind: `none` is always
ready; `local` with an id needs the id in the release's catalogue (else `400 BODY_INVALID`) and its row's
`meets_minimum` not `false` — the judgement `GET /fire/v1/brain` serves, through the same function
(`documents::brain::list_from` over `machine_facts`); `ever` needs this machine signed in (`fire auth status`'s
`signed_in`); `byok` is ready only when the settings already name a brain of that kind — the page never takes a
provider or a key (Q-F12-15), so a selection the page makes of it could only be an empty one — and is then `200`
with the selection as stored. Otherwise `409 conflict` / `BRAIN_NOT_READY` with a sentence that names what is
missing and the terminal command that gives it.

**D-F12-84 — An interrupt of `fire serve` while it carries a run** (D-F12-68, D-F12-50). The process's interrupt
flag is the carried run's cancel as well, as it is `fire setup`'s (D-F09-65): the run ends `CANCELLED` after its
supervisor stopped what it started. `fire serve` waits for the carrying thread to end — an event the `Host`
signals, not a length of time — stops serving, starts no engine again (the slot reads the flag before a reload),
stops the engines of `active.json`, and ends. A planning or an operation in hand is not waited for: what each
writes is written whole, and the next start reads it.

**D-F12-85 — The `Host`'s cancel is the command's, and so is a download's `progress`.** `fire setup`'s executor
watched one flag, the process's interrupt, and published `progress` only to `--events` on standard output. It is
now carried `by` a `setup::Carrier` too: a run's own stop flag, which it watches beside the process's — so the
`Host` cancels the run it carries without touching the process's flag, and a run carried in a terminal is
cancelled exactly as before — and a function told of each `progress` (`fire_agent::events::Paced`, at most four
a second per action), which the `Host` hands to `Events::run_event`. That publishes the event after every journal
line already written — the server's journal reader is now held by the event bus, and is read up to now first —
so a reader of the stream sees a download's `progress` after the `step_started` of its action, never before. The
`Host`'s `setup` and `operation` events are published the same way: a reader that is told the page may plan again
has been told how the run before it ended.

- **A-F12-42** (D-F12-81) Through the binary on the stand-in: a pick of another candidate rewrites the review and
  changes its digest; a pick of a model the release lacks is `400 BODY_INVALID` and nothing is written; a cancel of
  a run held at an engine's start (`--never-ready`) ends it `CANCELLED`, the engine it started has ended, and the
  configuration published before is served again; a cancel of a run in `REVIEW` is `409 RUN_NOT_IN_STATE`; a
  restart asked of a run that does not wait, or was granted S2, is `409 RUN_NOT_IN_STATE`; a restart of a run
  waiting at S4 gives the stand-in a new boot and the run still waits; `resume` then carries it to `DONE`.
- **A-F12-43** (D-F12-82, D-F12-83) After `DONE`, `setup.rerun` is absent; with another recorded profile in the
  `--profile` file it is present with both hashes, and `POST /fire/v1/runs` saves the new profile before it plans;
  a local brain the machine is below the minimum of, and `ever` on a machine not signed in, are each `409
  BRAIN_NOT_READY` and the settings are unchanged.
- **A-F12-44** (D-F12-84) Through the binary: `fire serve` asked to end while it carries a run held at an engine's
  start ends by itself, the run is `CANCELLED`, every engine it started has ended, and the lock is free.

`Status.state` following the run the server carries (`setting_up`, `tuning`; D-F12-65) is §9.15's (D-F12-90).

### 9.14 What a brain row may be chosen as, and when a run waits for its approval

**D-F12-86 — A row of the brain list says what a choice of it is, and what that needs** (asked by F13 D-F13-73).
`BrainRow` gains three optional fields, written by `documents::brain::list_from` — so `GET /fire/v1/brain` and
`fire brain list --json` gain them together:

| Field | Meaning |
|---|---|
| `choice` | the `BrainKind` a choice of the row is, as `POST /fire/v1/brain/selection` and `fire brain set` take it (F07 D-F07-23): `local`, `ever` or `byok`. Absent for a word of the knowledge base this Fire does not map |
| `needs` | what choosing it needs that a person must give: `sign_in` (the hosted brain: a sign-in, which the page starts) or `terminal` (a key of the person's own, which only the command line takes, Q-F12-15). Absent: nothing |
| `command` | with `needs: terminal`, the command that chooses it: `fire brain set byok` |

The `Host`'s choice checks the row too: an id whose row is of another kind than the one asked for is `400
BODY_INVALID`, and the readiness of D-F12-83 is judged as before. The view has no fallback of its own for it
(F13 D-F13-80).

**D-F12-87 — A run waits for its approval only once its review is written and nothing is planning it.**
`Status.setup.waiting` is `approval` for a run in `REVIEW` that no approval names only when its `review.json` is
there and the `Host` is neither planning nor carrying a run; `question` and `brain` likewise only when the `Host`
is not carrying the run on. The run's state moves to `REVIEW` a moment before its review is written, and a page
or a recorder that read `waiting: approval` then would find no review, and could approve with no consents.

**D-F12-88 — A sync of the release in use leaves it where it is** (F03's `fire_kb::sync`). A sync that is offered
the release already in use — the same number, channel and manifest digest, trusted as before — writes nothing and
says `changed: false`: installing it again would remove the folder being read and rename a fresh copy into its
place, which on Windows fails while any process has a file of it open (the server reads the release on every
status) — and then no release would be left. This is D-F12-61's "a sync when the release in use is the newest". A
release trusted otherwise than before is installed as any new one is. *Test:* `fire-cli/tests/kb.rs`
`syncing_the_same_bundle_again_changes_nothing`, with a file of the release held open and its time of writing
unchanged.

**D-F12-89 — A benchmark row's conditions are described as they are written** (held by the recordings' schema
test, `apps/web/src/shared/api/recordings.test.ts`). `RowConditions.on_ac` and `thermal_throttle` are always
written and `null` when the machine cannot say (F06); `#[schemars(required)]` on an `Option` alone would describe
them as plain booleans, and `GET /fire/v1/runs/{run_id}/bench` would serve a document its own description refuses.
They are described as required and nullable (`["boolean", "null"]`); `schemas/bench-record.schema.json`,
`schemas/kb/kb-result-row.schema.json`, the OpenAPI document and the view's generated client follow. The knowledge
base's `schema/1/result-row.schema.json` agrees (D-F12-91).

- **A-F12-45** (D-F12-86, D-F12-87) `GET /fire/v1/brain` on the first path's release: the local brains say
  `choice: local` and need nothing, the hosted brain `choice: ever, needs: sign_in`, the own-key brain `choice:
  byok, needs: terminal` with its command; `fire brain list --json` prints the same document. Choosing the own-key
  brain's id as `local` is `400 BODY_INVALID`. No `setup` event says `waiting: approval` for a run whose review is
  not yet readable.

### 9.15 The state follows the run the server carries

**D-F12-90 — `Status.state` reads the run the `Host` carries** (D-F12-65's sentence). `Host` gains
`carried()`: the run whose carrying thread is alive in this process — the run it plans on, picks for, or carries
from `EXECUTE` on — and `None` otherwise; `NoHost`'s is `None`. `documents::status` reads that run's `run.json`
(F01's `RunStore`) on each read and maps its state:

| The carried run's state | `Status.state` |
|---|---|
| `EXECUTE`, `BENCH`, `VERIFY`, `PUBLISH` | `setting_up` |
| `TUNE` | `tuning` |
| any other — a run carried while it is planned, picked or answered (`PLAN` … `REVIEW`), one that waits for a restart, one that has ended while its thread reads `active.json` again — or no run carried | D-F12-48's: `new`, `ready` or `degraded` |

A record that cannot be read leaves D-F12-48's word: a status never fails for the run. *Why a method of the
`Host`, and not `setup.run_id`:* that field also names an interrupted run, a waiting one or the run that published
`active.json`, none of which anything carries; only the `Host` knows which run its thread holds. *Why the state is
read from the run's file, and not said by the `Host`:* the state is the run's record, written by the run machine;
the `Host` only knows which run is in hand, and a second copy of the state in its memory could lag the file the
stream reads. A run another process carries (D-F12-60) is not this server's: its state stays D-F12-48's, as
D-F12-68 already says of its engines. *Cost:* one small file read per status read while a run is carried.

`fire status` (F15 D-F15-25) prints the word the server said: its document's `server` gains `state` (`Status.state`
as served), and the text's `server:` line ends with it (`…, setting up`). A server of an older Fire that says no
word leaves `state` absent. What `fire status` exits with does not change: while a run is carried the engines
are stopped and every model's reason is `NOT_RUNNING`, which is not a failed start.

**D-F12-91 — The knowledge base agrees.** `on_ac` and `thermal_throttle` of
`schema/1/result-row.schema.json` in `ever-co/fire-kb` are required and nullable (its K-18) — a row with either
`null` is kept and counted in no median — and its tests prove it for `thermal_throttle`; the knowledge base's K08
adds the same proof for `on_ac`. Nothing changes in Fire.

- **A-F12-46** (D-F12-90) Through the binary on the stand-in: a run held at its engine's start (`--never-ready`)
  makes `GET /fire/v1/status` say `setting_up`, and `fire status --json` `server.state: setting_up`; once it is
  cancelled, both say `new`. A run held in `TUNE` — its one trial configuration started on an engine that never
  becomes ready (the stand-in's `--never-ready-when`, which holds that value only) — makes both say `tuning`;
  cancelled, `new`. With a `Host` of the test's (`fire-server/tests/writing.rs`): each state of the table, no run
  carried, and a carried run with no record each give the word the table says.

### 9.16 What the setup flow through the page needs

Each of these shows when the recorder's fixture (`FIRE_RECORD_ELEVATED=1`) is run through the page.

**D-F12-92 — A new plan from the page supersedes every older run that waits for a person before its
approval.** *Why:* in the flow Plan (S2) → "Plan again with this permission" (a second `POST /fire/v1/runs`,
`max_class: S4`) → approve → restart → carry on → `DONE`, nothing else closes the S2 run, and `Status.setup` would
then name it, still in `REVIEW` (`waiting: approval`, `offers: [plan, pick, approve]`): the page would put the
person back at the review of a plan nobody will approve, after a setup that ended well. So, once a run that
`POST /fire/v1/runs` makes exists (its first line written, before the `202`), the `Host` closes every older setup
run of the root that no approval names and that is in `PLAN`, `REVIEW` or `PAUSED_BRAIN`: through the run
machine (`RunFiles`), one note — the event `superseded { by }`, `by` the new run's id, F09's vocabulary — then
the move to `CANCELLED` (status `cancelled`, `finished` set). It is a final state the journal records: `GET
/fire/v1/runs/{run_id}` says `CANCELLED`, the stream says `state_entered`, the review stays readable as the
record of what was proposed, and nothing is offered for the run. A run some approval names — carried,
interrupted, waiting for a restart, failed, done — is not touched: it has effects, and `resume` and `undo` stay
its own. Runs a `fire plan` in a terminal left in `REVIEW` before the server held the root are superseded by the
next plan from the page the same way; `fire plan` itself closes nothing: it writes only its own run's
folder, as its help says (F15 D-F15-12). A run that cannot be closed (its files unreadable) is left as it is and said on the
server's standard error; the new run stands. *Rejected:* a state `SUPERSEDED` of its own — a member every reader
of `RunState` (F01's types, the view's tables, the recordings) would have to learn, where `CANCELLED` with the
note says the same.

**D-F12-93 — `Status.setup.run_id` is the run the `Host` carries, else the newest setup run.** Amends
D-F12-65's first row, which preferred the interrupted run, then the newest in `REVIEW`, `PLAN` or
`PAUSED_BRAIN`, over a newer run in any other state: a `DONE` run would lose to an older S2 run in `REVIEW`,
and a run that failed and was undone to an older review as well. The newest setup run is the one the person
acted on last — planned, approved, carried, undone — and D-F12-92 leaves no older one waiting for an approval;
this rule keeps one from being named even where one is left (a run a crash left in `PLAN`, a root an older Fire
wrote). An interrupted run that is the newest is named, as before; one older than a run planned since is not
named, because planning again was the person's later act — `fire setup --resume <run>` still carries it on from a
terminal, and `GET /fire/v1/undo` still lists it. The view's step table (F13 D-F13-34) reads the run this names,
so after a `DONE` it opens Ready, and after a failed run is undone it opens Setting up on that run. The recorded
sets whose flows plan twice (`setup-elevated`, `setup-refusals`, `setup-undo`) are recorded with these words.

**D-F12-94 — A JSON body may begin with a UTF-8 byte order mark.** The endpoint card's PowerShell command
(D-F12-67, `'{…}' | curl.exe … --data-binary '@-'`) would be answered `400 BODY_NOT_JSON` otherwise, because Windows
PowerShell pipes `EF BB BF` before the text (and `\r\n` after it) whatever `$OutputEncoding` says; the same body
from a file is answered `200`. RFC 8259 §8.1 lets a parser ignore a byte order mark. So one leading `EF BB BF`
is skipped before a body is read as JSON — on the model endpoint (`/v1/chat/completions`, `/v1/completions`;
F11 D-F11-14, amended) and on every writing route of the control plane (D-F12-56's check 13w) — and on the model
endpoint the engine is sent the body without it, so that an engine that refuses one never sees it; a
`Content-Length` is the length sent. Only one, only leading, only UTF-8's: a second mark, or one of UTF-16, is
still `BODY_NOT_JSON` (`BODY_INVALID` on the control plane), since a JSON text exchanged between systems is UTF-8
(§8.1). The trailing `\r\n` is whitespace JSON already allows. The commands `examples` hold are unchanged.

**D-F12-95 — `fire open --port <n>`, and why a server records no port before it holds the root.**
`fire open --no-browser` beside a `fire serve --port 0` that has not yet written looks at the settings' port
(3473) and finds no Fire server answering, because the port a server listens on is recorded only in the lock
(`LockHolder.listening`, D-F15-25), and a server holds the lock only from its first write (D-F12-60). A server
does not record its port anywhere before that: every file of the state root is written under the single-writer
lock (F01), so a port written without it could be another process's, or stale, and a server that has written
nothing holds nothing so that other commands keep the root. Instead `fire open` takes `--port <n>`: the port that
server's first line printed. It is asked to prove that it is this root's server before it is sent anything, as any
port is (D-F12-75); without the flag the port is chosen as before (F15 D-F15-43, amended).

- **A-F12-47** (D-F12-92, D-F12-93) Through the binary on the stand-in: a run planned at S2 and planned again at
  S4 is `CANCELLED` with one `superseded` note naming the S4 run, is offered nothing, and is never
  `setup.run_id` again — not after the S4 run is `DONE`, nor after it is undone; a run picked
  for in `REVIEW`, superseded by the next plan, is not named after that next run is cancelled — the cancelled run
  is. A run some approval names is not closed by a later plan.
- **A-F12-48** (D-F12-94) The bytes PowerShell sends — `EF BB BF`, a chat request, `0D 0A` — are answered as the
  same body without them is, on `/v1/chat/completions` through the binary on the stand-in (the engine is sent the
  body without the mark) and on a writing route of the control plane (`POST /fire/v1/brain/selection`); two marks,
  and a UTF-16 mark, are still refused.
- **A-F12-49** (D-F12-95) Beside a `fire serve --port 0` that has written nothing, `fire open --no-browser --port
  <its port>` prints an address with a launch token; a `--port` on which another program answers is sent nothing
  but the challenge and exits 40.

**D-F12-96 — `BrainList.selected` is a brain a person chose, and absent until one is** (asked by F13 D-F13-91).
Reading the settings with `BrainSelection::read_or_none`, which turns "no brain stored" into `none`, would make
`selected` always present — every state root holds settings from `fire state init` — so the step table's row 12
would never hold, and step 3 would read as done with `none` before anyone chose. So `selected` is the selection the
settings store — what `fire brain set` and `POST /fire/v1/brain/selection` write — and is absent while they store
none; a stored selection that cannot be read is still `none` (F07 D-F07-19), since someone chose something. What
Fire plans with does not change: with nothing stored it plans with no brain; only the document does not
say a person chose that. `fire brain list` prints the same document, and its text says, in place of the
`chosen` line, that nothing is chosen yet and Fire plans with no brain until a brain is chosen. The description of
`selected` in the OpenAPI document says so; the view's generated client follows.

- **A-F12-50** (D-F12-96) On a root `fire state init` made, `GET /fire/v1/brain` and `fire brain list --json` have
  no `selected`; after `fire brain set none` both say `kind: none`; a selection stored unreadable is `none`.

### 9.17 M6: the engines' residency through the server, and the state while a setup waits for a restart

D-F12-100 … D-F12-104 answer F11's `AR-F12-M6-6` and `AR-F12-M6-7`, and what the status says while a setup waits
for a restart.

**D-F12-100 — The thread that owns the supervisor answers loads and unloads with tickets** (`AR-F12-M6-6`;
*amends D-F12-39 and D-F12-40*). Beside "what is this instance now", the thread of D-F12-39 takes four asks, in
the order they arrive, from a channel no request thread can use to start anything but an on-demand load:

| Ask | What the thread does | Answered |
|---|---|---|
| `Load(id, completion)` | writes down that the instance is starting, with its claim held, then `Supervisor::load` (F10, D-F10-94) | the ticket completes when the start has ended, ready or failed |
| `Unload(id, completion)` | `Supervisor::unload` (D-F10-93): the stop and the release | the ticket completes with `Released { observed }` once the release has |
| `Held(reply)` | `Supervisor::held()` | at once |
| `Free(devices, reply)` | the probe's readings of the machine now: main memory, and each card through `free_gpu_memory` | at once |

`load` and `unload` are sent and not waited for: the router waits on the ticket. While the thread is busy with a
start, a `held` asked meanwhile is answered from what the thread last said (D-F12-39's rule), which counts the
instance being started, since the thread wrote that down first. *In the code:* while the thread is in the middle of
a load or an unload it marks itself busy, and a question — an instance's state, what is held — is answered from
what it last said at once rather than after the two seconds it would wait for a thread that cannot answer; what
the machine has free is then not read (it would measure the load). *D-F12-40 is amended:* a request may ask, through
the router, for the load of an instance its slot says is loaded on demand — and of nothing else: a resident
instance is started by the thread at the server's start, again within its limit, and by the admin's load
(D-F12-102). *D-F12-43 is amended:* an on-demand slot's word in the first line stays `ON_DEMAND`, which is now
also the state of a model nobody has asked for yet, not a refusal.

**D-F12-101 — The tick is the engines' second thread.** F11's `Router::tick` (D-F11-76) is called every `tend`
(500 ms) by a thread of its own that `fire serve` starts beside the one that owns the supervisor and that holds
nothing but the router; it ends with them. *Reason:* the tick asks the instances' state through the same channel
the owning thread answers; asked from that thread it would wait for itself. A tick asks for unloads and never
waits for one.

**D-F12-102 — The administrator's view of the ledger, and the two acts on it** (`AR-F12-M6-7`). Served by a
server with a `Host` and the model endpoint mounted, each needing a token of the control plane — the admin token
or a session, as the keys routes do (D-F12-63): a session is opened only through the admin token, and a key of
the data plane never opens `/fire/v1`.

| Route | Body | Answer | `feature` |
|---|---|---|---|
| `GET /fire/v1/residency` | — | F11's `ResidencyView` (D-F11-77) | `residency` |
| `POST /fire/v1/models/{model}/load` | none | `202` the `ResidencyView` once the load has been asked | `residency` |
| `POST /fire/v1/models/{model}/unload` | none | `202` the `ResidencyView` once the unload has been asked | `residency` |

The two writes are writing routes under D-F12-56's checks, with no body (`Content-Length: 0`), and take no
`Idempotency-Key`: sending one twice reaches the same state (a load of a model being loaded joins it; an unload of
a model that is not loaded changes nothing). `{model}` is the model's id as the knowledge base writes it, checked
against `--model`'s pattern (`ModelName`), a third path parameter beside `{run_id}` and `{key_id}`. Each is one
`Command` — `LoadModel { model }`, `UnloadModel { model }` — to the `Host`, which answers within its two seconds
(D-F12-57): `fire serve`'s `Host` asks the router, and gives a load its own short-lived thread for the fit, the
room and the ticket (F11, D-F11-74), so the request is answered once the load has been asked and the load is
followed on `GET /fire/v1/residency` — its instance's `state`, `load_refused` and `start_error`. Refused: a model
the configuration does not name, or no configuration, is `404 not_found` / `MODEL_NOT_CONFIGURED` (a new reason
of the control plane, the endpoint's word for the same thing); while the server carries a run, whose engines are
stopped (D-F12-68), `409 conflict` / `OPERATION_IN_PROGRESS` with the run in `holder`. A load the ledger refuses
is not a refusal of the request: it was asked, and the view says why it did not happen. *The lock's purpose:* the
server that owns engines holds the lock with the purpose `serve` from its start (D-F12-42); a load writes only the
supervisor's own files under it. `GET /fire/v1/residency` on a server without the endpoint is `404 not_found`.

**D-F12-103 — `Status.state` says `setting_up` while the setup run waits for a restart** (*amends D-F12-90's
table*). After "Approve and set up", an action can end `ok` with the run in `WAITING_REBOOT`: the machine has a
driver installed and a restart owed, part-way through a setup, and `GET /fire/v1/status` saying `new` would say
nothing had been set up. So, when the carried run gives no word of its own (D-F12-90 says first), and the
setup run `Status.setup` names (D-F12-93) waits for a restart or a sign-in (`setup.waiting: reboot`, D-F12-65),
`state` is `setting_up`: a setup is in progress, paused where the person has to act, and `setup.waiting` says
where. It holds whether this server carried the run before the restart or not — after a restart nobody does, and
the next `fire serve --open` is where the person looks — and only while the run waits: once resumed it is carried
(D-F12-90), and once it ends `state` is D-F12-48's word again. *Rejected:* a new word `waiting_reboot` —
`setup.waiting` already says what is waited for, and `FireState` would grow a member every reader (F15's text, the
view's tables, the recordings) has to learn for a fact `Status` already holds. An interrupted run (`INTERRUPTED`,
`setup.offers` holding `resume`) keeps D-F12-48's word: nothing was left part-way by the person's choice, and its
offer says what to do. `fire status` prints the server's word, as D-F12-90 says. *And:* a model
loaded on demand that nobody has asked for (`reason: ON_DEMAND`) is not a fault — it is what loading on demand
means — so D-F12-48's `ready` is "every model that is set up is served or is waiting, cold, for its first
request", and `degraded` needs a model that should serve and does not.

**D-F12-104 — What `fire status` reads of residency.** `fire status` (F15 D-F15-50) reads `GET
/fire/v1/residency` from the server that proved itself, beside `GET /fire/v1/status`, when the status's
`api_features` names `residency`. A server of an older Fire is read as before.

- **A-F12-55** (D-F12-100, D-F12-101) Through the binary on the stand-in, with an `active.json` of two slots, one
  resident and one on demand, and budgets the test states: the first line says `ON_DEMAND` for the second; a chat
  request for it is answered after its load, with `load_wait_ms` in its timing; with `idle_unload_s` of one
  second the residency view shows it `cold` again (an event with a deadline), its claim released.
- **A-F12-56** (D-F12-102) `GET /fire/v1/residency` without a token is the one `401`; with the admin token it is
  the view; `POST …/models/{model}/load` of the on-demand model is `202` and the view then shows it ready;
  `…/unload` is `202` and the view shows it `cold` with `unloaded.cause: by_hand`; a resident model unloaded by
  hand is `NOT_RUNNING` on the data plane until it is loaded by hand; a model not configured is `404` /
  `MODEL_NOT_CONFIGURED`; a body is `413`; with a `Host` of the test's carrying a run, `409` /
  `OPERATION_IN_PROGRESS`.
- **A-F12-57** (D-F12-103) With a `Host` of the test's (`tests/writing.rs`): a setup run in `WAITING_REBOOT`, no run
  carried, `setup.waiting: reboot` → `setting_up`; a run carried in `TUNE` → `tuning` (D-F12-90 says first); an
  interrupted run → D-F12-48's word; a run that ended → D-F12-48's word.

### 9.18 Every route on the data plane

D-F12-110 … D-F12-113 answer F11's `AR-F12-M6-1` … `-3`, `AR-F12-M6-4` (the realtime upgrade) and `-5` (the
OpenAPI routes).

**D-F12-110 — The data plane's path is the router's table, asked with the method** (`AR-F12-M6-1`). Check 8 asks
`Router::route_of(method, path)` (F11, D-F11-80) once, before a byte of the body: a path of the table with a
method it does not take is `405 method_not_allowed` with `Allow` the methods it takes (`GET, DELETE` for a job's
path, `POST` for the others that take a body); a path that is not the table's is `ROUTE_NOT_SERVED` as in M3.
`GET` and `DELETE` are methods of the data plane, on a job's path only. The request log writes the table's path,
`/v1/videos/{job_id}` for a job's: a client's job id is in no log line. The query is still refused on every path
of the table until `realtime` is served (D-F11-48, `AR-F12-M6-4`).

**D-F12-111 — A form's bound and a form's type, from the header** (`AR-F12-M6-2`, `-3`). A route whose body is a
form reads at most `max_upload_bytes` (64 MiB) instead of `max_body_bytes`; before the length is judged, the
declared type is asked of `fire_router::form::boundary` (F11, D-F11-81): not `multipart/form-data` with a boundary
is `415` / `MEDIA_TYPE_NOT_ALLOWED` — D-F12-70's reason, so one cause has one name on both planes — and a boundary
the standard does not allow is `400` / `MULTIPART_INVALID`. Both are answered at once, with nothing of the body
read. `JOB_NOT_DONE` is the router's `conflict` (47, 409) with `type: invalid_request_error`, written by the
router's table (F11 §11.3), so this plane needs no new class.

- **A-F12-60** (D-F12-110, D-F12-111) `tests/endpoint.rs`,
  `every_route_without_a_key_is_the_one_401_and_a_form_is_judged_from_its_header`: every method and path of the
  table without a key is M3's `401`, byte for byte; with a key, a JSON body on a form route is `415`, a boundary
  of seventy-one characters `400`, a form one byte over its bound `413`, each before the body was waited for; a
  wrong method says `Allow`; a job's path is `JOB_NOT_FOUND`, and the log holds `/v1/videos/{job_id}` and never the
  id.

**D-F12-112 — The realtime opening** (`AR-F12-M6-4`; F11, D-F11-108). `GET /v1/realtime` passes checks 4 to 7 as
every request of the data plane does — `Host`, `Origin` and fetch metadata, no credential in the address, the key —
and the table. Its query is then read, and only then: it must be exactly `model=<id>`, an id of letters, digits,
`.`, `_` and `-` (anything else, a second parameter included, is `QUERY_NOT_ALLOWED`; a credential in it was
refused by check 6 already). The opening's headers — `Upgrade: websocket`, `Connection` naming `upgrade`,
`Sec-WebSocket-Version: 13`, a sixteen-byte `Sec-WebSocket-Key` — else `MALFORMED_REQUEST`; a declared body is
`BODY_TOO_LARGE`. The connection counts against `max_inference_connections` like any other of the plane, and is
handed to the router as a `RealtimeClient`; the server writes the `101` itself — the upgrade, the accept, the
engine's sub-protocol, `Fire-Source: engine`, the fixed headers but `Connection: close` — and the request log
writes one line, `GET /v1/realtime 101`, when the session ends. `Sec-WebSocket-Extensions` is never read.

**D-F12-113 — The model endpoint in the OpenAPI document** (`AR-F12-M6-5`). The document `fire serve`'s server
serves (with a `Host`) lists every method and path of F11's table under its own security scheme, `key`, with
Fire's own documents described — the list of models (`ModelCard`), a job's document (`JobDocument`), the refusal
(`EndpointRefusal`, the endpoint's error document) — and the engines' bodies not: a request's body is a media type
with what Fire reads of it said in words, and an engine's answer is "the engine's answer". M4's read-only
document is unchanged. The page's generator (`apps/web/scripts/openapi-to-ts.ts`) skips `/v1/`: its key is not the
page's token and its bodies are no shape of the page's.

- **A-F12-61** (D-F12-112, D-F12-113) `tests/endpoint.rs`,
  `a_realtime_session_opens_over_the_socket_and_a_page_is_refused`: a session opens with the RFC's own accept and
  the engine's sub-protocol and no extension, frames cross both ways, both closes are seen; a page of another
  origin, a second parameter, a key in the query and a request that is no opening are refused with no `101`.
  `openapi.rs`, `every_route_of_the_model_endpoint_is_described_with_fires_documents_alone`.

### 9.19 What the first line says of a model loaded on demand

M6's path test (text kept loaded; embeddings, speech-to-text and speech loaded on demand) is where this shows.

**D-F12-120 — The first line says what is true of each model: served now, loaded when asked, or not served and
why** (*amends D-F12-43 and D-F12-100's amendment of it*). Saying `does not serve
model.qwen3-embedding-0-6b (ON_DEMAND)` for each model loaded on demand would be wrong: the endpoint does serve it,
by loading it when a request names it (D-F11-78). The line says, in three parts joined by `; `: `serves <models>`
for those whose engine is serving now; `loads <models> when a request first asks for each` (`… for it` for
one) for those loaded on demand; and `does not serve <model> (<REASON>)` for each other one, as before. A model
loaded on demand under a configuration that gives no budget (one published before M6) is not loaded by a
request (F11 D-F11-52, `MEMORY_NOT_AVAILABLE`), and there the line says `does not serve <model> (ON_DEMAND: the
configuration gives no memory budget to load it in)`. The models are listed in the configuration's order within
each part. *Unchanged:* the `--json` document — `engines[]` keeps `serving: false` and `reason: ON_DEMAND` for
such a slot, the word D-F12-100 settled (a client reads `resident` and `reason` together). `fire status`
(spec F15) says, where the server's residency view gives a budget, `not loaded: the first request for it loads it
(ON_DEMAND)`, and otherwise `not serving: ON_DEMAND` — a server that serves no view of its ledger is not guessed at. *Rejected:* one part per model in the
configuration's order (`does not serve a, serves b, …`): a list that alternates three phrasings is harder to
read than three groups.

**D-F12-121 — The residency view says why a model was unloaded, per instance.** The member is per instance
(`instances[].unloaded { at, cause, for_model? }`, F01 D-F01-45), not at the top level of the document; it is set
by the ledger at the moment it decides an unload (F11 `unload_one`) for each of `room`, `idle` and `by_hand`, and
cleared by nothing while the server runs. A-F12-55 proves idle, A-F12-56 by hand, and A-F12-62 the room unload.

- **A-F12-62** (D-F12-120, D-F12-121) `fire-cli/tests/serve_residency.rs`,
  `the_view_says_which_model_was_unloaded_when_and_why`: through the binary on the stand-in engine, a model kept
  loaded and two loaded on demand, each claiming 400 of a 1,000-byte budget, idle after five seconds. The first
  line ends `serves model.text; loads model.speech and model.other when a request first asks for each`; a request
  for the second on-demand model unloads the first, and the view says `unloaded { cause: room, for_model:
  model.other }` with an `at` no earlier than the request; the second, idle, says `cause: idle` with no
  `for_model`, and the first still says `room`; `fire status` says `last unloaded room`, `last unloaded idle`
  and `not loaded: the first request for it loads it (ON_DEMAND)`. Unit tests: `commands/serve.rs`
  `the_first_line_says_a_model_loaded_on_demand_is_loaded_when_asked` (the path test's four slots, a failed start
  beside one on demand, no budget); `commands/status.rs`
  `a_model_loaded_on_demand_is_said_to_be_loaded_by_its_first_request`.

### 9.20 M7: the server's id, and its end through the local API (F16's `AR-F12-F16-1`, `AR-F12-F16-2`)

**D-F12-130 — Each start of a server has an id, and says it.** `fire serve` makes a `ServerId` (`srv_<ULID>`, F01
D-F01-50) when it starts and keeps it in memory. `Status.server_id` states it (a field added, D-F12-24), and so
does the answer to `POST /fire/v1/launch-tokens` (`server_id`, absent from a server older than M7) and the launch
token a process mints for its own page (`fire serve --open`). `fire open --json` prints it (`AR-F15-F16-1`). A
client that opened a session compares the id it was given with the status's: another id is another server, on
which that session is not open (F16 D-F16-5). It is never written to the state root: a server that starts again
is a new id, which is the point.

**D-F12-131 — `POST /fire/v1/shutdown` ends the server in order, for the admin token's holder only.** A route
outside the table, beside the two that hand out tokens: no body, no query; the admin token and nothing else — a
session (the page's), a launch token or no token is `401 unauthorised`, so that a page cannot end the server under
its own feet; another method is `405` with `Allow: POST`. It is served where the `Host` says it can end the
process (`Host::ends`; `fire serve`'s does), and named `shutdown` in `api_features` there; elsewhere it is
`not_found`. The answer is `202` with `{ "server_id" }` and is sent **before** the end begins; the `Host` then
sets the same flag an interrupt sets (`fire_engines::interrupt::request`), so the end is D-F12-50's: the run in
hand is cancelled and waited for, the streams end, every engine is stopped, and the process exits by itself. It is
how `fire stop` and `fire service stop` (F15 `AR-F15-F16-3`) end a server on every system, a Windows
process with no console included, and how the desktop app's child of F16 D-F16-19 is ended.

- **A-F12-63** `tests/ending.rs`: `a_server_names_itself_in_its_status_and_in_every_launch_token`,
  `only_the_admin_token_ends_the_server_and_the_answer_comes_first`, `a_host_that_cannot_end_is_not_offered_the_route`;
  `fire-cli` `tests/open.rs`: `fire_open_names_its_server_and_the_admin_token_ends_it` (the real `fire serve`
  exits by itself after the `202`); the OpenAPI document regenerated with the route and `Ending`.

### 9.21 M7: what is wrong now, and the server's own documents on the stream (F14's `AR-F12-F14-2`, `AR-F12-F14-3`)

**D-F12-132 — `Status.alerts`.** Each alert is `{ code, sentence, since, subject? { kind, id } }`, in the order of
F14 D-F14-10's table, raised by the condition its owner names and never by a threshold of this server's:
`PROFILE_CHANGED` while `setup.rerun` is present (D-F12-66); `MODEL_NOT_SERVED` for a model of the endpoint that
is not serving for a reason other than `ON_DEMAND` (F11), its subject the `service_id`; `MODEL_DEGRADED` for an
engine instance in the state `degraded` (F10), its subject the `service_id`; `KB_EXPIRED` when the release in use
has expired (F03's posture `expired`). `since` is the moment this server first saw the condition, kept in memory;
an alert that clears and comes back is a new one. The vocabulary `AlertCode` is closed and only added to:
`KB_EXPIRES_SOON` waits for the knowledge base's own notice period, `FIRE_UPDATE_AVAILABLE` for F17 (M7),
`ENGINE_UPDATE_AVAILABLE` for F09's. `api_features` names `alerts`; the field is absent when nothing is wrong (so a
recording of an older server still fits the schema), and a server older than M7 has none either, which a
client reads as none.

**D-F12-133 — The `status` and `services` events.** Once a second the server compares its status and its services
document with what it last told, and publishes the whole document — what the resource would answer, nothing more
(D-F12-28's rule) — when it says something new: `status` (the operation's progress included, so a page follows
an operation without reading), `services` (an instance's state, restarts, last exit). Nothing is published for a
document that has not changed, and nothing when the stream opens: a client reads the resource then. Both are in the
OpenAPI document's `x-fire-events`; `api_features` names `status_events`.

- **A-F12-64** `documents::alerts::tests` (an alert's moment, a model loaded on demand), `tests/status_events.rs`
  (`the_status_names_its_alerts_and_its_events`, `a_change_of_the_status_is_told_whole_on_the_stream_with_its_alert`),
  `tests/resources.rs`'s feature list.

### 9.22 M7: what may be asked, the engines' acts and logs, and the dashboard's documents (F14's `AR-F12-F14-1`, `-4` to `-6`, `-8`, `-12`; F11's `AR-F11-F14-1`)

**D-F12-134 — `offers` is the server's.** `ServiceStatus`, `InstanceResidency` and `KeyShown` carry `offers`
(F01 D-F01-52), filled by this server when it serves them and by nothing else: an engine instance that runs takes
`stop` and `restart`, one that does not takes `start`, one on its way up or down takes none; a model's instance takes
`unload` when loaded and `load` when not; a live key takes `revoke`. Nothing is offered without a `Host`, by a
server that serves no model endpoint (for the instances), or while the `Host` carries a run (D-F12-68).

**D-F12-135 — An engine instance's three acts, and its log.** `POST /fire/v1/services/{service_id}/start|stop|restart`
(`{service_id}` exactly as F01 writes it; feature `services_write`) hand the `Host` `StartService`, `StopService`,
`RestartService`. `fire serve`'s `Host` carries them through the residency manager by the instance's model — a start
is D-F12-102's load, a stop its unload, which holds until a start or a new server (D-F12-43), and a restart the
unload, then the load once the instance is down — and answers `202` with the residency view, as a load does.
`GET /fire/v1/services/{service_id}/logs` (feature `service_logs`, every server) answers `{ lines, truncated }`: the
newest 200 lines of the instance's own log file, read from its last 256 KiB, each as written; `not_found` for an
instance this server does not own.

**D-F12-136 — Three documents of the dashboard.** `GET /fire/v1/capabilities` (feature `capabilities`): each slot
of `active.json` with its residency, whether it serves and why not, its context, the chosen candidate's speed
estimate from the publishing run's review, and the instance's newest benchmark record that states a row, with its
line in `bench/results.jsonl`. `GET /fire/v1/models` (feature `models`): every file the store keeps, by its
reference, with its artifacts, size and source, the slots of `active.json` it serves and the runs whose undo would
remove it, and the total; no file offers `remove`, because the store's one way to remove a file is an undo
(F04 D-F04-26). `GET /fire/v1/settings` (feature `settings`): `models_dir` (not writable: Q-F05-8),
`keyless_loopback`, `cors_origins` (not writable until the endpoint answers web pages, F11), `updates_mode`, each
with `writable`; `POST /fire/v1/settings` (feature `settings_write`, a closed body naming at least one of
`keyless_loopback` and `updates_mode`) hands the `Host` `ChangeSettings`, which `fire serve`'s writes to
`config.json` under the lock, and answers the settings as they read then. The listening port is in none of them.

**D-F12-137 — A program on this machine without a key.** With `endpoint.keyless_loopback` on, a data-plane request
that carries no credential and neither an `Origin` nor a `Sec-Fetch-Site` header is let through as the run's key
is, with no key id; one that carries either header always needs a key. The setting is read at each such request, so
it applies from the moment it is written. The `Host` and `Origin` checks run first, unchanged.

- **A-F12-65** `documents::offers::tests`; `tests/service_acts.rs` (offers by state and by `Host`, each act one
  command, malformed ids refused, the log's newest lines as written, an unknown instance `not_found`);
  `tests/dashboard_documents.rs` (empty documents, the store with its serving slot, the settings and a change, a
  program without a key with the setting off and on, a browser always asked); the route tables and the OpenAPI
  document regenerated.


### 9.23 M8: a crowded machine

On a crowded machine — a shared CI runner, or a workstation running several builds — a server can pass its own
lateness off as the client's, or as a failure: beside `fire serve`, `fire setup` exiting 45 `REQUEST_TIMEOUT`, or a
`POST /fire/v1/runs` answered `500 failed` while the run it asked for is being made.

**D-F12-140 — The header deadline judges the client, not the server's lateness.** `header_deadline` still counts
from accept (D-F12-16), and a connection that waited for a thread still does not get the time again. What changes
is what happens once it has passed: the server reads, once and without waiting, what the client had sent by then,
and a header block complete in it is served as if it had been read in time; only a block still incomplete is `408
overloaded` / `REQUEST_TIMEOUT`. Otherwise a connection thread that starts after the deadline — the machine short
of processor time — would refuse, unread, a request that had arrived whole in its first millisecond. A client that sends
slowly gains nothing: no wait is added, and what it has not sent by then is not waited for (T14 holds).

**D-F12-141 — A run asked for is waited for until it exists, not for two seconds.** `POST /fire/v1/runs` plans on a
thread of its own and answers once the run's first line is written (D-F12-57). A wait of at most two seconds for
that line, then `500 failed`, would let the planner, slowed by the same crowded machine, go on and make the run: the
page would be told of a failure and the run would appear anyway. So the request thread waits for one of two
events: the first line (the answer is the run, as before) or the planner's end without one (`500 failed`, as
before). Neither is a length of time, and before its first line the planner reads files and checks the request,
asks no brain and starts nothing, so the wait ends. D-F12-57's two seconds still bound every other command.

- **A-F12-70** (D-F12-140) `http::request` unit tests over a real socket pair: a request whose header block arrived
  whole is served when it is read after its deadline; half a request line read after its deadline is `408` /
  `REQUEST_TIMEOUT`, as is one read in time that never ends (`security.rs` t14, unchanged).
- **A-F12-71** (D-F12-141) `commands/serve/host.rs` unit tests of the wait: the planner's first line is the
  answer whenever it comes; a planner that ends without one is `500 failed`. The path tests through the server
  (`fire-cli/tests/path.rs`) plan by request on a crowded machine.

### 9.24 M8: a change the stream must tell

If the publisher of D-F12-133 read the status and the services it compares with as the first act of its own
thread, then on a crowded machine that thread could first run after the server has answered — after a client
opened the stream, read the status and saw it change. The publisher would then take the changed status for where it
started and never tell the change, and the client would keep a status that is no longer true until its stream
ends. A test that opens the stream, changes the status and waits for the `status` event shows it under load, and
always when the publisher's thread is made to start 1.5 s late.

**D-F12-142 — What a change is told against is read before the server answers.** The status and the services the
publisher compares with are read when the server starts serving, on the thread that starts it and before the
accepting thread exists, as where the journals end already is (D-F12-28). A change made at any moment after that is
told at the publisher's next look, however late its thread first runs. One that cannot be read then is read at the
first look, and told.

**D-F12-143 — A look that fails is that look's failure only.** Each look of the publisher — the runs' journals, and
once a second the status and the services — is caught: a `Host` call that panics, or a reader below it, fails that
look, and the next is made as usual. Were the thread to end there, every stream would go without the runs'
events, the status and the services until the server stopped, with nothing said. A look that fails again at once
is paused for a minute, and again after each failure that follows, so that one that always fails — a lock that
stays poisoned — prints its panic once a minute rather than four times a second; the journals and the documents
are paused apart, so neither silences the other, and a look that works ends the count. A look that never returns — a
`Host` call that blocks — is not bounded here: the same call answers `GET /fire/v1/status`, which would not answer
either, so returning is the `Host`'s to do; no such case has been seen.

- **A-F12-72** (D-F12-142, D-F12-143) `tests/status_events.rs`: `a_change_is_told_however_late_the_servers_own_thread_first_looks`
  (the `Host` holds every call from the server's own threads until the change is made: the crowded machine, made
  certain) and `a_look_that_fails_does_not_silence_the_stream` (the `Host` panics the first time the publisher asks
  it); both fail, at the end of their wait, on a publisher without D-F12-142 and D-F12-143. `a_status_that_cannot_be_read_as_the_server_starts_is_told_once_it_can`
  (the `Host` panics at its first call, the read as the server starts: the server starts, and the first look that
  reads the status tells it). `server::tests::a_look_that_keeps_failing_is_paused_and_one_that_failed_once_is_not`
  (the pause, on a clock the test gives). Every test that waits on a stream waits a stated time
  as a whole, never per read: the heartbeat (15 s) comes sooner than any read timeout, so a read timeout alone let a
  wait last the stream's lifetime. `fire-server/tests/support`'s `read_until` waits a minute (`STREAM_WAIT`) and
  says what came instead; `fire-cli/tests/serve.rs` a minute, `serve_host.rs` five, `path.rs` ten — what each
  already gave its reads.

## 10. A tier candidate in the documents

The behaviour is F09 D-F09-142's and F03 §12.4's; this is where it shows in the local API.

**D-F12-144 — `untested` on a candidate, wherever a document shows one.** The review's chosen, other and
kept-out candidates (F09), the catalogue's entries (`GET /fire/v1/catalog`) and a slot of the status gain
`untested`, present exactly for a tier candidate: `{ repo, revision, file, bytes, sha256, base?, like?,
architecture?, popularity, gated, licence }`, with `licence` the block of F05 D-F05-42. A run's request takes
`model` as F09 D-F09-142's lookup takes a name, `untested: true` to list the taken ones, and `licence_use`
as F05 D-F05-43's list. A name in neither tier is `404` with the reason `MODEL_NOT_IN_CATALOG`, as a model
id the release does not hold is today.

**D-F12-145 — The tier is a part of the knowledge base's status, and is fetched by its own route.**
`GET /fire/v1/kb` gains `candidates`: absent when the release has none; else `{ read, count, builds, bytes,
on_disk, taken, stale, problem? }`. `POST /fire/v1/kb/candidates` fetches it (F03 D-F03-57): a command like
`POST /fire/v1/kb/sync` in §9's table — no body, `202` with an `Operation` of the kind `kb_candidates`, the
function `fire kb sync --candidates` calls, and the sync's rules for a session and for an operation in
progress. `GET /fire/v1/catalog/untested?search=&limit=` lists the tier as `fire models --untested` does,
and answers `409` with `CANDIDATES_NOT_FETCHED` when it is not on the disk: a reading route fetches nothing.

- **A-F12-73** The OpenAPI document states the three; a review of a run asked for a tier candidate carries
  `untested` on it and on nothing curated; the catalogue lists a taken candidate with it; the status says
  the tier is there, then on the disk after the fetch route; the list route refuses before the fetch.

## 11. A model per slot, and a test build

**D-F12-146 — A run names a model per slot, and the status names a test build.** `POST /fire/v1/runs` takes
`models`, an object from a slot to a name, each looked up as F09 D-F09-146 says; `model` stays the text
slot's. A body that names the text slot in both, or a slot its `slots` do not hold, is `BODY_INVALID`; a
name in neither tier is `MODEL_NOT_IN_CATALOG` (D-F12-144), and so is a model of another slot, with the
sentence of F09 that says whose slot it is. `GET /fire/v1/kb` carries `test_build: true` for a test build (F03 D-F03-61). The
page sends `model` only; a model per slot is the command's and the API's until the page is asked
for it.

## 12. The account opening the setup page

**D-F12-147 — A launch on Linux belongs to one account.** A user server issues a page token
only to its own account. A system server binds each token to the account that presented the
admin token. A token created inside the server for `serve --open` belongs to the server's
account. On exchange the server checks the client socket's owner again. Use the connected
pair of addresses and ports from the socket and the kernel's TCP tables, including IPv4
connections made with an IPv6 socket. A missing owner or a different account gets the usual
unauthorised answer. The first presentation still spends the token. This check is local to
the two launch operations. A browser installed as a Snap can still open the loopback URL.

**D-F12-148 — On macOS the opener sees a file name.** For both commands the system opener
gets the absolute path of a fresh, owner-only HTML file in the user's temporary directory.
The page redirects to the loopback address with the one-use token in the fragment. It loads
no external resources. If the file cannot be made or handed off, show the usual manual
address. Never retry by passing the token to a program. The temporary file outlives the
command so a browser can open it later. Its token expires at the normal one-minute limit.
The explicit `--no-browser` output and the recording opener are unchanged.

- **A-F12-73** Exchange a token over real loopback sockets. Check the client side of the
  connection, both address representations, a different account, missing information and
  first presentation. Check the redirect's permissions, destination and failure path.

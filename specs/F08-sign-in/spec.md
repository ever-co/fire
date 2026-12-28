# F08 — Ever sign-in and the hosted setup brain

**Status:** written for M1. Built in M1: both sign-in flows and their state machines, token storage through
`fire-state`'s secret store, refresh, sign-out, the device key, the `TokenProvider` the `ever` brain uses, and
the gateway's contract with its limit model and its 429 behaviour. The network call sits behind F07's transport
trait; the command line hands in Fire's one HTTPS client (F07 D-F07-28). Where the gateway runs and which model
serves it is not decided here. Ever ID is the identity provider and the default, with a second provider, Rauthy,
behind one switch (D-F08-19, D-F08-20); `fire auth login` signs in for real, and asks `userinfo` whose account it
is (D-F08-21).

**Owns:** `crates/fire-auth`, `services/setup-brain`.
**Depends on:** F07 (the transport trait, the `TokenProvider` the `ever` brain reads), F01 (the secret store, the
redactor).

## 1. Why

One of the four brains is free: a hosted gateway that Ever runs, reachable with an Ever sign-in, so that a person
on an 8 GB laptop with no provider key can still have a model help with their setup. That convenience must not
cost anything the product promises:

- it must never become **required** — the local and the `none` paths work with no account at all (AGENTS.md
  rule 4);
- signing in must never put a **secret in a file, a log, a journal or the terminal's scrollback** beyond what the
  user must read with their own eyes;
- the gateway must be **boring**: an OpenAI-compatible endpoint with limits, whose rate-limit answer Fire treats
  as a pause rather than a failure, and which logs counts rather than content.

This spec writes the client's two flows and the gateway's interface. It does not say where the gateway runs or
which model serves it: that is not decided here, and nothing in the interface depends on the answer.

## 2. Scope

**In.** `fire-auth`: the device authorisation grant, the loopback flow with PKCE (S256), the token set and its
storage, refresh, sign-out, the per-device key, and the `TokenProvider` implementation the `ever` brain uses.
`services/setup-brain`: the gateway's route and its request and response types shared with the client, the limit
model keyed on account and device, the 429 contract, and what the service may log.

**Out.** Where the gateway runs, which model serves it, and the daily budget's numbers (not decided here — the interface
carries them as data in every answer, so a change needs no Fire release). The brain that calls it (F07). Any
other use of an Ever account. The desktop app's system-browser hand-off (F16 calls this crate). Ever One's
contract (F19).

## 3. Decisions

### Signing in

**D-F08-1 — A public client, one narrow scope, no secret in the binary.** Fire is a public OAuth client: there is
no client secret anywhere in the released binary, the installers or the repository. The scope requested is
`fire:setup` and nothing else; a token that comes back with a wider scope is refused with a typed error, because
a wider scope would mean the user was asked to grant something Fire did not need. *Amended by D-F08-19:* with Ever
ID the request also carries `openid`, without which ZITADEL refuses an authorization request, so the set is
`openid fire:setup` and a token with anything beyond those two is refused; with Rauthy it stays `fire:setup` alone.
*Amended by D-F08-20:* Ever ID's set is `openid email offline_access`.

**D-F08-2 — Two flows, one state machine each.**

| Surface | Flow | Why |
|---|---|---|
| Desktop app, and `fire auth login --browser` | Authorization Code with PKCE (S256), the system browser, redirect to `http://127.0.0.1:<port>/callback` on a port the operating system picked | one click, no code to type |
| CLI, SSH, headless, and the fallback when no browser or no loopback port can be used | Device Authorization Grant: Fire shows a short user code and a verification address, and polls | works where there is no browser on the machine, and where the identity provider does not accept a loopback redirect |

The device grant is the **default** for `fire auth login`; `--browser` asks for the loopback flow and falls back
to the device grant with a stated reason when the browser cannot be opened, when no loopback port can be bound,
or when the provider's metadata does not advertise a loopback redirect.

**D-F08-3 — The loopback flow's details.** A fresh 32-byte verifier from the operating system's random source,
base64url without padding; the challenge is its SHA-256, base64url without padding, with `code_challenge_method
= S256`. A fresh 32-byte `state` likewise. The listener binds `127.0.0.1` on port 0 and keeps the port the system
gave; it takes exactly one answer, answers it with a small page that says sign-in is complete, and closes.
A callback whose `state` does not match byte for byte is refused without a token exchange and without echoing
anything from the request back into the page. A callback carrying an `error` is mapped to a typed error with the
provider's code and no further body. The listener's deadline is five minutes. *Amended by D-F08-22:* a request that is
not the answer does not end the wait.

**D-F08-4 — The device grant's details, and its one real risk.** Fire asks for a device code, shows the **user
code** and the verification address — complete and pre-filled where the provider gives a complete URI — and polls
the token endpoint at the interval the provider asked for. `authorization_pending` continues; `slow_down` adds
five seconds to the interval and continues; `access_denied`, `expired_token` and an unknown error stop with a
typed error. The code's life is whatever the provider says, five minutes by default.

The device grant is phishable: someone can start a flow elsewhere and talk a person into entering *their* code.
The mitigations are the ones the knowledge base's brain article names, and they are requirements here: the code
is shown **only inside Fire's own output**, never in a log, a journal, a file, an event stream, an error message
or a window title; the scope is narrow; the code expires quickly; and the account lists and can revoke Fire's
sessions. `fire auth login` prints the code to the terminal and to nowhere else.

**D-F08-5 — Where the endpoints come from.** The issuer is a build-time constant with an environment override
(`FIRE_AUTH_ISSUER`), and the endpoints — authorization, device authorization, token, revocation — are read from
the issuer's own metadata document, never assembled from guessed paths. The issuer must be `https` and must be
the exact host the build pins unless the override is set; a metadata document that points an endpoint at another
host is refused. A development build may point the override at a local provider; a released build refuses an
override that is not `https`, except for a loopback address. *Amended by D-F08-19:* the build pins one issuer per
provider, and the override replaces the chosen provider's.

**D-F08-6 — What is stored, and where.**

| Value | Where | Lifetime |
|---|---|---|
| refresh token | `fire-state`'s `SecretStore` under `auth.ever.refresh` (D-F08-20) | until sign-out or a refusal from the provider |
| access token | the process's memory only | until it expires |
| expiry, scope, subject; the issuer, provider and client id the session was made with (D-F08-19) | `config.json` under `auth` (no token, no claim beyond the subject's opaque identifier) | with the refresh token |
| device key | `SecretStore` under `auth.ever.device` (D-F08-20) | until sign-out |

The access token is **never written to disk**. Both tokens are registered with the redactor the moment they are
read, so their exact values are removed from everything the process writes afterwards. A headless Linux machine
with no secret service falls back to the state root's owner-only file store and **says so** in `fire auth
status`, because the user should know the token is a file rather than a keychain item.

**D-F08-7 — The device key.** A 32-byte random value created on first sign-in, kept in the secret store and sent
to the gateway as a header, so limits can be keyed on account *and* device without the account being able to
drive many machines through one budget. It is not the machine id, not derived from any hardware fact, and not
shared with anything but the gateway. Sign-out deletes it; the next sign-in creates a new one.

**D-F08-8 — Refresh and failure.** An access token is refreshed when it is within 60 seconds of expiry. The
refresh is a call of its own, `Session::ensure_fresh`, which the caller makes **before** a run or a brain call;
handing over the token (`bearer`) never blocks and never refreshes, because a network call hidden inside a
synchronous getter is a network call nothing looks like. A refresh that fails with `invalid_grant` deletes the
stored refresh token and reports `Auth`: the user signs in again. A refresh that fails for a network reason
reports `Unavailable` and leaves the stored token alone. Two calls in a row perform one refresh: the second finds
a fresh token and does nothing. Two calls *at the same instant* can still both start one; a single flight across
genuinely concurrent callers needs the server's runtime and is not built yet.

**D-F08-9 — Sign-out revokes, then deletes, and deletes either way.** `fire auth logout` asks the provider's
revocation endpoint to revoke the refresh token, then removes the refresh token, the device key and the `auth`
block from the settings — *also* when the revocation call fails or cannot be made at all, with the failure
reported. A sign-out that leaves a token on the disk because the network was down would be the wrong way round.

**D-F08-10 — Nothing in this crate prints a secret.** `SecretValue`'s debug output is `[redacted]` (F01) and the
token types wrap it; the crate's own `Debug` implementations show the kind and the expiry and never the value;
`fire auth status` prints whether a token exists, its scope, its expiry and which store holds it, and never any
part of it. The one exception is the device user code of D-F08-4, which is not a credential by itself and is
printed to the terminal for the person to read.

**D-F08-11 — The flows are tested against a recorded transport.** Both state machines, the PKCE computation, the
metadata reading, the polling, the refresh and the revocation are built and tested here against F07's recorded
transport; the loopback listener is a real socket on `127.0.0.1` because it must be, and its test binds a port and
drives it with a client in the same process. The outbound HTTPS calls go through the one workspace transport
(F07's Q-F07-3 and D-F07-28; D-F08-21). A build that hands in no transport has `fire auth login` report that this
build has no transport, with the same words `fire brain test` uses.

**D-F08-19 — Two identity providers, one switch: Ever ID by default, a second kept.** *Amends D-F08-1, D-F08-5
and D-F08-6; the second provider as D-F08-20 names it.* Fire signs in with **Ever ID**, the ZITADEL instance at
`https://auth.ever.co`, unless `FIRE_AUTH_PROVIDER=rauthy` picks Rauthy, with the public client `ever-fire`. The
switch takes `ever-id` (or `ever_id`) or `rauthy`, in any case; anything else is a
usage error from every `fire auth` command, never a silent fall back to the default. `FIRE_AUTH_ISSUER` still
replaces the issuer — `https://auth-stage.ever.co` for Ever ID's stage instance, say — and `FIRE_AUTH_CLIENT_ID`
replaces the client id. An empty value counts as unset. None of the three is a secret. This crate reads none of
them itself: the command line hands it a lookup.

| | Ever ID (`ever-id`, the default) | Rauthy (`rauthy`) |
|---|---|---|
| issuer | `https://auth.ever.co` | `https://auth.ever.co` by default (D-F08-20); `FIRE_AUTH_ISSUER` names the one that runs it |
| client id | Fire's native client per instance: `ever-fire-cli`, `402975707405224416`, at `auth.ever.co`; `ever-fire-cli-stage`, `402975626304161154`, at `auth-stage.ever.co`; at any other issuer `FIRE_AUTH_CLIENT_ID` | `ever-fire` |
| scope asked for, and the widest accepted | `openid email offline_access` (D-F08-20) | `fire:setup` |

ZITADEL assigns client identifiers itself, per instance: the build carries Fire's native client for
`https://auth.ever.co` and for the stage instance `https://auth-stage.ever.co`, and picks the one that matches the
issuer. At any other issuer, with Ever ID and no `FIRE_AUTH_CLIENT_ID`, `fire auth login` stops before any network
step with a usage error that names both ways on — `FIRE_AUTH_CLIENT_ID=<client id>` or
`FIRE_AUTH_PROVIDER=rauthy` — while `fire auth status` and `fire auth logout` work and name the provider, the
issuer and the client, or its absence.

The client id and the scope travel through every flow — device grant, loopback, code exchange, refresh,
revocation — as one value, never as a constant, and there is still nothing secret at either provider. The
settings block records the issuer, the provider and the client id a session was made with, and a refresh token
kept from one issuer, or from one client, is **never sent to another**, to renew or to revoke: `ensure_fresh`
answers `Auth` with "sign in again", `fire auth status` counts the session as not signed in and names where it
was made (`other_session`), and `fire auth logout` removes it without sending it anywhere. A block written before
the issuer was recorded belongs to no issuer. A machine holds one session, under one pair of secret names:
signing in with the other provider replaces it.

**D-F08-20 — The second provider is Rauthy, and nothing points at a host Ever does not run.** The second
provider is named for the open-source server it speaks to: provider `rauthy`, client `ever-fire`, scope
`fire:setup`, and its default issuer is Ever ID's, `https://auth.ever.co` — a ZITADEL instance, so whoever runs
Rauthy names theirs with `FIRE_AUTH_ISSUER`. Ever ID is the first provider and the default. The secret names are
`auth.ever.refresh` and `auth.ever.device`. Ever ID's scope is `openid email offline_access`, which answers
Q-F08-13: Fire keeps **only the refresh
token** on disk (D-F08-6), so without `offline_access` ZITADEL would give none and every new `fire` process would
be signed out the moment `fire auth login` ended. `email` lets the command say whose account it signed in to
(D-F08-21). ZITADEL has no scope for Fire's one permission and drops one it does not know; for Ever ID the
token's audience, Fire's own project, is that permission (the gateway checks it, D-F08-13). A token whose scope
reaches beyond the set is still refused.

**D-F08-21 — `fire auth login` signs in for real, and names the account.** *Amends D-F08-11.* The command hands
both flows Fire's one HTTPS client (F07 D-F07-28). The device grant shows the code and the address on standard
error, waits the provider's interval between polls (five seconds more on `slow_down`) and stops at the code's
expiry; `--browser` opens the authorization address — or prints it when no browser opens — and waits
five minutes for the loopback callback. Then one more call: the issuer's `userinfo_endpoint` (read from the
metadata and held to the issuer's host, like every endpoint) with the new access token, for the account's
subject and e-mail address. The subject is kept with the session, as before; the e-mail address is printed once
— `signed in to Ever ID at https://auth.ever.co as <email> (account <subject>)` — and kept nowhere. Only then is
the session written: a sign-in that fails at any step leaves nothing behind, and a state root that does not exist
yet is created first, as `fire state init` would. Inside `fire serve`, `POST /fire/v1/auth/device` runs the same
function under the server's lock and puts the code on the operation's `progress` (F12), not on a terminal.
`fire auth logout` revokes at the issuer when its metadata can be read, and removes the session either way
(D-F08-9).

**D-F08-22 — Only the answer ends the wait for the browser.** *Amends D-F08-3.* A browser opens connections it
sends nothing on, asks for an icon, or comes back from an older sign-in page; other programs of the machine look at
ports. None of that is the answer, so the listener goes on until the callback with its own `state` came or the five
minutes are over. Each connection has five seconds for its request, all together, and at most 64 KiB of it are read. A
request for another address is answered 404 and a callback with another `state` 400, both with a page that says which
sign-in Fire waits for. Nothing is exchanged for either. When the time is over, a callback with another `state` is the
reason that is given, if there was one.

### The hosted gateway

**D-F08-12 — One route, OpenAI-compatible.** The gateway serves `POST /v1/chat/completions` with the subset of
that request shape Fire sends (model, messages, response format or tool definitions, stream, max tokens), and
answers with the same shape, streaming as server-sent events when asked. It is compatible on purpose: Fire's
`ever` brain is the same adapter as the `byok` compatible one, pointed at a different address with a different
token, so the gateway cannot drift away from what a provider does. The gateway does not define actions, does not
know what a slot is, and never sees Fire's state root.

**D-F08-13 — Authentication and identity on the wire.** `Authorization: Bearer <Ever access token>` and
`X-Fire-Device: <device key>`. The gateway resolves the token to an account subject, and keys every limit on the
pair (subject, device key). A missing or invalid token is `401`; a token whose scope is not `fire:setup` is
`403`; a missing device key is `400`. No other identity is accepted, and in particular there is no API key the
user could paste: the free brain exists because somebody is signed in.

**D-F08-14 — The limit model.** Four budgets, each evaluated per account and per device, and all four carried as
data in the answer so a change needs no Fire release:

| Budget | Keyed on | Proposed value |
|---|---|---|
| requests per minute | account, and device | 60 per account, 20 per device |
| tokens per day | account | enough for three full setup runs |
| runs per day | account | 3 |
| concurrent streams | device | 1 |

A request is admitted or refused **before** any token is spent against the model, so a refusal never leaves a
half-answered call or a charge. The limiter is a steady-rate bucket per key with its own window; the day
boundaries are UTC.

**D-F08-15 — The 429 contract Fire relies on.** When a budget is spent the gateway answers `429` with:

- `Retry-After: <seconds>` — always present, always a whole number of seconds, never zero;
- `RateLimit-Policy` and `RateLimit` in the shape of the IETF draft the knowledge base cites, naming which of the
  four budgets ran out and what it is;
- a JSON body `{ "error": { "type": "rate_limited", "budget": "<name>", "retry_after_s": n, "resets_at": "<RFC
  3339>" } }`.

Fire reads `Retry-After` first and the body second, and needs neither to be perfect: a `429` with nothing
readable is still `RateLimited` with a one-minute default. What Fire **does** rely on is that a `429` is cheap,
honest and never silently truncates an answer — the run pauses in `PAUSED_BRAIN`, the state is on disk, and the
user is offered their own key, a local brain, or later. A setup never fails because the free brain ran out.

**D-F08-16 — What the gateway may log.** One record per request, holding: a timestamp, a salted hash of the
account subject, a salted hash of the device key, the model, the status, the latency, the prompt and completion
token counts, and which budget refused it when one did. **Never** the messages, the system prompt, the tool
definitions, the machine summary, the knowledge-base snippets, the response text, an IP address beyond what the
transport layer needs for the request itself, or any header but the ones named here. The record is what a
capacity decision and a fairness complaint need and nothing more, and the service's own tests assert that a
request body never reaches the log record.

**D-F08-17 — The reference implementation's shape.** `services/setup-brain` is a library crate in this workspace
holding the contract types shared with the client, the limiter, the budget decision and the log record, all pure
and tested. It links no web framework, because the released binary's dependency rules apply to the whole
workspace's lockfile and because the valuable part — which request is admitted, which is refused, with what delay,
and what is written down — is pure logic. The HTTP wiring, the upstream model client and the deployment are not
built; they wait for where the gateway runs and which model serves it to be decided. The service is never shipped in a Fire bundle.

**D-F08-18 — The gateway holds no Fire knowledge.** It does not read the knowledge base, does not know the action
schema, does not validate actions and never rewrites a request. Fire validates every answer itself (F07,
D-F07-6), and a gateway that "helped" would be a second place where a decision could be made.

## 4. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Opening the browser | the shell's default open verb, through the standard library's process API with no shell | `xdg-open` when present, otherwise the device grant with a stated reason | the `open` command |
| No browser (SSH, server, container) | the device grant | the device grant | the device grant |
| Loopback listener | `127.0.0.1` port 0, one connection, five-minute deadline | same | same |
| Refresh token store | the credential store once it is built (F01 D-F01-22), and the owner-only file store before that | the secret service once it is built, and the owner-only file store before that; `fire auth status` says which | the keychain once it is built, and the owner-only file store before that |
| Device key | with the refresh token, in the same store | same | same |

Nothing differs between x86-64 and ARM64.

**Not on a platform, on purpose:** the loopback flow is not the default anywhere, including the desktop, until
the identity provider is confirmed to accept a loopback redirect (the architecture records that as unverified).
The device grant is the path that always works, so it is the default and the fallback on all three systems.

## 5. Acceptance criteria

- **A-F08-1** The device grant's state machine, driven by recorded responses, handles `authorization_pending`,
  `slow_down` (the interval grows by five seconds), `access_denied`, `expired_token`, a successful token and a
  malformed answer, each to its typed outcome, and polls no faster than the provider asked.
- **A-F08-2** The PKCE verifier is 43 to 128 characters of the unreserved set, the challenge is the verifier's
  SHA-256 in base64url with no padding, and both change on every call. A known verifier produces the known
  challenge of the RFC's test vector.
- **A-F08-3** The loopback listener binds a port, takes one answer, answers it, and returns the code; a
  callback with a wrong `state` is refused with no token exchange; a callback with an `error` parameter maps to a
  typed error; a connection after the answer is not served.
- **A-F08-4** The scope that comes back is checked: a token with a wider scope than `fire:setup` is refused.
- **A-F08-5** Two `ensure_fresh` calls in a row make one request to the token endpoint; `invalid_grant` reports
  `Auth` and the stored token is removed by the caller; a session with no refresh token at all reports
  `NotSignedIn` without a request.
- **A-F08-6** Sign-out removes the refresh token, the device key and the settings block, **also** when the
  revocation call fails, and reports the failure.
- **A-F08-7** No token, no code and no secret appears in any file the crate writes, in any `Debug` output, or in
  any error message. The test writes a journal record after a signed-in call and searches it for the token's
  exact bytes and for the device key's.
- **A-F08-8** `fire auth status --json` reports `signed_in`, `scope`, `expires_at`, `store` (`keychain` or
  `file`) and `device_key: present|absent`, and no part of any value. `fire auth login` without a transport exits
  with the brain-unavailable code and a message naming the missing transport. `fire auth logout` on a machine
  that is not signed in succeeds and says so. *Amended by D-F08-19:* it also reports `provider`, `issuer`,
  `client_id` and `other_session`; with Ever ID and no client id, `fire auth login` exits with the usage code
  before it reaches the transport.
- **A-F08-9** The gateway's limiter admits up to the per-minute budget and then refuses with the budget's name
  and a whole-second delay; the day budgets reset at the UTC boundary; a refusal is decided before any upstream
  call is made (asserted by the upstream being a double that records every call).
- **A-F08-10** A `429` built by the service is parsed by Fire's adapter into `RateLimited { retry_after }`, from
  the header when it is present and from the body when it is not; a `429` with neither becomes a one-minute
  default; none of them fails the run.
- **A-F08-11** The service's log record holds exactly the fields of D-F08-16; a test feeds a request whose
  messages carry a distinctive string and asserts the string is in no field of the record.
- **A-F08-12** The contract types round-trip through JSON and the client's adapter and the service agree on them
  in a test that uses both sides.
- **A-F08-13** `cargo test --workspace` passes on Windows and Linux with no network access; the only socket any
  test opens is the loopback listener's.
- **A-F08-14** The switch: unset is Ever ID at `https://auth.ever.co` with the build's client there; `rauthy` is
  Rauthy at `https://auth.ever.co` with `ever-fire` and `fire:setup` (D-F08-20); an unknown value, an issuer that is not `https` and
  a client id that is not one visible word are refused; each override replaces only its own part. Tested
  without touching the process's environment, and end to end through `fire auth`.
- **A-F08-15** Every request of both flows, the exchange, the refresh and the revocation carries the chosen
  client's id and scope; with Ever ID the device request and the authorization address ask for
  `openid email offline_access`, and a token with a scope beyond it is refused.
- **A-F08-16** A refresh token kept from one issuer or client is not sent to another: `ensure_fresh` and
  `sign_out` make no request and say why, `status` reports `signed_in: false` and `other_session`; a block with
  no recorded issuer belongs to none.
- **A-F08-17** (D-F08-21) The device grant shows the code once, waits the interval and grows it on `slow_down`,
  and ends on tokens or on the provider's refusal; the browser flow opens the address, takes the callback and
  exchanges the code with the redirect it was issued for; `userinfo` is asked with the bearer and its answer
  without a subject is refused. Against the recorded transport. A login at an issuer that does not answer exits
  30 and keeps nothing.
- **A-F08-19** (D-F08-22) The request is read when it comes a moment after its connection, in two pieces. Connections
  that send nothing, no request, more than is read, or never finish, a request for an icon and a callback with another
  `state` do not end the wait: the callback that follows them does, and its code is returned.
- **A-F08-18** (D-F08-21) Against the real Ever ID: `fire auth login` with nothing set signs a test
  account in, `fire auth status` then shows `signed in: yes` and the account's subject, and `fire auth logout`
  revokes and removes it. Proven by hand with a test account, never in CI.

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F08-1** | Where does the gateway run and which model serves it? | Not decided here. The interface, the limits and the 429 contract are written so the answer changes nothing in Fire: the model name comes back in the answer, and the budgets come back as data. The reference implementation is a library; the deployment is not built. |
| **Q-F08-2** | F15's outline named `fire signin` and `fire signout`. | `fire auth login\|logout\|status`, with `signin` and `signout` kept as hidden aliases so the outline's words still work. One noun with verbs under it matches `fire state` and leaves room for `fire auth whoami` later. |
| **Q-F08-3** | Which flow is the default? | The device grant, on every surface including the desktop, until the identity provider is confirmed to accept a loopback redirect. `--browser` asks for the loopback flow and falls back with a stated reason. |
| **Q-F08-4** | Is the access token ever written to disk, for example to survive a restart? | No. It lives in memory and is refreshed; a restart costs one refresh call. A token on disk is a token in a backup. |
| **Q-F08-5** | Where is the device key stored, and is it the machine id? | In the secret store, and no. A random value, created at first sign-in and deleted at sign-out, so revoking a device tells nobody anything about the machine. |
| **Q-F08-6** | What does Fire do when the refresh token is in the file store rather than a keychain? | It works, and `fire auth status` says `store: file` so the user knows. Refusing to sign in on a headless Linux machine would remove the only brain some servers can reach. |
| **Q-F08-7** | Does the gateway stream? | Yes, as server-sent events, because the same adapter streams for display and loop detection (F07, D-F07-9). One concurrent stream per device. |
| **Q-F08-8** | Does the gateway validate the action schema it is asked to enforce? | No (D-F08-18). It passes the request to the model and the answer back. Fire validates. |
| **Q-F08-9** | What if the user is signed in but has no network? | `Unavailable`, not `Auth`. The two are different buttons in the setup view: "try again later" and "sign in again". |
| **Q-F08-10** | Does signing in do anything else with the Ever account? | No. One scope, one gateway. Attaching a machine to Ever One is F19 and a separate decision by the user. |
| **Q-F08-11** | How does the desktop app sign in (F16)? | It calls this crate; the browser is opened by the same code path. Nothing about the flows is duplicated in the Tauri shell. |
| **Q-F08-12** | What happens to an in-flight run when a token expires mid-run? | The refresh of D-F08-8 happens inside the call. If it fails, the call is `Auth`, the run pauses in `PAUSED_BRAIN` like a rate limit, and the user can sign in and continue — the state is on disk either way. |
| **Q-F08-13** | Does Ever ID give Fire a refresh token? ZITADEL returns one only when `offline_access` is asked for and the application has the refresh-token grant. | **Answered (D-F08-20): yes.** Fire asks for `offline_access` and its native client has the refresh-token grant, because the refresh token is the only thing Fire keeps on disk. |

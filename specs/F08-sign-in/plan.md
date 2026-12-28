# F08 — plan

How [spec.md](spec.md) is built. Two units: a client crate and a service library, with the contract types shared
through the client crate so the two sides cannot drift.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-auth` | `fire-types`, `fire-state`, `fire-brain` | `serde`, `serde_json`, `thiserror`, `getrandom` (verifier, state, device key), `sha2` (the PKCE challenge) |
| `setup-brain` (`services/setup-brain`) | `fire-types`, `fire-brain` | `serde`, `serde_json`, `thiserror` |

`fire-auth` depends on `fire-brain` for one thing only — the transport trait and its recorded implementation —
so there is one transport abstraction in the workspace and no cycle: the `ever` brain reads a `TokenProvider`
that `fire-brain` declares and `fire-auth` implements. No HTTP client, no TLS, no web framework, no C library.

## `fire-auth` modules

| Module | Contents |
|---|---|
| `lib.rs` | the crate's rules and re-exports |
| `error` | `AuthError`: `Pending`, `Denied`, `Expired`, `Unavailable`, `Invalid`, `Auth`, `NoTransport`, `State` |
| `issuer` | `Issuer`, the metadata document, the `https` and same-host rules, the environment override |
| `pkce` | `Verifier`, `Challenge`, base64url without padding, the unreserved-set check |
| `device` | the device grant's state machine: `DeviceFlow::begin`, `poll`, the interval rules, `UserCode` |
| `loopback` | the authorization-code flow: the listener, the one-shot accept, the `state` check, the callback page |
| `token` | `TokenSet`, `StoredAuth`, refresh with its single-flight rule, the scope check |
| `store` | the refresh token, the device key and the settings block through `fire-state` |
| `device_key` | creation, reading, deletion |
| `flow` | the two sign-ins from start to finish and the `userinfo` call after them (D-F08-21) |
| `provider` | which identity provider Fire signs in with (D-F08-19): `Provider` (Ever ID, Rauthy), `Client` (the public client id and its scope), `AuthConfig` (the switch and the two overrides, read through a lookup). The `TokenProvider` the `ever` brain uses is `session::Session` |
| `session` | the one object the CLI and the desktop app drive: `login`, `logout`, `status` |

## `setup-brain` modules

| Module | Contents |
|---|---|
| `contract` | the request and response types of `POST /v1/chat/completions`, the error body, the rate-limit headers, the budget names |
| `limits` | `Budgets`, `Limiter`, `Key { subject, device }`, `Decision { Admit, Refuse { budget, retry_after_s, resets_at } }` |
| `log` | `RequestRecord`: the only fields D-F08-16 allows, with a constructor that cannot be given a body |
| `gateway` | `Gateway::handle`: the pure decision over a request — authenticate, resolve limits, admit or refuse — with the upstream behind a trait |

The service depends on the client crate, never the other way round, and its tests drive **Fire's own adapter**
over the service's own types in both directions: the client reads a `ChatResponse` the service built, and the
service reads a request the client built (A-F08-12). That is stronger than sharing a definition — it proves the
two agree on the wire, not on a `struct`.

## The types

- **`StoredAuth`** (in `config.json` under `auth`): `subject`, `scope`, `expires_at`, `store`, `signed_in_at`.
  No token, no claim beyond the subject's opaque identifier.
- **`TokenSet`**: `access: SecretValue` (memory only), `refresh: SecretValue` (the secret store), `expires_at`,
  `scope`, `subject`.
- **`DeviceFlow`**: `device_code: SecretValue`, `user_code: String`, `verification_uri`,
  `verification_uri_complete?`, `interval: Duration`, `expires_at`.
- **`Budgets`**: `requests_per_minute { account, device }`, `tokens_per_day { account }`,
  `runs_per_day { account }`, `concurrent_streams { device }`. Values are the service's configuration, carried
  back in every answer, so Fire never has them in code.
- **`RequestRecord`**: `at`, `subject_hash`, `device_hash`, `model`, `status`, `latency_ms`, `prompt_tokens`,
  `completion_tokens`, `refused_budget?`.

## Phases

1. **The pieces with no network.** `pkce`, `issuer`, `error`, `token`'s shapes, `device_key`, `store`.
2. **The two state machines.** `device` and `loopback`, against the recorded transport and a real loopback
   socket.
3. **Keeping a session.** `token`'s refresh, `store`, `provider`, `session`, sign-out.
4. **The gateway.** `contract`, `limits`, `log`, `gateway`, with the upstream behind a trait and a double that
   records every call.
5. **The surface.** `fire auth login|logout|status`, the documentation page.

## Tests

- `crates/fire-auth/tests/fixtures/` — recorded provider responses: the metadata document, a device
  authorization answer, the pending / slow-down / denied / expired / success sequence, a token refresh, an
  `invalid_grant`, a revocation, and a 500.
- The loopback test binds `127.0.0.1:0` and drives it from the same process; it is the only socket in the
  workspace's tests.
- The service's tests drive the limiter over a controlled clock, so the per-minute and per-day boundaries are
  exercised without waiting.
- No test holds a real token, a real code or a real key; every value in a fixture is obviously fake and short.

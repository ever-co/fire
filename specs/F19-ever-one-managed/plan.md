# F19 — plan

How [spec.md](spec.md) is built in M8. No new crate ships: the attachment is a document and a few routes, so it
lives in the crates that already own documents, routes and commands. One new workspace member is added for tests
only, the fake controller.

## Where each piece goes

| Where | What | Spec |
|---|---|---|
| `crates/fire-types/src/attachment.rs` (F01's types, first) | `Attachment`, `AttachmentRequest`, `AttachmentChange`, `ControllerPolicy`, `ListenExtra`, `AttachmentView`, `EffectivePolicy` and `effective_policy`, `Attached`, `ControllerToken`, `AttachmentLogLine`; `AttachmentId` (`att_`); the schemas | D-F19-2 … D-F19-4, §6, `AR-F01-F19-1` |
| `crates/fire-types` (`run.rs`, `plan.rs`, `install.rs`) | `RunPolicy` and `Approval` fields; `InstallRecord.machine_key` | `AR-F01-F19-3`, `AR-F01-F19-4` |
| `crates/fire-state` | `attachment.json`, `attachments.jsonl`, the machine key's two halves, the `fire_ctl_` prefix in the redactor | `AR-F01-F19-2`, `AR-F01-F19-3` |
| `crates/fire-agent` | `approve_by_policy`; `--reboot delegate` handed to the executor as the hook kind `service`; `restart_by` on `waiting_reboot` | D-F19-11, D-F19-16, `AR-F09-F19-1`, `AR-F09-F19-2` |
| `crates/fire-recipe` | the hook kind `service` in `Waiting` | `AR-F04-F19-1` |
| `crates/fire-server/src/attachment.rs` | the five routes as `Host` commands, the view, the `attachment` event | D-F19-7, D-F19-8 |
| `crates/fire-server/src/http/auth.rs` | the controller token kind: digest from the attachment, constant-time compare, the routes it is not accepted on | D-F19-5, D-F19-6, `AR-F12-F19-1` |
| `crates/fire-server/src/extra.rs` | the second listener: TLS, its checks, its limits, the router mounted on it | D-F19-22, D-F19-23, `AR-F12-F19-3` |
| `crates/fire-server/src/tls.rs` | the certificate made from the machine key at each open; the public-key digest | D-F19-23 |
| `crates/fire-cli/src/commands/attach.rs` | `fire attach`, `fire attachment`, `fire detach`, the consent prompt, the token file | D-F19-10, D-F19-27 |
| `crates/fire-cli/src/commands/setup.rs` | `--headless`, `--idempotency-key`, `--reboot delegate`, the effective policy as the default of each choice | D-F19-14 … D-F19-17 |
| `crates/fire-cli/src/commands/serve/host.rs` | carrying a `hook: service` run at start; detaching in D-F19-26's order | D-F19-16, D-F19-26, `AR-F12-F19-4` |
| `crates/fire-cli` (F17's `install`, `update`, `uninstall`) | the three install flags; the managed update gate; detach at uninstall | D-F19-18, D-F19-20, D-F19-28 |
| `crates/fire-update` (F17's `ServiceManager`) | the system service as the administrator account | D-F19-35 |
| `crates/fire-engines` (F10's launcher) | an engine started under an account of its own in system scope | Q-F19-9, D-F19-59 |
| `tests/controller` (`fire-fake-controller`, `publish = false`) | the HTTP client, the pinning verifier, the scenarios FC-1 … FC-12 | D-F19-30 |
| `crates/fire-cli/tests/independence.rs` | the dependency-graph and vocabulary tests | D-F19-29 |
| `docs/managed-mode.md`, `docs/with-ever-one.md`, `docs/cli.md`, `docs/local-api.md`, `docs/reason-codes.md`, `docs/privacy.md` | the pages | D-F19-32 |

## Third-party crates

| Crate | Why | Licence |
|---|---|---|
| `rustls` (already linked by `fire-net`) | the extra listener's TLS 1.3 server, with the `ring` provider the workspace already uses | Apache-2.0 / ISC / MIT |
| `rcgen` (new, `default-features = false`, the `ring` feature) | making the self-signed certificate from the Ed25519 machine key; writing X.509 by hand would be the riskier choice | MIT / Apache-2.0 |
| `ed25519-dalek` (already in the workspace) | the machine key | BSD-3-Clause |

`fire-server` still links nothing that opens an outbound connection or starts a process (D-F12-1): a TLS server and
a certificate writer do neither. The fake controller links `rustls` as a client with its own verifier and never
`fire-net`, so the pin it checks is its own code's.

## Order of work

Each step is one change into `develop`, with its tests first.

1. **Types first** (under F01): the attachment's types and schemas, the id prefix, `effective_policy`,
   `RunPolicy` and `Approval` fields, `InstallRecord.machine_key`. Nothing reads them yet.
2. **The attachment on disk and on the command line**: `fire-state`'s two files and the machine key; `fire attach`,
   `fire attachment`, `fire detach` in one-shot mode; the controller token and its file.
3. **The routes** (needs M5's `Host` built, F12 §9): the controller token kind, the five routes, the view, the
   event, `api_features`; the commands become clients of a running server.
4. **The policy in a run**: `approve_by_policy`, `--headless`, `--idempotency-key`, licences from the policy,
   `--reboot delegate` with the hook kind `service`, the server carrying such a run at start.
5. **The extra listener**: TLS with the machine key, the address rules, the checks, the router on a second socket.
6. **The external brain** and **sharing under the policy**.
7. **Managed updates and the installer flags** — after F17's M7 part.
8. **The fake controller and the independence tests**: the twelve scenarios, each marked with what it still waits
   for until that is built.
9. **The docs, the Ever One amendment list, the exit demo** (with F20's demo script).

Steps 2 and 5 do not wait for M5 or M7; steps 3, 4 and 7 do. The fake controller's crate and its first scenarios
(FC-1 on the files, FC-2) come with step 2 so every later step adds its scenario in the same change.

## Risks

| Risk | What is done about it |
|---|---|
| M5's writing routes (F12 §9) or F17's and F18's M7 parts change shape while they are built, before M8 is | this spec names their decisions, not their code; the step that needs one waits for it, and the request lists (§9) are what each spec checks against |
| Two specs claim the same reason or route name | reasons are added to `docs/reason-codes.md` with the change that first returns them; `conflict` (47) is F12's (D-F12-70) |
| The system service runs as the administrator account (D-F19-35) | the server writes only through the `Host` and starts programs only through the launcher; engines confined (F10 §10.3); engines under their own account (Q-F19-9, D-F19-59) |
| An Ed25519 certificate a controller's client cannot use | TLS 1.3 clients in common use support it; Q-F19-5 holds the fallback (a second key, additive) |
| `rcgen` brings more crates than expected | `cargo-deny` gates their licences; the dependency is behind `fire-server` alone; if it cannot be held to the `ring` provider, the step writes the one fixed certificate shape itself, with a test against `rustls`'s own parser |
| The extra listener meets a firewall question on a developer's machine | the tests bind only `127.0.0.2`, which no firewall asks about on Windows or Linux; nothing binds a real interface in the tests |
| System scope, the service and a real restart cannot run in the tests | FC-1 and FC-4 run as root in the pipeline's Linux container with the operating system's stand-in; the real proof waits for a test machine |
| A person and a controller disagree about a setting | D-F19-6 and D-F19-19 make it visible rather than locked: every change is logged and sent as an event |

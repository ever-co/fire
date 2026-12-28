# F19 — Ever One integration and managed mode

**Status:** M8, built in the order and with the decisions of §10, which also names what is not built yet. It
stands on pieces other milestones build: the elevated steps, restarts, `--max-class`, `--reboot`, `--resume`,
system scope and the helper started without a prompt are M4's (F04 §11, F09 §12, F15 D-F15-27 … D-F15-30); the
writing routes, idempotency keys and the server that carries a run are M5's (F12 §9); the dashboard and the desktop
shell (F14, F16), the one-line installer, the service, the updater and the telemetry feeds (F17 §9, F18) are M7's;
the system-scope service is F17 §9.9 with §10.1 here. Where this spec needs one of them it names it, and what it
asks of each is in §9.

**Owns:** the attachment and the managed policy — their routes and the controller token in `crates/fire-server`,
their commands and flags in `crates/fire-cli` — the extra listener of an attached machine, and the fake controller
in `tests/controller`. The shared types go in first, under F01 (`AR-F01-F19-1`).
**Depends on:** F04 and F09 (the approval, the wait for a restart), F12, F15, F17, F18; F07 for the external
brain; F11 for the data plane on the extra listener.

*Numbers.* Besides decisions, acceptance criteria and questions: threats C1 … C15, the fake controller's
scenarios FC-1 … FC-12, and requests `AR-<spec>-F19-n`. No exit code is claimed (D-F19-31).

## 1. Why

A **controller** — Ever One first, but any program that looks after machines — runs Fire unattended. It installs
Fire for the whole machine, lets it carry out a driver install without a click, restarts the machine when its own
schedule allows, applies Fire's updates when it chooses, reads health and usage, and sends work to the endpoint.

Fire has to allow all of that without becoming a part of any controller. The design fixes three rules
(architecture §18):

1. **One public surface.** A controller uses the command line and the local API that a person, the dashboard and a
   script use. There is no private hook.
2. **Fire contacts nobody.** The controller's own agent on the machine talks to Fire on the loopback address and
   carries what it learns to wherever it reports. Fire opens no connection to a controller, holds no credential of
   one, and speaks none of its protocols.
3. **Managed mode is a set of generic settings**, each usable without any controller, and a fake controller in the
   test suite proves every one of them.

What makes this spec more than a list of flags is **authority**. A controller is a second party with an
administrator's reach into a machine that may be a person's own computer. So the spec says who may do what, what
the person sees and agrees to, what the controller can never ask for (anything outside a reviewed recipe), and how
the person takes the machine back.

## 2. Scope

**In.** The attachment: its document, its routes, its commands, its log. The controller token. The effective
policy — risky steps, restarts, updates, licences, sharing — and what each does in a run. `--headless` and an
idempotency key on `fire setup`. A restart the controller makes (`delegate`) and carrying the run on after it.
Managed updates: who may apply a release. The flags a controller passes to F17's installer. The external brain. An
extra listening address for the data plane, with TLS. Detaching. The fake controller and the tests that keep Fire
free of any controller. The docs page for controllers.

**Out, always.** Any Ever One code, protocol or vocabulary. How a controller reaches the machine, enrols it,
schedules work, bills it or reports it. The controller's agent. The updater's own mechanism (F17), the metrics and
the telemetry feed themselves (F18), the endpoint's routes (F11).

**Not in M8, on purpose:**

| Not built | Why | Comes with |
|---|---|---|
| Several controllers at once | two parties setting one policy need an arbitration rule nobody has asked for; one attachment is one answer | when a second controller kind exists |
| A lease or heartbeat that ends an attachment on its own | Fire never contacts the controller (rule 2), so it cannot tell a quiet controller from a gone one; an attachment ends when someone detaches (D-F19-1) | — |
| A controller's artifact mirror | a download source belongs to the store (F05) and its host rules; the policy can gain it additively | F05, after M8 |
| A controller pushing a knowledge base or choosing its channel | the knowledge base stays signed and fetched by Fire (F03); the channel is a setting of `fire kb` | — |
| Pairing machines (`/fire/v1/peers`) | v1 is one machine; the name is reserved (F20, PAIR-4) | after v1 |
| A control plane on any address but loopback | the extra listener serves the data plane only (D-F19-22) | — |

## 3. The threat model

Written before the code, as F12 §3 is. Each line is a way managed mode could give someone more than was agreed.
Every control has a decision and a test (§7).

| # | The threat | The control | Decision | Refusal |
|---|---|---|---|---|
| C1 | A program running as the person attaches the machine to a controller of its choosing | Attaching needs the admin token — that program is the person, as far as Fire can tell (F12 §3). In a terminal `fire attach` asks the person. The attachment is shown in `fire status`, `/status`, the dashboard and the desktop shell, always, and `fire detach` ends it | D-F19-6, D-F19-27 | — |
| C2 | The controller token is stolen and used from another machine | The control plane listens on loopback only; the extra listener has no control plane | D-F19-22 | — |
| C3 | The controller token leaks through output or files | Shown once, or written only into the file the controller names (created new, owner-only); only its SHA-256 is kept; the redactor knows its prefix | D-F19-5 | — |
| C4 | A controller asks for an older, vulnerable Fire | Anti-rollback holds for the controller as for the updater: a sequence below the channel's floor is refused, and a downgrade needs a person at a terminal | D-F19-18 | 25 `RELEASE_ROLLBACK` (F17) |
| C5 | A controller asks for an unreviewed change to the machine | It cannot name one: the policy approves the action list of a plan made from signed recipes, and the helper verifies each action again (F04 D-F04-75). There is no free shell | D-F19-11 | `16 approval_needed` |
| C6 | A machine on the network reaches the extra listener | Data plane only, TLS 1.3, a data-plane key on every request, the `Host` check, no browser requests, a private address only | D-F19-22, D-F19-23 | 401, 403 |
| C7 | Someone impersonates the extra listener to the controller's consumers | The certificate's key is the machine key; its digest is read by the controller over loopback and pinned | D-F19-23 | — |
| C8 | "Automatic" on a person's own computer elevates without the person | In user scope every elevated action still meets the system's own prompt; silent elevation happens only in system scope, where installing Fire at all needed an administrator | D-F19-12 | `17 elevation_needed` |
| C9 | Prompts or answers reach the controller | The controller pulls counts, timings and resource use only (F18); nothing is pushed | D-F19-24 | — |
| C10 | A detached controller keeps access | Detaching removes the token's digest at once, revokes every data-plane key made with that token and closes the extra listener | D-F19-26 | 401 |
| C11 | Labels carry personal data or secrets into places they should not go | Labels are opaque, size-limited, served only to token holders, and never put into a shared result row | D-F19-3, D-F19-24 | `BODY_INVALID` |
| C12 | The page (a browser session) is used to attach the machine or change its policy | A session can read the attachment and nothing more: the attachment's writing routes do not accept a session | D-F19-6 | the one 401 (D-F12-11) |
| C13 | A person and a controller fight over a setting or an update | A setting the controller holds is marked managed and refused elsewhere; a managed update needs the controller's token; the person changes the policy or detaches, both recorded and announced | D-F19-6, D-F19-18, D-F19-19 | 409 `SETTING_MANAGED`, `UPDATES_MANAGED` |
| C14 | Fire grows a dependency on one controller | A test over the resolved dependency graph and one over every published schema and the OpenAPI document | D-F19-29 | — |
| C15 | The system-scope service runs with administrator rights, so a flaw in it is an administrator's flaw | It writes only through the `Host` (D-F12-57), starts programs only through the one launcher (F10), keeps engines confined (F10 §10.3), serves the control plane on loopback only; engines under an account of their own on Linux and macOS (D-F19-62), on Windows designed and owed (D-F19-65) | D-F19-35, D-F19-62 | — |

**What this does not defend against, said plainly.** A controller is given an administrator's reach on purpose:
in system scope it is root or an administrator already and can do anything to the machine without Fire. Fire's
promise is narrower — that *through Fire* it can only carry out reviewed recipes, cannot downgrade Fire, and
cannot read what Fire never records. In user scope the person owns the state root's files and can edit
`attachment.json` by hand; Fire reads what is there. The controller's authority over a person's computer rests on
the person's consent, not on a lock the person cannot open.

## 4. Decisions

### 4.1 The attachment

**D-F19-1 — Managed mode is settings, and Fire contacts no controller.** "Attached" means one document exists in
the state root, `attachment.json`. It names a controller, holds its labels and its policy, and the digest of its
token. Nothing else changes about Fire: the same commands, the same routes, the same files. Fire opens no
connection because of it, keeps no lease and sends no heartbeat; an attachment ends when the controller or the
person detaches it. *Reason:* rule 2 of §1, and a controller that is uninstalled must leave a working Fire behind
(architecture §18, "uninstalling the agent leaves Fire running").

**D-F19-2 — The attachment document** (`attachment.json`, owner-only, written atomically through `fire-state`;
type `Attachment` in `fire-types`, `AR-F01-F19-1`).

| Field | Meaning |
|---|---|
| `schema_version` | `1` |
| `attachment_id` | `att_<ULID>`, new at every attach (a new id prefix, `AR-F01-F19-1`) |
| `machine_id` | the root's own |
| `controller` | `{ "name" }` — 1 to 64 printable characters, shown to the person, never interpreted |
| `labels` | the controller's own words, D-F19-3 |
| `policy` | D-F19-4: `risky_steps?`, `reboot?`, `updates?`, `licences?`, `share_results?` — each absent means "the person's setting applies" |
| `telemetry_to_controller` | `true` (default) or `false`, D-F19-24 |
| `listen_extra?` | `{ "address", "port", "hostnames": [] }`, D-F19-22 |
| `controller_token_sha256` | the SHA-256 of the controller token, hexadecimal. Never the token |
| `attached_at`, `changed_at` | moments |
| `changed_by` | `admin` or `controller`: which token made the last change |
| `revision` | `1` at attach, one more at each change |

The document keeps fields it does not know, as `config.json` does (D-F01-6). There is at most one.

**D-F19-3 — Labels are opaque.** A map of at most 32 entries. A key is 1 to 63 characters of `a-z 0-9 . _ / -`,
beginning and ending with a letter or digit; a value is 0 to 256 characters of printable text with no control
character; the whole map is at most 4 KiB. Fire stores them, serves them to the holders of a token, writes them
into the attachment log, and does nothing else with them: no rule reads a label, and a label never enters a plan, a
benchmark record, a shared result row, a log line or the knowledge base. *Reason:* a controller keeps its own
vocabulary there — "which site", "which pool", its own ids — so that none of it becomes Fire's (rule 1 of §1,
architecture §18, principle 4). The docs page says labels are not a place for secrets.

**D-F19-4 — The effective policy is one function, and the person's settings are never overwritten.**
`config.json` keeps the person's own policy (`policy.risky_steps`, `policy.reboot`, `updates.mode`,
`sharing.results`, as F01 defines them). The attachment's `policy` holds the controller's. One pure function,
`fire_types::effective_policy(&Config, Option<&Attachment>) -> EffectivePolicy`, gives the policy in force:

| Part | Values | Without an attachment, or where the attachment leaves it out | With the attachment's value |
|---|---|---|---|
| `risky_steps` | `ask`, `auto` | `config.policy.risky_steps` (user scope `ask`, system scope `auto`: `Config::for_scope`) | the attachment's |
| `reboot` | `ask`, `self`, `delegate` | `config.policy.reboot` | the attachment's |
| `updates` | `ask`, `auto_patch`, `managed` | `config.updates.mode` | `managed` when the attachment says `managed`; the person's mode when it says `self` |
| `licences` | `{ accept, restrictions[] }` | `{ accept: false, restrictions: [] }`: no licence is accepted by a policy | the attachment's |
| `share_results` | `true`, `false` | `config.sharing.results` | the attachment's |

Each part of `EffectivePolicy` says where it came from (`source: settings | attachment`). The server, the command
line, the dashboard (F14) and the fake controller read this one answer. Detaching needs no restore step: the
person's settings were never changed. A run records the policy it was started under (`RunRecord.policy`, which F01
already has, gains `attachment_id?`, `revision?` and `licences?`, `AR-F01-F19-4`), and keeps it for its whole life:
a change of policy applies to the next run, never to one in hand.

**D-F19-5 — The controller token.** `fire_ctl_` and 64 hexadecimal characters: 256 random bits from the operating
system, the shape of the other Fire tokens (D-F01-21, D-F12-9).

- *Minted* at attach, and again on rotation (D-F19-7). It is in exactly one answer — the attach's or the
  rotation's — or, with `--controller-token-out <file>`, in that file alone: created new (an existing file is a
  usage error), owner-only (mode `0600`; on Windows an access list for the owner alone, set through
  `fire_state::AccessGuard`, D-F01-33, before a byte is written), and never printed.
- *Kept* as its SHA-256 in `attachment.json`. Compared as F12 compares every token: hashed, then compared in
  constant time with no early exit (D-F12-10).
- *Ended* by rotation (the old digest is replaced) and by detaching (the digest is removed). The server reads the
  digest again when the attachment changes, so an ended token fails at the next request.
- *Never* in a URL (its prefix joins D-F12-12's list), a log line, an error or an event; the redactor knows its
  prefix (`AR-F01-F19-2`).

A second credential is needed because two parties now act on one machine: the token tells the controller's
requests apart from the person's, which is what D-F19-6's two checks and the log of D-F19-9 need. *Reason for not
reusing the admin token:* in user scope the person holds it, so it cannot say who is asking.

**D-F19-6 — Who may do what.**

| Act | Admin token (the person, or whoever holds the root's token) | Session (the page) | Controller token |
|---|---|---|---|
| Read the attachment, `/status`, every resource | yes | yes | yes |
| Attach (`POST /fire/v1/attachment`) | yes | no — the one `401` (D-F12-11): the attachment's writing routes do not accept a session | — (none exists yet) |
| Change labels, policy, the extra address (`POST /fire/v1/attachment/change`) | yes, recorded `changed_by: admin` and announced | no (the one `401`) | yes |
| Rotate the controller token | yes (the way back when the controller lost it) | no (the one `401`) | yes |
| Detach (`POST /fire/v1/attachment/detach`) | yes | no (the one `401`) | yes |
| Apply a release of Fire while updates are managed (`fire update --release` or `--from`, D-F19-18) | no — 47 `conflict` / `UPDATES_MANAGED`; with no attachment, yes | — (F17's routes refuse every token under `managed`) | yes |
| Change a setting the controller holds (`PATCH /fire/v1/settings`, F14; `POST /fire/v1/sharing`, F18) | no — 409 `conflict` / `SETTING_MANAGED` | no, the same | no: a controller changes its policy, not the person's settings |
| Every other route of the control plane | yes | as M5 says | yes, as the admin token |
| Mint a launch token or a session | yes | no | no — the one `401` (D-F12-11): it is a token of a kind the route does not accept |
| Read metrics and telemetry (F18) | yes | as F18 says | only with `telemetry_to_controller` |
| The data plane, `/v1/…` | no (F11: data-plane keys only) | no | no, the same: the controller makes a data-plane key for its consumers (`POST /fire/v1/keys`) |

The admin token keeps every power it had: in Fire's eyes it is the machine's owner. The two "who" checks — a
managed update and a managed setting — exist so that the person's tools and the controller do not fight; they are
not a lock against the person, who can change the policy or detach, and each of those is written to the log and
sent as an event the controller reads.

**D-F19-7 — The routes.** Each needs a token (D-F12-9); the four that write pass F12's checks of a writing route
(D-F12-56), are each a `POST` that names its verb as every writing route of the control plane is (D-F12-63's
note), and are each a `Command` of the server's `Host` (D-F12-57; `AR-F12-F19-2`).

| Route | Body | Answer | `feature` |
|---|---|---|---|
| `GET /fire/v1/attachment` | — | `200` the public view of D-F19-8: `attached: true` with the document, or `attached: false` with the effective policy | `attachment` |
| `POST /fire/v1/attachment` | `AttachmentRequest`: `controller`, `labels?`, `policy?`, `telemetry_to_controller?`, `listen_extra?`; `Idempotency-Key` | `201` `{ "attachment", "controller_token" }`. Already attached: 409 `conflict` / `ALREADY_ATTACHED` — a second controller detaches the first on purpose, never by accident | `attachment` |
| `POST /fire/v1/attachment/change` | `AttachmentChange`: any of `controller`, `labels` (replaces the whole map), `policy` (the parts given replace those parts; `null` removes a part), `telemetry_to_controller`, `listen_extra` (`null` closes it) — at least one | `200` the view. Not attached: 409 `conflict` / `NOT_ATTACHED` | `attachment` |
| `POST /fire/v1/attachment/controller-token` | none; `Idempotency-Key` | `201` `{ "controller_token" }`; the old one ends at once. Not attached: 409 `conflict` / `NOT_ATTACHED` | `attachment` |
| `POST /fire/v1/attachment/detach` | none | `200` the view, `attached: false` (D-F19-26). Not attached: `200` the same — detaching twice reaches the same state | `attachment` |

A body that does not read as its closed type, labels outside D-F19-3's limits and a controller name outside its
limits are `400 bad_request` / `BODY_INVALID`; an extra address D-F19-22 refuses is `400 bad_request` /
`EXTRA_ADDRESS_REFUSED`. Idempotency follows D-F12-61: a retry of an attach or a rotation with the same key is
`409 conflict` / `IDEMPOTENCY_KEY_REUSED` and never shows a token again — a controller that lost the answer rotates
with the admin token, which it holds in system scope. All five are quick commands, answered when done.

**D-F19-8 — What the status, the stream and the features say.** `Status.attachment` (the place F12 left for it,
D-F12-22's note) is the public view — the document without `controller_token_sha256`, with the effective policy
(each part with its `source`), and `listen_extra` with its `state` (`listening`, `failed` with a `reason`, or
`closed`) and `tls_spki_sha256` (D-F19-23). Without an attachment it is `{ "attached": false, "policy": … }`. The
stream gains the event `attachment`, the same view, each time it changes: attach, change, rotation (the view says
`revision` and nothing about the token), detach, and the extra listener opening or failing. `api_features` gains
`attachment`, `managed_policy`, `managed_updates`, `listen_extra` and `policy_approval` for the parts this build
serves; a controller checks them before it uses a route (architecture §13, §18).

**D-F19-9 — Every attachment change is logged.** `attachments.jsonl` in the state root, appended through
`fire-state` (D-F01-16), one line per act: `{ at, op: attach | change | rotate | detach, by: admin | controller,
attachment_id, revision, controller, labels, policy, telemetry_to_controller, listen_extra }`. Never a token or its
digest. It is the audit trail of who managed this machine and how, kept after a detach, and read by
`fire attachment log`.

### 4.2 The commands

**D-F19-10 — `fire attach`, `fire attachment`, `fire detach`.** Each is a client of the running server when one
holds the lock (D-F15-25's way of finding it, M5's `AR-F15-7`), and works on the files in one-shot mode when none
does — the same function either way (D-F12-58).

| Command | Does | Notes |
|---|---|---|
| `fire attach --name <name> [--label <key>=<value>]… [--risky-steps ask\|auto] [--reboot ask\|self\|delegate] [--updates self\|managed] [--accept-licences <list>] [--share-results on\|off] [--telemetry-to-controller on\|off] [--listen-extra <address>[:<port>]] [--listen-extra-hostname <name>]… [--controller-token-out <file>] [--yes]` | attaches | the token on a line of its own with the sentence that it is shown once, or into the file; with `--json`, `{ "attachment", "controller_token" }` (no token when it went to a file) |
| `fire attach --request <file>` | attaches from an `AttachmentRequest` document | the form a controller writes; exclusive with the field flags |
| `fire attach --change …` | the change of D-F19-7 with the flags given | `--controller-token-file <file>` makes the change as the controller |
| `fire attach --rotate-token [--controller-token-out <file>]` | the rotation | |
| `fire attachment [show]` | the view of D-F19-8 | reads, takes no lock |
| `fire attachment log` | the lines of `attachments.jsonl` | reads |
| `fire detach [--controller-token-file <file>]` | D-F19-26 | not attached: exit 0, "not attached" |

`--accept-licences` takes `none`, or a comma list of `plain` and the restriction words of the knowledge base's
licence vocabulary (`non-commercial`, `revenue-capped`, `territorial`), D-F19-13. A person attaching in a terminal
is shown what the controller will be able to do — D-F19-6's table in sentences, the policy, the extra address —
and asked "Attach this machine to <name>? [y/N]"; `--yes` answers for a script; `--headless` without `--yes` is a
usage error, because nobody would be asked. Exits: 0; 2 for a flag or a request document that does not read, and
for an extra address D-F19-22 refuses (`EXTRA_ADDRESS_REFUSED`, as the command line refuses an unknown workload,
D-F12-70); 47 `conflict` with `ALREADY_ATTACHED`, `NOT_ATTACHED`; 4 when another command holds the lock and serves
no route for this; 41 `unauthorised` for a controller token that does not match — the first command to return
41, which gives it its member in `exit.rs` (reserved by F15 D-F15-4 for this).

### 4.3 The policy at work

**D-F19-11 — `risky_steps: auto` is an approval by policy, at `REVIEW`, of the list the plan holds.** *(A fourth
condition is decided and not yet built: D-F19-78.)* A plan is
made at the class granted (F09 D-F09-75), so under `auto` the run is *planned* at the policy's grant — **S3**, or
**S4** when the effective `reboot` is `self` or `delegate` — unless `--max-class` (or `RunRequest.max_class`)
names one; that is the grant the variants are selected at and the one the approval records. When the run
reaches `REVIEW` and the effective `risky_steps` is `auto`, Fire approves the plan itself — whether a terminal is
there or not — if and only if:

1. the plan is complete: every slot decided (otherwise the run ends `REVIEW` as today, 10 `plan_incomplete`);
2. every action's class is within the policy's grant: **S3** always; **S4** too when the effective `reboot` is
   `self` or `delegate`, since then a restart is part of what was agreed;
3. every consent flag the list needs is one the policy gives: `large_download` and `metered_network` always under
   `auto`; `licence` when `licences.accept`; `restricted_licence` only for a model whose restrictions are all in
   `licences.restrictions` (D-F19-13).

Then `Plan.approval` is written as `{ by: policy, at, max_class, consent, policy: { attachment_id?, revision? } }`
(`ApprovedBy::Policy` exists; the `policy` field is `AR-F01-F19-4`), with the same digest of the action list every
approval carries (D-F04-20), and the run goes on to `EXECUTE`. If 2 or 3 fails, the run stops at `REVIEW` with
`16 approval_needed` and the reason `CLASS_NOT_ALLOWED` or `CONSENT_MISSING` naming what the policy lacks; the
controller (or the person) then approves it explicitly — `POST /fire/v1/runs/{run_id}/approval` (M5) with the
consents it gives, at the grant the run was planned at (D-F12-63) — or plans again with a higher `max_class`, or
changes the policy and plans again. The function is F09's, `approve_by_policy(review, &EffectivePolicy)`
(`AR-F09-F19-1`), used by `fire setup` and by the server's `Host` alike. Explicit flags win: `fire setup
--max-class`, `--consent` or `--yes` make the approval the person's (`by: user`) for that run. *Reason:*
"automatic" means "no click", never "anything": the policy can approve only what a review would have
shown, and the review is still written, printed and served.

**D-F19-12 — In user scope, "automatic" still meets the system's prompt.** The helper is started as F04 D-F04-73
says for the scope Fire runs in: in user scope each elevated action shows the system's own prompt, and a declined
or impossible prompt is 17 as always; in system scope Fire is already an administrator (D-F19-35) and starts the
helper directly. So a policy can remove Fire's own click, never the operating system's. *Reason:* on a person's computer
the operating system's prompt is the person's last word; silent elevation is for machines where an administrator
installed Fire for the whole machine on purpose (C8).

**D-F19-13 — Licences in the policy.** `licences.restrictions` feeds the ranking the same way a person's
`LicenceConstraints.enabled` does (F06): a model whose licence carries a restriction not listed is kept out with
`LICENCE_NOT_ENABLED`, as for a person, so it is never planned. `licences.accept` says the controller accepts plain
licences on the operator's behalf. Nothing is accepted on a model hub: a gated model still needs the hub token its
owner made after accepting there (F05). *Reason:* restricted licences are installed on a
managed node only when the controller's policy lists them.

**D-F19-14 — `--headless`.** On `fire setup`, `fire undo`, `fire attach`, `fire detach`, F17's `fire install`,
`fire update` and `fire uninstall`: nothing is ever asked on a terminal, even when one is attached (a controller's
agent may run Fire under a pseudo-terminal). What would have been asked is decided by the effective policy or ends
the command with the code it has without a terminal: an approval the policy cannot give is 16, a restart choice is
the policy's `reboot`, a question of the brain is recorded unanswered and the run goes on with the knowledge base's
default (F09). It also selects the file secret store, as F01 already says. `--headless` never grants anything.

**D-F19-15 — `fire setup --idempotency-key <key>`.** The rule of `POST /fire/v1/runs` (D-F12-61), on the command
line: 16 to 64 characters of `A-Z a-z 0-9 _ -`. The request digest is the SHA-256 of the canonical JSON of the
`RunRequest` the flags make (`kind`, `intent`, `workload`, `model`, `max_class`), as the route computes it for a
body (`RunRecord.request_sha256`, `AR-F01-22`), so a key used once through the API and once on the command line
means one run. A run of the root that holds the key and the same request digest is carried on (as `--resume`)
or, if it has ended, printed with its outcome's exit code; the same key with another request is 47 `conflict` /
`IDEMPOTENCY_KEY_REUSED`. A controller that retries after a dropped connection or a
killed process starts nothing twice. It conflicts with `--resume` and `--new`.

**D-F19-16 — `reboot: delegate`: the controller restarts the machine, and the run goes on after.** `fire setup
--reboot delegate` (a fourth value beside D-F15-27's `ask`, `later`, `now`; the default when the effective `reboot`
is `delegate`). When the run has to wait (F04 D-F04-84):

- the wait is written as always — the step line with the boot, the undo record, the `result` line — **but no entry
  is made in a person's profile**: the result says `hook: service` (`AR-F04-F19-1`), and the undo record of the
  hook removes nothing;
- the run event `waiting_reboot` (M5) carries `restart_by: controller` (the other values: `person` for `ask` and
  `later`, `fire` for `now` and `self`; `AR-F09-F19-2`), and `Status.setup.waiting` is `reboot`;
- the command exits 12 `reboot_needed`.

The controller restarts the machine when its own schedule allows. Afterwards the run is carried on by whichever
comes first: **Fire's service**, which starts `fire serve` at boot (F17) and whose `Host` carries on a run waiting
with `hook: service` on another boot (`AR-F12-F19-4`, `AR-F17-F19-1`); or **the controller**, through
`POST /fire/v1/runs/{run_id}/resume` or `fire setup --resume <run_id>`. The second to ask is told `409 conflict`
(`OPERATION_IN_PROGRESS`, or `RUN_NOT_IN_STATE` once the run has ended); on the same boot the run answers that it
still waits, and nothing is done. Without a controller `delegate` still works — something else restarts the
machine — which is how the fake controller tests it. *Reason:* the controller restarts in
its maintenance window, still without a click, and a run that resumes from its files alone
(D-F04-27) needs no hook in a profile that a machine-wide service may not have.

**D-F19-17 — `reboot: self` under the policy is `--reboot now`.** The policy's grant includes S4 (D-F19-11), and
after the wait is written Fire asks the helper to restart (`op: restart`, D-F04-84, D-F04-112) after the system's
notice; the service carries the run on at boot (`hook: service`), in any scope where Fire runs as a service, and
the person's hook of D-F04-84 is used where it does not. *Amends F12 D-F12-69* ("a restart is never the server's
own choice") for a run approved by a policy that says `self`: the restart is then the policy's, agreed when the
machine was attached or the settings were written, and the server's `Host` asks the helper as `fire setup
--reboot now` does (`AR-F12-F19-4`).

### 4.4 Updates and settings

**D-F19-18 — Managed updates: only the controller applies a release, and every check still holds.** When the
effective `updates` is `managed`:

- Fire's own updater stands still: it does not look for a release, does not download one, and does not apply one on
  its schedule (F17 D-F17-36, D-F17-38). `GET /fire/v1/update` says `mode: managed` and, when the attachment holds
  it, the controller's name.
- A release is applied only by the command line on the machine: `fire update --release <file>` or `--from <dir>`
  (F17 D-F17-38, the form F17's `AR-F19-40` asks for), run with `--controller-token-file <file>` when the attachment
  holds `updates`. Without it, or with a token that is not the controller's: 47 `conflict` / `UPDATES_MANAGED`.
  F17's routes stay as F17 wrote them: `POST /fire/v1/update/check` and `…/apply` refuse **every** token under
  `managed` (`409 conflict` / `UPDATES_MANAGED`), since a controller's agent is on the machine and hands over a
  file, which no route carries (D-F12-57). With no attachment (`updates.mode: managed` set in the person's own
  settings) `fire update --release` needs no controller token: the person is their own controller.
- Every check of F17 applies to a release a controller hands over exactly as to one the updater found (D-F17-37):
  the signature against the release keys compiled into Fire, the channel, the files' sizes and hashes, the health
  check and the rollback. **Anti-rollback holds for the controller:** a release below the channel's floor is
  refused, `RELEASE_ROLLBACK` (25); a lower version is `RELEASE_DOWNGRADE` (25) unless `--downgrade` is given, and
  `--downgrade` asks for a person's confirmation in a terminal (D-F17-43), so `--headless` cannot give it. A
  controller that needs an older build waits for a release with a higher sequence. *Reason:* C4 — a credential that
  can install an old Fire can reinstall an old vulnerability.

**D-F19-19 — A setting the controller holds is marked managed.** F14's settings document (`AR-F12-F14-8`) marks
`managed: true` on each setting whose part of the effective policy comes from the attachment — `updates.mode`
while the attachment states `updates: managed` — and `PATCH /fire/v1/settings` refuses a change to it with `409 conflict`
/ `SETTING_MANAGED`, for every token: a controller changes its policy, not the person's settings. The sharing
switch is F18's own document (`GET /fire/v1/sharing`): while the attachment states `share_results` it says
`managed: true`, and `POST /fire/v1/sharing` and `fire share on|off` are refused the same way (`AR-F18-F19-1`).
`fire settings set` refuses a managed setting with 47 `SETTING_MANAGED`. The dashboard draws such a setting with
its value, the sentence that the controller named in the attachment holds it, and no control (F14 D-F14-18).

### 4.5 Installing for a controller

**D-F19-20 — The installer takes an attachment request; it does not set anything up.** F17's `fire install`
(D-F17-31: `--method script|desktop --release <file>`, with `--scope system` for a machine-wide install, built in
M8 with this spec, D-F19-35) gains three flags (`AR-F17-F19-1`), beside F18's `--share-results`:

| Flag | Meaning |
|---|---|
| `--headless` | D-F19-14 |
| `--attach-request <file>` | after the root is made at the chosen scope and `install.json` is written, and before the service is registered (between D-F17-31's steps 4 and 5), attach with this `AttachmentRequest` — the function of `fire attach --request`. Giving the file is the consent of whoever runs the installer: with `--headless` nothing more is asked; in a terminal without it, the summary is shown and asked as `fire attach` asks |
| `--controller-token-out <file>` | where the controller token goes; required with `--attach-request` and `--headless` together, so a token is never printed to a log a controller keeps |
| `--share-results on\|off` (F18's, `AR-F19-41` there) | the person's own sharing switch, set with `decided_by: flag` and `shown_at` (F18 D-F18-10); not a part of the attachment (D-F19-25) |

The brain is chosen with F07's flags (D-F19-21). Installing never plans, downloads a model or carries a run: the
controller starts setup afterwards, with `POST /fire/v1/runs` and an `Idempotency-Key` or with `fire setup
--headless --idempotency-key`. *Reason:* one command, one job, each with its own exit code; an installer that also
ran a setup would mix "Fire is installed" with "the machine is set up" in one outcome. The architecture's
`--policy auto` of the sketch is `--risky-steps auto` here, inside the request: the policy has five parts and a
flag named for the whole would set one.

**D-F19-21 — The external brain is `byok` with a key the controller hands over.** No fifth kind of brain: the
controller's own compatible endpoint is a `byok` brain (F07) with `--base-url`, `--model` and a new
`--key-file <file>` (`AR-F07-F19-1`). F07 D-F07-20's "`--brain external`" is this: the compatible adapter with a
controller-supplied key, under the kind that already exists, so the command tree gains no new kind. The key is read from the file once, stored in the secret store (the keychain,
or the owner-only file store headless and in system scope), and the selection holds only its reference (D-F07-19);
the file is the controller's and is left as it is. A base URL with `http` is accepted only for a loopback address
— the controller's agent on the same machine — and `https` otherwise. When the brain cannot be reached in a run that
nobody attends, Fire goes on with the knowledge base's defaults and the run record says so (D-F07-20).

**D-F19-35 — In system scope, the service that carries a run is an administrator.** F17 leaves the system-scope
service to M8 (D-F17-35) with dedicated accounts recorded in its plan (`NT SERVICE\EverFire`, a
`ever-fire` user, `_everfire`). But in system scope the service's `Host` carries a controller's runs (D-F19-16,
`AR-F12-F19-4`), and F04 starts the helper without a prompt only from a process that already has administrator
rights (D-F04-73, D-F04-93); an unprivileged account would meet `ELEVATION_UNAVAILABLE` (17) on every S3 action.
So the system service runs `fire serve --service --scope system` as the system's administrator account —
`LocalSystem` on Windows, root on Linux (a systemd system unit) and macOS (a launchd daemon) — and the system root
is owner-only to that account (D-F04-93). What runs with those rights is Fire's own server, which writes only
through the `Host` (D-F12-57) and starts programs only through the one launcher (F10), with every S3 action still
sent through the helper and its checks (D-F04-75). The engines it starts keep F10 §10.3's confinement; running
them under an unprivileged account of their own — the dedicated account the plan named — is Q-F19-9,
answered by §10.2 (F20 HR-11). *Reason:* the two other ways, a rule that lets an unprivileged
account start the helper without asking or a second privileged service started on demand, are what D-F04-73
rules out ("never … a rule Fire writes so that it is not asked again … or a service that elevates in silence").

### 4.6 Reach and telemetry

**D-F19-22 — The extra address serves the data plane, and nothing else.** An attachment may name one extra address
(`listen_extra`) — in practice the machine's address on the controller's private network — so that the
controller's consumers reach the endpoint. It amends F12's T1 for the data plane only (`AR-F12-F19-3`):

- *Where it comes from.* Only from the attachment; never from `config.json`, a flag of `fire serve` or the
  environment. It exists while the attachment does.
- *What address.* An IP address literal, not a name; not unspecified (`0.0.0.0`, `::`); not `127.0.0.1` (the main
  listener). Accepted: a private IPv4 address (`10.0.0.0/8`, `172.16.0.0/12`, `192.168.0.0/16`), the shared range
  `100.64.0.0/10`, an IPv6 unique local address (`fc00::/7`), and a loopback address other than `127.0.0.1` (for a
  local reverse proxy, and for the tests). Anything else — a public address, a link-local one — is `400
  bad_request` / `EXTRA_ADDRESS_REFUSED`. An address the machine does not hold fails at the bind (`state: failed`,
  `ADDRESS_NOT_HELD`), and is tried again at every start of the server.
- *Port.* The main listener's (3473 by default) unless the request names another, 1024 to 65535; taken:
  `state: failed`, `ADDRESS_IN_USE`.
- *What it serves.* Exactly the routes of the data plane, `/v1/…` (F11). No control plane, no page, no
  `/health` or `/ready`, no OpenAPI document: every other path is the data plane's own `404`.
- *Checks, in order.* The TLS handshake (D-F19-23); F12's checks 1 to 3 with this listener's own limits (its own
  connection cap, 64 by default, so a flood of consumers cannot lock the person and the controller out of
  loopback); `Host` equal to `<address>:<port>` (an IPv6 address in brackets) or `<hostname>:<port>` for one of up to
  8 `hostnames` the attachment names (lower-case DNS names); **any** `Origin` or `Sec-Fetch-Site` header is `403
  forbidden` / `ORIGIN_NOT_ALLOWED` — no browser is a client here; no credential in the address (D-F12-12); then a
  data-plane key, always — the keyless-loopback option (F11, M7) never applies here.
- *One router.* The same router and the same engines answer both listeners (`AR-F11-F19-1`); usage counters do not
  tell them apart.

*Reason:* the design's "Fire stays on loopback; when attached, it may also bind the address the controller names,
with a key" (architecture §18), with the control plane kept where F12 put it.

**D-F19-23 — TLS on the extra listener, with the machine key.** TLS 1.3 only, ALPN `http/1.1`, through the TLS
stack the workspace already links (`rustls` with its `ring` provider) used as a server. The certificate is
self-signed with the **machine key** — the Ed25519 key the architecture gives every install (§19), created by
`fire state init` for a new root and on first need for an older one, its private half in the secret store and its
public half in `fire.json` (`AR-F01-F19-3`). A new certificate is made each time the listener opens, valid for 397
days, naming the address and the hostnames; because the key does not change, neither does the pin.
`Status.attachment.listen_extra.tls_spki_sha256` is the base64 SHA-256 of the certificate's public-key information,
the form clients pin; the controller reads it over loopback and gives it to its consumers. *Reason:* the network
between controller and machine is the controller's and Fire cannot know it is private; a key on every request is
worth nothing if it travels in clear. Pinning a key read on a trusted path avoids any certificate authority.

**D-F19-24 — Telemetry is pulled, and only counts.** The controller reads `GET /fire/v1/metrics` and
`GET /fire/v1/telemetry?cursor=` (F18) on loopback with its token, as often as it likes, and carries what it reads
in its own frames. With `telemetry_to_controller: false` those two routes refuse the controller token (`403
forbidden` / `TELEMETRY_NOT_SHARED`) and nothing else changes (`AR-F18-F19-1`). The feeds hold counts, timings and
resource use, never a prompt or an answer (F18); the `attachment` events of D-F19-8 are in the cursor too. *Reason:*
on a person's computer, what the controller may watch is part of what the person agrees to.

**D-F19-25 — Sharing results on a managed machine.** A managed machine shares
anonymous results like any other unless told not to. `policy.share_results: false` turns it off while attached;
absent, the person's setting applies; the person's own setting comes back at detach. F18's first rule — nothing is
sent before the switch was shown or decided (`sharing.shown_at`, D-F18-10) — is met by the attachment without
writing `config.json`: while attached, the effective sharing that F18's sender reads takes the attachment's
`attached_at` as the moment it was decided and says `decided_by: controller`, with the attachment's switch when it
states one and the person's `sharing.results` otherwise; rows recorded from then on (or from a later `on_since`)
are shared. At detach the person's own `shown_at`, `on_since` and `decided_by` apply again, so a machine nobody
showed the switch to stops sending until someone does. This answers F18's `AR-F19-41` with one difference,
stated: F18 asked that attaching write the switch into `config.json`; this spec keeps the person's settings
unwritten (D-F19-4) and gives F18 the effective view instead (`AR-F18-F19-1`). The installer's `--share-results`
is the person's own switch (D-F19-20). The shared row is F18's and never carries a label, the attachment's id or
the controller's name.

### 4.7 Detaching and uninstalling

**D-F19-26 — Detaching, in this order.** Each step is written before the next begins:

1. the controller token's digest is removed, so the token fails from the next request;
2. every data-plane key made with the controller token is revoked (keys record who made them,
   `AR-F11-F19-1`) — the controller made them for its own consumers;
3. the extra listener is closed;
4. `attachment.json` is removed; its last state is the `detach` line of the log (D-F19-9);
5. the `attachment` event, `attached: false`.

Everything else stays: Fire keeps serving on loopback, its engines keep running, its runs keep the policy they were
started under, and a run waiting for a delegated restart still waits — the service or the person carries it on.
The effective policy is the person's again at once (D-F19-4).

**D-F19-27 — Attaching later, and the person's say.** A person who already runs Fire attaches it when the
controller's agent asks — through the API with the admin token, or with `fire attach` in a terminal, which asks
(D-F19-10). The page shows the attachment and how to end it, and changes nothing (C12; F14's "Attached to" part,
`AR-F14-F19-1`). The person can always detach with `fire detach`; the controller learns of it from the event and
the status. *Reason:* the design's "attach later" path (architecture §18), with the consent that rule 6 of AGENTS.md (privacy)
asks for anything that leaves the machine.

**D-F19-28 — Uninstalling Fire detaches it first; uninstalling the controller changes nothing.** F17's uninstall
runs D-F19-26 before its own steps (`AR-F17-F19-1`). A controller whose agent is removed leaves Fire running
standalone and attached until someone detaches it (D-F19-1) — the documented way back is `fire detach`.

### 4.8 Keeping Fire free of any controller

**D-F19-29 — Two tests keep Fire free of any controller.**

1. *The dependency graph.* A test reads the resolved graph of `fire-cli` and `fire-helper` (`cargo metadata
   --locked`): every package comes from the public registry with a checksum in `Cargo.lock` or is a member of this
   workspace; no package is named for Ever One or any other controller (`ever-one*`, `ever_one*`). `deny.toml`
   already refuses other sources; the test says why in its failure.
2. *The vocabulary.* A test reads the generated OpenAPI document and every schema in `schemas/`: no property name
   and no enum value is one of `workspace`, `project`, `tenant`, `organisation`, `organization`, `installation`,
   `node`, `cluster`, `fleet`. Whole names only: `numa_node` would pass, `node` would not.

*Reason:* architecture §18's principles 2 and 4, made a failing test instead of a review habit.

**D-F19-30 — The fake controller.** `tests/controller` is a workspace member, the package `fire-fake-controller`
(`publish = false`), never shipped and never a dependency of a shipped crate. It links `fire-types` (as an outside
program uses the published schemas), `serde_json`, `sha2`, and `rustls` for the extra listener with a verifier that
accepts exactly the pinned key; it talks HTTP through a small blocking client of its own over `std::net`, so the
API is held to what a stranger's client sees. Its tests run the built `fire`, `fire-helper` through the operating
system's stand-in (D-F15-30), the stand-in engine (F10) and a knowledge base compiled from fixtures and trusted for
development. Each scenario is one test:

| # | Scenario | Proves |
|---|---|---|
| FC-1 | install headless with an attachment request and a token file; system scope where the test runs as an administrator (the pipeline's Linux job), user scope with `--state-dir` elsewhere | D-F19-20, D-F19-5 |
| FC-2 | read `/status`: the attachment, the effective policy with sources, `api_features` | D-F19-8 |
| FC-3 | `risky_steps: auto` — a plan with an S3 action is approved by the policy and carried out through the stand-in's helper; `by: policy` recorded; a plan needing an unlisted licence stops at 16 | D-F19-11, D-F19-13 |
| FC-4 | `reboot: delegate` — the run waits with `hook: service` and `restart_by: controller`, no profile entry; the same boot keeps it waiting; the stand-in's boot changes; the server started again carries it to `DONE`; a second resume is 409 | D-F19-16 |
| FC-5 | scrape `/metrics` and pull `/telemetry` with the cursor across a restart of the server; `telemetry_to_controller: false` refuses the controller token | D-F19-24 |
| FC-6 | create a data-plane key with an idempotency key; the retry is 409 and shows no key; the endpoint answers on loopback and on the extra listener (`127.0.0.2`) over TLS with the pinned key; a request with an `Origin` is 403; a wrong pin fails the handshake | D-F19-22, D-F19-23 |
| FC-7 | managed update: `fire update --release` without the controller token is refused `UPDATES_MANAGED`; with it, a test release is applied (`--from` with `--update-keys`, F17 A-F17-18); a release below a floor the test wrote into `update/trust.json` is `RELEASE_ROLLBACK`; `POST /fire/v1/update/apply` is refused for every token | D-F19-18 |
| FC-8 | change the policy as the admin: `changed_by: admin`, the event arrives; a session's attach is the one 401 | D-F19-6 |
| FC-9 | rotate the token: the old one is 401, the new one works; a retried rotation is 409 | D-F19-5, D-F19-7 |
| FC-10 | the external brain: `byok` against the fake controller's own compatible endpoint, which records the key it was sent; the key is in no file Fire wrote but the secret store; with the endpoint gone, the run goes on with the defaults and says so | D-F19-21 |
| FC-11 | `share_results: false`: F18's sender sends nothing (its recording sink) while attached and goes back to the person's setting at detach | D-F19-25 |
| FC-12 | detach: the token is 401, the keys it made are revoked, the extra listener is closed, Fire still serves on loopback; the log has five lines in order | D-F19-26, D-F19-9 |

The suite runs in `cargo test --workspace` on every machine that builds Fire, with each scenario that needs a piece
a milestone has not built yet marked with the task that owes it, never skipped silently. *Reason:* "every
managed-mode setting must be testable standalone" (architecture §18, principle 3).

**D-F19-31 — No exit code is claimed.** Every refusal fits a code that exists:

| Condition | Code | HTTP | `reason` |
|---|---|---|---|
| attach while attached; change or rotate while not attached | 47 `conflict` (F12 D-F12-70) | 409 | `ALREADY_ATTACHED`, `NOT_ATTACHED` |
| a managed update, a managed setting | 47 `conflict` | 409 | `UPDATES_MANAGED` (F17's), `SETTING_MANAGED` (F14's) |
| a release below the floor, a downgrade without a person | 25 `release_integrity` (F17 D-F17-37) | — | `RELEASE_ROLLBACK`, `RELEASE_DOWNGRADE` |
| the controller reads telemetry it was not given | 42 `forbidden` | 403 | `TELEMETRY_NOT_SHARED` |
| a request on the extra listener from a browser | 42 `forbidden` | 403 | `ORIGIN_NOT_ALLOWED` |
| an extra address refused | 43 `bad_request` (2 `usage` on the command line) | 400 | `EXTRA_ADDRESS_REFUSED` |
| a controller token that does not match, an ended one; a session on the attachment's writing routes | 41 `unauthorised` | 401 | — (the one answer, D-F12-11) |
| a plan the policy cannot approve | 16 `approval_needed` | — | `CLASS_NOT_ALLOWED`, `CONSENT_MISSING` |
| a run waiting for a delegated restart | 12 `reboot_needed` | — | — |

The extra listener's states carry `ADDRESS_NOT_HELD`, `ADDRESS_IN_USE` and `TLS_FAILED`. 47 is F12's (D-F12-70);
41 is reserved for the server's `unauthorised` class (F15 D-F15-4) and gets its member in `exit.rs` with the first
command that returns it (D-F19-10). `docs/reason-codes.md` lists the reasons.

**D-F19-32 — The docs speak to any controller; the Ever One amendment list lives outside this repository.** The page
`docs/managed-mode.md` ("Managed by a controller") is written in Fire's terms only: attach, the policy, the token,
delegated restarts, managed updates, the extra address, telemetry, detach, and a step-by-step for a controller's
agent. `docs/with-ever-one.md` says Ever One is the first such controller and links to it. The list of what Ever
One's own specifications must change to use this contract — drawn up in the integration study and refreshed against what is built —
is kept outside this repository and handed to the Ever One program.
*Reason:* the contract is Fire's; One's vocabulary stays out of Fire (§2).

**D-F19-33 — The desktop shell on a machine-wide Fire** (F16 leaves this to M8, `AR-F16-F19-1`). A system-scope root
belongs to a service account with no desktop; the shell never opens a window on it. Started by a person on such a
machine, it says that Fire is run for the whole machine and, when attached, names the controller, and opens nothing.

### 4.9 Proven where

**D-F19-34 — Proven where.** The last column needs machines the tests do not run on.

| Claim | Proven by | Its runtime proof needs |
|---|---|---|
| The attachment, its log, the controller token, the effective policy | unit tests; FC-1, FC-2, FC-8, FC-9, FC-12 through the built binary, on Windows x86-64 and in the pipeline's Linux job | — |
| Approval by policy and the helper through the stand-in | FC-3 | a real elevated install on a test machine of each family |
| A delegated restart and the service carrying the run on | FC-4 through the stand-in's boot, and the server started again by the test | a real restart with Fire's service registered (F17), on a Linux test machine |
| System scope | FC-1 at system scope over the machine's stand-in (D-F19-56), on Windows and in the pipeline; the real system root as root in the pipeline's Linux container (D-F19-60's `container`) | the system service at boot on a Linux machine (D-F19-60), a Windows service and a macOS daemon on test machines |
| The extra listener and its TLS | FC-6 on `127.0.0.2`, on Windows and in the Linux job | a real private address on a controller's network |
| Managed updates | FC-7 with a test release (F17's test path) | — |
| The two independence tests | unit tests in the workspace | — |
| macOS | the cross-builds compile everything | everything at run time, on a test machine |

## 5. Per operating system

The attachment, the policy, the token, the routes and the commands are the same code on Windows, Linux and macOS,
on x86-64 and ARM64: files and loopback sockets.

| Topic | Windows | Linux | macOS |
|---|---|---|---|
| System-scope root (F01, D-F04-93) | `%ProgramData%\Ever\Fire`, protected access list | `/var/lib/ever-fire`, root, `0700` | `/Library/Application Support/Ever Fire` |
| The service that carries a delegated run on (F17, D-F19-35) | a Windows service as `LocalSystem` | a systemd system unit as root | a launchd daemon as root |
| The helper in system scope | started directly, no prompt (D-F04-73) | the same | the same |
| The helper in user scope under `auto` | the system's prompt per action (D-F19-12) | `pkexec` or `sudo` per action | `sudo` on the terminal (graphical prompt M7) |
| The controller token file | an access list for the owner alone | `0600`, created new | `0600`, created new |
| The extra listener | binds; Fire adds no inbound firewall rule — the host's firewall is the controller's | binds; the same | binds; a program in user scope may meet the system's firewall question, a daemon does not |
| A loopback alias for the tests (`127.0.0.2`) | answers without configuration | answers without configuration | needs an alias the test cannot add: FC-6 runs on Windows and Linux |

**A controller's reach is narrower than Fire's.** Ever One's node agent and installer are Linux-only today, so
One-managed Fire is Linux-only until One ships an agent for Windows and macOS. Fire
needs no change when it does: every managed setting already works on all three systems.

**Unproven here, for want of a test machine:** system scope on Windows and macOS at run time; a real restart and
the service carrying the run on; the extra listener on a real private network; anything on macOS or ARM64 at run
time. The cross-builds compile all of it.

## 6. Shapes

```text
AttachmentRequest  { controller: { name }, labels?: { <key>: <value> }, policy?: ControllerPolicy,
                     telemetry_to_controller?: bool, listen_extra?: ListenExtra }
AttachmentChange   { controller?, labels?, policy?: { <part>: value | null }, telemetry_to_controller?,
                     listen_extra?: ListenExtra | null }                       -- at least one field
ControllerPolicy   { risky_steps?: ask | auto, reboot?: ask | self | delegate, updates?: self | managed,
                     licences?: { accept: bool, restrictions: [Restriction] }, share_results?: bool }
ListenExtra        { address: <ip>, port?: u16, hostnames?: [<dns name>] }
AttachmentView     { attached: false, policy: EffectivePolicy }
                 | { attached: true, attachment_id, machine_id, controller, labels, policy: EffectivePolicy,
                     telemetry_to_controller, listen_extra?: ListenExtra & { state, reason?, tls_spki_sha256? },
                     attached_at, changed_at, changed_by, revision }
EffectivePolicy    { risky_steps, reboot, updates, licences, share_results }, each { value, source: settings | attachment }
Attached           { attachment: AttachmentView, controller_token? }             -- the answer of an attach
ControllerToken    { controller_token }                                          -- the answer of a rotation
AttachmentLogLine  { at, op, by, attachment_id, revision, controller, labels, policy, telemetry_to_controller, listen_extra? }
```

Every type is closed (`additionalProperties: false`) where it is a request body and keeps unknown fields where it is
a stored document, as F01 and F12 do.

## 7. Acceptance criteria

- **A-F19-1** `effective_policy` gives, for every row of D-F19-4, the attachment's value when it states one and the
  settings' otherwise, each with its source; detaching restores the person's settings with no write to
  `config.json`.
- **A-F19-2** `POST /fire/v1/attachment` with the admin token writes `attachment.json` with the digest only, answers
  `201` with the token once, logs `attach`, and sends the `attachment` event; a second attach is 409
  `ALREADY_ATTACHED`; a retry with the same idempotency key is 409 `IDEMPOTENCY_KEY_REUSED` and holds no token.
- **A-F19-3** A session's attach, change, rotation and detach are each the one `401` of D-F12-11, byte for byte
  the answer to a wrong token; its read is `200`; the controller token on `/v1/…` is the data plane's refusal.
- **A-F19-4** The controller token is accepted on every control route the admin token is, refused (the one `401`)
  on the launch-token and session routes, and refused on every route after rotation or detach; the token appears
  in no file but the one `--controller-token-out` named, and in no log line or event (a test greps the state root
  and the captured output).
- **A-F19-5** Labels at each limit of D-F19-3 are accepted and one past each is `BODY_INVALID`; a label is in no plan,
  benchmark record, shared row or log line (a test sets a label with a marker value and greps).
- **A-F19-6** `POST /fire/v1/attachment/change` with the admin token records `changed_by: admin`; with the
  controller token `controller`; the `revision` rises by one; `labels` replaces the map; a `null` part goes back
  to the settings.
- **A-F19-7** `fire attach` in a terminal shows the summary and asks; `--yes` does not ask; `--headless` without
  `--yes` exits 2; `--controller-token-out` onto an existing file exits 2 and changes nothing.
- **A-F19-8** Under `risky_steps: auto` the run is planned at S3 (S4 with `reboot` `self` or `delegate`), so a
  recorded machine whose only variant is S3 gets that variant and not `CLASS_NOT_ALLOWED`; a complete plan with
  S3 actions is approved `by: policy` with `max_class` S3, the consents of D-F19-11 and the attachment's id and
  revision; an S4 action is approved only with `reboot`
  `self` or `delegate`; a plan needing a consent the policy lacks stops at `REVIEW` with 16 and the reason; explicit
  `--max-class`, `--consent` or `--yes` make the approval `by: user`.
- **A-F19-9** In user scope under `auto`, the stand-in's helper is asked through the system's prompt for each
  elevated action (`prompt: system` in `elevation_requested`), and a declined prompt is 17; in system scope it is
  started directly.
- **A-F19-10** A restricted model is kept out with `LICENCE_NOT_ENABLED` unless its restriction is listed, and
  `restricted_licence` is given by the policy only for a listed one.
- **A-F19-11** `fire setup --idempotency-key` with a key a run holds carries that run on and starts no second one;
  with another request it exits 47 `IDEMPOTENCY_KEY_REUSED`.
- **A-F19-12** Under `delegate` the run waits with `hook: service`, `restart_by: controller`, no entry in the
  stand-in's profile hooks, and exit 12; on the same boot a resume exits 12 and writes nothing; on another boot the
  server carries it to `DONE` at start; a resume through the route afterwards is 409.
- **A-F19-13** With the attachment holding `updates: managed`, `fire update --release <file>` without
  `--controller-token-file`, or with a wrong token, exits 47 `UPDATES_MANAGED`; with the controller token a release
  above the floor is applied through F17's checks; one below it is `RELEASE_ROLLBACK` (25); `--downgrade` with
  `--headless` is refused; `POST /fire/v1/update/apply` is 409 `UPDATES_MANAGED` for the admin token, a session
  and the controller token alike; with no attachment and `updates.mode: managed` the command applies it without a
  controller token; the updater makes no request of its own (its recording transport stays empty).
- **A-F19-14** A managed setting is `managed: true` in the settings document and `PATCH` of it is 409
  `SETTING_MANAGED` for every token; while the attachment states `share_results`, `POST /fire/v1/sharing` is too.
- **A-F19-15** `fire install --method script --release <file> --headless --attach-request <file>
  --controller-token-out <file>` leaves an attached root and a token file, prints no token, and attached before
  the service was registered; without `--controller-token-out` it exits 2.
- **A-F19-16** `fire brain set byok --base-url http://127.0.0.1:<p> --key-file <f>` stores the key in the secret
  store and its reference in the selection; `http` to a non-loopback address is a usage error.
- **A-F19-17** The extra address check accepts every range of D-F19-22 and refuses a public, a link-local and an
  unspecified address and `127.0.0.1`; the extra listener serves `/v1/models` with a key and nothing outside `/v1/`;
  a request with any `Origin` or `Sec-Fetch-Site`, a `Host` not in its list, or no key is refused; its connection
  cap is its own.
- **A-F19-18** The extra listener's certificate is signed by the machine key, names the address and the hostnames,
  and its public-key digest equals `tls_spki_sha256`; a client pinning another digest fails the handshake; TLS 1.2
  is refused.
- **A-F19-19** With `telemetry_to_controller: false` the controller token is 403 `TELEMETRY_NOT_SHARED` on the two
  feeds and the admin token is not.
- **A-F19-20** Detaching follows D-F19-26's order, revokes exactly the keys the controller token made, leaves the
  engines running, and is `200` a second time.
- **A-F19-21** The two tests of D-F19-29 pass on the workspace, and each fails on a fixture that breaks it (a
  schema with a `tenant` property; a manifest with a `ever-one` dependency).
- **A-F19-22** The fake controller's twelve scenarios pass on Windows x86-64 here and in the pipeline's Linux job;
  each scenario owed by an unbuilt milestone names its task.

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F19-1** | Should an attachment end by itself when the controller has not been heard from? | No (D-F19-1). Fire cannot tell a quiet controller from a gone one; a lease would need Fire to contact it. |
| **Q-F19-2** | Several controllers at once? | No: one attachment. A second controller detaches the first on purpose (D-F19-7). |
| **Q-F19-3** | May the person change an attached machine's policy without detaching? | Yes, with the admin token; recorded `changed_by: admin` and sent as an event (D-F19-6). The machine is the person's. |
| **Q-F19-4** | Should detaching keep the data-plane keys the controller made? | No: they are revoked (D-F19-26). The controller made them for its own consumers. |
| **Q-F19-5** | A controller's client that cannot use an Ed25519 certificate? | Ed25519 stays: TLS 1.3 clients in common use support it. A P-256 key beside the machine key is an additive option if one cannot. |
| **Q-F19-6** | An artifact mirror passed by the controller? | Not in M8 (§2): a download source belongs to F05. |
| **Q-F19-7** | Is `telemetry_to_controller: false` worth having when the controller is an administrator anyway? | Yes, for a person's own computer, where what is watched is part of the consent (D-F19-24). |
| **Q-F19-8** | Should the extra listener also serve the control plane, with TLS, for a remote controller? | No: the controller's agent on the machine is the only client of the control plane (§1 rule 2). |
| **Q-F19-9** | The system service runs as the administrator account (D-F19-35), so its engines do too. Should engines run under an unprivileged account of their own? | Yes (F20 HR-11): the launcher starts an engine under an account of its own, with the instance's folder its own; without the account the engines run under the service's account, confined as F10 §10.3 says, and the security page says so. *Answered by §10.2:* a user of its own on Linux and macOS (D-F19-61, D-F19-62); on Windows an account of its own too, not a restricted token (D-F19-65). *Built by §10.3* on Windows too (D-F19-66 … D-F19-68), and for steps, builds and container instances (D-F19-69, D-F19-70). |
| **Q-F19-10** | An engine started as the account has no group but the account's own (D-F19-62 drops the others), so a card whose device files only a group may open — on Linux the `render` and `video` groups of AMD's and Intel's cards (`/dev/dri/renderD*`, `/dev/kfd`) — is out of its reach. Should the start give the child the groups of the device files it is handed? | Yes, the two groups the cards' device files belong to: *answered by §10.4* (D-F19-74) — the account joins `render` and `video` where the machine has them, and a child is given those and no other. Its proof on a real card waits for a test machine with one. |
| **Q-F19-11** | A give-back makes a tree Fire's again, but a handle the account opened before it keeps the rights it was opened with: on Windows one opened to write a list can put an entry back, and one to a folder can add to it; on Linux and macOS an open descriptor still reads and writes a file's bytes (D-F19-77). Every engine is the same account, so one that runs can hold such a handle into a step's folder. Should what Fire then trusts be copied out of the folder rather than given back, or a step wait for no process of the account to run? | Copied out: a build's output and a step's result are written anew by Fire from what it read and checked, so no earlier handle reaches the copy. Not built yet. |

## 9. What this spec asks of other specs

Each request is for the receiving spec to take up in its own text and code; none of them changes another spec
here.

| Request | Of | What |
|---|---|---|
| `AR-F01-F19-1` | F01 | the types of §6 in `fire-types/src/attachment.rs` with their schemas; the id prefix `att_` (`AttachmentId`); `effective_policy` as a pure function beside `Config` |
| `AR-F01-F19-2` | F01 | `attachment.json` (owner-only, atomic) and `attachments.jsonl` (append-only) through `fire-state`, read without the lock; the redactor knows the prefix `fire_ctl_` |
| `AR-F01-F19-3` | F01 | the machine key: Ed25519, made by `fire state init` and on first need for an older root; the private half in the secret store; `InstallRecord.machine_key { algorithm, public }` |
| `AR-F01-F19-4` | F01 | `RunPolicy` gains `attachment_id?`, `revision?`, `licences?`; `Approval` gains `policy?: { attachment_id?, revision? }`, written only with `by: policy` |
| `AR-F04-F19-1` | F04 | the hook kind `service`: under `delegate` (and `self` where Fire runs as a service) no entry in a profile, `hook: service` in the result, an undo record that removes nothing |
| `AR-F09-F19-1` | F09 | `approve_by_policy(review, &EffectivePolicy)`; under `auto` the grant a run is planned at is the policy's (amends D-F09-75's "S2 unless the person granted more"); `--headless`; `--idempotency-key` on `fire setup`; `--reboot delegate` |
| `AR-F09-F19-2` | F09 | the run event `waiting_reboot` (F12 §9) gains `restart_by: person \| fire \| controller` |
| `AR-F07-F19-1` | F07 | `fire brain set byok --key-file <file>`; `http` only to loopback; the "nobody attends" fallback recorded (D-F07-20) |
| `AR-F11-F19-1` | F11 | the router served on a second listener; keys accepted there, keyless never; a key records who made it (`made_by: admin \| controller`, `attachment_id?`); revoking every key one attachment made |
| `AR-F11-F19-2` | F11 | each entry of the model registry states `location: local` (F20's PAIR-3) |
| `AR-F12-F19-1` | F12 | the controller token as a token kind (D-F19-5, D-F19-6): accepted where the admin token is, but for the launch-token and session routes and the data plane; its prefix in D-F12-12's list; the digest read again when the attachment changes; a session not accepted on the attachment's four writing routes (the one 401) |
| `AR-F12-F19-2` | F12 | the routes of D-F19-7 as `Command`s of the `Host`, each a `POST` that names its verb; `Idempotency-Key` on the attach and the rotation (amends D-F12-61's list of the two routes that take one); the approval body's `reboot` gains `delegate`; `Status.attachment`; the `attachment` event; the `api_features` names; the reasons of D-F19-31 |
| `AR-F12-F19-3` | F12 | the second listener of D-F19-22 and D-F19-23: a data-plane-only socket with its own limits, TLS, the stricter browser rule; amends T1 and D-F12-3 for the data plane only |
| `AR-F12-F19-4` | F12 | at start, the `Host` carries on a run waiting with `hook: service` on another boot (D-F19-16); under a policy whose `reboot` is `self`, the `Host` asks the helper to restart after the wait is written (amends D-F12-69, D-F19-17) |
| `AR-F14-F19-1` | F14 | the "Attached to" part reads `Status.attachment`; managed settings as D-F19-19 says |
| `AR-F15-F19-1` | F15 | the commands and flags of D-F19-10, D-F19-14, D-F19-15 and `--reboot delegate` in the command tree, the help text and `docs/cli.md` (F15 §9 points here) |
| `AR-F16-F19-1` | F16 | D-F19-33 |
| `AR-F17-F19-1` | F17 | `fire install --headless --attach-request --controller-token-out` (D-F19-20); the system service as the administrator account (D-F19-35), running `fire serve` at boot, which is the hook of a delegated restart; under `managed`, `fire update --release`/`--from` checks the controller token when the attachment holds `updates`, and `--downgrade` is refused with `--headless` (D-F19-18); a test release path the fake controller can use (`--from` with `--update-keys`, which checks the floor and never raises it); `UpdateStatus` names the controller while the attachment holds `updates`; uninstall detaches first (D-F19-28) |
| `AR-F18-F19-1` | F18 | the metrics and telemetry routes accept the controller token only with `telemetry_to_controller`; the `attachment` events in the cursor; no label, attachment id or controller name in a shared row; the sender reads the effective sharing of D-F19-25 (the attachment's `attached_at` and switch while attached, `decided_by: controller`) instead of `config.json` alone; `GET /fire/v1/sharing` says `managed: true`, and `POST /fire/v1/sharing` and `fire share` refuse `SETTING_MANAGED`, while the attachment states `share_results` |

Nothing is asked of the knowledge base.

**What other specs asked of F19, and the answers.** F17 (`AR-F19-40`): managed updates through `fire update
--release`/`--from` — met by D-F19-18; the system-scope service with M8's headless install — met by D-F19-20 and
D-F19-35. F18 (`AR-F19-41`): the installer's `--share-results` — met by D-F19-20; attaching decides the switch with
`decided_by: controller`, on when the policy names none — met by D-F19-25 through the effective view rather than by
writing `config.json`. F16 (its §2): what the shell does on a machine-wide Fire — D-F19-33. F14 (D-F14-18): the
"Attached to" part and managed settings — D-F19-19, `AR-F14-F19-1`.

## 10. The M8 build

This spec is built in the order of [plan.md](plan.md), one step at a time, each passing the full local gate (the
pipeline's runs are the backstop). The decisions of the build are numbered on from §4; none
changes a decision above, each fills a place §4 left open.

**D-F19-36 — The controller token file on Windows gets the user root's own list.** `--controller-token-out` creates
the file new (an existing one is a usage error, exit 2, nothing written); on Linux and macOS with mode `0600` at the
creation; on Windows the empty file is given the list a user root's folder is given (D-F01-36: the account, `SYSTEM`
and the Administrators group, protected from what the folder passes on) **before** the token is written into it. A
volume that keeps no access lists keeps the folder's, as a user root does there. *Reason:* D-F19-5's "owner alone"
in the form Fire already uses and tests for its own files; `SYSTEM` and the administrators can read any file anyway.

**D-F19-37 — The server reads the controller token's digest from the file.** The server keeps the digest it read
from `attachment.json` together with the file's length and modification time, and reads the file again when either
differs, before it compares a presented token. So an attach, a rotation or a detach made by the server's own `Host`
and one made by a one-shot `fire attach` beside a server that does not hold the lock (D-F19-10) are both in force
from the next request. *Reason:* D-F19-5's "read again when the attachment changes", with the file as the one
source; a change the server did not make itself is still seen.

**D-F19-38 — One function per act, in the command line's crate.** Attach, change, rotate and detach are each one
function in `fire-cli` (`commands/attach.rs`) over the state root and the held lock; `fire attach`, `fire detach`
and `fire serve`'s `Host` call the same function (D-F12-58). `fire-state` reads, writes and removes
`attachment.json` and appends `attachments.jsonl`; `fire-types` holds the checks that need no file (labels, names,
the extra address, the policy's parts) as pure functions beside the types. *Reason:* the crates' rules (F01: types
hold no behaviour beyond pure checks; the state crate is the one door to the files; the server writes nothing).

**D-F19-39 — The machine key comes with the extra listener.** Nothing before the extra listener (step 5 of the plan)
reads the machine key, so `fire-state` makes it with that step — at init for a new root and on first need for
an older one — and `InstallRecord.machine_key` is an optional field, absent until then. *Reason:* a key nothing uses is a key nothing tests.

**D-F19-40 — Who acted is a value the `Host` is handed.** The four writing routes of the attachment hand the `Host`
their caller as `admin` or `controller` with the command (the server knows which token matched); a session is
refused before the command is made (the one `401`, D-F19-6). Every other writing route is handed nothing new: the
controller token passes there as the admin token does. *Reason:* `changed_by` and the log's `by` (D-F19-2, D-F19-9)
need it; nothing else does, so nothing else carries it.

**D-F19-41 — Detaching writes the file last.** D-F19-26's steps are carried out under one held lock, in the order
that lets a detach cut off half-way be finished by detaching again: the keys the controller token made are revoked,
the `detach` line is written, and then `attachment.json` — which holds the token's digest — is removed; the server
reads the digest from the file (D-F19-37) and closes the extra listener when the attachment is gone. Nothing can be
asked between the steps, because each needs the lock or the file. *Reason:* removing the digest first would leave a
detach cut off after it with the controller's keys live and no attachment to detach again.

**D-F19-42 — The dependency-graph test reads `Cargo.lock`.** D-F19-29's first test reads the resolved graph from
the lock file — the graph `cargo metadata --locked` reports — and follows it from `fire-cli` and `fire-helper`,
rather than running cargo inside a test that cargo runs. It is stricter than the build graph: the lock file holds
every target's and every feature's packages.

**D-F19-43 — The command line's words for a change.** `fire attach --change` names a part of the policy that goes
back to the person's setting with `--unset <part>` (repeatable) and closes the extra address with
`--no-listen-extra`: the `null` of `AttachmentChange` on the command line. `fire attach` without a terminal and
without `--yes` asks nobody and attaches nothing, exit 2, as `--headless` without `--yes` does.

**D-F19-44 — The policy's approval lives in `fire-agent`, and the run keeps its policy from its first line.**
`fire_agent::policy` holds `policy_grant`, `policy_gives` and `approve_by_policy` over the actions' numbers and
classes, so the command line (over the resolved list) and the server's `Host` (over the plan's steps, once a run
the local API asked for reaches its review) approve by one function. `plan::begin` writes `RunRecord.policy` —
the parts in force, the attachment's id and revision, the licences a controller's policy accepts — when the run is
made, and puts the policy's restrictions into the run's constraints, where the ranking reads a person's (D-F19-13).
A run the local API asked for under `auto` is planned at the policy's grant unless the request names a class, and
approved by the policy whatever class it names, because the approval is a request of its own there. A run that a
key names and that was never approved is resolved again at the grant its constraints recorded.

**D-F19-45 — `--headless` on `fire setup`, `fire attach` and `fire detach` first.** These three are what a
controller's agent runs to attach a machine and set it up. On `fire setup` it never asks for the approval or a
restart on a terminal: the policy approves or the run stops with 16, and a restart the policy does not make waits
(`later`, exit 12). `fire undo`, `fire install`, `fire update` and `fire uninstall` take it with the rest of their
managed half (D-F19-52).

**D-F19-46 — The feeds a controller is refused include the series.** With `telemetry_to_controller: false` the
controller token is refused `GET /fire/v1/metrics`, `/fire/v1/telemetry` and `/fire/v1/telemetry/series`: the
series is the same counts drawn as a line. The refusal is decided before the route answers, from the attachment the
server read with the token's digest (D-F19-37).

**D-F19-47 — The update mode in force is read where `config.json` was.** The update document, the update routes'
refusal and the server's own checks read the person's settings with the attachment's `updates: managed` in force
(`config_in_force`), never written back. `fire update --from` checks the controller's token only while the
attachment holds updates; with `updates.mode: managed` in the person's own settings the person is their own
controller and needs none.

**D-F19-48 — The sharing in force never reaches back past an attachment's "off".** F18's sender, its status, its
preview and a record's `benchmark` event read one pure function, `fire_types::effective_sharing(&Config,
Option<&Attachment>, &[AttachmentLogLine])`, through `fire_telemetry::share::document::sharing`. While attached it is
D-F19-25's view (`shown_at` the attachment's `attached_at`, `decided_by: controller`, the attachment's switch or
the person's); detached, the person's own. In both, `on_since` is moved to the last act in `attachments.jsonl` that
turned the switch in force from off to on — an attachment's change, or a detach that gives back a person's switch
that was on — so a row measured while an attachment held sharing off is never sent later. `GET /fire/v1/sharing`
and `fire share status` say `managed: true` while the attachment states `share_results`, and then offer no `on` or
`off`. *Reason:* D-F18-10's "only what was measured at or after it was last turned on", kept across an attachment
without writing `config.json` (D-F19-4); without the log, a detach would give back a person's `on_since` older than
the attachment's "off".

**D-F19-49 — The attachment's acts in the cursor feed.** Each of attach, change, rotation and detach writes, after
its log line, a telemetry event of the new kind `attachment` (`fire_types::telemetry::TelemetryEventKind`), numbered
in F18's one sequence, whoever made it — the server's `Host` or a one-shot command. Its `data` is `{ op, by,
attachment_id, revision, attached }`: never a label, the controller's name or anything of the token, since the event
files are kept as long as F18's `events_days` and a label is never in a log line (D-F19-3). A controller that keeps
its cursor reads every act across a restart of the server and reads `GET /fire/v1/attachment` for the rest. An act
whose event could not be written still stands, as every event of F18 is a note. The extra listener's opening,
failing and closing join the feed as `attachment` events too.

**D-F19-50 — Who restarts is told to the executor, and `hook: service` is the controller's alone.** The
executor's `Waiting` (F04) says who restarts the machine (`restart_by`, a value of the command's `--reboot`:
`now` is `fire`, `delegate` is `controller`, `ask` and `later` are `person`), handed through
`fire_recipe::Restarts`; the wait's `result` line carries it, and the `waiting_reboot` event reads it from there
(`AR-F09-F19-2`). Under `controller` no hook is set in a profile and the line says `hook: service`; the undo record
of the wait still names the hook, whose removal removes nothing. `fire setup` defaults `--reboot` to `delegate`
under a policy that says so, the server's `Host` approves a run under it with `reboot: delegate`, and carries a run
on with the policy's restart. At its start, after the ready line, `fire serve` carries on the newest approved setup
that waits with `hook: service` when the boot differs from the one it waited on — nothing on the same boot, so its
engines are not stopped for nothing. Under `reboot: self` the person's hook of D-F04-84 stays in M8: the system
service that would carry such a run on (D-F19-35) is proven behind traits and in a container (§10.1), and the
per-user service and the hook start at the same sign-in. *Reason:* the wait is written before the command knows
whether it asks for a restart (D-F04-112), so the restart's owner has to be known by the executor, not the caller.

**D-F19-51 — The key is stored now; the request waits for F07's transport.** `fire brain set byok --key-file
<file>` reads the key once — one line, white space around it dropped — into the file secret store (the keychain is
F01's and planned) under the selection's `key_ref`, `brain.key.<provider>` or `brain.key.compatible` when the
command names no provider; the settings hold the name, the file is left as it is. `--base-url` of a `byok` brain is
checked on every `fire brain set`: `https`, or `http` whose host is a loopback address or `localhost`, with no
credential in it; anything else is exit 2. `--key-file` with another kind is exit 2. What FC-10 also asks — the
brain asked through the controller's endpoint, and the defaults when it is gone — needs the HTTP transport a brain
speaks through, which this build does not link (F07 D-F07-14: every brain is opened over `NoTransport`); that half
of FC-10 is an ignored scenario naming it, and so is the unattended fallback to the knowledge base's defaults: a
brain that does not answer pauses the run for its brain today (F09), headless or not. *Reason:* storing the key is
F19's; giving every brain a network client is F07's decision, made once for all four kinds.

**D-F19-52 — The installer's attachment, detach at uninstall, and `--headless` everywhere.** `fire install`
reads the `--attach-request` document, makes the `--controller-token-out` file and asks (in a terminal, without
`--headless`) before step 1 of D-F17-31, so a request that does not read, a file that exists or nobody agreeing
leaves the machine as it was; it attaches after the manifest is written and before the service is registered, under
the install's own lock, with the function of `fire attach` (D-F19-38). `fire uninstall` detaches first, once the lock
is free, before `fire undo --all`. `--headless` is accepted by `fire undo`, `fire update`, `fire install` and `fire
uninstall`; none of them asks on a terminal today but `fire install`'s attachment, and `fire update --downgrade
--headless` is exit 2 (D-F19-18). *Proven in tests by §10.1:* an install end to end from a placed release (D-F19-58),
a release *applied* by `fire update --from` (D-F19-57), and the system-scope service as the administrator
account over the machine's stand-in (D-F19-56).

**D-F19-53 — The machine key is made on first need, by the command line.** The attach or the change that names
an extra address makes the key when the root holds none (or one half without the other): 32 random bytes from the
operating system, kept in the secret store as hexadecimal under `machine.key`, the public half in `fire.json`
(`InstallRecord.machine_key`, base64). `fire state init` makes none, so a root that is never given an extra address
holds no key (D-F19-39's "a key nothing uses is a key nothing tests"). The command line makes it under the held
lock, because the server writes nothing (D-F19-38); the server reads it. An older root attached with an extra
address before this build has no key until its attachment changes, and its listener says `failed`, `TLS_FAILED`.
*Reason:* `fire-state` links no signature crate; the command line already holds the lock at those two acts.

**D-F19-54 — The extra listener.** In `fire-server` (`server/extra.rs`, `tls.rs`), linking `rustls` as a
server with its `ring` provider, `ed25519-dalek` and `base64`; F12's discipline test allows those three and two
binds, the second of an address the type's whole check (`check_listen_extra`: the address, the port, the host
names) allowed again, since the file may be edited by hand. A watcher reads `attachment.json` every 200 ms and opens,
re-opens or closes the listener when the address, the port or the names change or the attachment goes — whoever
wrote the file. The listener accepts without blocking and looks for its end every 20 ms, so closing opens no
connection. The certificate is the one fixed shape of the plan's fallback, written here: v3, `CN=Ever Fire`, the
address and the names in the subject's other names, valid from a minute before for 397 days, a random serial,
signed with the machine key; a part longer than its two length bytes is an error, never clamped. On a connection:
the handshake, 10 s from the accept as a whole (each read and write of it bounded by what is left, so a client that
trickles bytes holds its slot no longer), the request with the server's own limits and a
cap of 64 connections of its own, `Host`, then `Origin`/`Sec-Fetch-Site` (`403 ORIGIN_NOT_ALLOWED`), then a
credential in the address, then a data-plane key — never keyless, never a token of the control plane — and then the
data plane's own pipeline from check 8, which answers a path outside `/v1/` with its `404`. The reading of a
request, the answer and the data plane's writer take a connection behind one trait (`http::Conn`), the loopback
socket or the TLS session. *Reason:* one router and one set of checks for both listeners (`AR-F11-F19-1`), with
the control plane left where F12 put it.

**D-F19-55 — The scenarios that need a development release run over the path's.** FC-3 (approval by policy)
and FC-4 (a delegated restart) need a knowledge-base release trusted for development, a recorded machine, a folder of
artifacts, the stand-in engine and the operating system's stand-in. `fire-cli/tests/path.rs` builds exactly that
fixture, and the two scenarios run there through the built binary, as a stranger's client sees it
(`an_attached_machine_whose_policy_says_auto_is_set_up_without_a_click`,
`a_restart_the_controller_makes_is_carried_on_by_the_server_at_its_start`). The fake controller keeps an ignored
test for each that names where it runs, and the M8 demo runs both after the fake controller's own. A second copy
of that fixture in `tests/controller` would be a thousand lines kept in step by hand. *Reason:* one fixture, proven
once; the fake controller still links nothing of Fire's but the published types.

### 10.1 System scope and the Linux exit demo

**D-F19-56 — System scope, and FC-1 at system scope.** The system service and `fire
install|service|uninstall --scope system` are F17's §9.9 (D-F17-67 … D-F17-74): the service runs as the
administrator account, as D-F19-35 decided. FC-1 at system scope runs on every machine that builds Fire, over the
machine's stand-in (F17 D-F17-73), not as root: `fire install --scope system --headless --attach-request
--controller-token-out` registers the system unit of this system with the stand-in, which starts the server; the
controller reads the status (attached, the policy in force) with its token; `fire uninstall --scope system
--headless --purge --yes` detaches first, then stops and unregisters the service; the stand-in's acts are in that
order and the token file stays the controller's. The real system root, as root, is the Linux container phase of
the exit demo (D-F19-60), run by the pipeline. *Amends* FC-1's row: "where the test runs as an administrator" is
the machine's stand-in, and root in the pipeline's container.

**D-F19-57 — A release applied through the gate and the floor, in a test** (FC-7's second half; named by D-F19-52).
In folders of the test's own: the built `fire` is placed as an installer places it (`<prefix>/bin/fire`, D-F19-58),
installed at user scope with `--state-dir`, and attached with `updates: managed`. Release B is the same program at
a higher sequence, its document signed with a key the test makes and trusted through `--update-keys` (development
trust, F17 D-F17-26). The controller applies it: `fire update --from <B> --update-keys <keys>
--controller-token-file <file> --downgrade --yes` — `--downgrade` because B's version is the running one, which
only the pipeline can change by building the program again (F17 A-F17-28 does, with a newer version); the swap,
the manifest, the history line and the program that answers afterwards are checked. Release C, below a floor the
test wrote into `update/trust.json` (the floor a verified install would have left, since a development key raises
none, F17 D-F17-31), is `RELEASE_ROLLBACK` (25) with the controller's token, `--downgrade` and all; and B's
apply raised no floor.

**D-F19-58 — `fire install` from a placed release, in a test** (FC-1's installer half; named by D-F19-52). The test
copies the built `fire` into `<prefix>/bin/`, writes `<prefix>/share/ever-fire/release.json` and its payload
listing that program for this target with its digest, version and commit (read from `fire version --json`),
unsigned, and runs the placed copy: `fire install --method script --release <file> --unsigned --headless
--attach-request <file> --controller-token-out <file> --no-service --state-dir <root>`. The manifest is beside the
program as D-F17-29 says, the root is attached before the service step, and a second run changes nothing
(`unchanged: true`). At system scope the same install runs over the machine's stand-in with the service (D-F19-56).

**D-F19-59 — In system scope, engines run under an account of their own** (Q-F19-9; F20 HR-11).
*Amended by D-F19-61 … D-F19-65* (§10.2): the account read without `getent`, what an engine may reach, a `run`
step left as it is, and Windows given an account in place of a restricted token.

- *The account.* Linux: `ever-fire`, a system user with a group of its own, no home (`/nonexistent`), no shell
  (`/usr/sbin/nologin`), made with `/usr/sbin/useradd --system --user-group --no-create-home --home-dir
  /nonexistent --shell /usr/sbin/nologin ever-fire` and removed with `/usr/sbin/userdel ever-fire`; read with
  `/usr/bin/getent passwd ever-fire`. macOS: `_everfire`, a hidden user and group whose id is the first free one
  from 200 to 399 in `dscl . -list /Users UniqueID` and `/Groups PrimaryGroupID`, shell `/usr/bin/false`, home
  `/var/empty`, made and removed with `/usr/bin/dscl`. Windows: no account — the engine's process is given a
  restricted token (the service's own with the Administrators group made deny-only and the privileges removed),
  which needs no account to manage.
- *Who makes it.* `fire install --scope system`, after the root and before the service (F17 D-F17-70); `fire
  uninstall --scope system` removes it after the service is unregistered (D-F17-71). An account that exists is
  used as it is; one that cannot be made is `SERVICE_REGISTER_FAILED` (48) with the manifest kept, as a service that
  cannot be registered is.
- *The launcher* (F10). In system scope every program it starts — an engine, a `run` step — runs as that account:
  on Linux and macOS its user and group are set before it runs (which also drops the service's other groups), and
  its folder (the instance's or the step's, with the home, cache and temporary folders inside) is the account's,
  mode `0700`. What it reads in the root is made readable to the account's group alone: the root `0710` (it may
  pass through, not list), and `engines/` and `models/` given read and search for that group before each start; the
  admin token, the secrets, the runs and everything else stay the owner's alone. F01's D-F01-54 allows that one
  group bit, for that group, at system scope. Without the account (an install made before it) the program starts
  as the service's account, and its confinement says `no_engine_account`.
- *Behind a trait.* Every one of these acts — the account read, made or removed, the owner and the modes set, the
  user and group given to a child — goes through `EngineAccount`, with a recording fake in the tests: the account
  and the folder's owner per system are proven over it, and the parsers of `getent` and `dscl` on text.
- *Unproven:* every system at run time as an administrator, which waits for test machines. Windows is
  D-F19-65's.

**D-F19-60 — The Linux exit demo, `scripts/demo-m8-linux.sh`.** M8's exit demo on a clean Linux
machine with systemd, in phases, each a mode of the script and, for the controller's half, a scenario of the fake
controller (`tests/controller/tests/linux_demo.rs`) that does nothing unless the phase is asked for by name:

| Phase | Where | What |
|---|---|---|
| `local` | any machine, no root | the fake controller's suite (FC-1 at system scope over the machine's stand-in, FC-7 applied); FC-3 and FC-4 over the path's development release; the demo's own controller steps over the machine's stand-in; the dependency-graph and vocabulary tests |
| `container` | root without a service manager — the pipeline's Linux job | the program placed as a controller's installer places it; `fire install --scope system --no-service --headless --attach-request --controller-token-out` into the real `/var/lib/ever-fire` (owned by root, `0700`); the server started by the script as the service would start it; status, metrics, the telemetry cursor, a data-plane key, the extra address on `127.0.0.2`; detach; `fire uninstall --scope system --purge --yes`; the root gone |
| `before-reboot` | root on a clean test machine with systemd | a build A and a newer build B with their releases (B signed with a key made there, as A-F17-28); the development release, stand-in engine and operating system's stand-in the path's recorder makes (`FIRE_RECORD_FIXTURE`, `FIRE_RECORD_ELEVATED`), with the stand-in's boot a link to the kernel's boot id; a systemd drop-in that gives the service those development flags; the install with the service; attach with `risky_steps: auto`, `updates: managed`, `reboot: delegate`, `telemetry_to_controller: true` and the machine's address as the extra one; a setup started through the API with an `Idempotency-Key`; `waiting_reboot` with `restart_by: controller` received; a resume unit written; the machine restarted |
| `after-reboot` | the same machine, at boot (the resume unit) or by hand | the service started at boot carried the run to `DONE`; metrics scraped; telemetry pulled from the cursor kept before the restart; a data-plane key; the endpoint registered and asked over TLS on the extra address with the pinned key; B applied with the controller's token (service stopped, update, service started) and answering; detach; `fire uninstall --scope system`; the dependency-graph test |

The development flags are the demo's, not Fire's: on a machine with nothing to install, only a release of the
knowledge base trusted for development can make a run need a restart, and such a release reaches only the stand-in
of the operating system (F04 D-F04-76). The restart itself, the service at boot and the run carried on by it are
real. The transcript goes to `/var/log/ever-fire-demo.log`. The pipeline runs
`container` in its Linux job after the update test.

**What stays unproven for want of a machine.** As D-F19-34 says: system scope at run time on any system, a real
restart and the service carrying the run on, the extra listener on a real private network, and macOS and ARM64 at
run time, which wait for test machines. Each scenario of the fake controller that needs one says so.

**What Ever One's side owes.** Nothing in this repository waits for Ever One: the fake controller stands in for it.
What a real attachment needs from Ever One — its agent calling these routes, writing the attachment request, holding
the token file, restarting in its window, carrying the pinned key to its consumers — is the amendment list of
D-F19-32, kept outside this repository.

### 10.2 Engines under an account of their own (F20 HR-11)

D-F19-59 says what the account is and who makes it. Five things remain: what the engine may reach in
a root that is otherwise its owner's alone, what keeps the rest of that root out of its reach, when the launcher
changes the user, how a root kept after the account is gone still passes the check of every open (F01 D-F01-54),
and Windows, whose restricted token does not give the engine anything of its own. These decisions amend
D-F19-59 where they say so. Every act on the machine is behind a trait, as F17 §9.9 asks; nothing is elevated by
the tests.

**D-F19-61 — The account in detail** (amends D-F19-59's first two bullets).

- *Linux:* `ever-fire`, made as D-F19-59 says with `/usr/sbin/useradd`; removed with `/usr/sbin/userdel ever-fire`,
  which takes its own group with it. *macOS:* `_everfire`, made with `/usr/bin/dscl` in this order — the group
  (`-create /Groups/_everfire`, `PrimaryGroupID <id>`, `Password '*'`), then the user (`-create /Users/_everfire`,
  `UniqueID <id>`, `PrimaryGroupID <id>`, `UserShell /usr/bin/false`, `NFSHomeDirectory /var/empty`,
  `IsHidden 1`, `Password '*'`) — and removed user first, then group (`-delete`). `<id>` is the first number from
  200 to 399 that neither `dscl . -list /Users UniqueID` nor `dscl . -list /Groups PrimaryGroupID` lists, one id
  for both; none free is a failure to make it. *Windows:* D-F19-65.
- *Read* through the system's user database (`getpwnam_r`), on both Unix systems: no tool and nothing to parse at
  each start and each open. D-F19-59's `getent` is not used; the only text parsed is `dscl`'s two lists.
- *Made* by `fire install --scope system` after the attachment and before the service (F17 D-F17-70). An account
  that exists is used as it is and not changed; the install's document says `engine_account` with its name, and
  `made: false` for one that was there. One that cannot be made is exit 48 `SERVICE_REGISTER_FAILED` with the
  manifest kept, as D-F19-59 says; `--no-service` still makes it, because a server started by hand (the pipeline's
  container) starts engines too.
- *Removed* by `fire uninstall --scope system` after the service is unregistered (F17 D-F17-71), after what it owns
  under the root is given back (D-F19-63). A removal the system refuses is said in `left` with the command that
  removes it by hand, and the uninstall goes on: an account left behind owns nothing and can sign in nowhere.
- *The machine's stand-in* (F17 D-F17-73) records `make_engine_account` and `remove_engine_account` with the calls
  the real system would have made, and keeps whether the account "exists" in its folder; nothing is made.

**D-F19-62 — An engine's start as the account** (amends D-F19-59's third bullet).

- *Which starts.* A supervisor opened on a root whose install record says `system` (F01 `install.json`) starts every
  engine that is not a container as the account, when the account exists: `fire serve`'s and a run's executor's
  alike, because both open the supervisor, and the account is read again at each start. A root at user scope reads
  nothing and starts under Fire's own account. A `run` step and a tool that builds an environment are not engines
  — their writes are already kept to their folder (F10 D-F10-66 … D-F10-68) — and what they write, an environment
  under `engines/` and a step's outputs, is read back by Fire, so they have a rule of their own (D-F19-69). A
  container instance is the runtime's to run (D-F19-70).
- *What is done before each start* — a plan computed by a pure function from the instance's folder, carried out act
  by act through the trait (D-F19-64):
  1. *Others get nothing.* Every entry of the root, of `services/` and of the instance's folder loses every right of
     others. Under a root that was the owner's alone this changes nothing; it is what keeps the rest of the root out
     of reach once the root lets the account's group through (step 2).
  2. *Passing through.* The root, `services/` and the instance's folder: group the account's, mode `0710` — the
     account may pass through and open what it is given, never list or write. Fire's records in the instance's
     folder (`service.json`, `pid.json`, `logs/`) stay the owner's, so the engine cannot rewrite what Fire, as
     root, reads back at its next start or reconciliation.
  3. *Its own folders.* The folders the environment points into the instance's folder (F10 D-F10-10: `home`,
     `cache`, `config`, `data`, `tmp` on Linux; `home`, `tmp` on macOS): owner and group the account's, mode
     `0700`. The secret's file, when the definition takes one (`upstream.key`, with the ending of
     F10 D-F10-142 where one is stated; F10 D-F10-47): the account's, `0600`.
  4. *What it reads.* `engines/` and `models/`, whole: group the account's, read for that group, and search or run
     for it wherever the owner may; nothing for others; never write. Models are read-only to every engine. A file
     the start itself hands the engine from anywhere else under the root — a model's blob in the store — is
     D-F19-79's.
- *The child.* Its group and user are set between its creation and its program, the extra groups dropped with them
  (the standard library's `gid` and `uid`, which call `setgid`, `setgroups` with none and `setuid` in that order);
  then what F10 D-F10-11 and D-F10-66 set — the session, the request to end with its parent, Landlock — so the
  request to end with its parent, which the kernel clears when the user changes, is made after the change. On
  macOS the sandbox tool runs as the account and replaces itself with the program (F10 D-F10-67).
- *Its working folder* stays the instance's folder, which the account may pass through and not write. An engine
  writes where its environment points it: its home, cache and temporary folders. One that writes into its working
  folder fails its start where it is seen (`EXITED_BEFORE_READY`, with its log), and its definition is the fix; it
  is never widened in silence.
- *What is recorded.* `pid.json` gains `account`, the account's name, when the process was started as it; absent,
  it was started as Fire's own account. The supervisor's log has one line for it: `runs as ever-fire`, or, since D-F19-86, that the
  account is not on the machine and nothing was started (before it: `no engine account: started as Fire's own
  account`, an install made before the account, or a system where it is
  not built, D-F19-65). No code is added to a closed list; showing the account in `fire status`, the API and
  the view is D-F19-71.
- *A failure.* An account that cannot be read, or an act of the plan the system refuses, refuses the start as
  `SPAWN_REFUSED` with the system's code, before any process exists. Once the account is found, an engine never
  starts as the administrator.
- *What the server makes afterwards.* Every command at system scope, `fire serve` first, sets the process's
  file-creation mask to `077` on Linux and macOS, so that what it makes after a start's step 1 — a run's folder, a
  record — gives others nothing either. User scope is unchanged.
- *The port and the secret* (C15, F20 TM-19). The engine's loopback port is reachable by every local program, as
  F10 D-F10-13 says; the secret is what keeps another account out. As an environment value it is readable only
  by the account itself and the administrator (the system shows a process's environment to its own user alone);
  as a file it is the account's, in a folder no other account can pass through. Another engine runs as the same
  account and could read it: one account for all engines is D-F19-59's choice, said here.

**D-F19-63 — The root at every open, and the root given back** (amends F01 D-F01-54).

- At system scope on Linux and macOS a root of mode `0710` passes the check of every open when its group is the
  engines' account's group, read at that open; any other right of the group, any right of others, or the group of
  any other account is `ACCESS_TOO_WIDE` as before. Without the account, `0700` is the only mode that passes.
- `fire uninstall --scope system`, before it removes the account, gives back what the account was given: every
  entry under the root owned by the account's user or group is given to the administrator (user and group 0) with
  the rights of group and others taken away, and the root is `0700` again. A root kept without `--purge` then
  passes the check with the account gone, and holds nothing a later account given the same number could claim.

**D-F19-64 — Behind a trait, and proven where.**

- `fire_engines::EngineAccount`: `find` (the account, or none), `apply` (one act of the plan), `starts_as` (the
  user and group a child is given, or none). The real one is `SystemAccount` (Unix: the user database, and the
  standard library's owner and mode calls; elsewhere it finds none); tests hand a recording one; in a debug build
  with `FIRE_TEST_MACHINE` the machine's stand-in is the account of every supervisor of the process, records each
  act in `acts.jsonl` and gives a child no other user. Making and removing go through fire-cli's `Machine`: the
  real one runs the system's tools by absolute path with fixed arguments through the update crate's runner; the
  stand-in records.
- *Proven on every system:* the plan for an instance (each path, owner and mode); the calls that make and remove
  the account per system, and the choice of a macOS id over `dscl` text; the supervisor over the recording account
  (the acts in order, the child's user and group handed to the launcher, `pid.json`'s `account`, the line without
  an account, the start refused when an act is); `fire install` and `fire uninstall` at system scope over the
  machine's stand-in (made after the attachment and before the service, removed after the service, the account's
  share given back first); the root's check with and without the account's group.
- *Proven in the pipeline's Linux container, as root* (`scripts/demo-m8-linux.sh container`, D-F19-60): `fire
  install --scope system` makes `ever-fire`; a supervisor over a system root starts the stand-in engine, which runs
  as `ever-fire` (its user and group as the kernel reports them), writes in its home, reads its model, and can
  write neither the root's settings, nor `models/`, nor `engines/`, nor its working folder, nor read the root's
  settings or another engine's record; `pid.json` says `account`; `fire uninstall --scope system --purge` removes
  the account.
- *Unproven:* macOS at run time; Linux under systemd with the real service (the before- and after-reboot phases);
  both wait for a test machine. Windows is D-F19-65's and §10.3's.

**D-F19-65 — Windows: an account of its own** (amends D-F19-59's Windows bullet; built by §10.3, D-F19-66 …
D-F19-68).

- *Why not D-F19-59's restricted token.* A token made from the service's own keeps `LocalSystem`'s identity, to
  which most of the machine grants full control; making that identity deny-only leaves the engine nothing that
  is its own, so its folders could be given only to every signed-in account, and Windows lets any account pass
  through folders it cannot list. A virtual account exists only for a registered service, and an engine is the
  supervisor's child, in the supervisor's job (F10 D-F10-30). So Windows gets a real account, as the other two
  systems do.
- *The account:* `EverFireEngine`, a local account made by `fire install --scope system` through the system's own
  account interface (`NetUserAdd`), with a random password that is never kept, never expires and cannot be
  changed; hidden from the sign-in screen; given only the right to log on as a batch job, and denied local, remote
  and network sign-in. Removed by `fire uninstall --scope system` (`NetUserDel`).
- *The start:* the service, as `LocalSystem`, which holds the right this needs, gets the account's token without a
  password through a service-for-user logon (`LsaLogonUser`, `MsV1_0S4ULogon`, batch), and creates the engine with
  it — `CreateProcessAsUserW`, with the same job and handle list as F10 D-F10-30.
- *Its folders, by access list:* the environment's folders inside the instance's folder give the account modify;
  `engines/` and `models/` give it read and execute; the root and everything else stay `SYSTEM` and the
  Administrators group alone (F01 D-F01-40).
- *Without the account* an engine in system scope on Windows is not started (D-F19-86), and the supervisor's log
  names the commands that make it.

- **A-F19-23** The plan for an instance of a system root: the entries others lose, the three folders passed through
  (`0710`, the account's group), the environment's folders and the secret's file (the account's, `0700`, `0600`),
  `engines/` and `models/` shared for reading; nothing else named.
- **A-F19-24** Over a recording account, a start at system scope applies the plan in order and hands the launcher
  the account's user and group; `pid.json` says `account`; without the account the start goes on as Fire's own
  account and the log says so; an act refused refuses the start as `SPAWN_REFUSED` and no process exists; a
  supervisor at user scope reads nothing.
- **A-F19-25** The calls that make and remove the account, per system, as data; `dscl`'s lists read on text and the
  first free id chosen, none free refused. Over the machine's stand-in: `fire install --scope system` records the
  account made after the attachment and before the service is registered, `--no-service` included; `fire
  uninstall --scope system` records the share given back and the account removed after the service is
  unregistered.
- **A-F19-26** At system scope a root of `0710` whose group is the account's passes the check of every open; with
  another group, or `0750`, it is `ACCESS_TOO_WIDE`.
- **A-F19-27** *(The pipeline's Linux container, as root.)* The account made by the install; the stand-in engine as
  `ever-fire`, its writes and reads as D-F19-64 lists them; the account gone after the uninstall.

### 10.3 Windows, and what §10.2 leaves

D-F19-65 designs Windows' account; D-F19-62 leaves a `run` step, an environment's build, a container instance and
showing the account to this section. The decisions below amend §10.2 where they say so. As
there, every act on the machine goes through `EngineAccount` or fire-cli's `Machine`, with the machine's stand-in in
the tests. On Windows none of it runs in the tests: the account, its rights, its logon, the process started
with its token and the access lists it is given are compiled for both Windows targets and proven as data; their
runtime proof waits for a Windows test machine.

**D-F19-66 — Windows: the account in detail** (amends D-F19-65's second bullet).

- *Found* by `LookupAccountNameW` on `<computer>\EverFireEngine`, the computer's own name (`GetComputerNameExW`,
  NetBIOS) before it, so that an account of a domain with the same name is never taken; a name the system knows as
  anything but a user is none. Its security identifier is what every access list names. A system root is checked
  at every open as before (F01 D-F01-40): its own list names nobody else (D-F19-67).
- *Made* by `fire install --scope system`, where D-F19-61 says, through fire-helper's `engine_account` (the crate
  whose code acts as an administrator), in three acts:
  1. `NetUserAdd`, level 1: the name; a password of 32 characters drawn from the system's generator
     (`BCryptGenRandom`), with at least one of each of the four kinds the system's complexity rule counts, held in
     memory for that call alone and never written; privilege `user`; flags `UF_SCRIPT`, `UF_DONT_EXPIRE_PASSWD` and
     `UF_PASSWD_CANT_CHANGE`; a comment that says it is Ever Fire's engines' account.
  2. `LsaAddAccountRights`: `SeBatchLogonRight` (the logon of D-F19-68 is a batch logon), and the three denials
     `SeDenyInteractiveLogonRight`, `SeDenyRemoteInteractiveLogonRight` and `SeDenyNetworkLogonRight`.
  3. The value `EverFireEngine`, a `DWORD` of `0`, under `HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\
     Winlogon\SpecialAccounts\UserList`, which keeps it off the sign-in screen.

  It stays in the `Users` group `NetUserAdd` puts it in: the system's own folders give that group read and run,
  and every program loads the system's libraries from them. It is made whole or not at all: an act after
  `NetUserAdd` that fails removes the account again, and the install exits 48 as D-F19-61 says.
- *Removed* by `fire uninstall --scope system`, after what it was given is given back (D-F19-67), in three acts:
  `LsaRemoveAccountRights` with all its rights, the sign-in value deleted, `NetUserDel`. A removal the system
  refuses is said in `left` with `net user EverFireEngine /delete`, and the uninstall goes on, as D-F19-61 says.
- *As data:* the acts with their arguments — never the password — are fire-cli's `engine_account` calls for
  Windows, as the Unix tools' are, rendered from the same constants fire-helper uses; the machine's stand-in
  records them. The install's document says `built: true` on all three systems.

**D-F19-67 — Windows: the plan as access lists** (amends D-F19-65's fourth bullet). The plan of D-F19-62 is the
same on every system. On Windows each act changes the access list of its path through `GetNamedSecurityInfoW`,
`SetEntriesInAclW` and `SetNamedSecurityInfoW`; a grant replaces the account's own entries on that path and keeps
every other (`SET_ACCESS`), and what is inherited from above stays. *(As first built. D-F19-77 keeps the table
and what a grant does, replaces the three calls by an entry's own handle, and changes the last row: a give-back
replaces an entry's list.)*

| Act | On Windows |
|---|---|
| `Seal` | nothing: under a system root everything inherits the root's protected list (`SYSTEM` and the Administrators group), which is checked at every open, and nothing in it names another account |
| `Pass` of the root | nothing: the root's list keeps its two owners, so its check is unchanged; the account passes through it by the right every account holds to pass a folder it may not list ("bypass traverse checking", which the system's default policy gives to Everyone) |
| `Pass` of any other folder | pass through and read attributes (`0x001000A0`), on that folder alone, inherited by nothing: the instance's folder is the engine's working folder, which the system opens for it as it starts |
| `Own` of a folder | modify (`0x001301BF`), inherited by the files and folders in it |
| `Own` of a file (the secret's) | read and write (`0x0012019F`) |
| `Share` | read and run (`0x001200A9`), inherited by the files and folders in it when it is a folder |
| `GiveBack` | every entry under the path, never through a link: an entry the account owns given to the Administrators group, and the entry's list replaced by the root's two owners' (D-F19-77; first: the account's entries removed) |

The table is a pure function (`account::windows_entries`), tested on every system; what applies it is compiled for
both Windows targets and run by no test. An identifier the system no longer maps (an account removed by hand)
is never reused, so an entry left behind gives nobody anything; the give-back removes them anyway.

**D-F19-68 — Windows: the start as the account** (amends D-F19-65's third bullet; F10 D-F10-112).

- `RunAs` carries the account's name beside its ids: Windows' launcher reads the name, Linux's and macOS's the ids.
- *The token*, at each start: `LsaConnectUntrusted`, `LsaLookupAuthenticationPackage`
  (`MICROSOFT_AUTHENTICATION_PACKAGE_V1_0`), then `LsaLogonUser` — origin `Ever Fire`, logon type batch, an
  `MSV1_0_S4U_LOGON` naming the account and the computer as its domain, the source `CloFire` with a new locally
  unique id. The connection is closed at once and the token once the process is made. The logon's buffer — the
  structure, then the two names, each length in bytes and each address pointing inside the buffer — is made by a
  pure function (`s4u_logon`), tested on every system.
- *The process:* `CreateProcessAsUserW` with that token, the job and the two inherited handles of F10 D-F10-30, the
  same flags, and the desktop named by an empty string: the system then connects the process to the window station
  of its own logon session, since one of `LocalSystem`'s cannot be opened by the account, and a program that loads
  the system's window library does not start without one.
- *Who may:* a token that can start a process comes only to a caller that may act as part of the operating system
  (`SeTcbPrivilege`), which the service's `LocalSystem` holds. An administrator's terminal gets a token that only
  identifies the account, and the start is refused as `SPAWN_REFUSED` with the system's code: at system scope on
  Windows engines start through the service. Once the account is found an engine never starts as `LocalSystem`
  (D-F19-62).
- *A step under the account* (D-F19-69): the same token with its integrity made low; the step's folder given the
  list of a folder of the account's own (the account, `SYSTEM`, the Administrators group) and labelled low, as F10
  D-F10-68 does with Fire's own account.

**D-F19-69 — A `run` step and an environment's build under the account** (amends D-F19-62's first
bullet, F04 D-F04-91 and D-F04-164).

- *Which.* The program of a `run` step or of a `py_env` build that a run's executor starts at a root whose install
  record says `system`, when the account exists — looked up at each step, as at each engine start. Otherwise it
  starts as before.
- *The plan for its folder* (`account::step_plan`, the step's working folder `tmp/<run>-<step>`): others lose every
  right on the entries of the root and of `tmp/`; those two are passed through (`0710`, the account's group); the
  step's folder and the environment's folders in it are the account's own (`0700`); `engines/` and `models/` are
  shared for reading, and so is every file Fire hands the program to read outside its folder (a build's lock
  file). The root's check of D-F19-63 is unchanged. What the step's own values name — a model's blob — is
  D-F19-80's.
- *Afterwards* — once its processes are gone, and before Fire reads or moves anything it made — the step's folder is
  given back (`GiveBack`): everything in it is Fire's again, so nothing the account may still run can change what
  Fire then reads or moves into `engines/`.
- *A build's output.* Before it is given back, every entry of the build's folder must be the account's own (on Linux
  and macOS, its user id). An entry of another account's in it is a hard link to a file the build did not make,
  which the give-back would leave as it is and the next start's share would open to the account; the build is
  refused as one holding a symbolic link is (`PATH_REFUSED`, D-F04-165). On Windows this owner check is not
  made. *(Corrected by D-F19-77: this said a hard link needs the right to write the file it names. The system
  asks only the right to write that file's attributes, and older builds not that; so on Windows a file with more
  than one name is never given more than reading by an act, whoever made the name.)*
- *Recorded.* The step's outputs say `account`, the account's name, when its program ran as it.
- *A `container` step* (D-F04-131) is D-F19-75's (§10.4).

**D-F19-70 — A container instance under the account.** For a container instance of a system root, when
the account exists and gives a child its ids (Linux, where containers run, F10 D-F10-106): the plan of D-F19-62 is
carried out for the instance's folder as for an engine; the runtime's `run` is given `--user <uid>:<gid>` after
`--name`, and `HOME=/fire/instance/home`, the account's own home inside the instance's mount (a definition may not
name `HOME`, F10 D-F10-33). The runtime stays the administrator's. An image that cannot run as another user fails
its start where it is seen (`EXITED_BEFORE_READY`, with its log), and its definition is the fix, as for an engine
that writes into its working folder. `container.json` gains `account`, as `pid.json` did.

**D-F19-71 — The account shown** (amends D-F19-62's "What is recorded"). `ServiceStatus` gains
`account`: the account its running process runs as when that is not Fire's own, from the start that made it;
absent when it runs as Fire's own account or does not run. The local API's services routes carry it (the OpenAPI
document regenerated); `fire status` reads it from `pid.json`, as it reads the rest of a running process
(`account` in its document, a `runs as:` line under a running instance, which says `Fire's own account` when the
record names none); the view's services page shows it beside the confinement. Nothing is added to a closed list.

**D-F19-72 — Proven where.**

- *On every system:* the Windows calls and the password's shape (A-F19-28); the access-list entries of every act
  (A-F19-29); the logon's buffer (A-F19-30); a step and a build over a recording account (A-F19-31); a container
  instance's arguments and its start over a recording account (A-F19-32); the account in the status, `fire status`,
  the OpenAPI document and the view (A-F19-33); `fire install` and `fire uninstall` at system scope over the
  machine's stand-in, with the account on Windows too (A-F19-25, FC-1).
- *In the pipeline's Linux container, as root* (`scripts/demo-m8-linux.sh container`): A-F19-34.
- *Unproven, waiting for a Windows test machine, as `LocalSystem`:* the three acts that make the account and the
  three that remove it; the batch logon without a password and the token it gives; the engine started with it in
  Fire's job, on its own window station, loading the system's libraries; the access lists — the account passing the
  root by the traverse right, reading `engines/` and `models/`, writing its home and its temporary folder, reading
  neither the settings nor the admin token; a step at low integrity as the account; the give-back at uninstall; and
  the refusal from an administrator's terminal. *Waiting for a macOS test machine:* everything of §10.2 and of
  D-F19-69 at run time. *Waiting for a Linux machine with a container runtime:* D-F19-70 with a real image.

- **A-F19-28** The Windows calls as data: `NetUserAdd` at level 1 with the privilege, the three flags and the
  comment; the four rights; the sign-in value; the three removals, rights first. A password made from given bytes
  has 32 characters, each of the four kinds, and not the account's name. Over the machine's stand-in, on every
  system, `fire install --scope system` records the account made with this system's calls and `fire uninstall
  --scope system` the share given back and the account removed (A-F19-25 with Windows built).
- **A-F19-29** `windows_entries` of a plan: nothing for `Seal` and for the root's `Pass`; for each other act its
  path, its rights and whether what is inside inherits them; `GiveBack` a walk that removes.
- **A-F19-30** The logon's buffer: the structure first, the account's name and the domain after it, each length in
  bytes without an end, each address the buffer's own plus the name's place in it.
- **A-F19-31** Over a recording account at a system root: a `run` step's acts are the step's plan in order and then
  the give-back of its folder, after its program ended; its outputs say `account` where the account gave a child
  its ids; at user scope nothing is read; a build's folder that holds an entry of another account's is refused as
  `PATH_REFUSED` before it is given back or placed.
- **A-F19-32** The runtime's `run` array with `--user` after the name and `HOME`, and without both where no user is
  given; over a recording account a container instance of a system root carries out the plan and is started with
  the account's ids, and `container.json` says `account`.
- **A-F19-33** `ServiceStatus.account` from a start as the account and absent otherwise; `fire status` shows it in
  its document and its text; the OpenAPI document has it; the view shows it and says Fire's own account without it.
- **A-F19-34** *(The pipeline's Linux container, as root.)* A `run` step of a system root runs as `ever-fire` (the
  user and group the stand-in program says it has), writes in its folder, reads a model, and can neither write the
  settings or `engines/` nor read the admin token; afterwards its folder is Fire's again. An engine's status says
  `ever-fire`.

**D-F19-73 — An account already there is checked, and only one Fire made is removed** (amends D-F19-61's *Made*
and *Removed* bullets and D-F19-66's, on all three systems).

- *Adopted only when ordinary.* An account of the engines' name that `fire install --scope system` finds is used
  only when it can do no more than an engine should: on Linux and macOS its user id is not 0, it is in none of the
  groups `root`, `sudo`, `wheel` and `admin`, and its shell is one that cannot sign in (`/usr/sbin/nologin`,
  `/sbin/nologin`, `/usr/bin/false`, `/bin/false`) — read from the user database (`getpwnam_r`, `getgrouplist`,
  `getgrgid_r`); on Windows it is not a member of the Administrators group, directly or through another of the
  computer's groups (`NetUserGetLocalGroups` with indirect groups, the group found by its identifier
  `S-1-5-32-544`, since its name is in the system's language). Otherwise the install exits 48,
  `SERVICE_REGISTER_FAILED`, with every reason and what to do, the manifest kept and nothing of the account
  changed. The judgement is a pure function beside the calls that make the account (fire-cli's `engine_account::too_much`, which also keeps the shells' paths out of the launcher's crate) over what fire-engines read (`account::Standing`).
- *Recorded.* The install record (`fire.json`) gains `engine_account`: its name and `made`, whether an install of
  this root made it. One an earlier install made and a later install finds stays `made`.
- *Removed only when made.* `fire uninstall --scope system` gives back what the account was given under the root
  in every case (D-F19-63, D-F19-67) — a kept root then passes its check without it — and removes the account only
  when the record says `made`; one that was there before is kept and said (`engine_account_kept`). A root kept
  without `--purge` forgets a removed account. A record written before this decision says nothing, and its
  account is kept.
- *The machine's stand-in* reads a test's description of an account that is there (`uid`, `groups`, `shell`,
  `administrator`) from its account file; what it made itself is ordinary.

- **A-F19-35** `too_much` per system: an ordinary account adopted on all three; user id 0, each of the four groups
  and a shell that signs in refused on Linux and macOS; the Administrators group on Windows. Over the machine's
  stand-in on each system: one privileged there is refused with exit 48 and nothing made; an ordinary one is
  adopted (`made: false`, recorded so), given back its share at uninstall and kept; one the install made is
  recorded `made: true` and removed (FC-1). *In the pipeline's Linux container, as root:* a second `fire install
  --scope system` reads `ever-fire` from the user database and adopts it (`made: false`), the record keeps that an
  install made it and the uninstall removes it; a `ever-fire` made beforehand with `/bin/sh` is refused with exit 48
  and kept.

### 10.4 A card's device groups on Linux, and a `container` step

§10.3 leaves two things: an engine as `ever-fire` cannot open a card whose device files a group owns (Q-F19-10),
and a `container` step is started as the administrator's runtime starts it. Q-F19-10's default is taken: the
account joins the two groups, where the machine has them.

**D-F19-74 — The account is in the card's device groups on Linux** (answers Q-F19-10; amends D-F19-61's *Made*
for Linux, D-F19-62's *The child* and D-F19-70).

- *Which groups.* `render` and `video`: the groups that own the device files of AMD's and Intel's cards
  (`/dev/dri/renderD*`, `/dev/dri/card*`, `/dev/kfd`) on the distributions Fire runs on; NVIDIA's device files are
  open to every account. The two names are constants of fire-engines (`account::DEVICE_GROUPS`), looked up in the
  group database (`getgrnam_r`) at each use; one the machine does not have is passed over. macOS and Windows have
  none: a card there needs no group.
- *Joined when made.* `fire install --scope system` makes `ever-fire` with `--groups` and those of the two that
  exist, after `--user-group`. An account that is already there is used as it is and joins nothing (D-F19-61,
  D-F19-73). The install's document says `engine_account.device_groups`: the names of those the account is in
  after the install. Neither group makes an account more than an ordinary one for D-F19-73's check.
- *At a start* of an engine, a `run` step or a build as the account: the child's groups are exactly the device
  groups the account is a member of, as the user database lists them (`getgrouplist`) — never any other group it
  may have been put in — then its group and its user. The launcher sets the three itself in the child
  (`setgroups`, `setgid`, `setuid`, in that order), before D-F10-11's and D-F10-66's steps, because the standard
  library's way of changing the user drops every group. `RunAs` carries them (`groups`, at most the two). A child
  with no device group is started as before: with no group but its own. A system that refuses to set the groups
  refuses the start, unless the start changes nothing of who the child is (F10 D-F10-113): the child never runs
  as the account's user in the groups of Fire's own account.
- *A container* as the account (D-F19-70, D-F19-75) is given `--group-add <gid>` for each, after `--user`. The
  runtime lists the container's own group among its groups as well; that is the runtime's, and adds nothing.

**D-F19-75 — A `container` step under the account** (replaces D-F19-69's last bullet).

- *Which.* A `container` step (F04 D-F04-131) that a run's executor starts at a root whose install record says
  `system`, when the account exists and gives a child its ids (Linux, where containers run). Otherwise it is
  started as before.
- *The plan for its folders* (`account::mounts_plan`): every folder of Fire's the step only reads is shared for
  reading (`Share`); every folder it may write is made if it is not there and is the account's own (`Own`, `0700`:
  the folder itself — what was in it stays Fire's). Nothing above them is passed through: a mount hands the
  container the folder itself, not the way to it.
- *The runtime's `run`* is given `--user <uid>:<gid>` after `--name`, and `--group-add` as D-F19-74 says. An image
  that cannot run as another user fails where it is seen — its exit, judged as the recipe expects — and its
  recipe is the fix.
- *Afterwards* — the container has ended, kept or removed — every folder it could write is given back
  (`GiveBack`), before the step's result is written; one that lies in `engines/` or `models/` is shared again at
  once, so that an engine that runs keeps reading it. The step's outputs say `account`.
- *The owner check, as a build's* (D-F19-69). A container cannot link
  out of a mount, but a folder it may write is the account's own while it runs, and whatever else runs as the
  account — an engine — can reach one that lies in `models/` and put a hard link there. So what was in each
  writable folder before it was the account's is noted (each entry's device and file number: it is Fire's, and
  stays so), and once the container has ended every entry of those folders must be the account's own or one of
  those noted — judged in the give-back's own walk, from the handle that is then given back (D-F19-76). Any other
  entry fails the step (`PATH_REFUSED`), whatever the container's exit; and one that is a name of a file with
  another name — a hard link — is taken out of the folder as the walk meets it, by its name in the folder the walk
  holds, so that neither the share that follows nor an engine's next start opens the file it names to the
  account. Nothing is lost by it: the file keeps its other name. An entry with no other name is left where it is.
- *One walk for each tree.* A writable folder that lies in another of the step's, or is named twice, is noted,
  judged and given back by the walk of the outer one and by no second walk: walked again it would be found
  holding what the first walk has just made the administrator's, and the container's own output would be
  refused.
- *What a step does not give.* The way to the folders — the root and `models/` passed and shared — is an engine's
  start's to give (D-F19-62), not a step's: on a root where no engine has started yet, the account cannot reach
  what a step wrote under `models/` until one does. The share after a step's give-back is for an engine that
  already runs.

**D-F19-78 — A policy does not approve a system change that nobody has verified** (`R-K15-2`; amends
D-F19-11; the knowledge base's requests, `specs/README.md`). `risky_steps: auto` approves by class
and by consent flag, and reads nothing of where a step's recipe came from. The rule is that a derived
driver or system recipe never runs under an automatic policy. So a fourth condition joins D-F19-11's three:

4. no action of class **S3** or **S4** comes from a variant whose provenance is not `verified`.

A plan that fails it is not approved by the policy: the run ends at `REVIEW` as a plan a person must read,
with a reason that names the step, its recipe and the variant's provenance. A person may still approve it,
at a terminal or in the page, where the review says the same words. It holds for every subject, a driver
first: the request names drivers, and the rule is about any S3 or S4 change. *What it needs:*
the action list records, for each action, the provenance of the variant it came from (today a plan does not
carry it), read from the signed release when the list is made and covered by the list's digest. *Tests
first:* over the fake controller, a plan whose S3 action comes from a `derived` variant ends at `REVIEW`
under `risky_steps: auto` with the reason, and the same plan with the variant `verified` is approved, `by:
policy`; a `derived` variant of class S1 or S2 changes nothing. A-F19-41.

**D-F19-83 — The provenance a policy reads is the signed release's, read when the policy approves** (amends
D-F19-78's *What it needs*). D-F19-78 asks that each action record its variant's provenance,
under the list's digest. It is read instead from the signed release when the policy approves, by the
action's recipe and variant. *Why:*
- Recording it in each action changes the bytes, and so the digest, of every action of a `derived` variant. That
  changes the recorded resolutions of five of the fixture releases (`fixtures_unchanged.rs`), whose whole purpose is
  that no action moves by a byte unasked.
- It adds no trust. The release is signed and `plan.json` is not. An approval is made against the release the list
  was resolved from, and the list is resolved again and compared with its digest before anything is carried out.

A recipe or a variant the release does not hold, or a recipe that does not read, counts as not verified. A built-in
action, which has no variant, is never refused for it. *Which release:* the one the plan was
made with, as its `kb_release` records it, and no other. A release in use that is not that one is `ACTIONS_CHANGED`:
the plan is stale, a policy approves nothing of it, and planning again does. So a variant that was `verified` when
the plan was made and is `derived` in the release synced since, or the reverse, never changes what a policy
approved.

*Where it lives:*
- `fire-agent` `policy::unverified(release, steps)` gives the actions of variants not stated `verified`, and
  `policy::unverified_as_planned(release, kb_release, steps)` does so only for the plan's own release.
- `policy::approve_by_policy` takes them, and refuses `CONSENT_MISSING` for an action of class S3 or S4 among them.
  The reason names the action, the variant, the recipe and the provenance, and says a person approves it at the
  review. It checks this after the grant and before the consents.
- `fire setup` passes the actions it resolved.
- The local API's approval of a run it planned (`serve` host) passes the plan's steps, and approves nothing by
  policy when the release cannot be read.

**D-F19-85 — A plan a policy left to a person says why on the page, on each step it left** (makes D-F19-78's
"the review says the same words" hold at the page). A policy's refusal said only on the host's standard error
would leave the page drawing the plan as "Not approved yet", although a person who approves there consents to a
system change that nobody has verified.

- *What is kept.* The policy in force may approve by itself (`risky_steps: auto`). When it does not approve a run
  that the host planned, the host writes its refusal into the run's review as `policy_refusal`. The refusal holds
  the code (`CONSENT_MISSING`, `CLASS_NOT_ALLOWED` or `ACTIONS_CHANGED`) and the policy's sentence. It also holds
  every step of class S3 or S4 whose variant is not `verified`: the step's number, recipe and variant, and the
  provenance that the plan's own release states for that variant (D-F19-83). The provenance is absent where the
  release states none. The host writes the refusal before it tells the page that the planning has ended, so the
  review the page reads then already holds it. Nothing is written when the policy approves, when it leaves every
  plan to a person anyway (`ask`), or when the release cannot be read: in that case the reason is only on standard
  error.
- *Why in the review and not on each step of the plan.* Most variants of today's releases are `derived`. Edge 66,
  the release the page's flows are recorded on, has nothing else. A provenance on every plan step would therefore
  change the bytes of nearly every recorded plan and review (spec F20, D-F20-49), only for what a policy reads.
  D-F19-83 already keeps that reading in the signed release. The refusal is written only where a policy refused,
  from the same reading that refused, so the page shows what the policy read and not a second copy of it.
- *The review stays one document.* The refusal is laid into the document that the planning handed back. It is
  never read back from disk, because a number read back from text can change in its last digit (F09). A pick, or
  a plan made again, writes a new review without the refusal, because the policy was not asked about that plan.
- *Its words.* The host asks the policy about the plan's steps, so its sentence says "step n"; `fire setup` asks it
  about the list's actions and says "action n". One function writes both (`policy::Numbered`).
- *`fire setup` is unchanged.* It says the refusal on the terminal and exits with 16 (D-F19-78). Its review gains no
  member.
- *What the page draws* is spec F13's D-F13-104. *Tests first:* A-F19-48.

**D-F19-86 — A root of the whole machine starts nothing without the engines' account** (amends D-F19-62's
*What is recorded* and D-F19-65's *Without the account*). An engine of a system root runs as the account, or does
not run. The supervisor refuses the start as `SPAWN_REFUSED` before any process exists, a recipe's step and a
container's mounts are refused the same way, and the supervisor's log names the commands that make the account:
`fire install --scope system`, and `fire service install --scope system`, which makes it too (D-F19-61, kept in
the install record as an install's is). A root of one person is unchanged: nothing is looked up there.

- *Why.* The account is what keeps an engine to its own folders; without it an engine ran as the service itself.
  An account removed later, by a clean-up or a restored system, ends in the same refusal, and either command makes
  it again.

- *Ordering for `fire service install`.* Check the manager, the state root and the service program before
  creating an account. Hold the root's writer lock from the final scope check through recording ownership of
  the account. Release it before starting a service that needs the same lock. Refusal by the manager's
  availability check or by the lock leaves the machine's accounts alone.

**D-F19-87 — A root's scope is its record's, and a record that cannot be read is an error** (amends D-F19-62).
Who an engine runs as follows the install record's `scope`. So `fire install` and `fire service install` refuse a
root whose record says the other scope, before anything changes, with exit 2 and the scope the root was made
with; a root without a record is made with the scope asked. A record that cannot be read is no longer taken as a
root of one person. A step, a container's mounts and a supervisor start there are all refused.
Opening the supervisor still permits inspection and cleanup. An account present on the machine cannot
establish which scope an unreadable record required.

**D-F19-76 — On Linux and macOS the acts change what they opened, never a path read twice** (amends how
D-F19-62's, D-F19-63's and D-F19-69's acts are carried out, not what they
do).

- *Why.* An act that reads an entry and then changes it by its path can be raced by whatever runs as the account
  while the folder that holds the entry is the account's: the entry is swapped for a link between the two, and
  the change lands on what the link names. In the give-back's and the share's walk that is a mode changed
  elsewhere on the machine. For `Own` of a folder inside one that is already the account's — a step's
  environment's folders, given after the step's folder — it is the owner.
- *How.* Every act opens what it changes without following a link (`openat` from the handle of the folder that
  holds it, `O_NOFOLLOW`), reads its kind, owner and group from the handle, and changes owner and mode through
  the handle (`fchown`, `fchmod`). The calls are rustix's, as in the helper's held way (F04 D-F04-169): fire-engines
  takes that crate on Linux and macOS, its one new dependency, and no unsafe code with it (the test that holds the
  crate's dependencies to a list, F10 D-F10-4 and D-F10-6, gains it). A walk goes down through the handles it
  holds: each folder is listed from its own handle, each entry opened from it. A link met on a walk is never
  opened: its own owner is changed by its name in the held folder, without following it, and its mode never. What
  cannot be opened as itself — a socket — is treated as a link is. `Seal`, `Pass` and `Own` refuse a link where
  their folder should be.
- *The way to the top of an act.* Every folder above what an act changes is Fire's or the administrator's, never
  the account's to change: that is the invariant D-F19-62's and D-F19-69's plans keep, and it is what made a path
  safe up to its last name. Nothing rests on it any more. An act is handed the state root
  (`EngineAccount::apply`'s first argument); the root is opened once, and every name from it down to what the act
  changes is opened from the folder before it, as an entry of a walk is, none of them followed. A link or
  anything that is no folder on the way refuses the act, and so does a path that is not under the root. Only the
  root itself is opened by its path: the folders above it are the administrator's, and a root that is a link is
  refused at every open of it already (D-F01-54).
- *The mode before the owner.* A give-back changes an entry's mode first — its owner's rights alone, which takes
  the set-user-id and set-group-id bits with it — while the entry is still the account's, and its owner after it.
  Whether a change of owner by the administrator clears those bits differs between systems, and no file is the
  administrator's with them for a moment. The account, still the owner in between, can set them again; so the
  mode is set once more after the change of owner, when it no longer can. *What stays open on a system whose
  change of owner keeps the bits* (macOS): between that change and the second change of mode. It closes with an
  owner in between that is neither the account nor the administrator; named here, owed with macOS's proof on a
  test machine.
- *A give-back seals as it goes.* A folder is the administrator's again, with nothing for group and others, before
  it is listed: from then on nothing that runs as the account can put anything into it, so the walk sees all there
  is. An entry that has gone since its folder was listed is passed over.
- *How deep.* A walk holds one handle for each folder on the way down and goes 256 folders deep; a deeper tree is
  an error, and nothing below is changed. A tree of the account's making can be as deep as the account likes, and
  the walk is not its to exhaust.
- *A step's plan* gives the environment's folders before the step's folder, so that none is given while the
  folder that holds it is already the account's.
- *The owner check and the give-back are one walk* where a step's folder is checked (a build, D-F19-69; a
  `container` step's writable folders, D-F19-75): what an entry is, is read from the handle that is then given
  back, so nothing can be added between the check and the give-back (`EngineAccount::give_back_checked`; an
  account that changes nothing on the machine — a recording one, the machine's stand-in — looks first and gives
  back afterwards).
- *Windows* is D-F19-77's.
- *Proven where.* On Linux and macOS, as the test's own account: the modes of D-F19-62 as before, and A-F19-40 but
  for what only the administrator can do — give to another account, give back. In the pipeline's Linux container,
  as root with the account itself: A-F19-40 whole, and A-F19-27, A-F19-33 and A-F19-38 as before, over the new
  walk. *Waiting for a test machine:* macOS.
- **A-F19-40** For each act — `Seal`, `Pass`, `Own`, `Share`, `GiveBack` — an entry is swapped for a link to a
  folder or a file elsewhere between the act's look at it and its change: what the link names keeps its owner and
  its mode, what was opened is what was changed, and a walk goes on below the folder it opened, not below the
  link. With the link standing there from the start: `Pass` and `Own` refuse it, `Seal` leaves it, `Share` and
  `GiveBack` change the link's own owner and nothing of what it names. The owner check reads a link's own owner.
  With a link one level above what an act names — a folder of Fire's swapped for a link to a folder elsewhere
  that holds the same name — every act is refused, and what the link leads to is as it was; an act on a path
  outside the state root is refused. *(As the administrator.)* A file and a folder with set-id bits are given
  back: when the mode has been changed and the owner not yet, the entry is still the account's and carries no
  such bit; bits set again at that moment are gone once it is the administrator's.

**D-F19-77 — Windows: the access lists through handles** (amends how
D-F19-67's acts and F10 D-F10-86's are carried out, and D-F19-67's last row). D-F19-67's acts have D-F19-76's
question: an act that looks at a path (`symlink_metadata`) and then reads and sets its access list and its owner
by the path (`GetNamedSecurityInfoW`, `SetNamedSecurityInfoW`) can be raced, and a folder the account may modify can hold a
junction, which any account may make and which the two calls pass through. A junction put where an entry was,
between the look and the change, has the service — `LocalSystem` — grant the account rights on what the junction
names, or take ownership of it.

- *An entry is opened from the folder that holds it* (`os::windows::open_in`). `NtCreateFile` with the folder's
  handle as its root and one name — a name with a separator in it would be walked and followed, one with a colon
  would open a stream, so neither is ever asked for — and `FILE_OPEN_REPARSE_POINT`, so a link or a junction of
  that name is opened as itself. What the entry is, a folder or a link, is read from its handle, never from the
  listing that named it. A file is opened with no access to what it holds, so that no other program's open of it
  stands in the way; everything is shared, because what is read and changed is the handle's. Only the state root
  is opened by its path, with the same two flags: the folders above it are the administrator's. This is the
  system's own call and not the helper's way (F04 D-F04-169), which opens each part by its full path and holds
  the parts against renaming: here the folders are the account's, and it may turn an empty one into a junction
  without renaming anything.
- *The second look.* The final path the system gives a handle (`GetFinalPathNameByHandleW`) must be that of the
  folder it was opened from — read as the folder is listed, so a folder renamed under a walk is still the folder
  — joined with the name. An entry the system places anywhere else, or one asked for by a name that is not its
  own (the short name beside a long one), is refused.
- *One entry at a time.* An entry's owner and list are read with `GetKernelObjectSecurity` and written with
  `SetKernelObjectSecurity`, through its handle: that entry, and nothing below it. `SetSecurityInfo` and
  `SetNamedSecurityInfoW` are not used for the acts: each passes a folder's list on to what the folder holds, by
  walking paths of its own. *Measured* on Windows 10 22H2 (build 19045): both rewrote the list of an existing
  child and of a junction child itself, and neither went through the junction; the kernel's call changed the
  folder alone, and a file made in the folder afterwards got the entry from the system as it was made. Nothing
  rests on what the first two do.
- *What is written is bytes Fire made* (`account::lists`): an identifier, a list, a descriptor, and the reading of
  a folder's listing are pure functions over the system's documented layouts, tried on every system, and tried
  against the system's own reading of them on Windows. A descriptor or a list that is not in the documented
  shape stops the act. An entry of a list whose kind Fire does not know — it reads those that allow and those
  that deny — is not such a failure: a grant carries it through unchanged, where it stood, and a give-back
  drops it with the rest.
- *A grant* (D-F19-67's table, unchanged). A link or a junction where its top should be is refused. The top's list
  gets the account's entry as one of its own: its earlier entries of its own are replaced, every other entry
  stays, what came from above stays, and so do the descriptor's two bits that say whether the list is protected
  and whether the system's tools keep its inherited entries (the second is dropped by the system unless it is
  asked for, so it is). Where what is inside gets the rights too — `Own` of a folder, `Share` — Fire passes them
  on itself: every entry under the top gets the entry as one of its own, through its own handle, a folder's with
  the two inheritance flags, so that what is made in it later gets the entry from the system as it is made. A
  link or a junction met on the way is left as it is and never opened below. An entry whose list already says so
  is not written; one with no list at all lets everybody do everything, and is left so.
- *A give-back* (amends D-F19-67's last row). Every entry of the tree, the top first, a folder before it is
  listed: what the account owns becomes the Administrators group's — the owner first, because an owner may always
  write its entry's list — and then the entry's list is **replaced** by a system root's: `SYSTEM` and the
  Administrators group, every right, nothing from above. Replaced, not cleared of the account's entries: the
  account owned the entry, or held the right to write its list (a step's folder gives it full control,
  D-F19-68), and may have put anybody in it — `Users`, which it is a member of, or everybody — and kept its way
  in. The list is the two owners', always: it is not read from the root, so an entry an administrator added to
  the root's own list is not on what is given back. A link or a junction is given back itself and never opened
  below.
- *Nothing is decided by a read the account can still undo.* While
  an entry is the account's, its owner rewrites its list at any moment; and where the account holds every right
  on an entry it does not own, it takes the entry. So a give-back writes the owner when it is the account's,
  writes the list **always** — never because of what it read — and reads the entry again: the entry is given
  back only by a read that finds its owner not the account's and its list the owners', with nothing from above.
  Otherwise it is done again, three times at most, and then the act fails with the entry named: a give-back
  never says an entry is given back that the account still holds.
- *A file with more than one name* (the same review). Whoever may write a folder can make in it another name
  for a file elsewhere on the volume; the system asks no more for it than the right to write that file's
  attributes, and older builds not that. What is written through the name is written to the file. So **a right
  that lets the account write, or change an entry's list or owner — modify, full control, and a step's folder
  made low — is never given to a file with more than one name.** Met on the walk of an `Own`, or in a step's
  folder made low, such a file is left as it is — a link is — and where it is the top of an act that gives such
  a right, the act is refused. **Read and run are given**: the store's built folders are made of other names of
  its blobs (F05) and a model's links are other names of a stored file (F04), and an engine must open them. The
  number of names is read from the handle (`FileStandardInfo`). A give-back takes such a file back as any other:
  it only takes away.
- *How deep.* 256 folders, one handle each, as D-F19-76.
- *A step's folder made low* (F10 D-F10-86; D-F19-68). It was set by its path with the system's passing-on, on a
  folder that is already the account's when it happens: whatever runs as the account could empty the folder and
  make it a junction, and the service would have written full control for the account onto what the junction
  names and everything below it. It is now reached from the state root as an act's top is and refused when it is
  a link; the folder and everything it already holds get the list of a folder of the user's own — the user,
  `SYSTEM`, the Administrators group, nothing from above — and then the low label, each through its own handle,
  opened once more for the label because the right to set one may have come with the list. For Fire's own account
  at user scope the same code runs, and what it leaves is what the system's passing-on left.
- *What stays open.*
  1. *A handle the account already holds* keeps the rights it was opened with. One opened with the right to
     write a list can put an entry back after the give-back; one to a folder can add to it behind the walk.
     Closing it needs every process of the account gone — every engine is the same account (D-F19-59) — or what
     Fire then trusts copied out, not given back. Linux and macOS have the smaller form: an open descriptor
     still reads and writes a file's bytes. Named here; the decision is owed (Q-F19-11).
  2. *An entry whose own list refuses the service* — its owner may write one that does — stops the act with the
     system's refusal: the start or the step is refused, an uninstall says what is left. Taking such an entry with
     the service's privileges is not built.
  3. *A give-back stops at the first entry that fails* — a tree too deep, an entry whose list refuses the
     service, an entry moved between its open and the second look — and what was listed after it stays as it
     was; the act fails, and says so. Carrying on with the entries beside it, and returning the first error at
     the end, is not built yet.
  4. *A file with another name elsewhere* is one file with one list, and a give-back replaces it wherever its
     other name is.
  5. *A name made while a folder was the account's, read afterwards.* A file whose attributes the account could
     already write, linked into a folder while that folder was the account's — a step's folder — can be read by
     the account once that tree is shared for reading, under its other name too: reading is given to a file with
     more than one name. Closing it needs Fire to tell its own names (the store's, a model's links) from any
     other, and give reading only to those. *Closed by D-F19-81.*
- *Proven where.* On Windows, as the test's own account and with no administrator — a junction and a list on
  one's own folder need none: A-F19-43, and F10's tests of a step at low integrity over the new code. *Waiting for
  a Windows test machine, as `LocalSystem`, with D-F19-66 … D-F19-68's proof:* the plan's grants and the
  give-back on the real root with `EverFireEngine` itself — the engine reads `engines/`, its model and its own
  folders and nothing else; a process **running as the account** that swaps an entry for a junction between an
  act's look and its change gets nothing changed on what the junction names; ownership really moves to the
  Administrators group, and an entry `Users` or everybody was put on is gone after the give-back; a step's folder
  made low for the account, with a junction planted in it; what `SetKernelObjectSecurity` passes on on that
  machine's version of Windows (nothing); a tree 257 folders deep refuses, and does not exhaust the service; a
  list that refuses the service refuses the act (item 2).
- *Owed before* the engines' account is used on Windows at all (HR-11).

- **A-F19-43** *(Windows, as the test's own account, for an identifier no machine has.)* For each act — `Pass`,
  `Own`, `Share`, `GiveBack` — an entry is swapped for a junction to a folder elsewhere between the act's look at
  it and its change: what the junction names keeps its owner and its list, what was opened is what was changed,
  and a walk goes on below the folder it opened. With the junction standing there from the start: `Pass`, `Own`
  and `Share` refuse it as a top, a walk leaves it as it is, `GiveBack` gives the junction itself back, and
  nothing of what it names changes. With a junction one level above what an act names every act is refused, and
  so is an act outside the state root. A list set through a folder's handle changes nothing the folder already
  holds, and a file made in it afterwards has the entry. A name with a separator, a stream's name and a short
  name are refused. After a give-back every entry's list is its owners' alone, an entry for everybody that was
  put on one is gone, and the system's own description of the list is the one meant; what the account owns is
  written as the owners' (*as an administrator:* is the Administrators group's). The plan of an instance, act by
  act, leaves the lists D-F19-67 says and the root's, the settings' and Fire's records' untouched. A tree deeper
  than 256 folders is an error. A step's folder made low: it and what it holds are the three owners' and low,
  what the system describes is `own_list`, a junction in it and what it names are as they were, a junction or a
  file in its place is refused; with the folder, or a folder in it, swapped for a junction between the look and
  the change, what was opened is made low and what the junction names is as it was. A give-back whose entry
  shows the owners' list at the look and the account's a moment later leaves the owners' list; an entry changed
  once after its list was written is written again; one changed every time is an error that names it. *(As an
  administrator.)* An entry the account takes between a give-back's look and its list is the Administrators
  group's afterwards. *(As anyone else.)* An entry the test's own account owns cannot be given away, and the
  give-back fails saying so. A file with another name: left as it is by an `Own`'s walk and by a step's folder
  made low, refused as the top of an `Own`, and the file elsewhere keeps its list; read is given to one in a
  built folder of the store, and reaches the blob it is a name of. What the store holds is given reading, not
  running. On every system: the lists, the descriptors and a listing as bytes.

**Proven where** (adds to D-F19-72). *On every system:* the Linux call that makes the account with and without the
groups; which groups a child is given, from what the databases say (a pure function); the `run` array with
`--group-add`; a `container` step over a recording account and the recording runtime (A-F19-36, A-F19-37); when a
refusal to set a child's groups is let through, as a pure function (A-F19-39). *On Linux and macOS, as the test's
own account:* the two sides of A-F19-39 that an ordinary account can reach. *In the pipeline's Linux container, as
root* (`scripts/demo-m8-linux.sh container`): A-F19-38, and A-F19-39 against the kernel's own refusal. *Waiting for
a test machine:* a real AMD or Intel card opened by an engine as `ever-fire`; a real runtime running a `container`
step with `--user`; a user namespace that denies `setgroups`.

- **A-F19-36** The Linux call with `--groups render,video`, with one of them, and without the option when the
  machine has neither. `device_groups_of` gives a child those of the two the account is a member of and that
  exist, and no other group it is in. The `run` array has `--user` and one `--group-add` for each, in that order,
  after `--name`.
- **A-F19-37** Over a recording account and the recording runtime, at a system root: a `container` step's read-only
  folders are shared and its writable ones made and owned before the runtime is asked; the array names the
  account's ids; after the container ended each writable folder is given back, and shared again where it lies in
  `models/`; the outputs say `account`. At user scope, or without the account, nothing is done and the array is as
  before. *(Linux and macOS.)* What was in a writable folder before the step stays, and passes the owner check; an
  entry another account owns that appears while the container runs fails the step with `PATH_REFUSED`, the folder
  is given back all the same, and such an entry that is a hard link is gone from the folder while the file it
  names is still there under its other name.
- **A-F19-38** *(The pipeline's Linux container, as root.)* With `render` and `video` on the machine (made by the
  phase where the image has none), the install's `ever-fire` is in both (`id`, and `device_groups` in the install's
  document); an engine's process has exactly its own group and those two (`Groups:` in `/proc/<pid>/status`) and
  reads a file only `render` may read; a `run` step's program reads it too.
- **A-F19-39** A refusal to set a child's groups is let through only where the start changes nothing of who the
  child is (F10 D-F10-113). *On every system:* the decision — the same user and group, real and in effect, and no
  group to give — and each way it is not. *(Linux and macOS, as an ordinary account.)* A start as the test's own
  account goes on; one with a group to give, with another group or with another user is refused with the
  system's code. *(The pipeline's Linux container, as root.)* From a thread that has given up the right to set
  groups and kept the right to set the user — what a user namespace that denies `setgroups` leaves — a start as
  root itself goes on, a start as `ever-fire` is `SPAWN_REFUSED` with `EPERM`, and a plain change of user from the
  same thread still succeeds: it is the groups that were refused, and no process ran as `ever-fire` in root's
  groups.
- **A-F19-41** (D-F19-78, D-F19-83) Over the fake controller, under `risky_steps: auto`: a plan whose S3 action comes
  from a `derived` variant ends at `REVIEW`, with a reason naming the step, its recipe and `derived`, and
  nothing is carried out; the same plan with the variant `verified` is approved `by: policy`; a `derived`
  variant of class S1 or S2 is approved as before; a person approves the first plan at a terminal.
- **A-F19-49** (D-F19-86) Over a recording account with no account in it, a start at a system root is refused as
  `SPAWN_REFUSED` with nothing done to the root and no process, its log naming `fire install --scope system`; a
  step and a container's mounts are refused the same way; at user scope nothing is looked up (`fire-engines`).
  With the built binary and the machine's stand-in, `fire service install --scope system` exits 4 if another
  writer holds the state lock. It leaves the install record unchanged and neither creates the account nor
  registers the service. When the lock is free, the same command over a root made by
  `fire state init --scope system` creates the account before registering the service. The install record
  says who created the account (`tests/controller`).
- **A-F19-50** (D-F19-87) A start, a step and a container's mounts at a root whose record does not read are refused, with
  nothing looked up and nothing done (`fire-engines`). Through the built binary: `fire install --scope system` and
  `fire service install --scope system` over a root `fire state init` made for one person exit 2, name the scope,
  and leave the record as it was (`tests/controller`).
- **A-F19-48** (D-F19-85) Over the fake controller, under `risky_steps: auto` and `reboot: delegate`, a run is asked
  for through `fire serve` and its S4 step comes from a `derived` variant. The run stays at `REVIEW` and nothing is
  carried out. Its review holds `policy_refusal` with `CONSENT_MISSING` and a sentence that says "step", the
  variant, its recipe and `derived`, and it names that step with its recipe, variant and `derived`. That very
  document, kept as the page's test data, is what spec F13's A-F13-39 draws.

### 10.5 What a start hands the engine to read

§10.2's plan shares `engines/` and `models/` whole, and nothing else. A value of an instance that is a path under
the state root (F10's `path`, whole or after a literal, F04 D-F04-172) can be anywhere under it, and a model's
file is the store's `store/blobs/<sha256>` (F05): the owner's alone, in two folders that are the owner's alone. Without
the decision below, an engine started as `ever-fire` at system scope cannot open its own model; a test that reads a
model it put under `models/` itself and names as text, with a stand-in engine that never opens a path Fire hands
it, does not show it.

**D-F19-79 — The files a start hands the engine are shared with the account, and nothing beside them** (amends
D-F19-62's fourth step, and D-F19-70).

- *Which.* Every `path` value among the arguments and the environment values of the configuration the start
  uses — whole, or after a literal — each once. For a container instance too, whose process is the account's
  (D-F19-70): its runtime mounts each of them read-only (F10 D-F10-104), and a mount hands over the file itself,
  not the way to it, so of the plan below only the shares are carried out and nothing above a mounted path is
  passed through — as for a `container` step (D-F19-75).
- *Only where Fire hands an engine something.* A read is taken only
  in `engines/` or `models/` — no act, as the plan below says: a recipe hands scripts, links and kept folders
  there — or in `envs/`, or below `store/blobs/` or `store/folders/`, with the plan below; a folder the store
  built is a tree, and its share reaches what is in it. A value that names anything else — the settings, the
  admin token, a secret, a run's record, another part of the store (`store/refs/` is handed to no engine), the
  store itself — is not shared and **refuses the start** (`SPAWN_REFUSED`, the path named in the supervisor's
  log), before any act is carried out: it is never passed over in silence, because an engine that then cannot
  open its file should fail with the reason. Nothing produces such a value today — F04 holds a recipe's path to
  `engines/`, `envs/` and `models/`, and a `stored` value becomes a blob or a built folder — but that check is
  the recipe engine's, and this plan is what hands a file to the account the rest of the root is kept from: it
  says itself where such a file may lie, whatever wrote the value.
- *The plan for them* (`account::reads_plan`, a pure function, carried out after D-F19-62's plan and through the
  same trait). A path inside `engines/` or `models/` is shared with its tree already and gets no act. For any
  other: every folder between the root and it — for a model, `store/` and `store/blobs/` — has the rights of
  others taken from its entries (`Seal`) and is passed through (`Pass`: the account's group, `0710`, so the
  account opens what it is given there and never lists the folder); then the path itself is shared for reading
  (`Share`: a file gets the account's group and read for it; a folder, its tree, as `engines/` does). Never
  write. Each act once, the folders outermost first, however many values name the same folder.
- *Nothing beside them.* The store is not shared: a blob no start handed the account stays the owner's alone,
  and the account cannot find one by listing. What a start shared stays readable to the account after its engine
  stopped — every engine is the same account (D-F19-59) — until the uninstall gives the root back (D-F19-63),
  which takes it away with everything else.
- *A path that is not there.* An act that finds nothing where its path is — a folder on the way that does not
  exist — is passed over, the supervisor's log says which, and the start goes on as it did before this decision:
  the engine says what it could not open. (On Linux and macOS a file that is not there, in a folder that is, has
  nothing to share and nothing is said.) Any other refusal of an act refuses the start, as D-F19-62 says.
- *Windows.* The same plan as D-F19-67's entries: nothing for `Seal`, the pass-through entry on each folder for
  that folder alone, and on the file or the tree read and run — read alone for what lies in the store, which
  holds nothing to run (D-F19-77).
- *Proven where.* On every system: the plan as data, and the supervisor over a recording account with the
  stand-in engine opening the file a `path` value names (A-F19-42). On Linux and macOS, as the test's own
  account: the modes. In the pipeline's Linux container, as root with `ever-fire`: the engine reads the blob it
  was handed and no other. *Waiting for a test machine:* macOS; Windows, with D-F19-77.

- **A-F19-42** `reads_plan` for a model's blob: `store/` and `store/blobs/` sealed and passed, the blob shared, in
  that order; for two blobs, the folders once; for a path inside `engines/` or `models/`, nothing; for `envs`
  whole, its share alone; for a folder under `store/folders/`, one share of the tree, and for a file in one the
  folders above it sealed and passed. A read of `secrets.json`, `admin.token`, `config.json`, a run's record,
  `store/other/…`, `store/refs/…`, `store/blobs`, `store/folders` or `store` itself is no plan but a refusal,
  alone or beside a blob. Over a recording account at a system root, a start whose arguments name a blob —
  whole, and after a literal — carries out D-F19-62's plan and then this one, and the stand-in engine reads the
  file it was handed (its log says `read`); a container instance's start carries out the blob's share alone; a
  folder that is not there is said in the log, and the start goes on; an act that is refused refuses the start;
  and a start that names a place Fire hands an engine nothing from is `SPAWN_REFUSED` with no act carried out
  and the path in the log. *(Linux and macOS, as the test's own account.)* After the acts `store/` and
  `store/blobs/` are `0710`, the blob `0640`, and another blob beside it `0600` as before; a built folder handed
  over is `0750` with every folder in it, its files readable by the group, and the folder beside it `0700`.
  *(The pipeline's Linux container, as root.)* An engine as `ever-fire` reads the blob a `path` value names,
  whole and after a literal; it reads no other blob of the same folder, and cannot write the one it reads; and
  once the root is given back, `store/` and `store/blobs/` are `0700` and the blob `0600`, all the
  administrator's with its group.

### 10.6 What a step hands its program to read

§10.5 shares what an engine's start hands it. A `run` step's program is handed paths the same way — F04's executor
turns each `path` value, and each `stored` value (a model's blob, or a folder the store built), into a place on
this machine — but the step's account was prepared with none of them: `account::step_plan` shares only the files
Fire itself hands a step (a build's lock file, beside the step's folder in `tmp/`, D-F19-69). Without the
decision below, at a system root a `run` step that reads a model as the account is refused by the system, as an
engine would be without D-F19-79.

**D-F19-80 — A `run` step's values are shared with the account as an engine's are** (amends D-F19-69).

- *Which.* Every `path` and `stored` value of the step's arguments and environment values — whole, or after a
  literal — as the path the executor hands the program (a `stored` value as the store's), each once.
- *The plan.* `account::reads_plan` (D-F19-79), carried out after `step_plan` and through the same account: no act
  for a path in `engines/` or `models/`, which the step's plan shares whole; for one in `envs/`, below
  `store/blobs/` or below `store/folders/`, the folders above it sealed and passed and the path shared; anything
  else is not shared and **refuses the step** (`SPAWN_REFUSED`, the path named in the step's detail) before any act
  of its plan is carried out. An act that finds nothing where its path is is passed over, as for an engine.
- *Fire's own files for a step* — a build's lock file — stay `step_plan`'s `reads`, shared as before: Fire made
  them beside the step's folder, which the step's plan passes.
- *A `container` step* is handed its folders by mounts (D-F19-75) and is not changed.
- *Linux's confinement of a step* (F10 D-F10-66) handles writes only: what a step may read is the modes', so the
  plan is what lets it read a blob.
- *Proven where.* On every system: over a recording account, a step whose arguments name a blob — whole and
  after a literal — and a folder of `envs/` carries out `step_plan` and then this plan; a step that names a place
  Fire hands a program nothing from is `SPAWN_REFUSED` with no act carried out (A-F19-44). In the pipeline's
  Linux container, as root with `ever-fire`: a `run` step reads the blob it was handed and not the one beside it.
  *Waiting for a test machine:* macOS; Windows, with D-F19-77.

- **A-F19-44** Over a recording account at a system root, a `run` step whose arguments name a stored model —
  whole, and after a literal — carries out `step_plan`, then `store/` and `store/blobs/` sealed and passed and the
  blob shared, once; its outputs say `account`. A step whose value names `config.json` or `store/refs/…` is
  `SPAWN_REFUSED`, its detail names the path, and the recording account saw no act. *(The pipeline's Linux
  container, as root.)* A `run` step as `ever-fire` reads the blob it was handed (`standin: read blob`) and not
  the blob beside it (`standin: could not read other-blob`).

### 10.7 Reading only for the names Fire made

D-F19-77 gives read and run to a file with more than one name, because the store's built folders and a model's
links are such names. It leaves open (its fifth point) a name the account makes itself while a folder is its own —
a `container` step's writable folder that lies in `models/`, a build's folder that becomes an environment — for a
file elsewhere on the volume whose attributes it may write: once that tree is shared for reading, the account
reads the file. On Linux and macOS a tree the account could write is judged before it is shared (a build's
owner check, D-F19-69; a `container` step's, which takes such a link out, D-F19-75), and Linux refuses such a link
to begin with (`protected_hardlinks`); on Windows neither check is made.

**D-F19-81 — A file with more than one name is read by the account only when it is one of the store's files**
(amends D-F19-77's rule).

- *Fire's own names are names of the store's files.* Every name Fire makes for a file — a built folder's file
  (F05 D-F05-34), a model's link (F04 D-F04-130) — is another name of a verified file under `store/blobs/`. So the
  rule needs no record of the names: on Windows, a file with more than one name met by a grant of reading (a
  `Share`, the share of what a start or a step hands over) is given reading only when the file **is** one of the
  store's blobs — the same file, by the volume's serial number and the file's own 128-bit id, read through the
  handles (`FileIdInfo`) — and nothing otherwise, left as it is. A file with one name is as before.
- *How the store's files are known.* `store/blobs/` is reached from the state root as an act's top is, through
  handles, and each entry's id read from its own handle; once per act, and only when a file with more than one
  name is met. A blob is the administrator's alone and only the store writes it, so the account cannot make a
  file one of them.
- *Rights that write* are never given to a file with more than one name, as D-F19-77 says.
- *Linux and macOS* are unchanged: the trees the account could write are judged before they are shared.
- *Proven where.* On Windows, as the test's own account: in a tree shared for reading, a hard link to a file
  elsewhere gets nothing and keeps its list, while a built folder's file — a hard link to a blob of the store —
  is read (A-F19-45). *Waiting for a Windows test machine:* the same with the account itself.

- **A-F19-45** *(Windows, as the test's own account.)* A tree under `models/` holding a hard link to a blob of the
  store and a hard link to a file outside the root is shared: the first gets read and run, and so does the blob
  under its own name; the second gets nothing, and the file elsewhere keeps its list. A built folder under
  `store/folders/` handed over by a start is read through each of its files. A file with one name is shared as
  before.

### 10.8 The same rule on Linux and macOS

D-F19-81 keeps Windows' acts off a file with more than one name that is none of the store's. On Linux and macOS
an act changes the inode it opened — its group and mode (a share, a seal) or its owner (`Own`, a give-back) — so
it reaches every name of that file. *Without a rule:* `Seal` takes others' rights from every file it opens;
`Share` gives every file it meets the account's group and read; `Own` takes its top as it finds it; a give-back
takes back every entry whose user or group is the account's — a blob of the store linked into a step's folder
included. What keeps a planted name out is the judge: a build's folder with an entry that is not the account's is refused (D-F19-69), and a `container`
step's such entry is taken out of its folder when it is a name of a file with another name (D-F19-75). Linux's
`fs.protected_hardlinks`, on by default, keeps an account from linking a file it neither owns nor may read and
write; a machine may turn it off, and macOS has no such protection.

**D-F19-82 — On Linux and macOS too, a file with more than one name is changed only when it is one of the
store's** (amends how D-F19-76's acts are carried out).

- *Which.* An entry, opened as itself, that is no folder and whose file has more than one name (`st_nlink > 1`),
  and a link (or what cannot be opened as itself) whose own name is one of several.
- *The store's files* are `store/blobs/`'s, each by its device and file number, read from the root's handle down
  as an act's top is (`modes::Place`), once per act and only when such an entry is met.
- *`Seal` and `Share`* change such an entry only when it is one of the store's files: the account's group and
  read for a share, others' rights taken for a seal. Any other is left as it is — its owner, its group and its
  mode — wherever its other name is.
- *`Own`* refuses such an entry as its top ("a file with another name is never given to the account").
- *A give-back* takes back such an entry whose user is the account's — it is the account's own file, and left so
  it would stay the account's inside Fire's tree — and, when its user is another's, only when it is one of the
  store's files (the root's give-back at an uninstall takes a shared blob back so). Any other is left as it is.
  This holds for the give-back's top as for what lies below it: a name where a step's folder was, of a file
  elsewhere, is not made the administrator's alone.
  The judge of a build and of a `container` step is unchanged, and still sees such an entry fail.
- *Pass* is on folders, which have one name.
- *Proven where.* In the pipeline's `rust` job on Linux, as an ordinary account (A-F19-46, all but the give-back of
  another's file); in the pipeline's container phase, as root with `ever-fire`, the whole of A-F19-46.
  *Waiting for a test machine:* macOS.

- **A-F19-46** *(Linux and macOS, as the test's own account.)* A tree under `models/` holding a hard link to a
  blob of the store and a hard link to a file outside the root is shared: the blob is the account's group's to
  read under both its names; the file outside keeps its group and its mode. `Seal` of a folder holding a hard link
  to a file outside the root that others may read leaves that file's mode. `Own` of a hard link to a file
  outside the root is refused, and the file keeps its owner. *(As the administrator, with the engines' account.)*
  A step's folder holding a hard link to a file outside the root that is the administrator's and the account's
  group's is given back, and that file keeps its owner, group and mode; so it does when its name is the top of a
  give-back. The account's own file with another name, as the top, is taken back. A blob of the store shared to
  the account and linked into a built folder is the administrator's alone again after the root is given back, and
  after its built folder's name is, as the top.

### 10.9 A give-back on Windows

D-F19-81 keeps Windows' grants off a file with more than one name that is none of the store's. D-F19-77's
give-back, without more, writes the owner of every entry it meets, the top included, when it is the account's, and
replaces its list by the owners' — a file with another name too. Another name of a file may be
anywhere on the volume, and the account can make one of any file whose attributes it may write: the give-back would
then take everybody else's access off a file that is not Fire's. D-F19-82 says the same of the top of a Unix
give-back.

**D-F19-84 — On Windows, a give-back leaves a file with more than one name as it is unless it is the account's
own or one of the store's** (amends D-F19-77's give-back).

- *Which.* An entry opened as itself — the top or one met below it — that is no folder and whose file has more than
  one name, read from its own handle (`FileStandardInfo`), as D-F19-81's rule reads it.
- *Taken back* when its owner, read through its handle, is the account — the account's own file, which left so
  would stay the account's inside Fire's tree — or when it is one of the store's files (`store/blobs/`, by the
  volume's serial number and the file's 128-bit id, D-F19-81), which the root's give-back at an uninstall takes
  back so. Taken as every entry is: its owner written, its list the owners', read again until it is (D-F19-77).
- *Any other is left exactly as it is*: no owner written, no list replaced, wherever its other name is. A junction,
  a link with one name and a file with one name are given back as before.
- *The owner read once decides.* The account can make itself a file's owner only where it may already write that
  file's owner, and so may change the file in any way: a file it so takes after the read stays in Fire's tree as
  any file it could change does, and the judge of a build and of a `container` step still sees such an entry fail.
- *Proven where.* On Windows, as the test's own account (A-F19-47). *Waiting for a Windows test machine:* the same
  with the account itself and the Administrators group as the owners.

- **A-F19-47** *(Windows, as the test's own account.)* The top of a give-back that is a hard link to a file outside
  the root of somebody else's — not the account's, not the store's — is left with its owner and its list, as is
  such a file met below the top. The account's own file with another name, as the top, is given back: its list is
  the owners'. A blob of the store linked into a built folder, given back by the built folder's name as the top,
  is given back too.

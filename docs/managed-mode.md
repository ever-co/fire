---
title: "Managed by a controller"
description: "How a program that looks after machines runs Ever Fire unattended: attaching, the controller's token, the policy it sets and what it can never do, and how the machine's owner takes it back."
sidebar_position: 7
---

A **controller** is a program that looks after machines — [Ever One](/with-ever-one) is the first, but any program
can be one. It runs Fire unattended: it attaches the machine, sets a policy, starts setups, and reads what Fire
measures. It uses the same [command line](/cli) and [local API](/local-api) a person and a script use. There is no
private door, and **Fire contacts no controller**: the controller's own agent on the machine talks to Fire and
carries what it learns wherever it reports.

## Attaching

```text
fire attach --request attachment-request.json --controller-token-out /path/the/agent/keeps --headless --yes
```

Attaching writes one file in the [state root](/state-on-disk), `attachment.json`. It names the controller, holds
its labels and its policy, and the SHA-256 of its token — never the token. Nothing else about Fire changes: the
same commands, the same routes, the same files. There is one attachment at a time; a second controller replaces
the first only after `fire detach`.

The attachment request is a JSON document ([`attachment-request.schema.json`](https://github.com/ever-co/fire/tree/develop/schemas)):

```json
{
  "controller": { "name": "Lab controller" },
  "labels": { "site": "lab-1" },
  "policy": { "risky_steps": "auto", "reboot": "delegate", "updates": "managed",
              "licences": { "accept": true, "restrictions": ["non-commercial"] },
              "share_results": false },
  "telemetry_to_controller": true
}
```

**Labels** are the controller's own words — which site, which pool, its own ids. Fire stores them, shows them to
the holders of a token and writes them into the attachment's log, and does nothing else with them: no rule reads a
label, and a label never enters a plan, a benchmark, a shared result, a log line or the knowledge base. At most 32;
a key is 1 to 63 characters of `a-z 0-9 . _ / -`, a value at most 256 characters, all together at most 4 KiB.
**Labels are not a place for secrets.**

### Installing for the whole machine

A controller's agent installs Fire once for the whole machine, as an administrator, and attaches it in the same
command:

```text
fire install --scope system --method script --release <the release.json placed with fire> \
  --headless --attach-request attachment-request.json --controller-token-out /path/the/agent/keeps
```

The state root is the machine's (`/var/lib/ever-fire` on Linux), its owner's alone; the service is the machine's
— a systemd system unit on Linux, a launchd daemon on macOS, a Windows service — and starts Fire's server at boot as
root (or `LocalSystem`), so a run the controller restarts the machine for is carried on when it comes back. Only an
administrator installs, removes or drives it (`SYSTEM_SCOPE_NEEDS_AN_ADMINISTRATOR` otherwise); `fire uninstall
--scope system` detaches the machine first, then stops and removes the service. See [the service for the whole
computer](/updates).

The engines that server starts do not run as the administrator. The install makes an account for them —
`ever-fire` on Linux, `_everfire` on macOS, `EverFireEngine` on Windows, none of which can sign in — and each
engine runs as it: it may write its own home, cache and temporary folders, read the engines and the models, and
nothing else of the state root. `fire uninstall --scope system` removes the account.
[Confinement](/confinement#for-the-whole-machine) says more.

## The controller's token

Attaching mints a token of the controller's own, `fire_ctl_` and 64 hexadecimal characters. It is shown once — in
the answer of the attach — or written into the new file `--controller-token-out` names, its owner's alone, and
never printed. Fire keeps its SHA-256 and compares a presented token with it in constant time. A rotation
(`fire attach --rotate-token`) ends the old token at once; detaching ends it too.

The token tells the controller's requests apart from the person's: every change to the attachment is recorded with
who made it, `admin` or `controller`.

## The policy

The person's own settings in `config.json` are never changed by an attachment. The attachment's policy holds the
controller's choices, and the **policy in force** takes each part from the attachment where it states one and from
the person's settings otherwise. `fire attachment` and the local API show each part with where it came from.

| Part | Values | What it does |
|---|---|---|
| `risky_steps` | `ask`, `auto` | `auto` approves a setup's plan without a click when a review would have shown it |
| `reboot` | `ask`, `self`, `delegate` | who restarts the machine when a step needs it |
| `updates` | `self`, `managed` | `managed`: only the controller applies a release of Fire |
| `licences` | `{ accept, restrictions }` | plain licences accepted on the operator's behalf, and the restrictions a model may carry |
| `share_results` | `true`, `false` | sharing anonymous results while attached |

**"Automatic" means no click — never "anything".** The policy approves the action list of a plan made from the
knowledge base's signed, reviewed recipes; every action is checked again by the helper that carries it out. There
is no free shell. In user scope, each step that needs an administrator still shows the system's own prompt.

## Setting the machine up without a click

```text
fire setup --intent balanced --headless --idempotency-key <a key of the controller's>
```

Under `risky_steps: auto`, `fire setup` — and a run asked for with `POST /fire/v1/runs` — is planned at the
policy's grant and approved by the policy, as [`fire setup`](/cli#approved-by-the-policy-in-force) says.
`--headless` asks nothing on a terminal. The idempotency key makes a retry after a dropped connection or a killed
process carry the same run on instead of starting another.

A policy never approves a system change that nobody has verified: a step that needs an administrator or a restart,
from a variant that the knowledge base states as `derived` rather than `verified`. Such a run waits at its review
for a person. `fire setup` says why and exits with 16. A run asked for through the local API keeps the policy's
reason in its review, and the setup page shows it on that step: the variant, its recipe, that it is derived, and
that the policy left the step to you.

## The controller's own brain

A controller that runs a compatible endpoint can be the brain of the setups it starts: `fire brain set byok
--base-url <its address> --model <its model> --key-file <a file holding its key>`. The key goes into Fire's secret
store and never into a settings file or a log; `http` is accepted only for the loopback address, `https` otherwise.
This build stores the brain and its key; asking it waits for the network client a brain uses, and until then a
setup that would ask it pauses for its brain, as for any brain that does not answer.

## Restarting in the controller's window

Under `reboot: delegate`, a setup that reaches a restart writes the wait as always and stops, exit 12, with
`hook: service` and `restart_by: controller` in its `waiting_reboot` event — and nothing in the person's profile.
The controller restarts the machine when its own schedule allows. Afterwards the run is carried on by whichever comes
first: Fire's server, which carries such a run on when it starts on another boot, or the controller, with
`POST /fire/v1/runs/{run_id}/resume` or `fire setup --resume <run>`. The second to ask is told `409`: the run is
carried (`OPERATION_IN_PROGRESS`) or has ended (`RUN_NOT_IN_STATE`). On the boot the run waited on, a resume says it
still waits and does nothing.

## An address on the controller's network

Fire listens on the loopback address only. An attachment may name **one more address** — in practice the machine's
address on the controller's private network — so that the controller's consumers reach the model endpoint:

```json
{ "listen_extra": { "address": "10.20.0.7", "port": 3473, "hostnames": ["node-7.lab"] } }
```

- It serves the **model endpoint only** (`/v1/…`): no control plane, no page, no health check — every other path
  is the endpoint's own `404`.
- **TLS 1.3**, with a certificate Fire makes from the machine's own key each time the listener opens. Read the pin
  over loopback — `listen_extra.tls_spki_sha256` in `GET /fire/v1/attachment`, the base64 SHA-256 of the
  certificate's public key — and give it to your consumers: the key never changes, so neither does the pin.
- **A key of the model endpoint on every request** (`POST /fire/v1/keys` makes one; detaching revokes the ones the
  controller's token made). A request with an `Origin` or a `Sec-Fetch-Site` header is refused, `403
  ORIGIN_NOT_ALLOWED`: no browser is a client here. `Host` is the address and port, or one of the `hostnames`.
- The address is a private one (`10/8`, `172.16/12`, `192.168/16`, `100.64/10`, `fc00::/7`) or a loopback address
  other than `127.0.0.1`; anything else is refused when the attachment is made (`EXTRA_ADDRESS_REFUSED`). The port is
  the main listener's unless the attachment names another. It has its own limit of 64 connections.
- `listen_extra.state` says `listening`, `failed` with a reason (`ADDRESS_NOT_HELD`, `ADDRESS_IN_USE`,
  `TLS_FAILED`) — tried again at the next start of Fire — or `closed`. Changes are sent as `attachment` events.
  Detaching closes it. Fire adds no firewall rule: the host's firewall is the controller's.

## What the controller reads, and the releases it applies

The controller reads `GET /fire/v1/metrics` and `GET /fire/v1/telemetry?cursor=` on the loopback address with its
token, as often as it likes: counts, timings and resource use, never a prompt or an answer. With
`telemetry_to_controller: false` those feeds refuse its token, which is how a person's own computer can be attached
without being watched. Every act on the attachment — attach, change, rotation, detach — is an `attachment` event in
the cursor feed, with who made it and the new revision, so a controller that keeps its cursor across a restart of
Fire misses none of them.

**Sharing anonymous results.** While attached, the controller decides the [sharing switch](/privacy) from the moment
it attached: `share_results` when its policy states one, the person's switch otherwise. Nothing measured while the
policy held sharing off is ever sent, and a shared row never carries a label, the attachment's id or the
controller's name. At detach the person's own switch applies again.

With `updates: managed` Fire's own updater stands still, and the controller applies a release it hands over:

```text
fire update --from <the release's folder> --controller-token-file <the token file>
```

Every check a release meets still holds — the signature, the channel, the floor, the health check and the
rollback — so a controller cannot install an older Fire. On a machine-wide install, stop the machine's service
first (`fire service stop --scope system`) and start it again after (`fire service start --scope system`): the
running server holds the files the update replaces.

## Settings the controller holds

A setting the attachment's policy holds — the update mode under `updates: managed`, the sharing switch while the
policy states `share_results` — is shown with its value and no control, and changing it directly is refused,
`SETTING_MANAGED`, whoever asks: the controller changes its policy, not the person's settings. The person changes
the policy with `fire attach --change` or takes the machine back with `fire detach`; both are recorded and sent as
events the controller reads.

## What a controller can never do through Fire

- run anything that is not a step of a reviewed recipe;
- install an older Fire than one this machine already verified;
- read what Fire never records: prompts, answers, names, paths, keys.

## Taking the machine back

```text
fire detach
```

Detaching revokes the keys of the model endpoint the controller made, writes the last line of the attachment's log,
and removes the attachment: its token fails from then on and the policy in force is the person's settings again —
nothing has to be restored, because nothing was overwritten. Fire keeps running. `fire attachment log` keeps the
whole history: who attached the machine, who changed what, and who detached it.

Uninstalling the controller's agent changes nothing in Fire: the machine stays attached until someone detaches it.

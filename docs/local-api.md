---
title: "The local API"
description: "Ever Fire serves a small HTTP API on this machine's loopback address: what it serves today, how to call it, and exactly what protects it — a token on every request, checks against other web pages, and limits on everything a caller can make it spend."
sidebar_position: 10
---

Fire serves a small HTTP API **on the machine it runs on, and only there**. Fire's own page in the browser and the
desktop app reach Fire through it. A [controller](/managed-mode) such as Ever One uses
the same API, and may ask for one more address that serves the model endpoint only.

This page says what the API serves today, how to call it, and — at more length — what protects it. The second
part is the one that matters. A port on your own machine sounds private and is not: every program on the machine
can open it, and so can **any web page you have open**, because a browser will send a request to `localhost` for
whichever page asks. An API that sets up drivers and answers to anyone who can open a socket would be the worst
thing Fire could ship, so this one is built the other way round: it refuses by default, and says why.

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. What is built: the server, its protections, resources for the machine, the
knowledge base, the brains, the model catalogue — as it is and as it is judged for this machine — and a run's
files with its review, the event stream with a run's events, the description of the API, the page served from the
program — Setup and the [dashboard](/dashboard) — and
[the requests that change something](#changing-things-the-writing-routes), each carried out by the command that
owns it: setup runs and their approvals, keys, settings, engine instances, models loaded and unloaded, Fire's own
update, sharing, and ending the server. The telemetry Fire keeps on this machine is served too.

:::

## Starting it

```text
$ fire serve
listening on http://127.0.0.1:3473/fire/v1 (process 4242); the setup page writes through it; every request needs the token in /home/sam/.local/share/ever-fire/admin.token; the model endpoint at http://127.0.0.1:3473/v1 has no model set up and says so to every request
```

`fire serve` needs a state root (`fire state init` creates one) and serves until you stop it. It prints one line
when it listens; with `--json` that line is a document with `address`, `port`, `base_url`, `pid`, `root`,
`endpoint` — where [the model endpoint](model-endpoint.md) is — and `engines`: one entry per model that is set
up, with `serving` and, when it is not, a `reason`. The line is printed once every engine that is set up has
either started or failed to, so it can take as long as an engine takes to load.

| Flag | Meaning |
|---|---|
| `--port <n>` | the port on the loopback address. Default: the port in the settings, 3473. `0` takes any free port and says which |
| `--log-requests` | one line per request on standard error: the method, the route, the status and the reason for a refusal. A line never holds a token |
| `--open` | opens [the setup page](#the-setup-page-and-its-session) once the server listens; on a machine with no state root yet it creates one first |
| `--kb-source <dir>`, `--kb-keys <dir>` | handed to every knowledge-base sync the page asks for, as `fire kb sync` takes them |
| `--artifact-source <dir>`, `--os-standin <dir>`, `--download-rate <n>`, `--profile <file>` | handed to every run the page carries, as `fire setup` takes them — for a release trusted for development only, refused before the server listens otherwise |
| `--telemetry-replay <dir>` | the sampler plays back the recorded card readings of this folder in place of this machine's cards, and every sample says it was replayed ([the command](/cli#fire-serve)) — for a release trusted for development only, refused before the server listens otherwise |

There is **no flag for the address**, on purpose. It is always `127.0.0.1`. The settings file has a `listen`
value; Fire uses its port, and if its address is anything but the loopback address Fire refuses to start rather
than quietly listening somewhere else. No environment variable changes it either.

If the port is taken, `fire serve` exits with code 46 and says so. It does not move to another port.

While it runs with nothing set up and nothing has been asked of it, the server holds **no lock** on the state
root: other commands — `fire kb sync`, `fire plan` — can still write. A server that started an engine, or was
asked by Fire's page to change something, holds the lock for as long as it runs: see
[the lock, and the commands beside the server](#the-lock-and-the-commands-beside-the-server).

**Stopping it.** Interrupt it (Ctrl-C), end it with a termination signal, or close its console: the server
stops accepting, asks each engine to stop, waits the time the engine is allowed, makes certain it has ended,
and exits with code 0. If its process is ended without being asked, the engine still ends with it on Windows
and Linux, and on macOS at the next Fire command.

## Calling it

Every request needs the token from the state root, in the `Authorization` header:

```bash
TOKEN=$(cat "$(fire state --json | jq -r .root)/admin.token")
curl -H "Authorization: Bearer $TOKEN" http://127.0.0.1:3473/fire/v1/status
```

```json
{"api_features":["active","alerts","benchmarks","brain","brain_select",…,"update","usage","web","workloads"],"api_version":"v1","channel":"edge","commit":"a1fcc0e2b3c4","endpoint":{"base_url":"http://127.0.0.1:3473/v1","examples":[…],"models":[{"model":"model.qwen3-5-4b","resident":true,"service_id":"svc_01KA…","serving":true,"slot":"text"}]},"layout_version":1,"machine_id":"mch_01KA…","profile":"release","read_only":false,"schema_version":1,"scope":"user","server_id":"srv_01KA…","setup":{"offers":["plan","undo"],"run_id":"run_01KA…","writer":"self"},"state":"ready","target":"x86_64-unknown-linux-gnu","version":"0.3.0"}
```

That is a machine with one model set up and served. `read_only` is `false` because `fire serve` always serves
[the writing routes](#changing-things-the-writing-routes). `endpoint` is [the model endpoint](/model-endpoint) and
each model it serves; `setup` is [what the page may do now](#what-the-page-may-do-now); `server_id` names this start
of the server. `alerts` appears only while something is wrong ([the event stream](#the-event-stream) lists the
codes), and `operation` only once a long operation has run.

The token file is readable only by you. Anything that can read it is, as far as Fire can tell, you.

## What it serves

Everything is under `/fire/v1`. Within a version, documents only gain fields and `api_features` only gains
names, so a client should ignore what it does not know.

| Request | Returns |
|---|---|
| `GET /fire/v1/status` | what this Fire is: version, machine id, the state of setup, and `api_features`, the list of what this server serves |
| `GET /fire/v1/machine` | the machine profile — exactly what [`fire probe --json`](/machine-probe) prints |
| `GET /fire/v1/machine/class` | the hardware class the knowledge base's rules give this machine, with the release that derived it — exactly what `fire kb class --json` prints |
| `GET /fire/v1/kb` | where the knowledge base stands — exactly what `fire kb status --json` prints |
| `GET /fire/v1/brain` | the brains the knowledge base offers and the one chosen — exactly what `fire brain list --json` prints |
| `GET /fire/v1/catalog` | the model catalogue of the knowledge-base release in use: every model, with its files. After them come the model candidates a person took on this machine, which nobody here has run: each file of one carries `untested`, where it is on the hub (`repo`, `revision`, `file`, `bytes`, `sha256`), what it says it was made from, and its licence as the knowledge base states it. No curated file carries `untested` |
| `GET /fire/v1/catalog/models?slot=&intent=&model=&workload=` | that catalogue [judged for this machine](#the-catalogue-judged-for-this-machine): what fits, how fast, and why not |
| `GET /fire/v1/catalog/untested?search=&limit=` | the release's model candidates, which nobody here has run, as [`fire models --untested`](/cli#fire-models) lists them: the most downloaded first, each with its licence as the knowledge base states it. `search` is words, separated by `+` or `%20` (a slash may be sent as `%2F`), that a candidate's repository or the one it was made from holds, in any letter case; `limit` is 1 to 1000, 20 when absent. A list not on this machine is `409 kb_not_synced` with `CANDIDATES_NOT_FETCHED`: reading fetches nothing |
| `GET /fire/v1/runs` | every run in the state root |
| `GET /fire/v1/runs/{run_id}` | one run, exactly as its `run.json` holds it |
| `GET /fire/v1/runs/{run_id}/plan` | that run's plan, exactly as its `plan.json` holds it |
| `GET /fire/v1/runs/{run_id}/review` | that run's review, exactly as its `review.json` holds it — the document `fire plan --json` printed, with the class it was planned at (`grant`) and every consent its approval needs (`consents`, see [Administrators and restarts](/approvals-and-restarts)) |
| `GET /fire/v1/runs/{run_id}/tuning` | what that run's tuning tried, measured and kept, exactly as its `tuning.json` holds it; `404` until the run has tuned |
| `GET /fire/v1/runs/{run_id}/bench` | the records that run's benchmark added to `bench/results.jsonl`, each as written, under `records`; empty when it measured nothing |
| `GET /fire/v1/runs/{run_id}/journal` | the newest 500 records of that run's journal |
| `GET /fire/v1/benchmarks` | the newest 500 records of `bench/results.jsonl`, in the order written, each as stored, and `total` |
| `GET /fire/v1/sharing` | whether anonymous benchmark results are [shared](/privacy) — exactly what `fire share status --json` prints. While the machine is [attached](/managed-mode) the switch in force is the controller's decision (`decided_by: controller`), and `managed: true` when its policy states `share_results` |
| `GET /fire/v1/sharing/preview` | each envelope the next send would post, as the exact string and its SHA-256, and what will not be sent and why — exactly what `fire share preview --json` prints |
| `GET /fire/v1/sharing/receipts?limit=` | every exchange with the stats ingest, newest first (`limit` 1 to 1000, 100 by default) |
| `GET /fire/v1/metrics` | this server's [figures for scrapers](#telemetry), in the standard text format |
| `GET /fire/v1/telemetry?cursor=&limit=` | the [events](#telemetry) after `cursor`, oldest first, as JSON lines |
| `GET /fire/v1/telemetry/series?metric=&device=\|model=&from=&to=` | one [series](#telemetry), at most 2000 points |
| `GET /fire/v1/usage?days=` | the model endpoint's requests per UTC day and model |
| `GET /fire/v1/events` | the [event stream](#the-event-stream) |
| `GET /fire/v1/openapi.json` | the description of this API, in OpenAPI 3.1 |
| `POST /fire/v1/launch-tokens` | a one-time [launch token](#tokens-for-a-page) |
| `POST /fire/v1/sessions` | a [session](#tokens-for-a-page), in exchange for a launch token |
| `POST /fire/v1/shutdown` | asks the server to [end](#ending-the-server), for the admin token only |

A run is read from its files while whatever is writing it holds the lock: the server needs none. A run id in an
address must be spelled exactly as Fire writes it; any other spelling is an address with nothing behind it.

### What is set up, and what is serving

| Path | What it returns | With nothing set up |
|---|---|---|
| `GET /fire/v1/status` | besides what Fire is: `state` (`new`, `ready`, `degraded`; `setting_up` from `EXECUTE` to `PUBLISH`, `tuning` in `TUNE`, while this server carries a run; and `setting_up` while the setup waits for a restart part-way through, `setup.waiting` saying so) and `endpoint` — the model endpoint's address and, per model, `serving` and a `reason` when it is not, and `untested` for a model candidate nobody here had run before, as the catalogue states it. A model loaded on demand that is not loaded (`ON_DEMAND`) is no fault: `state` stays `ready` | `state` is `new`; `endpoint.models` is empty |
| `GET /fire/v1/residency` | the model endpoint's ledger: per device what the plan may use (`budget_bytes`), what is held and what the machine says is free now; per model its instance, whether it is kept loaded or loaded on demand, its state, its claim, what keeps it busy, when it was last used and unloaded and why, and why its last load was refused (with the start's own code). See [Models loaded on demand](/model-endpoint#models-loaded-on-demand) | `404` / `not_found` on a server without the model endpoint |
| `GET /fire/v1/services` | every engine instance the server owns: its state, its process, its port, its restarts, how it last ended | `{"services":[]}` |
| `GET /fire/v1/active` | which instance serves which model, as it was written | `404` / `not_found` |
| `GET /health` | `200` and no body: a server is there | `200` |
| `GET /ready` | `200` and no body when every model that is kept loaded is served, `503` when one is not | `200` |

`/health` and `/ready` are the **only two paths that need no token** — a program that watches the server has
none — and they say nothing but their status. Everything else needs the token, as before.

The port in `/fire/v1/services` is the engine's own, shown to whoever holds the admin token so that the person
who runs the machine can see what is running. It is not an address for a program: use
[the model endpoint](model-endpoint.md). The engine's secret is in no answer.

### A stored document is sent as it was written

A run's files are text that the planning wrote. The server sends **that text**: it removes the spaces and line
breaks between the tokens and touches nothing else. It does not read a file into a value and print it again,
because a number that goes through a parser can come out different in its last digit — and then the browser
and the command would be showing two plans. So the review at `/fire/v1/runs/{run_id}/review` is, byte for
byte, the line `fire plan --json` printed; a test runs both and compares them as text.

### The catalogue judged for this machine

```bash
curl -H "Authorization: Bearer $TOKEN" \
  "http://127.0.0.1:3473/fire/v1/catalog/models?slot=text&intent=balanced"
```

The answer is the ranking a plan is made from: every candidate for the slot, either **ranked** — with its
memory plan, its estimated speed as a range and how good the evidence for it is — or **kept out**, with every
reason. It is asked for exactly the way a run asks, through the same function, so it cannot rank differently
from `fire plan`.

- `slot` and `intent` are required, once each; `intent` is one of `fastest`, `faster`, `balanced`, `smarter`,
  `smartest`.
- `&model=<id>` shows one model: its best file for this machine under `ranked`, and its files that were kept
  out under `filtered`. A model the release does not hold is `404`.
- `&workload=<id>` ranks for what the model will be used for (`chat`, `coding`, `agent` in the knowledge base
  today); without it, the knowledge base's default. One the release does not define is answered like an intent
  nothing meets: every candidate kept out with `WORKLOAD_NOT_IN_POLICY`. The answer names the `workload` and the
  `task` its quality was judged on.
- **An intent that nothing meets is an answer, not an error.** It is `200` with nothing under `ranked` and
  every candidate under `filtered` with its reasons — the same story `fire plan` tells with exit code 10.

"This machine" is the profile saved in the state root (`fire probe --save` writes it), or, when there is none,
a quick look at the machine made on the spot. The server never measures the machine. `fire plan` does measure
unless told otherwise, so for the two to agree to the last digit, plan from the saved profile:

```bash
fire probe --full --save
fire plan --intent balanced --profile "$(fire state --json | jq -r .root)/machine/profile.json"
```

The class is a resource of its own because it is not a fact of the machine: it is what one release's rules
make of it, and it comes with that release, the rule set's version and any warning the derivation raised. It
is worked out for the saved profile when there is one, and it is the class a plan for that profile is made
with.

`selected` is the brain a person chose — with `fire brain set` or on the setup page — and is absent until one
is chosen; Fire plans with no brain until then.

A brain's `minimum` is given twice: as a sentence, and as `minimum_terms` — each a `fact`, a `comparison`
(`equals`, `at_least`, `at_most`) and a `value` — so that a page can say "8 GiB of memory" in its own words. Each
brain also says what choosing it is: `choice`, the kind `fire brain set` and the page choose it as (`local`, `ever`
or `byok`), and `needs`, what a person must give — `sign_in` for the hosted brain, `terminal` for a key of your own,
with the `command` that chooses it, because the page never takes a key. `choice` is what the knowledge base says
of the brain (its `reach`); a release from before it said so is read by where the brain runs and which brain is
the hosted one.

"Exactly what the command prints" is meant literally. The server calls the same code the command calls, and a
test runs the built program both ways on one state root and compares the two documents.

The description at `/fire/v1/openapi.json` is generated from the same types that produce the responses, so it
cannot describe a field the server does not send. A copy is in the repository at
`crates/fire-server/openapi/fire-v1.json`.

### Telemetry

What `fire serve` keeps of its own run stays on this machine ([what is kept on disk](/state-on-disk)); these
routes are how the dashboard or a scraper on this machine reads it on the loopback address, with the admin token or
a session like every other.

- `GET /fire/v1/metrics` writes `fire_` figures in the standard text format: the processor's and memory's load,
  each card's (by Fire's stable id), each instance's, the model endpoint's requests, tokens and first-byte and
  queue times per model **counted since the server started**, and the build. A figure the system did not give
  has no line at all — never a 0.
- `GET /fire/v1/telemetry?cursor=<seq>&limit=<n>` answers `application/x-ndjson`: the events after `cursor`
  (`minute`, `run`, `benchmark`, `service`, `update`, `kb`, `sharing`, `attachment`), oldest first, at most
  `limit` (1 to 1000, 500 by default). An `attachment` event says what was done to the
  [attachment](/managed-mode) — `op` (`attach`, `change`, `rotate`, `detach`), `by` (`admin` or `controller`),
  `attachment_id`, `revision` and `attached` — and never a label, the controller's name or anything of its
  token; read `GET /fire/v1/attachment` for the rest. Your next cursor is the last `seq` you received. When your cursor is older than the
  oldest event kept, the first line is `{"seq":null,"kind":"gap","data":{"from":…,"to":…}}`, so you know what
  you missed.
- `GET /fire/v1/telemetry/series?metric=&device=|model=&from=&to=` gives one series: `metric` is one of
  `cpu.busy_percent`, `memory.available_bytes`, `memory.total_bytes`, `device.utilization_percent`,
  `device.memory_used_bytes`, `device.memory_total_bytes`, `device.temperature_celsius`, `device.power_watts`,
  `storage.models_free_bytes`, `usage.requests`, `usage.completion_tokens`, `usage.first_byte_ms.p50`,
  `usage.generation_tps.p50`; `device` names the card of a `device.` metric and `model` the model of a `usage.`
  one (never `key`: a parameter of that name is refused as a credential in the address); `from` and `to` are
  RFC 3339 moments in UTC (`:` may be sent as `%3A`), the last hour by default. A short recent range is read
  from the ten-second samples, a longer one from the minutes; a moment with no figure is left out.
- `GET /fire/v1/usage?days=<n>` sums each UTC day's minutes per model: requests, errors (`4xx`, `5xx` and the
  engine's own), the tokens engines stated (absent when none did — Fire counts no token itself), and the time
  to first byte and the generation speed read from fixed buckets (`"from": "buckets"`).

What a card's figures come from: NVIDIA's management library (busy, memory, temperature, power) on Windows and
Linux; on Windows, for every vendor, the graphics performance counters (busy, memory in use, and a discrete
card's own memory); on Linux, the files the kernel's driver writes for the card (AMD's: busy, memory,
temperature, power); on a Mac, the graphics device's statistics (busy, memory in use). Anything else — an Intel
card's busy share on Linux, a temperature on Windows that is not NVIDIA's — needs an administrator, and is
absent. Each engine instance's resident memory and its share of one logical processor come from its own process,
read at most one sampling period ago.

A query parameter these routes do not declare, one named twice, or a value that is not one of its kind is
refused with `QUERY_INVALID`. While `fire serve` keeps telemetry, the event stream also carries a `sample`
event after each reading: the reading itself, every figure it has.

### The event stream

`GET /fire/v1/events` is a stream of server-sent events:

```text
event: hello
data: {"api_version":"v1","heartbeat_s":15,"lifetime_s":900}

: keep-alive

id: 1
event: …
data: {…one JSON document on one line…}

```

The first event is always `hello`. It says the stream is open, how often a `: keep-alive` comment arrives when
nothing else does, and after how long the server ends the stream; a reader then connects again.

After that the stream tells what a run does — while a plan is being made by `fire plan` in another terminal,
for example, and while `fire setup` carries it out. Each event carries the run's id, the journal line it stands
for (`seq`) and its time:

| `event:` | Says |
|---|---|
| `state_entered` | the run moved from one state to the next (`from`, `state`) |
| `question_asked` | a question was put for a slot (`slot`, and the prepared question's id) |
| `candidate_chosen` | a candidate was chosen for a slot (`slot`, `candidate`, `by`) |
| `choice_refused` | a choice was refused (`slot`, `candidate`, the `code` of the check) |
| `slot_undecided` | a slot was left without a choice (`slot`, `cause`) |
| `review_ready` | the review is in the run's folder and can be fetched (`plan_revision`, `complete`) |
| `approved` | the plan was approved (`max_class`, the class granted; `consent`, the flags given) |
| `step_started` | an action of the plan started (`n`, its number; `recipe`, `step`, `kind`) |
| `elevation_requested` | action `n` is about to ask for an administrator, and `prompt` says where: `system` (a dialog of the operating system) or `terminal` (the terminal Fire was started from). Nobody is asked, and this is not sent, when Fire runs as an administrator already |
| `progress` | a download of action `n` is `done` bytes of `total`, at most four times a second, and once more when it is whole. It stands for no journal line: it carries the `seq` of its action's `step_started`, and only the process that carries the run sends it |
| `step_finished` | action `n` ended (`result`, and the `code` when it failed) |
| `service_state` | in place of `step_finished` when a service action ended well: the instance (`service`) and its `state` |
| `waiting_reboot` | in place of `step_finished` when action `n` wrote that the run waits: `until` is `boot` (a restart) or `sign_in` (signing in again), `hook` says whether Fire carries the run on by itself afterwards (`set`), the person does (`none`), or Fire's service and the controller do, with nothing set in a profile (`service`); `restart_by` says who restarts the machine: `person`, `fire` or `controller` |
| `undo_applied` | an action's effect was taken back, or a model file was kept on purpose (`undo_ref`, `kept`) |

The server also tells two documents of its own, whole, each time one says something new — about once a second at
most, and never for a document that has not changed:

| `event:` | Says |
|---|---|
| `status` | the whole `GET /fire/v1/status`: its state, the setup, the operation in hand with its progress, the endpoint, and `alerts` |
| `services` | the whole `GET /fire/v1/services`: each engine instance's state, process, port, restarts and how it last ended |
| `attachment` | the attachment to a controller changed — attached, changed, its token rotated (the view says the revision and nothing about the token), detached: the whole `GET /fire/v1/attachment` |

`alerts` in the status lists what is wrong now, each with a `code`, a `sentence`, the moment it was first seen
(`since`) and, where it is about one engine instance, its `subject`: `PROFILE_CHANGED` (the hardware changed since
the models were planned), `MODEL_NOT_SERVED` (a model set up is not served, for a reason other than being loaded on
demand), `MODEL_DEGRADED` (an engine instance is degraded), `KB_EXPIRED` (the knowledge base in use has expired).

An event holds ids, codes, words of closed lists and the names of states — never what was sent to a model,
what a model wrote, or the words of a question. The stream tells what happens from the moment the server
started; for anything earlier, read the run's journal, where every line has the `seq` its event carries.

Read the stream with `fetch`, not with the browser's `EventSource`: `EventSource` cannot send the
`Authorization` header, and Fire does not accept a token anywhere else.

### Tokens for a page

A web page must never hold the admin token. Instead:

1. A program that can read the admin token asks for a **launch token**: `POST /fire/v1/launch-tokens`. It is good
   for sixty seconds and for one thing.
2. The page exchanges it for a **session**: `POST /fire/v1/sessions` with the launch token in the `Authorization`
   header. The launch token is spent by this — and by being shown anywhere else.
3. The page uses the session token from then on. It lasts twelve hours, or until the server stops, whichever
   comes first, and it is never written to disk. A session can read, and can call every
   [writing route](#changing-things-the-writing-routes) but one: it cannot [end the server](#ending-the-server).
   Nor can it make a launch token, which needs the admin token, or another session, which needs a launch token.

Neither request has a body. The launch token's answer also names the server it opens a session on,
`server_id` — the same `srv_…` id `GET /fire/v1/status` gives. Every start of `fire serve` has a new one, so a
program that opened a session can tell when the server it opened it on has been replaced. `fire open` does both for you and hands the page its launch token in the address's
fragment, which is never sent to a server: `http://127.0.0.1:3473/#launch=<token>` ([the command](/cli#fire-open)).

### What the dashboard reads and changes

| Path | What it does |
|---|---|
| `GET /fire/v1/capabilities` | each model that is set up, in the order of `active.json`: whether it is kept loaded, whether it serves and why not, its context, the plan's estimate of its speed, and its newest local benchmark record. Records without a `machine_id` count as local. |
| `GET /fire/v1/models` | every file the store keeps: its size, what it is, the slots that serve it, and the runs whose undo would remove it. A model file is removed by undoing such a run |
| `GET /fire/v1/settings` | the settings a person may change here, each with `writable`: `keyless_loopback`, `updates_mode`; and, drawn only, `models_dir` and `cors_origins` |
| `POST /fire/v1/settings` | changes `keyless_loopback` and/or `updates_mode`; answers the settings as they read then |
| `POST /fire/v1/services/{service_id}/start`, `/stop`, `/restart` | starts, stops or restarts an engine instance — its model loaded or unloaded, as `fire models load\|unload` does; a stop holds until a start or until Fire starts again |
| `GET /fire/v1/services/{service_id}/logs` | the newest 200 lines of what the instance printed, each as written |

Each instance, model and key in `GET /fire/v1/services`, `/residency` and `/keys` lists the acts Fire would accept
for it now in `offers` (`start`, `stop`, `restart`, `load`, `unload`, `revoke`); the page draws exactly those.

With `keyless_loopback` on, a program on this machine may call the model endpoint without a key: a request with no
`Authorization`, no `Origin` and no `Sec-Fetch-Site` header. A browser always sends one of those, so a web page is
always asked for a key.

### Ending the server

`POST /fire/v1/shutdown`, with the admin token and no body, asks the server to end in order — exactly as an
interrupt in its terminal does: a run it carries is cancelled and waited for, the event streams end, and every
engine is stopped before the process exits by itself. It answers `202` with `{"server_id"}` before it begins.
A session cannot ask it, so the page can never stop the server it is talking to; it is how a program with no
console to interrupt (the desktop app, a service) ends Fire. `api_features` names it `shutdown` where it is served.

### Fire's own update

`GET /fire/v1/update` is the update document — what `fire update --check --json` prints: the mode and the channel
followed, the release running, when Fire last checked and what failed, the newest release verified and what applies
to it (`ask`, `auto`, `notice`, `refused` with its reason), an update in hand (`phase`, `deadline`), how the last
attempt ended, how Fire was installed and whether it may update itself, and `offers`: what may be asked now, in the
order `check`, `apply`, `channel`. `api_features` names it `update`. `running` is the Fire that answers, with its own
version, sequence and trust: after an update is applied and before Fire restarts, it is still the release before,
and the new one is the last attempt's `to`.

| Route | Body | Answers |
|---|---|---|
| `POST /fire/v1/update/check` | none | `202`, an operation of kind `update_check` |
| `POST /fire/v1/update/apply` | `{ "sequence", "allow_layout"?, "downgrade"? }` | `202`, an operation of kind `update` |
| `POST /fire/v1/update/channel` | `{ "channel" }` | `200`, the update document |
| `POST /fire/v1/update/commit` | `{ "sequence" }` | `200`, the update document — the watchdog's |

An apply names the release the person was shown by its sequence; another newest one is refused. While updates are
managed both are `409` / `UPDATES_MANAGED`, and while a run is carried `409` / `OPERATION_IN_PROGRESS`. With the
per-user service registered, the release goes on probation: the server starts the previous release's watchdog
outside the service and ends; the watchdog starts the service with the new release and commits it once it serves
what was ready before, or puts the previous release back. Without the service, the server says `restart_needed`.
`Status.state` is `updating` from the swap to the commit. The server checks by itself five minutes after it starts
and once a day after that, while `updates.check` is on. Events: `update.available`, `update.applying`,
`update.applied`, `update.failed`.

### Is this my Fire?

`fire open` sends the admin token only to a server that has proved it holds it. It asks `GET /health` with a
header `Fire-Challenge: <64 random hexadecimal characters>`; a Fire server answers with `Fire-Proof`, an
HMAC-SHA256 keyed by the SHA-256 of the admin token over the port it is bound to and the challenge. Anything else
on the port — a program that took Fire's port while Fire was stopped — cannot make that value, and a program that
forwards the challenge to Fire on another port gets a proof for that other port, which is refused. `/health`
without the header answers as it always has.

## The setup page and its session

`fire serve` serves the setup page itself — the page that holds Setup and the [dashboard](/dashboard) — from bytes
compiled into the program: `GET /` is the page and `GET /assets/<name>` each of its files. Nothing is read from
disk to serve it, so no other program on the machine can swap the page's code. These are the only paths besides `/health` and `/ready` that need no token — a
browser's navigation cannot carry a header — and the page's files hold nothing about your machine: they are the
same bytes in every copy of this build. Everything the page reads afterwards needs its session, like any other
request.

The page is opened at `http://127.0.0.1:<port>/#launch=<token>`, by [`fire serve --open`](/cli#fire-serve) or
[`fire open`](/cli#fire-open). The part after `#` is never sent to any server, proxy or log; the page reads it
before it does anything else, removes it from the address bar and from the history, and exchanges it for a
[session](#tokens-for-a-page), which it keeps in memory only. A page that is reloaded, or opened without a fresh
address, has no session and says how to get one: `fire open` again.

The page and its files are served with a content-security policy that lets them load and connect to this server
and nothing else, with no inline script and no inline style, and they may not be framed. A request for the page
from another site — a link, a frame, a script of another page — is refused (`Sec-Fetch-Site` of `cross-site` or
`same-site`); so is a re-pointed host name.

### What the browser can and cannot be trusted with

- **The page never holds the admin token**, and never sees a password: when an action needs an administrator,
  the system asks you itself (see [Administrators and restarts](/approvals-and-restarts)), and the page only says
  where to look. No route takes a provider's API key; `fire brain set byok` keeps one in the system's keychain.
- **One secret crosses the page:** a key for the [model endpoint](/model-endpoint) that you make there. It is in
  the answer that makes it and nowhere else, ever; the page holds it in memory until you leave it.
- **The page can change the machine** — that is what it is for — but only by asking for what a command could do,
  and an approval names only the digest of the action list it was shown: a list with another digest is refused.
- **What it does not defend against:** a program running as you can make a launch address the way `fire open`
  does, because it can read the admin token. And the page is only as trustworthy as the browser it runs in: an
  extension you installed that can read every page can read this one, and act with its session. That is the price
  of a setup in the browser.

## Changing things: the writing routes

`fire serve` runs with a part of its own that owns runs: each request that changes something is handed to it as
one typed command, and it carries that command out through the same function the command line calls — `fire kb
sync`, `fire probe --save`, `fire brain set`, `fire auth login`, `fire plan` and `fire setup`, `fire undo`, `fire
keys`, `fire models`, `fire update`, `fire share` — with the same checks and the same refusals. A request can do
nothing a person at the terminal could not.
The server's own code still writes nothing, takes no lock and starts no program; a test reads its source and fails
if it ever does.

Every writing route is a `POST`, needs a token, and passes the checks below. Its body, when it takes one, is
JSON of at most 16 KiB with exactly the fields listed — an unknown field, a missing one or a value outside its
word list is `400 BODY_INVALID`, and the message never repeats what you sent. One UTF-8 byte order mark before the
JSON, which Windows PowerShell puts before what it pipes into another program, is skipped.

| Route | Body | Answer | As |
|---|---|---|---|
| `POST /fire/v1/kb/sync` | — | `202` an operation | `fire kb sync`, with the server's `--kb-source` and `--kb-keys` |
| `POST /fire/v1/kb/candidates` | — | `202` an operation of kind `kb_candidates` | the model candidates of the release in use, fetched and checked against its signed manifest, from the server's `--kb-source` when it has one; no release is synced. A release with none fails with `CANDIDATES_NONE` |
| `POST /fire/v1/machine/profile` | — | `202` an operation | `fire probe --full --save` (with `--profile`, the recorded machine is saved instead) |
| `POST /fire/v1/brain/selection` | `{"kind", "id"?}` | `200` the brain as stored | `fire brain set`; a brain this machine cannot use is `409 BRAIN_NOT_READY`: below its minimum, the hosted brain without a sign-in, a key of your own (set that one in a terminal) |
| `POST /fire/v1/auth/device` | — | `202` an operation of kind `sign_in` | `fire auth login` |
| `POST /fire/v1/auth/sign-out` | — | `200` | `fire auth logout` |
| `POST /fire/v1/runs` | `{"kind":"setup", "intent", "workload"?, "model"?, "max_class"?, "device"?, "slots"?}`, and an `Idempotency-Key` | `202` the run's record, planned to its review | `fire plan`, for the saved profile — saved first when there is none, or when the machine changed |
| `POST /fire/v1/runs/{run_id}/picks` | `{"slot", "model"}` | `202` the run's record; the review is written again | `fire plan --model` for a run in review |
| `POST /fire/v1/runs/{run_id}/answers` | `{"question", "option"}` | `200` the run's record; the run is carried on to its review | answering the question a run waits on |
| `POST /fire/v1/runs/{run_id}/approval` | `{"actions_sha256", "consent": [], "reboot"?: "later" \| "now" \| "delegate"}` | `202` the run's record; the run is carried out | `fire setup`'s approval |
| `POST /fire/v1/runs/{run_id}/cancel` | — | `202` the run's record; it ends `CANCELLED` | an interrupt of `fire setup` |
| `POST /fire/v1/runs/{run_id}/resume` | — | `202` the run's record; the run is carried on | `fire setup --resume` |
| `POST /fire/v1/runs/{run_id}/restart` | — | `202` the run's record; the helper restarts the machine | `fire setup --reboot now`, for a run waiting for a restart whose approval granted S4 |
| `POST /fire/v1/runs/{run_id}/undo` | `{"models": false}` | `202` an operation of kind `undo` | `fire undo <run> [--models]` |
| `POST /fire/v1/keys` | `{"name"}`, and an `Idempotency-Key` | `201` the key — its text shown this once | `fire keys create` |
| `POST /fire/v1/keys/{key_id}/revoke` | — | `200` the key as listed | `fire keys revoke` |
| `POST /fire/v1/sharing` | `{"results"}`: `true` or `false` | `200` the sharing document, as `GET /fire/v1/sharing` answers it | `fire share on` and `fire share off` |
| `POST /fire/v1/sharing/send` | — | `202` an operation of kind `share`; each exchange leaves a receipt | `fire share send` |

`slots`, in a run's body, names the slots to plan by the knowledge base's words, each once, as `fire plan --slots`
takes them; without it, `text`. A word that is no slot, an empty list or a slot named twice is `400 BODY_INVALID`.

Four readers come with them: `GET /fire/v1/workloads` (what a model can be for, in the release's words),
`GET /fire/v1/machine/calibration`, `GET /fire/v1/undo` (the runs that still have effects, and which of them may
be undone now — the order is Fire's to apply, never the page's) and `GET /fire/v1/keys`.

A command on a run that is not in a state that takes it — an approval outside the review, a cancel of a run the
server is not carrying, a restart of a run that does not wait for one — is `409 RUN_NOT_IN_STATE`; read the run
again. An approval with another digest is `409 approval_needed` / `ACTIONS_CHANGED`, one without a consent its
review lists `CONSENT_MISSING`. A run's own outcome — a failed action, a declined prompt, a restart it waits for
— is never the answer to a request: the request was accepted, and the outcome is the run's state and its events.

### The attachment to a controller

A machine can be attached to a controller — a program that looks after machines ([Managed by a
controller](/managed-mode)). The attachment has five routes, each the call `fire attach` and `fire detach` make:

| Route | Body | Answer | As |
|---|---|---|---|
| `GET /fire/v1/attachment` | — | `200` the attachment and the policy in force, each part with its `source` (`settings` or `attachment`); `attached: false` with the policy when there is none | `fire attachment` |
| `POST /fire/v1/attachment` | an attachment request, and an `Idempotency-Key` | `201` `{ "attachment", "controller_token" }` — the token shown this once | `fire attach --request` |
| `POST /fire/v1/attachment/change` | any of `controller`, `labels`, `policy`, `telemetry_to_controller`, `listen_extra` | `200` the attachment | `fire attach --change` |
| `POST /fire/v1/attachment/controller-token` | —, and an `Idempotency-Key` | `201` `{ "controller_token" }`; the old one ends at once | `fire attach --rotate-token` |
| `POST /fire/v1/attachment/detach` | — | `200` the view, `attached: false`; not attached, the same | `fire detach` |

Attaching mints a **controller token**, `fire_ctl_` and 64 hexadecimal characters. Fire keeps its SHA-256 in
`attachment.json` and nothing else; the server reads the digest again whenever that file changes. The controller
token is accepted wherever the admin token is — the resources, the writing routes, the event stream — except
where a launch token or a session is minted, and never on the model endpoint, which takes its own keys. A key the
controller makes (`POST /fire/v1/keys` with its token) is recorded as the controller's and is revoked when it
detaches. A session (the page) reads the attachment and changes nothing: the four writing routes answer it with the
one `401`. Every change is recorded with the token that made it (`changed_by: admin | controller`) in
`attachments.jsonl`, and sent on the event stream as an `attachment` event whose data is the view.

With `telemetry_to_controller: false` the controller token is refused `GET /fire/v1/metrics`,
`/fire/v1/telemetry` and `/fire/v1/telemetry/series` — `403 TELEMETRY_NOT_SHARED` — and nothing else changes; the
admin token reads them as before. While the attachment says `updates: managed`, the update document says `mode:
managed` and the update routes refuse every token.

`Status.attachment` is the same view. Attaching while attached is `409 ALREADY_ATTACHED`; a change or a rotation
while not attached `409 NOT_ATTACHED`; a request that does not read, or labels outside their limits, `400
BODY_INVALID`; an extra address that is not a private network's `400 EXTRA_ADDRESS_REFUSED`. A retried attach or
rotation with the same `Idempotency-Key` is `409 IDEMPOTENCY_KEY_REUSED` and shows no token: a controller that
lost the answer rotates the token with the admin token.

### Long operations, one at a time

A sync, a measurement, a sign-in, an undo, and planning or carrying a run take longer than a request should: each
is answered `202` at once and followed on [the stream](#the-event-stream). A command on a run answers with the
run's record; anything else with an **operation**:

```json
{"op_id":"op_01KA…","kind":"kb_sync","state":"running","started":"2026-11-16T10:02:11Z"}
```

`kind` is `kb_sync`, `kb_candidates`, `profile_save`, `sign_in`, `undo`, `update_check`, `update` or `share`; `state` goes from
`running` to `succeeded` or `failed`;
a failed one holds the `error` document the command would print, and an undo's `result` is what `fire undo
--json` prints. `GET /fire/v1/status` holds the operation in hand, or the last that ended. While one runs — or a
run is being planned or carried — a second is `409 OPERATION_IN_PROGRESS`, and `holder` names what holds the
server. A quick command — a cancel, an answer, a brain, a key — is answered when it is done.

### Sending a request twice

`POST /fire/v1/runs` and `POST /fire/v1/keys` need an `Idempotency-Key` header of 16 to 64 letters, digits, `_`
and `-`. A run request sent again with the same key and the same body — after a dropped connection, or after the
server restarted — answers `200` with that run as it is now; with another body, `409 IDEMPOTENCY_KEY_REUSED`. A
key request sent again gets `409 IDEMPOTENCY_KEY_REUSED`, never a second key and never the first one's text
again. Every other route reaches the same state when it is sent twice: an approval repeated as it was is `200`,
and with anything different `409 ALREADY_APPROVED`; a cancel of a run that ended is `200` with the run.

### Loading and unloading a model by hand

`POST /fire/v1/models/{model}/load` and `POST /fire/v1/models/{model}/unload` take no body (`Content-Length:
0`) and no `Idempotency-Key` — sending one twice reaches the same state — and answer `202` with the ledger as it
is once the load or the unload has been asked; the load itself is followed on `GET /fire/v1/residency`. A load
is subject to the ledger as a request's is: what it unloads for room, or why it was refused, is in the view. A
model kept loaded that is unloaded by hand stays unloaded until it is loaded by hand or the server starts
again. A model that is not set up is `404` / `MODEL_NOT_CONFIGURED`; while the server carries a run, whose
engines are stopped, `409` / `OPERATION_IN_PROGRESS`. `fire models load|unload` sends the same requests.

### What the page may do now

`fire serve` always serves the writing routes, so `GET /fire/v1/status` says `read_only: false` and has `setup`,
which the page draws its buttons from instead of deciding them:

| Field | Meaning |
|---|---|
| `run_id` | the setup run the page is about: the one being carried; else the newest setup run — the one you acted on last. A new plan from the page closes every older plan nobody approved: it ends `CANCELLED`, its journal says which run took its place, and it is offered nothing |
| `waiting` | what that run waits for: `approval`, `question`, `reboot`, `brain` |
| `offers` | the commands the server would accept now, in this order: `plan`, `pick`, `answer`, `approve`, `cancel`, `resume`, `restart`, `undo`. `plan` is a new run, offered whenever one would be accepted |
| `rerun` | present when the machine's hardware changed since the run that set it up was planned: `reason` (`PROFILE_CHANGED`) and two fingerprints, `planned_for` and `now`, which say nothing but that it changed |
| `writer` | `self` when this server holds the state root's lock, `other` (with `holder_pid`) when another Fire command does |

Two events join the stream: `operation`, each time an operation starts or ends, and `setup`, each time what the
page may do changes — so a page never polls. Each comes after the run's events that led to it.

### The lock, and the commands beside the server

The server takes the state root's single-writer lock at the first request that changes something, and keeps it
until it stops. When another Fire command holds the lock — a `fire setup` in a terminal, a resume after a restart
— a writing request is `409 state_locked`, with that command's process id. Once the server holds it, `fire
setup`, `fire undo` and `fire keys create|revoke` in a terminal ask the server to do what they would have done,
after the server has proved it is this state root's ([the command line](/cli#a-command-beside-the-server));
`fire plan` and the other commands that write are refused with `state_locked` until the server stops.

### While the server carries a run

Before a run it carries starts its first engine, the server stops every engine it serves — the run's plan
replaces them, and two copies of one model in memory are what no memory plan allows for — and when the run or an
undo ends it starts what `active.json` names now: the new configuration after a run that is `DONE`, the old one
otherwise. A run another process carries is not stopped for. When the server is asked to stop while it carries a
run, the run is cancelled as `fire setup`'s is, the server waits for it to end, and then stops.

## What protects it

Each of these is a check the server makes on **every** request, in this order. The first one that fails is the
answer.

| # | Check | What it stops |
|---|---|---|
| 1 | **Loopback only.** The server listens on `127.0.0.1` and nowhere else | another machine on your network connecting at all |
| 2 | **A limit on everything.** Header size, connections, streams and waiting time each have a ceiling | a program on your machine exhausting the server by sending too much, too slowly or too often |
| 3 | **A small body, or none.** A request that announces a body above 16 KiB is refused without reading it, before the token; a reader that is sent any body is refused | large uploads, and a whole family of parsing mistakes |
| 4 | **`Host` must be this server.** `127.0.0.1:<port>` or `localhost:<port>`, nothing else | a web page whose own address has been re-pointed at your machine (DNS rebinding) — it still sends its own name |
| 5 | **`Origin` must not be another page.** A request that says it comes from another site is refused | a web page making your browser send a request to Fire (a cross-site request) |
| 6 | **No token in the address.** A request with a credential in its URL — or, for a WebSocket opening, among the sub-protocols it offers — is refused, whether the credential is right or not | tokens leaking through browser history, proxy logs and `Referer` headers, and to the engine a session's sub-protocols are passed to |
| 7 | **The token.** Compared in constant time; a missing, wrong, expired or already-used token gets one identical answer | a program without the token reading anything, or learning anything from how it was refused |
| 8 | **The path, then the method.** Exact match; a reader answers `GET` only and a writing route `POST` only | anything that is not on the list above |

Checks 4 and 5 come **before** the token on purpose: a request relayed by a hostile page is refused whatever
token it carries. Check 7 comes before check 8, so a caller without a token cannot even learn which paths exist.

A request that changes something passes five more, after the path:

| # | Check | Past it |
|---|---|---|
| 9 | a `Content-Length` is stated (`0` where the route takes no body) | `400 LENGTH_REQUIRED` |
| 10 | the body arrives in time | `408 REQUEST_TIMEOUT` |
| 11 | `Content-Type` is `application/json` — or absent where the route takes no body | `415 MEDIA_TYPE_NOT_ALLOWED` |
| 12 | a browser's request says it comes from the page itself (`Sec-Fetch-Site: same-origin`) | `403 ORIGIN_NOT_ALLOWED` |
| 13 | the body reads as the route's own type | `400 BODY_INVALID` |

Another web page cannot send a JSON body without asking the server first, and that question is never answered
yes: no response carries an `Access-Control-*` header.

Three more things are true of every response:

- **It never grants another origin access.** The server sends no `Access-Control-*` header on any response, and
  has no setting that would make it.
- **It cannot be cached, sniffed, embedded or framed** by another page.
- **It never repeats what you sent.** An error message is a fixed sentence, and a log line names the route as
  Fire spells it, not the address that was requested. A token cannot come back out through either.

### The server writes nothing itself, by construction

The server's own code cannot change anything on the machine, and that is a property of how it is built rather
than of what happens to be switched on. A request that changes something becomes one value of a closed list of
typed commands, handed to the part of `fire serve` that owns runs; there is no command for anything a person at
the terminal could not ask for, and no free text reaches a shell. (The model endpoint on the same port forwards a
request to an engine; it is not part of this API, takes a key of its own and none of this API's tokens.)

- a reader is registered with **one** method, `GET`; a writing route is a function from its checked body to one
  command, and a server started without the part that owns runs has no writing route at all;
- every write in Fire needs the single-writer lock, and the server's code never names it;
- a test reads the server's own source code and fails if it ever names that lock, a call that writes a file, or
  a way to start a program.

### The limits

| Limit | Value | Past it |
|---|---|---|
| Connections served at once | 32 | the next one is refused at once |
| Request line and headers | 8 192 bytes, 48 lines | refused |
| Request body | none for a reader; 16 KiB for a writing route | refused from the headers; the body is not read |
| Time to send the headers | 5 seconds | refused and closed |
| Event streams open at once | 8 | the next one is refused |
| How long one stream stays open | 15 minutes | the server ends it; connect again |
| Launch tokens waiting to be used | 8, for 60 seconds each | the oldest is dropped |
| Sessions | 16, for 12 hours each | the oldest is dropped |

`fire serve` has no flag for any of them.

The time to send the headers counts from when the server accepted the connection, and it is the client's: on a
busy machine the server may come to a connection late, and a request whose headers had all arrived by the end of
the five seconds is then still served. Only headers that had not all arrived by then are refused (`408`,
`REQUEST_TIMEOUT`). Likewise a request that asks for a run (`POST /fire/v1/runs`) is answered once the run exists,
however long a busy machine takes to start it.

### What it does not protect against

Said plainly, because a list of protections that stops before its edge is worth less than one that does not:

- **A program running as you.** It can read the token file, and then it is you. Fire protects the file the way
  the operating system lets it: owner-only on Linux and macOS, and by the folder's own permissions on Windows.
- **A development server that forwards requests to Fire.** If you put another server in front of this one, the
  `Host` and `Origin` checks protect that server's port, not Fire's. The token still has to be presented.
- **A program on your machine that is simply in the way.** The limits keep the server from being exhausted;
  they do not keep it available. A program that opens every connection the server allows, and holds them,
  keeps everyone else out while it does. It learns nothing and changes nothing that way.

## Errors

A refusal is the same document the [command line](/cli#output) prints for a failure:

```json
{"error":{"code":"forbidden","exit_code":42,"message":"this server answers only requests addressed to its own loopback address and port","reason":"HOST_NOT_ALLOWED"}}
```

`code` is the class and has one number; `reason` names the exact cause. Branch on those, never on the message.

| `code` | Number | HTTP | `reason` |
|---|---|---|---|
| `unauthorised` | 41 | 401 | — one answer for every kind of wrong token |
| `forbidden` | 42 | 403 | `HOST_NOT_ALLOWED`, `ORIGIN_NOT_ALLOWED` |
| `bad_request` | 43 | 400, 405, 413, 415, 431, 505 | `MALFORMED_REQUEST`, `CREDENTIAL_IN_URL`, `METHOD_NOT_ALLOWED`, `QUERY_NOT_ALLOWED`, `QUERY_INVALID`, `BODY_TOO_LARGE`, `HEADERS_TOO_LARGE`, `VERSION_NOT_SUPPORTED`, `LENGTH_REQUIRED`, `MEDIA_TYPE_NOT_ALLOWED`, `BODY_INVALID`, `IDEMPOTENCY_KEY_REQUIRED`, `IDEMPOTENCY_KEY_INVALID`, `WORKLOAD_NOT_DEFINED`, `DEVICE_REFUSED` |
| `not_found` | 44 | 404 | — for an address; `MODEL_NOT_IN_CATALOG` for a model the release does not hold; `MODEL_NOT_CONFIGURED` for a model that is not set up |
| `overloaded` | 45 | 408, 503 | `REQUEST_TIMEOUT`, `TOO_MANY_CONNECTIONS`, `TOO_MANY_STREAMS` |
| `listen_failed` | 46 | — | `NOT_LOOPBACK`, `ADDRESS_IN_USE`, `BIND_FAILED` — from `fire serve` itself |
| `conflict` | 47 | 409 | `OPERATION_IN_PROGRESS`, `IDEMPOTENCY_KEY_REUSED`, `ALREADY_APPROVED`, `RUN_NOT_IN_STATE`, `BRAIN_NOT_READY` — the request cannot be carried out now; `holder` names what holds the server |

A refusal a command already has keeps the command's code and number, at HTTP 409 when it is about how things
stand: `state_locked` (4, with `holder_pid`), `approval_needed` (16: `CONSENT_MISSING`, `CLASS_NOT_ALLOWED`,
`ACTIONS_CHANGED`), `kb_not_synced` (20).

A resource that cannot answer gives the code its command gives: `GET /fire/v1/kb` before the first sync is
`kb_not_synced`, number 20, with the same sentence `fire kb status` prints.

`status` says which channel the running Fire was built for. A build can only use a channel it holds a trusted
key for; one that holds none answers `kb_unavailable` with the reason `NO_TRUSTED_KEYS` — a statement about
the build, not about your request.

## What it does not do yet

| Not yet | Why |
|---|---|
| Take a provider's API key from the page | it would be the first secret to cross the page; `fire brain set byok` keeps it in the system's keychain |
| Run a benchmark on its own | a benchmark runs inside a setup run; no route starts one, and the dashboard says so |
| Change the models folder or the allowed origins | `GET /fire/v1/settings` shows them as not writable here; only `keyless_loopback` and `updates_mode` change through the API |
| Attach this machine to Ever One | planned; there is no route for it, and no token for a controller |
| Judge the catalogue for the exact measurement a plan was made from | a plan does not keep the machine profile it measured; the server uses the saved profile, or a quick look |
| Replay the events a reader missed | the stream starts when the server does; the run's journal holds every line |
| Show one engine instance's own record (`/fire/v1/services/{id}`) | the list of instances is served; the single record is not yet |
| Listen on your network, with or without TLS | it needs TLS and a key, and neither is built; half of that would be worse than none |
| Move to another port when 3473 is taken | nothing would tell a client where the server went |

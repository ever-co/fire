# F18 — Telemetry and stats sharing

**Status:** M7, specified in full and built (§11): local telemetry (sampling, day files, roll-ups, the metrics and
cursor feeds), the anonymous result row (eligibility, scrub, preview, send, receipts, the switch), the ingest
service and its daily pull request into the knowledge base, and how shared speeds become better priors. No ingest
is open yet (D-F18-21). M3's sampling for benchmarks is F06's and F10's and is not changed here.

**Owns:** `crates/fire-telemetry`, `services/stats-ingest`, `crates/fire-types/src/telemetry.rs` (through F01's
"types first" rule).
**Depends on:** F01 (state root, records, the lock), F02 (device readings), F06 (benchmark records), F10
(services and their processes), F11 (request timings), F03 (the knowledge base, the one network client).

## 1. Why

Two different things are called telemetry, and they must not be confused.

*Local telemetry* is what the dashboard and a person's own monitoring need: how busy each card is, how much memory
the engines hold, how many requests each model served and how fast. It never leaves the machine; a controller
the person attached may read it on loopback (F19), Fire sends it nowhere.

*Stats sharing* is the one exception to "telemetry stays local" (AGENTS.md rule 6):
anonymous hardware and benchmark results go to the knowledge base, so that every machine's estimate gets better
with every machine measured. That is the product's flywheel: the speed estimator's priors come from rows, and
today almost every row is a proposal. It is also the place where a privacy mistake would be easiest to make and
hardest to undo, so this spec says exactly what is sent, shows it before it is sent, and keeps a receipt of
every byte.

## 2. Scope

**In (M7).** The sampler and its files; the per-minute roll-up of request timings; retention; the events and
their cursor; `/fire/v1/metrics`, `/fire/v1/telemetry`, `/fire/v1/telemetry/series`; the sharing switch and
what it means; eligibility, the scrub, the preview, the sender, the receipts; `fire share`; the ingest's contract
and implementation; the daily job that opens a pull request on `ever-co/fire-kb`; the knowledge-base changes
that turn shared rows into priors (as requests, `KR-80` …).
**Not here.** Running a benchmark and writing its record (F06). Dashboard charts (F14). Setup's welcome screen
that shows the switch (F13). A controller pulling the feeds (F19). Fire's own update checks (F17), which send
nothing about the machine either.
**Never here.** Prompts, answers, file paths, keys, tokens, headers, host names, user names, serial numbers,
network addresses, account ids, install ids or `machine_id` in anything that leaves the machine.

## 3. The names, once

### 3.1 Types (`fire_types::telemetry`, generated schemas in `schemas/`)

| Type | What it is | Written by | Read by |
|---|---|---|---|
| `Sample` | one tick of the sampler | `fire-telemetry` | series, metrics, the roll-up |
| `Minute` | one minute: the samples summarised and the usage per model | `fire-telemetry` | series, the cursor feed |
| `TelemetryEvent` | `{ seq, at, kind, data }`, one line of the event files | any lock holder | the cursor feed |
| `SharingStatus` | the switch and the queue, as `GET /fire/v1/sharing` gives it | `fire-telemetry` | F13, F14, `fire share` |
| `ShareEnvelope`, `ShareRow` | what is posted to the ingest | `fire-telemetry::share` | the ingest |
| `ShareAnswer` | what the ingest answers | the ingest | the sender |
| `Receipt` | one exchange with the ingest, kept on the machine | `fire-telemetry::share` | `fire share receipts`, F14 |

### 3.2 Files under the state root (`telemetry/`, D-F01-12)

| Path | Holds | Kept |
|---|---|---|
| `telemetry/samples/<yyyy-mm-dd>.jsonl` | one `Sample` per tick, by UTC day | 24 hours (`telemetry.samples_hours`) |
| `telemetry/minutes/<yyyy-mm-dd>.jsonl` | one `Minute` per minute | 30 days (`telemetry.minutes_days`) |
| `telemetry/events/<yyyy-mm-dd>.jsonl` | `TelemetryEvent` lines, `seq` rising across days | 30 days (`telemetry.events_days`) |
| `telemetry/shared/receipts.jsonl` | one `Receipt` per exchange | until the person deletes them |
| `telemetry/shared/state.json` | the sender's last attempt, its back-off, and the records judged not shareable | — |

`bench/results.jsonl` (F06) and the run folders (F01) are kept until the person deletes them; this spec
reads them and never prunes them.

## 4. Decisions

### Local telemetry

**D-F18-1 — Local telemetry stays local.** Nothing under `telemetry/` but the share rows of D-F18-9 is ever sent
by Fire. The feeds of D-F18-5 … D-F18-7 are served on the control plane only, under the admin token or a session
(F12), so a controller's agent on loopback can pull them and a web page cannot. No record holds the text of a
request or an answer, a header, an address, a path or a key; a model is named by the id it is served under.

**D-F18-2 — The server samples, every 10 seconds.** While `fire serve` holds the lock, a sampler thread takes one
`Sample` every `telemetry.sample_seconds` (default 10):

```json
{
  "at": "2026-11-16T10:04:10.000Z",
  "interval_ms": 10000,
  "cpu": { "busy_percent": 23.5 },
  "memory": { "total_bytes": 34359738368, "available_bytes": 20401094656 },
  "devices": [
    { "id": "gpu:pci:0000:01:00.0", "utilization_percent": 87.0, "memory_used_bytes": 7516192768,
      "memory_total_bytes": 12884901888, "temperature_celsius": 64.0, "power_watts": 212.5 }
  ],
  "services": [ { "id": "svc_01JD…", "state": "ready", "resident_bytes": 912261120, "cpu_percent": 3.1 } ]
}
```

The device figures come from F02's readers (`AR-F02-40`), the processes' from F10's sample (`AR-F10-40`), the
processor and memory from the same counters the probe and `LoadSample` read. **A figure the system did not give
is absent, never nought** (the convention of D-F06-34 and F10). Devices are named by F02's stable ids (D-F02-8);
a sample of an id that is not stable (`DEVICE_ID_NOT_STABLE`) is kept and marked so a series is not keyed on it.
One tick has a budget of 200 ms of wall time; a reader that misses it is skipped for that tick and its figure is
absent. No sampling happens without a server: a one-shot command samples only what its benchmark asks (F06).

**D-F18-3 — Requests are counted per minute, never kept one by one.** F18 gives F11 the `TimingSink` it hands
each `RequestTiming` to (D-F11-23, `AR-F11-40`). The sink keeps, per model and per minute, in memory: requests
by status class (`2xx`, `4xx`, `5xx`, and `upstream` for answers the engine wrote with an error), the engine's
own prompt and completion counts summed (absent when it stated none), the largest `in_flight`, and three
distributions in fixed buckets — first byte (`upstream_first_byte_ms`), time queued (`queued_ms`), and
generation speed: the engine's completion count over the time from the engine's first byte to the last byte
written, which is `total_ms` less `queued_ms`, `upstream_first_byte_ms` and, where stated, `load_wait_ms` and
`convert_ms` (F11 §11) — only for a route that generates text, and only when the count and those times are
stated. At the minute's end the `Minute` line is
written. The buckets are Fire's display units, not knowledge about machines: 25, 50, 100, 250, 500 ms, 1, 2.5, 5,
10, 30 s and more for times; 1, 2, 5, 10, 20, 50, 100, 200 tokens per second and more for speed. Medians and the
95th percentile are read from the buckets and say so (`"from": "buckets"`).

**D-F18-4 — Retention is pruned at the day's turn and at start.** When the UTC day changes, and when the server
starts, files older than their setting (§3.2) are deleted through `fire-state`. A day file is also capped at
64 MiB: past it, that day's samples stop (minutes and events go on) and an event says so. The settings live in
`config.json` (`telemetry.sample_seconds`, `samples_hours`, `minutes_days`, `events_days`; `AR-F01-42`) and are
Fire's own operating parameters, not knowledge, so they are not in the knowledge base. Setting a window to 0
keeps nothing of that kind.

**D-F18-5 — Events and the cursor feed.** `TelemetryEvent` kinds, each with a small `data`:

| Kind | When | `data` |
|---|---|---|
| `minute` | each `Minute` written | the minute itself |
| `run` | a run ends (`AR-F09-40`) | `run_id`, kind, status, intent, duration, the knowledge-base release and channel, per slot the model and engine |
| `benchmark` | F06 writes a record | `record_id`, model, engine, backend, the generation and prompt speeds, `require`, and whether it is queued to share or why not |
| `service` | a service changes state (F10) | id, from, to, reason |
| `update` | an update outcome (F17) | outcome, from, to, reason |
| `kb` | a knowledge-base release is accepted (F03) | channel, release, trust |
| `sharing` | an exchange with the ingest ends | accepted and rejected counts, the receipt's id |

`seq` starts at 1 and rises by one per event across day files, read from the last line at open (as a journal's,
D-F01-17). `GET /fire/v1/telemetry?cursor=<seq>&limit=<n>` (`limit` at most 1000, default 500) answers
`application/x-ndjson`: the events after `cursor`, oldest first. When `cursor` is older than the oldest event
kept, the first line is `{ "seq": null, "kind": "gap", "data": { "from", "to" } }`, so a reader that was away
knows what it missed instead of believing it saw everything. No cursor means "from the oldest kept". A reader's
next cursor is the last `seq` it received.

**D-F18-6 — `GET /fire/v1/metrics` in the standard text format for scrapers.** Prefixed `fire_`, labels `device`
(a stable device id), `model` (the served id), `service`, `status_class`:

| Metric | Type |
|---|---|
| `fire_cpu_busy_percent`, `fire_memory_available_bytes`, `fire_memory_total_bytes` | gauge |
| `fire_gpu_utilization_percent`, `fire_gpu_memory_used_bytes`, `fire_gpu_memory_total_bytes`, `fire_gpu_temperature_celsius`, `fire_gpu_power_watts` | gauge, per `device` |
| `fire_service_up`, `fire_service_resident_bytes` | gauge, per `service` and `model` |
| `fire_inference_requests_total` | counter, per `model`, `status_class` |
| `fire_inference_prompt_tokens_total`, `fire_inference_completion_tokens_total` | counter, per `model` |
| `fire_inference_first_byte_seconds`, `fire_inference_queue_seconds` | histogram, per `model`, D-F18-3's buckets |
| `fire_inference_in_flight` | gauge, per `model` |
| `fire_inference_generation_tokens_per_second` | gauge, per `model`: the median of the last full minute |
| `fire_models_loaded` | gauge |
| `fire_build_info{version,channel,commit}`, `fire_kb_release{channel}` | gauge, value 1 and the release number |

Counters count from the server's start, as scrapers expect. A gauge with no figure is not written at all, never
written as 0.

**D-F18-7 — `GET /fire/v1/telemetry/series` for the dashboard.** `?metric=<m>&key=<device or model>&from=<t>&to=<t>`
answers `{ "metric", "key", "step_s", "points": [[t, value], …] }` with at most 2000 points: from the samples when
the whole range lies inside their window and spans at most two hours, from the minutes otherwise. `metric` is one
of `cpu.busy_percent`, `memory.available_bytes`, `device.utilization_percent`, `device.memory_used_bytes`,
`device.temperature_celsius`, `device.power_watts`, `usage.requests`, `usage.completion_tokens`,
`usage.first_byte_ms.p50`, `usage.generation_tps.p50`, and the three D-F18-23 adds. A point with no figure is
left out, never set to 0.

**D-F18-8 — Who writes.** Telemetry files are record files of F01 (D-F01-31): written by the lock holder. The
server writes samples, minutes and events; a one-shot `fire setup` or `fire bench` writes its own `run` and
`benchmark` events. Readers need no lock and skip a torn last line.

### Sharing

**D-F18-9 — Only benchmark result rows are shared, and nothing else.** One shared item is one row of the
knowledge base's result schema (`ever-fire/result@1`, KB design §6.1), taken from F06's `BenchRecord.row`
(D-F06-34), scrubbed (D-F18-12). Not shared, ever: samples, minutes, events, usage, run journals, plans, the
machine profile, errors or crash reports, the brain's conversation, anything a person typed. *Reason:* the
exception covers "anonymous hardware and benchmark results"; the estimator needs exactly the row.

The sharing switch covers measurements made here. A benchmark tagged with another installation's
`machine_id` is outside the local queue. A legacy record without an id belongs to this machine
(F20, PAIR-2). Neither the id nor its field name enters a shared row.

**D-F18-10 — The switch: on by default, and nothing leaves before a person has seen it.** `config.json`'s
`sharing.results` is `true` by default (share by default, with an opt-out; AGENTS.md rule 6). It gains
`sharing.shown_at` (when the switch was shown to a person, or decided by a flag), `sharing.on_since` (when it was
last turned on) and `sharing.decided_by` (`setup`, `cli`, `flag`, `controller`) (`AR-F01-42`). The rules:

1. **Nothing is sent while `shown_at` is absent**, whatever `results` says. Setup's welcome (F13, D-F13-48,
   `AR-F13-40`), `fire share on|off` and a headless install's `--share-results on|off` (F19) set it. On a
   node attached to a controller (F19, M8) the attachment sets it (`decided_by: controller`), with the switch the
   controller's policy gives or, when it gives none, left on: the controller's operator decides for the machines
   it manages, and by default managed nodes share unless the controller passes `--share-results off`.
2. **Only rows recorded at or after `max(shown_at, on_since)`, while the switch was on, are shared** (an absent
   `on_since`, the default left on, counts as `shown_at`). Turning the switch on shares what is measured from
   then on; it never sends a backlog.
3. **Turning it off stops sending at once** and empties the queue: a row recorded while it was on and not yet
   sent is never sent. The rows stay in `bench/results.jsonl`, on the machine.
4. The switch, its default and these rules are shown in setup, in the dashboard and by `fire share`.

*Reason:* sharing is on by default; "seen before anything leaves" is what makes that a default a person could
refuse rather than a fact discovered later.

**D-F18-11 — Which rows may be shared.** A record is queued only when every condition holds; otherwise it gets a
code, shown in the preview and in its `benchmark` event:

| Condition | Code when not met |
|---|---|
| the record has a row (D-F06-34) | `NO_ROW` |
| the profile's requirement held (`require: held`) | `REQUIREMENT_NOT_HELD` |
| not on battery (`conditions.on_ac` is not `false`) | `ON_BATTERY` |
| not throttled (`conditions.thermal_throttle` is not `true`) | `THROTTLED` |
| the model's artifact is a pin of the knowledge-base release the record was made with, digest equal | `MODEL_NOT_PINNED` |
| the engine and its build are in that release (so a test stand-in never is) | `ENGINE_NOT_IN_RELEASE` |
| no tokens were drafted while it was measured, as far as the record says (D-F18-55) | `DRAFTING_NOT_IN_ROW` |
| that release was accepted at built-in trust, not development trust (D-F03-13) | `DEVELOPMENT_TRUST` |
| recorded while the switch was on and after it was shown (D-F18-10) | `BEFORE_CONSENT`, `SWITCH_OFF` |
| at most 30 days old | `TOO_OLD` |
| not rejected for good by the ingest before | `REJECTED_BY_INGEST` |

A `null` condition (the machine could not say) is shared as `null`; the ingest's own rule decides (D-F18-17).
F06's `BenchRecord` gains the release and trust it was made under where it does not carry them (`AR-F06-41`).

**D-F18-12 — The scrub: what a row becomes before it leaves.** From F06's row, in this order:

1. **The fingerprint is recomputed from the shared fields only.** F06 puts the probe's `profile_hash` in the row
   (D-F06-36), which covers each card's id — a PCI address or a vendor's device UUID — and each volume's mount
   point (D-F02-11): stable for one machine and close to unique. The shared `fingerprint` is the first 16
   hexadecimal characters of the SHA-256 of the canonical JSON of `os.family`, `os.version`, `cpu.model`, the two
   core counts, the sorted `cpu.isa`, `memory.total_gib`, `memory.type`, `memory.configured_mts`, each card's
   `vendor`, `model`, `vram_gib` and `driver` in row order, `unified_memory` and `storage.bus`, after rounding
   (step 4). Two machines alike in these fields share it; it carries nothing the row does not already say.
   *Reason:* KB design §6.1 wants a fingerprint "not reversible to a machine and not unique to one".
2. **No `row_id`, `submitted`, `source`, `source_url` or `licence` is sent.** The ingest fills them
   (D-F18-17): a client clock and a client-made id are two more ways to link rows.
3. **Engine flags are kept only when the release declares them.** A flag survives when its name is a parameter
   the release's service definition or tuning grid declares for that engine (`AR-F03-41`), and its value is a
   number, a boolean, or one of that parameter's declared values. Anything else is dropped and the preview
   says which. *Reason:* a flag's value is the one free-text field of a row; a path in it would be a leak.
4. **Precision beyond what the estimator uses is removed:** `memory.total_gib` to a whole number, each card's
   `vram_gib` to one decimal, `measured_bandwidth_gbps` to one decimal, `seq_read_mbps` to a multiple of ten.
5. **Text fields are checked again** against the row schema's patterns; a field that would not pass refuses
   the row (`FIELD_REFUSED`), it is never trimmed into passing.
6. The result is checked against the shared row's schema (`ShareRow`: the knowledge base's row without the five
   fields of step 2, closed); a failure is a bug and the row is not sent.

**D-F18-13 — The envelope, and what the ingest answers.** One `POST` per knowledge-base release the queued rows
were made with, at most 50 rows each:

```json
{
  "schema": "ever-fire/share@1",
  "kb": { "channel": "stable", "release": 412 },
  "rows": [ { "schema": "ever-fire/result@1",
              "hardware": { "fingerprint": "0123456789abcdef", "class": "nvidia.m", "…": "…" },
              "engine": { "id": "engine.llama-cpp", "build": "b12287", "backend": "cuda13", "flags": {} },
              "model": { "id": "…", "artifact": "…", "sha256": "…" },
              "measurements": [ { "test": "tg", "tokens": 128, "depth": 0, "tps": 41.2, "std": 0.4 } ],
              "conditions": { "on_ac": true, "thermal_throttle": false },
              "profile": "bench.text-default" } ]
}
```

The answer is `200 { "accepted": [ { "index", "row_id" } ], "rejected": [ { "index", "code" } ] }`; a refusal of
the whole envelope is `400 { "error": { "code" } }`; `413`, `429` with `Retry-After`, `503`. Fire's version is
not sent: the release and the row say all the ingest needs.

**D-F18-14 — The preview is the exact bytes; the receipt keeps them.** `GET /fire/v1/sharing/preview` and
`fire share preview` give, for each envelope the next send would post, the body **as the string that would be
sent** and its SHA-256, then each record that will not be sent with its code. The sender posts that string, made
by the same function from the same inputs, so what a person reads is what leaves. After an exchange the
`Receipt` keeps: `at`, the endpoint, `body` (the string), `body_sha256`, the record ids it carried, the HTTP
status and the ingest's answer. A row the ingest rejected for a reason that will not change — every per-row code
of D-F18-22: `ROW_SCHEMA`, `ENGINE_UNKNOWN`, `ARTIFACT_UNKNOWN`, `FIELD_REFUSED`, `CONDITIONS_NOT_HELD`,
`DUPLICATE` — is never sent again; a transient failure
leaves no receipt and the rows stay queued.

**D-F18-15 — When and where it sends.** The server's sender runs within an hour of a record being queued and
then at most once an hour, with a back-off that doubles from one hour to one day after each failure; `fire share
send` sends at once. The ingest's address is compiled in per channel (`edge` the development ingest, `beta` the
stage one, `stable` production; the three-environment rule) through the one network client (`fire-net`, which
gains a `POST` with a JSON body and a capped answer, `AR-F03-42`). Only a build that is not a release build also
reads `sharing.endpoint` from `config.json`, for a local ingest in tests and demos. HTTPS only, except a loopback
address in such a build. No proxy from the environment. The request carries no cookie, no
identifier, `User-Agent: ever-fire` and nothing else of the machine.

**D-F18-16 — How it is reached.** Routes on the control plane, with `api_features` naming `sharing`, `metrics`
and `telemetry` (`AR-F12-41`):

| Route | Does |
|---|---|
| `GET /fire/v1/sharing` | `SharingStatus`: `results`, `shown_at`, `on_since`, `decided_by`, the endpoint, rows queued, the last exchange, the next attempt, what is shared in one sentence |
| `POST /fire/v1/sharing` | `{ "results": true \| false }`; sets `shown_at` when absent and `decided_by` (`setup` from the view, `cli` from the command); `200` the status |
| `GET /fire/v1/sharing/preview` | D-F18-14 |
| `POST /fire/v1/sharing/send` | `202` an `Operation` of kind `share` |
| `GET /fire/v1/sharing/receipts?limit=` | the newest receipts first |
| `GET /fire/v1/metrics`, `GET /fire/v1/telemetry`, `GET /fire/v1/telemetry/series` | D-F18-5 … D-F18-7 |
| `GET /fire/v1/usage` | D-F18-23 |

`fire share` (`AR-F15-42`): `fire share [status]`, `fire share on|off` (prints what is shared, then sets the
switch and `shown_at`), `fire share preview`, `fire share send`, `fire share receipts [--clear]`; `--json` on
each. `fire share send` with the switch off or never shown exits `approval_needed` (16) with `SHARING_OFF` or
`SHARING_NOT_SHOWN`; when the ingest cannot be reached, `sharing_unavailable` (27, D-F18-22).

### The ingest

**D-F18-17 — `services/stats-ingest`: what it accepts and what it keeps.** A Rust service built by the project's pipeline
and never shipped in a Fire bundle. `POST /v1/rows` takes D-F18-13's envelope: `application/json`, at most 256 KiB,
at most 50 rows, no authentication. For each row it:

1. checks the shared row's schema (closed: an unknown field is `FIELD_REFUSED`), and the fingerprint's form;
2. checks the knowledge-base release named in the envelope against the releases it holds (it syncs them with
   `fire-kb`, the client Fire uses, at built-in trust): the engine and build are in it (`ENGINE_UNKNOWN`), the
   artifact is one of its pins with that digest (`ARTIFACT_UNKNOWN`), each flag is declared (`FIELD_REFUSED`);
   an unknown release refuses the envelope (`KB_RELEASE_UNKNOWN`);
3. refuses a row on battery, throttled, or whose profile's requirement did not hold (`CONDITIONS_NOT_HELD`);
4. completes it: `row_id` = `u` + the first 24 hexadecimal characters of the SHA-256 of the row's canonical
   JSON (so the same row twice is one row: `DUPLICATE`), `submitted` = the ingest's UTC day, `source`
   `user-shared`, `source_url` `null`, `licence` the shared data's licence (CC BY 4.0 by default);
5. checks the completed row against the knowledge base's own row schema (`ROW_SCHEMA` is a bug on one side);
6. appends it to `incoming/<yyyy-mm-dd>.jsonl` on its volume.

**What it never keeps:** the sender's address, any header, the time beyond the day, which rows came together
(the daily job orders them by `row_id`). Its log has one line per request: status and counts. A rate limit per
sender address (120 rows an hour) is kept in memory only — the address being the one the ingress appended last
to `X-Forwarded-For` (TLS ends at the ingress, D-F18-21; the one header read besides the body's type and
length, and never kept), or the socket's on loopback — under a keyed hash with a key made at start and never
written, and forgotten after the hour. *Reason:* an anonymous endpoint has to limit abuse somehow, and an address
in memory for an hour is the least that does it.

**D-F18-18 — The daily job opens one pull request on `ever-co/fire-kb`.** At 03:00 UTC, `stats-ingest publish
--data <dir> --kb <checkout> --day <yesterday>`:

1. groups the day's rows into buckets: the card's model (the processor's when there is no card), engine, build,
   backend, the model's artifact, and each measurement's test, tokens and depth;
2. rejects outliers: in a bucket holding at least `stats.bucket_min_rows` rows (the repository's and the day's),
   a row whose measurement lies more than `stats.outlier_mad` median absolute deviations from the bucket's
   median is moved to `rejected/<day>.jsonl` (KB design §6.1; the two numbers are knowledge-base policy,
   `KR-81`, not constants of the service);
3. appends what is left to `results/rows/<family>/<yyyy-mm>.jsonl` (the family is the class's first word),
   sorted by `row_id`;
4. runs the knowledge base's generator (`KR-81`) and validator;
5. commits `stats: rows of <day> (<n> rows)` on `stats/<environment>/<day>` (the environment — `dev`, `stage`,
   `prod` — in the name, so the three ingests never share a branch), pushes, and opens a pull request into
   `develop` labelled `stats-rows`, whose body gives counts per family and rejected counts per code — never a
   row;
6. records the day as published, with the pull request's address;
7. a pull request of an earlier day that no longer merges (another environment appended to the same month file
   first) is rebuilt on the knowledge base's current `develop` from that day's `incoming/` file and pushed again
   to its own branch, so the same pull request carries on.

The knowledge base's CI merges such a pull request by itself when it touches only `results/rows/**` and generated
files and passes (`KR-82`); anything else waits for a reviewer. Every environment's ingest
opens its pull requests into `develop`: rows are facts about machines, whatever build measured them. The pipeline's
own tests never post to a deployed ingest; they run one on loopback.

**D-F18-19 — Retention at the ingest.** An `incoming/` day file is deleted 30 days after its pull request was
merged or closed; `rejected/` files after 30 days. Nothing else is kept. A row in the knowledge base is a
permanent public record under its licence; it cannot be withdrawn on request, because nothing in it points to a
person or a machine — which is why the scrub is strict and the receipt is the person's
copy.

**D-F18-20 — How shared speeds become better priors.**

1. **Fire states the row's coefficients itself** (`AR-F06-40`, `KR-80`): when F06 writes a record, it computes
   with the estimator's own arithmetic what the measurement implies for the coefficients the priors table
   holds — the bandwidth achieved during generation for the pool the weights sat in, the same as a fraction of
   the machine's bandwidth fact, and the prompt speed scaled to the reference size — and puts them in the row as
   `coefficients { estimator_version, pool, achieved_gbps, bandwidth_fraction, pp_reference_tps }`, each absent
   when it cannot be stated. *Reason:* one arithmetic in one place; the knowledge base pools numbers and never
   re-implements the estimator.
2. **The knowledge base pools them** (`KR-81`): its generator gives a prior `basis: measured` when at least
   `stats.min_rows_for_measured_prior` rows of `source` `ours` or `user-shared` match its group (backend,
   pool, and its `when` over the row's hardware), with the median as `value`, the tenth and ninetieth
   percentiles as `low` and `high`, the row count, and the day. A `proposal` or `derived` prior keeps its `id`
   and is replaced only then, so an estimate's evidence id does not change under it. The result articles
   (KB design §4.10) are regenerated in the same run.
3. **Fire reads them with one new word.** The estimator already reads `index/results.json`'s priors in order
   (F06); a measured prior is simply a better one, once Fire's closed `PriorBasis` knows `measured` — which
   merges before the knowledge base writes it (`AR-F06-42`, the order of the two repositories) — and its row
   count lets the plan say "measured on N machines like this one".
4. **A machine's own calibration stays on that machine** (D-F06-37). Shared rows improve the starting point for
   everyone; calibration corrects it for one.

**D-F18-21 — Where the ingest runs.** As a hosted service in three environments (development, staging,
production): data on a persistent volume, the daily job a scheduled job of the same image with a token that may
push branches and open pull requests on `ever-co/fire-kb` only. The access log in front of the service is off for
its host, so the one component in front of the service does not keep addresses either; only `POST /v1/rows` and
`GET /v1/health` are reachable from outside. No ingest is open yet, so a real Fire cannot reach any: the status
says sharing is not open yet, rows stay queued, and the exit demo uses an ingest on loopback with a development
build (D-F18-15).

### Codes

**D-F18-22 — Exit codes and reasons.** Exit 27 `sharing_unavailable` (F15's integrity-and-fetching block; its
row is in F15's table, as D-F04-40 requires, and `exit.rs` has it with the code, `AR-F15-41`): the ingest could not be reached or refused for now — `OFFLINE`, `TIMEOUT`, `HTTP_STATUS`,
`CONNECTION_NOT_SECURED`, `INGEST_RATE_LIMITED`, `INGEST_UNAVAILABLE`. Exit 16 `approval_needed` with
`SHARING_OFF` or `SHARING_NOT_SHOWN`. A record's not-shared codes are D-F18-11's. The ingest's codes: per row
`ROW_SCHEMA`, `FIELD_REFUSED`, `ENGINE_UNKNOWN`, `ARTIFACT_UNKNOWN`, `CONDITIONS_NOT_HELD`, `DUPLICATE`; per
envelope `ENVELOPE_INVALID`, `SCHEMA_UNKNOWN`, `KB_RELEASE_UNKNOWN`, `BODY_TOO_LARGE`, `RATE_LIMITED`,
`UNAVAILABLE`; in the daily job's report `OUTLIER`.

### What the dashboard asked

**D-F18-23 — F14's requests, answered** (its `AR-F18-F14-1` … `-4` and `AR-F12-F14-11`).

1. *Series* (`AR-F18-F14-1`). D-F18-7's shape stands — one series per request by `from` and `to`, a point
   with no figure left out — which F14 §6.3 accepts: the dashboard asks per chart and draws a point missing at
   `step_s` as a gap. The metric list gains `memory.total_bytes`, `device.memory_total_bytes` and
   `storage.models_free_bytes`; the sample gains `"storage": { "models_free_bytes" }`, the free space of the
   volume that holds the model store (F05), read each tick with the rest and absent when it cannot be.
   *The development source:* `fire serve --telemetry-replay <dir>` makes the sampler's `DeviceReader` replay,
   in a loop, readings recorded from real cards — the vendor tools' own output, kept as F02's test fixtures —
   so a card's charts can be recorded from a real server on a machine without one (F14 D-F14-23). It is
   accepted only by a build, or on a knowledge-base release, trusted for development, as `--os-standin` is
   (D-F15-30), and every sample it writes carries `"replayed": true`.
2. *Usage* (`AR-F18-F14-2`). `GET /fire/v1/usage?days=<n>` (default and most: `telemetry.minutes_days`)
   answers `{ "days": [ { "date", "model", "requests", "errors", "prompt_tokens"?, "completion_tokens"?,
   "ttft_ms"? { "p50", "p95" }, "tg_tps"? { "p50" } } ], "kept_days" }`: the minutes of each UTC day summed per
   model — `errors` the `4xx`, `5xx` and `upstream` classes, a token sum absent when no engine stated one,
   `ttft_ms` the first byte and `tg_tps` the generation speed, both read from the summed buckets (D-F18-3) — in
   date order, then the order of `active.json`. `api_features` names `usage`; its query is checked as D-F12-27's
   are (`AR-F12-F14-11`).
3. *The live event* (`AR-F18-F14-3`). After each tick the server sends `sample` on `/fire/v1/events`: the tick's
   figures as the newest point of each of D-F18-7's series, in that shape with one point each. Nothing more is
   written for it; the event files keep the kinds of D-F18-5.
4. *Sharing documents* (`AR-F18-F14-4`). D-F18-14 and D-F18-16 as they stand: the preview's body is served as
   the exact string that would be sent.

## 5. Per operating system

The figures each system gives without an administrator, read through F02's readers (`AR-F02-40`):

| Figure | Windows | Linux | macOS |
|---|---|---|---|
| Processor busy, memory | system times; memory status | `/proc/stat`; `/proc/meminfo` | the host's processor and memory statistics |
| Card busy | NVIDIA's management library; every vendor through the graphics engine performance counters | NVIDIA's management library; AMD's `gpu_busy_percent`; Intel: absent (its counters need rights a person does not have) | Apple: the graphics device's performance statistics in the I/O registry |
| Card memory used | NVIDIA's library; the adapter memory counters for every vendor | NVIDIA's library; AMD's `mem_info_vram_used`; Intel: absent | Apple: the same statistics' memory in use |
| Temperature, power | NVIDIA's library; others absent | NVIDIA's library; AMD's `hwmon` readings; Intel absent | absent: reading them needs an administrator |
| Engines' memory and processor | F10's process sample | the same | the same |

Every figure that is absent is absent from the sample, the minute, the metrics and the series. Sharing, the
feeds, the files and the ingest behave the same on every system. Proven on a Windows x64 machine without a
discrete card for processor and memory; every card reader is proven on fixtures and waits for a test machine
with that card.

## 6. Acceptance criteria

- **A-F18-1** With fake readers, the sampler writes one `Sample` per tick with only the figures given; a reader
  past the tick's budget leaves its figure absent and the tick on time.
- **A-F18-2** `RequestTiming`s fed to the sink give one `Minute` per minute per model with the counts, sums,
  largest `in_flight` and bucket counts expected; a timing with no engine counts adds to `requests` and not to
  the tokens.
- **A-F18-3** With a fake clock crossing days, files older than their window are removed at the turn and at
  start; a window of 0 keeps none; a 64 MiB cap stops samples and writes the event.
- **A-F18-4** The cursor feed returns events after the cursor in order, at most `limit`; a cursor older than the
  oldest kept begins with `gap`; `seq` continues across days and across a restart.
- **A-F18-5** `/fire/v1/metrics` parses as the standard text format, writes no line for an absent figure, and its
  counters equal the minutes' sums since start.
- **A-F18-6** `/fire/v1/telemetry/series` answers from samples for a short recent range, from minutes otherwise,
  with at most 2000 points and no point for an absent figure.
- **A-F18-7** No route of this spec answers without the admin token or a session, and none answers a request
  with a foreign `Origin`.
- **A-F18-8** With `results: true` and no `shown_at`, a benchmark leaves the queue empty and the recording
  transport receives nothing; after `fire share on` the next benchmark is queued and an earlier one is not.
- **A-F18-9** With the switch off, a whole setup with benchmarks makes the recording transport receive no
  request; turning it off with rows queued empties the queue.
- **A-F18-10** Each condition of D-F18-11 left unmet gives its code in the preview and the event.
- **A-F18-11** The scrub, on fixture records: the fingerprint is the coarse hash and equal for two profiles
  that differ only in device ids and mount points; the five fields are absent; an undeclared flag and a
  declared flag with an undeclared value are dropped; rounding as stated; a text field outside its pattern
  refuses the row; the result passes `ShareRow`'s schema.
- **A-F18-12** The preview's body string is byte for byte what the recording transport receives, and the
  receipt's `body_sha256` is its digest.
- **A-F18-13** A row rejected with a permanent code is not sent again; a timeout leaves no receipt and the row
  queued, with the back-off doubling.
- **A-F18-14** The ingest, on fixture envelopes and a fixture release: each refusal of D-F18-17 with its code;
  the completed row passes the knowledge base's row schema; the same row twice is `DUPLICATE`; nothing on its
  volume or in its log contains the client's address or a header.
- **A-F18-15** The daily job, on a fixture checkout: an outlier beyond the policy's deviations in a bucket of
  enough rows is rejected, a bucket below the minimum keeps everything, rows land in the right family and month
  file sorted by `row_id`, and the pull request body holds counts only.
- **A-F18-16** Over the wire on loopback: `fire share send` against the ingest binary delivers a row that the
  daily job writes into a fixture checkout of the knowledge base (the M7 exit demo's "a result row reaches the
  ingest and appears in a KB pull request", without the network).
- **A-F18-17** `fire share`, `GET /fire/v1/sharing` and the preview agree on one state root.
- **A-F18-18** (D-F18-23) `GET /fire/v1/usage` over fixture minutes gives each day's sums per model with
  `errors` from the three classes and no token sum where no engine stated one; each tick sends one `sample`
  event whose points equal the series' newest; `--telemetry-replay` is refused on a build and release trusted
  at built-in level, and its samples carry `replayed: true`.

## 7. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F18-1** | Should usage per minute be kept longer than 30 days for the dashboard's month view? | No: 30 days. The setting can raise it. |
| **Q-F18-2** | Should per-request timings be kept on disk for debugging? | No: minutes only. A request's timing is in the endpoint's memory ring (F11) while it matters. |
| **Q-F18-3** | Should the ingest require a proof of work or a token to slow abuse? | No in M7: the rate limit, the release check, the outlier rule and the knowledge base's review. Revisit with the first abuse seen. |
| **Q-F18-4** | Should rows from development builds (`edge`) be kept apart in the knowledge base? | No: a measurement is a measurement; the build is in the row's engine and the release in the envelope. |
| **Q-F18-5** | Minimum rows before a measured prior replaces a proposal? | A knowledge-base policy number (`KR-81`), proposed as 8. |

## 8. What this spec needs from its neighbours

**To F01.** `AR-F01-42` `fire_types::telemetry` with the types of §3.1 and their schemas; `Config` gains
`sharing.shown_at`, `sharing.on_since`, `sharing.decided_by`, `sharing.endpoint` (read by non-release builds
only) and `telemetry.{sample_seconds, samples_hours, minutes_days, events_days}`; the layout lists
`telemetry/samples/`, `telemetry/minutes/`, `telemetry/events/`, `telemetry/shared/`.

**To F02.** `AR-F02-40` one fast reading per device — busy, memory used and total, temperature, power — through
the readers F02 already loads, each figure absent when unread, within a budget, callable every ten seconds
without opening a library each time.

**To F03 (and `fire-net`).** `AR-F03-42` a `POST` with a JSON body and a capped answer in `fire-net` (F17's
`AR-F03-40` asks the same client for Fire's releases). `AR-F03-41` the parameter names and their declared
values that one engine's service definition and tuning grid declare, from the compiled index.

**To F06.** `AR-F06-40` the row's `coefficients` (D-F18-20) computed with the estimator's arithmetic at record
time. `AR-F06-41` the record states the knowledge-base release and trust it was made under. `AR-F06-42` Fire's
`PriorBasis` gains `measured` (closed today: `derived`, `proposal`), merged into Fire's `develop` before the
knowledge base publishes its first measured prior (`KR-81`) — otherwise every Fire of the channel refuses the
release's priors — and an estimate whose prior is `measured` says how many rows it rests on.

**To F09.** `AR-F09-40` a `run` event when a run ends (D-F18-5).

**To F10.** `AR-F10-40` a cheap sample of each running service's process for the sampler, and `service` events.

**To F11.** `AR-F11-40` the endpoint hands each `RequestTiming` to a sink F18 provides, beside the memory ring.

**To F12.** `AR-F12-41` the routes of D-F18-16 (with D-F18-23's `GET /fire/v1/usage`), the `sample` event on
`/fire/v1/events`, and `api_features` `sharing`, `metrics`, `telemetry`, `usage`.

**To F13.** `AR-F13-40` the welcome's switch posts `{ "results" }` to `/fire/v1/sharing` (which sets `shown_at`)
and its preview reads `/fire/v1/sharing/preview`, drawn when `api_features` names `sharing` (D-F13-48).

**To F14.** `AR-F14-40` the dashboard's charts read `/fire/v1/telemetry/series`, its sharing settings
`/fire/v1/sharing` and its receipts page `/fire/v1/sharing/receipts`.

**To F15.** `AR-F15-42` `fire share` (D-F18-16) and `fire serve --telemetry-replay <dir>` (D-F18-23);
`AR-F15-41` exit 27 (shared with F17's codes).

**To F19.** `AR-F19-41` `--share-results on|off` sets the switch with `decided_by: flag` and `shown_at`;
attaching sets `shown_at` with `decided_by: controller` and the policy's switch, on when it names none
(D-F18-10 rule 1); a
controller pulls `/fire/v1/telemetry` and `/fire/v1/metrics`, which this spec serves and never pushes.

**To the knowledge base** (numbered as a block so that requests made at the same time do not collide):

- `KR-80` The result row gains an optional `coefficients` object (D-F18-20), and the result schema's `source`
  `user-shared` rows carry the shared data's licence (CC BY 4.0 by default).
- `KR-81` A generator (`kb results`) that rewrites the result articles and gives priors `basis: measured` from
  `ours` and `user-shared` rows; `policy/thresholds.yaml` gains `stats.bucket_min_rows`, `stats.outlier_mad`
  (proposed 3, KB design §6.1) and `stats.min_rows_for_measured_prior` (proposed 8), each a proposal with what
  replaces it; `basis` gains `measured`, published only once Fire's `develop` reads it (`AR-F06-42`).
- `KR-82` CI merges a pull request labelled `stats-rows` by itself when it touches only `results/rows/**` and
  generated files and passes; any other change in it removes that.

## 9. Proven where

| Claim | Proven by | Its runtime proof needs |
|---|---|---|
| Sampling, minutes, retention, events, the feeds | unit tests with fake readers and a fake clock; the server's tests over HTTP on loopback | each card family's reader on a test machine with that card |
| The switch, eligibility, the scrub, the preview, receipts | unit tests over fixture records; a recording transport | — |
| Nothing sent with the switch off | the recording transport across a whole setup | a network capture on a test machine (the M7 exit demo) |
| The ingest's contract and its refusals | its tests over fixture envelopes and a fixture release; the binary on loopback | the deployed service |
| The daily job | its tests over a fixture checkout | the first pull request on `ever-co/fire-kb` from the deployed job |
| Measured priors | the knowledge base's generator tests (`KR-81`) | enough shared rows |

## 10. After M7

- **M8.** A controller's `--share-results` (F19); the fake controller pulls the cursor feed and scrapes the
  metrics in its suite.
- **Later.** Rows of other model types (speech, image, video, M6's benchmarks) share the same envelope with their
  own `test` values once F06 records them; nothing here changes.

## 11. Decisions of the built telemetry (M7)

Decisions that make §4 concrete.

**D-F18-24 — Two more reasons a record is not shared, one more reason a send fails.** `NotShared` adds
`RELEASE_NOT_STATED` (a record written before `AR-F06-41`, which states no release, is never shared: there is
nothing to check its pins against) and `ALREADY_SHARED` (the ingest accepted it before). `SendFailure` adds
`INGEST_NOT_OPEN`: this build knows no ingest that is open (D-F18-21) — `fire share send` exits 27 with it and the
rows stay queued.

**D-F18-25 — What a series says it was read from.** `SeriesDocument.source` is `samples`, `minutes` or
`minute_buckets` (a quantile read from the minutes' buckets, so a bucket's bound); the usage document's quantiles
carry `"from": "buckets"` as D-F18-3 says.

**D-F18-26 — `config.json`'s `telemetry` section is written only when a setting differs from its default,** so an
install that never changes one keeps the file it had.

**D-F18-27 — The sender's memory is not the receipts.** `telemetry/shared/state.json` keeps every record exchanged
for good (accepted, with its `row_id`, or refused for good, with its code) apart from `receipts.jsonl`, which a
person may clear (`fire share receipts --clear`): clearing receipts never sends a row twice. An entry is pruned
30 days after its record was made, when `TOO_OLD` would refuse it anyway. A receipt's id is `rct_` and the first 16
hexadecimal characters of its body's SHA-256.

**D-F18-28 — `measured` is read first here.** `PriorBasis` has `measured`; the contract table names it "read
first here", and the cross-repository comparison agrees once the knowledge base adds it (`KR-81`). `fire plan` says "measured on N machines like this one".

**D-F18-29 — Shared stats are on by default** (D-F18-10), with an opt-out, and nothing leaves before a person has
seen the switch (`shown_at`).

**D-F18-30 — A record's pins are checked against the release Fire holds; the envelope names the record's own.**
Fire keeps one release; eligibility (D-F18-11) asks it whether the record's artifact is pinned with that digest
and its engine build is in it, and the envelope names the release the record was made under, which the ingest
checks for itself (D-F18-17). A record whose release has since been replaced is shared only while its pins
still hold.

**D-F18-31 — The newest event file is kept while events are kept,** whatever its day, so that `seq` goes on
after a pause longer than `telemetry.events_days` (D-F18-5's "read from the last line at open").

**D-F18-32 — One scrub, read at both ends.** The ingest depends on `fire-telemetry` and checks every row with the
same functions Fire scrubbed it with (the closed `ShareRow`, the text patterns, the declared flags,
`ReleaseFacts`), so the two ends cannot come to read a row two ways. The text patterns are the signed schema's,
compared with the copy `fire-types` keeps by a test.

**D-F18-33 — The ingest's releases are state roots `fire kb sync` keeps** (`stats-ingest serve --kb-root <root>`,
repeatable), each refused unless accepted at built-in trust; the ingest fetches nothing itself. The licence of a
completed row is `CC-BY-4.0` unless the deployment names another.

**D-F18-34 — A-F18-16 is proven in process first.** Fire's queue, preview and sender post over a real loopback
socket to the ingest's listener, and the daily job writes the row into a fixture checkout; the row that lands is
the preview's plus the four fields the ingest fills. The same run through `fire share send` comes with the
command.

**D-F18-35 — The outlier rule is read from the release.** `stats-ingest publish` reads `stats.bucket_min_rows` and
`stats.outlier_mad` from the newest release's thresholds (`KR-81`); a release that states neither moves no row
out, and the pull request's body says so. A bucket whose median absolute deviation is 0 moves nothing out. A row
is moved out when any of its measurements is an outlier of its bucket.

**D-F18-36 — What the ingest writes outside its volume.** One JSON line per request on its standard error —
`route`, `status`, `accepted`, `rejected` — and one `listening <address>` line on its standard output at start.

**D-F18-37 — `fire share` before the routes.** The command works on the state root itself, under the lock for
`on`, `off`, `send` and `receipts --clear`; while `fire serve` holds the lock it asks that server when the
server's `api_features` names `sharing` (D-F15-45) and is otherwise refused with 4, until the routes of D-F18-16
are mounted. `fire share receipts` lists the newest 100. The sender's transport posts with `fire-net`'s
`post_json` (`AR-F03-42`, never retried, answer capped at 64 KiB, `User-Agent: ever-fire`), or — for a loopback
address a development build names — with the loopback client.

**D-F18-38 — Who decided, through the route.** `POST /fire/v1/sharing` records `decided_by: setup`; `fire share
on|off` asked of the server that holds the lock goes through the same route and records the same.

**D-F18-39 — The `sample` event carries the sample.** After each tick the event's data is the `Sample` itself — one
moment, every figure it has — from which each live series' newest point is read by the metric's name; one event
per tick, not one per series. It is sent live only, with no `id` (as `hello`): it never moves a reader's place
in the stream, and a reader that connects again is not sent stale readings.

**D-F18-40 — A series is keyed by `device=` or `model=`, never `key=`.** The server refuses a query parameter named
`key` as a credential sent in the address (`CREDENTIAL_IN_URL`, F12) before any reader sees it. The document keeps
its field `key`.

**D-F18-41 — Query parameters are strings held to patterns.** In the OpenAPI document each parameter of these routes
is a closed vocabulary (`metric`) or a string with a pattern, which is what the view's generator reads; the
reader checks the ranges: `limit` 1 to 1000, `days` 1 to `telemetry.minutes_days`, `cursor` a count. `from`
defaults to an hour before `to`, `to` to now. An undeclared parameter, one named twice, or a value not of its
kind is `QUERY_INVALID`; only `:` may be percent-encoded (`%3A`).

**D-F18-42 — What the sampler reads.** The processor and memory (a window from one tick to the next,
`fire_engines::machine_window`), each instance's state and model from the starter, and the free space of the model
store's volume; the cards (`AR-F02-40`, D-F18-47) and each instance's live resident memory (`AR-F10-40`, D-F18-49)
as §11.1 says. A figure that cannot be read is absent, never nought. `fire_models_loaded` counts the instances that
are ready.

**D-F18-43 — The sampler runs whatever holds the lock; it writes only while this server holds it.** Every tick
gives the `sample` event and the metrics' newest sample; samples, minutes and events are written, pruning happens
and the sender runs only while this `fire serve` holds the state root's lock (D-F18-8), so a server that never
took the lock leaves the root as it was. The sender looks every five minutes and sends when its back-off allows.

**D-F18-44 — `POST /fire/v1/benchmarks` waits.** A benchmark outside a setup run has no command yet (F06, F15);
`GET /fire/v1/benchmarks` is served (`benchmarks`), and `benchmarks_write` is not named in `api_features`, so the
dashboard draws "Run a benchmark" as not served (F14 D-F14-5).

### 11.1 The cards, the processes, and the coefficients

The knowledge base's half is its K09 (`KR-80` … `KR-82`).

**D-F18-45 — A row states its coefficients, and the priors they are of** (`AR-F06-40`, `KR-80`; F06 D-F06-91).
When F06 writes a record whose row can be stated, the row gains:

```json
"coefficients": {
  "estimator_version": 1,
  "pool": "vram",
  "achieved_gbps": 412.3,
  "pp_reference_tps": 2104.0,
  "priors": {
    "achieved_gbps": "prior.nvidia-cuda.13g5-to-25g5.achieved",
    "pp_reference_tps": "prior.nvidia-cuda.13g5-to-25g5.pp"
  }
}
```

It is the estimator's own arithmetic run backwards (`fire_estimate::coefficients`), over the row's measurements,
the plan's speed basis and the release the record is made under:

| Field | What | Absent when |
|---|---|---|
| `estimator_version` | `fire_estimate::ESTIMATOR_VERSION`, 1 for D-F06-14 … D-F06-17's arithmetic; also written into `estimate_at_time.estimator_version` | never, when the object is there |
| `pool` | the memory pool the weights were read from: `vram`, `unified`, `ram` | never |
| `achieved_gbps` | the `tg` measurement at depth 0, in tokens per second, times the plan's bytes per token for that device, over 10⁹ | no `tg` at depth 0; a mixture of experts (its factor and its bandwidth cannot be told apart from one row) |
| `bandwidth_fraction` | `achieved_gbps` over the fact the applying fraction row names in `of`, on this machine | the applying bandwidth row is not a fraction, or the fact is not known |
| `pp_reference_tps` | the `pp` measurement at depth 0 times the model's active parameters over the `reference_params_b` of the first `pp_reference_tps` row that applies | no `pp` at depth 0, no such row applies, or a mixture of experts |
| `priors` | for each coefficient stated, the id of the release's row that applied to this machine for it — found as the estimator finds it: backend, pool, `when` over the machine's facts, the table's order | the coefficient has no applying row (it is stated without an entry) |

The whole object is absent when the weights were not on one device (a split's time is a sum of two, and one
bandwidth cannot be read back from it), when the plan states no speed basis, and when no figure above can be
stated. The record keeps the figures whole; they are rounded when they leave the machine (D-F18-46): the two
speeds and `achieved_gbps` to one decimal, `bandwidth_fraction` to three. *Reason:* the knowledge base pools by the prior a row names and never re-evaluates a
predicate over a scrubbed row, which no longer carries the facts the predicate reads (D-F18-12): one arithmetic,
in one place, on the machine that has the facts. The numbers say nothing the row does not already say — a speed
and the size of a file the release pins.

**D-F18-46 — The scrub keeps the coefficients and holds the priors to the release.** Step 3 of D-F18-12 gains a
twin: an entry of `coefficients.priors` survives when its id is a row of the release's prior table whose
`coefficient` is the entry's key (`ReleaseFacts::prior`), and is dropped otherwise, and the preview says which. The
numbers are rounded again as D-F18-45 says. The ingest checks the same with the same function (D-F18-32), against
the envelope's release; a dropped entry is never a refusal.

**D-F18-47 — One reading per card, per tick, from readers opened once** (`AR-F02-40`; F02 D-F02-72).
`fire_probe::cards::Cards` is opened when `fire serve` starts and asked once per tick; each source behind it is a
`CardSource` (`read(&mut self) -> Vec<DeviceReading>`), so a test hands recorded readings:

| Source | Systems | Gives | Keyed by |
|---|---|---|---|
| NVIDIA's management library, opened once and kept | Windows, Linux | busy, memory used and total, temperature, power | the bus address, as the profile keys it |
| the graphics performance counters, one query kept open: `GPU Engine(*)\Utilization Percentage` summed per adapter and engine, the busiest engine being the adapter's figure; `GPU Adapter Memory(*)\Dedicated Usage` and `…\Shared Usage` | Windows, every vendor | busy (a rate: the first tick after opening has none), memory used — the dedicated usage on a discrete adapter, both together on any other (as D-F02-60 counts a process) — and, on a discrete adapter, its own memory from the graphics interface's list | the adapter's locally unique id, mapped to the id `gpu::device_id` gives |
| each card's folder in the kernel's device tree: `gpu_busy_percent`, `mem_info_vram_used`, `mem_info_vram_total`, and its `hwmon` folder's `temp1_input` (millidegrees) and `power1_average` or else `power1_input` (microwatts) | Linux, every driver that writes them (AMD's) | busy, memory used and total, temperature, power | the bus address |
| the accelerator's `PerformanceStatistics` in the I/O registry (`ioreg -r -d 1 -w 0 -c IOAccelerator`): `Device Utilization %` and `In use system memory` | macOS, Apple | busy, memory in use | the id the profile gives the Apple device |

The figures of one card from two sources are merged figure by figure, the vendor's library winning. A source
that cannot be opened (no library, no counters) gives nothing until the server starts again; one that fails a
tick gives nothing that tick. Intel cards on Linux, and temperature and power everywhere but where the table says,
are absent: reading them needs an administrator (§5). The whole read lies inside D-F18-2's budget; past it, a
tick's `devices` is empty. The fixtures are written from each source's documented format — the library's units,
the counters' instance names (D-F02-60), the kernel's documented files, the registry tool's text — because recordings
from real cards wait for test machines with those cards. The Windows row is proven for one integrated adapter: on
a machine whose counters read its processor graphics, `fire serve` on a scratch root writes
`fire_gpu_utilization_percent` and `fire_gpu_memory_used_bytes` for `gpu:pci:0000:00:02.0`. There the graphics
interface and the counters can name the adapter by two different locally unique ids (Fire's process runs outside
the person's session); so one listed adapter that matches no counter id and one
counter id that matches no listed adapter are the same adapter, and with more than one of either nothing is
guessed (`cards::counted`). The probe's own use of the counters for a card's processes (D-F02-60) keys by the same
id and may meet the same mismatch — F02's to look at.

**D-F18-48 — `--telemetry-replay <dir>` replays recorded readings** (D-F18-23.1, `AR-F15-42`; F15 §14). `fire
serve --telemetry-replay <dir>` reads the folder's `*.txt` files in name order, one tick each, round and round.
Each file's first line names what it holds, and the rest is that source's own text, read by the same parser the
live source uses where the live source reads text:

| First line | The rest |
|---|---|
| `# nvidia-smi --query-gpu=pci.bus_id,utilization.gpu,memory.used,memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits` | the vendor tool's lines for that query |
| `# ioreg -r -d 1 -w 0 -c IOAccelerator` | the registry tool's text |
| `# sysfs <bus address>` | `<file>: <contents>` lines of D-F18-47's files |

Accepted only when this build or the synced release is trusted for development, as `--os-standin` is (D-F15-30) —
refused as usage before anything is served otherwise; every sample it writes carries `"replayed": true`. A file
whose first line names no source, or that gives nothing, is a tick with no device.

**D-F18-49 — An engine's live memory and processor share** (`AR-F10-40`; F10 D-F10-108). The thread that owns
the supervisor of `fire serve` (D-F12-47) takes `Supervisor::sample` of each running instance each time it says
what it holds (every half second while it is not loading or unloading) and keeps it beside the instances' states.
The sampler's `ServiceReader` reads it (`fire_telemetry::ProcessShares`): `resident_bytes` from it, and
`cpu_percent` from two samples of the same process — the processor time between them over the wall time between
them, a share of one logical processor as `ServiceReading` defines it (so a busy engine on eight processors can
read 800). A sample older than one tick is not that tick's: its figures are absent, which is what a load or an
unload (when the thread does not look) gives.

**D-F18-50 — `service` events come from the supervisor** (D-F18-5; F10 D-F10-109). Every move of an instance's
state is one `service` event, written by the supervisor that made it through `events::note`, under the lock it
holds — `fire serve`'s and `fire setup`'s alike — with `data` `{ "service_id", "from", "to", "reason" }`.
`reason` is one closed word:

| `reason` | The move |
|---|---|
| `registered` | an instance was registered (`from` is absent) |
| `asked` | a start, stop, load or unload a caller asked for began |
| `restart` | a start after it ended by itself began |
| `ready` | its ready probe passed and its proof held |
| `start_failed` | a start ended without the instance ready |
| `ended` | its process ended without being asked |
| `restart_limit` | it ended as often as its limit allows: `degraded` |
| `stopped` | a stop a caller asked for ended |

Nothing else: no process id, port, path or message. Opening a state root moves no instance (a process left
behind is ended and its instance stays `registered`), so it writes no event. The capped-samples line keeps its own kind (D-F18-4's event).

**D-F18-51 — `POST /fire/v1/benchmarks` waits** (D-F18-44). Neither F06 nor F15 defines what it starts:
a benchmark outside a setup run needs a standalone command (`fire bench`), which no spec has yet.

**D-F18-52 — The sampler's thread reads the cards and the processes:** the
`device.*` series and the `fire_gpu_*` lines exist wherever D-F18-47 reads a figure, and
`fire_service_resident_bytes` wherever D-F18-49 does.

**D-F18-53 — The order of the two repositories, for the coefficients.** The knowledge base's `coefficients` (`KR-80`)
merges first, because Fire may not write a field the signed row schema refuses; Fire's `coefficients` follows
with the copy of that schema in `fire-types/tests/kb/schema-1`. The knowledge base's `measured` basis and the
generator (`KR-81`) merge only after Fire reads them, which it does (D-F18-28).

- **A-F18-19** (D-F18-45) Over fixture plans and records: a dense model on one card gives `achieved_gbps` equal to
  `tg × bytes_per_token / 10⁹` and the applying row's id; a fraction row gives `bandwidth_fraction` over its fact;
  `pp_reference_tps` scales by active over reference parameters; a split, a mixture of experts, a missing `tg` at
  depth 0 each give what the table says; the row with its coefficients passes the knowledge base's row schema.
- **A-F18-20** (D-F18-46) A prior id the release does not hold, or holds for another coefficient, is dropped and
  named in the preview; the ingest gives the same row.
- **A-F18-21** (D-F18-47) Each source over its fixtures: the figures it gives and only those; a card two sources
  read is merged with the vendor's figures winning; a source that cannot be opened gives nothing; the counters'
  busy figure is the busiest engine; units turned (millidegrees, microwatts, milliwatts, mebibytes).
- **A-F18-22** (D-F18-48) A replay folder gives its ticks in order and starts again; each sample is `replayed`;
  the flag on a release trusted at built-in level is a usage error before anything is served.
- **A-F18-23** (D-F18-49) A reader over fixture samples gives `resident_bytes`, and `cpu_percent` from two samples;
  a sample older than a tick gives neither.
- **A-F18-24** (D-F18-50) Through the supervisor and the stand-in engine: register, start, ready, an end it did not
  ask for, a restart and a stop each write one `service` event with its words, `seq` rising.

## 12. The knowledge base's requests — a row names what ran

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. One decision is this spec's,
outlined; its members need the knowledge base's row schema to state them first (F01 D-F01-56).

**D-F18-54 — A run log and a shared row name the file that ran, and the knobs that were changed** (`R-K13-7`,
`R-K11-14`).

*The run's own record.* The journal's line for the stored model, the benchmark's record and the calibration
name a model by the ids a plan uses. For a tier candidate those ids are Fire's own (`candidate.<repo8>.<sha256>`),
which mean nothing to anybody else. So every record that names a model's file also carries, for a tier
candidate, `hub: { repo, revision, file, sha256 }` — the four things a pin of a curated entry is written
from (the knowledge base's D-K13-12) — read from the taken line, never from an address. `fire status` and
`fire models` show the repository beside the id.

*The shared row.* A row of a tier candidate's build carries the same four in `model.hub` in place of a
curated model's id, and the scrub of D-F18-12 keeps them: they name a public file and nothing of the machine
or the person. **It waits:** the knowledge base's row schema is closed and states no such member
(`result-row.schema.json`, `model`), so a row that carried it would be refused. Asked of the knowledge base
as `KR-FCAND-3`: `model.hub` on a row, and `model.id` then optional. Until it is stated, a benchmark of a tier
candidate is recorded on the machine in full and **not shared**: the gate of D-F18-11 reads the pins the
release signed, not the ones Fire wrote from a taken line, so the record is `MODEL_NOT_PINNED`, and `fire share
preview` lists it so. A row may not name a file by an id only this machine knows.

- **A-F18-25** A setup of a taken candidate over the stand-in path leaves the four in the stored model's
  journal line and in the benchmark's record; `fire share preview` lists that benchmark as not shared,
  `MODEL_NOT_PINNED`, and every other row unchanged.

## 13. A request of F06 §21 — a row measured with a knob changed

**`AR-F18-TUNE-1`** (F06 D-F06-111; the knobs half of D-F18-54 above). A tuning's trial measures the engine in a
configuration that is not the plan's own, and the tuning beyond threads (F06 §21) makes that configuration one of
several settings — some of which may change the model's answers. Asked of this spec: a benchmark's record states
the configuration it was measured in when that is not the plan's (`TuningRow.knobs` less the base), and
`fire share` holds such a record back with a reason of its own until the knowledge base's row states
`conditions.knobs` (its R-K11-14; F06's R-F06-9); then it is shared with them.

*What is built.* The knowledge base's row states `conditions.knobs`, so the record carrying the configuration is
all that is needed. A tuning's trial gives its `Subject` the knobs its
configuration has off their base (`fire_bench::Subject.knobs`), and the record's row carries them as
`conditions.knobs`. `fire share` then shares such a row with them, never as a plain one. A row of the plan's own
configuration carries none. The scrub refuses a row whose knob id does not have the row's pattern, or whose value
is not a string, a number or a yes or no (`FIELD_REFUSED`). No new reason to hold a row back is needed. *Proven
by:* `fire-bench` `tests/kinds.rs` (the row says the knobs it was given), `fire-telemetry` `share/scrub.rs` (the
pattern is the signed schema's), and the contract test of `fire-types` over the copy at fire-kb `7fcf0f4b`.

## 14. A row of an engine that drafted tokens

**D-F18-55 — A row measured while tokens were drafted is not shared until a row can say so.** F06 D-F06-114 writes
in the benchmark's record how the engine drafted. The knowledge base's row is closed and has no member for it
(F06 R-F06-10), and a drafted speed sent without it would be read beside plain ones and move their prior. So a
record whose `drafting.method` is neither `none` nor `unstated` is held back with `DRAFTING_NOT_IN_ROW`, after the
model and the engine were found in the release and before the release's trust is asked. It stays on the machine in
full, and `fire share preview` lists it. A record that says nothing of drafting, or that it is not known, is shared
as before. When the row states the member, Fire copies the schema, writes it in `conditions`, and the code has no
more record to hold back.

- **A-F18-26** (D-F18-55) `fire-telemetry` `tests/share.rs`: a record with a method is `DRAFTING_NOT_IN_ROW`; one with
  `none`, with `unstated` or without the member is shared as it was.

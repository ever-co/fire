---
title: "Privacy"
description: "What leaves the machine with Ever Fire: the anonymous result rows of its benchmarks, shown before anything is sent and switchable at any time; the requests Fire makes to fetch what it installs and to check for its own updates, which carry no identifier; and nothing else."
sidebar_position: 8
---

## What is shared

One thing: the **anonymous result row of a benchmark** — what a model measured on an engine on hardware like
yours — sent to the [knowledge base](/knowledge-base) so that every machine's estimate gets better with every
machine measured.

Sharing is **on by default, and nothing is sent until you have seen the switch**: setup shows it, the dashboard
shows it, and `fire share on` or `fire share off` sets it. Turning it on shares what is measured from then on,
never what was measured before; turning it off stops at once, and nothing that was waiting is ever sent.

**On a machine attached to a controller**, the controller decides the switch from the moment it attached: its
policy's `share_results` when it states one, your own switch otherwise, and sharing whatever is measured from then
on. While its policy states the switch, `fire share on|off` is refused (`SETTING_MANAGED`). Nothing measured while
the attachment held sharing off is ever sent — not after it turns sharing on, and not after a detach. At detach your
own switch applies again, as you last set it; if nobody ever showed it on this machine, nothing is sent until
someone does. A shared row never carries the attachment's labels, its id or the controller's name.

`fire share preview` prints **the exact bytes** the next send would post, and `fire share receipts` keeps every
byte that was sent, with its digest and what the ingest answered. See [`fire share`](/cli#fire-share).

## The fields of a shared row

| Part | Fields | Notes |
|---|---|---|
| `hardware` | `fingerprint`, `class`, `os.family`, `os.version`, `cpu.model`, the two core counts, `cpu.isa`, `memory.total_gib`, `memory.type`, `memory.configured_mts`, `memory.measured_bandwidth_gbps`, each graphics card's `vendor`, `model`, `vram_gib`, `driver`, `pcie`, `unified_memory`, `storage.bus`, `storage.seq_read_mbps` | the `fingerprint` is the first 16 hexadecimal characters of a hash of these fields alone: two machines alike in them have the same one. Memory is rounded to a whole GiB, a card's memory and the bandwidth to one decimal, the disk's speed to ten |
| `engine` | `id`, `build`, `backend`, `context`, `sequences`, `flags` | a flag is kept only when the knowledge base declares it and its value is a number, a yes or no, or one of its declared values: anything else — a path, for one — is left out, and the preview says which |
| `model` | `id`, `artifact`, `sha256` | the model's file as the knowledge base pins it |
| `measurements` | `test`, `tokens`, `depth`, the speed or time, its spread, the engine's own token counts, the wait before the engine | |
| `placement`, `process` | how much memory the model held, and where | the counter each figure was read from is named |
| `estimate_at_time` | what the plan expected | |
| `coefficients` | `estimator_version`, `pool`, `achieved_gbps`, `bandwidth_fraction`, `pp_reference_tps`, `priors` | what the measured speeds imply for the knowledge base's prior table, worked out on your machine with the estimator's own arithmetic from the speeds and the model's size above, and the ids of the table's rows they belong to — kept only when the release holds those rows; nothing in it the row does not already say |
| `conditions` | on mains power, throttled, how busy the processor and memory were; for a row a tuning measured, each engine setting it changed and its value | a row taken on battery or throttled is not shared |
| `profile` | the benchmark profile | |

The envelope around the rows names the knowledge-base release they were measured under and nothing else. The
request carries no cookie and no identifier; its `User-Agent` is `ever-fire`.

## What is never sent

No host name, user name, path, serial number, network address, account, install id or machine id; no prompt and
no answer; no record id or row id (the ingest makes its own); not the time — the ingest writes the **day** it
received a row, nothing finer. Fire's own samples, its per-minute usage, its events and its logs stay on the
machine, and Fire sends them nowhere. A [controller you attach](/managed-mode) may read the counts on the loopback
address with its token — it pulls, Fire never pushes — and only while you let it (`telemetry_to_controller`).

## At the ingest

The ingest is written but **not running yet**, and where it is served is not decided. This is what it is built
to do.

The ingest keeps each row it accepts, with the day, under the shared data's licence (CC BY 4.0 by default). It
keeps no address, no header and no time; to limit abuse it counts rows per sender for one hour, in memory, under a
key made when it starts and never written. Once a day it proposes the day's rows to the knowledge base; outliers
are moved out by the knowledge base's own rule. A row in the knowledge base is a permanent public record:
because nothing in it points to a person or a machine, it cannot be found again to be withdrawn, which is why
the scrub is strict and the receipt is your copy.

**Sharing is not open yet.** No build names an ingest until its hosts are set up; until then `fire share send`
says so (`INGEST_NOT_OPEN`) and keeps the rows on this machine. The knowledge base's side — merging the shared rows
and moving outliers out — is not built either.

## What else leaves the machine

Fire fetches what it needs, and each request carries no identifier of you or of the machine — no cookie, no id,
the `User-Agent` `ever-fire`:

- **the knowledge base**, when you sync it (`fire kb sync`, or from the page);
- **the downloads a plan names** — engines and model files — each checked against the signed knowledge base;
- **its own update check**, while the server runs: five minutes after it starts and once a day, while
  `updates.check` is on. It asks for the channel's newest release and nothing else. See
  [What a check sends](/updates#what-fire-checks).

If you choose a brain that runs off the machine, it receives the minimised context of each question during setup.
See [The brain](/brains). With the local brain, or none, setup sends nothing.

Nothing else leaves the machine. When you attach it to a [controller](/managed-mode) such as
[Ever One](/with-ever-one), the controller reads counts, timings and resource use by asking Fire on the machine; Fire
sends it nothing.

## What is never collected

- User names
- Host names
- Paths
- Keys
- Prompts

[What the probe reads](/machine-probe) is the field-by-field list for the one thing Fire does look at closely:
your machine's own hardware.

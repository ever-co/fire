# `dash-usage` — usage and history after requests through the endpoint

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust (the recorder's fixture) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, on the root `dash-settings` left |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made: the pair as `dash-served`'s note says; access without a key turned on through the forwarder
(`POST /fire/v1/settings {"keyless_loopback":true}`); six chat requests sent to the endpoint from this machine with
no key; then the flow, which first waits — recording nothing — until the minute holding them has closed and the
usage counts them:

```text
pnpm --filter ever-fire-web record --flow dash-usage --through <the forwarder's port>
```

What it shows: the setup view's and the dashboard's reads (`load.*`, `board.*`); the machine; the usage document,
one day and one model with six requests and the tokens the stand-in stated; each series of the machine (processor
busy, memory available and total, the models volume's free space), of the graphics processor the profile names
(busy, memory used and total, temperature, power) and of the served model (requests, completion tokens, first byte
and generation speed at p50), for the last fifteen minutes (from the samples, step 10 s), the last day (from the
minutes, step 60 s) and the last thirty days (step 1920 s); and access without a key turned off again (`keyless-off`).
The server is the one `dash-served` started: the fifteen minutes hold its samples since then. The flow waits, recording
nothing, until each of the machine's series holds at least three readings of the last fifteen minutes: the
page's chart tests need more than two, and a machine too busy to be read gives none for a while.

Record it on a machine whose quick look names a graphics adapter: the flow asks the device series once for each,
as the page does, and the page's test of those series needs one (`src/dashboard/system.test.tsx`). The
recording-drift gate takes those exchanges for the machine's own, so a runner without an adapter compares.

Not in it, and why: a graphics card's readings. The machine the page reads is the quick look at the PC that
recorded, whose one graphics adapter is the processor's own: the sampler gives its utilisation and the memory it
uses, and no temperature and no power, so those two series are empty — as served. Readings of a card come from
F18's development source (`--telemetry-replay`, D-F18-23) in `dash-gpu` (spec F14, D-F14-23). Thirty days of
history: this root is minutes old.

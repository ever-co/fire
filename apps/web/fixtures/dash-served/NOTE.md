# `dash-served` — a configuration served by the stand-in engine, and every act the dashboard offers on it

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`: the evaluation release of `fire-eval`, rebuilt and signed by the first path's fixture (`crates/fire-cli/tests/path.rs`), development trust |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host` (spec F12 §9.13), on a new state root |
| The machine | the first path's recorded profile (`desktop-16gb`), handed to the server with `--profile`; the operating system is the stand-in's folder (`--os-standin`); the engine is the stand-in engine, which answers as it is told and generates two milliseconds apart (`FIRE_RECORD_GENERATES=1`) |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made (spec F14, D-F14-23):

```text
FIRE_RECORD_FIXTURE=<apps/e2e/.state/drift/dash/fixture> FIRE_RECORD_GENERATES=1 \
  cargo test -p fire-cli --test path the_recorders_fixture -- --ignored --nocapture
fire kb sync --kb-source <…>/bundle --kb-keys <…>/keys --state-dir <…>/state
fire serve --port 0 --json --log-requests --kb-source <…>/bundle --kb-keys <…>/keys --artifact-source <…>/source \
  --os-standin <…>/os --profile <…>/profile.json --state-dir <…>/state
FIRE_STATE_DIR=<…>/state FIRE_WEB_API_PORT=<fire's port> FIRE_WEB_PORT=<a free port> pnpm --filter ever-fire-web dev
pnpm --filter ever-fire-web record --flow dash-served --through <the forwarder's port>
```

The fixture's root is initialised and not synced; the release is synced from the command line before the server
starts. Then `dash-settings`, `dash-usage` and `dash-refusals` were recorded on the same root and the same server, in
that order.

What it shows: the setup view's reads on a new root (`load.*`); a plan from the release's default workload, approved
as its review asks and carried to `DONE` (`run-done.*`, its tuning and benchmark); everything the dashboard reads
where the status names its feature (`board.*`: capabilities with the measured figures, the engine instances with
their `offers`, the residency, the store, the catalogue, the keys, the settings, F17's update document, sharing
with its preview and receipts, usage, the benchmark records, the knowledge base, the brains, what is served, the
runs); each instance's log; one instance stopped (`202`), offering `start`, started, and restarted; one model
unloaded and loaded through the residency; a key made (`201`; its text replaced with zeros, as `recording.json`
says under `replaced`), listed and revoked. The stream throughout holds `status`, `services`, `service_state` and
`sample` events beside the run's; a sample of a machine too busy to be read holds no reading.

Not in it, and why: the endpoint's usage is empty here — no request had been sent through the endpoint when it was
read; `dash-usage` sends some. Nothing was elevated, installed or restarted on the machine that
recorded it.

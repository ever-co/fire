# `setup-rerun` — the machine changed after a setup: the server says so, and a new plan measures it again

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`: the first path's release (`crates/fire-cli/tests/path.rs`), development trust |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host`, on a root set up from the command line |
| The machine | the first path's recorded profile (`desktop-16gb`) with `--profile`, swapped during the flow for another recorded profile of the evaluation set (`profile-another.json`, F12 D-F12-82); the engine is the stand-in engine, generating two milliseconds apart (`FIRE_RECORD_GENERATES=1`), so that its benchmark always has a figure for generation (spec F20, D-F20-54) |

*Recorded again* on 2026-11-27 by `pnpm --filter ever-fire-e2e record --only setup-rerun`, on Windows 10, after the other recording of that day. That one happened to measure the benchmark on a quiet machine: other processes used 18.75 % of the processor, under the profile's 20 %, so its requirement held, and its speed, working set and buffers were judged. The pipeline's runner is never that quiet, and the set held before it measured 99.9 %: the requirement (`load.cpu_other_percent` at most 20, `power.ac_online`) is not met, the figures are `REQUIREMENT_NOT_HELD`, and the tuning has no `base_value`. This recording measured 52 % and says so, as the pipeline does. Whether the requirement holds is the recording machine's load, not Fire's: the drift gate compares it only because it is a contract word.

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made:

```text
FIRE_RECORD_FIXTURE=<apps/e2e/.state/drift/rerun/fixture> FIRE_RECORD_GENERATES=1 \
  cargo test -p fire-cli --test path the_recorders_fixture -- --ignored --nocapture
fire kb sync --kb-source <…>/bundle --kb-keys <…>/keys --state-dir <…>/state
fire setup --intent balanced --yes --consent large_download --brain none --profile <…>/profile.json \
  --artifact-source <…>/source --os-standin <…>/os --state-dir <…>/state
fire serve --port 0 --json <the fixture's arguments>
FIRE_STATE_DIR=<…>/state FIRE_WEB_API_PORT=<fire's port> pnpm --filter ever-fire-web dev
pnpm --filter ever-fire-web record --flow setup-rerun --through <the forwarder's port>
```

The root was set up from the command line before the server started (`DONE`), so the server serves its
configuration from the start. The one pause was answered by copying `profile-another.json` over the
`profile.json` the server was started with — the stand-in's machine changing (D-F12-82).

What it shows: the reads the page makes on a load of a root that is set up (`load.*`); `status-done` without
`rerun`; after the swap, `status-rerun` with `setup.rerun` — `reason: PROFILE_CHANGED`, `planned_for` (the
fingerprint the published run's `PROBE` line records) and `now` (the swapped profile's); the published run's
record, whose intent and workload the page copies; `plan-again` (`202`), for which the server saves the profile
first, so that the new run and the class (`machine-class-new`) are the swapped machine's; and the new run's
documents in review.

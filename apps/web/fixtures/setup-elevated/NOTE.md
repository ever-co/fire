# `setup-elevated` — a plan that needs an administrator and a restart, carried out by the page's requests alone

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`: the evaluation release of `fire-eval`, rebuilt and signed by the first path's fixture (`crates/fire-cli/tests/path.rs`), development trust, with every engine install recipe given a variant that installs a system package and then restarts, stated at S4 (`with_a_runtime_and_a_restart`) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host` (spec F12, D-F12-78, §9.13), on a new root synced from the command line |
| The machine | the first path's recorded profile (`desktop-16gb`), handed to the server with `--profile` (D-F12-79); the operating system is the stand-in's folder (`--os-standin`): nothing was elevated, installed or restarted on the machine that recorded it; the engine is the stand-in engine, generating two milliseconds apart (`FIRE_RECORD_GENERATES=1`), so that its benchmark always has a figure for generation (spec F20, D-F20-54) |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made (spec F13, D-F13-52):

```text
FIRE_RECORD_FIXTURE=<apps/e2e/.state/drift/elevated/fixture> FIRE_RECORD_ELEVATED=1 FIRE_RECORD_GENERATES=1 \
  cargo test -p fire-cli --test path the_recorders_fixture -- --ignored --nocapture
fire kb sync --kb-source <…>/bundle --kb-keys <…>/keys --state-dir <…>/state
fire serve --port 0 --json --kb-source <…>/bundle --kb-keys <…>/keys --artifact-source <…>/source \
  --os-standin <…>/os --profile <…>/profile.json --state-dir <…>/state
FIRE_STATE_DIR=<…>/state FIRE_WEB_API_PORT=<fire's port> pnpm --filter ever-fire-web dev
pnpm --filter ever-fire-web record --flow setup-elevated --through <the forwarder's port>
```

The release was synced from the command line before the server started, so the server holds no lock until the
flow's first plan. The one pause — approve the stand-in's prompt — was answered by leaving the stand-in's `prompt`
file at `approve`. Then `setup-undo` was recorded on the same root.

What it shows: the reads the page makes on a load (`load.*`); a plan at S2 (`plan`, `202`) whose review offers
an S4 variant (`with_grant`), and the plan made again at that class (`plan-granted`); the approval with the
digest and the consent the review lists (`202`); on the stream, `approved` with `max_class: S4`,
`elevation_requested` with `prompt: system`, `progress` of each download after its action's `step_started`, and
`waiting_reboot` with `hook: set` and `until: boot`; `WAITING_REBOOT` with `restart` and `resume` offered;
`resume-same-boot` (`202`), after which the run still waits; `restart` (`202`), which the stand-in's helper
carries out as a new boot; `resume-after-boot` to `DONE`; the run's documents, its benchmark and tuning, the
calibration (`404`: none was written for this stand-in), what is served, and a key made (`201`; its text
replaced with zeros, as `recording.json` says under `replaced`) and listed.

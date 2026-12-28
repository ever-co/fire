# `setup-first-run` — a new state root set up to the point of planning, by the page's requests alone

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`: the evaluation release of `fire-eval`, rebuilt and signed by the first path's fixture (`crates/fire-cli/tests/path.rs`), development trust |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host` (spec F12, D-F12-78), on a new root |
| The machine | the first path's recorded profile (`desktop-16gb` of the evaluation set), handed to the server with `--profile` (D-F12-79): saving the profile saves it, nothing of this machine is measured; class `cpu.xs` |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made (spec F13, D-F13-52):

```text
FIRE_RECORD_FIXTURE=<apps/e2e/.state/drift/first-run/fixture> \
  cargo test -p fire-cli --test path the_recorders_fixture -- --ignored --nocapture
fire serve --port 0 --json --kb-source <…>/bundle --kb-keys <…>/keys --artifact-source <…>/source \
  --os-standin <…>/os --profile <…>/profile.json --state-dir <…>/state
FIRE_STATE_DIR=<…>/state FIRE_WEB_API_PORT=<fire's port> pnpm --filter ever-fire-web dev
pnpm --filter ever-fire-web record --flow setup-first-run --through <the forwarder's port>
```

The fixture tool writes a new root (`fire state init`, nothing synced), the release, its key, the artifacts, the
recorded machine and the stand-in's folder, and holds the listener the stand-in engine reports to until a file
`stop` appears beside them.

What it shows: `status` of a new root (no `writer`, `plan` not offered), with the services (none), `active`
(`404`: nothing is set up) and sharing's switch the page reads beside it; the knowledge base not synced (`409`);
the sync as an operation (`202`), followed on the stream to `succeeded`, after which the server holds the lock
(`writer: self`) and offers `plan`; the brains and a local one selected (`200`, the selection as `fire brain set`
stores it); the class before and after the profile is saved (an operation, `202`); the machine, the catalogue and
the release's workloads. This release defines no workload, so no judged catalogue per workload is recorded.

The stream is recorded throughout: each `operation` event as the operation starts and ends, and each `setup` event
after it — and, as on every stream of today's Fire, a `status` event when the status changed and the `sample` the
clock sent.

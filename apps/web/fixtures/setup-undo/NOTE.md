# `setup-undo` — the runs with effects, undone by the page's requests: first keeping the models, then removing them

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust: the elevated release of [`setup-elevated`](../setup-elevated/NOTE.md) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host`, right after `setup-elevated` on the root it left |
| The machine | the first path's recorded profile (`desktop-16gb`) with `--profile`; the operating system is the stand-in's folder (`--os-standin`); the engine is the stand-in engine, generating two milliseconds apart (`FIRE_RECORD_GENERATES=1`), so that its benchmark always has a figure for generation (spec F20, D-F20-54) |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made: as [`setup-elevated`](../setup-elevated/NOTE.md), then, on the same server and root,

```text
pnpm --filter ever-fire-web record --flow setup-undo --through <the forwarder's port>
```

What it shows: the reads the page makes on a load (`load.*`), the configuration `setup-elevated` published being
served; `GET /fire/v1/undo` with the one run that has effects and `may_undo: true`; an undo without the models
(`202`, an operation of kind `undo`, followed to `succeeded`; its `result` is what `fire undo --json` prints: the
system package taken back through the stand-in's helper, the model files kept and named); the list again, the run
now holding only the kept model files; the undo with the models (`models: true`); and the status after each — the
model endpoint with nothing set up (`state: new`). The stream holds the `operation` and `setup` events of both
undos and the run's `undo_applied` events.

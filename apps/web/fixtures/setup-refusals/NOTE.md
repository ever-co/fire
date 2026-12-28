# `setup-refusals` — what the server refuses during a setup, a run cancelled while it is carried, and a prompt declined

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust: the elevated release of [`setup-elevated`](../setup-elevated/NOTE.md) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, `fire serve` with its `Host`, on a new root |
| The machine | the first path's recorded profile (`desktop-16gb`) with `--profile`; the operating system is the stand-in's folder (`--os-standin`); every download held to about half a minute for the engine's archive with `--download-rate`; the engine is the stand-in engine, generating two milliseconds apart (`FIRE_RECORD_GENERATES=1`), so that its benchmark always has a figure for generation (spec F20, D-F20-54) |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made: as [`setup-elevated`](../setup-elevated/NOTE.md) on a new root, with `fire serve … --download-rate
<the fixture's rate>`, and

```text
pnpm --filter ever-fire-web record --flow setup-refusals --through <the forwarder's port>
```

The pauses were answered so: `fire state hold --seconds 30` on the root, from another process, before the
page had written anything, and the flow went on while it held the lock; then once it had ended; and the stand-in's
`prompt` file set to `decline` before the second approval.

What it shows, in order:

| Exchange | Answer |
|---|---|
| `plan-locked` | `409 state_locked` (4) with the holding process's `holder_pid`: another Fire command holds the root (D-F12-60) |
| `approval-wrong-digest` | `409 approval_needed` / `ACTIONS_CHANGED` |
| `approval-consent-missing` | `409 approval_needed` / `CONSENT_MISSING` |
| `approval-restart-not-granted` | `409 conflict` / `RUN_NOT_IN_STATE`: `reboot: now` for a plan made at S2 |
| `restart-not-waiting` | `409 conflict` / `RUN_NOT_IN_STATE`: the run does not wait for a restart |
| `cancel-in-review` | `409 conflict` / `RUN_NOT_IN_STATE`: a plan in review is not carried, so nothing is there to stop |
| `kb-sync`, `kb-sync-again` | the same command sent twice at once, so that the two meet (the flow's `together`): the one Fire accepted (`202`), then the one it refused, `409 conflict` / `OPERATION_IN_PROGRESS` with the first sync's `op_id` in `holder` |
| `approval`, `cancel` | the run carried — the flow waits, recording nothing, for the journal's first step record — (`cancel` offered, `status-carrying`) and cancelled during that step, the engine's download (`202`); it ends `CANCELLED`, the engines it started stopped (D-F12-81) |
| `cancel-again` | `200` with the run as it is: it has ended |
| `plan-granted`, `approval-2` | the plan made again at S4; approved, its elevated step's prompt declined: the action ends `ELEVATION_DECLINED`, the run `FAILED`, and `status-declined` offers `resume` and `undo` |

The stream holds every run event, `progress` of each download after its action's start, and the `operation` and
`setup` events.

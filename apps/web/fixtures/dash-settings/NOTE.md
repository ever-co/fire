# `dash-settings` — the settings and sharing, each change and back

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust (the recorder's fixture) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, on the root `dash-served` left |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made: the pair as `dash-served`'s note says, then

```text
pnpm --filter ever-fire-web record --flow dash-settings --through <the forwarder's port>
```

What it shows: the setup view's and the dashboard's reads (`load.*`, `board.*`); the settings document; access
without a key turned on and off (`keyless-on`, `keyless-off`), the update mode set to `auto_patch` and back; F17's update document, a check asked for (`202`) — it ends
`release_unavailable` (26) with `NO_RELEASE_ON_CHANNEL`, `edge` having no release yet — and the document after it,
with `last_check` and `last_error`; sharing
as a new root has it — on by default and never shown, offering `on` and `off`, with `last_failure:
INGEST_NOT_OPEN` from the server's own sender — then turned off (`sharing-off`: `shown_at` and `decided_by: setup`
set, offering `on`) and on again (`sharing-on`: `on_since` set, offering `off`), the preview read at each; a send
asked for (`202`), which ends refused with `sharing_unavailable` (27) and `INGEST_NOT_OPEN`, because this build
names no ingest that is open yet (spec F18, D-F18-21); and the receipts, empty.

Not in it, and why: no envelope and no receipt. The one record of this root is held back (`REQUIREMENT_NOT_HELD`: what the
benchmark profile asks of the machine did not hold on the stand-in), it was made under a release of development
trust, and no ingest is open (D-F18-21). An envelope's exact bytes and a receipt are recorded once an edge ingest answers a release of
built-in trust (spec F14, D-F14-33).

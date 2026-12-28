# `dash-refusals` — what the dashboard is refused

| | |
|---|---|
| Fire | the server, and the page with F13 D-F13-103 — version 0.1.0-dev, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 66, channel `edge`, development trust (the recorder's fixture) |
| Recorded | 2026-11-20, on Windows 10, through the development forwarder, on the root `dash-usage` left |

*Recorded again* on 2026-11-27 (spec F12, D-F12-145) by the same command, on Windows 10: `api_features` names `kb_candidates`, the route that fetches the release's candidates (`POST /fire/v1/kb/candidates`). The recording-drift gate named that word and nothing else.

*Recorded again* on 2026-11-21 (spec F06, D-F06-94) by the same command, on Windows 10: every device of a plan says how full it is (`memory.devices[].fill`, the share and, where the release names one, its word). The recording-drift gate named that member and nothing else.

*Recorded again* on 2026-11-20 (spec F20, D-F20-49 and D-F20-54) by `apps/e2e/drift/record.ts` — `pnpm --filter ever-fire-e2e record --out ../web/fixtures` — which starts the pair below, runs this flow through the pages' recorder and answers its pauses as this note says. The recording-drift gate records the set the same way on every change and holds it to this one. Nothing in this folder was typed or trimmed.

How it was made: the pair as `dash-served`'s note says, on the same server, then

```text
pnpm --filter ever-fire-web record --flow dash-refusals --through <the forwarder's port>
```

What it shows: the setup view's and the dashboard's reads (`load.*`, `board.*`); then, as Fire answered them through
the forwarder:

- `conflict` (`409`, exit 47, `OPERATION_IN_PROGRESS`): the knowledge base fetched a second time while the first
  fetch runs (`kb-sync-again`), naming the operation that holds it;
- `not_found` (`404`, exit 44): an engine instance stopped, and its log read, under an id of the right shape that
  this Fire does not have (`stop-unknown`, `logs-unknown`); a key revoked that does not exist (`revoke-unknown`); a
  model unloaded that is not set up (`unload-unknown`, `MODEL_NOT_CONFIGURED`);
- `bad_request` (`400`, exit 43, `BODY_INVALID`): a settings change naming nothing (`settings-empty`) — a body of the
  route's own shape, refused by Fire's rule that a change names at least one setting — with Fire's sentence of what the
  body may hold;
- a route no Fire serves yet: starting a benchmark (`benchmark-start`), refused by the development forwarder itself
  (`METHOD_NOT_ALLOWED`) before Fire sees it.

The page never sends the empty change or the benchmark's start itself; they are recorded so that the page's drawing
of a refusal is tested against Fire's own answers. A body that does not fit its route's schema is not recorded at
all: every recorded body fits (A-F13-31).

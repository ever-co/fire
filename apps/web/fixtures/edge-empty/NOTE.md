# `edge-empty` — a new state root, and every refusal

| | |
|---|---|
| Fire | commit `b9ffa5ff37c9`, version 0.1.0, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | none: nothing had been synced |
| Recorded | 2026-11-16 (00:31 local), on Windows 10, through the development forwarder on port 34741, Fire on port 34731 |

*Recorded again 2026-11-16 (spec F02, D-F02-65) from commit `b9ffa5ff37c9`, so that every member the machine probe gained in M4 (F02 §7 and §8) is in the bodies; the same commands were run against the same release 53. The recording also holds what a server says it serves beside the plan (`services`, `active`, and each run's `bench` and `tuning`), which the page reads where it is served. On the machine it was recorded on the probe could not see who uses the graphics adapter (`processes: null`, with its reason in `unknown[]`), so no program running there is named.*
The state root was created a moment before and nothing else had been done to it.

```text
FIRE_STATE_DIR=apps/web/.state/edge fire state init
FIRE_STATE_DIR=apps/web/.state/edge fire serve --port 34731 --log-requests
FIRE_STATE_DIR=apps/web/.state/edge FIRE_WEB_API_PORT=34731 FIRE_WEB_PORT=34741 pnpm dev
pnpm record --set edge-empty --through 34741 --fire 34731 --what resources,refusals --judged text --intents balanced
```

What it shows:

- `kb.json`, `brain.json`, `catalog.json`, `machine-class.json`, `judged-balanced.json` — `409`, `kb_not_synced`:
  the class and the judged catalogue need a knowledge base too.
- `runs.json` — an empty list.
- `machine.json` — the fast probe of the machine it was recorded on.
- `events.txt` — the first seventeen seconds of the stream: `hello`, then one `: keep-alive` comment.
- **Refused by the development server before the forwarder:** `development-server-foreign-host.txt` — a
  foreign host name, answered by the development server's own host check in its own words. It is text, not a
  document.
- **Refused by the forwarder, nothing sent to Fire:** `forwarder-other-port.json` (a `Host` with the loopback
  address and another port), `forwarder-foreign-origin.json`, `forwarder-cross-site.json`,
  `forwarder-post.json`.
- **Refused by Fire, through the forwarder:** `credential-in-address.json`, `query-not-allowed.json`,
  `unknown-path.json`, `unknown-run.json`, `unknown-run.plan.json`, and three questions put to the judged
  catalogue — `judged-unknown-model.json`, `judged-unknown-intent.json`, `judged-no-intent.json`. On this
  root a model nobody has heard of is still `kb_not_synced`; an intent that is not one, and no intent at all,
  are `400`, `QUERY_INVALID`.
- **Refused by Fire, reached directly and without a token:** `fire-no-token.json` (`401`),
  `fire-foreign-host.json` (`403`), and `fire-page-on-another-port.json` — a request that names the
  development server's own origin in `Origin`, which is what a page on that port would send if it called Fire
  itself. It is `403`, `ORIGIN_NOT_ALLOWED`: the reason the forwarder exists.

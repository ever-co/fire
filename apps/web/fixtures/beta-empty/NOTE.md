# `beta-empty` — a Fire built for the `beta` channel, on a new state root

| | |
|---|---|
| Fire | commit `b9ffa5ff37c9`, version 0.1.0, **channel `beta`** (built with `FIRE_CHANNEL=beta`), debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | none: nothing had been synced, and on this build nothing can be |
| Recorded | 2026-11-16 (00:32 local), on Windows 10, through the development forwarder on port 34741, Fire on port 34731 |

*Recorded again 2026-11-16 (spec F02, D-F02-65) from commit `b9ffa5ff37c9`, so that every member the machine probe gained in M4 (F02 §7 and §8) is in the bodies; the same commands were run against the same release 53. The recording also holds what a server says it serves beside the plan (`services`, `active`, and each run's `bench` and `tuning`), which the page reads where it is served. On the machine it was recorded on the probe could not see who uses the graphics adapter (`processes: null`, with its reason in `unknown[]`), so no program running there is named.*
This build trusted no knowledge-base key: it was made before the keys of `beta` and `stable` were added to
`crates/fire-kb/keys/`. The set is kept as what the server of a build that holds no key for its channel says. A
`beta` build of today holds two, and with nothing synced it says what an `edge` build says (`edge-empty`).

```text
FIRE_CHANNEL=beta cargo build -p fire-cli
FIRE_STATE_DIR=apps/web/.state/beta fire state init
FIRE_STATE_DIR=apps/web/.state/beta fire serve --port 34731 --log-requests
FIRE_STATE_DIR=apps/web/.state/beta FIRE_WEB_API_PORT=34731 FIRE_WEB_PORT=34741 pnpm dev
pnpm record --set beta-empty --through 34741 --judged text --intents balanced
```

What it shows:

- `status.json` — `"channel": "beta"`. Everything else is as on an `edge` build.
- `kb.json`, `brain.json`, `catalog.json`, `machine-class.json`, `judged-balanced.json` — `409`,
  `kb_not_synced`, each with the sentence that says why on this build: it trusts no key for the `beta`
  channel it was built for, so `fire kb sync` cannot fetch a release until one is signed for that channel.
- `runs.json` — an empty list. `events.txt` — `hello`, then one `: keep-alive` comment.

The same binary's commands, on the same state root a moment later, say the same thing — the resource and the
command agree:

```text
$ fire kb status --json          (exit 20)
{"error":{"code":"kb_not_synced","exit_code":20,"message":"no knowledge base has been synced yet, and this build of Fire trusts no key for the `beta` channel it was built for, so `fire kb sync` cannot fetch one until a release is signed for that channel"}}

$ fire kb sync --json --kb-source <scratch>/kb-out          (exit 22)
{"error":{"code":"kb_unavailable","exit_code":22,"message":"this build of Fire trusts no key for the `beta` channel, so no release on it can be verified","reason":"NO_TRUSTED_KEYS"}}
```

The page shows the server's sentence as it is, with the channel the build was made for beside it; it does not
decide from the channel's name what the build can do (spec F13, D-F13-18).

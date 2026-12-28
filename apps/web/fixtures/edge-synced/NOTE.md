# `edge-synced` — the knowledge base synced, no saved profile, no run

| | |
|---|---|
| Fire | commit `b9ffa5ff37c9`, version 0.1.0, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 53, channel `edge`, compiled from `ever-co/fire-kb` at `2c425fe8decb` (`develop`), signed with a throw-away development key and accepted with development trust |
| Recorded | 2026-11-16 (00:31 local), on Windows 10, through the development forwarder on port 34741, Fire on port 34731 |

*Recorded again 2026-11-16 (spec F02, D-F02-65) from commit `b9ffa5ff37c9`, so that every member the machine probe gained in M4 (F02 §7 and §8) is in the bodies; the same commands were run against the same release 53. The recording also holds what a server says it serves beside the plan (`services`, `active`, and each run's `bench` and `tuning`), which the page reads where it is served. On the machine it was recorded on the probe could not see who uses the graphics adapter (`processes: null`, with its reason in `unknown[]`), so no program running there is named.*
The same state root and the same running pair as [`edge-empty`](../edge-empty/NOTE.md), after one command in
another terminal. The server holds no lock and was not restarted.

```text
# in the knowledge-base repository, at 2c425fe8decb:
cargo run --manifest-path tools/Cargo.toml --bin kb -- compile --channel edge --out <scratch>/kb-out
kb sign --manifest <scratch>/kb-out/manifest.json --role dev --key-file <scratch>/kb-key/demo.key
cp <scratch>/kb-key/demo.pub <scratch>/kb-pub/dev-demo.pub

FIRE_STATE_DIR=apps/web/.state/edge fire kb sync --channel edge --kb-source <scratch>/kb-out --kb-keys <scratch>/kb-pub
pnpm record --set edge-synced --through 34741 --judged text --intents balanced
```

What it shows:

- `kb.json`, `brain.json` and `catalog.json` are now documents; `runs.json` is still an empty list.
- `brain.json` — every row carries `minimum_terms` beside its sentence. Two brains carry
  `meets_minimum: true` and two carry no judgement, because their minimum needs a fact the fast probe does not
  read.
- `machine-class.json` — the class, worked out for **a look at the machine made on the spot**
  (`"profile": {"probed": {"depth": "fast"}}`): no profile is saved yet.
- `judged-balanced.json` — **nothing ranks.** `200`, an empty `ranked`, and every candidate kept out; nine of
  them for `BANDWIDTH_UNKNOWN`, because a quick look measures nothing and the speed in main memory rests on a
  measured figure. This is what the page shows before `fire probe --full --save` has been run.

# `edge-planned` — a saved profile, eight runs with their reviews, and the catalogue judged for each intent

| | |
|---|---|
| Fire | commit `b9ffa5ff37c9`, version 0.1.0, channel `edge`, debug build, `x86_64-pc-windows-msvc` |
| Knowledge base | release 53, channel `edge`, compiled from `ever-co/fire-kb` at `2c425fe8decb` (`develop`), development trust |
| Recorded | 2026-11-16 (00:31 local), on Windows 10, through the development forwarder on port 34741, Fire on port 34731 |
| The machine | a four-core desktop processor with no usable graphics processor and 32 GB of main memory; class `cpu.s` |
| Load | **not an idle moment.** The processor was at 100 per cent, from other builds, before and after the profile's measurements. The speeds in this set are about half of what the same machine gave at about half load an hour earlier (0.13 against 0.28 tokens per second for `balanced`). What is chosen for each intent was the same both times |

*Recorded again 2026-11-16 (spec F02, D-F02-65) from commit `b9ffa5ff37c9`, so that every member the machine probe gained in M4 (F02 §7 and §8) is in the bodies; the same commands were run against the same release 53. The recording also holds what a server says it serves beside the plan (`services`, `active`, and each run's `bench` and `tuning`), which the page reads where it is served. On the machine it was recorded on the probe could not see who uses the graphics adapter (`processes: null`, with its reason in `unknown[]`), so no program running there is named.*
The same state root and the same running pair as [`edge-synced`](../edge-synced/NOTE.md), after these commands
in another terminal. Every plan is made **from the saved profile**, so that a run's review and the catalogue
the server judges agree to the last digit: the server judges the saved profile and never measures.

```text
fire probe --full --save                       # the profile, with its measurements
P=apps/web/.state/edge/machine/profile.json
fire plan --intent fastest  --brain none --profile $P     # run-1: planned
fire plan --intent faster   --brain none --profile $P     # run-2: planned
fire plan --intent balanced --brain none --profile $P     # run-3: planned
fire plan --intent smarter  --brain none --profile $P     # run-4: exits 10, plan_incomplete
fire plan --intent smartest --brain none --profile $P     # run-5: planned (see the end of this note)
fire plan --intent balanced --brain none --profile $P --json          # run-6: the same request as run-3
fire plan --intent balanced --brain none --profile $P --model model.gemma-4-12b      # run-7: a pick
fire plan --intent balanced --brain none --profile $P --model model.gemma-4-26b-a4b # run-8: a pick that is refused, exits 11
pnpm record --set edge-planned --through 34741 --fire 34731 --what resources,refusals --judged text
```

What it shows:

- `run-N.review.json` — the stored review of each run, as `fire plan --json` printed it.
  - `run-1`, `run-2`, `run-3` — `planned`: the smallest model for `fastest`, the next for `faster`, the one of
    nine billion parameters at four bits for `balanced`. Each choice carries its memory plan, a speed at the
    `prior` level resting on a `proposal` with no measured row behind it and no range, its notes, the other
    candidates in rank order and the candidates kept out with their reasons. One download, which is large
    enough to ask for consent; no step; the notes `no_recipe_for_engine` and `time_not_estimated`.
  - `run-4`, `run-5` — `plan_incomplete`: nothing meets the intent. `undecided` holds the counts per reason
    and the nearest intent that ranks something, `balanced`; `explanation` says it in a sentence.
  - `run-7` — a pick that fits: `chosen_by` is `user`. `run-8` — a pick that does not: `refused_pick`, and the
    plan as it was.
- `run-N.json`, `run-N.plan.json`, `run-N.journal.json` — each run's record, its plan in outline and the newest
  lines of its journal. The plans' totals still hold `minutes: [0, 0]` where the review's note says the time
  was not estimated.
- `judged-<intent>.json` — the catalogue judged for this machine for the text slot, once per intent. Three rank
  something; `smarter` and `smartest` are `200` with an empty `ranked`. `judged-one-model.json` is the same
  question for one model.
- `machine-class.json` — the class, worked out for **the saved profile**. It carries the path of that profile,
  which is why the state root of these recordings is a folder of the source tree and not one under a person's
  profile directory.
- `brain.json` — with `minimum_terms`.
- The refusals of [`edge-empty`](../edge-empty/NOTE.md) again, and on this synced root
  `judged-unknown-model.json` is `404`, `MODEL_NOT_IN_CATALOG`.

*Since the first recording:* `run-5` (`smartest`) is `planned` where it was `plan_incomplete`: the Fire of
`b9ffa5ff37c9` ranks release 53 — which carries no quality score for any model — with the smallest model first
for that intent. `run-4` (`smarter`) is still `plan_incomplete`, and so is the judged catalogue for `smarter`.
The class gained the tag `metered`, which this machine's connection now is. `services.json` lists no instance,
`active.json` is `404` (nothing is set up), each `run-N.bench.json` holds no benchmark and each
`run-N.tuning.json` is `404`.

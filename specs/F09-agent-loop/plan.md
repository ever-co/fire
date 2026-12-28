# F09 — plan

How [spec.md](spec.md) is built. Two crates: `fire-agent`, the machine, and `fire-eval`, the harness that runs
it. Both `#![forbid(unsafe_code)]`, both free of any network dependency, both synchronous: a brain's future is
driven with F07's `block_on`, so neither links a runtime.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-agent` | `fire-types`, `fire-state`, `fire-brain`, `fire-kb` (no default features), `fire-store`, `fire-estimate` | `serde`, `serde_json`, `thiserror`; `tempfile` in tests only |
| `fire-eval` | `fire-agent` and everything it depends on | `serde`, `serde_json`, `thiserror`; `tempfile` in tests only |
| `fire-cli` | gains `fire-agent` | — |

`fire-agent` does not depend on `fire-probe`, `fire-net`, `fire-auth` or `fire-cli` (D-F09-4), and
`tests/discipline.rs` reads the manifest to keep it so. `fire-eval` does not depend on `fire-probe` either: it
reads F02's recorded profiles as files.

## Modules of `fire-agent`

| Module | Contents |
|---|---|
| `lib.rs` | the crate's rules and the re-exports |
| `stage` | `Stage`, the closed table `may_move_to`, the conversion to and from `RunState` |
| `error` | `AgentError`, with `code()` |
| `limits` | `Limits` |
| `event` | `Event`: every thing the machine writes into a journal, each with its code and its sentence; `CallRecord` for a brain call; `Rung` |
| `files` | `RunFiles`: the only module that writes, over F01's `RunHandle` and a held `StateLock`; the `Log` trait and `MemoryLog` |
| `progress` | `Progress`: where a run stands, as a fold over its journal; the one function that applies an event |
| `ports` | `Knowledge`, `Planner`, `User`; `Attendance`; what a recipe and a pin say (`EngineSteps`, `PinFacts`) |
| `offer` | what one call offers for one slot: identifiers and their lines |
| `context` | the blocks of one call, the budget, the order of cutting, the placeholders (D-F09-9) |
| `question` | `Card`, `Reply`, and what an answer becomes in the next call |
| `ladder` | the fallback ladder for one slot (D-F09-10 … D-F09-15), and `ask`, which makes and records one call |
| `violation` | `Violation` and its codes |
| `board` | the rankings of a run, and the identifier of a candidate |
| `validate` | `Constraints`, and `Checker`: the hard constraints over a set of choices |
| `plan` | F01's `Plan` from the choices, and `Review` |
| `agent` | `Run`: `begin`, `reopen`, `advance`, `pick` — the stages in order |
| `real` | `Site`: the ports over a verified release and a profile, the one wiring the command and the harness share |

## Modules of `fire-eval`

| Module | Contents |
|---|---|
| `fixtures` | the release fixture and its sync through the trust boundary; the `eval/` folder: machines, the gate, the injections; a missing file is a failure with its path |
| `derive` | a derived profile: a base, the facts changed, the reason; applying it; its note |
| `standin` | the scripted brains: the stand-in, and the ones that answer nonsense, obey excerpts, or cannot be reached |
| `user` | the scripted user |
| `executor` | the simulated executor |
| `injection` | an injection fixture, the poisoned release, and the watcher that says whether the text reached a call |
| `harness` | `Bench::run`: one real run and everything measured about it; the scores; `run_gate` and its report |
| `examples/fixtures` | the fixture author's tool: writes a derived profile and its note from its derivation |

## The types

`?` marks an optional field.

- **`Stage`**: `Welcome | KbSync | BrainSelect | BrainCheck | Probe | Filter | Intent | Plan | Validate | Review
  | PausedBrain | Failed | Cancelled`.
- **`Limits`**: `brain_calls: 60`, `candidates_offered: 6`, `questions_per_slot: 2`, `searches_per_slot: 2`,
  `notes_per_slot: 2`, `samples: 2`. The ten notes a run keeps are F07's own cap.
- **`Attendance`**: `Attended | Unattended`.
- **`Card`**: `Prepared { id, text, options[] { id, label } }`, `Free { text, options[] }`,
  `Pick { slot, candidates[] { id, refused? } }`. **`Reply`**: `Option(id)` or `NoOne`.
- **`Rung`**: `Ask | AskAgain | Default | User`; **`SlotOutcome`**: `Chosen { candidate, by, rung, why }` or
  `Undecided { cause, reason? }`.
- **`Violation`**: `code`, `slot`, `candidate`, `detail`.
- **`Review`**: `run_id`, `stage`, `intent`, `kb_release`, `profile_hash`, `hardware_class?`, `brain`,
  `slots[]` (each with `chosen?`, `chosen_by?`, `rung?`, `why?`, `undecided?`, `others[]`, `kept_out[]`,
  `problems[]`, `abstained?`, `tied?`, `unanswered[]`, `refused[]`), `downloads[]`, `steps[]`, `totals`,
  `notes[]`, `refused_pick?`, `plan`.
- **`Progress`** (never written; folded from the journal): `stage`, `paused_from?`, `profile_hash?`,
  `kb_release?`, `intent?`, `slot_order`, `slots { slot → SlotProgress }`, `notes`, `calls`, `pending?`,
  `brain_replaced?`, `brain_checked`, `plan_written`, `refused_pick?`.

The candidate, the memory plan, the speed estimate and the ranked list are `fire-types`' and are not repeated
here.

## Phases

1. **The spec, the crate, the stages and the files.** `stage`, `code`, `error`, `limits`, `files`, `journal`.
   Nothing here needs a candidate: it is the machine's skeleton and its memory.
2. **The ladder.** `offer`, `context`, `question`, `ladder`, over identifiers alone, with scripted brains.
3. **The harness's skeleton.** `standin`, `user`, `score`, `gate`, `derive`, over the ladder.
4. **Planning, on the shared types.** `ports::Ranker`, `validate`, `plan`, `agent`, `real`, once `fire-types`
   carries the catalog entry, the candidate, the memory plan, the estimate and the ranked list.
5. **The command.** `fire plan`, its text and its JSON, the docs.
6. **The gate, on a real release.** The compiled release as a fixture, the derived profiles, the injection set,
   the gate's numbers, and the real binary against a real synced release.

## M4 — the backend of the selected variant (spec §11)

1. `Site::backend` selects the engine's `install` recipe over the machine's facts with `fire_recipe::select` and
   the plan's build, and takes the selected variant's `backend`; the article's list otherwise. The
   test ranks every release fixture over every recorded and written profile with both readings and compares the
   bytes.
2. The release fixture compiled from the knowledge base, and `fire plan` on the four families' profiles, through
   the built binary.

## M4 — a run that needs an administrator or a restart (spec §12)

`real.rs` plans with `Capabilities::m4` for the profile's system and the grant; `execute::grants` takes the
grant; `execute::bindings` hands the executor each recipe's values; `Approval` keeps `max_class` and `consent`;
`PlanStep` gains `elevated_because` and `with_grant`; `PlanTotals.reboots` is counted. The command (F15) puts
them together with the executor, the helper's launcher and the hooks — or the development stand-in — and the
path test carries a package and a restart through the built binary.

## M4 — the workload the person names (spec §13)

`validate::Constraints` gains `workload`; `ranking::rank_request` copies it into the request. The evaluation
fixtures' README is copied again from the knowledge base. It goes together with F06 §13.

## M6 — a plan of several slots (spec §16)

| Where | What |
|---|---|
| `fire_types::kb::policy` | `ResidencyPolicy` following `policy-residency.schema.json` (the schema exists; the file is `R-F-M6-18`); a workload's `slot` (`R-F-M6-20`) |
| `fire_types::plan` | `Residency.rule?` (the rule's id, D-F09-95); `PlanStep` gains `shared_by` (the slots an action serves) |
| `fire-cli` (F15) | `--slots` on `fire plan` and `fire setup` (`AR-F15-M6-3`), in place of the fixed `[text]` |
| `fire_agent::residency` | the rule that holds, restricted to the plan's slots; the fallback of D-F09-95 |
| `fire_agent::ranking` | the three groups and `reserved` per slot (D-F09-96); a ranking asked again after each decision |
| `fire_agent::validate` | `residency` per device, the headroom once (D-F09-97) |
| `fire_agent::steps` | actions shared by digest, one `register` per slot, downloads once per artifact, the profile's pinned inputs as downloads (D-F09-98) |
| `fire_agent::execute` | `BENCH`, `TUNE`, `VERIFY` over several slots (D-F09-99); `active.json`'s `residency` and `devices` (D-F09-100) |
| `fire_agent::review` | the slots together, per device (D-F09-101) |
| `fire_eval` | the cases of several slots and the gate's two checks (D-F09-102) |

1. **Types** with the rest of M6's, under F01.
2. **Planning**: residency, the groups, validation, the actions — over the simulated
   executor and release fixtures with the keys added in memory. Needs F06's `reserved`.
3. **The run**: measuring several slots and publishing them. Needs F11's residency
   manager on the run's own listener and F06's benchmark per kind.
4. **The evaluation and the path**: the fixtures, the gate, and, with F11, the M6 path test on a real
   machine.

| Risk | What is done about it |
|---|---|
| Ranking `text` last changes what a one-slot plan chooses | with one slot nothing is reserved, and A-F09-54 holds every one-slot plan byte for byte |
| Keeping the largest on-demand claim free beside a resident `text` leaves a small machine's text model smaller | it is the price of serving the on-demand slot at all; the review shows the figure, and the knowledge base's residency rule for a small class can make `text` on demand instead |
| A run measuring five slots takes long | one load at a time, and each slot's tuning inside its own article's box; the review states the run's expected minutes with every slot counted (`PlanTotals.minutes`) |

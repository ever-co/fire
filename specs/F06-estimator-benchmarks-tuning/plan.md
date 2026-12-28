# F06 — plan

How [spec.md](spec.md) is built. One new crate in M2, `#![forbid(unsafe_code)]`, pure, plus new modules in
`fire-types`. `crates/fire-bench` is M3.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (additions) | — | the ones it already has |
| `fire-estimate` | `fire-types`, `fire-store`, `fire-kb` with `default-features = false` | `serde_json` (candidate facts are a JSON document, as every fact source is) |

`fire-kb` is used for exactly four things, all of them the way a machine reaches a rule: the `Facts` trait,
`profile_facts`, the predicate evaluator and `summarise`. Its network feature is off, so `fire-estimate` does not
link the TLS stack and is checked for every target on any machine.

## `fire-types` additions

| Module | Contents |
|---|---|
| `kb/policy` | `IntentsPolicy`, `IntentPolicy`, `IntentWeights`; `ThresholdsPolicy`, `Headroom`, `TuningThresholds`; `LicencesPolicy`, `LicenceClassPolicy`, `LicenceUi`, `RestrictedSpdx` — each with `from_open` over the open block `PolicyIndex` carries |
| `kb/engine` | `EngineEntry` (the part of an engine article the planner reads: `id` and `buffers`), `BufferTerm`, `BufferBasis`; `EngineEntry::from_meta` over the open article |
| `kb/priors` | `SpeedPrior` (typed to `result-priors.schema.json#/$defs/prior`), `PriorCoefficient`, `MemoryPool`, `PriorBasis`, `SpreadKind`, `Backend`, `Spread`; `ResultsIndex::priors` is a list of `SpeedPrior` in the file's order |
| `estimate` | `RankRequest` (with the backend per engine), `LicenceConstraints`; `Candidate`; `MemoryPlan`, `PlacementKind`, `DeviceMemory`; `SpeedEstimate`, `SpeedRange`, `SpeedBasis` (the prior's id, rows, basis and spread); `Ranking`, `RankedCandidate`, `FilteredCandidate`, `Utility`, `UtilityTerm`; `Reason`, `ReasonCode`; `RAM_DEVICE` |
| `kb/schema` | the generated schemas `kb-policy-intents`, `kb-policy-thresholds`, `kb-policy-licences`, `kb-speed-prior`; the contract points for the policy shapes and for the prior row (its required set, and the members of `coefficient`, `pool`, `basis`, `spread` and `backend`); the three keys of `headroom` as a property set, the kind of point for optional properties read by name |
| `schema` | the generated schemas `rank-request` and `ranking` |

`PolicyIndex` keeps its open blocks, and the typed policies are read out of them. `ResultsIndex::priors` is typed
in the index itself, because the order of its rows is the rule and a row that does not read is a broken release. `MemoryPlan::placement_map` and `SpeedEstimate::to_estimate` give the shapes `plan.json`
already has (`PlanSlot::placement`, `PlanSlot::estimate`).

## `fire-estimate` — modules in M2

| Module | Public surface |
|---|---|
| `inputs` | `Inputs<'a>`: the catalog, the class rules, the three policies, the prior table in its own order, the articles, the profile's facts; `Inputs::from_release(release, catalog, facts)` and `Inputs::from_parts(...)` read the typed doors and collect what is missing or unreadable as ranking problems |
| `budget` | `budgets(rules, facts, thresholds) -> Budgets`: the summary, the best device with its pool (`ram`, `vram`, `unified`), budget and headroom; main memory beside a card. The headroom is read per place a model can sit, not per pool: the processor's path has a key of its own, and falls back to system memory's when a release does not state it (D-F06-7) |
| `buffers` | `Engines::of(articles)`, `Engines::buffers(engine) -> EngineBuffers` (not stated, stated, or unreadable) and `size(engine, model, vocab) -> Result<Vec<BufferEvidence>, Reason>`: an engine article's terms in bytes for one model |
| `memory` | `kv_bytes(architecture, context)`, `state_bytes(architecture)`, `plan_memory(model, weights_bytes, buffers, budgets, min_context) -> Result<MemoryPlan, Vec<Reason>>` |
| `speed` | `estimate_speed(params, backend, devices, facts, priors) -> Result<(SpeedEstimate, notes), Vec<Reason>>`: the first row that applies per device, in the table's order |
| `ladder` | `quant_ladder(intents) -> Option<&[String]>` and `judge_floor(ladder, label, floor)`: the one place that knows where the order of quantisation labels is kept |
| `rank` | `rank(inputs, request) -> Ranking` |
| `facts` | `candidate_facts(view) -> JsonFacts`: the `plan.*` facts of spec §5 |
| `text` (private) | byte counts as gibibytes and devices by name, for the sentences a user reads |

Every function is deterministic: maps are ordered, sorting has a final tie-break on ids, and floating-point
comparisons use a total order.

## Phases

1. **Types first** (shared with F05): the `fire-types` additions, their schemas, the contract points, the
   compiled-release test, and this spec. The agent (F09) consumes them.
2. **The memory planner**: `budget` and `memory`, against the recorded profiles and a compiled release.
3. **The speed prior**: `speed`.
4. **The ranking**: `inputs`, `facts`, `ladder`, `rank`; the discipline test; the docs page; the run against a
   real synced release and a real machine's profile.

Phases 2 to 4 are built together, against the release that carries the prior table and the ladder they read.

5. **One margin, kept once** (with a change to the knowledge base): the processor's margin must not be kept
   twice. The knowledge base states `headroom.processor_gib`; here, `Headroom` has the field, `budget` reads a
   margin per place, and the release that states the key is a second fixture beside the one that does not, so
   both meanings stay under test.

## Tests

- Unit tests beside the code, each over data built through the typed shapes.
- The recorded profiles of `crates/fire-probe/tests/profiles/` are the machines: they carry what a platform does
  **not** answer as well as what it does.
- Knowledge-base inputs are the indices of a compiled release, copied into
  `crates/fire-types/tests/kb/<channel>-<release>/` with the commit they were compiled from. The speed tests run
  the published prior table over the recorded machines and compute what they expect from the row's own numbers;
  a test that needs a second row or a broken one changes a published row in memory and says so.
- `tests/discipline.rs`: the sources hold no decision-shaped constant and no engine or model-family name.
- `tests/ranking.rs`: A-F06-9 … A-F06-13 over the whole pipeline, with nothing in it naming a model, an engine
  or a quantisation: a test that needs "a model that fits" finds it in the data.
- `examples/rank.rs`: the pipeline over a synced release and a probe's document, printed. A-F06-16 can be run
  with it as well as with `fire plan`.

## M4 — the placement as a recipe fact (spec §12)

`fire_types::estimate::ServeFacts` gains `layers_on_device` and `split`; `MemoryPlan::serve_facts` fills them;
`facts()` returns each stated fact with its JSON value, `applied()` the names a `serve` must consume. The run's
fact document (`fire-agent`, `plan_facts`) is built from `facts()`; F04's `plan_facts_applied` reads
`applied()`. Built together with F04's check that consumes them (A-F04-44).

## M4 — quality for the task, the workload's floor, the offload margin (spec §13)

1. **Types** (`fire-types`): `kb::policy` gains `WorkloadPolicy`, `QualityPolicy`, and on `IntentPolicy`
   `quality_by_task`, `offload_margin`, `offload_never_first`; `kb::model` gains `QualityBasis` and
   `QualityEntry.basis`; `estimate` gains `RankRequest.workload`, `Ranking.workload`/`task`,
   `RankedCandidate.quality` (`QualityReading`); `ReasonCode` its five members. Every new field is optional and
   skipped when empty, so an older document serialises as it did. Contract points for `QualityBasis` and the
   policy's new enumerations; `schemas/` regenerated (never hand-merged).
2. **Estimator** (`fire-estimate`): `rank.rs` resolves the workload and the effective task once per ranking
   (`Scene`); the workload's floors join the hard filters; `memory.rs` takes the number of sequences; `order`
   takes the two groups of D-F06-46 and then the margin of D-F06-48 as a pass over the ordered list.
3. **Agent and surfaces**: `Constraints.workload` (F09), `--workload` (F15), the judged catalog's `workload`
   (F12), the OpenAPI document regenerated.
4. **Proof**: the golden test unchanged; `tests/ranking.rs` gains A-F06-26 … A-F06-32; a release fixture from the
   knowledge base's first release with the keys, and `fire plan --intent smartest` with and without the keys on
   every recorded and written profile.

## M4 — every output row, and a sliding cache's batch (spec §15)

Together with F04 §16, F09 §15 and F10 §10.4 (the knowledge base's four K06 requests):

1. **Types** (`fire-types`): `BufferTerm.tokens_per_sliding_cache` and `sliding_cache_multiple`, optional and
   skipped when absent; the `BufferTerm` contract point; `schemas/kb` regenerated; the copy of the signed schema
   taken whole from the knowledge base's commit that adds the shape (nothing else in it moves).
2. **Estimator** (`fire-estimate`): `buffers::size` takes what one model brings (`Sizing`: its vocabulary, one
   sequence's snapshot, its sliding caches) and the plan's sequences, and multiplies the per-sequence terms
   itself; `memory::sliding_caches` gives each sliding group's window and cost a token, and `snapshot_bytes` is
   written over it.
3. **Proof**: unit tests beside the code (A-F06-37, A-F06-38); `fire-agent`'s `quality_for_the_task.rs` for the
   two sequences and the sliding term given in memory (A-F06-39); the golden rankings and digests unchanged.
   Then the knowledge base states the term and checks `fire plan` on its release (no `BUFFERS_UNKNOWN`, the
   Gemma 4 plans 160 MiB larger).

## M6 — every model type (spec §16)

| Where | What |
|---|---|
| `fire_types::kb::model` | `Serving`, `WorkingSetTerm` (following `R-F-M6-11`); a buffer term's `slots` (`R-F-M6-12`) |
| `fire_types::kb::priors` | the five coefficients and their reference fields (`R-F-M6-13`) |
| `fire_types::kb::policy` | `IntentPolicy.slots` (`R-F-M6-14`) |
| `fire_types::kb::bench` | a profile's `request` block (`R-F-M6-16`); `TestKind::higher_is_better` |
| `fire_types::estimate` | `SlotEstimate`, `MemoryPlan.working_set`, `RankRequest.reserved`, the five reason codes |
| `fire_types::calibration` | a speed entry's `metric`, absent read as `tg` |
| `fire_estimate::slot` | the table of D-F06-64: one function from a slot to its cost model |
| `fire_estimate::memory` | a fixed context for `embeddings` and `rerank`; weights, buffers and working set for the others; `reserved` taken off each device |
| `fire_estimate::speed` | `pp_tps` (D-F06-66); the five coefficients' arithmetic (D-F06-68) |
| `fire_estimate::rank` | per-slot floors, caps and tasks; the turned speed term (D-F06-70) |
| `fire_bench` | one test per kind of D-F06-71 through the endpoint; `total_job`; the WAV header's length; calibration and the working set per metric (D-F06-72); the tuning's direction (D-F06-73) |

1. **Types** with the rest of M6's, under F01; every new member optional, every older document serialised as
   before.
2. **The estimator**: pure, over release fixtures with the keys added in memory until a release carries them,
   as §13 does with K05's. Needs nothing but phase 1.
3. **The benchmark**: needs F11's routes and the stand-in engine's modes, and the job store for `vid_s`.
4. **Calibration and tuning**.
5. **Proof**: `rankings_unchanged` green and untouched; `fire plan --slots text,embeddings,stt,tts,image`
   on every recorded profile, before and after the knowledge base's M6 release.

| Risk | What is done about it |
|---|---|
| The proposals for working sets and the five coefficients are far off | every plan resting on one says so (`WORKING_SET_IS_A_PROPOSAL`, `PRIOR_IS_A_PROPOSAL`), and the first benchmark on the machine calibrates it |
| A slot whose entries have no `architecture` (an embedding model of another kind) | `CONTEXT_CACHE_UNKNOWN`, as for text; the knowledge base is told which entries |
| Lower-is-better figures turned the wrong way somewhere | `TestKind::higher_is_better` is the only place the direction is known; A-F06-44, A-F06-46 and A-F06-47 each test one use of it |

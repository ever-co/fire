# F06 — Estimator, benchmarks and tuning

**Status:** written for M2. Built in M2: the memory planner, the speed estimator at the `prior` evidence level,
and the ranking for the five intents. Benchmarks, calibration, tuning and the other model types are named here
and are **not** part of M2. Built in later milestones: the benchmark, its record, the calibration and the tuning
loop (M3, §11); the M4 additions of §12 to §15 and §21; every model type (M6, §16); a row's coefficients (M7,
§17); the knowledge base's requests of §18.1, §18.3, §19 and §20. Not built: a quantised context cache, expert
offload, several cards and overflow to disk (§2); the outlines of §18.2; the filter of D-F06-99.

**Owns:** `crates/fire-estimate` (and `crates/fire-bench` from M3), and in `crates/fire-types`: `estimate`,
`kb::policy` and `kb::priors`.
**Depends on:** F02 (the machine profile), F03 (the release, the predicate evaluator, the class rules), F05 (the
catalog).

## 1. Why

`fire plan` must say which model this machine should run, at what context and how fast, before a single byte is
downloaded — and it must be right often enough to be worth reading. Three questions are behind that answer:
does it fit, how fast will it be, and which of the ones that fit is best for what the user asked for.

Fire's code may answer none of them from its own knowledge. A margin, a floor, a weight, a coefficient, an
engine's name, a model's name: every one is the knowledge base's, signed and versioned, so that it can be
corrected without shipping a new Fire (AGENTS.md rule 2). This crate is the mechanism — the arithmetic and the
order of the questions — and nothing else. `tests/discipline.rs` reads the crate's own sources to keep it so.

Four rules, which nothing in this crate may weaken:

1. **The compiled bundle is the contract.** Where a type and what the knowledge base's compiler writes disagree,
   the bundle is right and the type changes.
2. **A number the knowledge base does not state is absent.** It is never replaced by one of Fire's.
3. **Fail closed, and say why.** A candidate that cannot be planned or estimated because something is missing is
   kept out with a code and a sentence. It is never guessed at and never dropped in silence; a rule that reads a
   fact the machine did not answer is unknown, not true (F03, D-F03-26).
4. **A speed is a range with its evidence level and with what it rests on.** In M2 the level is always `prior`:
   nothing has been measured on this machine yet, and the answer says so — down to the prior's id, how many
   measured rows stand behind it, and whether it is a proposal with none.

## 2. Scope

**In (M2).** `fire-estimate`: the memory planner for text models (weights, per-layer context cache, state,
buffers, margins; full placement and partial offload), the speed estimator at the `prior` level, and the ranking
(hard filters, then the utility) for the five intents.

**Named, not in M2.**

| What | Milestone | Where |
|---|---|---|
| The benchmark client, the result-row writer | M3 | `crates/fire-bench` |
| The calibration run and the coefficient solver (`calibrated`), exact hits from `index/results.json` (`measured`) | M3 | `fire_estimate::speed`, `fire-bench` |
| The tuning loop with its time box and cache key | M3 | `fire-bench` |
| A quantised context cache, expert offload, several graphics cards, overflow to disk, several sequences | M3–M4 | `fire_estimate::memory` |
| Prompt-processing speed and time to first token (the table already carries `pp_reference_tps`, `pp_depth_slope` and `moe_pp_factor`), and generation at depth | M3 | `fire_estimate::speed` |
| The other model types | M6 | each with its own cost model |

**Out.** Policy values, priors and benchmark inputs (the knowledge base). Deciding among ranked candidates and
asking the user (F09). Whether an engine can be installed on this machine, and which backend it would run on
(F09's choice of recipe variant; this spec takes both as inputs). Uploading rows (F18).

## 3. What it reads

Every number the planner, the estimator and the ranking use, by index and field. There is no other source.

| Used for | Index | Field |
|---|---|---|
| Memory budget of the best device | `index/classes.json` | `rules`, evaluated by `fire_kb::summarise` → `usable_model_memory_bytes`, `best_device_id`, `usable_model_memory_rule` |
| Which pool that budget is in | `index/classes.json` | `rules.usable_model_memory[].value.from` of the rule that won |
| Margin kept free per device | `index/policy.json` | `thresholds.headroom.vram_gib`, `thresholds.headroom.ram_gib` |
| Weights | `index/artifacts.json` | `items[].pin.bytes` (through the catalog, F05), joined on the artifact id |
| Context cache | `index/models.json` | `models[].architecture.attention[]` (`type`, `layers`, `kv_heads`, `head_dim`, `window`), `models[].architecture.kv_bytes_per_token_f16` |
| Per-sequence state | `index/models.json` | `models[].architecture.attention[].state_bytes_per_seq` |
| Layer count, native context | `index/models.json` | `models[].architecture.layers`, `models[].context.native` |
| Working context to reserve | `index/policy.json` | `intents.intents[].min_context` |
| Bytes read per token | `index/models.json` | `models[].params.active_b`, `.total_b`, `.moe` |
| Achieved bandwidth | `index/results.json` | `priors[]` with `coefficient` `achieved_gbps` or `bandwidth_fraction`: `backends`, `pool`, `when`, `of`, `value`, `low`, `high` |
| Mixture-of-experts factor | `index/results.json` | `priors[]` with `coefficient` `moe_factor` |
| What an estimate rests on | `index/results.json` | `priors[].id`, `.rows`, `.basis`, `.spread`, `.note` |
| Offered at all | `index/models.json` | `models[].status`, `models[].applies_to` |
| Licence | `index/models.json`, `index/policy.json` | `models[].licence.restricted`; `licences.classes[].ui` |
| Known issues | `index/models.json`, `index/articles.json` | `models[].known_issues`; the fix article's `applies_to` |
| Quantisation floor | `index/policy.json`, `index/models.json` | `intents.intents[].quant_floors`, **`intents.quant_ladder`**; `models[].size_class`, `models[].artifacts[].quant` |
| Speed floor | `index/policy.json` | `intents.intents[].speed_floor_tps` |
| Utility weights | `index/policy.json` | `intents.intents[].weights` (`quality`, `speed`, `fidelity`), else `intents.intents[].preference` |
| Quality | `index/models.json` | `models[].quality[]` (`task`, `score`, `metric`) |
| Order among the candidates that passed | `index/models.json`, `index/policy.json` | `models[].intents_hint` against `intents.intents[].preference`; `models[].artifacts[].trust` |

From the machine profile (F02), through `fire_kb::profile_facts`: everything the class rules and the predicates
read, `memory.available_bytes` for the part of a split placement in main memory, and whichever fact a prior names
in `of` (in the published table, `memory.measured_bandwidth_gbps` and `memory.theoretical_bandwidth_gbps`).

From the caller (F09): the engines usable on this machine and the backend each would run on.

## 4. Decisions

### The crate

**D-F06-1 — `fire-estimate` is pure.** Its functions take the release's indices, a profile's facts and a request,
and return data. No file, no socket, no clock, no environment variable, no global. An estimator that needs no
I/O is one a planning harness can run ten thousand times and get the same answer. It depends on `fire-types`,
`fire-store` and `fire-kb` without its network feature, so it does not link the TLS stack.

**D-F06-2 — No number, and no name, lives in the code.** The crate's only numeric literals are nought, one and
two for counting, and two unit conversions: the bytes in a gibibyte and in a gigabyte. Its only constants are
those units, two facts of arithmetic (a cached head keeps a key and a value; a 16-bit value is two bytes) and the
names of three facts the probe reports. `tests/discipline.rs` holds both lists and fails on anything outside
them; it also reads the names a real release gives its engines, families, models and quantisations out of the
compiled index and fails if any appears in the sources.

**D-F06-3 — Policy is read through typed doors, and stays optional where the schema says so.**
`IntentsPolicy`, `ThresholdsPolicy` and `LicencesPolicy` (`fire_types::kb::policy`) follow
`policy-intents.schema.json`, `policy-thresholds.schema.json` and `policy-licences.schema.json`. Nearly every
field in them is optional, and it stays optional here: an absent margin is not zero, an absent floor is not "no
model passes". Each absence has its own code (§6).

**D-F06-4 — One entry point, and every candidate has a verdict.** `rank(inputs, request) -> Ranking` builds the
candidates for the slot and puts each one either in `ranked` or in `filtered`. A filtered candidate lists **every**
reason that applied, not only the first, and carries its memory plan and its speed estimate when the planner and
the estimator got that far — which is what makes "pick another model" show its fit and its estimate even when the
answer is no.

### The memory planner

For a text model on one placement, per device: `planned = weights + cache(context) + state + buffers`, and the
placement fits when `planned + headroom ≤ budget` on every device it uses.

**D-F06-5 — The budget is the class rules' answer, and nothing is re-derived.** The best device and the memory a
model may use on it are `summary.best_device_id` and `summary.usable_model_memory_bytes`, as
`fire_kb::summarise` derives them from `classes/rules.yaml`. With no class rules in the release, or no rule that
applies to this machine, there is no budget: `CLASS_RULES_MISSING` for the ranking, `MEMORY_BUDGET_UNKNOWN` for
every candidate, with the class rules' own warning as the sentence.

**D-F06-6 — Three pools, told apart by facts and by the rule that produced the budget.** A device's memory is
one of the three pools the prior table names:

| Pool | When |
|---|---|
| `ram` | the best device is not one of the machine's cards: system memory read by the processor |
| `vram` | the best device is a card, and the usable-memory rule that won read the card's own memory (`vram_total_bytes`, `vram_free_bytes`) |
| `unified` | the best device is a card, and the rule read anything else: memory the card shares with the processor |

Nothing in the code asks what kind of card it is: the class rules already decided that, and this reads their
answer. A card is named in a plan by its stable id; main memory is named `ram`.

**D-F06-7 — The headroom is the thresholds policy's: one margin for each place a model can sit.** The policy
file defines it as "memory left unused on a device after the planner has placed weights, KV cache and buffers",
so it is subtracted from the budget of every device the placement uses. Which key belongs to which place is
structure, and it is in the code and in the knowledge base's schema; how much each keeps is a number, and it is
in the release:

| Where the model, or a part of it, sits | The key of `thresholds.headroom` |
|---|---|
| on a card with memory of its own (`vram`) | `vram_gib` |
| in system memory, when the processor is the device the model runs on (`ram`, the best device) | `processor_gib`; when the release does not state it, `ram_gib` |
| in system memory beside a card, for the part of a model kept off it (`ram`, partial offload) | `ram_gib` |
| in memory a card shares with the system (`unified`) | `unified_gib`; when the release does not state it, `ram_gib` |

A pool is not enough to tell the second row from the third. Both are system memory, and they are budgeted in two
ways that are not alike: on the processor's path the budget is `usable_model_memory`, out of which the class rule
has already kept the desktop's share before the tier was read; beside a card the budget is what the probe
reports as available, out of which nothing has been kept.

**Where a class rule has already kept the margin, that is the margin.** A policy that states the desktop's share on
the processor's path twice — in the class rule, and again as `ram_gib` — makes the planner keep both, and the class
and the plan then describe two different machines; the same holds for memory a card shares with the system. So the
knowledge base states a key for each of the two places and sets both to nought (its decisions K-11 and K-12), and
in both what the planner plans with **is** `usable_model_memory`. The policy has one key per place, named for the
place; a pool would not do, because system memory is one pool and two places.

**Absent is not nought.** A release that does not state a place's own key states that place's margin as
`ram_gib`, and that is what is kept: every release up to 43 for the processor, every release up to 45 for
shared memory. Such a release means exactly what it meant. A key that is stated is never passed over for the
other, whatever it says.

A release that states no margin for the place involved gives `HEADROOM_NOT_STATED` and the candidate is kept
out: a plan without the margin is a load that fails. Where either of two keys would have done, the sentence
names both. The names of the four keys are a contract point (`Headroom`, D-F03-24): a key renamed on either
side would otherwise be read as absent, in silence.

**D-F06-8 — Weights are the file's size.** `weights` is the pin's `bytes`, through the catalog. A file with no
pin has no size: `SIZE_UNKNOWN`, kept out. Parameters and bits per weight are never multiplied into a size.

**D-F06-9 — The context cache is summed per layer group, never over "every layer".** Per token, at 16-bit
precision:

- a `full` group costs `layers × 2 × kv_heads × head_dim × 2` bytes — a key and a value per head, two bytes each;
- a `sliding` group costs the same per token, for at most `window` tokens: its cost is capped by its window, not
  by the context;
- a `linear` group costs nothing per token (its state is D-F06-10).

`kv_heads`, `head_dim` and `window` are **per layer**; `layers` and `state_bytes_per_seq` are **per group**. When
the entry has no `sliding` group and states `kv_bytes_per_token_f16`, that figure is used: it is the one an
engine's log confirmed. When a `sliding` group is present the groups are summed, because a single per-token
figure cannot express a window; if a group then lacks its head count or width, the stated figure is used for the
whole context, which over-counts and never under-counts. An entry that gives neither is `CONTEXT_CACHE_UNKNOWN`,
kept out. A family that stores keys and values as one tensor is counted twice by this rule, because the schema
cannot say so; that errs on the safe side and is not corrected in code.

**D-F06-10 — State is the fixed part.** `state` is the sum of `state_bytes_per_seq` over the `linear` groups, for
one sequence. Serving several sequences at once is a tuning decision (M3).

**D-F06-11 — The engine's buffers are the engine article's, term by term, and none is invented.** What an
engine holds beyond a model's weights, cache and state is its own cost at the build its article pins, so the
knowledge base states it there: `buffers`, a list of terms (its decision K-13). The planner finds the article
of the candidate's engine and adds every term to the plan, on the best device:

| A term's shape | Its bytes |
|---|---|
| `gib` | that size |
| `bytes_per_vocab_entry` and `rows_per_sequence` | the two multiplied by the model entry's `architecture.vocab`, for the one sequence a plan is for (D-F06-10) — under D-F06-61, for each of a plan's sequences |
| `snapshots_per_sequence` | that many copies of what the one sequence cannot cut back to an earlier token: the `state` of D-F06-10 plus every `sliding` group's cache at its `window` (two tensors of `kv_heads` × `head_dim` 16-bit values per token and layer). A model with `full` groups only has none, and the term is nought |

The third shape is the knowledge base's K-20. An engine that cannot cut a hybrid or sliding-window model's
memory back keeps copies of that part to reuse a conversation's earlier turns (context checkpoints), and pays
for each at that size whatever the context; a full group can be cut back anywhere and needs no copy. The
number of copies is the one its `serve` recipe starts the engine with, a stated value of that recipe, so the
plan counts what the engine will hold. A sliding group that does not state its heads, their width or its
window gives the copy no size, and the term is then a reason (below). The copies are counted on the best
device with the other terms, though the engine keeps them in main memory: in a split that over-states the card
and under-states main memory by their size. A buffer calibration (D-F06-31) folds a proposal term in copies into the
one observed term with the other proposals; the private memory that term rests on is sampled after the proof's
turn, which has already made the copy.

Each term carries what it rests on, `published` or `proposal`, and the plan keeps the terms apart
(`MemoryPlan::buffers`: engine, term, bytes, basis, note) the way a speed keeps the prior it rests on. The sum
is `buffers_bytes` on the best device; in a split the other device says nought. A plan whose buffers rest
partly on a proposal carries the note `BUFFERS_ARE_A_PROPOSAL`, with how much of the sum that is and what the
knowledge base says of the term.

**An engine whose article states none plans none**: `buffers_bytes` is
absent, the plan carries `BUFFERS_NOT_STATED`, and the headroom, stated as a figure per device because it can
be nought, is the only allowance. That is every release up to 46, and any engine that has no article.

**A term that cannot be sized is a reason, never a smaller sum** (`BUFFERS_UNKNOWN`, and the candidate is kept
out): it needs the vocabulary and the model entry states none; it is in copies and the model's part that
cannot be cut back has no size; it is in none of the three shapes or in more than one; its size is not a
number of bytes; the article does not fit the shape at all; or the term carries a field this Fire does
not read. The last is deliberate. A field a newer knowledge base adds to a term may be another shape or a
multiplier, and planning the part this Fire understands would plan less than the engine needs. That is what a
Fire built before `snapshots_per_sequence` does with a release that carries it: every candidate on that engine
is kept out with `BUFFERS_UNKNOWN`, naming the term.

No figure is in the code: which shapes exist is structure, and every number is the article's. (§8, row 2.)

**D-F06-12 — Context is an outcome of fit.** The intent's `min_context` is reserved first. A model whose native
context is shorter is `NATIVE_CONTEXT_BELOW_INTENT_MINIMUM`. A placement that cannot hold `min_context` does not
fit. One that can is then given the largest context that still fits, in whole multiples of `min_context` and
never above the native length (the native length itself when all of it fits). Whole multiples, because a served
context that moved with every megabyte the user's browser took would make two plans of the same machine differ;
the step is the policy's own number. With no `min_context` in the policy nothing is reserved and the context is
the largest that fits, to the token. A context below native carries the note `CONTEXT_BELOW_NATIVE`.

**D-F06-13 — Two placements in M2, tried in this order.**

1. **Full:** everything on the best device.
2. **Partial offload**, only when the best device's pool is `vram`: as many whole layers on the card as fit at
   `min_context`, at least one and not all, and the rest in main memory. The main-memory budget is what the probe
   reports as available (`memory.available_bytes`), less `headroom.ram_gib` — "the available system memory less
   its own margin", as the knowledge base's planner guide words it. Weights and cache are split in proportion to
   the layers on each side, which treats layers as equal in size; state stays with the card. The context then
   grows, by D-F06-12, as far as **both** pools allow.

A candidate that fits in neither is `DOES_NOT_FIT`, with what it needs, what the device allows and the shortfall
to the byte in its sentence. Running wholly on the processor while a card is the best device is not offered in
M2: the class rules chose the card.

### The speed estimator

**D-F06-14 — A prior is a row of `priors[]` in `index/results.json`, and the table's order is the rule.** The
shape is `ever-co/fire-kb/schema/1/result-priors.schema.json#/$defs/prior`, typed as
`fire_types::kb::SpeedPrior`: `id`, `coefficient`, `pool`, `backends`, `when`, `of`, `value`, `low`, `high`,
`spread`, `rows`, `basis`, and its sources. The table is tried **in the file's order and never sorted**. For one
coefficient a row applies when:

- the candidate's backend is among the row's `backends`, or the row names none;
- the row's `pool` is the pool of the device asked about, or the row names none;
- the row's `when` holds, or the row has none. `when` is an ordinary predicate, evaluated by `fire_kb`'s own
  evaluator over the candidate (§5), the derived summary and the machine's facts with the best device bound —
  the same way the class rules are read.

The first row that applies is the prior. **No match means no prior**: the candidate is kept out with
`NO_SPEED_PRIOR` and the nearest row is never borrowed. A candidate whose engine has no backend stated in the
request matches only the rows that name no backend.

**D-F06-15 — Generation is memory-bound, and the estimate is that sentence as arithmetic.** At depth 0:

```text
t_token = Σ_d  A_d / B_d                tg = 1 / t_token
A_d = weights on device d × (params.active_b / params.total_b)      bytes one token reads from d
B_d = the achieved bandwidth on d, in bytes per second:
        achieved_gbps        →  the row's figure
        bandwidth_fraction   →  the row's figure × the fact the row names in `of`
      × the first applying `moe_factor` row, for a mixture of experts
```

`achieved_gbps` and `bandwidth_fraction` state the same thing, one outright and one as a fraction, so they are
looked up as one family and the table's order decides between them. The low end of the range takes every row's
`low`, the high end every `high`, the middle every `value`. A dense model reads all of its weights per token; a
mixture of experts (`params.moe`) reads its active share, and its bandwidth is scaled by the factor — with no
factor that applies it has no prior, because an estimate without one would be knowingly too fast. The cache read
at depth, the fixed cost per token (the table has no coefficient for it), prompt processing and time to first
token are not estimated at this level in M2 (§2).

**D-F06-16 — The answer is a range, its level, and what it rests on.** `SpeedEstimate` has `level: prior`,
`tg_tps {low, mid, high}`, the depth, and per device a `SpeedBasis`: the prior's `id`, its `rows`, its `basis`
(`derived` or `proposal`), its `spread`, the fact a fraction was taken `of` with that fact's value, the bytes read
per token, and the factor row applied to a mixture of experts. There is no field that carries one speed without
its two ends. In `plan.json` it becomes `{"level": "prior", "tg_tps": [low, high], "tg_tps_mid": mid}`.

A prior resting on no rows is weaker than one resting on twenty-three, and the plan says so: an estimate that
rests on a `proposal` carries the note `PRIOR_IS_A_PROPOSAL` with the knowledge base's own note about the row,
one that rests on a row with no `low` and `high` carries `SPREAD_NOT_STATED` (its two ends are then one figure and
say nothing about confidence), and the `why` of a ranked candidate says "a proposal with no measured rows behind
it" in the sentence the user reads.

**D-F06-17 — A row that applies and cannot be used is said so, and is not skipped.** When the prior that applies
is a fraction of a fact this profile does not carry — a measured bandwidth after a fast probe, a rated bandwidth
the platform did not report — the candidate is `BANDWIDTH_UNKNOWN`, naming the row and the fact. The table is not
searched further: the first row that applies is the prior, and falling through to a later one would be borrowing.
In both this case and `NO_SPEED_PRIOR` the candidate is kept out with its memory plan attached: Fire can say it
fits, and will not say how fast.

### The ranking

**D-F06-18 — Candidates are what the catalog offers for the slot.** One candidate per model of the slot, per file,
per engine the file names. With `request.model` set, that model's only. With `request.engines` set, a file's
engine outside that list is `ENGINE_NOT_USABLE`; without it every engine a file names is taken as usable.
`request.backends` gives the backend each engine would run on, and a candidate carries it. Both are the caller's:
whether an engine can run here and on which backend is F09's filter over the engine articles and its choice of
recipe variant. In M2 only the `text` slot is planned; a candidate of another slot answers `SLOT_NOT_PLANNED`.

**D-F06-19 — Hard filters, all of them applied to every candidate.**

| Filter | Kept out when | Code |
|---|---|---|
| Offered | the model's status is not an offered one | `STATUS_NOT_OFFERED` |
| Applies | the model's `applies_to` is false or unknown on this machine | `NOT_APPLICABLE` |
| Engine | the file's engine is not in `request.engines` | `ENGINE_NOT_USABLE` |
| Licence | D-F06-21 | `LICENCE_NOT_ENABLED`, `LICENCE_CLASS_UNKNOWN` |
| Known issue | a fix article the model names applies to this machine, or is not in the release | `KNOWN_ISSUE`, `KNOWN_ISSUE_UNRESOLVED` |
| Quantisation floor | D-F06-20 | `BELOW_QUANT_FLOOR`, `QUANT_FLOOR_UNRESOLVED` |
| Fit and context | D-F06-5 … D-F06-13 | `SIZE_UNKNOWN`, `PLANNING_FIELDS_MISSING`, `CONTEXT_CACHE_UNKNOWN`, `MEMORY_BUDGET_UNKNOWN`, `HEADROOM_NOT_STATED`, `NATIVE_CONTEXT_BELOW_INTENT_MINIMUM`, `DOES_NOT_FIT` |
| Speed | D-F06-14 … D-F06-17, D-F06-22 | `NO_SPEED_PRIOR`, `BANDWIDTH_UNKNOWN`, `BELOW_SPEED_FLOOR` |

An experimental model is offered and carries the note `EXPERIMENTAL`. A gated model is offered and carries
`GATED`: the user's own hub token is M3.

**D-F06-20 — A floor is judged by places on the knowledge base's ladder, and the ladder is read in one place.**
The intents policy gives, per size class, the label of the lowest quantisation allowed, and the order of labels
in `intents.quant_ladder`, best first. A file is at or above a floor when its label stands at or before the
floor's. `fire_estimate::ladder::quant_ladder` is the only code that knows where the order is kept, so a move of the
order between knowledge-base files changes no ranking, and no label is written anywhere in the crate.

- No floor for the model's size class passes.
- A label that **is** the floor's passes, whatever else is known.
- A release with no ladder gives the ranking `QUANT_LADDER_MISSING`, and every file whose label is not its floor's
  own is `QUANT_FLOOR_UNRESOLVED`.
- A file's label, or a floor's, that is not on the ladder is a broken knowledge base — its validator refuses
  both — and is `QUANT_FLOOR_UNRESOLVED`, never read as a low rung.

**D-F06-21 — The licence filter is the licences policy's.** A model whose `licence.restricted` is `none` passes.
For any other restriction the policy class with the same name decides by its `ui`: `off-by-default` keeps the
model out unless `request.licence.enabled` lists that restriction (`LICENCE_NOT_ENABLED`); `accept` and `notice`
keep it in with the note `LICENCE_NEEDS_ACCEPTANCE`. A restriction with no class in the release is
`LICENCE_CLASS_UNKNOWN`, kept out.

**D-F06-22 — The speed floor is judged on the prediction.** A candidate whose middle is below the intent's
`speed_floor_tps` is `BELOW_SPEED_FLOOR`. One whose middle passes and whose low end does not is kept, with the
note `SPEED_FLOOR_WITHIN_RANGE`. A `null` floor is no floor.

**D-F06-23 — The utility is a weighted geometric mean of the terms every ranked candidate has.**
`score = exp( Σ wᵢ · ln xᵢ / Σ wᵢ )` over the terms that take part. The weights are the intent's `weights`; when
the policy gives none they are derived from `preference`, which the policy defines as the position between speed
(0) and quality (1): `quality = preference`, `speed = 1 − preference`.

- **speed** is the middle of the predicted generation speed, in tokens per second, uncapped. The policy describes
  each term as running from 0 to 1 and states no speed at which the term would reach 1; in a geometric mean any
  proportional scaling changes every score by the same factor and no order, so the term is left in its own unit
  and the score is not on a 0–1 scale. (§8.)
- **quality** is the `score` of the model's `quality[]` row for `request.task`. **A term that some ranked
  candidates lack takes part in no candidate's score.** A catalog may state a score for two of its ten
  models; scoring those two on quality and the rest without would rank models by what happened to be measured,
  which is wrong and invisible. So quality takes part only when every candidate that passed has a score for the
  task on one metric; otherwise the ranking carries `TERM_NOT_COMPARED` with the count, each candidate without a
  score carries `QUALITY_UNKNOWN`, and none is ranked lower for it. The score stays visible on the candidates that
  have one.
- **fidelity** is not computed: no field says which number it reads or how that number maps to "how close to
  full precision". A policy that weighs it gives the ranking `TERM_NOT_COMPUTED`, once. (§8.)

**D-F06-24 — The order, and the deterministic default.** Candidates that passed every filter are ordered by:

1. **how far the nearest intent their entry suggests is from the requested one**, on the policy's own
   `preference` axis — nought when the entry suggests this intent. The entry authors' suggestion is the release's
   own statement about which model suits which intent, it is on every published entry, and the distance uses the
   policy's numbers, not an order of intents in code. An entry that suggests none goes last;
2. the score, higher first;
3. then, between equals: a file made by the model's publisher (`trust`: `vendor`, then `maintainer-mirror`, then
   `community`), the larger served context, and finally the model, file and engine ids, so that the order is the
   same on every run.

**The suggestion leads only while it stands in for a term the scores lack, and it retires itself.** Line 1 is a
workaround: with a quality score on two of ten entries the score is the predicted speed alone, and a ranking by
speed alone gives the smallest model to every intent. So lines 1 and 2 are in that order **exactly while the
ranking carries `TERM_NOT_COMPARED`** — the policy weighs quality and it could not be compared for every
candidate that passed. The moment quality is compared across all ranked candidates, the two lines change places:
the score leads, and the suggestion only parts two equal scores. No release, no flag and no change to the code
switches it over; the data does, ranking by ranking. `TERM_NOT_COMPARED` stays in the ranking's reasons for as
long as the workaround is in force, and its sentence says that the suggestion is leading. When the policy gives
quality no weight at all there is nothing for the suggestion to stand in for, and the score leads.

The first is the default a plan takes when no brain chooses (architecture §11.3). Each ranked candidate has a
`why`: one sentence built from the figures that placed it, including what its speed rests on.

**D-F06-25 — Moving the intent re-ranks through the policy alone.** The intent changes `min_context` (what fits
and at which context), the quantisation floors, the speed floor, the weights and the distance to each entry's
suggested intents. The code has no branch on an intent's name, and `tests/discipline.rs` checks that.

## 5. The candidate as facts

A prior's `when`, a model's `applies_to` and a known issue's condition can read the candidate under the `plan`
root, beside the machine's facts and the derived summary. These names are a contract with the knowledge
base, which writes the predicates; the published prior table reads `plan.size_class`.

| Fact | Value |
|---|---|
| `plan.intent` | the requested intent |
| `plan.slot` | the slot |
| `plan.engine` | the engine's id |
| `plan.backend` | the backend the request states for the engine, when it states one |
| `plan.model`, `plan.family` | the model's and the family's ids |
| `plan.format` | the file's format |
| `plan.quant` | the quantisation's label, when the file states one |
| `plan.bpw` | bits per weight, when the file states it |
| `plan.size_class` | the model's size class |
| `plan.moe` | whether the model is a mixture of experts |
| `plan.placement` | `full` or `partial_offload`, once a placement has been found |

A fact the candidate does not have (a file with no `bpw`) is absent, so a term that reads it is unknown and its
predicate does not hold.

## 6. Reason codes

`fire_types::ReasonCode`. A code is added there and here in the same pull request.

| Code | Meaning | On |
|---|---|---|
| `SLOT_NOT_PLANNED` | the estimator does not plan this slot yet | filtered |
| `STATUS_NOT_OFFERED` | the model's status says it is no longer offered | filtered |
| `NOT_APPLICABLE` | the model's `applies_to` does not hold, or reads a fact this machine does not report | filtered |
| `ENGINE_NOT_USABLE` | the file's engine is not among the usable ones | filtered |
| `LICENCE_NOT_ENABLED` | the licence's restriction is off by default and the user has not switched it on | filtered |
| `LICENCE_CLASS_UNKNOWN` | the licences policy has no class for the restriction, or states one this Fire cannot read (F03 D-F03-53) | filtered |
| `KNOWN_ISSUE` | a known issue of the model applies to this machine | filtered |
| `KNOWN_ISSUE_UNRESOLVED` | the model names a known issue the release does not carry | filtered |
| `BELOW_QUANT_FLOOR` | the file's label stands below the intent's floor for the size class | filtered |
| `QUANT_FLOOR_UNRESOLVED` | the file cannot be compared with the floor: no label, no ladder, or a label that is not on it | filtered |
| `SIZE_UNKNOWN` | the release has no pin for the file | filtered |
| `PLANNING_FIELDS_MISSING` | the entry lacks its context or its layers | filtered |
| `CONTEXT_CACHE_UNKNOWN` | the entry does not say enough to size the context cache | filtered |
| `BUFFERS_UNKNOWN` | the engine's article states buffers that cannot be sized for this model, or cannot be read | filtered |
| `MEMORY_BUDGET_UNKNOWN` | the class rules gave no memory budget for this machine | filtered |
| `HEADROOM_NOT_STATED` | the release states no headroom for the place the model, or a part of it, would sit | filtered |
| `NATIVE_CONTEXT_BELOW_INTENT_MINIMUM` | the model's native context is shorter than the intent's working context | filtered |
| `DOES_NOT_FIT` | it does not fit at the intent's working context in any placement | filtered |
| `NO_SPEED_PRIOR` | no prior row applies to a device that would hold weights, or to a mixture of experts | filtered |
| `BANDWIDTH_UNKNOWN` | the prior that applies is a fraction of a fact this profile does not carry | filtered |
| `BELOW_SPEED_FLOOR` | the predicted speed is below the intent's floor | filtered |
| `EXPERIMENTAL` | the model is marked experimental | note |
| `BUFFERS_NOT_STATED` | the engine's article states no buffers, so none is planned; the headroom, stated as a figure per device, is the only allowance | note |
| `BUFFERS_ARE_A_PROPOSAL` | part of the buffers the plan sets aside has no measurement behind it | note |
| `CONTEXT_BELOW_NATIVE` | memory holds less than the model's native context | note |
| `QUALITY_UNKNOWN` | the model's quality for the task is not known; it is ranked no lower for that | note |
| `SPREAD_NOT_STATED` | a prior the speed rests on states no range | note |
| `PRIOR_IS_A_PROPOSAL` | a prior the speed rests on has no measurement behind it | note |
| `SPEED_FLOOR_WITHIN_RANGE` | the low end of the predicted speed is below the intent's floor | note |
| `LICENCE_NEEDS_ACCEPTANCE` | the licence needs a notice or the user's acceptance | note |
| `GATED` | the hub hands the file only to an account that accepted the publisher's terms | note |
| `NO_CANDIDATES` | the catalog has no model for the slot, or not the model asked for | ranking |
| `INTENTS_POLICY_MISSING` | the release carries no intents policy | ranking |
| `INTENT_NOT_IN_POLICY` | the intents policy defines nothing for the requested intent | ranking |
| `THRESHOLDS_POLICY_MISSING` | the release carries no thresholds policy | ranking |
| `LICENCES_POLICY_MISSING` | the release carries no licences policy | ranking |
| `POLICY_UNREADABLE` | a policy block, or one row of the licences policy, does not fit the schema this Fire reads; a row is left out and the rest of its policy is read (F03 D-F03-53) | ranking |
| `CLASS_RULES_MISSING` | the release carries no class rules | ranking |
| `QUANT_LADDER_MISSING` | the intents policy sets floors and carries no order of labels | ranking |
| `PRIOR_UNREADABLE` | a prior row's range is not positive and in order; it is left out | ranking |
| `TERM_NOT_COMPUTED` | the intents policy weighs a term the estimator does not compute yet | ranking |
| `TERM_NOT_COMPARED` | the intents policy weighs a term some ranked candidates lack, so it took part in no score; while it is there, the entries' suggestions lead the order (D-F06-24) | ranking |
| `WORKLOAD_NOT_IN_POLICY` | the request names a workload the release does not define (D-F06-44) | ranking, filtered |
| `ENTRY_UNREADABLE` | a model entry does not fit the schema this Fire reads; said in the ranking of its slot, or of every slot where its slot is no word this Fire reads (F03 D-F03-63) | ranking |
| `BUILD_UNREADABLE` | a build of a model of the slot does not fit the schema this Fire reads; the model's other builds are ranked (F03 D-F03-63) | ranking |
| `TOOLS_REQUIRED` | the workload needs tool calling and the model's entry does not state it (D-F06-47) | filtered |
| `NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM` | the native context is shorter than the workload's working context (D-F06-47) | filtered |
| `QUALITY_UNKNOWN_RANKED_LAST` | under `quality_by_task`, no score for the task: ranked after every one with one (D-F06-46) | note |
| `OFFLOAD_DEFERRED` | an offloaded candidate did not clear the offload margin, or the intent never puts one first (D-F06-48) | note |
| `NOT_YET_TESTED` | a tier candidate: nobody here has run this file (D-F06-98) | note |
| `CONTEXT_CACHE_NOT_COUNTED` | a tier candidate without layers: weights and fixed buffers only (D-F06-98) | note |
| `SIZE_CLASS_ASSUMED` | a tier candidate without layers: the size class of the nearest curated entry (D-F06-98) | note |

With no intents policy, or none for the requested intent, nothing can be ranked: every candidate is filtered with
the same code the ranking carries, because a ranking without the intent's numbers would be Fire's own opinion.

## 7. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| The best device and its budget | the class rules' answer over the profile | the same | the same; on unified memory the rule reads the graphics processor's share of main memory, so the pool is `unified` |
| A card's free memory | reported only where a vendor library describes the card; the rules fall through to the total | reported | not applicable |
| Measured bandwidth | a full probe | a full probe | a full probe |
| Rated bandwidth | derived where the firmware describes the modules | the same | not reported in the recorded profile, so the unified-memory prior answers `BANDWIDTH_UNKNOWN` there (§8) |

The code is the same on every system and on both architectures: what differs is which facts the probe could
answer, and a fact it could not answer is unknown, never assumed. **Not on a platform, on purpose:** nothing.

## 8. Where the knowledge base and the estimator differ

Each row is a place where the signed schema, the published policy or the probe does not give this spec what it
needs. In every one Fire follows the contract as it stands and says what is missing; none is worked around with
a number in the code. A prior table and an order of quantisation labels are in the release and need no row, and
neither does the processor's own margin, `headroom.processor_gib` (the knowledge base's K-11, D-F06-7 here):
without it, a machine with 12.0 GiB available and 8.0 GiB of usable model memory from the class rule would plan
with 4.0 GiB, and with it the same machine plans with the 8.0 GiB its class was read from. Rows 1 and 2 are
closed the same way and are kept for what they explain.

| # | Topic | What the estimator needs | What the contract gives | What Fire does |
|---|---|---|---|---|
| 1 | Headroom in memory a card shares with the system — **closed** | to know whether `headroom.ram_gib` is added to the margin the class rule for that memory already keeps, or **is** that margin — the question K-11 answers for the processor | the two rules for such memory each keep a share for the system before the tier is read (4 GiB in one, the larger of 4 GiB and 15 per cent in the other); `headroom.unified_gib` (K-12) states the margin for this place, and a release without it states none of its own | keeps `unified_gib` where the release states it (D-F06-7): the recorded machine with 36 GiB of such memory then plans with the 32 GiB its class rule gives. Where the release does not, keeps `ram_gib` on top, because a decision taken for the processor is not stretched over a path nobody measured: 28 GiB to plan with. That machine gets no speed (row 5), so nothing is ranked on that figure for it (Q-F06-10) |
| 2 | Compute buffers — **closed as far as a figure goes** (K-13, D-F06-11): the engine's article states them, and the planner sets them aside. What is still not expressible is row 14 | a size, or a rule for one, per engine and model | the engine article's `buffers`; a release without them has only a formula in a guide's prose, with no field for the batch it multiplies or for the scratch term | under a release without them, plans none and says `BUFFERS_NOT_STATED` on every plan, with the headroom as a figure, which is the only allowance (D-F06-11). **On the processor's path that figure is nought**, so such a plan may fill `usable_model_memory` to within one step of context (one ranked file to within 0.01 GiB of an 8.0 GiB budget), and what is left for buffers is the share the class rule kept for the desktop. K-11 names `processor_gib` as the place for a fit margin if an engine turns out to need one |
| 3 | The candidate's backend | the backend a candidate would run on, to match a prior row's `backends` | no fact carries it (the knowledge base says so in its decisions); the engine article lists the backends an engine supports per platform, not the one chosen | takes it from the request (`RankRequest::backends`), where F09 puts the backend of the recipe variant it chose; a candidate with none stated matches only rows that name no backend (D-F06-14, D-F06-18) |
| 4 | The processor's prior | a measured fraction with a range | one row, `basis: proposal`, `rows: 0`, no `low` or `high` | uses it and says exactly that: `PRIOR_IS_A_PROPOSAL`, `SPREAD_NOT_STATED`, and "a proposal with no measured rows behind it" in the `why` (D-F06-16). Every estimate on a machine with no usable card rests on it |
| 5 | Rated bandwidth on unified memory | `memory.theoretical_bandwidth_gbps`, which the unified-memory prior is a fraction of | the recorded profile of such a machine does not carry it | answers `BANDWIDTH_UNKNOWN`, naming the row and the fact (D-F06-17). No unified-memory machine gets a speed until the probe reports it |
| 6 | Quality | a score per model and task | `quality[].score` on two of ten entries, on a public index whose scale is its own | leaves quality out of every score unless every ranked candidate has one, and says so (D-F06-23) |
| 7 | Fidelity | which number the term reads and how it maps to 0–1 | a weight (`weights.fidelity`) in every intent; the knowledge base proposes `fidelity: { from, full_at }` and has not built it | computes no fidelity term and says `TERM_NOT_COMPUTED`. Until then, among the files of one model the smaller and faster one leads under every intent |
| 8 | The scale of the speed term | the speed at which the term reaches 1 | "three terms that each run from 0 to 1", and no reference speed | leaves speed in tokens per second; the order is the same as under any proportional scale, the score is not on 0–1 (D-F06-23) |
| 9 | Context-cache precision | bytes per token at each precision an engine offers | 16 bits only | plans at 16 bits; a quantised cache is not offered in M2 |
| 10 | `context.extended` | whether a plan may serve it, and at what cost | the field, with no meaning beside it | never plans above `context.native` |
| 11 | Keys and values as one tensor | a way for an entry to say so | none | counts such a family's full layers twice, on the safe side (D-F06-9) |
| 12 | Expert bytes of a mixture of experts | the bytes of routed-expert tensors in a file | none | no expert placement in M2; bytes per token are the file times active over total |
| 13 | Rated bandwidth (F02) | bandwidth from channels | the probe sums the modules' widths, which counts four modules on a two-channel board as four channels (51.2 GB/s reported for a board that has 25.6) | not used on such a machine, because the processor's prior is a fraction of the measured figure; a prior on the rated figure would inherit the over-count. F02 reports the figure with more than one socketed module as a ceiling, at low confidence, and the figure itself is still the sum, so this row stands until a prior that reads it also reads that confidence |
| 14 | What the buffers still cannot say | how an engine divides its buffers between two devices in a split; what attention costs where the fast path is not taken; how many sequences and drafted tokens a run will have | one sum per engine, with no device, no context and no sequence count in it; the engine's server defaults to four slots sharing one cache, and recipes that would state the number do not exist yet | plans the terms once, on the best device, for one sequence and nothing drafted. In a split the share that lands beside the card is covered there by `ram_gib` alone. A context-dependent cost is not planned at all |

## 9. Acceptance criteria

- **A-F06-1** The published `policy/intents.yaml`, `policy/thresholds.yaml` and `policy/licences.yaml`, and the
  published prior table, as a real compiled release carries them, read through the types with every published
  value intact, and the table keeps its file's order.
- **A-F06-2** The contract points of the policy types and of the prior row agree with `ever-co/fire-kb/schema/1/`,
  the three keys of `headroom` among them: a schema that does not state one of them fails the check by name.
- **A-F06-3** The context cache of an entry with `full`, `sliding` and `linear` groups is the sum of D-F06-9 at a
  context below and above the window, and is never the all-layer figure; every model of the real catalog has a
  cache that can be sized.
- **A-F06-4** On a recorded profile with no usable card, a file that fits is placed fully in main memory with the
  budget from the class rules and the headroom from the thresholds, at a context that is a whole multiple of the
  intent's `min_context`; a file one byte too large for `min_context` is `DOES_NOT_FIT`, and says so to the byte.
- **A-F06-5** On a recorded profile whose best device is a card, a file too large for the card is placed with
  partial offload, with at least one layer on the card and neither device over its budget less its headroom.
- **A-F06-6** A release with no headroom, no class rules, no pin or no layers gives each its own code, and the
  candidate is in `filtered`.
- **A-F06-7** With the real table, a recorded machine takes the row for its pool, its backend and its condition;
  the range is the row's `low`, `value` and `high` through the arithmetic of D-F06-15; the estimate names the
  row's id, rows, basis and spread. With no table, every candidate is `NO_SPEED_PRIOR` and still carries its
  memory plan.
- **A-F06-8** A backend a row does not name, and a candidate with no backend stated, get no prior from that row
  and none is borrowed. A fraction of a fact the profile does not carry is `BANDWIDTH_UNKNOWN`. Two rows that both
  apply are decided by their order, in either order.
- **A-F06-9** Every candidate of the catalog for the slot is in `ranked` or in `filtered`, for each of the five
  intents, and none in `filtered` has an empty reason list.
- **A-F06-10** Moving the intent changes the order and the filtered set through the policy alone: the first
  candidate is never further from the intent than any other that passed, and an intent with a speed floor keeps
  out what one without lets through.
- **A-F06-11** `request.model` returns that model's candidates only, with their fit and estimate, kept or not; a
  model too large says by how much; a model the release does not carry is `NO_CANDIDATES`.
- **A-F06-12** The same inputs give the same ranking, byte for byte, on every run.
- **A-F06-13** A candidate without a quality score is not ranked behind the scored ones for it: on a machine
  where both kinds pass, an unscored candidate stands above a scored one, and the ranking says that quality took
  part in no score.
- **A-F06-14** The crate's sources hold no engine name, no model-family name, no quantisation label, no number
  outside the list of D-F06-2 and no branch on an intent's name (`tests/discipline.rs`).
- **A-F06-15** `fire-estimate` is checked for Windows, Linux x86-64 and macOS ARM64, and does not depend on the
  TLS stack.
- **A-F06-16** The estimator is run against a real synced release and a real machine's own full probe, and its
  output is recorded.
- **A-F06-17** On a recorded profile with no usable card, under the first release that states
  `headroom.processor_gib`, the margin is that key; it is nought there, and what the planner plans with equals
  `usable_model_memory` to the byte. Under the release before it, and under the newer one with the key taken
  away, the margin is `headroom.ram_gib` and the budget is what it was, to the byte. Beside a card and in memory
  a card shares with the processor the key is not read, whether it is stated or not. Nothing that ranked under
  the older release is lost under the newer, and what is gained was kept out for memory.
- **A-F06-19** In memory a card shares with the system, under a release that states
  `headroom.unified_gib`, the margin is that key; it is nought there, and what the planner plans with equals
  `usable_model_memory` to the byte on both paths into that memory: the recorded machine whose platform says its
  memory is unified, and processor graphics with a large share of system memory. Under the release before it,
  and under the newer one with the key taken away, the margin is `headroom.ram_gib` and the budget is what it
  was, to the byte. The key is read in no other place: on every recorded machine that does not plan in shared
  memory the two releases give the same ranking, byte for byte.
- **A-F06-20** Under a release whose engine article states `buffers`, every plan of every recorded
  machine sets them aside on the best device: `buffers_bytes` is the sum of the terms the plan names, it is part
  of `planned_bytes`, and no device is over its budget less its headroom. The plan carries each term with its
  basis, carries `BUFFERS_ARE_A_PROPOSAL` and not `BUFFERS_NOT_STATED`. Each term's bytes are the
  article's numbers through the arithmetic of its shape. A file that fitted by less than the buffers is
  `DOES_NOT_FIT`, to the byte, and the sentence names the buffers. In a split they are planned once, on the
  card. Nothing ranks that did not rank before. With the buffers taken out of the article the ranking is the
  older release's, byte for byte. A term that cannot be sized, and an article that cannot be read, keep the
  candidate out with `BUFFERS_UNKNOWN`.
- **A-F06-18** When every candidate that passed has a quality score for the task, the ranking carries no
  `TERM_NOT_COMPARED`, the score leads, and an entry that suggests no intent is not ranked behind one that does
  for it. With the score taken from one model the code is back, its sentence says that the suggestion leads, and
  the entry that suggests nothing goes behind the ones that do.

## 10. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F06-1** | Is `headroom.ram_gib` added to the processor rule's margin, or is it that margin? | **Settled: on the processor's path the class rule's margin is the margin.** The knowledge base states `headroom.processor_gib` for that path and sets it to nought; a release without the key keeps `ram_gib` there (D-F06-7). |
| **Q-F06-2** | Should the entry authors' suggestion (`intents_hint`) lead the order, with the score second? | **Yes, as a workaround.** It leads exactly while the ranking carries `TERM_NOT_COMPARED`, and stops the moment quality is compared across all ranked candidates, so the workaround retires itself (D-F06-24). |
| **Q-F06-3** | What number does the fidelity term read? (§8, row 7.) | None yet; the term takes no part and the ranking says `TERM_NOT_COMPUTED`. |
| **Q-F06-4** | Is the speed floor judged on the middle or on the low end of the range? | The middle, which is the prediction; a low end under the floor is a note (D-F06-22). |
| **Q-F06-5** | Should the served context be the largest that fits, or stop earlier to leave memory for other slots? | The largest that fits, in whole multiples of the working context (D-F06-12). Sharing memory between slots is the residency policy's, and arrives with the second slot (M6). |
| **Q-F06-6** | May a model run wholly on the processor when a card is the best device and too small? | Not in M2: partial offload needs at least one layer on the card (D-F06-13). The class rules chose the card; preferring the processor over it is a rule for them to state. |
| **Q-F06-7** | Are the candidate facts of §5 the right names? | They are under `plan`, which the fact-path grammar already allows, and the published prior table reads `plan.size_class`. The rest are the knowledge base's to confirm. |
| **Q-F06-8** | How is a model split into several files weighed? | As its files are listed: one artifact, one file (F05, Q-F05-4). |
| **Q-F06-9** | Should a candidate be enumerated once per backend its engine supports on this machine? | No: one candidate per engine, with the backend the request states. Which backend is usable is F09's and the recipes' to decide; enumerating them here would put that decision in two places. |
| **Q-F06-10** | In memory a card shares with the system, is `headroom.ram_gib` added to the margin the class rule already keeps, or is it that margin? (§8, row 1.) | **Settled: the class rule's margin is the margin here too.** The knowledge base states `headroom.unified_gib` for it and sets it to nought (K-12); a release without the key keeps `ram_gib` there (D-F06-7). |

## 11. M3 — what a plan serves, and what is measured

This section answers `AR-F06-1` … `AR-F06-8` (from F04, F10 and F11). D-F06-26 … D-F06-32 specify;
D-F06-33 … D-F06-41 are what the code decides and does. What a plan hands a recipe — D-F06-26 and D-F06-27 —
is used by the run once a plan is made of actions (F09, D-F09-44).

### 11.1 The names, once

| Name | Unit | What it is | Absent means |
|---|---|---|---|
| `ServeFacts.context` — the fact `plan.context` | tokens | the context **one sequence** is served with | the slot has none |
| `ServeFacts.sequences` — the fact `plan.sequences` | count | how many sequences are served at once | not stated; never one |
| `MemoryClaim` | bytes per device and pool | what an instance will hold | the plan states no memory; never nought |
| `estimate_at_time` | the row's own unit | what the plan showed for the figure a row measures | the plan showed none |
| `TuningRows` | — | every configuration a tuning tried, in order | the run did not tune |

**D-F06-26 — `ServeFacts`: what a plan's memory rests on** (`AR-F06-1`). A memory plan is computed for a context
and for a number of sequences, and it holds only if the engine is started with both. They are named once, as
`fire_types::ServeFacts`, and reach a recipe as the facts `plan.context` and `plan.sequences`. **`plan.context` is
one sequence's context.** An engine whose own option is a total for all sequences is handed the product by its
recipe; the plan's figure never changes meaning with the engine. In M3 every memory plan is computed for one
sequence, and says so: `MemoryPlan.sequences` is stated, not assumed by whoever reads it. **A further fact is named
only when a recipe reads it.** How much of a divided model is on the better device is in the memory plan
(`layers_on_best_device`); once a recipe of a release reads it, it is named here first and joins `ServeFacts`, and
F04's check that every such fact is consumed then covers it (§12 does so).

**D-F06-27 — The memory claim** (`AR-F06-4`). For each device of a memory plan, the claim is what the
instance will hold there: weights, context cache, per-sequence state, and the engine's buffers where the
plan states them. The budget and the headroom are not part of it: they are what the claim was checked
against when the plan was made. A start compares the claim with what the device has free at that moment
(`MEMORY_NOT_AVAILABLE`), so that a machine that filled up since the plan was made fails before the engine
loads and not while it does.

**D-F06-113 — Where a plan's budget came from the memory that was available, the claim carries the margin it
left.** The budget of memory a device shares with the system is a class rule's figure. When that rule answers
from `memory.available_bytes`, its margin is the knowledge base's statement of what the system needs while a
model runs, and it holds for a start as much as for the plan. The device's entry in the memory plan then states
it as `floor`, and the claim hands it to the supervisor (F10 D-F10-141): the rule's fixed amount, its share of
what is available, and the thresholds' headroom for that memory. The numbers are the release's; the code holds
none. No floor is stated where the rule answers from another fact (a total, a limit the system enforces), for a
card's own memory, and on the processor's path, so every plan made on those is the same to the byte.

**D-F06-28 — The benchmark entry** (`AR-F06-2`, `AR-F06-6`). One call for the `benchmark` action: a service
instance, a profile id of the release, the address of the run's own listener and the run's key in; result
rows out. It is a client of that listener and of nothing else. Time to first token and tokens per second
are defined over what its own socket sees; `Router::timings()` gives it Fire's share of each request and the
engine's own counts, which a row records beside them and never in their place.

**D-F06-29 — A row is built from a `LoadReport`** (`AR-F06-3`, `AR-F06-7`). Each row holds the measurement,
`estimate_at_time`, the two `LoadSample`s the measurement lies between, and the request's own `in_flight`
and `queued_ms`. Whether the machine was busy is decided by the knowledge base's thresholds over those
figures, never by a number in code. A row measured on a busy machine is kept and marked; it is not shared,
does not replace a prior, and is not a tuning's winner.

**D-F06-30 — Calibration** (*amended by D-F06-40: written in `BENCH`, not at `PUBLISH`*). `machine/calibration.json` holds, per engine, backend and device of this
machine, the ratio of what was measured to what was estimated, with the rows it was computed from. It is
written at `PUBLISH` as an effect with its inverse, and read by the estimator of the next plan, which says
in its notes that a figure is calibrated. A ratio from one row is stated as from one row.

**D-F06-31 — What replaces the buffers proposal** (`AR-F06-5`). After the first load that was recorded, the
engine's buffers on a device are what was observed: the instance's `private_bytes` less the weights, the
context cache and the state the plan placed there. The figure is kept in the calibration with its
`source`, and the next memory plan for that engine and backend on this machine uses it in place of the
article's proposal and says which of the two it used. A sample whose source cannot tell private from shared
memory replaces nothing.

**D-F06-32 — The tuning loop, and `runs/<run_id>/tuning.json`** (`AR-F06-8`). Tuning tries the
configurations a `tune` recipe declares, in the recipe's order, each as one restart, one readiness proof and
one benchmark, until the list or the time box of the release's policy ends. `TuningRows` is named once in
`fire-types`: for each configuration its position, the value of each knob, the metric and its unit, the
measured value, the `LoadSample` it was measured under, and whether it was kept, rejected or failed, with the
code. A configuration that did not load or did not verify has **no** value — absent, never nought. The
document is replaced atomically after each configuration and is one of the run's records. The kept
configuration is the best one measured on a machine that was not busy; when none was, nothing is kept and
the engine stays as the plan started it.

**D-F06-33 — `ServeFacts` and `MemoryPlan.sequences` in the code (`AR-F06-1`).** `fire_types::ServeFacts` is
`{ context?, sequences? }`, with the two fact names as its constants (`ServeFacts::CONTEXT`,
`ServeFacts::SEQUENCES`) and `facts()`, which lists each one that is stated and leaves out one that is not.
`MemoryPlan::serve_facts()` gives a plan's. `MemoryPlan.sequences` is written by the estimator in every plan
(`fire_estimate::SEQUENCES_PLANNED`, one, which is what the planner's arithmetic is for) and is **optional
when a plan is read**: a plan written without it reads back as not stated — never as one — and the fact
`plan.sequences` is then not there for a recipe to read. A required field would refuse every plan and review
written without it.

**What the benchmark needs decided.** The release leaves four things open for the benchmark, and the row's
shape a fifth. They are decided as follows.

1. **How a prompt is sized when Fire counts no token.** The prompt is the profile's prompt file of the
   release, sent as the profile says. Where the profile states a prompt length in tokens, the benchmark may
   use the release's own token estimator **only to choose how much of that file to send**, and what it
   records says the figure was an estimate. **What a row states as token counts is what the engine itself
   reported** — the `usage` of the answer; for a stream, the final usage where the engine sends it. Speeds are
   the engine's counts over the times Fire measured. Where the engine reports no count, the count and every
   speed that needs it are **absent**, with the reason: never estimated in silence, never counted from
   events. If the engine's prompt count differs from the profile's stated length, both are kept; nothing is
   "corrected". *Reason:* Fire counts no token (D-F11-23), and a speed built on a guessed count would be a
   guess with a unit.
2. **Types.** The benchmark profile and the result row have types in `fire-types`
   (`fire_types::kb::bench`) that follow the signed schemas field for field, closed where the schema's
   object is closed, with their contract points beside the others and the three usual tests: the generated
   schemas, the comparison with a checkout of the knowledge base, and — on every run — the comparison with
   the copy of the signed schema kept beside the tests. *Reason:* a row is evidence that leaves the
   machine; a field this build does not know must be refused, not dropped.
3. **A record that only grows.** `bench/results.jsonl` is a record file of F01 (D-F01-31): one line per
   record, the lock required, flushed before the call returns, a torn last line left out by the reader. An
   undo never names it (D-F04-26).
4. **The time box of a tuning** is not a number in Rust, and it is knowledge-base data that Fire already
   reads: `policy/thresholds.yaml` states `tuning.budget_seconds` (the compiled `index/policy.json`, read as
   `ThresholdsPolicy.tuning.budget_seconds`), as a proposal with what replaces it, and a tuning article's own
   `budget.seconds` is the override for its engine. The tuning takes the box as an input: the run passes the
   article's figure where it states one and the policy's otherwise, and for a release that states neither
   **nothing is tuned and the result says so with a code**. The box can end in the middle of a trial — the
   text profile generates its answer several times, and a slow machine does not finish one setting inside
   it — so the loop ends at the box wherever it is, and says what it had measured.
5. **The row's `conditions`, and D-F06-29 amended.** The signed schema wins: `conditions.cpu_other_percent`
   and `conditions.memory_available_gib` are filled from **one** `LoadSample` taken over the benchmark's own
   window; D-F06-29's "the two samples the measurement lies between" becomes that one sample, summarised
   into the schema's fields. The window's length is an optional field of the knowledge base's
   row, stated where the schema has it (D-F06-34).

**D-F06-34 — A line of `bench/results.jsonl` is a record of Fire's own.** The local file is Fire's memory of what
it measured; the signed row is what could be shared. `fire_types::bench::BenchRecord` holds **the signed row
exactly as the schema defines it when one can be stated**, and beside it the record's own fields:

- `machine_id`: the installation's id, including when `run_id` is absent or no row can be stated.
  An older record without it belongs to the machine of the state root (F20, PAIR-2).
- `require`: whether what the profile requires of the machine held — `held`, `not_met`, `unknown` with the
  facts that were not there, or `not_required` — judged by the profile's own predicate over the `load.*`
  facts of the measurement and `power.ac_online`, through the knowledge base's evaluator. No figure for it
  is in Rust. A record whose requirement was not met is written all the same, marked; it replaces no prior
  and wins no tuning.
- `load`: the `LoadSample` over the benchmark's own window, whole.
- `tests`: for every test of the profile, what was asked, whether the length sent was an estimate, and for
  each repetition three things kept apart — **measured at the client** (`first_byte_ms`, `stream_ms`),
  **counted by the engine** (`prompt_tokens`, `completion_tokens`, from its own `usage`), **timed by the
  server** (`in_flight`, `queued_ms`, `upstream_first_byte_ms`, `total_ms`, from the endpoint's timing of
  that request) — and, where a test has no figure, the reason: `NO_USAGE`, `NO_STREAM`, `TOO_SHORT`
  (D-F06-50), `REQUEST_FAILED`, `NOT_A_REQUEST`, `TEST_NOT_BUILT`.
- `row`, or `no_row` with its code: `HARDWARE_NOT_STATED`, `NOTHING_MEASURED`, `CONDITION_UNKNOWN`.

The signed row also has optional fields for most of this (the load's window and figures, `require_held`, the
engine's own counts beside what the profile asked, how the prompt was sized, the endpoint's `in_flight` and
`queued_ms`), and `conditions.on_ac` and `conditions.thermal_throttle` may be `null`. The row inside the record
carries them; **the record keeps its own fields as well.** In the row, `tokens` and `prompt_tokens` are what the
profile asked, and `engine_prompt_tokens` and `engine_completion_tokens` are what the engine counted. A condition
the machine cannot give is written as `null`, never as `false`, so `CONDITION_UNKNOWN` is not reached; the code
stays in the list for a schema that requires one.

**D-F06-35 — What the benchmark sends and how its figures are made** (where the other specs are
silent):

- *The request.* Each test is one streamed chat request of the endpoint's own shape, naming the run's
  model, with the prompt as the one message. A test of generation also states how many tokens it wants, as
  the profile sizes it. Nothing else is sent, and no word of the prompt or of an answer is kept: an
  answer's bytes are counted and dropped.
- *The prompt.* For a test that states a prompt length, as much of the profile's file as the release's
  estimator makes of that many tokens (D-F06-33, decision 1); with no estimator this build reads, the whole
  file, and nothing is called an estimate. The one form of estimator read is a name that ends in how many
  characters make a token: the figure is the release's. For a test that states no prompt length — a test of
  generation — the file's first paragraph: a short prompt that no figure chose.
- *The times.* `first_byte_ms` is from the request having been written to the first byte of the answer's
  body; `stream_ms` from that byte to the last. Time to first token is the first; prompt speed is the
  engine's prompt count over the first; generation speed is the engine's completion count over the second.
  A repetition whose time is nought gives no speed; for generation the test says why, `NO_STREAM` or
  `TOO_SHORT` (D-F06-50).
- *Over repetitions.* The row states the middle value, and as `std` the standard deviation of the
  repetitions (over one less than their number); one repetition has no spread. Warm-up requests are sent
  and not recorded.
- *Whose counts.* The engine's counts are taken from the endpoint's timing of the request — the newest one
  of a streamed chat request with the answer's status — which is where the endpoint read the engine's
  `usage`. The benchmark is the run's only client while it measures (D-F09-63); a second client at that
  moment could lend its counts to a sample, and the record says nothing else of it.
- *What is not a request.* The time an instance took to load is its start's (`LoadReport.load_ms`), given
  to the record when a start was measured; without one the row has no figure for that test.
- *The machine of the row* is stated by the caller in the row's own shape, with the engine, the model and
  the estimate that stood. Turning a machine profile into that shape is D-F06-36's; a caller that does not
  state it gets a record with no row (`HARDWARE_NOT_STATED`) and loses nothing measured.

**D-F06-36 — The row's machine, from the machine profile.**
`fire_bench::hardware(profile, class)` gives the row's `hardware` block, in the knowledge base's words:

- *The fingerprint* is the profile's `profile_hash`. *The class* is the one the release's rules derive
  (`fire_kb::Kb::summary`); the probe never fills it, so the caller passes it. Without one, or with a value
  that has not the shape of a class, no row is stated (`HARDWARE_NOT_STATED`, fact
  `summary.hardware_class`).
- *A fact the row requires that the profile does not know* is never guessed: no row is stated, and the
  record says `HARDWARE_UNKNOWN` with the fact — `os.version`, `cpu.model`, `cpu.cores.performance`,
  `cpu.cores.efficiency`, and for each card `gpus[i].name`, `gpus[i].vram_total_bytes`,
  `gpus[i].driver.version`. An operating system of another family than the three the knowledge base names
  is `os.family`.
- *Words the knowledge base has and Fire's do not match.* The row's memory type and storage bus are the
  knowledge base's enumerations (`RowMemoryType`, `RowStorageBus`, contract points on
  `machine-profile.schema.json`), not the probe's: a kind with no word there is `unknown` — DDR3, LPDDR4,
  an SD card, a virtual disk — except that memory one pool with the graphics processor's is `unified`, and
  either generation of high-bandwidth memory is `hbm`. The probe's own enumerations would write words the
  signed schema refuses.
- *A card with no memory of its own* — an integrated one — is stated with the memory the system lets it use
  (`shared_memory_bytes`), which is the memory it works in; a card with its own states that, however small.
  Memory is in gibibytes to a hundredth.
- *Text fields* keep only the characters the row's patterns take, with spaces made single and cut to the
  pattern's length; what is left of nothing is unknown.
- *The volume* is the one that holds the model store, else the state root; with neither, the row states
  none. The link of a card is `<generation> x<lanes>` when both were read.

A machine whose card states no driver version — the Apple laptop of the probe's fixtures — therefore has no
row. The knowledge base is asked whether `driver` may be `null` for a card whose driver is the
operating system.

**D-F06-37 — Calibration in the code** (D-F06-30 and D-F06-31 made concrete).
`machine/calibration.json` (`fire_types::calibration::Calibration`; `layout::files::CALIBRATION`) is the
calibration of one machine — its `fingerprint` is the profile's `profile_hash` — with two kinds of entry,
each naming the records it rests on (`BenchRecord.record_id`, `rec_` and a fresh identifier):

- *Speed:* per engine, backend and the devices that held the weights (in the plan's order), the ratio of
  the generation speed measured to the one the prior gave — the middle value of every observation's ratio.
  An observation is a record's generation figure (the engine's completion count over the time Fire
  measured, middle of the repetitions) against the plan's middle figure **before** any calibration: where
  the plan was calibrated already, its figure is divided by the ratio it was calibrated with.
- *Buffers:* per engine and backend, what replaces the part of the engine's buffers that is a proposal: the
  engine's private memory after its start, less the weights, the cache, the state and the buffer terms the
  knowledge base publishes or measured. Taken only when the plan places everything in main memory — on a card the
  process's private memory is not what the card holds — only from a counter that states private memory, and only
  when the difference is not below nought; the figure kept is the largest observation, because what was needed once
  is needed. A real engine on the first path can hold less than its plan (4.33 GiB resident against 4.71 planned),
  which gives no observation (`BelowPlan`): the planner's other terms are the larger error there, and replacing
  them is not this decision's.

A record whose profile's requirement did not hold, or could not be judged, gives no observation of either
kind. `fire_bench::calibrate(previous, fingerprint, &record, &ranked, report)` adds one record's
observations to the calibration it is given (a new one when there is none; another machine's is given back
unchanged) and says for each kind whether it observed or why not (`Skipped`). It writes nothing.

**How the estimator reads it.** `Inputs::with_calibration` is an optional input; without one every ranking
is byte for byte the uncalibrated one (`without_a_calibration_every_ranking_is_byte_for_byte_what_it_was`, over
the estimator's own fixtures, against recorded uncalibrated figures — and also with an empty calibration and
with one of engines nothing is planned on). With one, an estimate on an engine, backend and set of
devices the calibration has an entry for is that entry's ratio times each end of the prior's range, at the
level `calibrated`, with the note `SPEED_CALIBRATED` saying the ratio and how many benchmarks it rests on;
the basis still names the prior row. The intent's speed floor judges the calibrated figure. A plan for an
engine and backend with an observed buffers figure replaces the proposal terms of the engine's buffers with
one measured term, `observed`, of that size; published terms stay. The caller hands in only the calibration
of the machine it ranks for (`Calibration::is_for`).

**D-F06-38 — The tuning loop in the code** (D-F06-32 made concrete). `fire_bench::tune(&plan, &mut trials,
&clock, &mut save)` tries configurations one after another and writes down every one:

- *What is tried.* The configurations are given in `Plan.configurations`, in order. `configurations(knobs)`
  makes them from the knobs the release lists with their values — **one knob at a time**, each value that
  is not the base's, every other knob as the base has it: the search is bounded by the number of values,
  never by their product. A knob whose values the release states as a range, or computes from a fact, is
  resolved by the caller before it is given; this crate invents no value.
- *A trial* is the caller's (`Trials::trial`): a restart with the configuration, its readiness and proof,
  and a benchmark, through the supervisor and the endpoint the run holds. It is handed the time box
  (`Budget::over`, `Budget::left`) and asks it between its steps. It gives `Measured` (a value, absent when
  the engine counted nothing; the load; whether the profile's requirement held; the record), `Failed` with
  the code of a start or a proof that did not hold — **no value, never nought** — or `Cut`.
- *The time box* is `Plan.budget_seconds`: the tuning article's `budget.seconds` where it states one, the
  policy's `thresholds.tuning.budget_seconds` otherwise. Neither stated: nothing is tuned, the document
  says `NO_BUDGET`, and the engine is not touched. The box is read on the caller's clock (`Clock`; the run's
  is `Monotonic`), never by waiting. A trial that runs past it is a row with outcome `cut`, code
  `BUDGET_ENDED`, and what it had measured if anything; no further configuration is tried; what was
  finished stands.
- *The stop rule* (`Plan.stop_gain_below_percent`, the policy's `stop_gain_below_percent` or the article's
  `stop.gain_below_percent`): when a configuration that counts improves on the best so far — the plan's own
  measured figure included — by less than that, the rest are not tried (`STOPPED_NO_GAIN`).
- *What is kept* is the configuration with the best value measured on a machine that met the benchmark's
  requirement, and only when it beats the plan's own figure (`Plan.base_value`) where that was measured. A
  value measured on a busy machine stays in its row and is never kept. When none is kept the engine is put
  back as the plan started it. `Trials::settle` is called once, at the end, with the configuration to leave
  the engine in.
- *The document* (`fire_types::tuning::Tuning`, `runs/<run_id>/tuning.json`) holds the metric (`tg`) and its
  unit, the box, the base, the status (`RUNNING`, `DONE`, `BUDGET_ENDED`, `STOPPED_NO_GAIN`, `NO_BUDGET`,
  `NOTHING_TO_TUNE`, `CANCELLED`), every row — position, knobs, value, load, whether the requirement held,
  outcome (`kept`, `rejected`, `failed`, `cut`), code, record, time taken — and the one kept with why.
  `save` is called with it after every configuration and once at the end; the caller replaces the file
  atomically each time. It is one of the run's records: an undo does not take it back.

**D-F06-39 — Every request of a benchmark is bounded in time too.** Bounding the answer in tokens
(`request_body`, `max_tokens` on every request) is not enough on its own: an engine may ignore it. So
`Limits.total` is a bound on one request's time — five minutes, its first byte included — and a request
still going when it passes is ended and kept as a sample marked `cut`, with no figure made from it; the
test's other repetitions are not sent, and the test is `CUT`. Twelve requests cannot hold a benchmark for
more than an hour, whatever the engine does. The stand-in engine can write to the request's bound
(`--to-the-bound`) — a request without one never ends and is cut, so a missing bound fails a test — or
ignore it (`--ignore-bound`), and it states its usage in a stream only when asked
(`stream_options.include_usage`), as a real engine does.

**D-F06-40 — The calibration is written in `BENCH`, beside the record it rests on, and the record says
what the plan expected** (D-F06-30 amended, D-F06-37 wired). Right after a record is appended,
`fire setup` calls `fire_bench::calibrate(previous, profile_hash, &record, &ranked, report)` with the
calibration the state root holds (none, or one this build cannot read, is `None`), the candidate the plan
chose for the slot and the start's own `LoadReport`. Each half's answer is journalled in a note with the code
`calibration` — `OK`, or the `Skipped` code (`REQUIREMENT_NOT_HELD`, `NO_GENERATION_FIGURE`,
`PRIOR_NOT_KNOWN`, `NOT_IN_MAIN_MEMORY`, `NO_PRIVATE_MEMORY`, `BELOW_PLAN`, `OTHER_MACHINE`). When either half
is `OK`, `machine/calibration.json` is replaced through the five writes of D-F04-21 as the built-in
`calibrate/machine` (D-F04-70): the `step` line, a copy of what was there, the undo record `restore_file`,
the ownership line, the file, the `result` line. *Where D-F06-30 said "at `PUBLISH`":* a measurement is true
of the machine whether or not the configuration it measured is later published, and the record it rests on
is written in `BENCH`; an undo of the run takes it back either way. A run carried on does not measure an
instance twice, and so does not calibrate twice. The next plan reads it: `Site::calibrated` hands the
estimator the calibration **only when `is_for(profile_hash)`**, in `fire plan`, in `fire setup` and in the
local API's ranking, so the speed is at the level `calibrated` with the note `SPEED_CALIBRATED`.
*`estimate_at_time`:* the `Subject` of every record states the plan's estimate for the slot — `tg_d0` is the
plan's middle generation figure when its depth is nought, `level` is `prior`, `calibrated`, or `exact` for an
estimate the plan called `measured`; a figure the plan did not show is not stated. A record also carries, in
its journal note, its generation figure (`fire_bench::generation`: the engine's completion count over the
time Fire measured, the middle of the repetitions — the figure the calibration and the tuning read).

**D-F06-41 — `TUNE` in the code** (D-F06-32 and D-F06-38 wired). For every instance the run holds
that no `tuning_end` note names yet:

- *What is varied* (`Knowledge::tuning`, `fire_agent::TuningSpace`). The tuning article of the release for
  the slot's engine that applies to this machine (stage one of the filter, type `tuning`, its `engine`).
  Its knobs, in its `order` and then in its list, **each that is a parameter of the recipe whose step
  registers the slot's instance**: a knob is a parameter's name, and a configuration is values of those
  parameters. A knob that is no parameter is left out with `NOT_A_PARAMETER`; one the plan gives no value,
  `NO_PLAN_VALUE`; one whose bound or list is not known on this machine, `VALUE_NOT_KNOWN`; an ordered knob
  the article does not describe, `KNOB_NOT_DESCRIBED`; and when no recipe registers an instance, every knob
  is `NO_RECIPE_REGISTERS`. A knob's values are the plan's own (the parameter as the run resolved it)
  first, then each value the article states that the parameter takes (`fire_recipe::tried_value`: of its
  type, one of its values, inside its range), once each: `values` as written; every whole number of a
  `range` inside the parameter's own range; the list a `values_from` names. *No tune recipe exists in any
  release:* the tuning article and the serve recipe's parameters are the release's tuning data, and
  nothing is invented.
- *Computed names.* `profile.physical_core_options` is the counts of physical cores the probe states — the
  cores of the fastest kind and the physical cores of every kind — each once, smallest first: the thread
  counts of whole cores a process can be given. (A machine with cores of one kind has one option, which is
  the plan's, and so nothing to try; one with two kinds has two.) Any other computed name is read as a fact
  of the machine or the plan holding one whole number; `plan.layers_min`, `plan.layers_max` and
  `plan.expert_layers` are not facts yet, so a knob that names them is `VALUE_NOT_KNOWN`. *A request to the
  knowledge base:* state what `profile.physical_core_options` means, so that this reading is the KB's.
- *The box and the stop rule:* the article's `budget.seconds` and `stop.gain_below_percent` where stated,
  the policy's `thresholds.tuning` otherwise; neither box stated is `NO_BUDGET`.
- *The base value* is the generation figure of the instance's `BENCH` record when its requirement held **or
  the profile requires nothing** — a requirement of nothing is met by any machine, for a trial's
  `require_held` too. Otherwise there is none, and the loop keeps the best configuration measured on a
  machine that met the requirement, even one below the plan's own unmeasured figure; the note says so.
- *A trial* (`fire_bench::Trials` over `Engaged`): the configuration's specification is the plan's list
  resolved again with the knobs' values as declared retries are (D-F09-67), its `register` for the slot,
  its stored files placed (`fire_recipe::exec::placed`); then the instance is started again **from that
  specification once** — the supervisor's ten steps, its readiness and its proof included (D-F10-61) — and
  the slot's benchmark is sent through the run's own endpoint, test by test, `budget.over()` and the run's
  cancel asked before the start, after it, and between two tests. A start that
  fails is `Failed` with its code; a box that ends mid-trial is `Cut` with the load so far and no figure; a
  whole benchmark's record is appended and is the row's `record_id`.
- *`settle`* resolves the configuration kept (the base when none was), and when the instance's record does
  not hold it, replaces `service.json` as the built-in `tune/keep` through the five writes (D-F04-70,
  D-F10-61); then the engine is started from its record. `VERIFY` asks its checks of that engine.
- *What is written:* a note `tuning` (the article, the recipe, the box and where it came from, the stop
  rule, the base, the base value, how many configurations, the knobs left out), a note `tuning_trial` per
  configuration (its knobs, `measured` with the figure, whether the requirement held and the record, or
  `failed` with the code, or `cut`), and a note `tuning_end` (the status, the position kept, its figure, the
  configuration the engine is left in as `knobs` and as the recipe's `params`). `runs/<run_id>/tuning.json`
  is replaced after every configuration and once at the end; it has no inverse. A cancel during the tuning
  marks it `CANCELLED`, writes no `tuning_end`, and the run ends `CANCELLED` before its next action. A slot
  with no benchmark profile is not tuned (`tuning_not_run`): nothing could be measured.
- *`PUBLISH`* names the configuration: each slot of `active.json` carries `knobs`, the configuration its
  `tuning_end` names, and its context and sequences are read from the specification that configuration
  resolves to — what the instance's record holds and the engine is started with.

**What is built, and what is not.** `crates/fire-bench` holds the benchmark entry and the record
(`benchmark`, `record`, `append`), the row's machine (`hardware`) and the calibration (`calibrate`);
`fire-estimate` reads a calibration, and the tuning loop (`tune`, D-F06-38) is built and wired into the
run's `BENCH` and `TUNE` states (D-F06-40, D-F06-41). Not built: a tuning that is resumed where it stood (a
run carried on in the middle of a tuning tunes again from the start), and the knobs a computed bound of the
plan would give (`plan.layers_*`, `plan.expert_layers`).

### 11.2 Acceptance criteria, as tests

- **A-F06-21** A memory plan states `sequences`; a plan's facts hold `plan.context` and `plan.sequences`,
  and the engine of the first path is registered with both (F04, A-F04-11).
- **A-F06-22** The claim of a plan is, per device, the sum D-F06-27 names, and never includes headroom.
- **A-F06-68** (D-F06-113) `fire-estimate`'s `budget`: over a rule that takes a margin from what is available, the
  floor with that much available leaves exactly what the planner has, with a fixed margin, with the larger of two
  and with a headroom; a rule without a margin states none, and neither does any recorded machine.
- **A-F06-23** (with the benchmark) A row holds the measurement and `estimate_at_time`; a row measured under
  load is marked and replaces no prior; a configuration that failed has no value in `tuning.json`.
- **A-F06-24** (with the benchmark) After a recorded load, the next plan's buffers figure names its source.

## 12. M4 — the placement as a recipe fact (the knowledge base's `R-K01-3`)

**D-F06-42 — Two more facts of a plan: how many layers are on the device, and whether the rest are not.**
D-F06-26 names a further fact once a recipe reads the placement; the knowledge base's recipes do, to start a
card's build with the plan's split. `ServeFacts` has two more members, both absent where the plan states no
memory plan:

| Fact | Member | Value | From the memory plan |
|---|---|---|---|
| `plan.layers_on_device` | `layers_on_device: Option<u32>` | the model's layers placed on the best device | `layers_on_best_device`: all of them in a full placement, on a card or on the processor |
| `plan.split` | `split: Option<bool>` | true exactly when the plan places the other layers in system memory | `placement == partial_offload` |

They are layers as the model's entry counts them — the repeated blocks — and nothing about any engine: which
option of which engine they become, and whether an engine counts its output layer among them, is the knowledge
base's to state in a recipe. `ServeFacts::facts()` gives every stated fact as a recipe reads it (a whole
number or a boolean); `ServeFacts::applied()` gives the facts a `serve` must hand its engine:
`plan.context`, `plan.sequences`, and `plan.layers_on_device` **only when** `plan.split` is true (F04,
D-F04-104). A plan written without them states neither; nothing of a ranking changes, because a ranking is
computed before any recipe reads a fact.

**D-F06-43 — A plan runs on one device, the class rules' best, and says which** (F04 D-F04-117, F10 D-F10-63). The
memory plan is made for one device: the budget and headroom of `summary.best_device_id`, chosen by the knowledge
base's `best_device` rules — the first rule that claims any card wins, its `rank_by` (free memory, largest) chooses
among the cards it claimed, and cards that tie keep the probe's order. Nothing is planned on any other card. An
engine handed no device uses every card it sees, so on a machine with two cards it would spread a model the plan
sized for one. So the plan's device is named to the engine through the definition's selector, and a plan whose
engine cannot be told is refused rather than started on something else. The device is the key of the slot's
`placement` that is not system memory; no new member of the plan is needed.

*What a split across cards would need — not built.* A memory plan per card (weights, cache and buffers in
proportion, each card under its own budget and headroom), the engine handed every card (each card's selector
mapped, and the proportions in the order the selection leaves, which the knowledge base states per engine), a
claim per card, a speed estimate for a split (the link between the cards, `gpus[].links`, and priors measured on
one), and the knowledge base's rule for when two cards beat one. Each is a decision of its own.

- **A-F06-25** A full plan states `plan.layers_on_device` equal to the model's layers and `plan.split` false; a
  split states the layers on the card and true; `applied()` names `plan.layers_on_device` for the split only;
  a plan without a memory plan states neither.

## 13. M4 — quality for the task, the workload's floor, the offload margin

The knowledge base gives every model a quality score per task (its K02, D-K02-9) and asks for three things
(`R-K02-4`, `R-K02-7`): name a task in the rank request so that quality is compared at all, read a build's
retention, and a `workloads` block with a margin rule. While no request names a task, D-F06-24's stand-in —
the entry authors' suggestion — leads every ranking. This section makes `smartest` rank by the
measured quality for the task at hand, makes a workload a hard floor for every intent, and adds the margin a
plan that keeps weights off the card must clear. The knowledge base's side is its spec K05.

The shapes, in `policy/intents.yaml` (one index block, so a Fire that does not know a key keeps it in
`extra`), every key optional:

| Key | Where | Meaning |
|---|---|---|
| `workloads[]` | top level | what the model is for: `id` (a slug), `task` (the quality task it is judged by), `default` (exactly one is), `min_context`, `sequences`, `requires_tools` |
| `quality.metrics` | top level | per task, the one metric its scores are compared on |
| `quality.basis_factors` | top level | per basis of a score (`publisher`, `third_party`, `measured`), the factor it is taken at |
| `quality.retention_metrics` | top level | the build-row metrics whose `value` is a share of the model's score its build keeps |
| `quality_by_task` | an intent | the intent ranks by quality for the workload's task (D-F06-44) |
| `offload_margin` | an intent | the quality points an offloaded candidate must lead the best whole-on-device one by (D-F06-48) |
| `offload_never_first` | an intent | an offloaded candidate never stands before the best whole-on-device one (D-F06-48) |
| `speed_cap_tps` | an intent | the predicted speed at which the speed term is full (D-F06-45a) |

And on a model entry's quality row: `basis`, one of `publisher`, `third_party`, `measured`.

**D-F06-44 — The task is the workload's; the intent says whether it is asked.** A rank request names a workload
(`RankRequest.workload`, a slug of the release's `workloads`); none named is the one the policy marks
`default`. The task quality is judged for is that workload's `task`, and it is asked only by an intent whose
policy says `quality_by_task: true`: for that intent the effective task is `request.task` when the caller states
one, else the workload's. For every other intent the effective task is `request.task`, which no request a run
composes states — so D-F06-23 and D-F06-24 apply to them unchanged.

*Why from the workload and not from the intent.* An intent is how speed is traded against quality; a workload is
what the model is for. One person can want the most capable model for coding and another the most capable for
chat: the same intent, two tasks. The intent only says whether quality is judged per task at all, and that is
the policy's to say, so `fire_estimate` has no branch on an intent's name (D-F06-25, `tests/discipline.rs`).
The knowledge base turns it on for `smartest` alone (its K05); the other four keep the entry authors' suggestion
leading until a release turns it on for them.

A workload the release does not define is `WORKLOAD_NOT_IN_POLICY` on the ranking, and every candidate is kept
out with it, as an intent the policy lacks is (§6). A release with no `workloads` and a request that names none
has no workload: no floor of D-F06-46 and no task from one.

**D-F06-45 — A candidate's quality: the score, taken at its basis, kept by its build.**

`value = score × basis factor × retention`

- *The score* is the first row of the model's `quality[]` whose `task` is the effective task, whose `metric` is
  the policy's `quality.metrics[task]` (any metric where the policy names none for the task), and whose `score`
  is a number above nought.
- *The basis factor* is `quality.basis_factors[row.basis]`. A row that states no basis, or a basis the policy
  gives no factor, is taken at its score (factor 1), and the reading says which.
- *The retention* is the `value` of the first row whose `quant` is the candidate's label and whose `metric` is one
  of `quality.retention_metrics`. A `null` value or no such row is not known: the score is not adjusted, and the
  reading says so. It is read into the quality term and not the fidelity term, so it is never counted twice;
  fidelity stays `TERM_NOT_COMPUTED` (D-F06-23).

*Decided: a third party's score ranks with a stated penalty, not below every publisher's.* A score one publisher
measured of another's model was taken in settings its maker did not choose. Ranking every such score below every
publisher's own would put a tiny model's own score above a large one's measured by someone else — the lexicographic
error to avoid. A factor below one (the knowledge base states 0.95) keeps the order of
far-apart models and lets near ties go to the publisher's own figure. A `measured` score is this project's own,
and the knowledge base states its factor.

The candidate carries what was read (`RankedCandidate.quality`, a `QualityReading`: task, metric, score, basis,
factor, retention, value), and its `why` says it. Both are absent where the intent does not rank by task, so no
ranking of such an intent changes by a byte.

**D-F06-45a — Fast enough is enough: an intent may cap the speed term.** The speed term of D-F06-23 is the
predicted speed, uncapped, so in a weighted geometric mean a model ten times faster gains as much as one about 29
per cent better at the task even under `smartest`'s weights (0.81 against 0.09): a three-billion-active mixture of
experts at 150 tokens per second outranks a dense model three points better at 20, and of two builds of one model
the smallest always wins. An intent's `speed_cap_tps` is the predicted speed at which its speed term is full; a
faster candidate's term is the cap. Under the cap speed still counts — on a processor, where the predictions sit
below it, a slow large model and a quick small one are still weighed — and above it the task's quality decides. The
knowledge base states 15 for `smartest` (the pace of fast reading its own policy already names), and none
elsewhere, so no other intent changes. §8 (row 8) notes that the policy states no speed at which the term reaches
its top: this key is that speed.

*And the better build of two equal scores.* Two builds of one model whose retention is not known have one
quality value and, above the cap, one speed term: their scores are equal. Under `quality_by_task` the file whose
label stands higher on the policy's ladder (D-F06-20) comes first, before the suggestion and D-F06-24's
tiebreakers, so that the most capable build that is fast enough is the one chosen and not the one whose id sorts
first.

**D-F06-46 — Under `quality_by_task`, a candidate with a score comes first, and one without comes last and says
so.** The candidates that passed are taken in two groups:

1. those with a value for the task, by the score — the weighted geometric mean of D-F06-23 with the value as the
   quality term and the speed term capped where the intent says (D-F06-45a) — then by the file's place on the
   ladder, then by the suggestion's distance, then D-F06-24's tiebreakers;
2. those without, after every one of the first, ordered as D-F06-24 orders a ranking whose quality term is not
   compared (the suggestion, then the score of what is known), then the tiebreakers. Each carries
   `QUALITY_UNKNOWN_RANKED_LAST`, which names the task and the metric it has no score on.

`TERM_NOT_COMPARED` is not given under this rule: the term is compared among every candidate that has it, and
none is ranked up for lacking it.

**D-F06-46a — When no candidate has a score for the task, nothing is ranked by quality, and the ranking says so.**
Two other answers were weighed and refused. *The largest model that fits* would rank by size, which is not quality:
a large old model is not a capable one, and a size rule is Fire's opinion where the release states none. *A
refusal* would leave a machine that can run a model with no plan, though the release still says which entry suits
the intent. So the ranking is D-F06-24's, the entries' suggestions leading and the score (speed, capped where the
intent says) following; it carries `TERM_NOT_COMPARED` with the sentence "this intent ranks by quality for
`<task>`, and none of the N candidates that passed has a score for it on `<metric>`", and each candidate the note
`QUALITY_UNKNOWN`, never `QUALITY_UNKNOWN_RANKED_LAST` — last among none is no place. The plan prints the ranking's
reasons, so it says why. (A release before K05 never reaches this: its intents do not rank by task, and nothing
changes there.) `Utility.complete` is true for a candidate of the first group (when fidelity has no weight), false
for one of the second.

**D-F06-47 — A workload is a hard floor, for every intent.** Each of its keys is a filter, applied with the
others of D-F06-19, and a candidate below one is kept out with a reason that names the workload:

| Key | The floor | Code |
|---|---|---|
| `min_context` | the working context reserved is the larger of the intent's and the workload's | `NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM` when the workload's is the larger and the native context is shorter; `DOES_NOT_FIT` otherwise |
| `sequences` | the memory plan is made for that many sequences (D-F06-47a) | `DOES_NOT_FIT`, its sentence stating the sequences |
| `requires_tools` | the model's entry states `capabilities.tools: true` | `TOOLS_REQUIRED`; an entry that does not say is kept out too: a condition that cannot be checked does not hold |

A workload that states none of them — the knowledge base's `chat` — changes nothing: no ranking of a release
whose default workload is `chat` moves by a byte for it.

**D-F06-47a — Several sequences share one cache.** A memory plan for `n` sequences holds one cache of
`plan.context` tokens for the layers that attend over the whole context, which every sequence may use all of and
which together they never exceed; the layers that attend over a window keep `n` windows; the fixed state of the
linear layers is kept `n` times; the engine's saved copies of a sequence (`snapshots_per_sequence`) are counted
for each. `MemoryPlan.sequences` is `n` (one where no workload says otherwise). This keeps D-F06-26's
meaning — `plan.context` is how far one sequence can reach — and settles what the knowledge base's serve recipe
left open ("whether a plan's context is the whole or a sequence's share"): the whole, shared. An engine that
divides its context among sequences is started with a shared cache, or handed the product, by its recipe.
**Asked of the knowledge base** (`AR-F06-6`): the llama.cpp serve recipe's `sequences` range
reaches the workloads' number, and the server is started with `--parallel {sequences}` and one unified cache.
Where it does not, a plan for more than one sequence is ranked and shown, and its serve step is refused by the
recipe's own range, which the plan names — never served as something else.

**D-F06-48 — The offload margin.** A candidate whose memory plan keeps part of its weights in system memory
beside a card (`placement: partial_offload`) wins over the best candidate that runs whole on the device only when
it has bought real quality. After D-F06-46 (or D-F06-24) has ordered the candidates, let `B` be the first with a
`full` placement. Each offloaded candidate standing before `B`:

- under an intent with `offload_never_first: true`, moves to just after `B`;
- under an intent with `offload_margin: m`, stays only when both have a value for the task (D-F06-45) and its
  value is at least `B`'s plus `m`; otherwise it moves to just after `B`;
- under an intent with neither, stays.

Those that move keep their order among themselves and carry `OFFLOAD_DEFERRED`, whose sentence names `B`, the
two values and the margin, or the intent's rule. With no `full` candidate there is nothing to defer to, and
nothing moves. The knowledge base states `offload_margin: 3` for `smartest` and `offload_never_first` for
`fastest` (its K05).

*Why the placement and not an engine.* The planner has one way to keep weights off the device: whole layers in
system memory beside the card. An engine whose own way is to keep a mixture's experts in system memory, or to
read them from disk, would be planned as that same placement the day it is in the catalogue, and the rule
already covers it; nothing here names an engine.

**D-F06-49 — What does not move, and how that is proven.** A release compiled without the keys states none of
them, so every ranking of every release fixture, for every intent and every recorded or written profile, is
byte for byte the recorded one: `fire-agent`'s `rankings_unchanged` golden test runs unchanged. On the
first release that states them, the rankings of `faster`, `balanced` and `smarter` equal those of the same
release with the new keys taken out of its policy, on every profile; `fastest` equals them wherever no
offloaded candidate stood first.

New reason codes (§6):

| Code | Meaning | On |
|---|---|---|
| `WORKLOAD_NOT_IN_POLICY` | the request names a workload the release does not define | ranking, filtered |
| `TOOLS_REQUIRED` | the workload needs tool calling and the model's entry does not state it | filtered |
| `NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM` | the model's native context is shorter than the workload's working context | filtered |
| `QUALITY_UNKNOWN_RANKED_LAST` | under `quality_by_task`, the model has no score for the task: ranked after every one that has | note |
| `OFFLOAD_DEFERRED` | an offloaded candidate did not clear the margin over the best whole-on-device one, or the intent never puts one first | note |

`Ranking` states the `workload` it was ranked for and the effective `task`, each absent where there is none.

**Not yet run on real hardware:** that two sequences on one shared cache serve in the memory planned for
them; that an offloaded plan is as slow as its prior says. Both wait for a test machine with a card.

- **A-F06-26** Under an intent with `quality_by_task` and a workload whose task every candidate has a score for,
  the order is the score's (value × speed, weighted), and a candidate whose basis factor is below one ranks
  exactly where its reduced value puts it.
- **A-F06-27** A candidate with no score for the task (or only a score on another metric) ranks after every
  candidate with one and carries `QUALITY_UNKNOWN_RANKED_LAST`; no `TERM_NOT_COMPARED` is given.
- **A-F06-28** A retention value multiplies the score; a `null` retention leaves it as it was and the reading says
  it is not known.
- **A-F06-29** A workload with `min_context` 65,536 keeps out a model whose native context is shorter, with
  `NATIVE_CONTEXT_BELOW_WORKLOAD_MINIMUM`; with `requires_tools`, a model without `tools: true` is
  `TOOLS_REQUIRED`; with `sequences: 2` the plan states two sequences and costs one shared cache, two windows and
  two states.
- **A-F06-30** An offloaded candidate first under an intent with `offload_margin` stays first only with the
  margin; under `offload_never_first` it stands after the best whole-on-device candidate; both carry
  `OFFLOAD_DEFERRED` when moved.
- **A-F06-31** D-F06-49: the golden rankings unchanged; on the new release, the other intents as stated there.
- **A-F06-32** An unknown workload is `WORKLOAD_NOT_IN_POLICY`, and nothing is ranked.
- **A-F06-33** Under `speed_cap_tps`, two candidates predicted above the cap have the same speed term, and of two
  builds of one model with equal scores the one higher on the ladder ranks first.
- **A-F06-34** D-F06-46a: with no candidate scored for the task, the suggestion leads, the ranking carries
  `TERM_NOT_COMPARED` saying none has a score, and every candidate `QUALITY_UNKNOWN`.

*In the code* (`crates/fire-agent/tests/quality_for_the_task.rs`, over release `edge` 94 with the knowledge base's
K05 keys added in memory; `rankings_unchanged.rs` unchanged and green): the A-F06 tests above each by name. No
recorded or written profile ranks a split plan under `smartest`, because the written card machines measure no
bandwidth for system memory; the margin test gives one a measured figure and makes the split plan's model lead.

## 14. M4 — a stream too short to time, and a stand-in that keeps its rate

Two benchmark tests can fail on a loaded test runner: one would read a fast, short stream as no stream at all,
the other would compare two speeds that a crowded machine has made equal. Both are fixed at their cause.

**D-F06-50 — `TOO_SHORT` is not `NO_STREAM`; generation is not timed finer.** A test of generation divides the
engine's count by the time from the first byte of the answer's body to its last, as the client saw them, in whole
milliseconds (D-F06-35). A stream whose first and last byte reached the client within one millisecond has a time of
nought, and reading that as `NO_STREAM`, "the answer came in one piece", would be wrong. The two are told apart:

- `NO_STREAM` is an answer that was **not a stream of events**: its head did not name `text/event-stream`.
  The engine answered in one piece, and no time of it is a time of generation, however its bytes arrived. Such an
  answer gives no figure, even when its bytes come in two reads.
- `TOO_SHORT` is **a stream of events whose first and last byte the client saw within one millisecond**: a
  short answer from a fast engine, or a client kept waiting until the whole stream had arrived and then read it at
  once. There is a stream, too short to measure; no speed is made from it, and the record says so.

*Why not microseconds.* The case that fails on a loaded runner is the second kind: the endpoint ends a stream by
closing it, so a client that wakes late finds the whole answer waiting and reads it in one piece, and one piece has
no time between its ends in any unit. A finer clock would only rescue streams whose pieces arrived apart within
one millisecond — an answer of a few tokens, not what a profile's test of generation asks for (the knowledge base's
default profile asks for 64) — and it would stamp pieces that arrived together but were handed on one after the
other microseconds apart, turning a client that read late into a speed of hundreds of thousands of tokens a
second. A figure that is wrong is worse than none that says why. Beyond the code, the record's shape is
D-F06-34's: `stream_ms` is whole milliseconds.

**D-F06-51 — The stand-in engine makes its bounded stream at a rate, on a schedule.** The tuning test (D-F06-41)
tries a knob whose value is the stand-in's gap between tokens, and keeps the faster configuration. A stand-in that
slept the whole gap after every token it sent would fail it: on a crowded machine a sleeping program wakes tens of
milliseconds late, every time, so a gap of one millisecond and one of four both become about forty, the knob makes
no difference, and the tuning stops with `STOPPED_NO_GAIN` (measured: 15 of 24 failed with six busy loops on four
processors). So, with `--to-the-bound` or `--ignore-bound`, the stand-in makes one token every gap **on a schedule
kept from the first** — the next is due a gap after the last was due, not a gap after it went — so a late wake is
followed by the tokens already due and the stream takes its gaps' time, give or take one late wake, as a real
engine's steady rate does. The other streams of the stand-in keep their pause after each event, which only
lengthens them under load.

*No test asks a crowded machine for a time it cannot keep.* `every_request_carries_a_bound_and_so_ends`
asks that every request ended by itself and was answered; whether three tokens two milliseconds apart can be
timed is not its question, so its generation test may say `TOO_SHORT` (the figure is
`a_benchmark_is_measured_at_the_client_counted_by_the_engine_and_recorded`'s, with a stream of five events thirty
milliseconds apart).

- **A-F06-35** A test of generation whose answers were streams of events and timed is a figure; one whose stream
  the client saw within one millisecond is `TOO_SHORT`; one whose answer was not a stream of events is
  `NO_STREAM`, whatever its time; with no count from the engine it is `NO_USAGE` first.
- **A-F06-36** `a_knob_that_makes_a_difference_is_kept_and_published` keeps the faster configuration with the
  machine's processors kept busy: eight copies at once, three times, beside six busy loops on four processors.

*In the code.* A-F06-35 is `fire-bench` `run::tests::a_stream_too_short_to_time_is_not_an_answer_that_did_not_stream`
and `client::tests::a_stream_of_events_is_known_by_its_media_type`; A-F06-36 is the `fire-cli` path test, run as
stated (24 of 24 pass, against 9 of 24 with a stand-in that sleeps the whole gap).

## 15. M4 — every output row, and the cells a sliding cache keeps beyond its windows (the knowledge base's `R-K06-1`, `R-K06-2`)

The knowledge base's K06 (ever-co/fire-kb `specs/K06-m4-workloads-serve`, D-K06-2) compares the planner, term by
term, with what llama.cpp allocates at its pinned build `b12287` for `n` sequences on one shared cache, and finds
two terms short. Both are read here at that tag (`raw.githubusercontent.com/ggml-org/llama.cpp/b12287/…`; line
numbers at the tag).

**D-F06-61 — A term per vocabulary entry is counted for every sequence** (`R-K06-1`). The engine reserves its
output rows as `n_vocab × max(n_outputs, n_seq_max)` floats (`src/llama-context.cpp:2639-2664`,
`output_reserve`), and the server caps the outputs of one decode at one per slot unless it drafts tokens
(`tools/server/server-context.cpp:62-67`): one row per sequence. The term's own field says so —
`rows_per_sequence` — and sized "for the one sequence a plan is for" (D-F06-11) it would fall short once
D-F06-47a multiplies the state, the windows and the copies. So a term of that shape is `bytes_per_vocab_entry ×
rows_per_sequence × vocab × n` for a plan of `n` sequences, as a term in copies is `snapshots_per_sequence ×
snapshot × n`; the multiplication by `n` is in the sizing of the terms (`buffers::size`), which takes the plan's
sequences, so every term per sequence is multiplied in one place. At one sequence nothing moves. At
two, a plan grows by one row: 0.95 MiB for Qwen3.5 (vocabulary 248,320, four bytes an entry), 1 MiB for Gemma 4,
0.77 MiB for gpt-oss.

**D-F06-62 — The cells a sliding cache keeps beyond its windows are a fourth shape of buffer term, stated by the
knowledge base** (`R-K06-2`). At `b12287` each sliding-window cache holds
`GGML_PAD(min(n_ctx, n_swa × (unified ? n_seq_max : 1) + n_ubatch), 256)` cells
(`src/llama-kv-cache-iswa.cpp:69-73`): the windows of every sequence on a unified cache (which the serve recipe
asks for, its D-K06-1), plus one physical batch (`n_ubatch`, 512 unless the server is told otherwise:
`common/common.h:473`; `llama-context.cpp:369`), the whole rounded up to a multiple of 256. D-F06-47a counts
the windows, and neither the batch nor the rounding. The batch and the multiple are the engine's
facts at its pin, not the planner's, so they are stated where the engine's other costs are, in its article's
`buffers` (D-F06-11), and never written in Fire:

| A term's shape | Its bytes |
|---|---|
| `tokens_per_sliding_cache`, and optionally `sliding_cache_multiple` | for each `sliding` group of the model, with window `w` and a cost of `c` bytes a token (two tensors of `kv_heads` × `head_dim` 16-bit values per layer, as D-F06-9 counts its window), for `n` sequences: `c × (roundup(w × n + tokens_per_sliding_cache, sliding_cache_multiple) − w × n)`, summed over the groups. Without `sliding_cache_multiple` nothing is rounded. A model with no `sliding` group has none, and the term is nought |

The llama.cpp article would state `{ id: sliding_batch, tokens_per_sliding_cache: 512, sliding_cache_multiple:
256, basis: published }`. What that adds to a plan, against the cache D-F06-47a already counts:

| Model (sliding groups) | One sequence | Two sequences |
|---|---|---|
| Gemma 4 12B (40 layers, window 1,024, 320 KiB a token) | 512 cells, 160 MiB | 512 cells, 160 MiB |
| Gemma 4 26B-A4B (25 layers, window 1,024, 200 KiB a token) | 512 cells, 100 MiB | 512 cells, 100 MiB |
| gpt-oss 20B (12 layers, window 128, 24 KiB a token) | 640 cells (128 of them the rounding), 15 MiB | 512 cells, 12 MiB |
| gpt-oss 120B (18 layers, window 128, 36 KiB a token) | 640 cells, 22.5 MiB | 512 cells, 18 MiB |
| Every model without sliding layers | nought | nought |

*Why a buffer term and not a key of the cache.* It is the smallest change that keeps both rules: the number is
the knowledge base's, and the shape is one more row of a table Fire already reads, with its basis and its note
carried into the plan (`MemoryPlan::buffers`) like every other term. A key that changed the cache's own sum
would need a second place in the article for engine facts, and the cache figures of every plan would move
without a term saying why.

*What it does not count exactly.* The engine caps a sliding cache at the context (`min(n_ctx, …)`); the term
does not, so below a context of `w × n + tokens_per_sliding_cache` (2,560 tokens for Gemma 4 at two
sequences) a plan counts more than the engine holds, never less, and no intent's working context is that short.
In a split placement the term is planned on the best device with the other terms (D-F06-11), though the cells of
the layers kept in main memory are there: the card is over-stated and main memory under-stated by that share,
as for the copies. A sliding group that does not state its heads, their width or its window gives the term no
size, and the term is then `BUFFERS_UNKNOWN`, as a term in copies is.

*The order across the two repositories.* Fire reads the shape first: its type has the two fields, and its copy of
the signed schema (`crates/fire-types/tests/kb/schema-1/`) is taken from the knowledge base's commit that adds the
shape to `schema/1/article-engine.schema.json`, before any release uses it. The article states the term only after
a Fire that reads it is on `develop`; an older Fire refuses a term with a field it does not read (D-F06-11), so
that release would plan nothing on llama.cpp for it — which is why the knowledge base's validator warns where the
shape is used, as for the copies (`C01_BUFFER_SNAPSHOTS`).

**D-F06-63 — What does not move, and how that is proven.** No release fixture states the fourth shape, and D-F06-61
changes nothing at one sequence, so every ranking of `rankings_unchanged` and every action digest of the golden
plans is byte for byte the recorded one. What moves is every plan made for two sequences — the `coding` and `agent`
workloads — by one output row, and, once a release states the sliding term, every plan of a model with sliding
layers by the figures above. Row 14 of §8 ("for one sequence") holds only for the fixed terms.

- **A-F06-37** A term per vocabulary entry for `n` sequences is `n` times the term for one; a fixed term is the
  same at every `n`; a term in copies is `n` copies, multiplied in the sizing.
- **A-F06-38** A term in the fourth shape on a model whose sliding group has window 1,024 is 512 cells at one
  sequence and at two, with a multiple of 256; on one with window 128 it is 640 cells at one and 512 at two;
  without a multiple it is 512 cells at both; on a model with no sliding group it is nought; on a sliding group
  that states no window it is `BUFFERS_UNKNOWN`, naming the term; with both the fourth shape and another, or with
  `sliding_cache_multiple` alone, it is in none of the shapes and `BUFFERS_UNKNOWN`.
- **A-F06-39** Over a release fixture with the K05 workloads (`quality_for_the_task.rs`): a plan for two
  sequences holds an output row for each; with the llama.cpp article given the sliding term in memory, a Gemma 4
  12B plan holds 160 MiB more and states the term with its basis, a model without sliding layers nought; the
  golden rankings and digests do not move.

*In the code.* `buffers::Sizing` (vocabulary, one sequence's snapshot, the sliding caches,
the sequences) and `buffers::size(engine, model, &Sizing)`; `memory::SlidingCache`, `memory::sliding_caches`,
`snapshot_bytes` written over it. A-F06-37 and A-F06-38 are `buffers::tests`
`a_term_per_sequence_is_counted_for_every_sequence_and_a_fixed_one_once` and
`a_term_in_cells_beyond_the_windows_is_the_batch_and_the_rounding`, with the planner's
`memory::tests::every_sequence_has_its_output_row` and
`the_cells_beyond_a_sliding_cache_grow_a_plan_by_exactly_the_batch_and_its_rounding` over release `edge` 75 on
the recorded card server; A-F06-39 is `fire-agent` `quality_for_the_task.rs`
`every_sequence_has_its_output_row_and_a_sliding_cache_its_batch` over `edge` 94 with K05's keys, on every
recorded and written profile. `rankings_unchanged` and every digest test run unchanged.

## 16. M6 — every model type: what it holds, how fast it is, how it is measured

Before M6 every slot but `text` answers `SLOT_NOT_PLANNED` (D-F06-18). M6 serves embeddings, reranking,
speech in both directions, images and video (F11 §11), so each of them needs what text has had since M2: a
memory plan, a speed with its evidence, a ranking, a benchmark that measures it through Fire's endpoint, a
calibration and a tuning. This section gives each slot a cost model, and gives the ranking of one slot a way to
know what the others already hold (F09 §16 decides how much that is). The rules of §1 stand without exception:
every number is the knowledge base's, a figure it does not state is absent, a candidate that cannot be planned
says why. What the knowledge base must supply is `R-F-M6-11` … `R-F-M6-17`, at the end of this section.

*(The knowledge base's K07 cites this section's decisions by numbers 14 lower, and its acceptance criteria by
numbers 5 lower.)*

### 16.1 The names, once

| Name | Meaning | Absent means |
|---|---|---|
| `SlotCost` | the cost model of a slot, by the slot alone (D-F06-64) | — |
| `ServingFacts` (from a model entry's `serving`, `R-F-M6-11`) | `max_input_tokens?`, `pixels?`, `frames?`, `steps?`, `working_set[]`: what a model of a slot other than `text` is planned and measured at | the entry states no `serving`: `SERVING_NOT_STATED` for a slot that needs it |
| `WorkingSetTerm` | one term of what a model holds beyond its weights and its engine's buffers, shaped as a buffer term is (`fire_types::kb::engine::BufferTerm`): `id`, exactly one shape (`gib`, or `bytes_per_pixel`), `basis` (`BufferBasis`: `published`, `proposal`, `measured`), `rows?` (required of a measured term), `note?` (required of a proposal), and `extra` — a member this build does not read is kept and makes the term one it cannot size (D-F06-67) | — |
| `SlotEstimate` | the estimate of a slot other than `text`: `level`, the figure as `{ low, mid, high }`, its `metric` (a `TestKind`), and the `SpeedBasis` it rests on (D-F06-16) | no prior applies: the candidate is kept out with `NO_SPEED_PRIOR`, its memory plan attached |
| `RankRequest.reserved` | memory other slots of the same plan already hold, per device: `[MemoryClaim]` (D-F06-69) | nothing reserved: the ranking is the one without it |
| `TestKind::higher_is_better()` | whether a larger figure of a test kind is the better one: `tg`, `pp`, `emb_tps` yes; `ttft`, `load`, `asr_rtf`, `tts_rtf`, `tts_ttfa_ms`, `img_s`, `vid_s` no | — |

### 16.2 Decisions

**D-F06-64 — A slot's cost model is chosen by the slot, never by the engine.**

| Slot | Memory | Served context | The figure estimated | Its unit | Benchmark tests |
|---|---|---|---|---|---|
| `text` | §4, unchanged | grows to what fits (D-F06-12) | `tg` (D-F06-15) | tokens per second | `tg`, `pp`, `ttft`, `load` |
| `embeddings` | §4's planner (D-F06-65) | fixed: `serving.max_input_tokens`, else the native context | `emb_tps` (D-F06-66) | tokens per second | `emb_tps`, `load` |
| `rerank` | as `embeddings` | as `embeddings` | `emb_tps` | tokens per second | `emb_tps` (on the rerank route), `load` |
| `stt` | weights, buffers, working set (D-F06-67) | — | `asr_rtf` (D-F06-68) | seconds of work per second of audio | `asr_rtf`, `load` |
| `tts` | as `stt` | — | `tts_rtf`; `tts_ttfa_ms` beside it | the same; milliseconds | `tts_rtf`, `tts_ttfa_ms`, `load` |
| `image` | as `stt`, the working set at `serving.pixels` | — | `img_s` | seconds per image | `img_s`, `load` |
| `video` | as `stt`, the working set at `serving.pixels` × `serving.frames` | — | `vid_s` | seconds per video | `vid_s`, `load` |
| `realtime` | §4's planner, plus the working set | fixed: the intent's `min_context` | none in M6 unless a prior row names the slot | — | `load` |

The last column is what this build can measure for the slot; which tests a run makes is the benchmark
profile's `tests` list (`R-F-M6-16`), and a profile that names a kind outside the column is `TEST_NOT_BUILT`
for that kind. `SLOT_NOT_PLANNED` stays in the list for a slot word this build does not know; none of the eight
reaches it.
Partial offload (D-F06-13) is planned for `text` only: the planner knows one way to split a model, by whole
layers of a transformer, and no other slot's engine is known to split that way. A model of another slot that
does not fit whole is `DOES_NOT_FIT`, and its sentence says that only text is split.

**D-F06-65 — Embeddings and reranking are planned as text is, at a fixed context.** Their models are
transformers whose entries state the same `architecture` as a text model's, and their engines hold the same
weights, cache, state and buffers. So the planner of §4 sizes them, with two differences: the context is not
grown — it is `serving.max_input_tokens` where the entry states it, the native context otherwise, and it must fit
or the candidate does not; and `sequences` is the number a workload of the slot states (D-F06-47a), one where
none does. An entry without the attention fields is `CONTEXT_CACHE_UNKNOWN`, as for text.

*An engine's buffer terms apply to every slot it serves* unless the term states the slots it is for
(`R-F-M6-12`): a term written for text and counted for an embedding model over-counts, which is the safe side
(the rule of D-F06-9).

**D-F06-66 — An embedding's speed is prompt processing, as the prior table already defines it.** The figure is
`pp_tps = pp_reference_tps × reference_params_b ÷ active_b`, times the first applying `moe_pp_factor` row for a
mixture of experts — the arithmetic the knowledge base's own definitions of those two coefficients state — at
no depth. Rows are matched as D-F06-14 matches them; no row, no figure (`NO_SPEED_PRIOR`). The text slot's
estimate does not gain this figure in M6: its rankings stay byte for byte (D-F06-74).

**D-F06-67 — Speech, images and video hold their weights, their engine's buffers, and a working set the model's
entry states.** `planned = weights + buffers + working set`, on the best device, in a full placement only. The
working set is the entry's `serving.working_set`, term by term, each with its basis, kept apart in the plan as
buffers are (`MemoryPlan.working_set`):

| A term's shape | Its bytes |
|---|---|
| `gib` | that size |
| `bytes_per_pixel` | that figure × `serving.pixels`, and × `serving.frames` for `video` |

A term that cannot be sized — a per-pixel term with no `pixels`, a shape this build does not know, a field it
does not read — is `WORKING_SET_UNKNOWN`, and the candidate is kept out: the rule of D-F06-11, that a part not
understood is never planned as less. A plan that rests on a proposal term carries `WORKING_SET_IS_A_PROPOSAL`.
An entry that states no `serving` is `SERVING_NOT_STATED`: its size beyond the weights is not known, and a plan
of its file alone would be a plan for less than the engine holds.

**D-F06-68 — The other figures come from coefficients of the prior table, scaled as their definitions say.**
`R-F-M6-13` asks for five coefficients: `asr_rtf_reference`, `tts_rtf_reference`, `tts_ttfa_reference_ms`,
`img_s_reference`, `vid_s_reference`, each stated for a model of `reference_params_b` and, where the
coefficient's definition names them, `reference_pixels`, `reference_steps`, `reference_frames`. The figure is
the row's figure times each ratio the definition names — the model's active parameters over the reference, the
plan's pixels, steps and frames over theirs. That the cost is proportional to each is the knowledge base's
statement, in the coefficient's definition, as it is for `pp_reference_tps`; this crate does the
multiplication. Matching is D-F06-14's: the first row that applies, never a neighbour. The range is the row's
`low`, `value`, `high`. A ratio whose figure the entry does not state (`serving.steps` absent where the
coefficient names steps) is `PLANNING_FIELDS_MISSING`, naming the field.

**D-F06-69 — A ranking can be told what other slots already hold.** `RankRequest.reserved` lists claims of other
slots by device. Before a candidate is planned, each device's budget less its headroom is reduced by what is
reserved on it, and so is the main memory a split could use. Every candidate planned with less carries
`RESERVED_BY_OTHER_SLOTS`, saying how much and on which device; a `DOES_NOT_FIT` says how much of the shortfall
is what others hold. With nothing reserved, the ranking is byte for byte the one without `reserved`.
*Which* claims are reserved, and in what order the slots of a plan are ranked, is F09's (F09 §16); the
headroom is kept once per device, never once per slot.

**D-F06-70 — The ranking of a slot other than `text` is §4's, with the slot's own figure as its speed.**

- *Filters.* Every filter of D-F06-19 applies. Floors and caps are per slot: `R-F-M6-14` asks the intents
  policy for `intents[].slots.<slot> { speed_floor?, speed_cap?, task? }`, each in the slot's own unit. A slot
  the policy states nothing for has no floor and no cap; the ranking carries `SLOT_POLICY_NOT_STATED` once, so
  the plan says that the intent's numbers were not stated for it.
- *The speed term* is the figure turned so that more is better: `emb_tps` as it is; for a figure where less is
  better, its reciprocal — images per second, seconds of audio per second of work. In a weighted geometric
  mean only the ratio between two candidates counts (D-F06-23), so the turn changes no order but the one it
  must.
- *Quality* is the score for the slot's `task` where the policy names one, by D-F06-45's reading; without a
  task, D-F06-23 and D-F06-24 apply as for text without one. A score is read as higher-is-better; the
  knowledge base is asked to state its quality rows that way for every slot (`R-F-M6-15`).
- *Weights* are the intent's: a preference between speed and quality is the person's, whatever the slot.

**D-F06-71 — A benchmark of each slot asks Fire's endpoint as a client would, and every figure says what it
rests on.** The rules of D-F06-33 to D-F06-35 and D-F06-39 hold for every test kind: the run's listener and
key, warm-ups not recorded, the middle of the repetitions and its spread, no word of a prompt or an answer
kept, a figure absent with its reason rather than guessed. Each request is built from the profile: its prompt
file and its clips, and a `request` block of route-specific members (`R-F-M6-16`) copied in as the release
states them, so no member of any engine is in the code.

| Test | Route | What is sent | The figure |
|---|---|---|---|
| `emb_tps` | `embeddings`; `rerank` | the prompt file's paragraphs as `input`; for rerank, the first as the query and the rest as the documents | the engine's own prompt-token count over the time from the request written to the answer's last byte; no count, no figure (`NO_USAGE`) |
| `asr_rtf` | `audio_transcriptions` | a form: `model`, the profile's clip as `file` | that time over the clip's length in seconds as the release states it (`R-F-M6-17`); no length stated, no figure (`NO_DURATION`) |
| `tts_rtf` | `audio_speech` | the prompt file's first paragraph as `input`, `response_format: "wav"` | that time over the answer's length in seconds, read from its WAV header — sample count over rate, the format's own arithmetic; an answer that is not WAV: `NO_DURATION` |
| `tts_ttfa_ms` | `audio_speech`, streamed where the profile's `request` says so | the same | the time to the answer's first byte |
| `img_s` | `images_generations` | the prompt file's first paragraph as `prompt`, `n: 1` | the time to the answer's last byte |
| `vid_s` | `videos` | the same, as a job | from the submit to the job's `done`, read on the job document through the endpoint (F11, D-F11-47) |
| `load` | — | — | the start's `LoadReport.load_ms`, as for text |

A request of a test is bounded in time (D-F06-39): `Limits.total` for every kind but `vid_s`, whose job is
bounded by `Limits.total_job` (one hour) — a video on a slow machine takes longer than any request, and the
bound is there so that a benchmark ends whatever the engine does. A test cut by its bound is `CUT`, as for text.
A run's realtime slot is measured for `load` only (`TEST_NOT_BUILT` for the rest): the knowledge base has no
test kind for a session, and a WebSocket client would be code the benchmark alone uses (Q-F06-12).

**D-F06-72 — Calibration and the observed memory, per figure.** A speed entry of `machine/calibration.json` has
`metric` — absent reads as `tg`, so a file written without it reads as a calibration of text. Its ratio is always
of a speed in the better direction: measured over estimated for a figure where more is better, estimated over
measured for one where less is. The estimator applies it to each end of the range, at the level `calibrated`, with
the note `SPEED_CALIBRATED`, as D-F06-37 does for text. A slot's **working set** is observed as the engine's
buffers are (D-F06-37): private memory after the start, less the weights, the buffers and the published working-set
terms, taken only where the plan placed everything in main memory and the counter states private memory; the
largest observation replaces the proposal terms as one `observed` term for that engine, backend and model.

**D-F06-73 — A tuning of any slot optimises its slot's figure, in its direction.** `Tuning.metric` is the slot's
first test of the table of D-F06-64 (`emb_tps`, `asr_rtf`, `tts_rtf`, `img_s`, `vid_s`; `tg` for text). "Better",
the base value and the stop rule's gain are read through `TestKind::higher_is_better()`. Everything else is as
D-F06-38 and D-F06-41 say: the knobs are the engine's tuning article's, the box is the article's or the policy's, a
busy machine's figure is never kept.

**D-F06-74 — What does not move, and how that is proven.** A request for `text` with nothing reserved is ranked
byte for byte as without this section: `rankings_unchanged` runs unchanged. Every release without the keys of
`R-F-M6-11` … `R-F-M6-14` ranks every other slot to `SERVING_NOT_STATED`, `NO_SPEED_PRIOR` or
`CONTEXT_CACHE_UNKNOWN` with its memory plan where one could be made — said, never guessed.

New reason codes (§6):

| Code | Meaning | On |
|---|---|---|
| `SERVING_NOT_STATED` | the model's entry states no `serving` block, which its slot needs | filtered |
| `WORKING_SET_UNKNOWN` | a working-set term cannot be sized, or cannot be read | filtered |
| `WORKING_SET_IS_A_PROPOSAL` | part of the working set the plan sets aside has no measurement behind it | note |
| `RESERVED_BY_OTHER_SLOTS` | the budget this candidate was planned against was reduced by what other slots of the plan hold | note |
| `SLOT_POLICY_NOT_STATED` | the intents policy states no floor, cap or task for this slot | ranking |

Group B's (§18.1):

| Code | Meaning | On |
|---|---|---|
| `OVERHEAD_ROW_UNUSABLE` | the fixed cost per token of the row named was not laid on: its `max_share` is not above nought and below one, it states no reference size, or its range is not usable (D-F06-92) | note |
| `RUNS_ON_PROCESSOR` | the engine's build runs on the processor, so the model is planned in main memory with the processor's margin and prior though the best device is another (D-F06-95) | note |

### 16.3 Per operating system

Nothing differs: the arithmetic is the same on every system and architecture, and what differs is which facts
the probe answered. **Not yet run on real hardware** (each waits for a test machine of its kind): every figure
of a slot other than `text` on a card — no prior row exists to be measured against yet, and the first measured
rows on a card are what will replace the proposals; a speech, an image and a video engine on a Mac; video at all
on a machine with a processor only, where a processor makes no video in a test's time.

### 16.4 Acceptance criteria (M6)

- **A-F06-40** An embedding model with full attention groups is planned at its `max_input_tokens`, not grown;
  at one token above what fits it is `DOES_NOT_FIT`; its estimate is the `pp_reference_tps` row scaled by
  active parameters, and a mixture of experts takes the factor row.
- **A-F06-41** A speech, an image and a video model are planned as weights, buffers and working set, each term
  named with its basis; a per-pixel term is multiplied by pixels (and frames); a term of an unknown shape is
  `WORKING_SET_UNKNOWN`; an entry without `serving` is `SERVING_NOT_STATED`.
- **A-F06-42** Each of the five coefficients of D-F06-68 gives the row's figure times exactly the ratios its
  definition names; a missing ratio's field is `PLANNING_FIELDS_MISSING` naming it; the first applying row is
  taken and none is borrowed.
- **A-F06-43** With `reserved` stated, every device's budget is reduced by it, every candidate carries
  `RESERVED_BY_OTHER_SLOTS`, a candidate that fitted by less than the reservation is `DOES_NOT_FIT` naming it;
  with nothing reserved, `rankings_unchanged` is green.
- **A-F06-44** For a lower-is-better figure, a faster candidate (smaller figure) has the larger speed term; a
  floor in the slot's own unit keeps out a slower one; a slot the policy names nothing for carries
  `SLOT_POLICY_NOT_STATED`.
- **A-F06-45** Through the stand-in engine behind the real endpoint: one record per test kind of the table of
  D-F06-71, each figure from the stated source — the engine's count, the release's clip length, the WAV
  header, the job's `done`; no usage, no length, an answer that is not WAV each leave the figure absent with
  its reason; a video job past `total_job` is `CUT`.
- **A-F06-46** A calibration file without `metric` reads as `tg`; a lower-is-better figure measured faster than
  estimated gives a ratio above one, and the next estimate is faster by it; a working set observed in main
  memory replaces the proposal terms and names its source.
- **A-F06-47** A tuning of an image engine keeps the configuration with the smallest `img_s` measured on a
  machine that met the requirement, and the stop rule stops on a gain measured in that direction.

### 16.5 Open questions (M6)

| # | Question | Default applied |
|---|---|---|
| **Q-F06-11** | Is cost proportional to parameters, pixels, steps and frames for every engine of a slot? | It is the knowledge base's statement, in each coefficient's definition, and calibration corrects it per machine. A law that is not proportional is a new coefficient, not a change here. |
| **Q-F06-12** | How is a realtime session measured? | Its load only, in M6; the rest is `TEST_NOT_BUILT` until the knowledge base has a test kind for a session (time to the first audio of an answer) and the benchmark a WebSocket client. |
| **Q-F06-13** | May a model of another slot be split between a card and main memory? | Not in M6 (D-F06-64). An engine that keeps part of an image or video model off the card does it its own way, and planning that way is a statement the knowledge base would have to make first. |

### 16.6 What the knowledge base must supply (numbered across M6)

- `R-F-M6-11` A model entry of a slot other than `text` gains `serving`: `max_input_tokens` (embeddings,
  rerank), `pixels`, `frames`, `steps` (image, video — the size and steps planned and benchmarked by default),
  and `working_set[]` with the shapes `gib` and `bytes_per_pixel`, each term with `basis` and, for a proposal, a
  note, as the engine's `buffers` are.
- `R-F-M6-12` An engine's `buffers` term may state `slots`, the slots it is for; absent, every slot the engine
  serves.
- `R-F-M6-13` The prior table gains `asr_rtf_reference`, `tts_rtf_reference`, `tts_ttfa_reference_ms`,
  `img_s_reference`, `vid_s_reference`, each with its reference fields and a definition that says which ratios
  scale it; rows for the processor at least, marked `proposal` until measured.
- `R-F-M6-14` The intents policy gains, per intent, `slots.<slot> { speed_floor?, speed_cap?, task? }`, each in
  the slot's own unit and direction.
- `R-F-M6-15` Quality rows of every slot are stated so that a higher score is better (an accuracy rather than an
  error rate), and the validator refuses a metric that is not.
- `R-F-M6-16` A benchmark profile per slot (`bench/profiles/<slot>-default.yaml`), with a `request` block of
  route-specific members the test sends as they are; `emb_tps` stated as covering the rerank route.
- `R-F-M6-17` A pin of kind `bench-input` that is a recording or an image states its length in seconds or its
  size in pixels.

### 16.7 The estimator of every slot

Built in `fire-estimate` (`slot.rs`, `memory.rs`, `speed.rs`, `rank.rs`, `budget.rs`), with the readers of
the two members F01's D-F01-46 leaves to this spec. Decided beyond §16.2:

**D-F06-75 — What scales a coefficient's figure is the references its row states.** The knowledge base's
schema requires of each of the six coefficients exactly the references its definition names and refuses the
others (its D-K07-23), so a row says what it is scaled by: `reference_params_b` by the model's active
parameters, `reference_pixels` by `serving.pixels` (else its width times its height), `reference_steps` by
`serving.steps`, `reference_frames` by `serving.frames`. No table of coefficients and ratios is in the code.
A row without `reference_params_b`, which every one of the six requires, cannot be scaled and is
`NO_SPEED_PRIOR`; the nearest row is not borrowed. A time grows with each ratio, a rate shrinks with it
(`TestKind::higher_is_better`).

**D-F06-76 — F01's D-F01-46 carried out: a plan's text members and a candidate's generation speed are
optional.** `MemoryPlan.context`, `context_native`, `layers`, `layers_on_best_device` and
`RankedCandidate.speed` are absent where the slot has no such figure; a plan of `text` writes every one of
them, so `rankings_unchanged` and every golden document read byte for byte. A model of `stt`,
`tts`, `image` or `video` states no context and no sequences, its layers where its entry states an
architecture, and `split: false` among its facts; an embedding or rerank model states its fixed context.
`RankedCandidate::to_estimate` gives `plan.json` the slot's figure (`emb_tps`, `asr_rtf`, … with
`<metric>_mid`, and `tts_ttfa_ms` beside speech); `SlotEstimate::to_estimate` the same for any caller.

**D-F06-77 — A model's parts are part of its weights.** The catalog joins each part of a file (the
knowledge base's `parts`, its R-K07-4) with its pin's size (`CatalogArtifact.parts`); the memory planned is the
main file and every part. A part the release has no pin for is `SIZE_UNKNOWN`, naming it, and the catalog
reports `PIN_MISSING`. `Candidate.weights_bytes` is the main file's size, as a download states it.

**D-F06-78 — The workload and the task of a slot other than `text`.** A ranking's default workload is the
one marked `default` whose `slot` is the slot ranked (absent: `text`), so a text ranking of a release with
one text default does not move. The task is the request's, else the intent's `slots.<slot>.task`, else the
workload's under an intent that ranks by quality for the task; the order is text's (D-F06-23, D-F06-24,
D-F06-46). A score is read as the knowledge base states it: its `metric_kinds` say how a published error
rate became the score the row already holds (`complement_of_100`), so nothing is turned here.

**D-F06-79 — `profile.thread_options` (the knowledge base's R-K07-9, its D-K07-37).** Beside
`profile.physical_core_options`, a tuning article may name `profile.thread_options`: the plan's own value of
the knob's parameter less one where that leaves at least one; then each count of
`profile.physical_core_options`; then the logical processors where they exceed every physical count — whole
numbers, each once, in that order. On a machine with four cores of one kind, planned at four, that is
`[3, 4]`: the plan's own value stays the base, and three is tried first. Built in `fire-agent` (`real.rs`,
`thread_options`), where the other computed list is.

**D-F06-80 — A buffer term that names its slots is counted for those slots only (`R-F-M6-12`).** Typed by F01
(`BufferTerm.slots`); `buffers::size` counts a term only where the plan's slot is among them, and a term
that names none for every slot. So llama.cpp's `embedding_scratch`, written for `embeddings` and `rerank`, moves no
text plan.

**D-F06-81 — A file of another slot with no quantisation label is not held to the intent's floors.** The floors
are read against the ladder of quantisation labels of the files a text engine loads; a whisper file or a diffusion
checkpoint states none, and `QUANT_FLOOR_UNRESOLVED` would keep every one of them out. A file of a slot other than
`text` that states no label is not judged against a floor; one that states a label is, as a text file is.

**D-F06-82 — A model that holds a working set is planned for one request at a time.** Its working set is sized
for one image, clip or answer (D-F06-67), so its plan states one sequence (`MemoryPlan.sequences`), which the
instance is registered with. `ServeFacts::applied` asks an engine to be told the sequences only together with a
context, whose cache they share: a plan with no context has none, and how such an engine takes one request at a
time is its definition's. A text plan always states its context, so what it applies does not move.

- **A-F06-48** `profile.thread_options` on four cores of one kind planned at four is `[3, 4]`; on six fast
  and ten cores with sixteen logical processors planned at six, `[5, 6, 10, 16]`; nothing below one.
- **A-F06-49** A model whose file has a codec as a part plans both; a part without a pin is `SIZE_UNKNOWN`.
- **A-F06-50** A term of `embeddings` is counted for an embedding model and not for a speech model of the same
  engine; a speech file with no label is ranked under a floor that keeps out a text file with none.

*Tests:* `fire-estimate/tests/slots.rs` (A-F06-40 … A-F06-44, the estimator's half of A-F06-46, A-F06-49),
over release `edge-117` with the M6 keys added in memory; `fire-agent` `real.rs` `thread_tests` (A-F06-48);
`rankings_unchanged` unchanged and green. The benchmark of each test kind, and the observation of a slot's
figure and working set by a benchmark, are §16.8's.

### 16.8 The benchmark of every test kind, its calibration and its tuning

The benchmark of each test kind and the benchmark's half of the calibration and the tuning, over the router's
routes, bodies and jobs (F11 §11.14 … §11.16) and the knowledge base's profiles, clips and priors. What
D-F06-71 … D-F06-73 leave to the code:

**D-F06-83 — A test is sent on its kind's public route, with the public shape's members, then the release's.**
The route is the endpoint's own (F11's table, `Route::paths`), never an engine's: `emb_tps` on `embeddings`, or on
`rerank` when the profile's slot is `rerank`; `asr_rtf` on `audio_transcriptions`, a form; `tts_rtf` and
`tts_ttfa_ms` on `audio_speech`; `img_s` on `images_generations`; `vid_s` on `videos`, a job (D-F06-86). Fire
writes `model` and the input members of the public shape — `input`, the prompt file's paragraphs for an embedding
and its first paragraph for speech; `query`, the first paragraph, and `documents`, the rest, for a rerank; `prompt`,
the first paragraph, for an image and a video; `file`, the clip, for a transcription — then the profile's
`request` and the model entry's `serving.request`, member by member as the release states them (a form takes each
as a field: a string as it is, any other value as its JSON text). A member of the release that names one Fire
writes is not applied: what is measured is the run's model on the profile's input. A test of a kind outside the
slot's column of D-F06-64 is `TEST_NOT_BUILT`, as is every test of `realtime` but `load`.

**D-F06-84 — An image and a video are asked at the size they were planned at.** Where the entry's `serving`
states `width` and `height`, the test sends `size` as `"<width>x<height>"` — the public shape's member, and the
size whose `pixels` the plan's working set and figure were scaled by (D-F06-67, D-F06-75). Where it states no
size, none is sent and the engine's own is measured.

**D-F06-85 — Each figure, timed at the client to the microsecond.** A sample gains `answer_us`, from the request
written to the answer's last byte, and for speech `audio_us`, the answer's length read from its WAV header
(sample frames over rate, the format's own arithmetic); a test record gains `clip_ms`, the clip's length as its
pin states it (`media.seconds`). A short answer from a fast engine is still a time, and nothing is rounded to
nought. The figures, each the middle of the repetitions with its spread:

| Test | Field | Figure | Absent |
|---|---|---|---|
| `emb_tps` | `tps` | the engine's prompt-token count (the endpoint's timing of the request, `usage.prompt_tokens`) over `answer_us` | `NO_USAGE` |
| `asr_rtf` | `value` | `answer_us` over `clip_ms` | `NO_DURATION` (no length stated) |
| `tts_rtf` | `value` | `answer_us` over `audio_us` | `NO_DURATION` (not WAV, or no sample) |
| `tts_ttfa_ms` | `ms` | `first_byte_ms` | — |
| `img_s`, `vid_s` | `value` | `answer_us` in seconds | — |

A test whose input the release does not give — a transcription with no clip, a test of text with no prompt — sends
nothing and is `NO_INPUT` (a code of `Absent`). `REQUEST_FAILED` and `CUT` are as for text.

**D-F06-86 — A video is a job, read through the endpoint.** The test submits `POST /v1/videos`, reads the job's
`id`, and reads `GET /v1/videos/{id}` until its `status` is `done` — the figure is from the submit written to the
answer that says so — or `failed` or `cancelled` (`REQUEST_FAILED`). It looks again after a pause of a twentieth of
the time so far, at least 50 ms and at most 5 s, so the figure is at most a twentieth late. The output is never
fetched, and every job the test made is deleted once read (`DELETE`), so no output of a benchmark stays on disk. A
job still running at `Limits.total_job` (one hour) is deleted and `CUT`. Repetitions and warm-ups are the
profile's, as for every kind.

**D-F06-87 — A profile's clip is a file the release ships.** The first id of `inputs.clips` is read from the
verified release's bundle by its pin's `kb_file` and checked against the pin (bytes and SHA-256), with its length
from `media.seconds`; it is never downloaded. The knowledge base ships every benchmark input in its bundle (its
D-K07-29), so no clip is a download of the plan; *amends F09's D-F09-98*, whose last sentence asked for that. A
clip the release pins without shipping, or that is not what its pin names, is `NO_INPUT`; a pin that only an
address names would be a download of the plan, and is owed with the first one.

**D-F06-88 — The calibration observes the slot's own figure (the benchmark's half of D-F06-72).** For `text`,
generation (`tg`), as D-F06-37 says. For another slot, the figure of the plan's `SlotEstimate.metric` in the
record, against the estimate's middle — the prior's own, or the calibrated one undone by the ratio it was
calibrated with — keyed by the metric, the engine, the backend and the devices of the estimate's basis. The ratio
is always of a speed in the better direction: measured over prior where more is better, prior over measured where
less is. `SpeedObservation.measured_tps` and `prior_tps` hold the figure in the metric's unit (tokens per second
for `tg`): the file's shape is kept.

**D-F06-89 — The observed working set, and buffers that cannot then be told apart.** For a plan with a working set,
held whole in main memory with a counter of private memory: private memory after the start, less the weights, the
engine's buffers as the plan counted them (every term, or the calibration's figure where it replaced the
proposals), and the published working-set terms, is one observation of the working set, kept as the largest per
engine, backend and model (`working_sets`). The buffers half is not observed for such a plan (`HOLDS_WORKING_SET`):
one remainder is not split into two. A plan with no working set observes buffers as D-F06-37 says and no working
set (`NO_WORKING_SET`). Below the plan: `BELOW_PLAN`, as for buffers.

**D-F06-90 — A tuning optimises its slot's figure in its direction.** `fire_bench::Plan.metric` is the slot's
first test of D-F06-64 (`tg` for text); `Tuning.metric` and `unit` are its word and unit; the best, the base the
best must beat, and the stop rule's gain are read through `TestKind::higher_is_better` — the gain of a figure where
less is better is `(best − value) ÷ best`. A trial measures the slot's own profile through the endpoint; its
figure is `fire_bench::figure(record, metric)`.

- **A-F06-51** (D-F06-83, D-F06-84, D-F06-87) The bodies: an embedding of the prompt's paragraphs, a rerank's query
  and documents, a transcription's form with the clip and the release's fields, speech's `input`, an image's
  `prompt` and `size`, each with the release's members and none of them replacing Fire's; a clip read from the
  bundle, one not shipped or not matching its pin `NO_INPUT`.
- **A-F06-52** (D-F06-89) A held plan in main memory observes its working set and not its buffers; a text plan its
  buffers and no working set; below the plan, `BELOW_PLAN`.
- A-F06-45, A-F06-46 and A-F06-47 are the rest, as §16.4 states them.

**In the code.** `fire-bench`: `kinds.rs` (the bodies, the routes, the WAV length, the job), `client.rs`
(`answer_us`, a kept head of the answer, `Limits.total_job`), `record.rs` (`values`: each kind's figure per
repetition), `calibrate.rs` (`figure`, the slot's metric, `observe_working_set`), `tune.rs` (`Plan.metric`, the
direction); `fire-net` has `DELETE` for a job. The clip is read and checked against its pin by the run
(`fire-cli` `setup/bench.rs`, `clip_of`), with the profile's `request` and the entry's `serving.request` and size
(`fed`). The stand-in engine states no `usage` for an embedding under `--no-usage`, and answers speech with a
thousand samples (a sixteenth of a second), longer than the least a proof of speech asks.

*Tests:* A-F06-45 is `fire-bench/tests/kinds.rs` (`every_test_kind_is_measured_through_the_endpoint_from_its_own_source`,
`without_its_source_a_figure_is_absent_with_its_reason`, `a_video_job_past_its_bound_is_cut_and_deleted`), through
the real router and server, the stand-in engine behind them and a job store; A-F06-51 is `kinds.rs`'s unit tests
(`each_kind_is_asked_on_its_route_with_the_public_members_then_the_releases`,
`a_test_without_its_input_sends_nothing_and_says_so`, `a_wav_answer_is_as_long_as_its_frames_over_its_rate`); the
benchmark's half of A-F06-46 and A-F06-52 are `tests/calibration.rs`
(`a_figure_where_less_is_better_is_calibrated_in_its_direction`,
`a_model_that_holds_a_working_set_observes_it_and_not_its_buffers`); A-F06-47 is `tests/tuning.rs`
(`an_image_engine_keeps_the_fastest_image_and_stops_on_a_gain_in_that_direction`). A row's `engines_beside`,
how many of the run's other instances were ready while it was measured, is F09's A-F09-59 (D-F09-130).

*Not yet run on real hardware:* every figure of a real engine of another slot beyond the processor — the path
test measures llama.cpp's embeddings and speech, whisper.cpp and stable-diffusion.cpp on a processor; a card's, a
Mac's and a video engine's wait for a test machine.

## 17. M7 — a row's coefficients (F18's `AR-F06-40`)

**D-F06-91 — The record's row states what it implies for the priors** (F18 D-F18-45, the knowledge base's
`KR-80`). `fire_estimate::coefficients` runs D-F06-15's division backwards for one row: the measured `tg` at
depth 0 times the plan's bytes per token gives the bandwidth achieved in the pool the weights sat in, and the
measured `pp` at depth 0 scaled by active over reference parameters gives the prompt speed at the reference size
of the `pp_reference_tps` row that applies. The rows that apply are found as the estimator finds them (backend,
pool, `when` over the machine's facts, the table's order) and named in `coefficients.priors`, so that the
knowledge base pools rows by the prior they are of and never evaluates a predicate itself. A split over two
devices and a mixture of experts state no bandwidth: one row cannot tell the two sides, or the factor and the
bandwidth, apart. `fire_estimate::ESTIMATOR_VERSION` is 1 and is written in the coefficients and in
`estimate_at_time.estimator_version`; it rises when this arithmetic changes, and the knowledge base pools only the
version its policy names (`stats.estimator_version`, its D-K09-4). F18 D-F18-51: `POST /fire/v1/benchmarks` waits
for a standalone benchmark command, which this spec does not define yet.

- **A-F06-53** (D-F06-91) F18's A-F18-19.

## 18. The knowledge base's requests (K11 to K14) — the estimate, the ranking and tuning

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. §18.1 is group B, independent of
the recipe engine; §18.2 is group D, outlined; §18.3 is the candidates tier's part of group C.

### 18.1 Group B — data that cannot mislead

**D-F06-92 — A fixed cost per token, as a correction around the size the priors were derived at**
(`R-K14-4`; amends D-F06-15, which said the table has no coefficient for it). `PriorCoefficient` gains
`token_overhead_ms`, and a row of it states `reference_gb` and `max_share` (the knowledge base's D-K14-15).
For a model held whole in one pool, with the first such row that applies:

```text
t_token = A / B + c × (1 − A / A_ref)
A      the bytes one token reads (D-F06-15)          A_ref = reference_gb × 10⁹
B      the achieved bandwidth, as in D-F06-15
c      min(the row's value, max_share × A_ref / B), in seconds
```

At the reference size the estimate is D-F06-15's; below it a token costs more than its bytes, above it less.
Because `max_share` is below one, `t_token` stays above nought at any size. The range takes the widest of the
coefficient's two ends: the slow end of the speed is the larger `t_token` of `low` and `high`, the fast end the
smaller. A split between a card and system memory is estimated by D-F06-15 alone, and so is every candidate when no
row applies. A row whose `max_share` is not above nought and below one is not applied, with the note
`OVERHEAD_ROW_UNUSABLE` naming it. `SpeedBasis` says which row gave `c` and what `c` was. *Order:* Fire reads the
word first; the knowledge base's row follows (its D-K14-16), because the list is closed and a word Fire does not
know would make the whole table unreadable.

**D-F06-93 — An estimate says what its prior rests on, and never shows an address for it** (`R-K14-1`). Where
the prior behind a `SpeedBasis` carries `source_refs` (F03 D-F03-48), the basis carries each reference's
`kind` with the row's `rows`. For `open-community-data` the plan says "derived from open community
measurements" and the count of rows (F13 D-F13-98); a kind this build has no sentence for adds none. A
reference is never turned into an address, in the plan, the page, the terminal or a log.

**D-F06-94 — How full a plan is, by the release's thresholds** (`R-K14-6`). Per device of a memory plan:
planned bytes over usable bytes, and the first entry of the policy's `thresholds.fill_labels` — an ordered
list of `{ id, below }`, the last without `below` — that the share is below. The plan carries the share and
the entry's `id`; the words a person reads are the page's and the terminal's. A release that states no
`fill_labels` gives a share and no label. The label changes no ranking: usable memory is already what is left
after the class rule's and the policy's margins.

**D-F06-95 — A candidate whose build runs on the processor is planned in system memory, whatever the best device
is** (`R-K14-7`). A candidate's backend is its engine's selected install variant's (F09 D-F09-70). When that is
`cpu`, the weights, the cache and the buffers are placed in system memory, the headroom is the processor's
(`processor_gib`), the prior is the processor's, and the plan says the model runs on the processor — also on a
machine whose class rules chose a card, where it would otherwise be placed on a card it never uses.

**D-F06-99 — A known issue may be about one file on one engine** (`R-K11-11`). A build's `issues`
(`[{ engine, fix }]`, F01 §7.2) names the fix article for a file that engine's pinned build cannot read. The filter
of D-F06-19 keeps out the candidate of that file **with that engine** when the fix applies to the machine
(`KNOWN_ISSUE`) or is not in the release (`KNOWN_ISSUE_UNRESOLVED`); the same file with another engine, and the
model's other files, are untouched. A model's own `known_issues` is as D-F06-19 reads it: about the model, whatever
runs it.

*In the code.* Four readings the decisions above leave open:

- **D-F06-92.** The range: the slow end is the larger time of the row's `low` and `high` at the low bandwidth,
  the fast end the smaller at the high bandwidth, and the middle the row's `value` at the middle bandwidth; the
  cap is worked out at each end's own bandwidth. A row whose `max_share` or `reference_gb` is not usable is
  `OVERHEAD_ROW_UNUSABLE` on the candidate; one whose low, value and high are not positive and in order is left
  out when the inputs are gathered and said once as the ranking's `PRIOR_UNREADABLE`, as every prior is.
  `SpeedBasis.overhead` states the row, the cost laid on the middle figure in milliseconds, whether the cap
  decided it, and the reference size. `ESTIMATOR_VERSION` is 1: the coefficients a benchmark's row states
  (D-F06-91) are worked out by D-F06-91's arithmetic, with the fixed cost not taken out of them, so the
  knowledge base pools them with every other row of version 1.
- **D-F06-93.** `SpeedBasis.rests_on` holds one entry per kind each row names — the bandwidth row, the
  mixture-of-experts row and the fixed-cost row — with that row's `rows`. The terminal says "derived from open
  community measurements, N rows" in place of "worked out from N published measurements" where the bandwidth row
  names that kind, and names any other such row after it.
- **D-F06-94.** "Planned bytes" is everything held on the device: this plan's and what the slots planned before
  it hold there (D-F06-69), that is the usable bytes less what is to spare — the share says how full the device
  is, which is what the label is for. `DeviceMemory.fill` carries `{ share, label }`; a device with no usable
  memory has none. `MemoryPlan` and `DeviceMemory` are not `Eq`, for the share.
- **D-F06-95.** The processor's path is the class rules' own answer for their fallback device: the plan, the
  margin and the prior are the ones a person pinning the processor gets (F09, D-F09-110), worked out beside the
  best device's whenever the best device is another. A ranked candidate carries the note `RUNS_ON_PROCESSOR`
  first among its notes.

- **A-F06-54** (D-F06-92) At the reference size the estimate is D-F06-15's to the last digit; a file of half
  the size is slower than its bytes alone and one of twice the size faster, each by the stated arithmetic; on
  a fast card the cap decides `c`; with no row, with a split plan and with an unusable row the estimate is
  D-F06-15's.
- **A-F06-55** (D-F06-93, D-F06-94) A prior with a neutral reference gives the basis its kind and rows and no
  address anywhere in the plan's document; a plan at 65, 80 and 95 per cent of a device carries the three
  labels of a policy that states them, and none with a policy that does not.
- **A-F06-56** (D-F06-95) On a profile whose best device is a card, a candidate whose variant states `cpu` is
  placed in system memory with the processor's prior and headroom; one whose variant states the card's
  backend is placed on the card.
- **A-F06-57** (D-F06-99) A file's issue with one engine keeps that pair out and leaves the file's other
  engine and the model's other files in the ranking.
- Every figure is arithmetic over priors nobody here measured; what a machine would prove is the knowledge
  base's rows, not this code.

### 18.2 Group D — outlined

**D-F06-96 — A fit rule an engine states** (`R-K11-4`). An engine article may state that its build reads
routed experts from the model's file as it runs. For a candidate with that engine, what must fit in memory is
the dense part, the cache, the buffers and the least expert cache the article states; the experts' bytes
count against the model store's volume instead, and the speed estimate is bounded by that volume's measured
read speed (F02's disk measurement), so a plan that fits this way says how slow it will be. It needs the
expert bytes of a build from the knowledge base, and is taken with expert offload (§2).

**D-F06-97 — A knob the plan has no fact for; a row says its knobs** (`R-K11-12`, `R-K11-14`). A tuning knob
is a parameter of the serve recipe (D-F06-41). One whose parameter is answered by a default — a cache's
number type, a batch size, a drafting mode — has the default as its base value, where D-F06-41 leaves it out
as `NO_PLAN_VALUE`; a knob may state the plan fact its value must not exceed. A result row carries every knob
that was not at its base value, by name and value (`conditions.knobs`, a member the knowledge base's row
schema must state first), so a speed measured with a knob changed is never read as a plain one. Nothing here
knows what any knob does.

### 18.3 Group C — a tier candidate's memory and speed

A "tier candidate" is a line of the unverified tier (F03 §12.4); each of its builds, with each engine that loads
it, is a candidate of a ranking like any other, and is judged by the same filters in the same order. What differs
is what it is judged **from**.

**D-F06-98 — A tier candidate is estimated from what it states** (`R-K13-5`). Every estimate of one carries
the note `NOT_YET_TESTED`, which says what is known — the file, its size and its digest from the hub at a
commit — and what is not: that the engine loads it, its chat template, tool calling, its quality.

*With `like`* (the knowledge base's D-K13-10: its base, or itself, is a curated entry's repository). The
candidate is planned as that entry with other files: its layers, its parameter split, its context and its
family, so the cache, the state and the mixture-of-experts factors apply as they do to the entry. Its own
are: the files and their sizes, the labels of their builds, its licence, whether it is gated. **Not taken
from the entry:** its quality rows, its intent hints and its capabilities — a conversion or a fine-tune was
measured by nobody, so it has no score (`QUALITY_UNKNOWN`), no hint, and does not state that it calls tools
(`TOOLS_REQUIRED` under a workload that needs them). The entry's known issues are kept: they are about the
architecture.

*Without `like`.* What the line states is a size in bytes per build, a label, and — nearly always — a
parameter count, a native context and the architecture name its file declares. It states no layers, so:

- **Memory** is the weights exactly, from the build's `bytes`, and the engine's buffers that are a fixed
  size. The cache of the context, the fixed state and every buffer term that needs the model's layers or
  vocabulary are **not counted**, and the plan says so with the note `CONTEXT_CACHE_NOT_COUNTED`, naming what
  was left out. The plan is made at the working context — the intent's minimum, or the workload's where
  that is larger — and never above it; a line whose native context is shorter is kept out as a curated
  entry is. The placement is whole on the best device or nothing: a split needs layers. `layers` and
  `layers_on_best_device` are absent from such a plan, never nought.
- **Speed** is that of a dense model: every weight is read for a token, so the bytes a token reads are the
  build's bytes, over the bandwidth the prior table gives for the device (D-F06-15). Where the line states no
  parameter count the time to the first token is not estimated.
- **The size class**, which the intent's quantisation floors are keyed by, is the class of the curated dense
  text entry nearest in parameter count, by the ratio of the two counts; the note `SIZE_CLASS_ASSUMED` names
  that entry and both counts. A line with no parameter count, or a release with no such entry, cannot be
  judged against a floor and is kept out with `PLANNING_FIELDS_MISSING`.
- **The engines** that load a build are the engines of the release whose article lists the build's `format`
  among its `formats`, serves the slot, and declares a `serve` recipe. With `like`, they are the engines the
  entry's builds of that format name.

When the tier carries `arch` (reserved in the knowledge base's schema), a line with it is
planned from it as a curated entry is from its `architecture`, and the two notes fall away.

**D-F06-100 — The two tiers are never ordered against each other.** A ranking orders its curated candidates
first, as it does without the tier, and then its tier candidates among themselves by the same rule. Every
curated candidate stands before every tier candidate, whatever their scores (F09 D-F09-142). A tier
candidate is judged at all only where the ranking was asked for it: the request names its model, or the
caller said that untested models are to be shown.

**D-F06-101 — What a tier candidate without layers cannot be served by, said before it is asked.** A recipe that
reads `plan.layers_on_device` has no value to read from such a plan, and is refused with `PARAM_UNRESOLVED`, so the
plan lists no action (F09 D-F09-44). That is the case for `engine.llama-cpp/serve`: its `gpu_layers` reads the
fact, and the two service definitions that name the parameter do so in one argument, under `if: split` — the one
placement such a candidate is never given. Asked of the knowledge base as `KR-FCAND-1`, its answer (its
`DECISIONS.md` K-52, its request `R-K13-9`) is that the tier cannot carry a layer count from what its generator may
ask of the hub, and that a default on a parameter read from the plan is a shape its schema refuses and Fire's
binder never consults. So the rule is Fire's: **a parameter named only in a conditional argument that is not taken
is not used, and is not refused for having no value.** That is the recipe engine's rule to change (spec F04,
`AR-F04-FCAND-1`), and it makes every candidate servable in a whole placement with the tier as it is. A split of
one stays out of reach until its layer count is known. Until the rule changes, a candidate without `like` is
planned, estimated and shown, and cannot be installed through that recipe; the review says which parameter stands
in the way.

| Code | Kind | Meaning |
|---|---|---|
| `NOT_YET_TESTED` | note | nobody here has run this file; what is known and what is not |
| `CONTEXT_CACHE_NOT_COUNTED` | note | the file states no layers: the plan holds its weights and the engine's fixed buffers, and not the context's cache |
| `SIZE_CLASS_ASSUMED` | note | the size class is that of the curated entry nearest in parameter count |

- **A-F06-58** (D-F06-98, D-F06-100) Over a published release and a tier of the test, on a recorded
  machine: a candidate with `like` has the memory plan of its entry at the same file size, to the byte, and
  no quality, hint or capability of it; one without is planned at the working context with its bytes and
  the fixed buffers, carries the three notes, and fits or does not by that sum; its speed is the dense
  estimate of its bytes; a line with no parameter count is kept out; with the tier in the ranking every
  curated candidate keeps its place and stands before every tier candidate; with no request for it no tier
  candidate is judged, and the ranking is byte for byte the one without the tier.
- **A-F06-59** (D-F06-101) A serve recipe that reads `plan.layers_on_device` refuses a plan of a candidate
  without `like` with `PARAM_UNRESOLVED` naming the parameter; one whose parameter has a default resolves.
- D-F06-98 and D-F06-100 are `fire-estimate`'s `untested.rs` and the ranking's two passes. **Not proven
  here:** that any of these estimates is near what a machine does. They are arithmetic over a file nobody
  loaded; a candidate's first recorded run (F18 D-F18-54) is what says.

## 19. Candidates that are folders — their label and their memory

The knowledge base's spec K17 (rule A decided, about 28,000 folder lines) makes folders candidates of the tier:
safetensors and MLX repositories, for text and for embeddings. It asks five things of Fire (`R-K17-1` …
`R-K17-5`).

**D-F06-102 — A folder build's label meets a floor by its place on the ladder, as every label does**
(`R-K17-3`). The order of labels is knowledge (D-F06-20): Fire reads a label by its place on `quant_ladder`
and by nothing else, and reads no bits per weight for one. A folder build's label (`AWQ-4bit`, `FP8`,
`BF16` …) meets a floor once the knowledge base places it on the ladder, under `policy/` with its reviewers.
Until then it is off the ladder, and the file is kept out as unjudged, as any such label is. **Nothing in
Fire changes for it.**

**D-F06-103 — A line that states its layers is planned with the cache of its context** (`R-K17-4`). A
candidate's `arch` (`layers`, `kv_heads`, `head_dim`, `vocab`), which the knowledge base can read from a
folder repository's metadata without a download, gives its entry an architecture, so the ordinary planner
plans it — the cache of its context counted, a split possible — and `CONTEXT_CACHE_NOT_COUNTED` is not said.
A line with neither `arch` nor `like` is planned as D-F06-98 says. A folder build's weights are the sum of its
weights files, never of its configuration or tokenizer.

- **A-F06-60** A line with `arch` and no `like` is planned with its cache, at the working context, and is
  split where it does not fit whole; the same line without `arch` is planned whole with the note; a folder
  build's weights are its weights files' sum; a folder label off the ladder is kept out as unjudged.
- D-F06-102 needs no code: a test holds the rule.

## 20. The knowledge base's K16 — what a benchmark's unmet requirement does to a setup

The knowledge base's K16 (its test catalogue) keeps a benchmark profile's requirement of the machine — mains power
or no power reading at all, less than a fifth of the processor busy with other work — and asks Fire to say what a
missed one does to a setup (`R-K16-3`): a runner shared with other jobs may miss it, and "whether a run's rows
count" and "whether a setup ends `DONE`" are two different questions. The setup page's part is F13's.

**D-F06-104 — A benchmark's requirement decides whether its figures count, never how a setup ends**
(`R-K16-3`). When a profile's `require` did not hold (`not_met`), or could not be judged (`unknown`), the
benchmark is **not skipped**, the setup is **not held**, and the plan's estimate **stays what it was**:

1. *The benchmark runs and is kept.* Its record is appended to `bench/results.jsonl` marked (D-F06-33 as it
   stands), and the run's `BENCH` note gives the record's own word beside the figure — `requirement not_met`
   or `requirement unknown` (a tuning trial's note says `not met` or `not judged`).
2. *Its figures count for nothing.* They replace no prior: the calibration's halves are skipped with
   `REQUIREMENT_NOT_HELD` (D-F06-40), so the next plan's estimate is at the level it had — `prior`, or
   `calibrated` by an earlier measurement that did count. They choose no setting: a tuning trial counts only
   where its requirement held (D-F06-41), and a tuning in which none did keeps the plan's own configuration and
   ends `done`. They are shared with nobody (F18, `REQUIREMENT_NOT_HELD`).
3. *The setup goes on.* No state after `BENCH` reads the requirement: the run proves its instance and ends `DONE`
   as it would have. A machine whose figures do not count is a machine on battery or a busy one, and neither is a
   failure of the setup; ending one anywhere else would fail a setup that worked.
4. *It is said.* The setup view, under its table of what was measured, says how many measurements count for
   nothing and what that means: kept, changing no estimate, choosing no setting, shared with nobody, and the
   setup not held for them (F13). The code a program reads is the one that exists,
   `REQUIREMENT_NOT_HELD`; no new one is needed.

*Why not hold the setup, or run the benchmark again:* the requirement exists so that a figure measured beside
other work does not become a prior or a shared row; it says nothing of whether the engine serves. Running again
waits for a quiet machine that a busy runner never becomes, and "wait until the machine is idle" is no event a
setup can wait for. *A speed floor* is a separate matter: an intent's floor is judged at planning (D-F06-18),
over estimates; a measured figure below it ends nothing either, and the next plan, calibrated by a measurement
that counted, is where it shows.

- **A-F06-61** (D-F06-104) A record whose requirement is `not_met` or `unknown` is appended and journalled,
  gives the calibration nothing (`REQUIREMENT_NOT_HELD`), wins no tuning trial, is not shared, and the page says
  so under the measured table; with every requirement held it says nothing. *Proven by:* `fire-bench`
  `tests/calibration.rs` (`RequirementNotHeld`), `fire-bench` `tune.rs` (a trial counts only where its
  requirement held), `fire-telemetry` `tests/share.rs` (`NotShared::RequirementNotHeld`), and `apps/web`
  `src/setup/measured.test.tsx`. **Not proven here:** a whole setup on a busy machine reaching `DONE` — the
  stand-in path cannot make a profile's requirement fail on cue; the nightly's shared runner (F20, tier 2) is
  where it is seen.

## 21. M4 — tuning beyond threads, and a tuning remembered

The loop of D-F06-38 and D-F06-41 on its own varies one thing, the processor threads, and forgets what it found. A
serving engine has other settings that change speed or memory on the same model and machine — the cache's number
type, flash attention, the batch and the micro-batch, the expert layers kept in system memory, the sequences served
at once, drafting — and the knowledge base knows which of them its pinned build has
(`guide.llama-cpp-tuning-candidates`). This section says how Fire tries them **without knowing any of them**,
inside the plan's memory, and how a result is reused. Its requests to the knowledge base are R-F06-1 … R-F06-9
(§21.4).

**The loop of D-F06-38 and D-F06-41.** A knob is a parameter of the recipe that registers the slot's
instance, declared by the engine's tuning article. That loop tries one knob at a time, every value off the
plan's own configuration, and ends the **whole** tuning at the first value that gains less than the stop rule —
right for one knob, wrong for several. It weighs nothing of what a value does to memory: the threads change
none. A release whose one tuning article (`tuning.llama-cpp`) varies `threads` says why the rest are not
parameters yet. With a tuning's result written into its run and nowhere else, the next setup on the same
machine, engine build and model build would tune again from nothing.

### 21.1 The names, once

| Name | What it is | Absent means |
|---|---|---|
| knob | a parameter of the recipe that registers the slot's instance, declared by the engine's tuning article (D-F06-41) | — |
| `answer` | whether every value of a knob gives the same tokens at temperature 0 (`same`) or may not (`may_change`) | read as `same` (D-F06-105) |
| `memory` | what a knob's values do to the terms the plan counts: `none`, or a factor per value for each term it changes | read as `none` (D-F06-105) |
| `when` | the predicate under which a knob is tried at all | always |
| `check` | the requests a configuration with the knob changed must answer as stated before it is measured | required of `may_change` |
| the walk | the order configurations are tried in (D-F06-107) | — |
| tuning key | what a tuning's result holds for: machine, engine build, backend, model file, slot, serve facts, benchmark profile, knob space (D-F06-110) | — |
| `machine/tuned.json` | what the tunings of this machine kept, one entry per key | nothing remembered |

### 21.2 Decisions

**D-F06-105 — A knob, whole: four more fields, every one the knowledge base's.** Beside `id`, `flag`,
its values (`values`, `range` or `values_from`), `basis`, `note` and `effect`, a knob of a tuning article may
state (R-F06-1 … R-F06-4):

- `answer`: `same` — the knowledge base compared the tokens at temperature 0 with every value and without, on
  the benchmark's prompts, and they were the same (its guide's first group); `may_change` — they may not be.
- `memory`: `none`, or a list of `{ term, by_value }`. `term` names one term of the plan's memory: `weights`,
  `kv` (the context cache), `state`, `buffers.<id>` (an engine buffer term of the plan by its id, D-F06-27,
  `MemoryPlan.buffers`) or `working_set.<id>`. `by_value` gives each value of the knob, as its values write it
  (a number by its decimal text), a factor above nought against any reference the knowledge base chooses — what
  counts is the ratio of two values' factors.
- `when`: a predicate (the release's evaluator) over the machine's facts, the plan's serve facts (`plan.context`,
  `plan.sequences`, `plan.layers_on_device`, `plan.split`) and the candidate's `plan.intent`, `plan.backend`,
  `plan.moe` and `plan.placement` (§5). This is where the knowledge base says on which backends a knob exists
  and for which intents an answer that may change is acceptable: the intents policy is not touched.
- `check`: one or more requests in the shape of a service definition's `proof` entry — `http` with `method`,
  `path` and a `body_ref` to a file of the release, `expect`, `timeout_s` — whose answer the knowledge base
  knows at temperature 0.

Fire reads these four and no other field of a knob beyond those D-F06-41 reads. **A field this Fire does not read
leaves the knob out** (`KNOB_NOT_UNDERSTOOD`): an unread field could be a memory statement, and a value would be
tried without it. A knob that states neither `answer` nor `memory` is read as `same`, `none`, so a `threads` knob
written without them is tuned as D-F06-41 tunes it; the knowledge base makes both required in the change that adds
them (R-F06-1, R-F06-2). No name of a knob, a flag or a value is Fire's: `cache_type`, `flash_attn`, `batch`,
`ubatch` are words the knowledge base chooses, and Fire varies a parameter by whatever name the article and the
recipe give it.

**D-F06-106 — Which knobs are tried, and in what order.** For each knob of the article, after D-F06-41's reasons to
leave it out (`NOT_A_PARAMETER`, `NO_PLAN_VALUE`, `VALUE_NOT_KNOWN`, `KNOB_NOT_DESCRIBED`, `NO_RECIPE_REGISTERS`):

1. *Its base* is the value the run resolved for the parameter: the plan's fact, the profile's, or — for a
   parameter read from neither — the recipe's `default` (D-F06-97's first half: the binding holds the default
   already; a test proves it, so that a cache type or a batch with a default is never `NO_PLAN_VALUE`).
2. `when` does not hold, or cannot be judged for want of a fact: `NOT_APPLICABLE`.
3. `answer: may_change` with no `check`: `ANSWER_NOT_CHECKED`. A setting that may make the model faster and
   wrong is never tried unchecked.
4. `memory` this Fire cannot weigh for this plan — a term the plan does not hold (`buffers.scratch` where the
   engine article states no such term), or a base value with no factor: `MEMORY_NOT_PLANNED`. A value other than
   the base with no factor is dropped from the knob's values, and the `tuning` note names it.
5. *The order* is the article's `order`, then its list, as in D-F06-41; then every `same` knob before every
   `may_change` knob, each group in that order. The knowledge base orders a knob's values likeliest gain first.

**D-F06-107 — The walk: a knob at a time, from the best so far; the stop rule ends a knob, not the tuning.**
Knobs are walked in the order of D-F06-106. A knob's values other than its base are tried in order, each with
every other knob **as the best configuration so far has it** — the plan's own until one is better. A
configuration is better when it counts (measured, its requirement held, D-F06-104) and beats the best figure so
far in the metric's direction (D-F06-90), the plan's own measured figure included. When a value that counts
gains less than the stop rule over the best so far, the knob's other values are not tried, and the walk goes on
to the next knob. The tuning ends with `BUDGET_ENDED` when the box ended it, `STOPPED_NO_GAIN` when the stop rule
ended at least one knob early and nothing ended the tuning, and `DONE` otherwise; the configuration kept is the
best that counted and beat the plan's own measured figure, as D-F06-38 says. The walk tries at most the sum of
each knob's values less one — never their product. **With one knob this is D-F06-38's loop to the byte**: the
release's `threads` tuning, its document and its notes do not change.

*Why from the best so far:* two settings measured each from the plan's own can each look better and be worse
together — a smaller cache and a larger batch both lean on the same memory bandwidth. Measured on top of what is
kept, a change is kept only if it helps what is already there, and the one kept at the end carries every change
that helped. *Why the stop ends a knob:* a knob's values are ordered likeliest gain first, so a value that gains
too little says the rest of that knob will not; it says nothing of the next knob.

**D-F06-108 — A configuration is tried only inside the plan's memory.** Before a configuration is started, its
memory is the plan's with every term its knobs change scaled: on each device, the term's bytes times the factor
of the configuration's value over the factor of the knob's base (the plan's term was planned at the base); two
knobs that change one term multiply. `kv`, `state` and `weights` are each device's; `buffers.<id>` and
`working_set.<id>` are on the best device, where the plan puts them. The growth on a device must not exceed what
the plan leaves to spare there (`DeviceMemory.spare_bytes`): the headroom and the class rule's margin are never
spent by a tuning. A configuration that does not fit is **not started**: it is no row of `tuning.json`, which
holds what was tried; the journal's `tuning_trial` note says `not_tried` with `OVER_BUDGET`, the device and by
how many bytes; the walk goes on to the knob's next value. One that fits is started with **its own claim** — the
plan's claim with each device's change — so the supervisor's check of free memory at the start (D-F06-27,
`MEMORY_NOT_AVAILABLE`) weighs what that configuration holds. A configuration that holds less always fits. *Not
here:* memory a value frees does not buy a longer context or more layers on the card; that is another plan, and
the context, the sequences and the layers stay the plan's (D-F06-41).

**D-F06-109 — A knob that may change the answer is checked before it is measured.** The specification of a
configuration carries, after the definition's own proof, the `check` of every `may_change` knob whose value is
not its base. The supervisor's start asks it as it asks the proof (F10, D-F10-61): a check that fails fails the
trial with the start's code and no figure. The configuration kept keeps its checks in the instance's record, so
every later start of the engine proves the answer it was kept with. A check is a request whose answer the
knowledge base knows at temperature 0; it is no measure of quality, and Fire says of it only that the answer the
knowledge base checks still came.

**D-F06-110 — A tuning is remembered, and the next one with the same key reuses it.**

- *The key.* `machine/tuned.json` (`fire_types::tuning::Tuned`; `layout::files::TUNED`) is one machine's: its
  `fingerprint` is the profile's `profile_hash`, which covers every device and its driver version and nothing
  that moves (F02, D-F02-11); it is read only for that machine. An entry's `TuningKey` is the engine, the engine
  build (the engine article's `pin.build`), the backend of the candidate, the model file (its pin's id) and its
  digest, the slot, the serve facts the instance was registered with (context, sequences, the layers on the
  device, whether it is split), the benchmark profile, and the **knob space** — a SHA-256 over the canonical
  JSON of the article, the recipe, the stop rule and each knob tried with its values in order, its `answer`,
  `memory` and `check`. A new knob, a new value, a new check or a new build is a new key.
- *What is remembered:* a walk that ended `DONE` or `STOPPED_NO_GAIN`, tried at least one configuration, and in
  which every configuration measured counted and at least one figure did — the run, the metric and its unit, the
  plan's own figure, the configuration kept (absent: the plan's own stayed best) and its figure. A tuning cut by
  the box, cancelled, or with a figure measured on a busy machine is not remembered, and the next setup tunes
  again: what was best was not seen. One entry per key; a newer walk replaces it. It is written in `TUNE`, after the
  `tuning_end` note, as the built-in `tune/remember` through the five writes with `restore_file` as its inverse,
  as `calibrate/machine` is (D-F06-40); an undo of the run takes it back.
- *Reused.* When `TUNE` finds an entry with the instance's key: with a configuration kept, the walk is that
  configuration's changes only — each knob it changed, with its base and the value remembered — so a reuse costs
  one trial per remembered change, measured and kept by the same rule against this run's own figure; with none
  kept, nothing is tried, the engine is not started again, and the document ends `DONE` with no rows. Either
  way the `tuning` note says `reused` with the run it came from, and the document's `why` says so. A reuse is not
  remembered again; the entry stands as its walk wrote it.
- *Why so wide a key, and why measure a reuse at all:* any part of it changes what is fastest, and a narrower key
  would keep a configuration measured under another build. One trial per change is the price of not keeping a
  setting that no longer helps on a machine that changed in a way its fingerprint cannot see.

**D-F06-111 — A row measured with a knob changed is not a plain row.** A trial's record whose configuration is
not the plan's own measures the engine as no plan starts it, so it is never shared as a plain one. The record
states the configuration it was measured in when that is not the plan's, and its row carries it as
`conditions.knobs` (the knowledge base's R-K11-14; R-F06-9). Sharing is F18's (`AR-F18-TUNE-1`): such a row is
shared with its knobs.

**D-F06-112 — What stays outside the tuning, and why** (the settings named at the start of this section that it
does not vary):

- *The sequences served at once* are the workload's (D-F06-26). The knowledge base's validator refuses a
  knob on a parameter read from the plan. Serving more sequences for more total throughput is judged by a test of
  several streams at once, which no benchmark profile has (R-F06-8); a single stream's figure can only lose.
- *Expert layers kept in system memory* move expert weights from the card to system memory: a move between
  devices, not a factor on a term. It needs the expert bytes per layer of a build (R-F06-6, shared with
  D-F06-96); until a memory effect `moves` is specified here with that figure, such a knob states no `memory`
  Fire can weigh and is left out (`MEMORY_NOT_PLANNED`).
- *Drafting with a second model* needs a second file. A file is the plan's — chosen, downloaded and consented to
  at `REVIEW` as a part of the model (R-F06-7) — never the tuning's. *Drafting from the text itself* needs no file
  and is a knob like any other; its `memory` scales `buffers.logits`, the rows the server keeps an output for.
- *A smaller cache planned from the start* (a quantised cache in the memory planner, §2) is not built: the tuning
  may try one inside the plan, the plan itself is made at the engine's default.

*In the code.* `TestKind::TgStreams` (`tg_streams`) and a test's `streams` are read from a profile and written in a
row. No client of this build measures several streams at once, so such a test is `TEST_NOT_BUILT`, and no release's
profile states one yet. A tuning's trial states its changed knobs in its row (`conditions.knobs`, D-F06-111), and
the row is shared with them (F18 §13).

### 21.3 What a person sees, and the codes

`fire setup` says, at the start of a tuning, the knobs it will walk with their values, each left out with its code,
and `reused from run …` when it reuses; for each configuration, its line as D-F06-41 writes it, and
`not tried: OVER_BUDGET on <device>, <n> more than the plan has to spare` for one that does not fit; at the end,
the status and the configuration the engine is left in. The setup page's tuning chart draws `tuning.json` as it is:
a row is a configuration with every knob's value. `docs/models-and-estimates.md`, `docs/reason-codes.md` and
`docs/state-on-disk.md` say the walk, the codes and `machine/tuned.json`.

| Code | Kind | Meaning |
|---|---|---|
| `NOT_APPLICABLE` | knob left out | the knob's `when` does not hold on this machine and plan, or cannot be judged |
| `ANSWER_NOT_CHECKED` | knob left out | the knob may change the answer and states no check |
| `MEMORY_NOT_PLANNED` | knob left out | what the knob does to memory cannot be weighed for this plan |
| `KNOB_NOT_UNDERSTOOD` | knob left out | the knob states a field this Fire does not read |
| `OVER_BUDGET` | configuration not tried | the configuration holds more on a device than the plan has to spare there |
| `tune/remember` | built-in | writes `machine/tuned.json` in `TUNE` |

### 21.4 What Fire asks of the knowledge base

The order across the two repositories is the usual one: Fire reads a field first; the knowledge base
then states it in `schema/1/article-tuning.schema.json`, its validator and its content.

| Request | Asks for | Why |
|---|---|---|
| R-F06-1 | a knob's `answer`, `same` or `may_change`, required on every knob; `threads` states `same` once the token comparison of the guide is recorded | D-F06-105, D-F06-106: which knobs need a check, and which are tried first |
| R-F06-2 | a knob's `memory`, required: `none`, or `[{ term, by_value }]` over `weights`, `kv`, `state`, `buffers.<id>`, `working_set.<id>`, every value of the knob with a factor above nought, the validator checking that each `buffers.<id>` is a term of the engine's article | D-F06-108: no configuration is started that the plan cannot hold |
| R-F06-3 | a knob's `when`, the release's predicate, over the facts D-F06-105 names | D-F06-106: a knob that exists only on some backends, or is acceptable only for some intents |
| R-F06-4 | a knob's `check`, in the shape of a service definition's `proof` entry, required of `may_change`; a temperature-0 request whose answer is known, such as `proof/capital.json` with its expectation | D-F06-109 |
| R-F06-5 | the llama.cpp serve recipe's parameters for what the guide lists — the cache's number type, flash attention, the batch and the micro-batch, drafting from the text itself — each `from: user` with a `default` equal to the pinned build's own, so the plan's configuration does not move; the service definition's arguments for them; and `tuning.llama-cpp`'s knobs with the four fields | the knobs themselves; nothing in Fire changes for them |
| R-F06-6 | the bytes of a mixture-of-experts build's expert weights per layer | D-F06-112 and D-F06-96: experts kept in system memory as a planned move |
| R-F06-7 | a draft model as a part of a build (as a speech model's codec is), pinned beside the model it drafts for | D-F06-112: drafting with a second model is the plan's file |
| R-F06-8 | a benchmark test of several streams at once, with its figure (total generation over the streams) | D-F06-112: a setting for more sequences can be judged only by it |
| R-F06-9 | the result row's `conditions.knobs` (its R-K11-14), every knob not at its base by name and value | D-F06-111 |

### 21.5 Acceptance criteria

- **A-F06-62** (D-F06-107) With one knob the walk's trials, document and status are those of D-F06-38. With two
  knobs: the second knob's configurations carry the first knob's best value; a value that gains less than the
  stop rule ends its knob and the next knob is walked; the status is `STOPPED_NO_GAIN`; no more trials than the
  sum of values less one are asked; a box that ends stops the walk wherever it is. The two-knob tests of
  `fire-bench` `tests/tuning.rs` walk from the best so far.
- **A-F06-63** (D-F06-108) A value whose scaled term grows a device by more than its spare is not tried — the
  trials are never asked for it and the walk goes on — and the caller is told the device and the bytes; a value
  that shrinks a term is tried; two knobs on one term multiply; a configuration's claim is the plan's with the
  change; a term the plan does not hold is `MEMORY_NOT_PLANNED`.
- **A-F06-64** (D-F06-105, D-F06-106) Over a release whose tuning article states the four fields: `answer`,
  `memory`, `when` and `check` are read; an unknown field is `KNOB_NOT_UNDERSTOOD`; a `when` that does not hold is
  `NOT_APPLICABLE`; `may_change` without `check` is `ANSWER_NOT_CHECKED`; every `same` knob comes before every
  `may_change` knob; a parameter with only a default has it as its base; and an article that states none of the
  four fields gives the space D-F06-41 gives.
- **A-F06-65** (D-F06-109) A configuration whose `may_change` knob is not at its base carries that knob's check
  after the definition's proof; at its base it does not.
- **A-F06-66** (D-F06-110) The key is stable over the order of a map's members and changes with any of its
  parts; a walk that counted is remembered and one cut or with nothing counted is not; a second setup of the
  stand-in path with the same key tries only the remembered change, and one whose knob space changed walks
  again; an undo takes `machine/tuned.json` back.
- **A-F06-67** (D-F06-107 … D-F06-110, the stand-in) Over the stand-in engine, taught a second setting that
  changes its rate (`--stream-gap-percent`): a release with two knobs keeps both changes, publishes them, and
  starts the engine with both.

*In the code.* `fire-bench`: `Plan.knobs` (`KnobValues`, the base's value first; it takes the place of D-F06-38's
`Plan.configurations`), `base_of`, `Plan::most`, `Trials::fits`, `unchanged`, and `weigh.rs` (`weighable`,
`growth`, `fits`, `claim_with`). A walk in which nothing was tried — every configuration over the budget — leaves
the engine untouched: `settle` is not called and it is not started again. `fire-agent`: `Knowledge::tuning_of` with
the choice's facts (`Chosen`), `Knob.answer`, `memory`, `check`, `TuningSpace.dropped` and `TuningSpace::digest`; a
check whose `body_ref` the release does not carry is `KNOB_NOT_UNDERSTOOD`. `fire-types`:
`tuning::{Answer, TermScale, Tuned, TunedEntry, TuningKey}`, the built-in `tune/remember`, `layout::files::TUNED`;
`fire-recipe` lets `restore_file` put `machine/tuned.json` back. The journal's `tuning` note has `dropped` and
`reused_from`, each only when there is one (so the note of a tuning with neither is D-F06-41's, and the recorded
sets of the view's fixtures stand); `tuning_remembered` says whether the file was written. *Proven by:*
`fire-bench` `tests/tuning.rs` and `tests/weigh.rs` (A-F06-62, A-F06-63), `fire-agent` `tests/tuning_space.rs`
(A-F06-64), `fire-cli` `setup/tune.rs`'s unit test of what is remembered and `tests/path.rs`
`two_knobs_are_walked_kept_together_and_reused_by_the_next_setup` (A-F06-65 … A-F06-67, over the stand-in's
`--stream-gap-percent`).

**Not proven here, and where it will be:** that any real engine is faster with any of these settings, and that
the knowledge base's factors are right — the real-engine nightly (F20, tier 2) runs the llama.cpp serve recipe
once R-F06-5 is in a release, and its `tuning.json` is the evidence; a recorded load of each configuration is
what would replace a factor, as D-F06-31 replaces a buffer. Nothing in this section is specific to an operating
system: the walk, the weighing and the key are the same code on all three, and the cross-builds compile it.

## 22. Drafting in a benchmark's record

An engine may draft several tokens ahead and have the model check them in one pass. What that gains depends on
the text: published speeds of one drafted setup differ up to twofold between kinds of text. A generation speed
that does not say whether tokens were drafted can therefore be compared with no other.

**D-F06-114 — A record says how the engine was started to draft tokens, with which method and which file.**
The registered instance carries it (`ServiceSpec.drafting`) and the benchmark's record copies it
(`BenchRecord.drafting`), so a tuning's trial, which is started from a specification of its own, states its own.

- `method` is the knowledge base's word for it. Fire knows two: `none`, nothing is drafted, and `unstated`,
  what the knowledge base says could not be read or does not cover the value the engine was started with.
  `drafter` is the file that drafts, by its pin's id and its SHA-256; it is absent where the model drafts by
  itself or from the text.
- The method comes from the engine's article, `drafting`, by the id of the service definition (R-F06-10). Each
  entry states `method`, or `param` with `methods`, the method for each value of that parameter of the recipe; and
  `part`, the role of the build's part that drafts, where a file does. An engine that is started without that
  file drafts nothing.
- Where the article states nothing, one case is still certain: the engine is started with the build's part of
  role `draft` (R-F06-7). That is `draft-model` with the file. In every other case the member is **absent**, which
  says "not stated" and is never read as "off".
- Nothing of it is read out of the engine's arguments: which of them turn drafting on is the engine's, and the
  code names no engine.
- The speeds of a record in which tokens were drafted state no `coefficients`: the arithmetic they invert is
  that of one pass per token.

*Not changed.* The estimate, the ranking and the calibration are what they were. The row of the knowledge base's
shape has no member for it yet, so the record says it beside the row, and F18 D-F18-55 says what becomes of
the row until then.

| Request | Asks for | Why |
|---|---|---|
| R-F06-10 | an engine article's `drafting`, by service definition id, in the shape above, with the methods as a closed list of words; and the result row's `conditions.drafting`: `method` and, where a file drafts, `drafter` with `artifact` and `sha256` | a speed is read beside another only where both say how they were made; until the row states it, such a row is not shared |

- **A-F06-69** (D-F06-114) `fire-recipe` `tests/drafting.rs`: an article that states nothing gives nothing, and
  `draft-model` with the file's pin and digest where the engine is started with the part; a method that is always
  on, one that needs a file and is started without it (`none`), and one a parameter chooses, following its value; a
  value or a statement this Fire cannot read is `unstated`. `fire-bench` `tests/kinds.rs`: the record states what
  the instance did. A record and an instance written before read as before.

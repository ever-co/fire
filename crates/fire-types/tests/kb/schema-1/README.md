# The knowledge base's signed schema: the files the first path is carried out from

The `*.schema.json` files here were **not written by hand**. Each is the file of the same name in `schema/1/` of
the knowledge base, copied byte for byte:

| | |
|---|---|
| Repository | `ever-co/fire-kb` |
| Commit | `026ea1bab6f90d28416b719379e20c4207642ec2` (branch `feat/sglang-key-in-a-settings-file`, not on `develop` yet: a service definition's `exec.key_file`, the text before the secret in its file and how the file's name ends, `R-K18-3`) |
| Tree | the committed tree of that commit (`git archive`), with the product names the knowledge base uses now applied; compared again on 2026-12-14, every file byte for byte |

A compiled bundle does not carry the schema, so it cannot be read out of the release fixtures beside this folder.

| File | Read by |
|---|---|
| `common.schema.json` | `tests/kb_arch_words.rs`: the words a machine profile may write for a processor architecture have to be the ones this schema's `arch` enumeration holds, because the class rules and the engine articles are keyed on them. And the contract test below, for the shared enumerations (among them `licence_class` and `restriction`, and `consent_flag` with `untested_model`) and a reference's pattern |
| `scan.schema.json` | `tests/kb_scan_liveness.rs`: a scan item's `liveness`, one probe or a list of one to four, each probe the fields `fire_types::inventory::LivenessSpec` reads; and `fire-probe/tests/kb_profile_contract.rs`, which compiles every file here as one registry |
| `recipe.schema.json`, `service.schema.json`, `adapter.schema.json` | `tests/kb_schema_drift.rs`, `recipe_contract_points_match_kb_schema`: every enumeration, every pattern, and — because these shapes are closed — what every object requires and its whole set of properties |
| `artifacts.schema.json` | the same test: the kinds of a pin, and every field of a pin the types read by name |
| `predicate.schema.json` | the same test: the shape of a fact path, with its roots, `found` among them (`FACT_PATH_PATTERN` states the same pattern) |
| `article-engine.schema.json`, `article-driver.schema.json` | the same test: an engine's buffer terms and a service's hardening; an installer's exit codes |
| `machine-profile.schema.json` | the same test: the fact table's enumerations, compared with the probe's own types (spec F03, D-F03-45; spec F02, D-F02-82), among them the three contract points of a storage volume — `StorageMedia`, `StorageBus`, `StorageRole` — read at `/$defs/storage_volume/…`; and `fire-probe/tests/kb_profile_contract.rs`, which compares a whole profile with it as a predicate reads one, `storage` included |
| `bench-profile.schema.json`, `result-row.schema.json` | the same test: a benchmark profile and its tests (`BenchTest.streams`); a result row's `model` in its two forms (`RowModel`, `RowHub`), its `conditions` (`RowConditions.knobs`), its measurements (`RowMeasurement.streams`) and its optional `coefficients` (`RowCoefficients`, `RowCoefficientPriors`), the pool's three words and a prior's id (`PRIOR_ID_PATTERN`). `the_shared_row_is_the_signed_row_less_the_five_fields_the_ingest_fills` compares `ShareRow` with the row |
| `candidate.schema.json`, `manifest.schema.json` | the same test: a line of the tier of model candidates (`candidates/hub/<xx>.jsonl`) and the manifest's `candidates` block, compared with `fire_types::kb::candidate` as closed objects, in both directions |
| `result-priors.schema.json`, `class-cards.schema.json`, `policy-thresholds.schema.json` | the same test: the prior's enumerations and every member `SpeedPrior` reads, a neutral reference's three members (`source_refs`), the card row's members the lookup reads and its ids, and the thresholds' members with a fill label's |

That test runs on every pull request. It reads this folder unless `FIRE_KB_SCHEMA_DIR` names a checkout of the
knowledge base, and then it reads that. The copy is what lets it never skip: this repository's pipeline has one
checkout.

When a Rust type and the signed schema disagree, **the schema wins**.

**Not copied.** `article-tuning.schema.json`, which states a tuning knob's `answer`, `memory`, `when` and `check`:
no type of Fire mirrors a tuning article, which the run reads as the release wrote it (spec F06, D-F06-41). The
other files of `schema/1/` are compared only when `FIRE_KB_SCHEMA_DIR` names a checkout, in the half of the drift
test that skips without one.

Replace a file with a newer commit's when the knowledge base's schema moves: copy, never edit, and change the
commit above. Copy all of them from one commit. The order across the two repositories is: the knowledge base's
schema states a member first, with nothing using it; Fire copies the schema and reads the member; then the
knowledge base's data uses it.

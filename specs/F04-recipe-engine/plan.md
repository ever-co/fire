# F04 — plan

How [spec.md](spec.md) is built. One new crate, `fire-recipe`, in two halves that a feature separates, and two
new modules in `fire-types`. Synchronous, like every crate of the workspace; `#![forbid(unsafe_code)]`.

## The two halves

| Half | Feature | Does | May link |
|---|---|---|---|
| the model | always built | read, check, select, classify, resolve, preview, alternatives: data in, data out | `fire-types`, `fire-kb` without its network feature |
| the executor | `exec` | carries an action out, produces the inverse, resumes | also `fire-state`, `fire-store`, `fire-engines` |

`fire-agent` and `fire-eval` depend on the crate **without** `exec`: they plan, preview and simulate, and must
not link a launcher or a network client (D-F09-4 stays true of them). `fire-cli` enables `exec` and hands the
executor to the run as a value. The trait the run sees, `Effects`, is in the model half, so the simulated
executor of `fire-eval` and the real one are two implementations of one trait.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (addition) | — | none new |
| `fire-recipe` | `fire-types`, `fire-kb` (default features off); with `exec`: `fire-state`, `fire-store`, `fire-engines` for the launcher and the supervisor (D-F04-57, D-F04-60) and `fire-net` for its loopback client (D-F04-62); the stand-in engine in tests only. Neither `fire-engines` nor `fire-net` depends on this crate, and the model half links neither | `serde`, `serde_json`; with `exec`: `sha2`, `tar` and `flate2` for a tarball, `flate2` and `crc32fast` under this crate's own reader of a zip's directory (D-F04-50), all permissively licensed, none needing a new entry in `deny.toml`; `tempfile` in tests only |
| `fire-cli` (addition) | `fire-recipe` with `exec` | — |

No new crate links a C library, so the six cross-builds are unaffected (D-F17-4).

## Modules of `fire-types`

| Module | Contents |
|---|---|
| `recipe` | `Recipe`, `RecipeParam`, `ParamType`, `ParamSource`, `RefKind`, `RecipeVariant`, `Provenance`, `RecipeStep` (one member per kind), `ArgvItem`, `RunExpect`, `HttpRequest`, `HttpExpect`, `Alternative`, `AltDo` — field for field the signed schema |
| `action` | `Action`, `ActionPreview`, `ActionOutcome`, `ActionCode`, `DownloadFacts`, `ParamValue`, `Binding`, `Unresolved`, `Grants`, `Alternatives`, `UnpackManifest`, `ServeFacts` |

## Modules of `fire-recipe`

| Module | Half | Contents |
|---|---|---|
| `read` | model | `read(&RecipeEntry) -> Recipe`: the one door from the index |
| `check` | model | Fire's own validation, each finding with its field (D-F04-6) |
| `class` | model | the class per step and per variant; `download_facts`: a pin's flags and its "not known" notes, for the preview and for the review alike (D-F04-7) |
| `select` | model | `select`, `Selection`, the build's capabilities (D-F04-8, D-F04-18) |
| `params` | model | the sources of D-F04-11, `Binding`, `Unresolved`, the plan-fact check (D-F04-15) |
| `subst` | model | substitution into arguments, environment values and paths; the refusals of D-F04-13 |
| `resolve` | model | `resolve` to `Action`s, `preview`, the canonical JSON and its digest (D-F04-16, D-F04-20) |
| `alt` | model | `alternatives`, the transforms of a `retry` (D-F04-29) |
| `effects` | model | the `Effects` and `Recorder` traits, `Cancel`, `Progress`, `Limits` |
| `exec::order` | executor | the five writes of one action and the resume rule (D-F04-21, D-F04-27) |
| `exec::fetch`, `exec::unpack`, `exec::run`, `exec::write`, `exec::service`, `exec::read`, `exec::bench` | executor | one module per kind of D-F04-17 |
| `exec::manifest` | executor | writing and checking an `UnpackManifest` |
| `exec::inverse` | executor | F01's `UndoEffects` for the four inverses, with their guards; which records are open; a verified model kept unless its removal is asked for (D-F04-24 … D-F04-26) |

## The functions other crates call

The list below is the intent. The signatures in the code, and the reason for each difference, are in the
spec's D-F04-46.

```text
read(&RecipeEntry) -> Result<Recipe, RecipeError>
check(&Recipe, &Release) -> Vec<Finding>
select(&Recipe, &dyn Facts, &Capabilities) -> Selection
classify(&RecipeVariant, &Release, &dyn Facts) -> (SafetyClass, Vec<ConsentFlag>)
download_facts(&ArtifactPin, &Release, &dyn Facts) -> DownloadFacts                 // F09's review rows too
resolve(&Recipe, &RecipeVariant, &Sources, &Release) -> Result<Vec<Action>, Vec<Unresolved>>
preview(&[Action]) -> Vec<ActionPreview>
digest(&[Action]) -> String
alternatives(&RecipeVariant, step_id, &dyn Facts, attempt) -> Alternatives

trait Effects  { fn apply(&mut self, &Action, &Grants, &mut dyn Recorder, &Cancel, &mut dyn Progress) -> ActionOutcome; }
trait Recorder { fn started(..) -> u64; fn undo(..) -> u64; fn owned(..); fn finished(..); }
Executor::new(state, lock, store, supervisor, release, limits) -> impl Effects      // feature `exec`
Executor::inverse(&mut self) -> impl UndoEffects                                    // feature `exec`
```

`Sources` is what parameters are read from: the facts (profile, plan, installed), the store's answer for a
model file, the instance registered for a slot, and the answers F09 collected for `brain` and `user`.

## Phases, and what can run beside what

1. **Types first** (under F01, before everything): `recipe`, `action`, the three additions of
   `AR-F01-1` … `AR-F01-3`, the schemas, the contract-point tests against `FIRE_KB_SCHEMA_DIR`.
2. **The model half** — `read`, `check`, `class`, `select`, `params`, `subst`, `resolve`, `alt`. It needs
   nothing but phase 1, so it can be built beside F10's launcher and F05's store. F09 can plan and preview
   against it, and `fire-eval`'s simulated executor can implement `Effects`, as soon as it exists.
3. **The executor's order** — `effects`, `exec::order`, `exec::inverse`, against a recorder and effects kept in
   memory: the five writes and every stop between them are tested here, with no real effect.
4. **The kinds** — `fetch` and `store/model` once F05's `fetch` exists; `unpack` and `manifest` need only
   `fire-state`; `run` and `service` once F10's launcher and supervisor exist; `write`, `read`; `bench`
   once F06's entry exists.
5. **The path test** of spec §7, with F09 and F15, once the phases above are in.

Gate of each phase: its acceptance criteria, `cargo test -p fire-recipe`, the discipline test, and clippy for the
host, `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`.

## Details that matter

- **Canonical JSON for the digest.** Keys sorted, no insignificant space, numbers as integers only (an action
  holds no float), the port and the per-start secret left out. Written once in `resolve` and used by the
  preview's writer and the check before `EXECUTE`.
- **The stand-in engine** of the path test is F10's to build (it is what F10's own tests start); this spec
  builds the fixture recipes and the fixture release around it.
- **No knowledge in code.** `tests/discipline.rs` reads the sources for engine names, model names, option
  strings that begin with a dash, and numeric literals outside `Limits`.

## What is deliberately not here

No shell, no interpreter, no string that becomes a command line, no address in an action, no step kind that
needs elevation, no helper binary, no sandbox, no reference counting between runs. Each is named in spec §2 or
D-F04-25 with its reason. *M4 adds the elevated kinds, the helper and the sandbox — below.*

## M4 — how spec §11 is built

### Crates

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-helper` (new: a library and the binary `fire-helper`) | `fire-types`, `fire-kb` (default features off), `fire-recipe` (default features, no `exec`) | `serde`, `serde_json`, `sha2`; `windows` on Windows and `libc` on Unix, in `sys` only. Never `fire-net`, `fire-brain`, `fire-auth`, `fire-server`, `fire-engines`, `fire-store`, `fire-agent` or an HTTP crate (A-F04-30) |
| `fire-recipe` (addition) | with `exec`: nothing new. The executor reaches the helper through a trait, `Elevation`, so it never links the helper | with `exec`: `lzma-rust2` (Apache-2.0, speed-ups off, so no unsafe code) for `tar.xz`; `ruzstd` (already the workspace's) for `tar.zst` |
| `fire-cli` (addition) | `fire-helper` (the library: the launcher per system, the ledger reader, the access guard) | — |

There is no cycle: `fire-helper` uses the model half of `fire-recipe`; the executor half asks `Elevation`, which
`fire-cli` implements over `fire_helper::launch` and `fire_helper::ledger`.

### Modules

| Module | Contents |
|---|---|
| `fire_types::helper` | `HelperRequest`, `HelperOp`, `LedgerLine`, `LedgerEvent` — closed objects |
| `fire_helper::request` | reading a request within its bound |
| `fire_helper::verify` | the ten checks of D-F04-75, in order, each a function with its own tests |
| `fire_helper::ledger` | appending (the helper) and reading (Fire) `helper/ledger.jsonl`; the floor in `helper/trust.json` |
| `fire_helper::system` | the `System` trait (read and write halves) and `FakeSystem` |
| `fire_helper::sys::{windows, linux, macos}` | the real system layer, the launcher with its prompt, the access guard; the only modules with unsafe code |
| `fire_helper::launch` | `Elevate`: start the helper the system's way (D-F04-73) and map how it ended |
| `fire_recipe::effects` (addition) | `Elevation` (apply, inverse, restart → the ledger's outcome) and `ResumeHook` traits, with their fakes for tests |
| `fire_recipe::exec::archive` | the tar layer over gzip, zstd and xz (D-F04-90) |
| `fire_recipe::exec::{pkg, installer, setting, reboot, link, py_env, container}` | one module per kind of D-F04-80 |
| `fire_recipe::resolve` (addition) | `resolve_step`, which `resolve` is built on |

### Order

1. **Readers** — `tar.zst`, `tar.xz`: pure, tested on their own, and what engines ship.
2. **Types first** (under F01) — `AR-F01-20`.
3. **The model half** — classes, checks, `resolve_step`, `resolve` and `preview` for every kind, `Capabilities::m4`.
4. **The helper** — request, the ten checks, the ledger, `System` and `FakeSystem`, the real `sys` modules
   compiled for six targets.
5. **The executor's elevated kinds** — over a fake `Elevation`; the order of the five writes; undo through the
   helper.
6. **Restart and resume** — `ResumeHook`, the boot's identity, `WAITING_REBOOT` with F09.
7. **System scope** — `AccessGuard` with F01.
8. **The command line** — D-F15-27.

Gate of each: its acceptance criteria, `cargo test --workspace`, clippy `-D warnings` for the host, and the six
cross-builds.

## M4 — the four shapes (spec §12)

| Where | What |
|---|---|
| `fire_types::service` | `ProgramPath`: one `FirePath`, or `PerSystem { windows, linux, macos }` (each optional, at least one) |
| `fire_types::recipe` | `RecipeVariant.backend: Option<Backend>`; `ArgvIf.then: Value`; `UnpackStep.also: Vec<ArtifactRef>` |
| `fire_types::action` | `ActionBody::Unpack.also: Vec<ArtifactPin>`; `UnpackManifest.also_sha256: Vec<Sha256Hex>` — both absent when empty |
| `fire_types::estimate` | `ServeFacts.layers_on_device`, `ServeFacts.split`; the facts a recipe reads and the ones it must apply (F06) |
| `fire_recipe::resolve` | the program for the profile's `os.family`; a conditional's reference |
| `fire_recipe::params` | D-F04-104's clause of `plan_facts_applied` |
| `fire_recipe::exec::unpack` | several archives through one `Unpacker`, one manifest |

### Order

1. **The schema** (`KR-53` … `KR-56`), in the knowledge base first; its copy here follows that commit.
2. **A program per system**.
3. **The backend from the variant**, with F09's half.
4. **The placement**, with F06's facts (A-F04-44).
5. **Several archives**, after every other change to `unpack`, with the whole tree linted.
6. **The release fixture** compiled from the knowledge base's release that uses all four, and `fire plan` on the
   families' profiles (F09's A-F09-41).

Gate of each: as above; and the rankings and action digests of every existing release fixture unchanged.

## M4 — the entry points (spec §13; F09 §12; F15 D-F15-28 … D-F15-30)

1. **The probe's facts** (F02 §8): `os.boot`, the managers and runtimes, the shared runtimes; the schemas,
   the local API's description and the view's generated files regenerated.
2. **The run** (with F09 §12 and F15): planning with `Capabilities::m4` at the grant, the grant in
   the approval, the release and bindings to the executor and the undo, the real `Elevation` and `Waiting`, the
   development stand-in, `WAITING_REBOOT` and `--resume`, `--max-class` and `--reboot`, the review's
   `elevated_because` and `with_grant`; the path through the built binary over the stand-in.
3. **The executor's rest**: `Personal`, the built-in `os/reboot`,
   `Executor::restart`, `link`.

Gate of each: as above, and A-F09-42 — every existing plan's variants and digests unchanged.

## M4 — the remaining kinds (spec §14)

| Where | What |
|---|---|
| `fire_types::action` | `ActionBody::Link { model, into }`; later `ActionBody::Container` |
| `fire_types::undo` | `RemoveLink.artifact: Option<KbRef>` |
| `fire_types::plan` | `Plan.alternates: Vec<Alternate>`, `Plan.alternates_sha256` — absent when empty |
| `fire_recipe::resolve`, `preview`, `select` | `link`; the `rollback` list; the alternates; `Capabilities::m4` with `link` and `rollback_steps` |
| `fire_recipe::exec` | `link` and its inverse; the `rollback` record and its undo; taking a failed variant back for an alternate |
| `fire_agent` (F09) | the plan's alternates, `alternates.json`, choosing a listed alternate |

1. **`link`**.
2. **`rollback` and `switch_variant`**, with the types, the schemas, the local API's description and
   the view's generated files regenerated.
3. **`container`**.
4. **`py_env`, `linger`, `pkg.repo`**, once the knowledge base's schema states K04.

Gate of each: as above, and A-F04-47 — every release fixture's actions and digests unchanged.

## The knowledge base's requests (K11 to K14) — how group A1 is built (spec §23; F01 §7, F05 §11.1, F10 §12.1)

In this order; each step passes the full local gate, and each keeps
every recorded resolution of M3 to M8 unchanged (`tests/fixtures_unchanged.rs`).

| # | Step | Crates | Proves |
|---|---|---|---|
| 0 | the schema, on the knowledge base: `KR-FREQ-1` … `14` (F01 §7.2) | its `schema/1` and validator | its own tests; `kb validate` with 0 errors |
| 1 | the types (F01 §7): the copied schema refreshed, the members read and carried, `select`'s list of members not built | `fire-types`, `fire-recipe` (`select`) | A-F01-33 |
| 2 | `over`, `drop_top_folder` | `fire-recipe` | A-F04-79, A-F04-80 |
| 3 | a prefixed value, `{state_dir}` | `fire-recipe`, `fire-engines`, `fire-standin-engine` | A-F04-81, A-F10-52 |
| 4 | a build that is a folder | `fire-store`, `fire-recipe`, `fire-engines`, `fire-agent` (the plan's fetches) | A-F05-21, A-F04-82, A-F10-52 |
| 5 | the group's proof | `fire-recipe`'s tests, `fire-standin-engine` | A-F04-86 |
| 6 | `py_env` | `fire-recipe` | A-F04-84 |
| 7 | files a start is handed, a program's own interpreter | `fire-engines` | A-F10-50, A-F10-51 |
| 8 | a container's shared memory, the runtime's cards | `fire-engines`, `fire-recipe` (`Containers`), `fire-probe` | A-F10-53, A-F02-62 |
| 9 | `keep_as` | `fire-recipe` | A-F04-83 |

Step 5 comes as soon as steps 2 to 4 are in: it is the first moment a new engine's serve can be shown whole,
and what the later steps add is other engines' needs. Each step takes its member off `select`'s list
(F01 D-F01-57) as it builds it, and updates `docs/` where a person can see the change.

*The stand-in engine* gains what the proofs need and nothing an engine of the knowledge base has: an argument
that names a folder, whose files it lists in an answer; an address taken as one `host:port` value; a folder
it writes a file into.

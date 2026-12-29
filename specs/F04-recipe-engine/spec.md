# F04 — Recipe engine and typed actions

**Status:** written for M3, "the first path, end to end". Built in M3: the recipe as a type that follows the
signed schema, Fire's own check of a recipe, variant selection, parameter resolution, the safety class and the
consent flags computed by Fire, the action list and its preview, the executor for the step kinds a path with no
elevation needs (`fetch`, `unpack`, `run`, `write_file`, `service`, `probe`, `http_check`, `benchmark`, `wait`)
and for the one built-in action (`store/model`), the order in which an effect is journalled, its inverse, undo,
resuming an interrupted run, and declared alternatives after a failure. **Not built in M3**, each named in §2:
`fire-helper`, every step that needs elevation or changes the machine outside the user's own profile, and
resuming across a reboot. M3's other two specs are [F10](../F10-engine-supervision/spec.md) and
[F11](../F11-local-endpoint/spec.md).

**M4** (§11): `fire-helper` — a second binary, the only code that runs elevated, one
verified action per invocation, its own check of the release's signature and of every artifact it uses, and a
ledger only it writes; the hand-off and consent for S3 and S4; the kinds `pkg`, `installer`, `os_setting`,
`reboot`, `link`, `py_env`, `container`; explicit `rollback` steps; `switch_variant` without a new review;
resuming after a restart; the `tar.zst` and `tar.xz` readers; what a `run` step's program may write; system
scope. Every effect on the operating system sits behind a trait, and every test uses a recording fake: the
real implementations are compiled for the six targets and wait for a test machine for their runtime proof
(D-F04-96).

**Owns:** `crates/fire-recipe`; in `crates/fire-types`: `recipe` and `action`. `crates/fire-helper` from M4.
**Depends on:** F01 (the journal, the undo log, the ownership manifest, the lock), F03 (the verified release,
the predicate evaluator, the bounded matcher), F05 (the store and the download), F10 (the one launcher and the
supervisor). F09 calls it; F06 is called from one step kind.

## 1. Why

Before this spec, Fire only reads: the machine, the knowledge base, a model's answer. A plan is where it stops.
This spec is the first code that changes the machine, so it is where the product's central promise is kept or
broken: **the brain selects, Fire acts, and what Fire does is a recipe somebody reviewed** (AGENTS.md rule 3).

Three things can go wrong, and each has cost a product of this kind its users' trust:

- **Something is run that nobody reviewed.** So a step is one of a closed set of kinds, its values are typed, and
  nothing a model wrote, a process printed or a file contained can become an argument, a path or an address
  (D-F04-13, D-F04-16).
- **Something is changed that cannot be changed back.** So every effect is written down before it happens,
  together with its inverse, and the milestone ends by proving the inverse on real files (D-F04-21, D-F04-26).
- **Two specs agree on a name and disagree on what it means.** In a system built as many crates, this is the
  most common serious defect. So every shape that crosses a crate boundary is named once in §3, with its unit and with
  what its absence means, and the one function that decides each thing is named so that nobody writes a second.

The rule that keeps the code honest is the repository's own: **facts in code, knowledge in the knowledge base.**
This crate knows what a download, an unpacked folder and a started process are. It does not know one engine,
one model, one option of any program, or one number that says when something is too much.

## 2. Scope

**In (M3).** `fire-recipe`: reading a recipe from `index/recipes.json` through a type that follows
`recipe.schema.json`; checking it; selecting a variant; resolving parameters; computing the safety class and the
consent flags; building the action list and its preview; executing the step kinds of D-F04-17; the built-in
`store/model` action; journal, undo and ownership records in the order of D-F04-21; the inverses; `fire undo`'s
effect handler; resuming an interrupted run; alternatives after a failed step.

**Not in M3, on purpose.** Each is a decision with a reason, not an omission:

| Not built | Why not in M3 | Comes with |
|---|---|---|
| `fire-helper`, and every step of class S3 or S4 (`pkg`, `installer`, `reboot`, the system kinds of `os_setting`, an external service at system scope) | they need elevation or disrupt the machine, and the first path is a shared computer on which neither is allowed (D-F04-2) | M4 |
| `os_setting` of class S2 (a user environment variable, a login item), `link`, an external service at user scope | they change something outside the state root that a later program reads without knowing Fire wrote it; M3 proves undo on effects it can list file by file first | M4 |
| `py_env`, `container` | no engine of the first path needs them, and each brings a toolchain whose own effects have to be bounded | M4 |
| `ask` | its answer needs the attended run, which is M5; a recipe that asks is not offered until then (D-F04-18) | M5 |
| A variant's explicit `rollback` steps | no recipe uses them yet, and `auto` covers every effect M3 can make | M4 |
| `switch_variant` carried out without a new review | it needs the plan to have listed the other variant's downloads as possible, which the plan does not do yet | M4 |
| Resuming across a reboot | nothing in M3 reboots | M4 |
| A run carried by `fire serve`: started through the local API, followed in the browser while it executes, resumed by starting the server again | it needs the server's first route that starts something — a body, an idempotency key — and the run machine hosted inside the server. M3 proves the run itself, in the one process that is simplest to kill and to resume (D-F04-41) | M5, with the attended setup (F12 names the route) |
| Confining what a `run` step's program may write | it needs an operating-system sandbox per platform; M3 confines the working folder, the environment and the lifetime, and says plainly what it does not (D-F04-33) | M4, with the helper |

**Out, always.** Choosing which recipe runs, and when (F09). Supervising a process (F10). How bytes are
fetched and stored (F05). What a benchmark measures (F06). Routing a request (F11). Writing a recipe, and the
knowledge base's own validator (the knowledge-base repository).

## 3. The names, once

### 3.1 Types that cross a crate boundary

All live in `fire-types` and are the schema source. "Absent" is never zero and never an empty string.

| Type | Meaning | Unit | Absent means |
|---|---|---|---|
| `Recipe`, `RecipeParam`, `RecipeVariant`, `RecipeStep`, `Alternative` | a recipe exactly as `recipe.schema.json` defines it; one member per step kind, each a closed object | — | a required field that is missing is a refusal (`RECIPE_INVALID`); an optional one is `None` |
| `ParamValue` | one resolved parameter: `Enum(String)`, `Int(i64)`, `Bool(bool)`, `FirePath(String)`, `Artifact(KbRef)`, `ModelFile(KbRef)`, `ModelId(KbRef)`, `Port`, `Service(ServiceId)` | a path is relative to the state root, with forward slashes; a port is resolved at start, never earlier | there is no "no value" member: an unresolved parameter is `Unresolved` |
| `Binding` | `{ name, value, from, origin }`: one parameter, its value, the recipe's `from`, and where the value really came from (`default`, `fact:<path>`, `store`, `supervisor`, `brain`, `user`, `builtin`) | — | — |
| `Unresolved` | `{ name, why, fact? }`: a parameter Fire could not give a value | — | it is the absence, said out loud; the action list is not built |
| `Action` | one step with every field concrete. A closed enumeration by kind; it can be made only by `fire_recipe::resolve` | — | — |
| `ActionPreview` | what a person is shown before consent: `{ n, step, kind, safety, consent[], undo, downloads[], writes[], launches?, service?, note? }`, every field typed | `downloads[].bytes` in bytes; `writes[]` paths relative to the state root, or a declared configuration path as the article spells it | `launches` absent: the action starts no program |
| `ActionOutcome` | `{ result, code?, duration_ms, outputs, undo_ref? }` | milliseconds | `code` absent: it worked; `undo_ref` absent: it had no effect to undo |
| `ActionCode` | the closed list of §3.3: why an action was refused or failed | — | — |
| `DownloadFacts` | what one pin means for a download, from the one function of D-F04-7: `{ artifact, bytes, flags[], requires_acceptance?, gated?, restricted?, notes[] }` | bytes | an optional member absent: the pin does not state it. It is unknown, and is never written as `false`; `notes` then holds its "not known" code |
| `Grants` | `{ approval, consent[], max_class }`: what the user, or a policy, agreed to for this plan | — | an empty `consent` grants nothing; there is no "all" |
| `Alternatives` | `{ step, eligible[], default }`: what a recipe declares for a failed step, narrowed to what holds on this machine | — | `default` is `abort` when the recipe declares nothing |
| `UnpackManifest` | every file an `unpack` wrote: `{ artifact, artifact_sha256, files[] { path, bytes, sha256, executable } }` | bytes; paths relative to the unpacked folder | — |

Three types this spec needs from F01 as additions, asked for in §9: `StepRef.id` and `StepRef.phase`,
`UndoAction::RemoveArtifact`, and `Plan.actions_sha256`.

### 3.2 Who writes what, who reads it, and where the bytes are

| Document | Bytes live in | Written by | Read by | Served |
|---|---|---|---|---|
| the recipe | `kb/releases/<n>/index/recipes.json` | F03, when a release is verified | this crate, through the typed door of D-F04-5 | never rewritten |
| the action list a person approves | `runs/<run_id>/review.json`, member `actions` | F09, from `fire_recipe::preview` | F12 for the view, F15 for the terminal | the file's bytes, untouched (D-F09-37) |
| the digest of that list | `runs/<run_id>/plan.json`, `actions_sha256` | F09 | this crate, before the first action (D-F04-20) | `plan.json`, untouched |
| `step`, `result` and `undo` lines | `runs/<run_id>/journal.jsonl` | F09's recorder, at this crate's call (D-F04-21) | this crate to resume; F09 for events; F12; F15 | lines untouched |
| the inverse of an effect | `runs/<run_id>/undo.jsonl` | the same recorder, before the effect | F01's replay, which hands each to this crate | not served in M3 |
| what Fire created | `ownership.jsonl` | the same recorder, before the effect | F17's uninstall (M7) | not served in M3 |
| the unpack manifest | inside the unpacked folder, `.fire-manifest.json` | this crate, `unpack` | this crate ("already in place"), F10's launcher (before a launch) | never |
| a step's captured output | `runs/<run_id>/logs/<n>-<step id>.log` | F10's launcher, for this crate | a person; F12 later | redacted when written |
| the content a `write_file` replaced | `runs/<run_id>/backup/<undo seq>` | this crate | this crate's inverse | never |
| a partial download, a stored artifact | F05's folders | F05 | F05; this crate asks for a path | never over the API |

A reader that serves one of these files serves its bytes, or its text with the layout removed. It does not
parse a document and print it again (D-F09-37 is the rule, and this spec adds no exception to it).

### 3.3 Why an action is refused or fails

`ActionCode` is closed. Each code has one sentence, and the exit code a command ends with when the run stops on
it. The exit codes are proposed once, for all three specs of this milestone, in D-F04-40.

| Code | When | Exit |
|---|---|---|
| `RECIPE_INVALID`, `VARIANT_NONE`, `VARIANT_AMBIGUOUS`, `STEP_KIND_NOT_BUILT`, `SAFETY_CLASS_UNDERSTATED` | the recipe cannot be used on this machine by this build (D-F04-6 … D-F04-9, D-F04-18) | 10, at plan time: the plan is incomplete and says why |
| `PARAM_UNRESOLVED`, `PARAM_OUT_OF_RANGE`, `PATH_REFUSED`, `ARG_MIXED_TEMPLATE`, `PLAN_FACT_NOT_APPLIED`, `DEVICE_NOT_SELECTABLE` | a parameter or a substitution is refused (D-F04-11 … D-F04-15), or the plan's one card cannot be named to the engine (D-F04-117) | 10, at plan time |
| `CONSENT_MISSING`, `CLASS_NOT_ALLOWED`, `ACTIONS_CHANGED` | the executor was asked for more than was approved (D-F04-19, D-F04-20) | 16 |
| `OFFLINE`, `HTTP_STATUS`, `TIMEOUT`, `GATED`, `CONNECTION_NOT_SECURED` | a download could not be had; trying again may work (F05; the last was added by F05's D-F05-30) | 24 |
| `SIZE_MISMATCH`, `DIGEST_MISMATCH`, `HOST_NOT_ALLOWED`, `REDIRECT_NOT_ALLOWED`, `UNPACK_REFUSED`, `MANIFEST_MISMATCH`, `FORMAT_NOT_STATED` | what arrived, or what is on disk, is not what the release pins | 23 |
| `DISK_FULL`, `WRITE_FAILED`, `DEST_EXISTS`, `EXIT_UNEXPECTED`, `ASSERT_FAILED`, `CHECK_FAILED`, `WAIT_TIMEOUT`, `RUN_TIMEOUT`, `BENCHMARK_BELOW` | a step ran and did not come out as the recipe expects (`WRITE_FAILED` was added by F05's D-F05-30) | 14 |
| the codes of F10's `StartError` | a service did not start (F10, D-F10-17) | 50 |
| `CANCELLED` | the user stopped the run (D-F04-30) | 13 |
| `UNDO_OUT_OF_ORDER`, `UNDO_FAILED`, `UNDO_IRREVERSIBLE` | an undo was refused, stopped, or left something it may not touch (D-F04-25) | 15 |
| `ELEVATION_DECLINED`, `ELEVATION_UNAVAILABLE` | an action needs an administrator and the system's prompt was declined, or none could be shown (M4, D-F04-79) | 17 |
| `RELEASE_NOT_VERIFIED` | the helper could not verify the release itself (M4, D-F04-76) | 23 |
| `BEFORE_CHANGED` | what an elevated action would change is not what Fire recorded a moment before (M4, D-F04-75) | 14 |
| `CONFINEMENT_UNAVAILABLE` | a `run` step's folder cannot confine its program, which is therefore not started (M4, F10 D-F10-87) | 14 |

## 4. Decisions

### What the milestone was given

**D-F04-1 — The first path is the machine we have, and the design does not know it.** M3 is proven on one
machine: Windows on x86-64, the processor alone (hardware class `cpu.s`: four cores without the 256-bit vector
extension, and integrated graphics that the class rules do not claim), with the engine and the model that
`fire plan --intent balanced` chooses there — the prebuilt processor build of `engine.llama-cpp` and a
nine-billion-parameter model at four bits, 5.29 GiB. *Reason:* it is the machine the build can reach. Proofs
on a machine with a discrete card wait for a test machine of that family, and a path that can be run, measured and
undone is worth more than one specified for a machine nobody can reach. Nothing in this spec, in F10 or in F11
is conditional on that machine, that engine or that model; other paths follow when their machines exist, by
adding recipes and not code.

**D-F04-2 — M3 carries out only what needs no elevation and changes nothing machine-wide.** The classes are
F01's and are not redefined here: `S0` reads only; `S1` writes only inside Fire's state root and model store;
`S2` is a reversible change outside Fire's root but inside the user's profile; `S3` needs elevation; `S4` is
disruptive. The executor of M3 accepts S0, S1 and S2 and refuses S3 and S4 with `CLASS_NOT_ALLOWED`. Of the
kinds built in M3 only one can be S2: a `write_file` whose destination is a configuration path the subject's
article declares. Everything the first path installs is under the state root; nothing is added to the search
path, the registry, the system's services or what starts at sign-in, because the step kinds that could do so
are not built (§2). *Reason:* a shared computer, and a milestone whose point is to prove undo on effects that
can be listed.

**D-F04-3 — Every effect is journalled before it is applied, and has an inverse.** The order is D-F04-21, the
inverses are D-F04-24, and the proof is the last step of §7: after `fire undo` the state root holds what it held
before the run and, beside that, only the verified model files the run fetched — which are kept unless their
removal is asked for (D-F04-26) — and a test shows both forms by listing files and digests. *Reason:* F01
promised undo in M0 against fake effects; a promise about a person's machine is worth what its proof on real
files is worth.

**D-F04-4 — A download goes through `fire-net` into F05's store, is verified against the pin of the signed
release before anything is unpacked or run, can be resumed, and needs consent.** A `fetch` names an artifact
id and nothing else. A program is never started from a path outside the store's and the recipes' own folders
under the state root (D-F04-33). *Reason:* the pin is the only link between "what was reviewed" and "what is
on this disk"; a download that is used before it is checked breaks it.

### The recipe

**D-F04-5 — The signed schema is the recipe, and the type follows it field for field.** `fire_types::Recipe`
requires what `ever-co/fire-kb/schema/1/recipe.schema.json` requires, leaves optional what it leaves optional,
lists exactly its enumeration members, and refuses a field it does not name — the schema's objects are closed,
so an unknown field is a mistake and not an extension. Three tests hold the line, as F05's do: a table of
contract points compared with the type's generated schema, the same table compared with the knowledge base's
files when `FIRE_KB_SCHEMA_DIR` names a checkout, and every recipe of a real compiled release read through the
typed door when `FIRE_KB_INDEX_DIR` names its `index/` folder. `fire_recipe::read(&RecipeEntry)` is the only
door from `index/recipes.json` to a `Recipe`; nothing else reads the open object F03 carries.

**D-F04-6 — Fire checks a recipe again, itself.** The knowledge base's validator ran before the release was
signed. Fire does not rely on that, for the reason F09 validates a brain's answer twice: a validator with a
bug, or a release compiled by other tools, must not be what stands between a recipe and a machine. `check`
refuses a recipe (`RECIPE_INVALID`, with the field) when: a step id repeats inside a variant; a reference
names neither a declared parameter nor a built-in (D-F04-14); an artifact id is not a pin of the release; a
`service` is not a definition the release carries for the recipe's subject; a `template` or a `body_ref` is not
a file the release's manifest lists; a path leaves its root for some value its parameters may take (D-F04-13);
an `on_failure` key names no step; a `switch_variant` names no variant. A refused recipe is not offered, and
the release still loads.

**D-F04-7 — Fire computes the safety class and the consent flags, and the index may only agree or be
stricter.** The class of a step follows from its kind and its fields:

| Kind | Class |
|---|---|
| `probe`, `http_check`, `ask`, `wait` | S0 |
| `fetch`, `unpack`, `run`, `benchmark`, `py_env`, `container` | S1 |
| `write_file` | S1 when the destination is under the state root; S2 when it is a declared configuration path |
| `service` | S1 for a definition whose lifecycle is `managed`; S2 for `external` at user scope; S3 for `external` at system scope |
| `link` | S2 |
| `os_setting` | S2 for `user_env`, `launchd_env`, and `registry_value` under the user's hive; S3 otherwise |
| `pkg`, `installer` | S3 |
| `reboot` | S4 |

A variant's class is the highest among `steps`, `verify` and `rollback`. When the index states a lower class
than Fire computes, the variant is refused with `SAFETY_CLASS_UNDERSTATED`; when it states a higher one, the
higher is used.

The flags are the knowledge base's four: `licence` when a pin states `requires_acceptance: true`;
`large_download` when a pin's `bytes` is at or above `thresholds.large_download_bytes`; `restricted_licence`
when a pin states a `restricted` that is anything but `none`; `metered_network` when the profile says the
connection is metered.

**An input that is not stated is unknown, and unknown is not "no".** A pin that leaves out
`requires_acceptance`, `gated` or `restricted`; a release that states no large-download size; a profile that
does not say whether the connection is metered: in each case the flag is not raised, the value travels as
absent — never as `false` — through every type up to the preview, and the preview says "not known" with its
code: `ACCEPTANCE_NOT_STATED`, `GATED_NOT_STATED`, `RESTRICTION_NOT_STATED`, and for the other two the codes
F05 and the probe already give. Nothing is decided either way in silence (Q-F04-5). One function of this
crate, `download_facts(pin, release, facts)`, gives a download its flags and its "not known" notes, and the
review's download rows are built from it exactly as the preview is (`AR-F09-10`): two readings of one pin are
how the plan a person reads and the action that runs would come to differ.

**D-F04-8 — A variant is selected by one function, deterministically.** `select(recipe, facts, build)`:

1. every predicate of `requires` must be true and every one of `conflicts` false. A predicate that is unknown
   counts as not holding (D-F03-26), and the facts that were unknown are returned;
2. of the variants whose `when` is true, the one with the highest `priority` is the selection;
3. two at the same priority are `VARIANT_AMBIGUOUS` and nothing is selected: choosing by position would be a
   rule nobody wrote down. Since M4, of variants at the same priority the ones that need no administrator are
   kept and the others passed over first (D-F04-102), and only two that remain are ambiguous;
4. a variant this build cannot carry out is passed over with its reason (D-F04-18).

The answer is a `Selection`: the variant, or every reason there is none. **The plan and the executor call this
one function.** The run has no reading of a variant of its own; that reading lives here (§9, request
`AR-F09-1`), so that the variant a review shows is the variant that runs.

**D-F04-9 — A recipe is offered for a run only whole.** A plan lists a recipe when its engine's article declares
the verb, the release carries it, `check` accepts it, `select` finds a variant, and every parameter resolves
(D-F04-11). Anything less is a blocker on the plan with its code, as the plan shows for a missing recipe; no
part of a recipe is ever run "as far as it goes".

### Parameters

**D-F04-10 — No parameter is free text.** The types are the schema's: `enum` (one of the recipe's `values`),
`int` (inside the recipe's `range`), `bool`, and `ref` of kind `fire_path`, `artifact`, `service`, `model` or
`port`. There is no string type, so there is no parameter into which a sentence, a file name found on the
machine or a line of a program's output could be put.

**D-F04-11 — Where a value comes from is stated by the recipe, and Fire maps no name to a meaning.**

| `from` | Type | The value is |
|---|---|---|
| `plan` or `profile` | `enum`, `int`, `bool`, `ref: artifact` | the fact the parameter names in its `fact` field, read through F03's `Facts` over the profile, the plan and what is installed. Without a `fact` field the parameter is `Unresolved` (`KR-1`) |
| `plan` | `ref: fire_path` | the parameter's `default`, which must be there, with its built-in references filled in (D-F04-14) |
| `plan` | `ref: model` | the stored file of the artifact the caller names as this recipe's model — the slot's, for an engine; the brain's own, for its sidecar: F05 gives the path, and only once the file is verified |
| `plan` | `ref: port` | the port F10 chooses when the service starts (D-F10-12). It has no value before that and is never written into a plan |
| `plan` | `ref: service` | the service instance registered for the slot (D-F04-35) |
| `brain` | `enum`, `int`, `bool` | the brain's `set_param` when F09 asks for one and the answer validates; otherwise the `default`; with neither, `Unresolved` |
| `user` | `enum`, `int`, `bool` | the run's constraint or answer of that name, as F09 hands it over; otherwise the `default`; with neither, `Unresolved` |

A parameter called `threads` is not the number of cores because of its name. If it were, the meaning of a
recipe would be split between a file in one repository and a `match` in another, which is how a margin gets
counted twice. The recipe says which fact it reads; the fact paths are F03's and F06's.

**D-F04-12 — An unresolved parameter is a refusal.** `PARAM_UNRESOLVED` names the parameter, the fact it asked
for and why there was no value: the fact is not reported, the store does not hold the file, the recipe states
no default. No action list is built for that variant. Nothing is ever resolved to nought, to an empty string
or to "whatever the program defaults to".

**D-F04-13 — Substitution cannot add an argument, and cannot leave a root.**

- *Arguments and environment values.* An element of `args`, and a value of `env`, is either a literal with no
  brace in it or exactly one reference, `{name}`. A mixture is refused when the recipe is checked
  (`ARG_MIXED_TEMPLATE`). One reference becomes one element of the argument array; the array is handed to the
  operating system as an array. There is no shell and no command line built by joining strings.
- *Conditional elements.* `{ if: <param>, then: <literal> }` adds its literal when the named `bool` parameter is
  true, and nothing otherwise. The literal follows the rule above.
- *Paths.* A `fire_path` may hold references inside a longer string. After substitution it must be a path F01
  accepts as relative to the state root (no drive, no root, no `..`, not empty), its first component must be
  one of `engines`, `envs` or `models`, and no component may be a name some supported system reserves or
  rewrites: a device name, a trailing dot or space, a colon. These are checked on every system, so a recipe
  means the same thing everywhere. A path that is a root alone is refused too (`PATH_REFUSED`): what a recipe
  makes is under a root, never the root.
- *What may stand where.* A path parameter is rendered into an argument as the absolute path on this machine,
  with this system's separators. An `int` is rendered in decimal. A `bool` appears only as the condition of a
  conditional element. A port appears only in `args`, `env` and a container's port list.
- *What can never be substituted.* Text a brain wrote. Anything a step captured from a program's output
  (D-F04-33). The content of any file. The name of a file found on the machine.

**D-F04-14 — The built-in references are a closed list.** `{pin.build}` and `{pin.version}` are the subject
article's own pin, as the release states it. A recipe that uses the one its subject does not state is refused
by `check`. There are no others in M3.

**D-F04-15 — What the plan was computed for must reach the engine.** The memory plan of a slot rests on facts:
the context it serves (`plan.context`), how many sequences are served at once (`plan.sequences`), and, where a
model is divided between two devices, how much of it is on the better one. A program that is started without
being told one of them runs something other than the plan — the engine of the first path serves four sequences
that share one context unless told otherwise, while the plan may be for one. So before a `serve`
recipe's actions are built, Fire checks that each of those facts is read by a parameter that is used in the
service's `exec` (directly or through the recipe's parameters). One that is not is `PLAN_FACT_NOT_APPLIED`, with
the fact's name, and the recipe is not offered. `plan.sequences` is exempt only where the engine's article
states `capabilities.batching: none`. The list of facts is `fire_types::ServeFacts`, filled by F06 (`AR-F06-1`);
this crate knows that they must be consumed, and not one option of any engine.

### Actions

**D-F04-16 — A step becomes an action, and only an action is carried out.** `resolve(recipe, variant, bindings,
release)` turns each step into an `Action` whose every field is concrete: the pin, the paths, the argument
array, the service definition with its values. `Action` has no public constructor, and the executor takes
nothing else. There is no function in the crate from text to an action, and a test over the crate's sources
keeps it so (A-F04-12). A brain can therefore change which candidate is planned, a parameter the recipe left
open to it, or which declared alternative follows a failure — each an identifier out of a set Fire built — and
nothing beyond that.

**D-F04-17 — What M3 builds, per kind.** "In place" is what makes an action do nothing when it is run a second
time (D-F04-23).

| Kind | Effect | Inverse | Already in place when |
|---|---|---|---|
| `fetch` | one verified artifact in the store (F05) | `remove_artifact` | the store holds the artifact and it verifies |
| `unpack` | one folder, with its manifest inside it | `remove_path` of the folder | the manifest names the same artifact digest and every file matches it |
| `run` | none recorded: the program is reviewed to change nothing outside its scratch folder (D-F04-33) | none | never; it is run again |
| `write_file` | one file | `restore_file`, with the content that was there | the file is there with the bytes this action would write |
| `service` `register` | one folder under `services/` (F10) | `service` `unregister` | never; an instance is new each time |
| `service` `start`, `stop`, `restart` | a process started or stopped (F10) | `service` `stop` for a start; none for a stop | the service is already in the state asked for |
| `probe`, `http_check`, `wait` | none | none | never |
| `benchmark` | rows appended to F06's results, which are records and not effects (D-F04-26) | none | never |
| `store/model` (built-in) | as `fetch`, for the artifact the plan names for a slot | `remove_artifact`, which an undo keeps by default once the file is verified (D-F04-26) | as `fetch` |
| `store/model_folder` (built-in; D-F04-175) | one folder under `store/folders/`, laid out from the build's stored files (F05 D-F05-34) | `remove_model_folder`: the folder and its reference, never a stored file | the store holds the folder whole |

**D-F04-18 — A variant holding anything this build does not carry out is not offered.** That covers a step
kind of §2's table, a class above the run's `max_class`, an explicit `rollback` list, and any of these inside
`verify`. The reason is `STEP_KIND_NOT_BUILT` or `CLASS_NOT_ALLOWED` with the step's id, and it is shown on the
plan. A run never starts a variant it knows it cannot finish.

**D-F04-19 — The executor enforces the class and the consent; the caller's word is not enough.** Every action
is checked against `Grants` before its first record is written: its class against `max_class`, each of its
flags against `consent`. A missing flag is `CONSENT_MISSING` with the flag; nothing is written and nothing is
fetched. An unattended command that was not given a flag stops with exit code 16 before the run's first effect,
and lists what it needs.

**D-F04-20 — What a person approves is the action list, and the run carries out that list or none.** The
preview is derived from the same `Action`s that will run: `preview(&[Action])`. A recipe rendered a second
way for display would be a second reading. F09 records the SHA-256 of the list's canonical JSON in the plan
(`actions_sha256`) when the review is written. Before the first action of `EXECUTE`, and again whenever a run
is resumed, this crate resolves the list again and compares. A different digest — the release moved, a fact
changed, a file the store held is gone — is `ACTIONS_CHANGED`: nothing runs, and F09 returns the run to
`REVIEW`. The port and the per-start secret are not part of the digest; both are resolved at start (F10).

### Effects, the journal and undo

**D-F04-21 — One action, five writes, in this order.**

1. the journal line `step`: the step, its class, and in `outputs` what it is about to do, as identifiers;
2. the undo record: the inverse and the state before, when the action has an effect;
3. the ownership line, when the action creates or changes something;
4. the effect;
5. the journal line `result`: how it ended, how long it took, its outputs, and `undo_ref`.

Each of 1, 2, 3 and 5 is flushed to disk before the next begins (D-F01-16). A stop between any two leaves:

| Stopped after | On disk | What a resume does |
|---|---|---|
| 1 | a step that started and has no undo record | nothing to revert; the action is run |
| 2 or 3 | an undo record for something that did not happen | the inverse is applied, which tolerates that (D-F04-24); the action is run |
| 4 | the effect, whole or in part, and no result | the inverse is applied; the action is run |
| 5 | a finished action | it is not run again |

This crate holds no handle on the journal. F09 hands it a `Recorder` — `started`, `undo`, `owned`, `finished` —
over the run's files; the executor calls it and writes its effects through `fire-state` with the lock it was
lent. So the run's memory has one writer, as it had in M2.

**D-F04-22 — One action has at most one effect and at most one undo record.** That is true of every kind M3
builds, and it is what lets a `result` line point at its inverse with one number. A step kind that would need
two is two steps.

**D-F04-23 — An action whose effect is already in place does nothing, and records nothing to undo.** Its
`result` line says `skipped` with `already: true` and what proved it. This is what makes a second run cheap —
it does not fetch five gibibytes again — and what keeps undo exact: a run undoes what it put there and not what
it found.

**D-F04-24 — The inverses.** Each is one of F01's `UndoAction`s, and each tolerates an effect that never
happened or was already reverted.

| Inverse | Does | Refuses |
|---|---|---|
| `remove_artifact { artifact }` | asks F05 to remove the stored artifact, its reference and any partial download. For a record of the `store/model` action whose file is in the store and verified, the answer is **kept** unless the undo was asked to remove models: nothing is removed (D-F04-26) | an artifact the run's own records do not name |
| `remove_model_folder { artifact, folder }` | asks F05 to remove the folder of that id, with its reference and what a stopped lay-out left beside it; every stored file stays, each for its own record (D-F04-175) | a record that is not its own (`UNDO_FAILED`); a folder whose reference names another build is left, and nothing is removed |
| `remove_path { path, kind }` | removes a file, or a folder and what is in it | a path that is not relative to the state root, or whose first component is not `engines`, `envs`, `models`, `services` or `downloads` |
| `restore_file { path }` | puts back the bytes recorded in `before`, or removes the file when there was none; checks the digest of what it restores | a backup whose digest is not the recorded one (`UNDO_FAILED`); a path that is not under `engines`, `envs` or `models`, not one of the two documents a run replaces (`active.json`, `machine/calibration.json`), and not the declared configuration path the action's own `step` line recorded |
| `service { operation, service }` | stops or unregisters a service instance through F10 | an instance F10 does not hold |

No inverse can name `runs/`, `kb/`, the install record, the settings, a token, the keys, the ownership
manifest or the lock: an undo cannot remove the journal that describes it, nor anything that is the user's
rather than a run's.

**D-F04-25 — Runs are undone newest first.** A later run may rest on what an earlier one installed: it found
the engine in place and recorded nothing (D-F04-23). So undoing a run is refused, with `UNDO_OUT_OF_ORDER` and
the later run's id, while a later run still has **open** effects: undo records that were neither undone nor
kept. This one rule is what lets D-F04-23 stand without counting references.

A kept model (D-F04-26) is not an open effect. A file in the store rests on nothing a run installed, so it
holds no earlier run back, and a run whose every other record is undone counts as undone: it does not "have
effects" for ever because its model was kept. Removing a kept model follows the same rule from the other
side: it is refused while a later run has open effects, because a later run that found the model in place
recorded nothing and may be the one serving it.

`fire undo` with no id undoes the newest run that has open effects; `fire undo --all` undoes every such run,
newest first. Replay is F01's (`fire_state::undo::replay`): last record first, stopping at the first failure,
skipping what the journal already shows as undone; an irreversible record is listed and not attempted. No M3
action is irreversible.

**D-F04-26 — After undo the state root holds what it held before, and the models the run fetched; both halves
are defined.** For any point in the life of a state root, undoing every run made after it leaves, under the
root, exactly the files that were there at that point, each with the same bytes, plus two things and nothing
else.

*The records*, which only grow:

- `runs/<run_id>/` of every run made since, complete: the journal is the audit trail of the undo itself;
- `ownership.jsonl`, which gains one `created` line per thing and one `removed` line when it goes;
- `bench/results.jsonl`: a measurement stays true of the machine after the program that produced it is gone;
- `tmp/`, which is empty when no process holds the lock, and `lock.json`, which is absent.

*The kept models.* A model file that the built-in `store/model` action fetched and the store verified is
**not removed by `fire undo`**. This is the exit of the milestone — "no process and no file except
the kept model store" — and its reason is plain: a model is the one thing a run fetches that is of use
without the rest, and a person who undoes a setup to try another engine should not download five gibibytes
a second time. A kept model stays accounted for in three places, so that "kept" is a fact on disk and not a
file nobody remembers:

- its undo record stays in `undo.jsonl`, not applied. The replay journals it once, as `undo` with the result
  `skipped` and `kept: true`, and lists it in `UndoReport.kept`. Beside F01's "undone", "failed" and
  "irreversible", that outcome — "not applied, on purpose" — is asked for as `AR-F01-9`;
- its `created` line stays in `ownership.jsonl`, with no `removed` line beside it;
- the store's own files for it stay exactly as the fetch left them. F05 names them (`files_of`, `AR-F05-2`),
  and the undo's report prints them with the one command that removes them.

So after a default undo the listing equals the earlier one **plus exactly the files the store holds for the
artifacts the kept records name**. The test computes that set from the records and compares for equality:
"the earlier listing or more" would prove nothing.

*The one way to remove them* is `fire undo --models`. It applies the kept records too — those of the runs it
undoes and those that earlier undos left — under the rule of D-F04-25, journals each as undone and writes its
`removed` line. After it the listing equals the earlier one with nothing beside the records. There is no
second way: a store command that deletes a model, when F05 builds one, applies this same record and does not
go round it (`AR-F05-6`).

*A partial model download is not a kept model.* It is unverified bytes that nothing can load and no catalog
lists, and gigabytes left behind are what an undo is asked to prevent; so the default undo removes it with
everything else. It **is** kept across a failure, a cancel and a kill, where the next attempt resumes it
(D-F04-28): the line is drawn at `fire undo`, not at the failure.

Everything else is an effect and is reverted by the default undo: the engine's archive and every other stored
artifact that is not a model, partial downloads, unpacked folders, service folders, files a recipe wrote,
`active.json`, `machine/calibration.json`. Nothing that was in the root before the run is removed, in either
form. A default undo that keeps a model is complete and exits 0. The test of §7 takes the listings and
compares (A-F04-20).

**D-F04-27 — An interrupted run is resumed from its files alone.** The journal is folded: an action with a
`result` is done; an action with a `step` line and none is in doubt. For an action in doubt its own undo
record, when it has one, is applied and journalled as `undo`; then the action is run. An action that is done
is never run twice. The checks of D-F04-20 come first: a run whose action list no longer matches does not
resume, it returns to review.

**D-F04-28 — A failed action cleans up after itself, and the run does not roll back by itself.** When an
action fails, its own partial effect is removed by its own inverse, so that what is on disk is what the
finished actions put there and nothing half-made. A partial download is the one thing kept: it is content
addressed by its artifact, verified only when complete, and resuming it is the point (F05). The actions
before the failure stay, and the run says what it left and how to remove it. *Reason:* rolling a whole run
back because its last step failed would delete a verified five-gibibyte file that the next attempt needs.
Whether a failed run should offer to roll back at once is Q-F04-3.

**D-F04-29 — After a failure, only what the recipe declared can follow.** `alternatives(variant, step, facts,
attempt)` returns the entries of `on_failure` for that step whose `when` is true (unknown is not true), in the
recipe's order, with the first as the default; a step with no entry has one alternative, `abort`. F09 decides
— a brain's `choose_alternative` out of that set, or the default — and this crate carries the decision out:

| `do` | In M3 |
|---|---|
| `retry` | the step is run again, at most twice per step. `with` changes one parameter by a named transform: `half` (an `int`, halved and rounded down), `minus_<n>`, another value of its `enum`, or the other `bool`. A value that would leave the parameter's range makes the alternative not eligible |
| `skip` | the step is recorded as `skipped` and the next one runs. Allowed only for a step of `verify` |
| `abort` | the run stops as failed (D-F04-28) |
| `amend_plan`, `switch_variant` | the run returns to `REVIEW` with the reason; nothing is switched without a person seeing it (§2) |

The two retries per step are a field of `Limits` (D-F04-39); how many steps may fail in one run is F09's.

**D-F04-30 — A run can be stopped at any moment, and stops clean.** A `Cancel` flag is read between actions
and inside every wait an action can sit in: between two blocks of a download, between two entries of an
archive, while a program runs, while a service is awaited. A cancelled action ends as D-F04-28 describes, with
the result `cancelled`; the run ends `CANCELLED`. A process that is running for the action is stopped by F10
before the result is written.

### The kinds, one by one

**D-F04-31 — `fetch`: an artifact id, and nothing else.** The action holds the pin as the release states it.
F05 fetches; this crate never sees an address, and a recipe has no field in which one could be written. What
may be fetched from where is the release's host policy, which F05 asks before the first request and before
following any redirect (D-F03-37): a host that is not listed for downloads, a path that is not one of its
immutable forms, and a redirect that leaves the list are refused before a byte is written. The hosts a
preview shows are the ones the pin's addresses name, for display. A pin that is a container image or a file
of the bundle is not fetched in M3 (`STEP_KIND_NOT_BUILT` for the first; the second arrives with the kinds
that use it).

**D-F04-32 — `unpack`: into a new folder, whole or not at all.**

- The format is the pin's `format`. It is never guessed from an address or from the first bytes; a pin
  without one is `FORMAT_NOT_STATED`. M3 reads `zip` and `tar.gz`, the formats of the archives the
  knowledge base pins for M3; the other two declared formats follow in M4.
- The archive is unpacked into a new folder beside the destination and renamed into place when every entry is
  written and the manifest is complete. A stop in the middle leaves the destination absent.
- Refused, with `UNPACK_REFUSED` and the entry's index, never its name: an absolute path, a `..`, a link of
  any kind, a device or other special file, two entries whose names differ only by letter case, a name a
  supported system reserves, an entry with the manifest's own name, more entries or more bytes than the bound
  of D-F04-39.
- The manifest is written into the folder as `.fire-manifest.json` before the rename, so the folder and the
  account of it appear together and are removed together: one effect, one path, one undo record (D-F04-22).
- On Linux and macOS a file's mode is what the archive says, reduced to "runs" or "does not run" and to the
  owner's write permission only.
- A destination that exists without a manifest proving it holds the same artifact is `DEST_EXISTS`: this crate
  does not unpack over something it cannot account for.

**D-F04-33 — `run`: a program from a pinned archive, started as an array, watched, and bounded.**

- The program must be a file that an unpack manifest lists as executable. A file that `write_file` wrote, or
  one that is merely under the state root, is not eligible. On Windows a file the system would hand to its
  command interpreter is refused whatever the manifest says.
- Before every launch the program's digest and the size of every file in its manifest are compared with the
  manifest (`MANIFEST_MISMATCH` otherwise). Every digest is compared when an install is verified and when a run
  resumes. **What this is and is not:** it catches a damaged or half-unpacked install. It does not defend
  against a program running as the same user, which can rewrite the manifest too; nothing in user scope does.
- It is started through F10's launcher (D-F10-5): a scratch folder as its working folder, the launcher's
  sanitised environment plus the step's own `env`, no input, its output captured to the run's log through the
  redactor and capped, in a containment that ends it and anything it started when the step or Fire ends.
- It ends by itself or at `timeout_s` (`RUN_TIMEOUT`); a step that states none gets the bound of D-F04-39.
- `expect.exit` is compared with the exit code (`EXIT_UNEXPECTED`). `capture` runs F03's bounded matcher over
  the captured output — without the anchor a predicate needs, and with the same bound on work — and yields a
  count, whether there was a match, or the first match cut to 200 characters. `assert` compares one captured
  value with a literal (`ASSERT_FAILED`). **A captured value is compared and written down. It is never
  substituted into a later step**, so a program's output selects among outcomes the recipe declared and
  carries nothing forward.
- **What is not confined in M3:** where the program writes. A `run` step is reviewed to be free of effects
  outside its scratch folder, and the undo test would catch one that wrote inside the state root; it would not
  catch one that wrote elsewhere in the user's profile. Closing that needs an operating-system sandbox per
  platform (§2).

**D-F04-34 — `write_file`: a template from the release, typed values, and nothing to escape.** The template is
a file of the verified release. A placeholder is `{name}`, where the name is one of the step's own `params` or
of the recipe's; two braces stand for one. Values are rendered as in D-F04-13. A path is written with forward
slashes. A value that holds a character outside letters, digits, space and `. _ - / : ~` is refused
(`PATH_REFUSED`) rather than escaped: this crate does not know whether the file is JSON, YAML or something
else, and guessing the escape is how a value becomes a second key (Q-F04-6, `KR-5`). The file is written
atomically through `fire-state`. What was there is copied into the run's `backup/` folder first and its digest
recorded, so the inverse restores exactly that.

**D-F04-35 — `service`: this crate resolves, F10 acts.** A recipe names a service **definition**, by the
knowledge base's slug. `register` resolves the definition's placeholders from the parameters of the recipe
variant that registers it — a definition has no parameters of its own, and a placeholder that names none of the
recipe's is `RECIPE_INVALID` — and asks F10 for a new **instance**, whose id is F01's `ServiceId`
(`svc_<ULID>`). The two are never the same string and are never called the same thing: a definition is a
`KbRef`, an instance is a `ServiceId` (D-F10-8). Later steps of the same run that name the definition mean the
instance this run registered for the slot. `start`, `stop`, `restart` and `unregister` are F10's.

**D-F04-36 — `probe`, `http_check`, `wait`: reads.** A `probe` evaluates its predicate over the facts as they
are now — the installed set included — and fails with `CHECK_FAILED` when it is not true. An `http_check` is
made only to a service instance this Fire supervises, on the loopback address and the port F10 holds for it,
through F10's `Upstream`; its body is a file of the release; its answer is read up to the bound of D-F04-39
and compared as the schema allows (`CHECK_FAILED`). A `wait` evaluates its predicate until it is true or
`timeout_s` has passed (`WAIT_TIMEOUT`).

**D-F04-37 — `benchmark`: F06 measures, this crate compares.** The action names a service instance and a
benchmark profile of the release. F06 runs it through Fire's own endpoint and returns the rows it wrote. This
crate owns the two journal lines and, where the step states `expect`, one comparison of one metric
(`BENCHMARK_BELOW`).

**D-F04-38 — `store/model`: the one built-in action.** A slot's model file is not a step of any recipe — a
recipe is one verb on one subject, and the same engine serves many models. The plan carries it as a step of
its own, which F09 places after the engine is installed and re-estimated and before it is served. Its step
reference is `store/model`: Fire's built-ins are named `<area>/<action>`, which no recipe id can be, because a
recipe id begins with an article id and an article id has a dot in it. It is carried out exactly as `fetch`.
The knowledge base already reserves `os/reboot` in the same way; that one is M4.

**D-F04-39 — Limits bound the mechanism, and are one value.** `Limits`, with these defaults; none of them says
anything about an engine or a model, so they are code, as F09's and F12's are.

| Limit | Default | Past it |
|---|---|---|
| `retries_per_step` | 2 | the alternative is no longer eligible |
| `run_timeout_default` — a `run` step that states no `timeout_s` | 120 s | `RUN_TIMEOUT` |
| `log_bytes` — captured output kept per step | 1 MiB, the first half and the last half | the middle is dropped and the log says how much |
| `unpack_entries` | 100 000 | `UNPACK_REFUSED` |
| `unpack_ratio` — unpacked bytes over the pin's `bytes`, used only while a pin states no unpacked size (`KR-6`) | 50 | `UNPACK_REFUSED` |
| `check_body_bytes` — what an `http_check` reads of an answer | 1 MiB | `CHECK_FAILED` |
| `capture_chars` | 200 | cut |
| `path_combinations` — the combinations of parameter values one path is checked for when a recipe is checked (D-F04-48) | 4096 | `RECIPE_INVALID`: the path is refused, not checked in part |
| `check_connect` — how long an `http_check` waits for the instance to take its connection (D-F04-62) | 5 s | `CHECK_FAILED` |
| `check_total` — how long an `http_check` waits for the whole answer | 600 s | `CHECK_FAILED` |
| `wait_poll` — how often a `wait` reads its condition again | 100 ms | — : it bounds how late a `wait` sees its condition hold or a cancel, and nothing else |

### Exit codes, once

**D-F04-40 — The new exit codes of M3, for F04, F10 and F11.** Already in use: 0, 1, 2, 3–7, 10, 11, 20–22,
30–34, 37 and 46. F15 reserved 11–19 for run outcomes and 23–29 for integrity; 50–59 is free and is proposed for the
engine and the endpoint. A number is never reused.

| Code | Name | Meaning |
|---|---|---|
| 16 | `approval_needed` | the run stopped before its first effect: the plan was not approved, or a consent it needs was not given. `reason` says which |
| 13 | `cancelled` | the run was stopped by the user; what it had finished is still there |
| 14 | `step_failed` | a step failed and no declared alternative was left; `reason` is the `ActionCode` |
| 15 | `undo_incomplete` | an undo was refused or stopped; `reason` says why |
| 23 | `artifact_integrity` | what arrived or what is on disk is not what the release pins |
| 24 | `download_unavailable` | an artifact could not be fetched; the run can be resumed |
| 50 | `engine_start_failed` | the engine's process did not become ready (F10) |
| 51 | `engine_unavailable` | no engine is serving what was asked for (F11); HTTP 503 |
| 52 | `engine_degraded` | the engine was stopped after restarting too often (F10) |

12 stays reserved for "a reboot is needed" (M4); 17–19, 25–29 and 53–59 stay reserved. *M4:* 12 is claimed as
`reboot_needed` and 17 as `elevation_needed`, both in F15's table (D-F04-79).

**A reserved range is not a claim.** 11 is `pick_refused` (spec F09, D-F09-39), so `approval_needed` is 16. A new exit code is claimed by adding its row to F15's table (`specs/F15-cli/spec.md`) in the same pull request that first names it, proposal or not. In the code two members with one number do not compile; it is the gap between a spec in review and the code that the table closes.

### Which process carries a run

**D-F04-41 — In M3 a run is carried by one process: `fire setup`.** It takes the single-writer lock, carries
the run from its first state to its last — the supervisor and the run's own listener included (D-F10-4,
D-F11-26) — and ends; a run it could not finish is resumed by the next `fire setup` (D-F04-27, `AR-F09-4`).
`fire serve` does not start, carry or resume a run in M3: it has no route that starts anything (§2). While a
server holds the lock, `fire setup` and `fire undo` are refused with `state_locked` and the holder's process
id, and say that the server has to be stopped first; a server started on a root with an interrupted run
serves what is configured — nothing, when nothing was published — and its status says that a run is waiting
to be resumed. *Reason:* the exit demo kills `fire serve` during an install, which assumes the server
carries the run. Hosting a run in the server needs the first writing route of the control plane, a request
body there and idempotency keys, none of which the first path needs to be proven; and what the demo's clause
is about — a run that survives the death of its process — is a property of the run's files, which is proven
on the process that exists (X7) and holds unchanged for the one that follows.

### The types

§3.1 names the types; three things it leaves open are decided here, so that nobody chooses them a second
time.

**D-F04-42 — One name has one exit code, on both sides of the launcher.** `ActionCode` is one flat, closed
list, and the codes of F10's `StartError` are members of it under the same names (`ActionCode::from` maps each
to the member of its name). Two names are used by both specs: `MANIFEST_MISMATCH` and `CANCELLED`. §3.3 gives
them 23 and 13; D-F10-17 has every start code end a command with 50. A name that meant two numbers
would be the defect this milestone is organised against, so the name decides: a program that is not the one
that was unpacked is exit 23 whether the executor or the supervisor found it (X10), a cancel is exit 13 whether
it stopped a download or a start (D-F04-30), and every other start code is 50. `ActionCode::exit_code` is the
one function from a code to its number; F15's table is where a number is claimed.

**D-F04-43 — How "only `resolve` makes an `Action`" is kept by a type that lives in another crate.**
`fire-types` cannot name the crate that may call it. So: the fields of `Action` are private, with accessors; it
has **no** `Deserialize`, `Default` or `From`, so it is never read back from a file, a journal line or a brain's
answer; and its one constructor is `Action::resolved_by_fire_recipe(ActionParts)`, named for its only caller,
hidden from the documentation, and held to that caller by `crates/fire-types/tests/discipline.rs`, which reads
every source of the workspace and fails when any file but `crates/fire-recipe/src/resolve.rs` names it.
`ActionParts` and `ActionBody` are public and can be filled in by anyone; neither is an action, and the executor
takes only `Action`. An action names a service by its **definition and slot**, never by an instance id: the
instance is the one this run registered for the slot (D-F04-35), and the digest of D-F04-20 therefore does not
depend on an id that is new on every run. The members of `ActionBody` are the kinds of D-F04-17 and the one
built-in; a `register` carries a `ServiceSpec`, which is the one shape this crate hands to F10 (D-F10-29).

**D-F04-44 — The vocabularies §3.1 named without listing.**

| Type | Chosen | Why |
|---|---|---|
| `ParamValue` | the members of §3.1 and `ModelId(KbRef)` | the knowledge base added `ref: model_id` for `KR-17`: a model's id as the plan names it, so that an engine serves the model under the name a client asks for |
| `Origin` | `default`, `store`, `supervisor`, `brain`, `user`, `builtin`, or `fact:<path>` with a fact path; written as that one string | the list of §3.1, closed |
| `Unresolved.why` | `fact_not_stated`, `fact_not_reported`, `not_in_store`, `not_registered`, `no_default` | the reasons of D-F04-11 and D-F04-12, closed, so that a view words each once |
| `DownloadFacts.notes` | `ACCEPTANCE_NOT_STATED`, `GATED_NOT_STATED`, `RESTRICTION_NOT_STATED`, `LARGE_DOWNLOAD_SIZE_NOT_STATED` (F05's word for it), `METERED_NOT_KNOWN` | D-F04-7 names three and points at two; the probe reports an unknown fact by its path and has no code of its own for this one, so it is named here |
| `Alternatives.default` | `{ "declared": "<alt>" }` or `"abort"` | a recipe may call an alternative `abort` and make it do something else; the two must not be one string |
| `ActionPreview.undo` | F01's `UndoKind`, which gains `kept` (D-F01-26) | "auto" for a model that a default undo keeps would tell a person something that does not happen |
| `Grants.approval` | F01's `Approval`, optional | absent: the plan is not approved, and nothing runs |

Two shapes are decided when a recipe is **read**, by the type, so that the three crates that read a value cannot
split it three ways: a `Value` is a literal or exactly one reference, and a mixture does not read
(`ShapeError::MixedTemplate`; `check` reports it as `ARG_MIXED_TEMPLATE`); a `FirePath` is split into text,
parameters and built-in references by `FirePath::parts`, and by nothing else. A number in a predicate is F03's
and is held as floating point, so a recipe's `gt: 2` is written back as `2.0`: it is the same condition, and the
digest of D-F04-20 is taken over what this build writes, on both sides of the comparison.

`ServeFacts` (D-F04-15) is typed by F06 (`AR-F06-1`), and D-F04-66 says how it is handed over.

### The model half

The model half of `fire-recipe` is reading, checking, selecting, resolving and previewing. Five things the text
above leaves open, or states in a way the types cannot carry, are decided here; where one changes a sentence
above, it says which.

**D-F04-45 — A place on this machine is never in an action.** D-F04-13 says a path parameter is rendered into
an argument as the absolute path on this machine. That is what the program is handed — but **when it is
started, and not when the action is resolved**. Two things make the other reading impossible. The action
list is built for the review, before anything is fetched, and the store gives a model file's path "only once
the file is verified" (D-F04-11): at review time the path of the slot's model does not exist. And an absolute
path holds where a person's state root is, which would put a user's folder name into `review.json`, into the
digest of D-F04-20 and into every journal line that repeats an action. So an argument, and an environment
value, is one of four things, and `fire_types::service::ResolvedValue` has a member for each:

| Member | Written | Becomes, at the start |
|---|---|---|
| text | a JSON string, used as it is | itself |
| a value only a start has | `{ "late": "{port}" }` | the port, the secret, the secret's file (F10) |
| a path under the state root | `{ "path": "engines/…" }`, relative, forward slashes | the absolute path, with this system's separators — exactly as `exec.bin` does |
| the stored file of an artifact | `{ "stored": "<pin id>" }` | the path the store answers for the verified file |

A `fire_path` parameter in an argument is a `path`; a `ref: model` parameter is a `stored`. The executor
replaces every `stored` with the `path` F05 answers before it registers a service or runs a program, so an
instance's record holds `path`s and never a `stored`, and F10 renders a `path` as it renders `bin`
(`AR-F10-1`, in §9). `ActionBody::Run` carries its arguments and environment values as `ResolvedValue`s too,
where a late value never stands. Consequences, each wanted: the digest of a list is the same on any state
root and before and after its model is fetched; a store that lost a file is found by the `store/model`
action, which is then not "already in place" and fetches again — it is **not** `ACTIONS_CHANGED`, which
D-F04-20 lists as an example and which this decision withdraws; and no plan, review or digest holds a path
of anybody's machine.

**D-F04-46 — The functions, as other specs call them.** The plan's list of functions is the intent; these are
the signatures, and the reason for each difference.

| Function | Differs from the plan in | Why |
|---|---|---|
| `read(&RecipeEntry) -> Result<Recipe, Finding>` | the error is a `Finding` | every refusal of this crate is one shape: a code, a field, a sentence |
| `check(&Recipe, &Release) -> Vec<Finding>`; `check_with(…, &Limits)` | — | — |
| `select(&Recipe, &Release, &dyn Facts, &Capabilities) -> Selection` | takes the release | a variant's class is read from the service definitions, its download total from the pins, and the class the index states from the index |
| `classify(&Recipe, &RecipeVariant, &Release, &dyn Facts) -> Result<Classified, Finding>` | takes the recipe; returns the downloads too; may refuse | the class the index states is found by the recipe's id; `SAFETY_CLASS_UNDERSTATED` is its refusal |
| `resolve(&Recipe, &Selection, &Sources, &Release, first) -> Result<Resolved, Refused>` | takes the `Selection`, not a variant; takes the position of its first action; returns the bindings beside the actions; refuses with findings as well as unresolved parameters | a `Selection` can be made only by `select`, so an action list is built for a selected variant or for none; a plan's list is several recipes' actions and the model's, numbered as one; a refusal that is not a missing value — a path, a plan fact, a step not built — has a code of its own |
| `store_model(slot, artifact, &Release, &dyn Facts, n) -> Result<Action, Finding>` | new | the built-in action of D-F04-38 is an `Action`, and an action is made in one file |
| `preview(&[Action], &Release, &dyn Facts) -> Vec<ActionPreview>` | takes the release and the facts | a download's "not known" notes (D-F04-7) depend on the release's large-download size and on the profile; they are read for those notes and for nothing else, and the recipe is not read at all |
| `canonical(&[Action]) -> String`; `digest(&[Action]) -> Sha256Hex` | — | — |
| `alternatives(&Recipe, &RecipeVariant, step, &dyn Facts, &[Binding], retries, &Limits) -> Alternatives`; `retry_value(…) -> Option<ParamValue>` | takes the recipe, the values the step last ran with, and the limits | whether a `retry` is eligible depends on the parameter's range and its present value (D-F04-29), and on `retries_per_step` |
| `plan_facts_applied(&Recipe, &RecipeVariant, &Release, &[ServeFact]) -> Vec<Finding>` | new | D-F04-47 |

`resolve` runs `check` itself and refuses a recipe with any finding: an action is never made from a recipe
that was not checked, whoever calls. To keep "a preview is derived from the action and from nothing else"
true of the recipe's note, `ActionParts` carries `note`.

**D-F04-47 — `PLAN_FACT_NOT_APPLIED`, until the plan's facts have a type.** D-F04-15 names a list,
`fire_types::ServeFacts`, which F06 fills (`AR-F06-1`) and which is not typed yet, because its third fact has
no name. Until it is, **the caller supplies the list**: `Sources.serve_facts` is a slice of
`ServeFact { role, fact }`, where `role` is `context` or `sequences` and `fact` is the fact's path. This crate
holds neither path, and it does not know a third role. With that list:

- for a `serve` recipe whose subject is an engine, every service a variant registers or starts must use, as
  one whole argument or environment value of its `exec`, a parameter whose `fact` is each listed fact. One
  that is not is `PLAN_FACT_NOT_APPLIED`, with the fact's path as its field. A `sequences` fact is exempt
  only where the engine's article states `capabilities.batching: none`. This is the knowledge base's own
  reading of the rule (`KR-9`), so the two checks refuse the same recipes;
- a recipe of another verb, and a `serve` recipe of a runtime — which is no slot of a plan — are not held to
  it;
- `ServiceSpec.serve` is filled from the same facts, read from the same `Facts`: `context` from the
  `context` fact, absent when the plan does not state one; `sequences` from the `sequences` fact, and a plan
  that does not state it registers nothing (`PARAM_UNRESOLVED`). It is never taken to be one.

When F06 types `ServeFacts`, the slice becomes that type and nothing else here changes.

**D-F04-48 — What the check and the selection refuse beyond the lists of D-F04-6 and D-F04-18.** Each is a
case the lists do not name and a recipe could reach.

- *An artifact named through a parameter is refused by `check`.* The consent a variant needs is computed from
  its pins before any value is known; the knowledge base refuses the same thing for the same reason (`KR-8`).
  `ref: artifact` stays a parameter kind and resolves to a pin's id; no step field of M3 takes one.
- *A parameter stands only where its kind may.* A `bool` only as a condition; a port only in a service's
  `exec`; an artifact and a service instance in no argument; a path's references are `fire_path`, `enum` and
  `int` parameters and the built-ins; the default of a `fire_path` parameter holds built-in references only.
- *A path is checked for every combination of the values its parameters may take* — every value of an `enum`;
  for an `int`, the two ends of its range and every single digit inside it, because a number can complete a
  reserved name only as one digit. A path with more than `Limits::path_combinations` combinations is refused
  rather than checked in part.
- *A benchmark profile the release does not carry* is refused like a template that is not there; so is a
  capture named like a parameter, and an assertion on a value its step did not capture (`KR-4`).
- *Passed over by `select`, with `STEP_KIND_NOT_BUILT`:* a `fetch` whose pin is a container image or a file
  of the bundle (D-F04-31); an `unpack` of a format M3 does not read (a pin with no format is
  `FORMAT_NOT_STATED`, at plan time and not half-way through a run); a `service` step on a definition whose
  lifecycle is `external`; an `http_check` with a multipart body; a `write_file` whose own `params` hold a
  value written out as text, which `ParamValue` has no member for.
- *An external service that states no scope is class S3.* What is not stated is not taken for the gentler of
  the two.
- *Every declared parameter must resolve*, used by the selected variant or not (D-F04-9, read literally).
- *How an action is undone:* `auto` for `fetch`, `unpack`, `write_file` and a service's `register`, `start`
  and `restart`; `kept` for `store/model`; `none` for the rest, a service's `stop` and `unregister` among
  them; `irreversible` for any step whose recipe says so.

**D-F04-49 — The consent flags are Fire's own; the class is the stricter of the two.** D-F04-7 says the index
"may only agree or be stricter". For the **class** that is carried out literally: a lower class in the index
refuses the variant, a higher one is the variant's class, and `select` compares that higher class with what
the run may reach. A recipe whose index entry states no class for a variant is refused: nothing is assumed in
its place. For the **flags** the two tables differ on purpose (the knowledge base's `K-15` lists five places),
so Fire's flags are what `download_facts` computes and the index's are not added to them: adding them would
ask every user for a metered-network consent on every download, which is the question Q-F04-5 answered the
other way. Two inputs D-F04-7 does not cover: a `restricted` the pin states in a word this build does not
know raises `restricted_licence` — it is stated, and it is not `none` — and travels with no typed value and
no "not stated" note; and a conflict whose predicate is unknown does not hold, as D-F04-8 says, with its facts
returned beside the selection so that a plan can show them.

### The executor's first part

What follows covers the order of an effect, undo, resume, cancel and the kinds that need neither a process nor
a service. Each is a place where the decisions above leave a choice, or where building them shows one.

**D-F04-50 — Two archive formats, and a reader small enough to be read.** `tar.gz` is read by the `tar` crate
(its default features off, so nothing of an entry's extended attributes is applied) over `flate2`'s gzip
reader with its pure-Rust backend. `zip` is read by this crate itself: the record that ends the archive, the
entries of its directory and the record before each entry's bytes — some two hundred lines in
`exec/zip.rs` — over the same `flate2` for "deflate" and `crc32fast` for the checksum. *Reason:* what an
unpack needs of that format is three fixed records, and reading them here makes every refusal of D-F04-32 a
line of this crate and not a behaviour of a dependency that has to be found out. The reader refuses what it
does not know rather than guess: the 64-bit form, an archive in several parts, an encrypted entry, any
compression but "stored" and "deflate". Every entry's length and checksum are compared with what the
directory states. The crates are MIT or Apache-2.0, alone or as one of the choices they offer; `deny.toml`
needs no new licence.

*What a program is.* For a tar entry, `UnpackedFile.executable` records whether any execute bit is set.
For a regular ZIP entry, the same rule applies when the archive supplies a Unix mode. A ZIP entry
without a mode counts as a program only when its name ends in `.exe`, ignoring ASCII case (`KR-21`).
On Windows a regular ZIP entry with that suffix also counts when the producer supplied a Unix mode
without execute bits. A cross-built Windows package can carry mode `0644` on all of its files.
This exception changes no Unix permissions and does not apply to a tar entry. All entry checks still
precede classification. A launch still requires the recipe's exact path, the manifest's program mark,
the verified file bytes and the Windows interpreter checks. Existing manifests retain their original marks.

**D-F04-51 — What the executor is handed.** Three traits in `effects`, and one more.

- `Recorder` is the five writes without the effect: `started` (the `step` line; it answers the line's number),
  `undo` (the undo record), `owned` (the ownership line), `finished` (the `result` line). It has two more
  calls. `next_undo` says the number the next undo record will get: F01 names the copy of a replaced file by
  that number (`AR-F01-5`), and the copy is made before the record is written. `reverted` says that an
  action's own inverse was applied — after a failure, or when a resume settles an action in doubt — so that
  the journal shows the record as undone and a later `fire undo` does not apply it a second time.
- **A recorder that answers with an error has not written, and the executor stops there**: no effect, no
  clean-up, no further line (`RunEnd::Stopped`). That is the state a process killed at that point leaves, it
  is what a resume is for, and it is how every row of the crash table is tested without killing anything.
- `Effects::apply(action, grants, recorder, cancel, progress)` carries one action through the five writes and
  answers its `ActionOutcome`. `Executor` is the implementation; `Executor::run` carries a whole list.
- `FactsNow` reads the machine again at the moment an action needs it — whether the connection is metered
  when a download starts, what a `probe` checks, what a `wait` waits for. An action is never judged against
  what the plan remembers of the machine.
- `Cancel` is one flag; `Progress` hears bytes and entries and may ignore both.

`Executor` holds no handle on the journal (D-F04-21). The one place of this crate that does is
`exec::StateRecorder`, the `Recorder` over F01's `Journal`, `UndoLog` and `OwnershipManifest`: it is what a
caller hands in, and F09 may hand its own instead — one that also publishes events, say (`AR-F09-2`). What a
line says about its action is fixed here: the `step` and the `result` line both carry `outputs.action`, the
action's number in the list; a failure carries `outputs.code` and, when there is one, `outputs.detail`; an
action that found its effect in place is `skipped` with `outputs.already: true` and names no undo record.

**D-F04-52 — Where a run is, read from its files.** `Executor::run` is handed the journal and the undo log
as they were read (`History`), and works out the rest.

- *Before the first record.* The list is compared with the digest the plan recorded (`ACTIONS_CHANGED`; a
  plan that recorded none is refused the same way). Then every action that is not finished is checked against
  what was approved (`CONSENT_MISSING`, `CLASS_NOT_ALLOWED`) and against what this build carries out. One
  refusal refuses the list, and nothing at all is written. This holds for a kind that is not built too
  (D-F04-56): a run that cannot finish is not started.
- *An action is finished* when its last `result` line is `ok` or `skipped`; it is never run again. It is *in
  doubt* when it has a `step` line and no result after it. Anything else is run.
- *An action in doubt is put back before it is run again*: if its undo record is there and the journal does
  not show it undone, its inverse is applied and journalled, and the action then starts again from its first
  write. **A download in doubt is the exception**: what arrived of it is exactly what D-F04-28 keeps, so it
  is not removed, and the fetch itself goes on from it or finds the verified file in place. Its first undo
  record stands and accounts for the file either way.
- *A failed action* removes what it had begun through its own inverse and that is journalled, so its `result`
  names no undo record. A download that failed with part of the file kept is the exception once more: its
  `result` names its record, because something of it is left.
- *Cancel* (D-F04-30) is read between two actions, between two blocks of a download, between two entries of an
  archive and at every poll of a `wait`. An action stopped inside is `cancelled` with `CANCELLED` and is
  cleaned up as a failed one is; the same call made again carries on.

**D-F04-53 — An unpack works beside its destination, and its inverse knows where.** The folder an unpack works
in is the destination's name with `.fire-unpacking` after it: beside the destination, so that the rename into
place never crosses a volume, and with a name that follows from the destination, so that the one inverse of
the action — `remove_path` of the destination — removes both. A process killed between two entries leaves
that folder and an undo record written before it; the resume and `fire undo` both end with neither. A
destination is *in place* when its manifest names the same archive and every file the manifest lists is
there with its size and its digest: the action is `skipped` and writes no undo record. Any other thing at the
destination is `DEST_EXISTS`, and that is found before the undo record and the ownership line are written:
Fire does not write down as its own a folder it did not make. A refusal names an entry by its position
("entry 3: …") and never by its name, which is text from outside.

**D-F04-54 — `write_file`.**

- What was there is copied to `runs/<run_id>/backup/<n>`, `n` being the number of the undo record about to
  be written, with its SHA-256 in the record's `before`; "nothing was there" is `existed: false`. A file
  that already holds the rendered bytes is in place.
- `restore_file` puts back only the copy that is its own record's — that path and no other — and only while
  the copy still has the recorded digest (`UNDO_FAILED` otherwise). A record that does not say what was there
  is refused: the inverse does not guess whether to delete. The folder is made again if it is gone.
- A value is rendered as its type says and then held to letters, digits and the characters ` ._-/:~`. A value
  that would need escaping in the file is refused with `PATH_REFUSED` and is not repeated in the refusal:
  this crate escapes nothing, in any format (D-F04-34). A state root whose own path holds another character
  therefore cannot be written into a file by a template; that is a refusal and not a wrong file.
- A write to the settings file is not carried out by this build (`STEP_KIND_NOT_BUILT`). *Reason:* its inverse
  would have to name the settings, and no inverse of this crate may (D-F04-55).

**D-F04-55 — What an inverse may name.** `exec::Inverse` is F01's `UndoEffects` for the three inverses of
D-F04-24, and each is held to a list.

- `remove_path`: a path whose first part is `engines`, `envs`, `models`, `services` or `downloads`.
- `restore_file`: a path under `engines`, `envs` or `models`, or one of the two documents `active.json` and
  `machine/calibration.json`.
- `remove_artifact`: an artifact's id, and nothing else; the store's files are reached in no other way.

A path an inverse is given has at least two parts: a root alone is never what an inverse removes or restores
(`UNDO_FAILED`), so no record can take with it what every run put under a root, and the folder an unpack
works in is never beside a root.

Everything else is `UNDO_FAILED`, by any spelling: `runs/`, `kb/`, `store/`, `tmp/`, the settings, the token,
the keys, the ownership manifest, the lock, a path that goes up, an absolute path, one with a drive or a back
slash. Each inverse succeeds on an effect that never happened and when applied twice. `remove_artifact`
answers *kept* when its record is the built-in `store/model`'s, the store holds the verified file, and models
were not asked for (D-F04-26); a partial download is removed. The `removed` line of the ownership manifest is
written by the inverse itself, straight to the manifest, because F01's replay holds the journal while it
runs; a kept model gets none. `exec::undo_order` is the rule of D-F04-25 as one call: `UNDO_OUT_OF_ORDER`,
naming the later run, while a later run has an effect that is open — and a kept record is not one.

**D-F04-56 — One kind is named and not built yet: `benchmark`.** Its arm answers `STEP_KIND_NOT_BUILT`, and
a list that holds one is refused before its first record (D-F04-52). It waits for F06's entry (`AR-F06-2`) and
is carried out against a running service. (`run` is D-F04-57, `service` and `http_check` are
D-F04-59 to D-F04-63. A `write_file` to the settings stays refused, D-F04-54.)

### The `run` kind

**D-F04-57 — `run`, through the launcher.** D-F04-33 is carried out as written; this is what it leaves open.

- *Which file is a program.* The folder a program is checked against is the nearest folder above it that
  holds an unpack's manifest. The file must be listed there and marked as a program (D-F04-50); on Windows the
  launcher refuses one the system would hand to its command interpreter, whatever the manifest says. A file
  that was never a program — in no unpacked folder, not listed, not marked, a script — is `PATH_REFUSED`: the
  recipe names something it may not. A file that is listed and is not what was unpacked, one that cannot be
  read, and a manifest that cannot be read are `MANIFEST_MISMATCH`: nothing is known about them, and that is
  not a match.
- *The check* is the launcher's `VerifiedProgram::verify`, made immediately before every launch and used up by
  it: the program's digest and the size of every file its manifest lists. **A run that goes on from its files
  compares every digest of every folder it unpacked before it starts anything** (`MANIFEST_MISMATCH`, as a
  refusal of the whole call: nothing is written).
- *Where it runs.* Its working folder is `tmp/<run_id>-<n>`, `n` being the number of the action's `step`
  line: made by the launcher, which puts the home, cache and temporary folders of the environment inside it,
  and removed with the step. Its output goes to `runs/<run_id>/logs/<n>.log`, through the state root's
  redactor, the first and the last half of `Limits::log_bytes` kept. One log and one folder per `step` line,
  so a second attempt at an action never reads the first one's output.
- *What it is given.* The argument array, element for element: text as it is, a `path` as the place on this
  machine with this system's separators, a `stored` as the path the store answers. The launcher's environment,
  built from nothing, and the step's own values. No input.
- *How it ends.* It is waited for in steps of `wait_poll`, so a cancel and the step's time are both seen
  within one. The launcher tells three ends apart, and each is its own code: not started (`SPAWN_REFUSED`,
  `ENV_RESERVED`, or `WRITE_FAILED` when its folder or log could not be made); ended by itself, where its
  code is compared (`EXIT_UNEXPECTED`; a program a signal ended has no code, and none is not nought); ended by
  Fire (`RUN_TIMEOUT`, `CANCELLED`). **Whichever it was, everything the program started is ended through the
  same handle before the action's result is written**; if the system does not report it gone, the result
  says so under `left`.
- *What is written down.* The `step` line names the program and how many arguments it has, never their
  text. The `result` line holds `exit`, `log`, `output_bytes`, `dropped_bytes`, and the captures (D-F04-58).
  A `run` writes no undo record: it is reviewed to change nothing outside its working folder (D-F04-22).

**D-F04-58 — A capture is searched by F03's matcher, and what is not known is not a value.** The matcher is
`fire_kb::pattern::Search`, beside the anchored `Pattern` a predicate uses: the same subset, the same parser,
the same matcher. It is not anchored. The text it reads has lines: `$` is the end of a line, and neither `.`
nor a negated class matches one, so a match stays inside a line. One attempt at one place takes at most the
steps a predicate's match may take (20 000); the whole search takes at most those and 64 more for every
character of the text. A search that reaches either bound stops and says so.

- `count` is how often the pattern matches, matches not overlapping; `present` is whether it matches;
  `first` is the first match, cut to `Limits::capture_chars`, or `null` when there is none.
- When the search gave up, or the middle of the output was dropped because it was longer than a log may be,
  the search has not read everything. What it found is still true — a `present` that is true, a `first` that
  was found. What it did not find is **not known**: a `count`, a `present` that would be false, a `first`
  that would be none. Such a capture has no value; its name is listed under `capture_not_known`.
- `assert` compares one captured value with a literal: `eq` with text, a boolean or a number, digit for
  digit; `gte`, `gt`, `lte`, `lt` with a number, against a count or a first match that is written as a
  number. A value of another kind does not pass, and neither does a value that is not known (`ASSERT_FAILED`).
- A capture's pattern that cannot be read is refused when the recipe is checked. `Search` also refuses a `\`
  before a letter or a digit: this subset has no such escape, and reading `\d` as the letter would make a
  pattern mean something its author did not write.
- **A captured value is written to the `result` line of the step that captured it, and is in nothing else.**
  The action list is resolved, digested and approved before the first action runs and is not changed
  afterwards (D-F04-20), so there is no place a value from a program's output could be put.

### The `service` and `http_check` kinds

**D-F04-59 — A `register` makes its instance before its undo record, and that gap is closed another way.**
The supervisor makes an instance and gives it its id in one call, so the instance exists before a record can
name it: for this one kind the order of D-F04-21 is the `step` line, the effect, the undo record, the
ownership line, the result. What keeps the gap from leaving something nobody accounts for is that an
instance's own record names the run that registered it. A call that finds a `register` in doubt with no undo
record unregisters every instance of its run that no undo record names, before it registers again; and an
undo does the same before it replays (`exec::unregister_unaccounted`, `AR-F09-12`). The order of D-F04-21 is
restored the day the supervisor takes the id from its caller (`AR-F10-5`). Every other service action keeps
the order as written.

**D-F04-60 — A call owns the supervisor of its engines.** `Executor::run` opens the supervisor with
`Purpose::Run` when the first action needs one — a list with no service never opens it — and shuts it down
before it answers, however the call ends: done, failed, cancelled, refused half-way or stopped because a
record could not be written. So a run stops every instance it started (F09's D-F09-54), and an engine never
outlives the call that started it. `Setup` carries nothing of it: the supervisor is made from the state
root, its lock and the release the setup already holds, and its bounds are `Executor::with_engine_limits`.
It is opened, used and shut down on the thread that made the call, which lives as long as it does (F10's
D-F10-40). `Effects::apply`, one action alone, opens and shuts one for that action. The inverse of a
service action applied inside a call goes through the call's own supervisor, which is the one that holds the
process; applied by an undo, it opens one for that inverse and shuts it again.

*What follows for a resume.* The effect of a `start` is a process, and a process ends with the call that
started it. A finished `start` is therefore run again by a later call when something after it is still to be
carried out and no finished `stop` or `unregister` of the same instance stands between: the state it asked
for is not the state the instance is in (D-F04-17). It is the one case in which a finished action has a
second `step` line, and it writes a second undo record, which the inverse tolerates. A call with nothing left
to carry out starts nothing.

**D-F04-61 — `service`.**

- *Which instance.* The `result` line of a `register` says the instance it made, with the definition and
  the slot; every later action of the run that names that definition for that slot means it, in this call
  and in a later one. An action that finds none is `PARAM_UNRESOLVED`.
- *`register`.* Every stored file becomes the path the store answers (D-F04-45; one the store does not hold
  is `PARAM_UNRESOLVED`). The definition is read once more from the verified release for what an instance's
  record does not carry: a lifecycle Fire does not run is `LIFECYCLE_NOT_BUILT`, and a program that replaces
  its own files is `HARDENING_REFUSED`. The instance's probes hold no parameter: `resolve` fills each
  expectation in when the list is made, in the definition's own shape, so the record and the review both
  show the concrete value and the supervisor refuses nothing it is handed. The claim is the plan's
  (F06, D-F06-27). The inverse is `service unregister`, and the ownership line names `services/<id>`.
- *`start`, `restart`.* Through the supervisor, with the run's cancel flag. The port and the per-start
  secret are the supervisor's: neither is in an action, a journal line, an undo record or anything this
  crate writes. The result says `proven` and `loopback_checked` as the supervisor answered them, and
  `port_attempts` when a port was taken by another program on the way. A start that fails is the supervisor's
  code — `ActionCode::from(StartError)` — with how the process ended; its exit while a run is carried out is
  the engine's, 50 (F15, D-F15-13). The supervisor ends what it started before it answers; the inverse,
  `service stop`, is applied all the same and journalled, so the result names no undo record. Already ready:
  nothing is done.
- *`stop`, `unregister`.* The supervisor's. A stop of an instance that is not running does nothing. Neither
  has an inverse.

**D-F04-62 — `http_check`.** One request, to the instance this run registered for the definition
and the slot, on the loopback address and the port the supervisor holds, through `fire_net::loopback`, with
the instance's secret presented as the definition's `api.auth` says. An instance that is not ready is not
asked (`CHECK_FAILED`). The body is a file the release's manifest lists, and nothing else. The answer is read
up to `check_body_bytes` and compared as D-F04-36 says: the status, then one member at a dotted path. A
failure says what was expected and what came — the status, or that one member, text cut to `capture_chars`,
a list or an object named as such — and **never the body**, nor why a connection failed, which would name
the port. Two bounds are in `Limits` (D-F04-39): `check_connect`, 5 s, and `check_total`, 600 s — what a
definition's own proof is given, because the longest thing a check asks is a first generation. A cancel is
not seen while a check waits for its answer; it is seen when the check ends (`AR-F10-6`).

**D-F04-63 — The release, as a start reads it.** The supervisor is handed `ReleaseFiles` over the verified
release the run was resolved from: `body` answers a file the release's manifest lists, for the release the
instance was registered from, and nothing else. `fixes` answers nothing: F03 has no matcher for the signals
a troubleshooting article declares (`AR-F03-8`), and no article is better than a guessed one.

**D-F04-64 — The executor says what it starts, and a check may be asked of the run's endpoint** (F09,
D-F09-63). `Executor::with_endpoint` hands the executor a `RunEndpoint`. After every
`service` action the executor tells it how the instance is now — the port and the secret of the start, or
that nothing of it runs — and when the call ends it tells it that every instance has stopped. Before an
`http_check` it asks where the check goes: `Instance`, as before; `Endpoint`, with a loopback port, a key
and the model to name, in which case the request's body is the release's own JSON object with `model` set
and the result's outputs gain `through: endpoint`; or `Unavailable`, which fails the check with
`CHECK_FAILED` and the reason. Neither a port nor a key is written anywhere. An executor with no endpoint
sends every check to the instance.

**D-F04-65 — `register` keeps the order of the five writes, and a check sees a cancel** (replaces the
order of D-F04-59). The supervisor hands out an id that is nothing yet
(`Supervisor::reserve`); the undo record and the ownership line name it; then `register_as` makes the
instance. A process that ends between the record and the instance leaves a record that names nothing: an
undo applies it to no effect, because an unregister of an id nobody has succeeds and changes nothing, and
a run that goes on takes it back before it registers once. A register the supervisor refuses journals its
record as taken back. `unregister_unaccounted` **stays**, for a run an older build left: a run made with
this order cannot leave an instance its undo log does not name, and one made with the order of D-F04-59 can. An `http_check` asks
through `loopback::ask_unless` with the run's cancel and ends `CANCELLED` when the flag is set while it
waits. A `start` that finished is carried out again by a run that goes on with something after it left,
and `restart`, `stop` and `unregister` are carried out as steps; each has its test.

**D-F04-66 — What a plan's memory rests on is handed over typed** (replaces the list of D-F04-15 and
D-F04-47). `Sources.serve` is F06's `ServeFacts` — the context of one sequence and the
number of sequences, as the memory plan states them — and not a list this crate's caller makes of
roles and fact paths. `plan_facts_applied` asks that a `serve` recipe hands on each fact `ServeFacts`
**states**, by the names `ServeFacts::CONTEXT` and `ServeFacts::SEQUENCES`; `resolve` writes the typed
values into the instance's `serve`, so nothing is parsed out of a fact or rounded. A plan that does not
state its sequences is still `PARAM_UNRESOLVED`, and never read as one. The parameters of a recipe go on
reading the same figures as facts, which whoever supplies the facts makes from the same `ServeFacts`.

**D-F04-67 — A retried value, and an action opened again** (D-F04-29 in the code).
`Origin::Retry` is where a value came from when a declared `retry` changed it. `Sources.retried` holds such
values for one recipe by parameter name; each stands before every other source, and is checked against the
parameter's range once more. A retry that changes a parameter can change actions that **finished** before
the step that failed — a `register` whose specification names the parameter, for one. Such an action is
opened again by `exec::reopen`: its undo records that no line reports as undone are applied, last first,
through the inverses an undo uses, each journalled as undone, and then one `note` line names the action with
`reopened: true`; the executor's fold reads that line as "to be carried out again". `exec::skip` records an
action a declared `skip` passes over as its `step` and `result` lines with the result `skipped` and the
output `skipped_by`, so that the fold counts it done. The executor itself decides nothing after a failure:
it ends the call with `RunEnd::Failed`, and the run (F09) decides.

**D-F04-68 — An undo leaves no empty folder an effect made.** After `remove_path`, `remove_artifact` and a
`restore_file` that removes a file, the folders above what was removed are removed while they are empty,
from the nearest up, and the walk stops at the first that is not empty, or below a root folder
(`engines`, `store`, `services`, …), which stays. A folder that holds anything is never touched.

**D-F04-69 — How row X7 is proven.** Through the built binary: `fire setup` with
`--download-rate` holding the engine's archive for about half a minute is killed by the test's handle once
its events say the archive's fetch has begun. The lock is free, the run stands in `EXECUTE`, nothing of it
runs; the next `fire setup` carries the same run on, the fetch finishes once, and the run ends `DONE`; the
root then holds what an uninterrupted setup leaves (compared, after an undo of everything, with a new
setup's, the instance's folder and `active.json` aside, since they name the run). The **unpack** half is not
made through the binary: the test's archive unpacks in milliseconds and no event can say the command is
inside it before it is over; the executor's tests stop a run after each of the five writes and kill a
process mid-run, and resume both. The real engine's archive takes about ten seconds to unpack, so the demo
can catch it.

**D-F04-70 — A document a run replaces whole, as an effect that is no action of its list** (F09;
F06 D-F06-40, D-F06-41; F10 D-F10-61). `Recorder::replace(step, path, outputs, make)` is the five writes of
D-F04-21 around an effect the caller makes: the `step` line (a built-in step, `write_file`, S1), a copy of
what was there under the run's `backup/<undo seq>`, the undo record `restore_file` with what was there before,
the ownership line (`created` or `changed`), `make`, the `result` line with the undo record — `outputs` on
both lines. When `make` fails, the record is closed by its own inverse, journalled as an `undo` line, and
the `result` says `failed` with why; the run goes on. `StateRecorder::publish` (`active.json`) is the same
call with a write of the bytes as its effect; the run uses it for `calibrate/machine` in `BENCH` and
`tune/keep` in `TUNE`. A recorder that keeps no files refuses before anything is made.

*Where `restore_file` reaches* (D-F04-24 amended): beside the folders a recipe writes in and the two
documents a run replaces (`active.json`, `machine/calibration.json`), the record of an instance,
`services/<service_id>/service.json` — nothing else of that folder, and no folder that is not an instance's.
An instance whose folder is gone has no record to put back: the inverse then succeeds and writes nothing, so
that an undo never makes a file no run owns.

*Placing stored files* (D-F04-45): `exec::placed(dir, release, spec)` turns every stored file of a
specification's arguments and environment into the path the store answers. `register` writes what it gives
into an instance's record, and a trial of a tuning starts the instance from what it gives; a file the store
does not hold is `PARAM_UNRESOLVED`, as before.

*The run's own work in a state* (D-F09-68 extended): `InState::entered` is handed the run's `Cancel`, and
`Engaged` gains `spec`, `trial`, `restart` and `retune` — each a call on the supervisor the executor owns,
said to the run's own endpoint as an action's start is. After the work of a state, a cancel that was set
during it ends the call (`RunEnd::Cancelled`) before the next action.

## 5. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Selecting, resolving, the class, the preview | identical | identical | identical |
| A path rendered into an argument | `C:\…\engines\…`, back slashes | `/…/engines/…` | `/…/engines/…` |
| Path components refused | device names, a trailing dot or space, a colon — refused on all three, so one recipe means one thing | the same list | the same list |
| What `unpack` keeps of a file's mode | nothing: the system has no such bit | runs or not; owner-writable | the same |
| A program that may not be a `run` target | a file the system would give to its command interpreter | — | — |
| A replaced folder | renamed into place; retried while another process holds it, as F01's atomic write is | renamed, then the parent is flushed | the same |
| A downloaded program the system blocks | reported as the launch failure it is, with the system's own code; never worked around | — | the system's quarantine mark is not removed: a program that will not start is reported (Q-F04-8) |

Nothing differs between x86-64 and ARM64. **Not on a platform, on purpose:** nothing in M3.

## 6. Acceptance criteria

Every criterion is a test. "The binary" is the built `fire` run as a process against a scratch state root.

- **A-F04-1** The contract points of `Recipe` and its parts agree with `recipe.schema.json`
  (`FIRE_KB_SCHEMA_DIR`) and with the type's generated schema; an unknown field, a missing required field and
  an unknown enumeration member are each refused.
- **A-F04-2** Every recipe of a real compiled release reads through `fire_recipe::read`
  (`FIRE_KB_INDEX_DIR`); the recipes the knowledge base carries are among them.
- **A-F04-3** `check` refuses, each with its field: a repeated step id, an undeclared reference, an artifact
  that is no pin, a service the release does not carry, a template that is not in the manifest, a path that
  leaves its root for a value a parameter may take, an `on_failure` key that names no step.
- **A-F04-4** For every step kind and every field that moves the class, Fire's class equals the table of
  D-F04-7. A variant whose index entry states a lower class is refused with `SAFETY_CLASS_UNDERSTATED`.
- **A-F04-5** `select` over the recorded profiles picks the same variant in any order of the file; two variants
  at one priority select nothing; a `requires` over a fact the profile does not report selects nothing and
  names the fact.
- **A-F04-6** The variant `fire plan` shows and the variant `fire setup` runs are the same value from the same
  function, for every machine of the evaluation set.
- **A-F04-7** A parameter with no `fact`, a fact the machine does not report, and a `brain` parameter with no
  default and no answer are each `PARAM_UNRESOLVED`, and no action list is built. No resolved value is ever
  nought or empty because its source was missing.
- **A-F04-8** For every value an `enum` or `int` parameter of a fixture recipe may take — values that begin
  with a dash, hold a space, a quote, a path separator or `..` among them — the argument array has exactly the
  declared number of elements, and every path is under its root or the action list is refused.
- **A-F04-9** A recipe with a mixed argument element is refused when checked. A captured value is in the
  journal and in no later action.
- **A-F04-10** A `serve` recipe whose service does not read `plan.sequences` is refused with
  `PLAN_FACT_NOT_APPLIED`; the same recipe is accepted when the engine's article states `batching: none`.
- **A-F04-11** With the fixture recipe of §7, the argument array the engine's process was started with holds
  the value of `plan.sequences` and of `plan.context`, read from the service's record.
- **A-F04-12** The sources of `fire-recipe` name no process, no socket and no shell outside the modules that
  call F10 and F05, and hold no function from text to an `Action`; without its `exec` feature the crate links
  neither F10 nor the network. Asserted by a test that reads the sources and the manifest.
- **A-F04-13** The sources hold no engine name, no model name, no option of any program and no number that
  reads as a judgement about a machine (`tests/discipline.rs`).
- **A-F04-14** An action whose flag is not granted, and one above `max_class`, write nothing and fetch nothing.
- **A-F04-15** A run whose action list differs from the digest in its plan runs nothing and returns to review.
- **A-F04-16** For a run stopped after each of the five writes of D-F04-21, for each kind with an effect, a
  resume ends with the files an uninterrupted run leaves, and no finished action has a second `step` line.
- **A-F04-17** Every `result` line with an `undo_ref` points at an undo record whose `seq` in its log is lower
  than any later record's, and whose `journal_seq` is the action's `step` line.
- **A-F04-18** A second run on a root where everything is in place fetches nothing, unpacks nothing, and
  writes no undo record for those actions.
- **A-F04-19** Each inverse applied twice, and applied when its effect never happened, succeeds and changes
  nothing the second time. An inverse naming `runs/`, `kb/`, the settings, a token, the keys, an absolute
  path that no `step` line recorded, or `..` is refused.
- **A-F04-20** The undo invariant of D-F04-26, through the binary, in both forms. After `fire undo`: the
  listing of the state root (path, size, SHA-256) equals the listing before `fire setup` **plus exactly** the
  files the store names for the artifacts of the kept records — the set is computed from the records and
  compared for equality — outside the records, and no record is missing. After `fire undo --models`: it
  equals the listing before `fire setup` outside the records. A partial model download is in neither.
- **A-F04-21** Undoing an earlier run while a later one has open effects is refused with
  `UNDO_OUT_OF_ORDER`.
- **A-F04-22** Hostile archives — an absolute entry, `..`, a link, two names that differ by case, more entries
  than the limit, a ratio above the limit — are each refused, leave no file outside the temporary folder, and
  leave no temporary folder.
- **A-F04-23** A program whose bytes changed after it was unpacked is not started (`MANIFEST_MISMATCH`).
- **A-F04-24** A step that fails leaves no partial effect; the actions before it are intact; a failed download
  leaves its partial file and nothing else.
- **A-F04-25** `retry` with `half` and with `minus_<n>` changes exactly that parameter, stops at the range's
  end, and is not offered a third time. A `when` over an unknown fact is not eligible.
- **A-F04-26** Cancelling during a download, during an unpack and during a `run` ends the run `CANCELLED` with
  exit code 13 and no process left.
- **A-F04-27** The path test of §7 passes on Windows x86-64, and `cargo clippy -p fire-recipe` is clean for
  `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`.
- **A-F04-28** A kept model and the order of undo. Run A fetches a model and is undone: the model is kept,
  A has no open effect, and a run older than A can be undone. Run B then finds the model in place and writes
  no undo record for it; undoing B leaves the model. `fire undo --models` while B has open effects is
  refused with `UNDO_OUT_OF_ORDER`; after B is undone it removes the model through A's record, and A's
  journal and the ownership manifest say so. A partial model download is removed by the default undo.
- **A-F04-29** A pin that leaves out `requires_acceptance`, `gated` or `restricted` raises no flag, reaches
  the preview as absent with its "not known" code, and is serialised as `false` nowhere; the review's
  download row for the same pin says the same, because both come from `download_facts`.

## 7. The first path, as a test through the built binary

One test, in two forms that share every step.

- **The path test** runs on every pull request. It uses the built `fire`, a scratch state root, a release
  built and signed in the test by the knowledge-base client's own builder and synced with `--kb-source` and
  `--kb-keys` as the command's tests already do, and a **stand-in engine**: a small program of this workspace,
  never shipped, that listens where it is told, answers the readiness and completion routes its fixture
  service declares, and can be told to fail in each way below. Its archive and a small file standing for a
  model are read from a folder through `--artifact-source` (asked of F05 as `AR-F05-4`): the transport is
  replaced, and the size and digest checks are not.
- **The demo** (`scripts/demo-m3.ps1` and `.sh`) is run by a person on a reference machine against the
  published release, with the real engine and the real model, and its transcript is kept. The steps a pull-request run cannot make — a network that goes away — are
  made by hand there.

`S0` is the listing of the state root (path, size, SHA-256) after `fire state init` and `fire kb sync`.

| # | Step | Observed |
|---|---|---|
| E1 | `fire plan --intent balanced --json` | exit 0. The review's `actions` lists every action in order with its class (none above S1 on this path), its downloads with the pin's bytes, its consent flags, and how it is undone. The root gains one run folder and nothing else |
| E2 | `fire setup --intent balanced`, with no terminal and no `--yes` | exit 16 `approval_needed`. No stored artifact, no partial download, no connection opened |
| E3 | `fire setup --intent balanced --yes`, for a plan that needs `large_download` | exit 16 with `reason: CONSENT_MISSING` and the flag named. Nothing fetched |
| E4 | `fire setup --intent balanced --yes --consent large_download --events ndjson` | the events, in order: the engine's archive fetched (its stored bytes equal the pin's `bytes`, its digest the pin's `sha256`, the partial file gone), unpacked (the folder and its manifest), verified (one log per `run` step); the calibration and the re-estimate (F06, F09); the model fetched; the service registered and started (F10: a process, one loopback port, ready); the load recorded; the benchmark's rows appended, each with the measurement, the estimate the plan showed and what the machine was doing (F10, F06); the tuning, inside its time box, leaving one row per configuration it tried in the run's tuning document, and printed as a table when the command ends (`AR-F06-8`); a real completion through Fire's endpoint (F11); `active.json` written; exit 0 |
| E5 | after E4 has exited | no process that the run started is alive. Every action with an effect has its undo record before its result. The service's record shows the arguments the engine got, with the plan's context and its one sequence among them |
| E6 | `fire serve --port 0 --json`, then requests | F11's and F10's steps: the engine is started by the server, a completion answers with a data-plane key and streams, the engine's own port is not the contract, and stopping the server stops the engine (F10 §7, F11 §7). And the tuning chart: `GET /fire/v1/runs/{run_id}/tuning` returns the tuning document's bytes untouched, and the plan view draws one mark per row of it (`AR-F12-10`, `AR-F13-2`) |
| E7 | `fire undo`; then `fire undo --models`; then `fire undo` | the first: exit 0; the report names the kept model's files and the command that removes them; the listing equals `S0` **plus exactly those files**, outside the records of D-F04-26; the model's undo record is journalled once as kept and its ownership line stands. The second: exit 0; the listing equals `S0` outside the records, with nothing beside them. The third says there is nothing to undo. No process after any of the three |

The failures. After each, `fire undo --all` is run — every run with open effects, newest first — and the
listing compared with `S0` plus exactly the model files the kept records name, which is `S0` alone wherever
the failure came before a model was verified. Then `fire undo --all --models` is run and the listing compared
with `S0` alone. **Undo is proven after every one of them, in both forms, not once.**

| # | Injected | Observed |
|---|---|---|
| X1 | the network goes away half-way through the model's download | exit 24 `download_unavailable`. The partial file holds what arrived. `fire setup` again resumes the same run and asks only for the rest; the finished file's digest is the pin's. *(Crate test with a scripted transport; by hand in the demo.)* |
| X2 | the bytes served are not the pin's: another digest; then one byte more than `bytes` | exit 23, `DIGEST_MISMATCH`, then `SIZE_MISMATCH`. No stored artifact, no partial file kept, nothing unpacked, no program started |
| X3 | the pin's host is not in the release's policy; then a redirect leaves the list | exit 23, `HOST_NOT_ALLOWED`, then `REDIRECT_NOT_ALLOWED`. Not one byte written. *(Crate test.)* |
| X4 | the port chosen for the engine is taken before it binds; then `fire serve --port <taken>` | the first is not a failure: the start is tried again on another port and the journal says so. The second is exit 46 `ADDRESS_IN_USE`, and no engine was started |
| X5 | the engine exits while loading | the wait ends when the process ends, not at the readiness timeout. Exit 50 `engine_start_failed` with the exit code and where the log is; with a declared `retry`, a second start with the changed parameter, journalled |
| X6 | not enough memory: the plan's claim exceeds what is free now; then the engine dies at load with a signal a troubleshooting article declares | the first: no process is started, `MEMORY_NOT_AVAILABLE` with both figures. The second: exit 50 with that article's id, and the recipe's alternative offered |
| X7 | `fire` is killed during an unpack, and during a download held slow by a rate cap | the lock is free and no engine is alive. `fire setup` resumes the run: the action in doubt is reverted and run once; finished actions are not run again; the final listing equals an uninterrupted run's |
| X8 | the volume fills during a write | exit 14 with `reason: DISK_FULL`. The partial effect is gone, the earlier ones intact, the partial download kept. *(Crate test with a writer that reports a full disk; the plan-time refusal for a file that cannot fit is F09's and is checked here too.)* |
| X9 | the run is cancelled during the download | exit 13 `cancelled`. The partial file is there, no process is. A new `fire setup` continues from it |
| X10 | one byte of the unpacked program is changed | the next launch is refused, exit 23 `MANIFEST_MISMATCH`; nothing is started |
| X11 | an archive with an entry that leaves its folder | `UNPACK_REFUSED`; no file outside the temporary folder; the temporary folder gone. *(Crate test.)* |
| X12 | `fire undo` of an earlier run while a later one has effects | exit 15 with `reason: UNDO_OUT_OF_ORDER` and the later run's id |

### The exit demo, clause by clause

M3's exit demo is one sentence. Each of its clauses is proven by a step above, or is proven
differently for a stated reason.

| Clause of the demo | Proven by |
|---|---|
| on the Windows + NVIDIA reference laptop | **differently:** on the machine the build can reach — Windows on x86-64, the processor alone (D-F04-1). The card's path waits for a test machine of that family, and follows by recipes and not by code |
| a shared machine: no driver change, no reboot, everything inside Fire's folder | D-F04-2; E1 (no action above S1); E7 (the listing) |
| `fire setup` from a clean state | E4, on `S0` |
| installs and hash-verifies the engine | E4 (the stored bytes and digest equal the pin's); X2; X10 |
| calibrates, re-estimates | E4: the calibration and the checkpoint each leave their line in the journal. What they compute is F06's and F09's |
| downloads the model (resume proven by killing the download half-way) | X7: the process is killed during a download held slow by the rate cap, and the next `fire setup` asks only for the rest. X1 for a network that goes away |
| serves it | E4 (the service started, ready and proven); E6 |
| benchmarks | E4 (the rows, with the load beside them) |
| tunes and draws the tuning chart | E4 (the tuning document) and E6 (the resource, and the chart in the plan view), by `AR-F06-8`, `AR-F12-10` and `AR-F13-2` (Q-F04-12) |
| a request to `/v1/chat/completions` on Fire's endpoint answers | E6.3 and E6.4 (F11 §7); and inside E4, the run's own verification |
| killing `fire serve` during install and restarting resumes the run | **differently:** X7 kills `fire setup`, because in M3 that is the process that carries a run and `fire serve` cannot start one (D-F04-41, §2). The resume reads the run's files alone (D-F04-27), so it is the same code when the server carries a run |
| estimate and measurement are both recorded | E4: the plan holds the estimate, and each row the benchmark writes holds the measurement beside the estimate that was shown (`AR-F06-2`) |
| `fire undo` leaves no process and no file except the kept model store | E7, in both forms (D-F04-26) |

## 8. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F04-1** | The schema has no field that says which fact a `plan` or `profile` parameter reads; a recipe would have to rely on the parameter's name. | Fire maps no name to a meaning (D-F04-11): such a parameter is unresolved until the recipe states `fact`. Asked of the knowledge base as `KR-1`, and it is the one request the first engine recipe cannot be written without. |
| **Q-F04-2** | Is a slot's model fetched by a built-in action, or by a `fetch` step of the engine's `serve` recipe with an artifact parameter? The index's `download_bytes` speaks of "the largest value of each artifact parameter", which suggests the second. | The built-in (D-F04-38): the review lists the model as a download of the plan and not of a recipe, and a recipe per model, or a fetch repeated in every engine's recipe, states one fact many times. Asked of the knowledge base (`KR-8`): what that sentence of the index means. |
| **Q-F04-3** | Should a failed run offer to roll itself back at once? | No in M3: it keeps what it verified, says what it left, and `fire undo` removes it (D-F04-28). An attended run can ask in M5. |
| **Q-F04-4** | Does `fire undo` remove the model the run fetched? | No, by default: the exit demo ends with "no process and no file except the kept model store", and that is the rule (D-F04-26). The kept model is accounted for by its undo record, its ownership line and the store's own files, and `fire undo --models` removes it. A model that was there before the run is never touched, in either form. |
| **Q-F04-5** | A flag whose input is not known — no large-download size in the release, a connection the probe cannot call metered or not. | Not raised, and shown as not known with the existing codes. Raising it on "unknown" would ask every user of a platform where the probe cannot tell. |
| **Q-F04-6** | `write_file` does not know the format of the file it writes, so it cannot escape a value for it. | It refuses a value that would need escaping (D-F04-34). Asked of the knowledge base as `KR-5`: a `format` on the step, so that values can be encoded for the format instead of refused. |
| **Q-F04-7** | May an argument mix a literal and a reference, as `--name={value}` needs? | No in M3 (D-F04-13). An engine that takes only that form needs a typed pair in the schema (`KR-3`), not string joining. |
| **Q-F04-8** | On macOS a downloaded program carries the system's quarantine mark and may be refused at first launch. | Reported as the failure it is. Removing the mark is a change to how the system treats a file and belongs with signing and notarisation (F17), not with a recipe step. |
| **Q-F04-9** | Should `ask` be carried out in M3 with the question left unanswered? | No: a recipe that asks is not offered until a run can be attended (§2). No recipe of the first path asks. |
| **Q-F04-10** | The two retries per step: code or knowledge-base policy? | Code, in `Limits`, as F09's limits are: it bounds the mechanism. If measurements show it should differ per recipe, it becomes a field of `on_failure`. |
| **Q-F04-12** | The exit demo "tunes and draws the tuning chart". Tuning is F06's, the resource F12's and the chart F13's; none is in the three specs of M3's first path (F04, F10, F11). Is the chart in M3? | In M3. It is asked for as `AR-F06-8` (the tuning rows as a document of the run), `AR-F12-10` (the resource that serves its bytes) and `AR-F13-2` (the chart, read-only). The path test observes the document and the resource (E4, E6); the drawing itself is proven by F13's own test over a recorded document and by the demo's transcript. If F13 does not draw it in M3, the document and the resource are still there and the terminal's table stands in for the chart, said as such in the demo. |
| **Q-F04-11** | Three things are called `verify`, and two each `benchmark` and `tune`: a state of the run, the verb of a recipe, and — for `verify` — a list inside every variant. Which runs when? | A variant's `verify` list runs at the end of that variant, inside the same plan step, and its failure is that step's. A recipe whose verb is `verify`, `benchmark` or `tune` is a plan step of its own, which F09 places in the state of the same name. A state whose engine declares no such recipe does only what is Fire's own there: F10's proof, and F06's profile for the slot. Asked of F09 as `AR-F09-2`, since the order of a plan is F09's. |

## 9. What this spec needs from its neighbours

Requests, numbered. The receiving spec makes the change in its own text and code; this spec adds at most a
one-line pointer there.

**To F01 — types first, before any M3 code.**

- `AR-F01-1` `StepRef` gains `id` (the step's id in its recipe; optional for old lines) and `phase`
  (`steps`, `verify`, `rollback`). `on_failure` and the knowledge base's run log are keyed by the id, and `n`
  alone cannot say whether the second step is of `steps` or of `verify`.
- `AR-F01-2` `UndoAction` gains `remove_artifact { artifact }` (D-F04-24). `drop_reference` is defined for a
  file Fire did not create and says the file is never touched; a fetched artifact is the opposite case.
- `AR-F01-3` `Plan` gains `actions_sha256` (optional; D-F04-20), and `PlanStep` gains a way to be the built-in
  `store/model` step: `recipe` stays the reference, `variant` becomes optional. `PlanSlot.variant` becomes
  optional too, which F09 already asked for (Q-F09-14).
- `AR-F01-4` `fire-types` gains the modules `recipe` and `action` with the types of §3.1, and their schemas.
- `AR-F01-5` The layout's comment for `runs/<run_id>/` gains `backup/`; `logs/` is already there.
- `AR-F01-6` F01's kill-during-write test is run against the real effects of this spec: it is A-F04-16.
- `AR-F01-9` The replay gains a third outcome beside "undone" and "failed": **kept** (D-F04-26).
  `UndoEffects::apply` says which of the two successes it was. A kept record is journalled once as `undo` with
  the result `skipped` and `outputs.kept: true`, is listed in `UndoReport.kept`, does not make the replay
  incomplete, and stays open for a later replay that removes it. The nearest case is an irreversible
  record, and it differs: that one can never be applied. (`AR-F01-7` and `AR-F01-8` are in F10's and F11's
  specs.)
- `AR-F01-10` `OwnedKind` gains a member for an artifact in the store. Without it, a fetch writes its ownership
  line as a `file` at the place the verified file has or will have, which says nothing of the reference
  beside it and is a guess about the store's layout made outside the store.
- `AR-F01-11` The replay offers a way to write the `removed` ownership line of a record it applied. Without it,
  `exec::Inverse` writes it straight to the manifest (D-F04-55), which is right and is one more writer than
  the manifest should have.

**To F03, which owns `fire-net` and the evaluator.**

- `AR-F03-1` The bounded matcher is offered for an unanchored search over captured output, with the same bound
  on work (D-F04-33).
  *In `fire-kb`, beside the predicate evaluator:* `fire_kb::pattern::Search`
  (D-F04-58).
- `AR-F03-8` A matcher for the signals a troubleshooting article declares — an exit code, the end of a
  program's output — so that `ReleaseFiles::fixes` can name the articles that apply (D-F04-63). Without it,
  a failed start names none.
- `AR-F03-7` The anchored `Pattern` reads a `\` before a letter or a digit as that letter or digit, so a
  `\d` in a predicate would silently mean the letter. The knowledge base's linter keeps such a pattern
  out; `Search` refuses it, and `Pattern` should too. And D-F03-27 says a pattern is at most 256
  characters where the code says 300: one of the two is to be corrected, by F03.
- `AR-F03-2` `Facts` gains the root `installed`, filled from the state root: the engines and runtimes whose
  install recipe finished and was not undone. Recipes already read `installed.runtimes`.
- `AR-F03-5` `fire-net` gains a download that F05 can build on: the body streamed to a writer instead of
  returned in memory, a `Range` request, no time limit on the whole body (a stall limit instead), and **no
  redirect followed by the client itself** — each one is handed back, so that F05 can ask the host policy
  before the next request (D-F03-37). A plain `get` returns the whole body in memory, ends after five
  minutes and follows up to five redirects unseen. (`AR-F03-3` is in F10's spec and `AR-F03-4` in F11's.)

**To F05.**

- `AR-F05-1` `fire_store::fetch(pin, grants, progress, cancel) -> Stored { artifact, sha256, bytes, path,
  fetched }`: verified before it returns, resumable, and `fetched: false` when the artifact was already there.
  It never returns a path to bytes it has not verified.
- `AR-F05-2` `fire_store::remove(artifact)`: the stored file, its reference and any partial download; succeeds
  when there is nothing. `path_of(artifact)` and `verify(artifact)`. And `files_of(artifact)`: every file the
  store holds for it, relative to the state root — what an undo's report prints for a kept model and what the
  test of D-F04-26 compares.
- `AR-F05-3` A partial download is kept on a failure that can be retried, on a cancel and on a kill; it is
  removed when its bytes are wrong, when its artifact is removed, and by an undo — a model's included, since
  only a verified model is kept (D-F04-26, D-F04-28, X2).
- `AR-F05-4` A development source for artifacts, `--artifact-source <dir>`, allowed only with a release whose
  trust is `development`; the size and digest checks are unchanged, and a run made with it says so.
- `AR-F05-5` A rate cap on downloads, which the product needs anyway and which lets X7 stop one half-way.
- `AR-F05-6` No second way to remove a model: a store command that deletes one, when it is built, applies the
  kept undo record that accounts for it (`fire undo --models` is that door in M3), so that the journal and the
  ownership manifest always say why a model file is, or is no longer, on the disk.

**To F10.**

- `AR-F10-1` A start renders an argument or an environment value that is a `path` — relative to the state
  root — as the absolute path on this machine, exactly as it renders `exec.bin`, and refuses a `stored`
  (D-F04-45). The launcher this crate's `run` action goes through does the same.
- `AR-F10-3` *Withdrawn: the launcher answers it.* `run` hands the launcher strings, the launcher
  checks the program against the manifest the unpack wrote, and `Exit.by` with `LaunchError` tells the three
  ends apart (D-F04-57). One line of `exec/run.rs` follows the launcher: it uses `LaunchSpec`'s
  `keep_bytes`, and changes with it if F10's supervisor renames that field.
- `AR-F10-4` *Answered by the supervisor and the loopback client* (D-F04-61, D-F04-62): a start
  takes the run's cancel flag and answers a failure as one of a closed list of codes.
- `AR-F10-5` `Supervisor::register` takes the instance's id from its caller, or reserves one before it
  makes anything, so that a register's undo record can be written before its effect (D-F04-59).
- `AR-F10-6` The loopback client's `ask` looks at a cancel flag while it waits, as a start does: an
  `http_check` of a first generation can wait as long as a proof (D-F04-62).

**To F06.**

- `AR-F06-1` The memory plan states how many sequences it was computed for (`sequences`, 1 in M3), and
  `fire_types::ServeFacts` names the facts a plan's memory rests on; both are readable as `plan.*` facts
  (D-F04-15).
- `AR-F06-2` `fire-bench` offers one entry for the `benchmark` action: a service instance and a profile id
  in, the rows written out (D-F04-37). Each row holds the measurement **and** the estimate the plan showed for
  it, in the result row's own `estimate_at_time`, so that "estimate and measurement are both recorded" is one
  line of one file.
- `AR-F06-8` The tuning rows are a document of the run, named once in `fire-types`: for each configuration
  tried, its position, the value of each knob, the metric and its unit, the measured value, the `LoadSample`
  it was measured under, and whether it was kept, rejected or failed, with the code. A configuration that did
  not load or did not verify has **no** value — absent, never nought. It is written through the run's files
  as `runs/<run_id>/tuning.json`, replaced atomically after each configuration, and is one of the run's
  records (D-F04-26). (`AR-F06-3` … `AR-F06-7` are in F10's and F11's specs.)

**To F09.**

- `AR-F09-1` `Site::steps` calls `fire_recipe::select` and `resolve`; its own reading of a variant goes
  (D-F04-8). The review gains `actions` and the plan `actions_sha256`. A recipe that is not offered whole
  (D-F04-9) is a violation of the candidate that needs it, as an unmet precondition is, so the slot is
  left undecided and `fire plan` exits 10. A plan that lists no step — one for an engine with no recipe —
  is a plan `fire setup` refuses to carry out, with that same code and reason, and never reports as done.
- `AR-F09-2` F09 owns the `Recorder` over the run's files (D-F04-21) and the order of the plan's steps,
  `store/model` included — and says which state runs a recipe whose verb is `verify`, `benchmark` or `tune`
  (Q-F04-11).
- `AR-F09-3` `RunEventKind` gains `step_started`, `step_finished`, `undo_applied`, each the reading of one
  journal line, and an event for progress that reads no line and so carries no `seq` of its own.
- `AR-F09-4` `fire setup` on a root with an interrupted setup run resumes it; `--new` starts another.
- `AR-F09-5` Whether `fire undo` is a run of kind `undo` or a replay inside the run it undoes. This spec needs
  only that the replay is journalled in the run whose records it replays, as F01's `replay` does.
- `AR-F09-10` What a run reads of a pin (`PinFacts`) carries `requires_acceptance` and `gated` as stated or
  absent, and the review's download rows take their flags and their "not known" notes from
  `fire_recipe::download_facts` (D-F04-7). A reading of a pin that turns an absent value into "no" breaks
  D-F04-7, and A-F04-29 is the test both sides pass.
  (`AR-F09-6` … `AR-F09-9` are in F10's and F11's specs.)
- `AR-F09-12` An undo calls `fire_recipe::exec::unregister_unaccounted` for the run before it replays the
  run's undo log (D-F04-59), and holds no supervisor of its own while a replay runs: the inverse of a service
  action opens one.
- `AR-F09-11` A run is carried out by `Executor::run` over `History::read` of its own files, as often as it
  takes: after a kill, a cancel or a failure the same call goes on (D-F04-52). F09 hands it the facts as they
  are now (`FactsNow`, from the probe and not from the plan), decides what follows a `RunEnd::Failed` with
  `alternatives`, and treats `RunEnd::Stopped` as a record that could not be written: the run ends there.

**To F12 and F13.**

- `AR-F12-1` The review a view reads holds the action list; nothing changes in how it is served.
- `AR-F12-10` `GET /fire/v1/runs/{run_id}/tuning`: the run's `tuning.json`, its bytes untouched; `not_found`
  until the run has tuned. (`AR-F12-2` … `AR-F12-9` are in F10's and F11's specs.)
- `AR-F13-1` The plan view shows each action with its class, its downloads and how it is undone, from
  `actions`, read-only in M3.
- `AR-F13-2` The plan view draws the tuning chart from that resource: one mark per row, the kept
  configuration marked, a failed one shown as failed and never at nought, the unit on the axis; read-only.

**To F15.** `AR-F15-1` `fire setup`, which prints the tuning rows as a table when it ends; `fire undo
[<run_id>]` and `fire undo --all`, each with `--models` — the one way a kept model is removed (D-F04-26);
the flags `--yes`, `--consent <flag,…>`, `--new`, `--artifact-source`; and the exit codes of D-F04-40 in
`exit.rs`, `docs/cli.md` and the help text together. `AR-F15-4` `fire setup` makes the `Setup` of a run — the
state root and its lock, the release, the transport (`fire_store::https`, or the development source of
`--artifact-source`) — and a `StateRecorder`; `fire undo` calls `undo_order`, then F01's `replay` with
`Inverse::new(dir, lock, Models::Keep)`, or `Models::Remove` for `--models`, and prints `files_of` for every
record the report lists as kept.

**To F07.** `AR-F07-1` The local brain's sidecar is installed by its recipes through this crate and started
through F10: one way to fetch, one way to launch.

**To the knowledge base** (`ever-co/fire-kb`, `schema/1/` and its validator). Numbered across the three specs.

- `KR-1` `recipe.schema.json`: a parameter gains `fact` (a fact path), required when `from` is `plan` or
  `profile` and the type is not a `ref` of kind `fire_path`, `model`, `port` or `service`. Every recipe gains
  it where it has such a parameter.
- `KR-2` The built-in references `{pin.build}` and `{pin.version}` are named in the schema, and the validator
  refuses any other dotted reference.
- `KR-3` An argument element is a literal without braces or exactly one reference; if an engine needs
  `--name=value`, a typed pair is added for it.
- `KR-4` The schema says that a captured value is compared in its own step and never substituted.
- `KR-5` `write_file` gains `format` (`json`, `yaml`, `toml`, `ini`, `env`, `text`), and the template's
  placeholder syntax is stated in the schema.
- `KR-6` A pin of a kind that is unpacked requires `format`, and may state `unpacked_bytes` and `entries`, so
  that an unpack is bounded by signed data and a disk plan can count what an archive becomes.
- `KR-7` `http_expect.json.eq` accepts a reference, so that a recipe can read back an applied value exactly.
- `KR-8` What `download_bytes` means by "the largest value of each artifact parameter", given that a `ref`
  parameter has no `values`.
- `KR-9` The validator refuses a `serve` recipe whose service does not read the plan's context and, unless the
  engine states `batching: none`, its number of sequences: the knowledge base's half of D-F04-15.
- `KR-19` `artifacts.schema.json` says what an absent `requires_acceptance`, `gated` and `restricted` mean, or
  requires the three: "not stated" must not be left for each reader to decide (D-F04-7). (`KR-10` … `KR-18`
  are in F10's and F11's specs.)
- `KR-20` Every pin that is unpacked states `entries` and `unpacked_bytes` (`KR-6` said "may"). Without them
  an unpack is bounded by two numbers of `Limits`, which are code's and say nothing true of any one archive.
- `KR-22` `recipe.schema.json` states the dialect of a `capture`'s `matches`: the subset of a predicate's
  `matches`, not anchored, with `$` the end of a line and no escape of a letter or a digit; and the validator
  refuses a capture this reader would refuse (D-F04-58).
- `KR-21` The rule for what is a program in an archive that states no modes — a name ending in `.exe`
  (D-F04-50) — is stated in the knowledge base's rules for an archive pin, and its validator refuses a `run`
  step whose `bin` such an archive would not mark; or a pin lists its programs, and the rule goes.

## 10. After M3

- **M4 — the rest of the vocabulary.** `fire-helper` and its own verification of the release and the pins; the
  approval hand-off for S3 and S4; `pkg`, `installer`, `os_setting`, `reboot` and resuming after it; `link`,
  `py_env`, `container`; explicit `rollback`; `switch_variant` without a new review; a sandbox for `run`.
  Specified in §11.
- **M5 — `ask`**, and a failed run that offers to roll back.

## 11. M4 — the helper, elevation and the rest of the vocabulary

M4's milestone is "every platform, for text: the same path runs on every hardware family". M3 proves a path
that needs no elevation. Other families need what M3 leaves out: a driver or a runtime package, an installer, an
operating-system setting, a restart and carrying on after it, and changes for every user of the machine. This
section is how those are carried out without giving up anything M3 promises: a reviewed recipe, typed values,
an effect written down before it happens, and an undo that is proven.

**The rule this whole section keeps.** On the machine the build and its tests run on — which may be shared by
several people — nothing is ever elevated, installed, changed for the whole machine or restarted — by a person,
by the build or by a test.
Every effect on the operating system therefore sits behind a trait, and every test uses a recording fake of
it. The real implementations are compiled and linted for all six targets by the pipeline's cross-builds;
their runtime proof waits for test machines of each family, and D-F04-96 lists, claim by claim, which
machine proves what.

### 11.1 What M4 adds, and the line it keeps

**D-F04-71 — Fire acts as the user; only `fire-helper` acts as an administrator.**

| Class | Who carries it out | Examples |
|---|---|---|
| S0, S1 | Fire, as the user, inside the state root (as M3) | `py_env`, a `container` that is removed when it ends |
| S2 | Fire, as the user, in the user's own profile | `link`; `os_setting` of `user_env`, `launchd_env`, `registry_value` under the user's hive; the resume hook of a restart |
| S3 | `fire-helper`, one action per invocation, behind the system's own prompt | `pkg`, `installer`, the other kinds of `os_setting`, the system's power plan |
| S4 | Fire waits; the person restarts. The helper restarts the machine only when asked to (`--reboot now`, D-F04-84) | `reboot` |

S2 is never sent to the helper: a change inside a person's profile made by an administrator's process lands in
the wrong profile, or makes files the person cannot remove. One S3 change needs no administrator — a Homebrew
package, which Homebrew refuses to install as one — and is carried out by Fire as the user, with the same grant
(D-F04-81). *Reason:* the smallest thing that runs with an administrator's rights is the thing that has to be
read, reviewed and trusted; everything else stays as in M3.

**What M4 still does not carry out**, each with its reason:

| Not built | Why | Comes with |
|---|---|---|
| The graphical authorisation prompt on macOS | it needs the platform's frameworks and a signed application, which the cross-builds cannot link (D-F17-4); M4 asks on the terminal | M7 (F16, F17) |
| One prompt for several elevated actions | one verified action per invocation is what makes each prompt mean one thing (Q-F04-13) | — |
| `pkg` with a `repo` | the schema pins a repository's key and not the repository itself, so there is nothing to add the key for (`KR-42`) | when the schema pins a source |
| `pkg` through `pacman` | it installs only the repository's current version, so a pinned version cannot hold | — |
| `installer` of format `dmg`; any installer that is a script | a disk image is not an installer, and a script is a program for a shell, which Fire never starts | — |
| `boot_param` through a boot loader other than the two of D-F04-83 | a wrong kernel line can leave a machine that does not start, and undoing it needs the machine to start | — |
| `switch_variant` to another recipe | the review lists the variants of one recipe (D-F04-89) | — |
| `ask` | the attended run (§2) | M5 |
| An external service at user or system scope, and an engine as a container service | spec F10 | M4, F10 |

### 11.2 `fire-helper`

**D-F04-72 — A second binary, and the only code that runs elevated.** `crates/fire-helper` is a library and a
binary, `fire-helper`. It links `fire-types`, `fire-kb` without its network feature, the model half of
`fire-recipe` (without `exec`), `serde`, `serde_json`, `sha2`, and per system the `windows` bindings or `libc`.
It links **no** network client, no listener, no brain, no supervisor, no store and no run: not `fire-net`,
`fire-brain`, `fire-auth`, `fire-server`, `fire-engines`, `fire-store`, `fire-agent` or an HTTP crate. A test
reads its manifest and the resolved dependency graph and fails on any of them (`A-F04-30`). It has one life:
started, one action, ended. Unsafe code is allowed only in its `sys` modules, with a reason at every use
(Q-F01-9).

The helper is installed beside `fire` by F17 (`AR-F17-1`): Windows `fire-helper.exe` in the folder of
`fire.exe`; Linux `/usr/libexec/ever-fire/fire-helper` from a package, or beside `fire` for an unpacked
install; macOS beside `fire`. Fire starts it by its absolute path and never through `PATH`. A helper that is not
there is `ELEVATION_UNAVAILABLE`, at plan time (D-F04-95) and not half-way through a run.

**D-F04-73 — How it is started, per system.** Fire never sees a password and never stores one.

| | Windows | Linux | macOS |
|---|---|---|---|
| How the person is asked | the system's elevation prompt: the helper is started with the `runas` verb of the shell's execute call | `pkexec`, with the action F17 installs (`co.ever.fire.helper`, `auth_admin`, nothing kept between calls), when a polkit agent answers for the session; otherwise `sudo` on the terminal Fire runs in | `sudo` on the terminal; the graphical prompt comes in M7 |
| What it is given | one argument: the absolute path of the request file (D-F04-74) | the same, after `--` | the same, after `--` |
| How Fire waits | the process handle, then its exit code | the child process | the child process |
| The prompt was declined | the call ends "cancelled by the user": `ELEVATION_DECLINED` | `pkexec` exits 126 (dismissed): declined; 127 (not authorised): `ELEVATION_UNAVAILABLE`; `sudo` exits 1 and the ledger has no line for the request: declined | `sudo` as on Linux |
| Nobody can be asked | a process with no interactive desktop | no polkit agent and no terminal | no terminal |
| Already an administrator | started directly, no prompt | uid 0: started directly | uid 0: started directly |

**Never:** a shell, a command line built from strings, a password passed on standard input, a rule Fire writes
so that it is not asked again, a cached credential, or a scheduled task or a service that elevates in silence.
A process that is already an administrator — a system-scope Fire (D-F04-93), a controller (F19) — still sends
every S3 action through the helper, started directly: one path, one set of checks.

**D-F04-74 — One request, one action, and a ledger only the helper writes.**

- *The request* is `fire_types::helper::HelperRequest`, a closed object of at most `Limits::helper_request_bytes`
  (64 KiB), which Fire writes to `runs/<run_id>/helper/<journal_seq>.json`:

  | Field | Meaning |
  |---|---|
  | `protocol` | `1` |
  | `op` | `apply`, `inverse` or `restart` |
  | `state_root` | the absolute path of the state root the run belongs to |
  | `run_id`, `journal_seq` | the run, and the number of the action's `step` line: together, the key of everything the helper writes about this effect |
  | `n` | the action's position in the approved list, which is part of the action and so of its digest |
  | `release` | the number of the release under `kb/releases/` the action was resolved from |
  | `step` | the `StepRef`: recipe, variant, phase, position, id, kind |
  | `bindings` | the values of the recipe's parameters, by name, typed (`Binding`) |
  | `artifacts` | for each pin the action uses: the path, relative to the state root, of the stored file |
  | `action_sha256` | the SHA-256 of the canonical JSON of Fire's own resolution of this one action |
  | `before` | what Fire read and wrote into the undo record before asking (`BeforeState`) |

  It is a claim, not an instruction: the helper believes none of it until D-F04-75 has checked it.
- *The ledger* is `helper/ledger.jsonl` under the **system** state root of D-F01-11 —
  `%ProgramData%\Ever\Fire\helper\`, `/var/lib/ever-fire/helper/`, `/Library/Application Support/Ever Fire/helper/`
  — whatever scope Fire runs in. Only an administrator (Windows) or root may write the folder; everyone may
  read it. One JSON line per event, flushed before the next thing happens (D-F01-16):
  `{ seq, at, user, root, run_id, journal_seq, op, line, step, class, before?, appeared?, code?, detail? }`,
  where `line` is `refused`, `intent`, `done`, `failed`, `undone` or `undo_failed`; `user` is the account that
  asked (D-F04-76); `root` the state root; `before` what the helper itself read; `appeared` what an install added
  (D-F04-81). It holds real paths and names, as undo records do, and never leaves the machine.
- *The helper's exit code* says only whether it wrote: 0 — its lines are in the ledger, whatever they say;
  2 — the request could not be read, and nothing was written; anything else — it ended abnormally. Fire reads
  how the action ended from the ledger, never from the helper's output or its exit code.
- *The order of D-F04-21, for an elevated action:* the `step` line; Fire reads what is there now, as the user,
  through the read half of the system layer (D-F04-77), and writes the undo record with that `before`; the
  ownership line; the helper — the prompt, its checks, its `intent` line, the effect, its `done` or `failed`
  line; Fire's `result` line, with the ledger's outcome. Every before-state an S3 kind needs can be read without
  elevation on all three systems (the installed version of a package, a kernel parameter, a registry value, a
  group's members, the active power plan); the helper reads it again itself.
- *A stop anywhere* leaves what D-F04-21's table says. An action in doubt is settled by asking the helper for
  its inverse: the helper looks in its ledger — no `intent` line for the key means the effect never started and
  there is nothing to do; an `intent` line means it may have, and the inverse is applied, tolerating nothing to
  undo. A helper that outlives a killed `fire` finishes and writes its line; the next `fire` reads it.

**D-F04-75 — What the helper checks, in order, before any effect.** The first that fails writes a `refused`
line with its code, and nothing is changed.

1. The request reads as `HelperRequest`, within its size, `protocol: 1` (`RECIPE_INVALID` otherwise).
2. The state root is a folder, not a link or a junction, and is the same path once resolved
   (`PATH_REFUSED`). Its way is opened once and held until the effect is made (D-F04-169).
3. The release: the helper reads `kb/releases/<release>/` itself, each file once, into memory, and verifies it
   through `fire_kb::verify` with `Content::Files` — the signature over the manifest against the keys
   **compiled into the helper**, the channel's policy, freshness, every file's SHA-256, nothing unlisted — and
   refuses a release older than the newest it has verified on that channel (its own floor,
   `helper/trust.json`), a release whose trust is `development`, and one that has expired
   (`RELEASE_NOT_VERIFIED`, with F03's reason). What it uses from here on is that copy in memory.
4. The recipe: `fire_recipe::read` and `check` over the verified copy; the variant, the phase and the step the
   request names exist (`RECIPE_INVALID`).
5. The class: `fire_recipe::step_class` is S3 or S4 (`CLASS_NOT_ALLOWED`: the helper does nothing a user can do
   as themselves).
6. The values: each binding names a parameter of the recipe, holds a value of its type — one of an `enum`'s
   values, an `int` inside its range, a `fire_path` that stays under its root — and no step's value is free
   text (`PARAM_OUT_OF_RANGE`, `PATH_REFUSED`).
7. The action: the helper resolves the one step itself (`fire_recipe::resolve_step`, D-F04-94) from 4 and 6,
   and compares the digest of its canonical JSON with `action_sha256` (`ACTIONS_CHANGED`). From here on it uses
   its own action and never the caller's.
8. The artifacts: each pin the action uses is copied from the user's store into the helper's own work folder
   (`helper/work/<run_id>-<journal_seq>/`), and the **copy** is measured and hashed and compared with the pin
   (`SIZE_MISMATCH`, `DIGEST_MISMATCH`). The copy is what runs; the user's file can change after this and it
   does not matter. The work folder is removed when the helper ends.
9. The machine: the helper reads the before-state itself and compares it with `before` (`BEFORE_CHANGED`), so
   that the undo record Fire wrote describes what the helper is about to change.
10. The ledger: the `intent` line, with the helper's own `before`. Then the effect, through the system layer;
    then `done` or `failed`.

For `op: inverse` checks 1 to 7 are the same — the inverse is derived from a step of a signed recipe, never from
the undo record a user's file holds — and then the ledger decides: the entry for `(run_id, journal_seq)` must
have been made for the same `user` and the same `root` (`UNDO_FAILED` otherwise); no entry, or `refused` only,
means nothing to undo; otherwise the inverse is applied with the ledger's `before` — never the request's — and
`undone` or `undo_failed` is written. `op: restart` passes checks 1 to 7 for a `reboot` step and then restarts
the machine (D-F04-84).

*What this does and does not promise.* The helper carries out a step of a signed recipe, with values that recipe
allows, using artifacts whose bytes are the pins', and undoes only what its own ledger says it did. It cannot
know whether the person's review showed this action: the review is in the person's files, which any program
running as that person can write. The system's prompt is the approval of one invocation, and Fire shows what
that invocation will do immediately before it (D-F04-78). A program running as the person can therefore, at
worst, ask for a step some signed recipe holds, with a value that recipe allows — and the person still has to
approve the prompt.

**D-F04-76 — What the helper trusts.** The keys compiled into it, which are `fire-kb`'s own trusted keys; the
library takes them as an argument so its tests verify releases they sign, and the binary passes only the
compiled ones. A knowledge base synced with `--kb-keys` (trust `development`) can never reach an elevated step.
Its own floor per channel, in `helper/trust.json`, never the user's `kb/` trust record. The clock, for expiry.
The account that asked: `PKEXEC_UID` or `SUDO_UID`, which the system's tool sets and the caller cannot, or on
Windows the user of the elevated process's token; recorded as `user` on every ledger line.

**D-F04-77 — The system layer, and the fake every test uses.** `fire_helper::System` is one trait with a read
half and a write half:

| Half | Methods |
|---|---|
| read (Fire uses it too, as the user, for `before`) | `installed(manager, names)`: each package's installed version or absent; `installed_all(manager)`; `setting(setting, key)`: the value, its type, or absent; `member(group, account)`; `power_plan()`; `boot()`: the identity of this boot |
| write (the helper alone) | `install(manager, packages)`, `remove(manager, packages)` with a dry run first; `run_installer(copy, format, args, timeout)`; `set_setting(setting, value)` and `restore_setting(setting, previous?)` — Fire's line taken out of its file and the running value put back; `set_member(group, account, member)`; `restart(grace)`. The power plan is a setting whose value is the plan |

`FakeSystem` holds packages, settings, groups and the power plan in memory, applies what it is asked, can be told
to fail any call or to change between two reads (for `BEFORE_CHANGED`), and records every call in order. Every
test of the helper, of the executor's elevated kinds and of undo runs over it. The real implementations are
`sys::windows`, `sys::linux` and `sys::macos`: each drives the system's own tools with argument arrays
(`apt-get`, `dpkg-query`, `dnf`, `rpm`, `zypper`, `winget`, `msiexec`, `installer`, `brew`, `systemctl`,
`powercfg`, `pmset`, `usermod`, `dseditgroup`, `grubby`, `update-grub`) or calls the system directly (the
registry, groups and the process tree on Windows), and no test runs any of them.

### 11.3 Consent and the hand-off

**D-F04-78 — S3 and S4 are approved by class, shown action by action, and asked for again by the system.**

- *The review.* Each S3 action says that it needs an administrator, that the system will ask, and what it
  changes for every user of the machine. Each S4 action says what it disrupts. A variant whose installer may ask
  for a restart says so. `PlanTotals.elevations` counts the S3 and S4 actions and `PlanTotals.reboots` the
  restarts the plan can foresee (a `reboot` step; an installer with `reboot_required` codes; a
  `kernel_module_option`, a `boot_param`, a `group_member`): both are figures Fire computes, never estimates.
- *The grant.* `Grants.max_class` comes from the approval. The default stays S2. An attended review asks once per
  class above S2 ("allow changes that need an administrator", "allow a restart"); an unattended command passes
  `--max-class S3` or `S4` (F15, D-F15-27). A plan that holds an action above what was granted stops before its
  first effect with 16 `approval_needed`, `CLASS_NOT_ALLOWED`, exactly as in M3. The digest of D-F04-20 covers
  elevated actions like every other.
- *At the action.* Fire prints the action's preview line and "the system will now ask for an administrator"
  (with `--events`, an `elevation_requested` event), then starts the helper. One prompt per elevated action.

**D-F04-79 — The new codes, and two exit codes claimed.** `ActionCode` gains four members:

| Code | When | Exit |
|---|---|---|
| `ELEVATION_DECLINED` | the person declined the system's prompt; nothing of the action happened | 17 |
| `ELEVATION_UNAVAILABLE` | no prompt could be shown here, or the helper is not installed | 17 |
| `RELEASE_NOT_VERIFIED` | the helper's own verification of the release failed (D-F04-75, check 3) | 23 |
| `BEFORE_CHANGED` | the machine changed between Fire's reading and the helper's | 14 |

Exit codes, claimed in F15's table: **12 `reboot_needed`** — the run waits for the machine
to restart (or for a new sign-in); it goes on by itself after it where a resume could be set up, or with
`fire setup`; **17 `elevation_needed`** — an action needs an administrator and was not given one; nothing of
that action happened, and the run can be carried on. A helper's refusal for any other reason is the code of the
check that failed (D-F04-75), which already has its exit.

**D-F04-101 — On Linux a person's own service stops at sign-out unless the account lingers.**

- *The fact.* Linux's service manager ends an account's own services when its last session ends, unless
  "lingering" is on for that account. Fire's per-user service (F17's registration in user scope, M7; an engine
  that outlives a command, F10) is such a service, so without lingering it stops when the person signs out
  — the opposite of what a service is registered for.
- *The read, behind the trait.* `fire_helper::System::lingering(account)` answers `Some(true)` or `Some(false)`
  from what `loginctl show-user <account> --property=Linger` prints, read by `linger_of`: only `Linger=yes` and
  `Linger=no` are read, and anything else is `None` — never guessed. It needs no administrator. Windows and
  macOS answer `None`: a person's logon task and login agent end at sign-out there too, and no switch keeps them,
  so the review says that this is what "per-user" means there. `FakeSystem.lingering` stands in for it in the
  tests, and the parser is tested over recorded answers.
- *What Fire says and offers*, when it registers the per-user service: lingering off — it says that the service
  stops when the person signs out, and offers to keep it running as a step of its own: an `os_setting` of
  setting `linger`, `key` the account, no value. Class S3: it lets the account's processes run while nobody is
  signed in, which is the machine's policy and not only the person's. It is consented as every S3 action is
  (D-F04-78); its before-state is the same read; its inverse is `disable-linger`, and only when it was off
  before. Declined, or not granted: the service is registered as it is and the sentence stays in what
  `fire status` says of it. It is never set silently. Lingering unknown (`None` on Linux): "whether it keeps
  running after you sign out is not known" is said, and nothing is offered.
- *The way without an administrator first* (D-F04-102). Whether an account may turn on its own lingering is the
  system's access policy, which differs between versions and distributions, and Fire does not assume it. The
  step is first carried out as the person, `loginctl --no-ask-password enable-linger`, which asks nobody; only
  where the policy refuses does the helper carry it out (`loginctl enable-linger <account>`), with the system's
  prompt, reading the before-state again (`BEFORE_CHANGED`). Which families allow the first is checked on the
  Linux test machines.
- *Here:* the read, its parser and the fake's field. The `linger` member of `os_setting` (`KR-51`), the
  attempt as the person and the helper's set and restore for it are D-F04-142; the offer in the registration is
  F17's (`AR-F17-2`).

**D-F04-102 — Elevation is the exception.** Where a way to the same result needs no administrator — the
user's scope, a folder of the person's own, a portable build — Fire takes it, and a plan states each step that
needs an administrator and why no other way fits.

- *What Fire places itself* is the person's, in user scope: the state root, engines, models, links into Fire's
  own paths, `user_env`, `launchd_env` and `registry_value` under `hkcu` (S2, as the person), Homebrew as the
  person (D-F04-81), the resume hooks in the person's profile (D-F04-100), and the confinement of D-F04-91.
  Fire's own decisions that need an administrator are two: the system root (D-F04-93), which the person chooses
  by choosing system scope; and Windows' firewall rule that keeps an engine off the network (D-F04-92), which is
  added only when the definition states `network: none` (`KR-49`) or the person asks for it — otherwise the
  result says the engine's network is not confined. As far as is known Windows has no way without an
  administrator to keep a program off the network while Fire still reaches it on the loopback address (an
  isolated application container needs an administrator's exemption for that); the Windows test machine checks
  it.
- *Selection* (built). The recipe's priority says which result is better, and Fire never takes a lesser result
  to avoid a prompt: a build for the processor in place of one for the graphics card is a worse engine, not the
  same result another way. Variants at the same priority — which in M3 select nothing
  (`VARIANT_AMBIGUOUS`) — are the recipe's statement that they give the same; there the one of class S2 or below
  is chosen, and each other one is passed over with `CLASS_NOT_ALLOWED` naming it. The default grant is S2, so
  without a grant above it a variant that needs an administrator is not selected at all: the plan holds the best
  variant that needs none, and the review offers the grant, naming what it would change (`AR-F09-21`).
- *Why, in the plan* (built in the model half). `Selection::elevated_because` is set for a selected variant of
  class S3 or S4: the variants that need no administrator and give less, each with its priority, or that none of
  the recipe's variants that need none can be used here — beside the reason each other variant was passed over.
  The review shows it with the variant's elevated steps (`AR-F09-23`). Why a recipe offers no way without an
  administrator is its author's to say: an optional message key `why_elevated` on a step (`KR-52`), shown when it
  is there, and "the recipe does not say" when it is not.
- *The knowledge base's part* (`KR-52`). Where a result can be had both ways, the recipe offers the way without
  an administrator at least at the same priority. For the first examples (D-F04-81, D-F04-82): where an engine's
  build can carry the Visual C++ runtime beside its program, or the Vulkan loader in its own folder, that variant
  is offered beside the package; whether a given build can is the knowledge base's fact, not Fire's.
- *Proven* by `elevation_is_chosen_only_where_no_variant_without_it_gives_as_much`: at the same priority the
  variant that needs none is chosen and the other says why; a variant that gives less is not chosen over one that
  needs an administrator, which names it; without a grant above S2 the variant that needs none is the selection;
  a recipe with no such variant says so. *Owed*: the review's rendering (`AR-F09-23`), `why_elevated`
  (`KR-52`), and Windows' network rule only on request (D-F04-92).

### 11.4 The kinds

**D-F04-80 — What each kind does, how it is undone, and where.** "Who" is D-F04-71's.

| Kind | Class | Who | Effect | Inverse (undo record) | In place when | Systems |
|---|---|---|---|---|---|---|
| `pkg` | S3 | helper; Homebrew: Fire | the packages, each at its version | `remove_packages { manager, packages }`: what the install added, dependencies included | every package is installed at its version | `apt`, `dnf`, `zypper` (Linux); `winget` (Windows); `brew` (macOS) |
| `installer` | S3 | helper | what the installer does | the variant's declared `rollback` steps (D-F04-88), else the subject's `uninstall` recipe (`recipe { recipe }`), else `irreversible` — said in the review before consent. `deb` and `rpm`: as `pkg` | never | `exe`, `msi` (Windows); `pkg` (macOS); `deb`, `rpm` (Linux) |
| `os_setting`: `user_env`, `launchd_env`, `registry_value` under `hkcu` | S2 | Fire | one value | `restore_setting { setting, key }`, with `before` | it already has the value | D-F04-83 |
| `os_setting`: the others | S3 | helper | one value, in a file Fire owns or the system's own store | `restore_setting` | the same | D-F04-83 |
| `reboot` | S4 | Fire; the helper only to restart (`--reboot now`) | the resume hook | `remove_hook { run_id }` | never: a restart is proven by the boot (D-F04-84) | all |
| `link` | S2 | Fire | one link under the state root naming a stored or adopted model file | `remove_link { path }`: the link, never its target | it is there and names the same file | all; on Windows only within one volume |
| `py_env` | S1 | Fire | one folder under `envs/` with its record `.fire-env.json` | `remove_path` | the record names the same lock, tool and Python | all |
| `container` | S1; S2 with `remove: false` | Fire, through the container runtime the profile reports | none / one container | none / `remove_container { name }` | never / a container of that name from that image digest | where a runtime is |
| `fetch` of a `container-image` pin | S2 | Fire | the image, by digest, in the runtime's store | `remove_image { image }`, when it was not there before | the runtime holds that digest | where a runtime is |

`UndoAction` gains `remove_link`, `remove_hook`, `remove_image`, `remove_container` and `rollback { recipe,
variant }` (D-F04-88); `remove_packages`, `restore_setting`, `recipe` and `irreversible` are F01's from M0. An
undo record of class S3 or S4 is applied through the helper (`op: inverse`): F01's `UndoRecord.safety` already
says that "undoing it needs the same rights". `OwnedKind` gains `link`, `hook`, `image` and `container`
(`AR-F01-20`). Fire's class is stricter than the knowledge base's own table in three places — `power_plan`, the
`fetch` of an image, a container that is kept — and an index that states the lower class is
`SAFETY_CLASS_UNDERSTATED` (D-F04-7); `KR-41` asks the knowledge base to agree.

**D-F04-81 — `pkg`.**

- *Exactly the pinned versions.* `apt-get install --yes --no-install-recommends name=version …` with the
  non-interactive front end; `dnf install --assumeyes name-version …`; `zypper --non-interactive install
  name=version …`; `winget install --exact --id name --version version --scope machine --silent
  --accept-source-agreements --accept-package-agreements`; `brew install name@version` where the formula is
  versioned and otherwise `brew install name` with the version compared afterwards. A name never begins with a
  dash (the schema's pattern), and each is one element of the argument array.
- *Not over what Fire did not put there.* A package already at the pinned version is in place and recorded as
  nothing. A package at **another** version is `DEST_EXISTS` with the package named, before any effect: Fire
  upgrades and downgrades nothing it did not install.
- *What the inverse removes.* The helper lists what is installed before and after and records the difference
  as `appeared` — the packages the manager added, dependencies included, each with its version. The inverse
  removes exactly those that are still at those versions, after a dry run of the manager shows that it would
  remove nothing else; a dry run that would remove more — something installed since needs them — is
  `UNDO_FAILED` with the names, and nothing is removed.
- *Homebrew* refuses to run as an administrator and installs into a prefix every user of the Mac shares. It
  stays S3 — it changes the machine for every user — and is carried out by Fire, as the user, with the same
  grant and without a prompt.
- *Not carried out:* `repo` (`KR-42`), `pacman` (§11.1).
- *The first real needs* (from the knowledge base's archive readings; no content of the knowledge base is
  written here). **On Linux, the Vulkan loader**: every Vulkan build of an engine needs the system's loader
  library, which a distribution ships as a package (`libvulkan1` on the Debian family, `vulkan-loader` on the
  Fedora family) — a `pkg` step with `apt` or `dnf` at a pinned version, undone by removing what it added.
  **On Windows, the Visual C++ runtime**: every Windows build of an engine imports it — see D-F04-82.
  Neither is a fact the probe reports yet, so a recipe cannot ask "is it there" in its `requires` or a
  variant's `when`; that fact is asked of the probe (`AR-F02-12`), and until the probe reports it the step's "in place"
  check (the installed version equals the pin's) is what keeps a second run from installing it again.

**D-F04-82 — `installer`.**

- The pin is copied into the helper's work folder and checked there (D-F04-75, check 8). How the copy is started
  follows from the pin's `format`, never from its name: `exe` — started itself; `msi` — the system's installer
  service, `msiexec /i <copy> /qn /norestart /l*v <log>` and then the recipe's arguments; `pkg` —
  `/usr/sbin/installer -pkg <copy> -target /`; `deb` — `apt-get install --yes <copy>`; `rpm` — `dnf install
  --assumeyes <copy>`, or `zypper` where it is the system's manager. `deb` and `rpm` are recorded and undone as
  `pkg` is (D-F04-81).
- Its arguments are the step's argument array, resolved as a `run` step's are (D-F04-13); there is no shell.
- It runs in a containment that ends it and everything it started (a job object; a process group) at
  `Limits::installer_timeout` (1800 s, `RUN_TIMEOUT`) or on a cancel. Its output goes to the helper's log, which
  the ledger names, and the helper copies it, redacted, to the run's `logs/` (`AR-F01-21`).
- Its exit code: one of `exit_codes.ok` — done; one of `reboot_required` — done, and the run waits for a restart
  after this action (D-F04-84); one of `retry` — failed with `EXIT_UNEXPECTED` and `retryable: true`, so that a
  declared `retry` may follow (D-F04-29); any other — `EXIT_UNEXPECTED`.
- Never in place: whether an installer has already run is a fact of the machine, which a recipe reads through
  its `when` or `requires` (`installed.drivers`), not something Fire guesses from a file.
- *The first real need:* the **Visual C++ runtime on Windows**, which every Windows build of an engine
  imports. It is a pinned `exe` installer (its redistributable), run quietly with the arguments its recipe
  states; its exit codes say "done", "done, restart needed" and "a newer one is already there" — each declared
  by the recipe in `exit_codes`, not known to Fire. A machine-wide runtime other programs share is not
  removed by an undo: its recipe marks the step `irreversible`, or declares no inverse, and the review says
  so before consent. Whether it is already installed, and at which version, is the probe's fact to report
  (`AR-F02-12`); until it does, a recipe cannot skip the step on a machine that has it.

**D-F04-83 — `os_setting`, setting by setting.** A value is a literal of the recipe — a reference in it is
refused by `check` — and text holds only letters, digits, space and ``. _ - / : ~ , + @``: nothing that could
end a line, open a section or start a second key in the file it is written to (`RECIPE_INVALID`, `KR-40`).

| Setting | Class | Systems | Where it goes | `key` | `value` |
|---|---|---|---|---|---|
| `user_env` | S2 | Windows; Linux | the user's environment in the registry, announced to running programs; `~/.config/environment.d/90-ever-fire.conf` | the variable, `[A-Za-z_][A-Za-z0-9_]*` | text or a whole number |
| `launchd_env` | S2 | macOS | the session's environment, and a login item `~/Library/LaunchAgents/co.ever.fire.env.plist` that sets it again at each sign-in | the variable | text or a whole number |
| `registry_value` | S2 under `hkcu`, S3 under `hklm` | Windows | the value | `<subkey>:<value name>`, the subkey below the hive without a leading `\` | a whole number (0 to 2³²−1) or a boolean: a 32-bit number; text: a string |
| `sysctl` | S3 | Linux | `/etc/sysctl.d/90-ever-fire.conf`, and the running value | the dotted name | text or a whole number |
| `systemd_dropin` | S3 | Linux | `/etc/systemd/system/<unit>.d/90-ever-fire.conf`; the service manager reads its files again; the unit is not restarted | `<unit>/<Section>/<Option>` | text, a whole number, or a boolean (`yes`, `no`) |
| `kernel_module_option` | S3 | Linux | `/etc/modprobe.d/90-ever-fire.conf`, `options <module> <param>=<value>`; it takes effect when the module is next loaded, so the run waits for a restart | `<module>.<param>` | text, a whole number, or a boolean (`Y`, `N`) |
| `boot_param` | S3 | Linux | through `grubby`, the system's tool for boot entries, where it is the system's; otherwise `/etc/default/grub.d/90-ever-fire.cfg` and the boot loader's configuration made again by `update-grub`; any other boot loader: not carried out | the parameter's name | `true` for a flag, or a value (`name=value`) |
| `group_member` | S3 | all three | the account that asked (D-F04-76) is added to the group; it takes effect at the next sign-in, so the run waits for one | the group | none: a value is refused |
| `power_plan` | S3 | all three | the system's active power plan | `performance`, `balanced` or `power_saver` | none: a value is refused |

Every setting records what was there before — the value and its type, or that there was none; for a file Fire
writes, the line it held — and its inverse puts exactly that back, and removes Fire's file when it is left
empty. A setting already at its value is in place. A `boot_param` without a `reboot` step after it in the same
variant is refused by `check`; a `kernel_module_option` is not, because a later step may load the module. A
setting of a system it is not listed for is passed over by `select` with `STEP_KIND_NOT_BUILT`, at plan time.

**D-F04-84 — `reboot`, and carrying on after a restart.**

- *Four things make a run wait:* a `reboot` step; an installer whose exit code is one of its `reboot_required`;
  a `kernel_module_option`, a `boot_param`; and — for a new sign-in only — a `group_member`. The first is an
  action of the list. The others are their own action's outcome: its `result` line says `restart_needed` with
  `until`, and the run's own built-in `os/reboot` follows as an effect that is no action of the list, through
  `Recorder::replace`'s pattern (D-F04-70): its `step`, its undo record, its ownership line, the hook, its
  `result`.
- *What is written before the run stops.* The step line records `boot` — the identity of the boot now
  (D-F04-77) — and `until`: `boot`, or `sign_in` for a group. The undo record `remove_hook { run_id }`. The
  ownership line, kind `hook`. The effect: the **resume hook**. The `result` line, `ok` with `waiting: true`.
  The run's state becomes `WAITING_REBOOT`, its status `waiting_reboot` (F01's vocabulary), and the
  command exits 12 `reboot_needed` with the run's id and what to do.
- *The resume hook*, one per run, behind the trait `ResumeHook` (`set`, `clear`, `is_set`), whose fake records
  calls:

  | Windows | Linux | macOS |
  |---|---|---|
  | a value `EverFireResume_<run_id>` under the user's `RunOnce` key, holding `"<fire.exe>" setup --resume <run_id>`; the system removes a `RunOnce` value before it runs it | `$XDG_CONFIG_HOME/autostart/co.ever.fire.resume-<run_id>.desktop`, run at the next sign-in to a desktop session. Without a desktop session no hook is set and the result says `hook: none`: the person runs `fire setup` | `~/Library/LaunchAgents/co.ever.fire.resume.<run_id>.plist`, its program and arguments an array, run once at load |

  The hook is a convenience: the resume itself reads the run's files alone (D-F04-27), so `fire setup` carries
  the run on whether a hook ran or not.
- *Restarting.* Fire does not restart a machine unless asked. With `--reboot now` and S4 granted, after the
  `result` line Fire asks the helper (`op: restart`), which restarts the machine after the system's own notice
  of 60 seconds. Otherwise the person restarts when it suits them.
- *Carrying on.* `fire setup` — or `fire setup --resume <run_id>`, which is what a hook runs — finds the run in
  `WAITING_REBOOT` and compares the boot with the one the step line recorded. Another boot (or, for `sign_in`,
  the group in the process's own groups): the hook is cleared through its undo record, journalled as undone; the
  state returns to `EXECUTE`; the run goes on. The same boot: exit 12 again, nothing done.
- *A resumed run has no terminal.* What a hook starts carries the run on unattended, with the grants the plan
  recorded. An elevated action then uses the system's graphical prompt where there is one (Windows; Linux with a
  polkit agent); where there is none (macOS in M4; Linux without an agent) it stops with 17 and the person carries
  it on with `fire setup` in a terminal.
- *Undo.* `fire undo` of a waiting run removes the hook through its record, with everything else. A restart
  itself has no inverse and is not one: nothing is recorded for it.
- *The boot's identity* is a fact of the machine: `/proc/sys/kernel/random/boot_id` on Linux; the boot time from
  `kern.boottime` on macOS; on Windows the boot time worked out from the time since the system started, compared
  within ten seconds. It is asked of the probe as the fact `os.boot` (`AR-F02-10`); until the probe reports it,
  the executor reads it through the system layer's read half.

**D-F04-85 — `link`.** `source` must be a parameter of kind `ref: model` — the stored file of the model the recipe
is run for, which F05's adoption may make a file found on the machine, verified by its size and digest and named
by the store; `into` a `ref: fire_path` under `engines`, `envs` or `models` (`check`; `KR-44`). The text of a
path found on the machine is still never a value (D-F04-13): Fire asks the store for the file by its artifact.
The effect is a symbolic link on Linux and macOS. On Windows it is a hard link, which needs no privilege, when
both are on one volume; otherwise it is not carried out (`WRITE_FAILED`, `why: cross_volume`) — a symbolic link
there needs a privilege or a developer setting, which Fire neither asks for nor changes. The inverse removes the
link and never what it names: it refuses a path that is not a link, or on Windows a file whose identity (volume
and file number) is not the one recorded. Class S2, as the knowledge base computes it: following the link
reaches a file outside Fire's root.

**D-F04-86 — `py_env`.** The tool that builds the environment is a pin (`tool`), unpacked and verified like any
program; the lock is a pin (`lock`), a hash-locked list. How the tool is asked to build an environment is the
tool's runtime article's declared interface — an argument array with the four built-in placeholders `{python}`,
`{dest}`, `{lock}` and `{cache}` (`KR-45`) — and not code: a tool whose article declares none is passed over
with `STEP_KIND_NOT_BUILT`. It runs through F10's launcher as a `run` step does, with its cache under
`envs/.cache`. The folder is `dest` or `envs/<env>`, built beside its place and renamed into it, with
`.fire-env.json` naming the lock's, the tool's and the Python version: that record is what "in place" compares.
*What is not Fire's:* the packages are fetched by the tool and checked by it against the lock's hashes, and the
interpreter is obtained as the tool's article declares; neither goes through Fire's store, and the review says
so. Inverse: `remove_path` of the folder.

**D-F04-87 — `container`, and the `fetch` of an image.**

- *The runtime* is one the profile reports, by the absolute path of its program (`AR-F02-11`); a recipe
  requires it through `requires`, not Fire.
- *The image* is fetched only by a `fetch` of its pin: pulled by digest (`<image>@sha256:…`), then the runtime is
  asked for the digest it holds, which must be the pin's (`DIGEST_MISMATCH` otherwise, and the image is removed).
  Present before: in place, nothing recorded. Class S2: it lives in the runtime's store, outside Fire's root.
- *The run:* `<runtime> run --rm --pull never --name ever-fire-<run_id>-<n> --label
  co.ever.fire.run=<run_id>`, then `--network none` when the step publishes no port, and otherwise each port
  as `-p 127.0.0.1:<host>:<container>` — never on another address; each volume as `-v
  <absolute source>:<target>[:ro]`, its source a `fire_path`; `--device /dev/dri` and `/dev/kfd` for the two
  device words; for `gpus: all`, the runtime's own way to give every card; each environment value as one
  `-e NAME=value` element; the image by digest; then the step's arguments. **Never** a privileged container, the
  host's network or processes, an added capability, a relaxed security option, or the runtime's own socket.
- *Expectation, time, cancel:* as `run` (D-F04-33, D-F04-58), over the container's output; a cancel or the time
  ends it through the runtime (`kill`), and the action waits until the runtime reports it gone.
- *`remove: false`* keeps the container — the effect, recorded as `remove_container { name }` — for a later step
  that starts it (F10); class S2.

**D-F04-88 — A variant's own `rollback` steps.** A variant that declares `rollback: [steps]` adds them to the
automatic inverses; it does not replace them.

- The steps are resolved with the variant, from the same values, checked like any step, and listed in the review
  under "how this is undone" with their class. They are part of the approved list, with the phase `rollback`, and
  so of its digest; `Executor::run` never carries out an action of that phase.
- The first effect of the variant that has no automatic inverse — an `installer`, or a step the recipe marks
  `irreversible: true` — gets the undo record `rollback { recipe, variant }`, written before that effect, once per
  variant per run.
- When an undo reaches that record (after every later record, D-F01-19), it carries out the declared steps: the
  run's approved rollback actions are resolved again and compared with their digest as a resume is (a release that
  moved is `UNDO_FAILED` with that reason, never a different set of steps); each is journalled with `step` and
  `result` lines of phase `rollback`; an S3 one goes through the helper. A rollback step has no undo of its own.
  The release the run was resolved from must still be on disk while the run has open effects (`AR-F03-21`).
- `Capabilities.rollback_steps` is true from M4.

**D-F04-89 — `switch_variant` without a new review.**

- At plan time every eligible `switch_variant` alternative of the selected variant whose `to` names another
  variant **of the same recipe** is resolved too, and the review lists it: "if `<step>` fails: `<variant>`",
  with its actions, downloads, class and consent. Those lists are the plan's `alternates`, with their own digest,
  `Plan.alternates_sha256` (`AR-F01-20`, `AR-F09-21`); the grants must reach their class and their flags.
- When that step fails and the run takes that alternative, the failed variant's finished actions of this recipe
  are taken back first — their undo records applied newest first and journalled, as `exec::reopen` does — and
  then the other variant's actions run, compared with their digest first. Nothing is switched to that the person
  was not shown; a `to` that names another recipe, or an alternate that was not listed, returns to `REVIEW`, as
  in M3.

**D-F04-90 — `tar.zst` and `tar.xz`.** The tar layer is the one `tar.gz` uses — every refusal of D-F04-32 and
D-F04-53, the same manifest — over two more decoders, both pure Rust:

- `tar.zst`: `ruzstd`'s streaming decoder, already a dependency of `fire-kb`. Every frame of the file in turn;
  a skippable frame is skipped. A frame whose window is larger than `Limits::unpack_window_bytes` (256 MiB) is
  refused before anything is set aside for it (`UNPACK_REFUSED`, "a window larger than Fire reads").
- `tar.xz`: `lzma-rust2` (Apache-2.0), with its speed-ups off — the crate then forbids unsafe code — and its
  memory per block bounded by the same limit. Every stream of the file in turn, with the padding the format
  allows between two; each stream's own check (CRC32, CRC64 or SHA-256) is verified by the decoder, besides the
  pin's SHA-256 over the whole file, which was compared before. Its encoder is used by the tests alone.
- A file that ends in the middle of a frame or a stream is `UNPACK_REFUSED`; bytes after the last frame that
  are not one are refused too, and so is anything but zero padding after a tarball's end, up to
  `Limits::unpack_trailing_bytes` (1 MiB). `Capabilities.archive_formats` gains both words.

**D-F04-98 — A symbolic link to a file beside it is unpacked; every other link is refused** (the knowledge
base's reading `R-K01-0`; amends D-F04-32's "a link of any kind"). Every Linux and macOS archive of the engines
the knowledge base pins holds ten to eighteen symbolic links — a shared library under its version-less
names (`libx.so` → `libx.so.1` → `libx.so.1.2.3`) — so refusing every link means no install on either system
can run. A link in a tarball is accepted when, and only when:

- it is a **symbolic** link — a hard link is still refused: its target is a path in the archive, not a name
  beside it;
- its target is a **plain file name**: no `/` or `\`, not `.` or `..`, not empty, no drive, and no name a
  supported system reserves (the rules a path's component is held to, D-F04-13);
- the target, in the **same folder**, is a file the archive itself holds — directly, or through other links
  of this kind in that folder, followed at most as many times as there are links (so a cycle is refused);
- its own name passes every rule an entry's name passes (D-F04-32): it is counted as an entry, and two
  names that differ only by letter case are still refused.

Anything else is `UNPACK_REFUSED` with the entry's position: a target with a separator, `..`, an absolute
target, a target the archive does not hold, a target that is a folder, a cycle. Links are made after every
file is written, inside the folder the unpack works in, so the rename into place still makes the whole
folder appear at once. *How a link is made:* on Linux and macOS a symbolic link whose target is the plain
name, exactly as the archive says; on Windows a hard link to the file it ends at — no privilege is needed,
and both names are one file — or, where the volume cannot hold one, a copy, counted against the bytes the
archive may unpack to. *What the manifest says of it:* each link is listed as a file with the size, the
SHA-256 and the "runs" mark of the file it ends at, so the check before a launch and the "in place" check
read through it to the same bytes. A `zip` holds no such link from the systems Fire installs on, and a link
in one is still refused.

**D-F04-91 — What a `run` step's program may write.** M3 confines the working folder, the environment and the
lifetime, and says that it does not confine writes (D-F04-33). M4 asks F10's launcher for a confinement of writes
(`AR-F10-20`); what each system can and cannot enforce, without an administrator:

| | Linux | macOS | Windows |
|---|---|---|---|
| How | the kernel's Landlock rules, set in the child before the program starts; no process can widen them afterwards | a sandbox profile, through `/usr/bin/sandbox-exec` | the program runs at low integrity, and its working folder is labelled low |
| Writes allowed | its working folder, and `/dev/null` | its working folder, and the system's temporary folders the profile names | folders labelled low: its working folder, and the low folders the system gives every low process |
| Network | a TCP connection is refused (the network rules of kernel 6.7 and later) | an outgoing connection is refused | not confined |
| Reads | not confined: everything the user can read | not confined | not confined |
| Cannot | a kernel older than 5.13: nothing is confined | the tool is deprecated by its maker and may go: then nothing is confined | — |

The result line says which (`sandbox: landlock`, `profile`, `low_integrity` or `none`); "none" is said, never
hidden. No recipe can ask for a wider confinement, so a program that needs to write elsewhere is not one a `run`
step may start. **What stays true on every system:** a program running as the user can read what the user can
read. *With F10 §10.3* (D-F10-66 … D-F10-68, D-F10-70): the `result` line's `sandbox` is the
launcher's whole report — `network`, `writes`, the notes of what is less than whole and the Landlock version —
and the knowledge base's recipes have only reading `run` steps (a version, a device list, a list
of capabilities), which this confinement leaves as they are.

**D-F04-92 — Keeping an engine off the network** (designed here, built with F10). Linux: the same
Landlock network rules on the engine's process — it may listen on its port and connect nowhere. macOS: a sandbox
profile that allows listening on the loopback address and refuses every outgoing connection. Windows: a rule of
the system's firewall that blocks every outgoing connection of the engine's program, by its path — a
machine-wide change, so S3, added by the helper, recorded in its ledger and removed by undo
(`remove_firewall_rule`). A definition whose processes connect to each other over TCP must say so in its
`hardening` (`KR-49`) and is then not confined on Linux, because Landlock's rules name ports and not addresses.
*With F10 §10.3:* a definition that does not state `network` is asked for `none` on Linux
and macOS (D-F10-65); on Windows the rule is the built-in action `os/firewall`, placed right before the
recipe that registers a service that states `none`, with the undo record `remove_firewall_rule { name }`
(D-F10-68, D-F10-69, D-F10-75).

**D-F04-93 — System scope.** Spec F01 owns the state root; this is what the helper does for it (D-F01-32).

- *Windows.* `%ProgramData%\Ever\Fire` is made by the helper with a protected access list — SYSTEM and the
  Administrators group, full control, inherited by everything below, and nothing else; the system service's
  account (M7) is added when it exists. In system scope every open checks that list, and one that grants anyone
  else anything is refused (exit 6, `permission_denied`, reason `ACCESS_TOO_WIDE`). With that built, system
  scope is supported on Windows.
- *Linux and macOS.* The root is owned by root — or by the account F17 creates for the service — with mode
  `0700` and files `0600`, checked on open as `admin.token` is. `std::os::unix::fs` does it with no unsafe
  code.
- *Who uses a system root:* a process with those rights — an elevated terminal, a controller (F19), the system
  service (M7). It still sends S3 actions through the helper, started without a prompt (D-F04-73).
- `fire-state` stays free of unsafe code (D-F01-23): it takes a trait, `AccessGuard` (`make`, `check`); the
  Windows implementation lives in `fire-helper`'s `sys::windows`, the Unix one in `fire-state`, and `fire-cli`
  hands it in.

### 11.5 The recipe, and what the model half gains

**D-F04-94 — The recipe's schema does not change shape in M4.** Every kind above is already in
`recipe.schema.json` (schema 1); M4 carries them out. What M4 needs of the knowledge base is optional or
a rule of its validator, so every recipe of every release stays valid: `KR-40` … `KR-50` (§11.7). The model half
gains:

- `step_class` as in D-F04-80 (`power_plan` S3; the `fetch` of an image S2; a kept container S2);
- `check`, the refusals of D-F04-81 … D-F04-89 that a recipe can be read for: a setting's `key` and `value` for
  its kind, a value with a reference, a `boot_param` with no later `reboot`, a `link` whose parameters are not of
  the two kinds, a `group_member` or `power_plan` with a value, a `switch_variant` whose `to` names no variant;
- `resolve` for every kind, and `resolve_step(recipe, variant, phase, step, bindings, release)`: the one step
  from given values, which the helper uses (D-F04-75, check 7) and which `resolve` itself is built on, so that
  there is one reading of a step;
- `preview`: `elevation: true` on an action the helper carries out, `restart: until` on one that makes the run
  wait.

**D-F04-95 — What a build can carry out depends on the machine.** `Capabilities::m4(system, helper, runtimes)`
replaces `m3()` for planning: the kinds of D-F04-80 for that system, both new archive formats, `rollback_steps`,
and S3 kinds only when the helper is installed — otherwise each is passed over with `ELEVATION_UNAVAILABLE` and
the reason, at plan time. `container` and an image's `fetch` only where the profile reports a runtime.

### 11.5a The types, the model half and the helper

**D-F04-97 — Choices §11 leaves to the code.** Each is a place where the text above leaves a choice.

- *The request names the action's position* (`n`): it is part of the action, so of the digest the helper
  compares, and the step's own position (`step.n`) is not the same number.
- *The helper is handed its keys per channel* — `keys: &dyn Fn(Channel) -> TrustedKeys`; the binary passes
  `TrustedKeys::compiled_in`, a test the keys of the release it signed. Its floor is kept by the channel's
  word in `helper/trust.json`.
- *A setting is set and put back by two calls* (`set_setting`, `restore_setting`), because putting a kernel
  parameter back means taking Fire's line out of its file **and** writing the running value that was there,
  which setting it again would not do.
- *`boot_param` is checked and passed over*: `check` refuses one with no later `reboot`, and
  `Capabilities::m4` passes a variant holding one over as not carried out, until the two boot-loader paths
  of D-F04-83 are built and proven on a test machine. So are `pacman` and a `pkg` with `repo` (§11.1).
- *`link`, `py_env` and `container` are checked and classed here*, and carried out as D-F04-130, D-F04-139 and
  §20 say; a build that does not carry one out passes a variant holding it over with `STEP_KIND_NOT_BUILT`.
- *An installer is handed text only.* A parameter in its arguments is rendered as text; a path or a stored
  file is `PATH_REFUSED`, so an administrator's process is never pointed into a person's state root.
- *`resolve_step` makes the four elevated kinds only*, from given values; `resolve` is built on the same
  function for them (`elevated_body`), so the two readings cannot differ — a test compares the digests.
- *The executor refuses the four new actions* (`STEP_KIND_NOT_BUILT`, before any record) without its elevated
  path (D-F04-99).
- *The helper's folder on Windows* is given its access list with the system's own `icacls` tool, each time
  the helper starts; on Linux and macOS it refuses a folder that is not root's or that others may write.
  A folder a standard user made before the helper first ran is reset to that list, but what it held is not
  proven to be the helper's: checking the folder's owner through the system's access-list interface is not
  built yet.

**D-F04-99 — The executor's elevated path.**

- *The way to the helper is a trait of the model half*, `Elevation`: `before(body)` reads, as the user,
  what an action would change; `ask(request, run_id, journal_seq)` hands the helper a request file and
  answers what the helper's ledger then says of that key — `Elevated::Ended { line, code, detail }`,
  `Declined` or `Unavailable`. The executor never links the helper: the command line implements the trait
  over `fire_helper::launch` and the ledger, and the tests over the helper's own library and `FakeSystem`.
- *`Executor::with_elevation(through, release, bindings)`* hands it the trait, the number of the release
  the list was resolved from, and each recipe's resolved values by the recipe's id, which the helper
  resolves the action from again. Without it, a list holding a `pkg`, `installer` or `os_setting` action is
  not started (`ELEVATION_UNAVAILABLE`, before any record); `reboot` is refused without a way to wait for a
  restart (D-F04-100).
- *The five writes:* the `step` line; `before` read as the user — an action whose effect it shows already
  there is `skipped`, `already`, and asks nothing; the undo record (`remove_packages` or `restore_setting`,
  or `irreversible` for an installer that is no package file) with that `before` and class S3; the
  ownership line (`package` or `setting`); the request, written to `runs/<run_id>/helper/<journal_seq>.json`
  and handed to the helper; the `result` line, `ok` with `through: helper` when the ledger's last word is
  `done`.
- *A refusal, a declined prompt and an unavailable one change nothing*: the record is journalled as taken
  back without anything applied — no second prompt for an effect that never began. A `failed` line means
  the effect began: its inverse is asked of the helper like any undo.
- *Undo:* an undo record of class S3 or S4 that is not irreversible is undone by asking the helper with
  the request its effect was asked with, its `op` set to `inverse`, written beside it as
  `<journal_seq>.inverse.json`; a record whose request was never written asked nothing and has nothing to
  undo. `Inverse::with_elevation` hands the inverses the same trait.
- *Proven* through `crates/fire-recipe/tests/elevated_exec.rs`: a `pkg` and an `os_setting` carried out
  through the helper's library over `FakeSystem` — one prompt each, the release verified from disk, the
  action re-derived and its digest compared — then found in place by a second run, then undone through the
  helper's ledger back to the machine as it was; a declined prompt leaves nothing open and the same run is
  carried on; a list that needs a helper is not started without one.

**D-F04-100 — Waiting for a restart.**

- *A trait of the model half*, `Waiting`: `boot()`, `set_hook(run)`, `clear_hook(run)`.
  `Executor::with_waiting` and `Inverse::with_waiting` hand it in; without it a list holding a `reboot`
  action is not started. `fire_helper::ResumeHooks` is the real one: the boot from the system layer; the
  hook an autostart entry on Linux (only in a desktop session; otherwise `hook: none`), a login item on
  macOS, a `RunOnce` value on Windows — each in the person's own profile, each running `fire setup --resume
  <run_id>`. No test sets a real hook; the tests check the text a hook holds.
- *The `reboot` action* is the five writes around the hook: its `step` line; the undo record
  `remove_hook { run_id }` and the ownership line `hook`; the hook; the `result` line `ok` with
  `waiting: true`, `boot`, `until: boot` and `hook: set | none`. The call then ends with
  `RunEnd::WaitingRestart { n }`, and the command moves the run to `WAITING_REBOOT` and exits 12.
- *Going on:* every later call first looks for the last finished `reboot` whose hook is not cleared. On the
  boot it recorded it answers `WaitingRestart` again and does nothing; on another boot it clears the hook
  through its undo record, journalled as undone, and the run goes on. An undo clears the hook with
  everything else.
- *A setting in the person's own profile* (class S2) is not sent to the helper, which refuses anything
  below S3: until Fire sets it as the person, the executor refuses it before any record.
- *Not yet:* an installer's `reboot_required` exit, a `group_member`'s sign-in and the module and kernel
  settings still do not make the run wait (the built-in `os/reboot` of D-F04-84); the command line does not
  yet hand the executor `ResumeHooks`, and `--resume` is not built (D-F15-27).
- *Proven* by `a_run_waits_for_a_restart_and_goes_on_only_on_another_boot`: a package, then a restart — the
  hook set, the same boot waits and asks nothing, another boot clears the hook and finishes; a list that
  needs a restart is not started without a way to wait; an undo of a waiting run clears its hook.

### 11.6 What is proven where

**D-F04-96 — What is proven without a test machine, and what waits for which test machine.** What the last
column names is never run on a build machine, by a person or by a test.

| Claim | Proven without a test machine by | Its runtime proof needs |
|---|---|---|
| The helper's checks, ledger and inverse; the order of the five writes for an elevated action; a stop after each; undo and resume through the helper | the helper library over `FakeSystem`, and the executor over a fake `Elevation` | — |
| `tar.zst` and `tar.xz` | archives made in the tests, hostile ones among them | — |
| Selection, class, check, resolve and preview of every kind | the model half's tests, over recorded profiles of each system | — |
| The real system layer, the elevation launcher and the resume hooks compile and pass the lints | the six cross-builds of every pull request | — |
| The elevation prompt, a declined prompt, a standard user asked for an administrator's password | — | a Windows 10 or 11 x64 test machine where elevation may be used; Windows on ARM64 |
| `winget`, `msi` and `exe` installers, the "restart needed" exit, a driver installer | — | the Windows machine, one with an NVIDIA card |
| Registry values under both hives; `RunOnce` after a real restart; the system scope access list; the firewall rule | — | the Windows machine |
| `pkexec` and `sudo`; `apt`, `dnf`, `zypper`; `sysctl`, `systemd`, module options, `grubby` and `update-grub`; groups; lingering; the autostart hook after a restart; Landlock | — | Linux x64 test machines (a Debian-family and a Fedora-family distribution, kernel 6.7 or later for the network rules), one with an AMD and one with an NVIDIA card; Linux on ARM64 |
| `sudo` and Homebrew on macOS; the `pkg` installer; the login-item hook; `sandbox-exec`; `pmset` | — | a Mac on ARM64; one on x86-64 |
| A container runtime: an image by digest, a run, a kept container | — | the Linux machine with a runtime |

### 11.7 Requests, acceptance and questions

**Acceptance** (each a test; none touches the operating system):

- **A-F04-30** `fire-helper`'s manifest and its resolved dependencies name none of the crates D-F04-72 forbids;
  unsafe code appears only in its `sys` modules.
- **A-F04-31** Over `FakeSystem`, a request that fails each check of D-F04-75 — an unreadable request, a linked
  root, a release with one byte changed, a release older than the helper's floor, a development release, a step
  of class S2, a value outside its range, a digest that is not the helper's own resolution, an artifact whose copy
  differs from the pin, a before-state that changed — writes one `refused` line with that code and makes no call
  to the write half.
- **A-F04-32** A request that passes applies one effect, writes `intent` then `done`, and an `inverse` for the same
  key restores exactly the fake's earlier state; an `inverse` for a key with no ledger entry, for another user or
  another root, changes nothing.
- **A-F04-33** For an elevated action stopped after each of the five writes, a resume ends in the state an
  uninterrupted run leaves, and the helper's ledger and the run's journal agree.
- **A-F04-34** `pkg`: a package at another version is `DEST_EXISTS` before any call; the inverse removes exactly
  `appeared`, and refuses when the dry run would remove more.
- **A-F04-35** `installer`: each class of exit code ends as D-F04-82 says; `reboot_required` leaves the run
  `WAITING_REBOOT` with the hook set through the fake `ResumeHook`, exit 12.
- **A-F04-36** A run that waits: the same boot answers 12 and does nothing; another boot clears the hook, journals
  it undone and carries the run on; `fire undo` of a waiting run clears the hook.
- **A-F04-37** Every `os_setting` kind's `key` and `value` rules of D-F04-83 are checked, and each refusal names
  its field; a `boot_param` with no later `reboot` is refused.
- **A-F04-38** `tar.zst` and `tar.xz`: both unpack whole with their manifest; several frames and several streams;
  a window above the limit, a truncated file and trailing bytes are each refused and leave nothing; every hostile
  entry of A-F04-22 is refused in both.
- **A-F04-39** A declared `rollback` list is in the review and its digest, is not run by the executor, and is
  carried out by an undo at its record, through the fake helper for an S3 step.
- **A-F04-40** A `switch_variant` alternate that was listed runs after the failed variant's actions are taken
  back; one that was not listed returns to `REVIEW`.
- **A-F04-41** A declined prompt and an unavailable one each end the action with its code, exit 17, nothing of the
  action done, and the run carried on by the next `fire setup`.
- **A-F04-42** In `tar.gz`, `tar.zst` and `tar.xz`: a chain of symbolic links to a file beside them unpacks, each
  listed in the manifest with the bytes it ends at, and reads as that file; a link whose target holds a
  separator or `..`, is absolute, is not in the archive, is a folder, or closes a cycle, and every hard link, is
  refused with its entry's position and leaves nothing (D-F04-98).

**Requests to the knowledge base** (`ever-co/fire-kb`; all optional or validator rules, none changes what
an existing recipe may say):

- `KR-40` `os_setting`: the `key` syntax and the allowed `value` per setting of D-F04-83, in the schema's
  descriptions and in the validator; no reference in a setting's value; no value for `group_member` and
  `power_plan`; `power_plan`'s key one of `performance`, `balanced`, `power_saver`.
- `KR-41` The validator's class table agrees with Fire's where Fire is stricter: `power_plan` S3; the `fetch` of a
  `container-image` pin S2; a `container` with `remove: false` S2. Until it does, such a variant is refused by Fire
  as understated (D-F04-7).
- `KR-42` `pkg.repo` names a key without a repository. Either an optional `source` (a pin of a new kind,
  `repo-source`, a file of the bundle) beside it, or `repo` is withdrawn; until then a `pkg` with `repo` is not
  carried out.
- `KR-43` The validator refuses a `boot_param` with no `reboot` step after it in the same variant.
- `KR-44` The validator refuses a `link` whose `source` is not a `ref: model` parameter or whose `into` is not a
  `ref: fire_path` one.
- `KR-45` `article-runtime.schema.json` gains an optional `py_env` section: the argument array a tool is started
  with to build an environment from a lock, with the placeholders `{python}`, `{dest}`, `{lock}`, `{cache}`.
- `KR-46` `step_reboot` gains an optional `until` (`boot` or `sign_in`; absent: `boot`).
- `KR-47` The index marks an `installer` step `irreversible` when its variant declares no `rollback` and its
  subject has no `uninstall` recipe, and counts an installer with `reboot_required` codes in the variant's
  `reboots`.
- `KR-48` An installer pin's `format` is one of `exe`, `msi`, `pkg`, `deb`, `rpm`; the validator refuses
  `dmg` and anything else under an `installer` step.
- `KR-49` A service definition's `hardening` may state `network: none | loopback | any`, so that a definition
  whose processes talk to each other over TCP is not confined (D-F04-92).
- `KR-50` The validator refuses a `pkg` step with `manager: pacman`, and a `switch_variant` whose `to` names
  neither a variant of the recipe nor another recipe.
- `KR-51` `os_setting` gains the setting `linger` (Linux; class S3; `key` the account, a user name; no value):
  the account's own services keep running after it signs out (D-F04-101). An added member: every existing
  recipe stays valid.
- `KR-52` Elevation as the exception (D-F04-102): an optional message key `why_elevated` on a step of class S3
  or S4, saying why no way without an administrator fits; and a review rule that a recipe whose result can be
  had both ways offers the way without one at least at the same priority — first for the Visual C++ runtime
  and the Vulkan loader, where an engine's build can carry them itself.

**Requests to other specs:**

- `AR-F01-20` Types first: `UndoAction` gains `remove_link`, `remove_hook`, `remove_image`, `remove_container`,
  `rollback`; `OwnedKind` gains `link`, `hook`, `image`, `container`; `ActionCode` the four of D-F04-79;
  `ActionBody` a member per kind of D-F04-80; `fire_types::helper` with `HelperRequest` and `LedgerLine`;
  `Plan.alternates_sha256`; the layout's `helper/` under the system root and `runs/<run_id>/helper/`.
- `AR-F01-21` A run's `logs/` may hold a copy of a helper's log, redacted as every log is.
- `AR-F02-10` The probe reports `os.boot`, the identity of the boot (D-F04-84). `AR-F02-11` It reports the
  container runtimes with the absolute paths of their programs, and which package managers the system has.
  `AR-F02-12` It reports the shared runtimes an engine build loads and the system provides — first the Visual
  C++ runtime on Windows and the Vulkan loader on Linux — present or not, with the version, so that a recipe
  can ask for them in `requires` and skip their install where they are (D-F04-81, D-F04-82).
- `AR-F03-20` `fire-kb` offers verification of a release already on disk, read once into memory, with the keys,
  the floor and the clock as arguments (D-F04-75, check 3) — `verify` with `Content::Files` is most of it.
  `AR-F03-21` A release a run with open effects was resolved from is not removed.
- `AR-F09-22` The run hands the executor the release number and each recipe's resolved values
  (`Executor::with_elevation`, D-F04-99), and the undo hands `Inverse::with_elevation` the same way to the
  helper.
- `AR-F09-20` The run knows `WAITING_REBOOT`: it enters it on a `waiting` result, leaves it on another boot, and
  `fire setup --resume <run_id>` carries that run. `AR-F09-21` The review shows elevation, restarts and the
  alternates of D-F04-89; the grants reach S3 and S4 from the approval (without it, the run refuses any class above S1).
- `AR-F09-23` The review shows, with a variant's elevated steps, why it needs an administrator
  (`Selection::elevated_because`, and the recipe's `why_elevated` when there is one), and before a grant above
  S2, which variant the grant would select instead of the one that needs none (D-F04-102).
- `AR-F10-20` The launcher confines writes as D-F04-91 says, and reports which confinement it applied. *Taken*
  by F10 §10.3.
- `AR-F15-5` The flags and exit codes of D-F15-27.
- `AR-F17-1` F17 installs `fire-helper` beside `fire`, signs it as it signs `fire`, lists its digest in the
  release manifest, installs the polkit action on Linux, and removes the system root's `helper/` on uninstall
  after applying the ledger's open entries.
- `AR-F17-2` On Linux, registering the per-user service reads the account's lingering (D-F04-101) and, when it
  is off, says that the service stops at sign-out and offers the `linger` step; it is never turned on silently.

**Open questions:**

| # | Question | Default applied |
|---|---|---|
| **Q-F04-13** | One prompt per elevated action can mean three prompts for one driver. Batch the elevated actions of one variant into one invocation? | No: one verified action per invocation, so that each approval means one thing. Revisit with measurements of real recipes. |
| **Q-F04-14** | macOS without a terminal: no elevated step in M4. | Accepted until the signed application (M7) brings the graphical prompt. |
| **Q-F04-15** | Should Fire restart the machine itself by default when a step needs it? | No. It waits, says so and carries on after the person restarts; `--reboot now` asks it to. |
| **Q-F04-16** | Homebrew is S3 but needs no administrator. | It keeps S3 — it changes the machine for every user — and runs as the user (D-F04-81). |
| **Q-F04-17** | `power_plan` is S2 in the knowledge base's table and S3 in Fire's. | S3: the plan is the machine's, not the user's (`KR-41`). |

## 12. M4 — the four shapes the knowledge base asks for

The knowledge base's M4 spec (`ever-co/fire-kb`, `specs/K01-m4-families/spec.md` §6) names the right engine
build for every family and asks Fire for four things: a program path per system (`R-K01-1`),
several archives in one folder (`R-K01-2`), the plan's layer placement as a recipe fact (`R-K01-3`) and a
candidate's backend from the variant the machine selects (`R-K01-4`). This section is what this spec owns of
them; F10 owns the definition's shape (D-F10-62), F06 the facts (D-F06-42), F09 the backend (D-F09-70).

**The rule all four keep.** Every change is optional in the schema and in Fire's types. A knowledge release
without the new fields reads, selects, resolves and ranks exactly as before: no action of an existing list
changes its canonical bytes, so no digest of a plan changes, and the rankings of every release fixture this
repository holds are byte for byte what they were (A-F04-47, A-F09-40). Fire knows the shapes; which engine
needs which, and every option it is handed, stay in the knowledge base.

### 12.1 A program per system (`R-K01-1`)

**D-F04-103 — A definition's program is chosen by the machine's system when it is registered.** F10's
definition may state `exec.bin` as one path, as before, or as one path per operating-system family
(D-F10-62). `register` resolves the path stated for the `os.family` fact the recipe is resolved against — the
profile the plan is for, never the system Fire happens to run on — and the instance's record holds that one
path, as it does for a single path; nothing after `register` knows there were several. A definition that states no
path for the machine's family, or a machine whose family is not reported, is `RECIPE_INVALID` with the field
`steps.<n>.exec.bin` and the family named, at plan time: the release contradicts itself (a variant for that
system registers a definition with no program for it), which the knowledge base's validator refuses too
(`KR-53`). `check` checks every path of the object for every value its parameters may take (D-F04-13).

*Why per system and not one definition per variant.* The two Windows archives and the four Linux and macOS
archives of the first engine differ in one string: where the server is. A second definition would repeat the
arguments, the probes, the stop and restart policies and the API for that string, and the index carries one
definition per service name. When two systems need different arguments, that is a second definition, and
nothing here prevents it.

### 12.2 The plan's placement reaches the engine (`R-K01-3`)

**D-F04-104 — A split the service cannot pass is refused at plan time.** F06 adds two facts a recipe reads
(D-F06-42): `plan.layers_on_device`, the number of the model's layers the plan places on the best device, and
`plan.split`, true exactly when the plan places the rest in system memory. D-F04-15's check grows by one
clause: **in a plan that splits**, a `serve` recipe of an engine must apply `plan.layers_on_device` — a
parameter that reads it is used as a whole value of the service's `exec` — or it is `PLAN_FACT_NOT_APPLIED`
with the fact's name, and the recipe is not offered. A plan that places the whole model on its device (a card,
or the processor) does not require it: that is what an engine does unless it is told otherwise, and an engine
for which it is not says so in the arguments its definition states. *Effect on existing plans:* none on any fixture this
repository holds. A split on a card can be planned with a variant that cannot pass it only where a card's
Vulkan status is `ok`, which no recorded or written profile reports; without this check such a plan would fail
at its start, after the downloads, and with it the plan is refused before them.

**D-F04-105 — A conditional argument may add a reference.** `{ if: <bool parameter>, then: … }` adds its
`then` when the parameter is true and nothing otherwise. `then` may be one reference to a parameter of the
recipe as well as a literal — one value, never text and a reference mixed (D-F04-13) — resolved as any argument
is, and held to the same rules of where a parameter may stand. So one definition can hand the engine the layer
count only in a split: `{ if: split, then: "--its-option" }, { if: split, then: "{layers}" }`, with `split`
reading `plan.split` and `layers` reading `plan.layers_on_device`. A reference inside a conditional element
counts as used for D-F04-15 and D-F04-104. A literal `then` resolves exactly as before.

### 12.3 Several archives in one folder (`R-K01-2`)

**D-F04-106 — `unpack` may take further archives into the same folder, as one unpack.** A step may state
`also: [<artifact>, …]` (one to four pins) beside `artifact`. The archives are unpacked in that order into the
one folder D-F04-32 makes beside the destination, and renamed into place together: whole or not at all, one
effect, one path, one undo record. What D-F04-32 and D-F04-98 refuse in one archive is refused across them —
a name an earlier archive's entry has, or has but for letter case, is `UNPACK_REFUSED` with the entry's
archive and position, so no archive writes over another. **A link (D-F04-98) ends, through links of its
own archive, at a file of its own archive**: each archive is whole by itself, and none reaches into
another's files — a link that would is `UNPACK_REFUSED` (`a link to a file of another archive`). Links are
still made once every archive is written. The bounds of D-F04-39 are for the whole folder; the
room the pins state (`unpacked_bytes`, `entries`) is summed where every pin states it. Each pin is read from
the store as `artifact` is, so the variant fetches it in an earlier step. The manifest lists every
file once and names the archives, in order, by their digests: `UnpackManifest.artifact_sha256` is the first,
`also_sha256` the rest (absent when there are none, so a manifest of one archive keeps its bytes). "In place"
means a manifest naming the same archives in the same order, with every file it lists as it was. The action
carries the further pins as `also` (absent when empty: an action of one archive keeps its canonical bytes),
the preview names each archive, and the executor hands each stored file to the unpack in order. *First need:*
the CUDA build of the first engine on Windows, whose backend library imports the toolkit's libraries from a
second archive of the same release, unpacked beside it.

### 12.4 Proven, and what waits for a machine

**D-F04-107 — What this section proves without a test machine, and what it does not.** The four shapes are
proven by the model half's tests over recorded and written profiles of the three systems, by the executor's tests
over archives made in the tests, and by `fire plan` on the families' profiles against a release compiled from the
knowledge base's M4 recipes (F09, A-F09-41). None of it starts an engine on Linux, on macOS or on a card: whether the
server stands where the definition says on those systems, whether the CUDA backend loads from two archives,
and whether a split with the layer count the plan gives allocates, waits for test machines of those families —
a Linux x64 machine with an AMD or NVIDIA card, a Mac on ARM64, a Windows x64 machine with an NVIDIA card.

### 12.5 Acceptance, requests

- **A-F04-43** A definition with a per-system `exec.bin` resolves, on recorded or written profiles of Windows,
  Linux and macOS, to that system's path, and the instance's record holds one path; a definition with no path
  for the profile's family is `RECIPE_INVALID` naming `exec.bin`; a definition with one path resolves to the
  same action, digest included, as before.
- **A-F04-44** In a plan that splits, a `serve` whose service does not use a parameter reading
  `plan.layers_on_device` is `PLAN_FACT_NOT_APPLIED`, with that field; one that passes it under `if: split` is
  resolved with the option and the layer count in its arguments; the same recipe for a plan that does not split
  resolves to arguments without them, equal to a recipe that never mentions them.
- **A-F04-45** A conditional element whose `then` is a reference adds that parameter's value when its condition
  is true and nothing when false; a `then` naming no parameter, a `bool`, an artifact or a service is refused
  as any argument is; a `then` mixing text and a reference is `ARG_MIXED_TEMPLATE`.
- **A-F04-46** `unpack` with `also`: two archives into one folder with one manifest naming both; a name both
  hold, in any letter case, is `UNPACK_REFUSED` and leaves nothing; a second run finds it in place; a stop
  before the rename leaves nothing; undo removes the folder; an action of one archive has the canonical bytes
  it had.
- **A-F04-47** Over every release fixture of this repository (`edge-43` … `edge-75`) and every recorded or
  written profile, `read`, `select` and `resolve` give the same actions, with the same digests, as without the
  four shapes.

**Requests to the knowledge base** (`ever-co/fire-kb`; each optional, so every existing recipe stays valid):

- `KR-53` `service.exec.bin` is a `fire_path` or an object of `windows`, `linux`, `macos`, each a `fire_path`, at
  least one; the validator refuses a variant whose `when` fixes `os.family` and that registers a definition
  stating no path for that family.
- `KR-54` A recipe variant may state `backend`, one of the priors' backends: the backend the variant's build
  runs the model on (F09, D-F09-70).
- `KR-55` A conditional argument's `then` is a literal or one reference to a declared parameter.
- `KR-56` `step_unpack` may state `also`, one to four artifact references, each a pin the validator resolves and
  whose format it checks as it does `artifact`'s.

## 12a. M4 — the device, a stronger check, a runtime archive's folder

Three requests of the knowledge base beyond the four shapes of §12: naming the one card a plan runs on to an engine
that would otherwise use every card (`R-K02-3`; F02 D-F02-53, F10 D-F10-63), a post-install check that reads
what the model answered (`R-K02-5`, `R-K02-6`), and the Linux CUDA build, whose runtime archive keeps its files in
a folder of its own (`R-K01-7`). §12's rule holds: every change is optional; a release without the new fields
reads, selects, resolves and ranks exactly as before, and every existing action keeps its canonical bytes
(A-F04-47).

**D-F04-117 — `register` resolves the device the plan runs on.** The device is the plan's: the class rules'
best device (`summary.best_device_id`), which is the device of the plan's placement on a card (F06, D-F06-43).
The backend is the one the selected **serve** variant states (`KR-54`, read for a serve variant too: the
build a serve starts is the build the install of the same plan unpacked, and both variants say so). Then:

1. The best device is the processor, the serve variant states no backend, or the profile lists at most one card
   in `gpus[]`: no device is named (`ServiceSpec.device` absent). The engine sees one card at most, and uses it.
2. Otherwise the definition's `devices` entry for that backend decides:
   - no entry: **`DEVICE_NOT_SELECTABLE`** with the backend — the engine would number and use every card it sees,
     and the plan is for one; the recipe is not offered, before anything is fetched;
   - `order: single`: no device is named;
   - `identifier: none`: `DEVICE_NOT_SELECTABLE` — several cards and nothing to select one by;
   - `uuid`: the key is `gpus[best].uuid`; `vulkan_index`: the key is `gpus[best].vulkan_uuid`; a key the
     profile does not state is `DEVICE_NOT_SELECTABLE` with the fact's name.
3. A definition whose own `env` states the selector's name is `RECIPE_INVALID` at `exec.env` (two values for
   one name).

`DEVICE_NOT_SELECTABLE` is a new `ActionCode`, a refusal at plan time like `PLAN_FACT_NOT_APPLIED` (exit code
10, §3.3). The preview of the `register` names the device and its selector — `gpu:… by
CUDA_VISIBLE_DEVICES (uuid)` — and `fire plan` prints it. *Effect on existing plans:* none on any fixture of
this repository: no release fixture has a variant that serves a card on a profile with two cards
(A-F04-47 says so). *Where the choice is made, and why not at the start:* the engine's backend and the key are
facts of the plan's machine; whether that device is still there is the start's (D-F10-63).

**D-F04-118 — A check may find a word in one of several members, without regard to letter case** (`R-K02-5`).
`JsonExpect` gains a fifth test and the members it reads:

```yaml
expect:
  status: 200
  json: { path: "choices[0].message.content", or_paths: ["choices[0].message.reasoning_content"],
          contains_any: ["paris"] }
```

`contains_any` is one to eight words, each non-empty literal text (never a parameter); `or_paths` is one to four
further members, stated only with `contains_any`. The test holds when the member at `path`, or one at
`or_paths`, is text that contains one of the words, both sides compared after Unicode lower-casing; a member
that is absent or not text is passed over, and none of them there is "the answer has none of the members". So
a model that thinks before it answers passes when its thinking names the word, and one that answers nonsense
does not. The same test holds in F10's probes, so a definition's `proof` may use it. Recorded as
`JsonTest::ContainsAny(words)` and `ResolvedHttpExpect.or_paths` (absent when empty: an existing action keeps its
canonical bytes). The answer's length is the body's: the request is a file of the release, whose `max_tokens`
the knowledge base states and Fire bounds only by `check_total`. The served context at least the plan's is
already a check (`gte` with a parameter, D-F04-62), which the knowledge base's verify recipes make.

**D-F04-119 — A check is made of the process the run started** (`R-K02-6`, F10 D-F10-64). Before it asks,
`http_check` reads the instance's status: an instance whose process ended is `CHECK_FAILED` with how it ended
(`exit` in its outputs); one the supervisor started again by itself (`restarts` above nought) is
`CHECK_FAILED` with `restarts: <n>`. A run's supervisor never restarts, so inside a run the second clause guards
against a later build that does, and the first replaces "the instance did not answer" with what happened.

**D-F04-120 — A further archive's one folder may be unpacked into a folder of the destination** (`R-K01-7`). An
`unpack` step may state `also_into: <fire_path>` beside `also`: a folder at or under `dest` (refused at plan
time otherwise, `PATH_REFUSED`). Each further archive must then hold exactly one folder at its top and nothing
beside it; that folder's own name is dropped, and what it holds is unpacked into `also_into`. An entry of a
further archive outside its one folder — a file at its top, or a second folder — is `UNPACK_REFUSED`
(`an entry outside the archive's one folder`). Everything else of D-F04-106 holds, on the names as they are
written: a name an earlier archive holds, in any letter case, is refused (folders the archives share are one
folder); a link ends at a file of its own archive; one manifest, one effect, one undo record. The action carries
it as `also_into`, relative to `dest`, and so does the manifest; both are absent when it is not stated, so an
existing action and manifest keep their bytes, and "in place" asks the same placement too. *Rejected:* a
library search path for the service — the loader's variables are reserved (D-F10-10), and the install's own
checks start the program as well; a `strip` count with an `into` — two fields for one need. *First need:* the
Linux CUDA build of the first engine: its runtime archive holds three libraries in a folder named after the
archive, and the backend library finds them by its run path, `$ORIGIN`, which is the engine archive's
`llama-<build>/`.

- **A-F04-55** On the written two-card server with a serve variant stating `cuda12` or `cuda13` and a definition
  stating `devices`: the `register` action's spec names the best device, `uuid`, its UUID and the variable, and
  the preview says so; the same definition without the backend's entry, with `identifier: none`, and a profile
  without the card's UUID are `DEVICE_NOT_SELECTABLE`; one card, the processor and `order: single` name no
  device; a definition whose `env` states the variable is `RECIPE_INVALID`.
- **A-F04-56** `contains_any` holds on the word in `path`, in an `or_paths` member, in any letter case; not on
  a member that is a number, nor when every member is absent; `or_paths` without `contains_any`, an empty word,
  a parameter as a word and nine words are refused at `check`; an action without them keeps its bytes; F10's
  probe agrees with the check on every case.
- **A-F04-57** An `http_check` of an instance whose process ended is `CHECK_FAILED` with its exit; of one with a
  restart counted, `CHECK_FAILED` with `restarts`.
- **A-F04-58** `unpack` with `also_into`: an engine archive with one folder and a runtime archive with one folder
  of another name end in one folder of the destination with one manifest naming both; an entry outside the
  further archive's folder is `UNPACK_REFUSED` and leaves nothing; a name both hold is refused; a second run finds
  it in place; an `also_into` outside `dest` is `PATH_REFUSED` at plan time; an action without it keeps its
  bytes.

**Requests to the knowledge base** (each optional): `KR-58` the service definition's `devices` (D-F10-63) and a
serve variant's `backend`; `KR-59` `contains_any` and `or_paths` in `json_expect`, with the validator's rules
above; `KR-60` `also_into` in `step_unpack`, a `fire_path`, only with `also`.

What only a machine proves: the device selection on a two-card NVIDIA machine and on a machine with a card
beside processor graphics; a thinking model's reasoning member named as the engine names it; the Linux CUDA
build loading its runtime libraries from the folder `also_into` makes — the Linux x64 machine with an NVIDIA card.

## 13. M4 — what the entry points need of §11, and the rest of its vocabulary

§11 covers the helper, the four elevated kinds through the executor and waiting for a restart, and leaves the
entry points and five kinds. This section is the executor's half of carrying an elevated or restarting plan
through `fire setup` (F09 §12, F15 D-F15-28 … D-F15-30) and of the kinds §11 leaves. The rule of §11 holds: on a
build machine nothing is elevated, installed, set or restarted; every effect is behind a trait; every test uses
a fake (`FakeSystem`, a recording `Elevation`, `Personal` and `Waiting`), and through the built binary the
development stand-in of F15 D-F15-30.

**D-F04-110 — A setting in the person's own profile is set by Fire, as the person** (closes the refusal of
D-F04-100). The model half gains a trait, `Personal`: `before(body)` reads the setting as `Elevation::before`
does, `set(body)` makes the change, `restore(setting, key, before)` puts back what was there. The command
implements it over the helper's own system layer (`fire_helper::Native`) running in Fire's process, as the
person — the code that writes `user_env`, `launchd_env` and `registry_value` under `hkcu` already exists there and
needs no administrator; the tests implement it over `FakeSystem`. `Executor::with_personal(personal)` and
`Inverse::with_personal` hand it in. The action is D-F04-21's five writes: the `step` line; `before`, read now —
a setting already at its value is `skipped`, `already`, and nothing is recorded; the undo record
`restore_setting { setting, key }` of class S2 with that `before`; the ownership line `setting`; the change; the
`result` line `ok` with `through: person`. A change that fails is put back through its record and journalled.
Without `with_personal` a list holding one is refused before any record (`STEP_KIND_NOT_BUILT`, as before). An
undo record of class S2 and action `restore_setting` is applied through `Personal::restore`, never the helper.

**D-F04-111 — After an installer that asks for it, a group change or a module setting, the run waits for a
restart** (the built-in `os/reboot` of D-F04-84). The helper's `done` line says `restart_needed` for an
installer whose exit code was one of its `reboot_required` (its detail is `RESTART_NEEDED`); a
`kernel_module_option` needs one by its nature, and a `group_member` needs a new sign-in. The action's `result`
line then says `restart_needed: true` and `until` (`boot`, or `sign_in` for a group), and the executor carries out
the built-in `os/reboot` at once, which is no action of the list and has no number of its own: its `step` line
(the built-in step `os/reboot`, with `after: <n>`), the undo record `remove_hook { run_id }`, the ownership line
`hook`, the hook, and its `result` line `ok`, `waiting: true`, `boot`, `until`, `hook: set | none`. The call ends
`WaitingRestart { n }`. A later call treats the last `os/reboot` whose hook is not cleared as it treats a
`reboot` action (D-F04-100): the same boot waits and does nothing; another boot clears the hook and the run goes
on. For `until: sign_in` the boot is still what is compared: a restart is a new sign-in, and a sign-out alone is
not something Fire can see without a service (M7). A list that may need one — an `installer` that declares
`reboot_required` codes, a `group_member`, a `kernel_module_option` — is not started without `with_waiting`
(`STEP_KIND_NOT_BUILT`, before any record).

**D-F04-112 — A restart on request is the helper's, and only for a `reboot` of the list** (D-F04-84's `--reboot
now`). `Executor::restart(n)` writes the request for the waiting `reboot` action `n` with `op: restart` beside
the action's own (`runs/<run_id>/helper/<journal_seq>.restart.json`) and asks the helper, which checks it as an
`apply` (checks 1 to 7) and restarts after the system's notice. The run has already written that it waits, so a
restart that does not come, or is declined, changes nothing: the run still waits. After a built-in `os/reboot`
there is no step of a signed recipe to restart for, so the person restarts and the command says so.

**D-F04-113 — The helper's library is told the lowest trust it accepts.** `Helper::accept` is the lowest
`TrustLevel` a release may be verified at: the binary sets `BuiltIn`, always — a test reads `main.rs` for it
(A-F04-30's discipline) — and F15's development stand-in sets `Development`, because everything it changes is a
`FakeSystem` in a folder of the test's (F15, D-F15-30). This is the same shape as D-F04-76's keys: the library is
parameterised, the binary pins the parameter, and nothing a user's file says can move it.

**D-F04-114 — `link`, carried out** (D-F04-85). `resolve` makes the action `Link { source, into }`: `source` the
model's stored file as the store names it (an artifact, never a path found on the machine), `into` a `fire_path`
under `engines`, `envs` or `models` (`check`, `KR-44`). The effect is a symbolic link on Linux and macOS, and a hard
link on Windows when both are on one volume — otherwise `WRITE_FAILED` with `why: cross_volume` before any record.
In place when a link is at `into` and names the same file (on Windows: the same volume and file number as the
store's file). Its undo record is `remove_link { path }`, which refuses a path that is not a link (or, on Windows,
whose identity is not the recorded one) and never removes what it names. `Capabilities::m4` gains `link`.

**D-F04-115 — What §13 leaves specified and not built, and why.**

| Item | State | Waits on |
|---|---|---|
| `py_env` (D-F04-86) | checked and classed, passed over (`STEP_KIND_NOT_BUILT`) | the runtime article's `py_env` interface (`KR-45`): without it there is no argument array to start the tool with, and Fire writes none of its own |
| `os_setting: linger` (D-F04-101) | the read, its parser and the fake's field | `KR-51`, the schema's member: a member Fire's enumeration had and the signed schema did not would fail the drift test, and a recipe could not state it |
| `pkg` with `repo` (D-F04-81) | refused at plan time | `KR-42`: the schema's `repo` names a key with no repository and no `source` — there is nothing to add the key for |
| `container`, the `fetch` of an image (D-F04-87) | checked and classed, passed over | the probe reports the runtimes (F02, D-F02-55); the run through a runtime is not small, and no recipe of the knowledge base uses it |
| `rollback` steps (D-F04-88), `switch_variant` without a new review (D-F04-89) | specified | §14 and §15: the plan's `alternates` and `Plan.alternates_sha256` are a types change with F01 and F13, and a rollback list is a second list in the digest |
| `link` (D-F04-114) | specified, checked and classed, passed over (`STEP_KIND_NOT_BUILT`) | §14: `resolve` for a `ref: model` source, the Windows volume and file-number check, and the inverse's identity check; no recipe of the knowledge base uses it yet |

**D-F04-116 — Proven where.** Without a test machine: D-F04-110 … D-F04-114 through the executor over
`FakeSystem` and recording fakes (`tests/elevated_exec.rs`), and through the built binary over the stand-in
(F09's A-F09-43). Their runtime proof is D-F04-96's: the user environment and `HKCU` on the Windows test
machine; `environment.d` and the autostart hook on the Linux machines; the login items on a Mac; a real
installer's "restart needed" exit and a real `--reboot now` on the Windows machine with an NVIDIA card; a
hard link across volumes on Windows; symbolic links on Linux and macOS.

**D-F04-136 — The executor's rest.**

- *A setting of the person's own profile* is `Executor::personally` over `Personal` (D-F04-110): the command's
  real one is `fire_helper::set_personal` and `restore_personal` over the system layer, in Fire's own process; its
  stand-in is the same two functions over the stand-in's `FakeSystem`. `restore_personal` takes the setting's word
  as the undo record spells it, and a registry value of class S2 is under the person's hive.
- *Waiting after an effect* (D-F04-111) is carried out **on the action itself**, not as a separate built-in step: after
  the helper's `done`, an installer whose detail is `restart_needed`, a `kernel_module_option` or a `boot_param`
  (`until: boot`) and a `group_member` (`until: sign_in`) get a second undo record, `remove_hook { run_id }`, the
  ownership line `hook`, and the hook; the action's `result` line says `restart_needed`, `waiting`, `boot`,
  `until`, `hook` and `hook_ref` — the hook's record. A later call treats every action whose last result waits as
  it treats a `reboot` (D-F04-100), clearing the record `hook_ref` names (a `reboot`'s own record otherwise). One
  `step` line per action keeps the journal's one reading of an action (D-F04-27); the built-in `os/reboot` of
  D-F04-111 is not written. A hook that could not be set is said (`hook_error`), and the run waits all
  the same. A list holding such an action is not started without a way to wait (`fire_recipe::may_restart`).
- *`link`* is §14's (D-F04-130).

- **A-F04-50** A `user_env` setting (S2) is set through `Personal` over `FakeSystem` with one undo record of
  class S2 and no request to the helper; a second run finds it in place; an undo restores the earlier value and
  removes one that was not there; without `with_personal` the list is refused before any record.
- **A-F04-51** An installer whose fake exit is one of its `reboot_required` codes ends `ok` with
  `restart_needed`, the built-in `os/reboot` sets the hook and the call ends `WaitingRestart`; the same boot waits
  and writes nothing; another boot clears the hook and the run goes on; a `group_member` waits with `until:
  sign_in`; a list holding such an action is not started without a way to wait.
- **A-F04-52** `Executor::restart` of a waiting `reboot` writes one request with `op: restart`, the helper's
  library over `FakeSystem` records one restart, and the run still waits.
- **A-F04-53** The helper's library refuses a development release unless `accept` is `Development`; the
  binary's `main.rs` sets `BuiltIn`.
- **A-F04-54** `link`: resolved from a model's stored file into `models/…`; made, found in place by a second
  run, undone without touching the file it names; a path that is not a link is refused by the undo; on Windows a
  target on another volume is `WRITE_FAILED` before any record.

**Requests:** to the knowledge base, `KR-42` (decide `repo`: a `source` pin or withdrawn), `KR-45` (the `py_env`
interface), `KR-51` (`linger`), `KR-52` (`why_elevated`) stand as §11 states them, and `KR-57`: the machine
profile's schema gains the facts of F02 D-F02-54 … D-F02-56 (`os.boot`, `os.package_managers`,
`os.container.installed`, `os.runtimes`), so that `requires` and `when` may read them and the drift test
holds; and its evaluation copy of the three written profiles and of the development machine's carries them (Fire
keeps the development machine's up to date; the written ones are the knowledge base's to write, with the derived profiles
their bases make).

## 14. M4 — the remaining kinds

§13 leaves six items specified and not built (D-F04-115). This section decides what each leaves open, so that
each is built against a decision, and says which wait for the knowledge base. The rule of §11 holds: on a
build machine nothing is installed, set, elevated or restarted; a link is made only inside a test's own folder;
a container runtime is never started — it is a trait with a recording fake.

**D-F04-130 — `link`** (D-F04-85, D-F04-114).

- *The action* is `ActionBody::Link { model, into }`: `model` the artifact of the model's stored file (the
  binding of the `ref: model` parameter that `source` names), `into` the `fire_path` its parameter names,
  relative to the state root. No path found on the machine is in the action: the executor asks the store for the
  stored file of `model`, which must be complete (`ARTIFACT_NOT_STORED` otherwise, before any record). Class S2,
  consent none, undo `inverse`.
- *The effect:* on Linux and macOS a symbolic link at `into` whose target is the stored file's absolute path; on
  Windows a hard link, made only when both paths are on one volume — compared by the volume part of the two
  absolute paths, before any record — and otherwise `WRITE_FAILED` with `why: cross_volume`. A hard link the
  system still refuses after the record (a volume that holds none) is a failed effect, and its record is taken
  back as D-F04-28 says. The folder above `into` is made when missing, inside the state root.
- *In place:* a symbolic link at `into` naming the same file (Linux, macOS); on Windows a file at `into` whose
  length, creation time and modification time are the stored file's. A hard link is the same file under a
  second name, so those three are the file's own; they are read through the standard library, so the executor
  stays free of system calls of its own. A file at `into` that is neither is `DEST_EXISTS`.
- *The undo record* is `remove_link { path, artifact }` — `artifact` an optional field of F01's member, so a
  record without it still reads: the stored file the link names. The inverse removes `path` only when it
  is a symbolic link (Linux, macOS), or on Windows a file with the stored file's three figures; anything else is
  `UNDO_FAILED` with what was found, and nothing is removed. It never follows the link and never touches what it
  names. A Windows link whose stored file is gone is `UNDO_FAILED`: the bytes are then the link's alone, and a
  person decides.
- `Capabilities::m4` gains `link`. *Proven* by A-F04-54 over a real link in a test's folder — a hard link on
  a Windows machine, a symbolic link in the pipeline's Linux test job; the cross-volume refusal by a unit test over
  two paths. No recipe of the knowledge base uses one yet.

**D-F04-131 — `container`, what D-F04-87 leaves open.**

- *The way to a runtime is a trait of the model half*, `Containers`, as `Elevation` is: `holds(runtime,
  image) -> Option<digest>`, `pull(runtime, image@digest)`, `remove_image(runtime, image@digest)`, `run(runtime,
  spec, deadline, cancel) -> Ended { exit, output }`, `exists(runtime, name)`, `kill(runtime, name)`,
  `remove(runtime, name)`. The command's real one starts the runtime's own program — taken from the probe's
  table, `fire_probe::installed::program` (F02 D-F02-55), never from `PATH` or the document — with argument
  arrays; `docker` and `podman` share every subcommand used here (`image inspect`, `pull`, `rmi`, `run`,
  `container inspect`, `kill`, `rm`). The tests use a recording fake; no test starts a runtime.
- *Which runtime:* the first the profile reports in `os.container.installed`, in the probe's order (`docker`,
  then `podman`). The action names the runtime's kind, never a path.
- *The image* is the pin's `image` with its digest. A `fetch` of a `container-image` pin is carried out by
  `pull` and then `holds`, whose digest must be the pin's (`DIGEST_MISMATCH`, and the image removed). Present
  before: in place, nothing recorded; pulled: `remove_image { image }`, ownership `image`, class S2.
- *`gpus: all`* is every NVIDIA card through the vendor's container toolkit: `--gpus all` (`docker`), `--device
  nvidia.com/gpu=all` (`podman`). AMD and Intel cards are given by the two device words. A port a container
  publishes is a number in M4: a `ref: port` is a value only a service's start has (D-F04-45), so `check`
  refuses it for a container, and a container as a service is F10's.
- *The action* is `ActionBody::Container { runtime, image, name, args, env, ports, volumes, devices, gpus,
  remove, timeout_s, expect }`, every value resolved as a `run` step's are (D-F04-13); `name` is
  `ever-fire-<run_id>-<n>`.
- *A kept container* (`remove: false`): `remove_container { name }`, ownership `container`, class S2; in place
  when a container of that name exists from that image digest.
- *Proof:* no recipe of the knowledge base uses a container, and its runtime proof waits for a Linux
  machine with a runtime (D-F04-96).

**D-F04-132 — A variant's `rollback` steps** (D-F04-88).

- `resolve` resolves a variant's declared `rollback` steps, with the variant's own values, into actions of phase
  `rollback`, numbered after every other action of the list, so the approved list — and its digest — holds them;
  `preview` lists them under "how this is undone" with their class, and the grant must reach it.
- `Executor::run` never carries out an action of phase `rollback`: the run's fold counts it neither open nor
  done.
- Before the first effect of the variant whose undo is `irreversible` — an `installer` with no package format,
  or a step the recipe marks `irreversible: true` — the executor writes one more undo record, `rollback {
  recipe, variant }`, once per variant per run.
- When an undo reaches that record (newest first, D-F01-19), the run's approved list is read again and its
  digest compared with the plan's `actions_sha256` (`UNDO_FAILED`, "the approved list changed", otherwise); its
  `rollback` actions of that recipe and variant are carried out in order through the paths a run uses — an S3
  one through the helper — each journalled with `step` and `result` lines of phase `rollback` and with no undo
  record of its own. One that fails is `UNDO_FAILED` and the record stays open, so a later undo tries again.
- `Capabilities::m4` sets `rollback_steps`.

**D-F04-133 — `switch_variant` without a new review** (D-F04-89).

- *At plan time* each eligible `switch_variant` alternative of a selected variant whose `to` names another
  variant of the same recipe is resolved with the same values into its own list, numbered from 1, and checked
  against the grant like the plan's own: one above the grant is not listed, and the review says why. Each list
  is an `Alternate { recipe, step, alt, variant, actions }` — `step` the id whose failure it follows, `alt` the
  alternative's id. The plan carries `alternates` and `alternates_sha256` over their canonical JSON
  (`AR-F01-20`); both are absent when there are none, so a plan without them keeps its bytes and its digest. The
  run keeps them in `alternates.json` beside `actions.json`. The review lists them — "if `<step>` fails:
  `<variant>`" — with each action's preview.
- *When that step fails* and the alternative is chosen (F09: the default, or a brain's choice within the set),
  the run checks `alternates.json` against `alternates_sha256`; takes back the failed variant's finished actions
  of that recipe, newest first, through their undo records, journalled as `exec::reopen` does; and carries the
  alternate's actions out under its own variant, their numbers offset after the plan's last so no two lines
  share one. Then the run goes on with the next recipe.
- An alternative that was not listed — `to` names another recipe, or its list was above the grant — returns
  the run to `REVIEW` with the reason, as in M3.

**D-F04-134 — `py_env`, `linger` and `pkg.repo` follow the knowledge base's K04.** `KR-45`, `KR-51` and
`KR-42` are answered by the knowledge base's K04. Fire's types follow the signed schema's copy, and a member
Fire had and the copy did not would fail the drift test (D-F04-115), so the three are built against the copy
that holds K04 (D-F04-140): the
`linger` setting as the person first and through the helper second (D-F04-101); `py_env` over the runtime
article's declared argument array (D-F04-86); `pkg.repo`, which K04 withdraws (`C02_PKG_REPO`), stays refused at
plan time, its refusal naming the withdrawal.

**D-F04-135 — Proven where.** Without a test machine: `link` through a real link in a test's folder; `rollback`
and `switch_variant` through the executor and the run over real files under a test's state root, an S3
rollback step through the helper's library over `FakeSystem`; `container` through a recording `Containers`.
Their runtime proof is D-F04-96's: symbolic links on Linux and macOS machines, a hard link across volumes on
Windows, a container runtime on the Linux machine with one.

- **A-F04-60** A variant with `rollback` steps: the list holds them with phase `rollback`, numbered last, in the
  digest and the preview; the run does not carry them out; an undo reaches the `rollback` record and carries
  them out, an S3 one through the helper over `FakeSystem`; a changed list is `UNDO_FAILED`.
- **A-F04-61** A listed `switch_variant` alternate: after the step fails, the failed variant's finished actions
  are undone, the alternate's run, the run finishes; an alternate whose list changed, or that was not listed,
  returns to `REVIEW`; a plan with no alternate has no `alternates` and keeps its digest.
- **A-F04-62** `container` over a recording `Containers`: an image pulled by digest and removed on undo; a
  digest that differs is `DIGEST_MISMATCH` and the image removed; a run with its argument array as D-F04-87
  writes it; a kept container recorded and removed by undo; a `ref: port` refused by `check`.

## 15. M4 — the kinds, carried out

§14 decides what each kind leaves open. This section is how the code carries it out, and the choices the code
makes where §14 leaves one. The rule of §11 holds: on a build machine nothing is installed, set, elevated or
restarted, and every effect is behind a trait with a fake.

**D-F04-137 — A variant's `rollback` steps, in the code** (D-F04-132).

- *Numbering.* `resolve` resolves the steps of a variant's `rollback` after its `steps` and its `verify`, with
  the same values, as actions of phase `rollback`: they are the recipe's last actions, and the next recipe of a
  plan is numbered after them. So every number stays the place of its action in the list, the digest holds them,
  and the helper resolves one again from the step's phase and id as it does any other (`find_step`,
  `resolve_step`). `Capabilities::m4` sets `rollback_steps`; M3's capabilities pass such a variant over.
- *The run passes over them.* `left_of` holds no action of phase `rollback`: it is neither open nor done, and
  is never checked against the grants by `run` — the grants reach it at approval, because `execute::grants`
  reads the whole list.
- *The record.* The executor writes `rollback { recipe, variant }` inside the writes of the variant's first
  effect whose action's undo is `irreversible` — after its `step` line, just before that effect's own record —
  or before the program of such a `run` step starts; once per variant per run (a record of the run that no
  `undo` line closed counts). An action found in place makes no effect and writes none. An effect that began
  nothing (the helper refused it, nobody could be asked) closes its own record and the `rollback` record
  together, and the next attempt writes both again. A retry that reopens an action (D-F04-67) and a resume that
  settles one in doubt never apply it: the record is the variant's, not the action's.
- *The undo.* `Inverse::with_rollback(&dyn RollBack)` applies a `rollback` record first of all, whatever its
  class: the record's class is its first irreversible action's, and each step is held to its own.
  `RollBack::roll_back(record)` is the command's (F15 D-F15-32): `fire undo` makes the run's approved list again
  as `fire setup` does and hands it, with the plan's `actions_sha256`, to `Executor::roll_back`.
- *`Executor::roll_back(plan, record, history, recorder, cancel)`* compares the list's digest first — a list that
  changed carries nothing out, and no other set of steps is ever carried out in its place — then refuses, before
  the first is carried out, a `reboot` among the steps (an undo does not restart a machine) and any step the
  grants do not reach (the approval's class and consent). It carries the variant's actions of phase `rollback`
  out in order through `carry`, with the executor in its rollback mode: `effect` makes the effect with no undo
  record and no ownership line, and nothing waits for a restart. Each has its `step` and `result` lines in
  `ROLLING_BACK`, with `step.phase: rollback`; one an earlier undo finished is passed over. A failed one ends the
  call with `rollback step <n> failed (<CODE>): …`, which the replay journals as `UNDO_FAILED`; the record stays
  open and a later undo carries on from there.
- *The replay* opens the journal for each line it writes (F01 D-F01-34), so the steps' own lines come first and the
  replay's `undo` line for the record after them.
- *What a person sees.* `fire plan` and `fire setup` list the rollback actions apart, under "how this is undone";
  `fire undo` says "carried out the rollback steps of <recipe> (variant <v>)". The review's rows carry
  `step.phase`.
- *Proven* without a test machine: A-F04-60 by `tests/elevated_exec.rs`
  `a_variants_own_rollback_steps_are_listed_and_carried_out_by_an_undo_alone` (the helper's library over
  `FakeSystem`: the list, the digest, the preview, the record once, a changed list refused and the record left
  open, the step carried out through the helper with its two lines and no record), and through the built binary
  by `fire-cli/tests/path.rs` `a_variants_own_way_back_is_carried_out_by_fire_undo_through_the_stand_in` (F15
  A-F15-17). *Not proven:* a real uninstaller as a rollback step, through the real helper and prompt, on a
  Windows test machine. No recipe of the knowledge base declares rollback steps yet.

**D-F04-138 — `switch_variant` without a new review, in the code** (D-F04-133).

- *Selecting the one variant.* `select_variant(recipe, id, release, facts, build)` holds one named variant to
  every rule `select` holds a variant to — the recipe's `requires` and `conflicts`, its own `when`, what the build
  carries out, the class computed and stated, the most the build may reach — with no other to rank it against.
- *At plan time.* `switches(recipe, selected, sources, release, build, first)` takes every `switch_variant`
  alternative of the selected variant whose `when` holds, in the order of `on_failure` (by step id, then as
  declared), and resolves the variant its `to` names with the same sources into its own list numbered from
  `first`. Not listed, each with why: a `to` that names no variant of the recipe (another recipe: only a new
  review switches to one), names the variant itself, names one that does not apply here, holds a step the build
  does not carry out or is above the grant, or does not resolve with the same values. F09 writes each listed one
  as an `Alternate { recipe, step, alt, variant, actions, actions_sha256 }` — `actions` the previews of its list
  numbered from 1, `actions_sha256` that list's digest — and each unlisted one as a review note
  `alternate_not_listed`. `Plan.alternates_sha256` is `alternates_digest`: the SHA-256 of the canonical JSON of
  each alternate's recipe, step, alternative, variant and list digest, in order; both fields are absent when
  there is none, so a plan without them keeps its bytes and its digest.
- *Numbering.* An alternate's list is numbered from 1 in the plan, and resolved again when the run switches to
  it with `first` = the approved list's last number + 1 + the lengths of the alternates the plan lists before it
  (`execute::switch_first`). So the numbers a switch writes are fixed by the plan — the same on every pass and
  every resume — and no two lines of a run share one however many switches it makes. Its digest numbered from 1
  is compared every time it is resolved again (`execute::alternate_actions`, `ACTIONS_CHANGED` otherwise).
- *The approval.* The consent flags the alternates' actions need are asked with the plan's own (`fire setup`
  refuses a plan whose alternates need a flag that was not given, before any effect); the class is already
  within the grant, because only an alternate within it is listed.
- *The switch.* When the failed action's step is followed by a `switch_variant` alternative (the default, or a
  brain's choice within the set, D-F04-29): the command finds the alternate the plan lists for that recipe, step
  and alternative; checks `alternates_sha256` against `alternates_digest(plan.alternates)`; resolves the
  alternate again at its `first` and compares its digest. Anything else — not listed, changed — sends the run back
  to `REVIEW` with the reason, as in M3. Otherwise the journal's note of the alternative gains `recipe`, `step`,
  `from`, `switched_to` and `first`, and the pass ends. The note is the switch: every later pass reads it
  (`execute::switched`), takes the switched recipe's actions out of the list and puts the alternate's in their
  place (`execute::with_switches`), and before carrying the list on takes back what the variant switched from
  finished — `Executor::switch_back`: every undo record of one of that variant's actions that no line closed,
  newest first, through the inverses an undo uses (an S3 one through the helper), the variant's own `rollback`
  record by carrying its rollback steps out (D-F04-137), each closed with an `undo` line. A pass that finds
  nothing left takes back nothing, so a stop between the note and the take-back is carried on the same way.
- *Then* the run goes on: the alternate's actions under their own variant and numbers, then the next recipe.
  An action of an alternate that fails is no step the approved list holds, so nothing more is declared for it,
  and the run stops as failed.
- *Proven* without a test machine: by `tests/elevated_exec.rs`
  `a_listed_alternate_is_switched_to_after_what_the_failed_variant_made_is_taken_back` (A-F04-61, the engine's
  half: what is listed and what is not with why, the numbering, the take-back through the helper's library over
  `FakeSystem` with the variant's way back, nothing taken back twice, the alternate to the end), and through the
  built binary by `fire-cli/tests/path.rs` `a_failed_check_switches_to_the_variant_the_review_listed_and_the_run_is_done`
  (the review lists it; the run switches, takes back, carries on under numbers after the list's and ends
  `DONE`; an undo leaves `S0`). A plan with no alternate keeps its bytes and digest: every plan, review and
  digest test passes unchanged (F09's A-F09-42, `fixtures_unchanged`). *Not proven:* a real engine install that
  fails on one machine and falls back on it. No recipe of the knowledge base declares `switch_variant` yet.

**D-F04-139 — `container` and the `fetch` of an image, in the code** (D-F04-87, D-F04-131).

- *Planned only where a runtime is.* `Capabilities::with_runtimes(installed)` adds `container` — and with it the
  `fetch` of an image pin — when `os.container.installed` names `docker` or `podman`; F09's `Site` reads the
  profile's list. Elsewhere a variant that holds either is passed over with `STEP_KIND_NOT_BUILT`, as before.
- *The actions.* A `fetch` whose pin states an `image` resolves to `ActionBody::PullImage { runtime, pin }` (its
  kind `fetch`, class S2, undo `auto`, consent the pin's own); a `container` step to `ActionBody::Container {
  runtime, image, args, env, ports, volumes, devices, gpus, remove, expect }` (undo `none` when it is removed,
  `auto` when kept). `runtime` is the first of `docker`, `podman` in the profile's order. Every value is resolved
  as a `run` step's are; `check` reads a container's arguments and environment as a `run` step's (no value
  only a service's start has) and refuses a published port given by a parameter. A mount's target is an absolute
  path of the container's with no `:`, `,`, `\` or `..`, else `PATH_REFUSED`. A container step states no time, so
  it runs for at most a `run` step's own bound (`Limits::run_timeout_default_s`), and the action holds none. The
  container's name, `ever-fire-<run_id>-<n>`, is the executor's — not the action's — so the digest is the same
  before the run and on every resume.
- *The trait.* `Containers` — `holds`, `pull`, `remove_image`, `run`, `exists`, `remove` — with `ContainerEnd`
  (`Exited { code, output }`, `TimedOut`, `Cancelled`); `kill` is folded into `remove` and `run`, which end a
  container through the runtime and wait until it reports it gone. `Executor::with_containers` and
  `Inverse::with_containers` take it; without it a list holding either kind is refused before any record.
- *The image.* The reference is `<image>@sha256:<pin's sha256>`, and the digest a runtime must hold is
  `sha256:<pin's sha256>`; an image that names another digest, or a name that would read as an option, is
  `RECIPE_INVALID`. Held already: in place, nothing recorded. Otherwise the five writes around `pull`, with
  `remove_image { image }` whose `before` keeps the runtime's word and the reference (the inverse reads them,
  never a path); a digest other than the pin's after the pull is `DIGEST_MISMATCH`, and the record's inverse
  removes the image again.
- *The run.* The argument array is `exec::container::arguments`: `run --detach --pull never --name <name> --label
  co.ever.fire.run=<run_id>`, `--network none` or each port as `-p 127.0.0.1:<host>:<container>`, each mount as
  `-v <absolute source>:<target>[:ro]`, `--device /dev/dri` and `/dev/kfd`, `--gpus all` (`docker`) or `--device
  nvidia.com/gpu=all` (`podman`), each environment value as `-e NAME=value`, the reference, then the step's
  arguments — never anything wider (a unit test reads it word for word, and that none of `--privileged`,
  `--cap-add`, `--security-opt`, `--pid`, `--ipc`, the host's network or the runtime's socket appears). It is
  started **detached and watched** in place of D-F04-87's `--rm` in the foreground: the runtime's program is
  run through the probe's bounded way of running a system tool, which reads standard output only, so the
  container's state is polled and its output read back with `logs` once it ended; a container that is removed
  when it ends is removed by the executor then (`remove`), however it ended. The image must be held by its
  digest before (`PARAM_UNRESOLVED` otherwise: its `fetch` comes first). What it wrote is written to the step's
  log (the first and the last half past `Limits::log_bytes`) and judged as a `run` step's program is
  (`exec::run::judged`).
- *A kept container* is the effect: `remove_container { name }` with the runtime in `before`, ownership
  `container`; in place when a container of that name was made from that digest; another digest is
  `DEST_EXISTS`.
- *The command's runtime* is `RealContainers` (`fire-cli`'s `system.rs`): the program from
  `fire_probe::installed::program`, each call through `fire_probe::tool::run` with a bound (a pull 30 minutes,
  every other call a minute), polling a running container every 250 ms. The development stand-in of the
  operating system has none.
- *Proven* without a test machine: `tests/containers.rs` over a recording `Containers` (A-F04-62: the pull by
  digest and its undo, a second run in place, another digest removed, the argument array word for word, the
  output judged, a container removed when it ended, a kept one recorded, in place and removed by the undo, a
  `ref: port` refused, no runtime passed over, no way to one refused) and `exec::container`'s unit tests. *Not
  proven:* a real runtime — `docker` and `podman` on a Linux machine with one; `logs` reads standard
  output only, so what a container writes to its error stream is not judged until a runtime is driven through
  F10's launcher. No recipe of the knowledge base uses a container yet.

**D-F04-140 — Fire's recipe types follow the knowledge base's K04** (`R-K04-1`; D-F04-134). K04's additions to
`recipe.schema.json` enter Fire's types, and every file of the signed schema's copy
(`crates/fire-types/tests/kb/schema-1/`) is from one commit of the knowledge base, which the copy names:
`recipe.schema.json` and `artifacts.schema.json` are byte for byte K04's, `article-engine.schema.json` holds
F10 D-F10-65's `hardening.network`, and `machine-profile.schema.json` is the one F03's D-F03-45 copied. The
types:

- `OsSetting::Lingering` (`linger`, Linux, class S3, `key` the account, no value — D-F04-142);
- `RebootStep.until: Option<RebootUntil>` (`boot`, `sign_in`; absent is `boot`). A `reboot` step that says
  `sign_in` makes the run wait for a new sign-in, as a group's member does (D-F04-111's `until: sign_in`);
- `why_elevated: Option<KbRef>` on every step (the `step!` macro's common fields beside `irreversible` and
  `note`): a reason id of the release's `agent/reasons.yaml`. The review's `elevated_because` ends with that
  reason's sentence where the selected variant's S3 or S4 step states one, and with "the recipe does not say"
  otherwise (D-F09-79).

The index variant's `reboots` and a runtime article's `py_env` are read where Fire reads them (D-F04-143); the
plan still counts restarts from the actions (D-F04-78), which K04 counts the same way.

**D-F04-141 — `pkg.repo` stays refused, naming the withdrawal** (`KR-42`, the knowledge base's D-K04-3,
`C02_PKG_REPO`). A `pkg` step that states `repo` is passed over at plan time with `STEP_KIND_NOT_BUILT` and the
sentence "`repo` is withdrawn by the knowledge base (`C02_PKG_REPO`): a repository's index cannot be pinned by
size and hash"; the release's validator refuses such a recipe before it is signed, so only an unsigned or older
one could reach Fire. Nothing is built for it: when a recipe first needs a third-party repository the knowledge
base adds `source` beside it, with the reason it can be pinned, and that is a new decision here.

**D-F04-142 — `linger`, carried out: as the person first, through the helper only if the policy refuses, never
silently** (D-F04-101, `KR-51`).

- *The step.* `os_setting` with `setting: linger`, `key` the account, no value; Linux only (passed over
  elsewhere). Its `key` must be the account Fire runs as (the helper's `user`, D-F04-76): a recipe has no
  parameter that names the person's account, so one that names another is refused at the action
  (`PATH_REFUSED`, "lingering is changed for the account Fire runs as, and no other").
- *The before-state* is `System::lingering(account)`: `Some(true)` is in place, nothing recorded; `None` (the
  system does not say) is `CHECK_FAILED` with "whether it keeps running after you sign out is not known", and
  nothing is changed.
- *As the person first.* `Personal::set` runs `loginctl --no-ask-password enable-linger` in Fire's own process
  (`System::set_linger(account, true)` over the person's system layer). It worked: the five writes, with the undo
  record `restore_setting { setting: linger, key }` of class S3 and `before.value: { "through": "person" }`. The
  system's policy refused (the tool's "access denied" exit, `SysError::Refused`): the same action goes through the
  helper (`loginctl enable-linger <account>`, behind the system's prompt), which reads the before-state again
  (`BEFORE_CHANGED`) — its record says `through: helper`. Any other failure is the action's failure. The result
  line says which way it went (`through: person | helper`).
- *Undo.* A `restore_setting` of `linger` whose `before` says `through: person` is put back as the person
  (`disable-linger`), and only through the helper when the policy refuses that too; `through: helper` goes
  through the helper's ledger as every S3 record does. Only a linger that was off before is turned off.
- *Never silently.* It is an S3 action of a reviewed recipe or of Fire's registration (`AR-F17-2`, M7),
  consented as every S3 action is; nothing sets it as a side effect.

**D-F04-143 — `py_env` over the runtime article's interface** (D-F04-86, `KR-45`).

- *The interface.* The `tool` pin's runtime article — the runtime article of the release whose `pin` is the step's `tool` —
  states `py_env.args`: literals and the four placeholders `{python}`, `{dest}`, `{lock}`, `{cache}`. A tool
  whose article states none is passed over with `STEP_KIND_NOT_BUILT` (as before). The tool's program is the one
  file its unpacked folder's manifest marks as a program, unpacked by an earlier `unpack` step of the variant;
  none, or more than one, is `STEP_KIND_NOT_BUILT` ("the tool's folder does not hold exactly one program").
- *The action* `ActionBody::PyEnv { env, python, lock, tool, bin, args, dest }`: `bin` the tool's program under
  the state root, `args` the article's array with every placeholder kept as a typed element
  (`PyEnvArg::{Text, Python, Dest, Lock, Cache}`) so the action never holds where the store keeps the lock or
  which temporary folder it is built in; `dest` the step's `dest` or `envs/<env>`. Class S1; undo `auto`.
- *The effect.* Built beside its place (`<dest>.partial`) through F10's launcher as a `run` step's program is,
  with its cache under `envs/.cache`, then renamed into place; `.fire-env.json` names the lock's and the tool's
  SHA-256 and the Python version. *In place:* that record at `dest` names the same three. *Inverse:*
  `remove_path` of the folder. The packages are the tool's to fetch and to check against the lock's hashes, and
  the review says so (D-F04-86).
- *Two constraints.* The tool's program is known only once its archive is unpacked — its manifest says which file
  is a program — so the action names the tool's folder and the executor picks the program; its proof needs a
  tool program in an archive of a test release that builds a folder from a lock (no runtime of the knowledge
  base declares `py_env`, and the stand-in engine is not such a tool). And where it is built meets F10's
  confinement of what a launched program may write (D-F04-91, F10 D-F10-65 …): the tool may write only in its
  own working folder, so `{dest}` has to be a folder inside it, moved into place before the launcher removes
  that folder. §20 carries this out (D-F04-160 … D-F04-166).

**D-F04-144 — Proven where (§15).** Without a test machine, through the executor over `FakeSystem` and recording
fakes, and the built binary over the OS stand-in: D-F04-137 … D-F04-139 as each says; D-F04-140 by the drift test
against the copied `recipe.schema.json` (`kb_schema_drift`), D-F04-141 by `select`'s refusal, D-F04-142 by
`tests/elevated_exec.rs` `lingering_is_turned_on_as_the_person_first_and_through_the_helper_only_when_refused`
(A-F04-63). *Not proven:* `loginctl --no-ask-password enable-linger` as the person and its refusal by a
distribution's policy, and `loginctl enable-linger` through the real helper, on Linux test machines.

- **A-F04-63** Lingering: on as the person with no prompt and one record that says so, in place when on, off
  again by the undo as the person; where the person is refused, on through the helper and off through its ledger;
  a system that does not say is `CHECK_FAILED` with nothing changed; a key that is no account, or a value, is
  refused by `check`.
- **A-F04-64** `py_env`: built beside its place from the article's argument array with the four
  placeholders filled, its record written, in place on a second run, removed by the undo.

## 16. M4 — a card named before its Vulkan loader, and a refusal that names the grant (the knowledge base's `R-K06-3`, `R-K06-4`)

Two requests of the knowledge base's K06, from running `fire plan` on its new variants (`ever-co/fire-kb`
`specs/K06-m4-workloads-serve`, §7): the Vulkan loader is installed by the plan's own S3 step on a Linux machine
that lacks it, and the Visual C++ runtime by one on Windows. §12's rule holds: an existing release and profile
select, resolve and refuse exactly as before, and every existing action keeps its canonical bytes (A-F04-47).

**D-F04-145 — On several cards, a Vulkan build planned before its loader is installed names its card by the bus
address** (`R-K06-3`; amends D-F04-117 step 2). The Vulkan UUID that `vulkan_index` is keyed on
(`gpus[best].vulkan_uuid`) is read through the Vulkan loader (F02 D-F02-53), so a machine without the loader has
none, and a plan whose install puts the loader in place (the knowledge base's `linux-*-vulkan-loader-*` variants
with their serve and verify twins, its D-K06-5) would be refused `DEVICE_NOT_SELECTABLE` on every machine with
two cards. So, for a definition whose selector for the variant's backend takes `vulkan_index`, when the profile
states no Vulkan UUID for the best card **and** says the loader is not there (`os.runtimes.vulkan_loader.status:
missing`, F02 D-F02-56) **and** states the card's bus address (`gpus[best].pci.address`), the device is named by
that address: `DeviceChoice.key` is the address and the new optional member `DeviceChoice.key_kind` is
`bus_address` (`fire_types::service::DeviceKeyKind`; absent, the key is the identifier's own kind, so every existing
record reads and writes byte for byte). The start finds the card by it in the loader's list once the loader is
there (F10 D-F10-85). In every other case step 2 stands: no address, a loader that is there and gave no UUID (a
reading that failed is not one to guess past), or a selector that takes `uuid` — `DEVICE_NOT_SELECTABLE` with the
fact's name.

- *Why the bus address.* It is what the probe names the card by already (`gpu:pci:<address>`, F02 D-F02-8),
  read from the system without any vendor library, and the loader reports it for each device it lists
  (`VK_EXT_pci_bus_info`, which the probe's Vulkan reader asks for, D-F02-53). A Vulkan UUID is the driver's and
  cannot be derived from anything the machine says before the loader is there.
- *Why not "the plan installs the loader".* Which step installs what is the recipe's statement, not a fact Fire
  can check; the profile's `missing` is. A plan that does not install it fails before the engine starts: the
  install's own check lists the devices, and the start (F10 D-F10-85) finds no loader and refuses with
  `DEVICE_NOT_FOUND`. Nothing is guessed either way.
- *What the review says.* The preview of the `register` names the device and that it is found by its bus
  address at every start, because its Vulkan id is read only once the loader is installed; `fire plan` prints it
  (F15).

**D-F04-146 — Where nothing is selected and a variant that applies was passed over for the grant alone, the
selection's code is `CLASS_NOT_ALLOWED`** (`R-K06-4`; amends D-F04-102). Answering `VARIANT_NONE` ("no
variant of the recipe applies to this machine") whenever nothing is selected — also where a variant applies and
is passed over only because it needs a class above what the run may reach, such as the knowledge base's Linux
loader variant on a machine with no loader, planned at the default S2 — would read as "nothing can be done here",
where a grant would do it. So, when no variant is selected and among the reasons one is `CLASS_NOT_ALLOWED` — the
variant's conditions hold, this build carries every step out, and its class (computed, or stated higher by the
release) is above `max_class` — the selection's code is `CLASS_NOT_ALLOWED`; its reason names the variant and
the class, as before. With none such the code stays `VARIANT_NONE`, and `VARIANT_AMBIGUOUS` is unchanged. Which
grant would select which variant is the review's (F09 D-F09-93), from the recipe selected again at S4, as for a
plan that holds a lesser variant (D-F09-79).

- *Exit codes.* A refused plan is `plan_incomplete`, 10, as before (the `reason` names `CLASS_NOT_ALLOWED`
  instead of `VARIANT_NONE`); an execution that meets such a list stops with 16, as every list above its grant
  does (F09 A-F09-44).
- *Effect on existing plans:* none on any fixture of this repository: no release fixture has a variant above S2
  that is the only one to apply on a recorded or written profile.

**D-F04-147 — Proven where (§16).** `fire-recipe` unit tests over written recipes and profiles (A-F04-65,
A-F04-66), `fire-agent`'s tests over a release fixture with the knowledge base's loader variants written in
memory (F09 A-F09-53), the supervisor's tests with a recording device reader (F10 A-F10-38). *Not proven:* a
real loader installed by a real package step and a real card found by its bus address — waits for a Linux test
machine with two cards.

- **A-F04-65** On a written profile with two cards, `vulkan_uuid` absent, the loader `missing` and the best
  card's bus address stated, a serve variant on `vulkan` resolves its `register` with `key` the address and
  `key_kind: bus_address`; with the loader `present`, or no address, or a selector on `uuid`, it is
  `DEVICE_NOT_SELECTABLE` as before; with the UUID stated, the key is the UUID and `key_kind` is absent, and the
  action's canonical bytes are unchanged.
- **A-F04-66** A recipe whose only applicable variant is S3, selected at S2, answers `CLASS_NOT_ALLOWED` with the
  variant in its reason; at S3 it is selected; a recipe where no variant applies answers `VARIANT_NONE`; where a
  lesser S2 variant applies too, the lesser is selected as before (D-F04-102).

*In the code.* `fire_types::service::DeviceKeyKind` (`bus_address`) and
`DeviceChoice.key_kind`; `resolve`'s device reads `os.runtimes.vulkan_loader.status` and `gpus[best].pci.address`;
`fire plan` prints `found by its bus address <address> at every start`; `select` answers `CLASS_NOT_ALLOWED` where
nothing is selected and a reason is the grant's. A-F04-65 is `tests/m4_devices.rs`
`before_the_vulkan_loader_a_card_is_named_by_its_bus_address`; A-F04-66 is `tests/elevated.rs`
`a_recipe_only_a_grant_would_select_says_so_and_not_that_no_variant_applies`. The schemas, the local API's
description and the view's generated files are generated from these types.

## 17. M5 — the launcher says how the person will be asked (F12's `AR-F04-2`)

The setup page cannot show the administrator's prompt: the system or a terminal does. What it can do is tell the
person where to look, the moment the prompt appears (F12 D-F12-64, D-F12-69; F13 D-F13-41). For that the
launcher has to say which way it is about to ask, and say it before it asks.

**D-F04-148 — The launcher says how the person will be asked, before it starts the program that asks.**
`Elevation::ask` is handed a callback, `asking(prompt)`, which the launcher calls right before it starts the
program that shows a prompt — `system` before the shell's `runas` on Windows and before `pkexec` on Linux,
`terminal` before `sudo` on Linux and macOS — and never when it starts the helper directly because the process is
an administrator already (D-F04-73's last row). `fire_types::ElevationPrompt` holds the two words.

- *What the executor does with it.* Its callback writes the journal's `elevation_requested` note with the
  action's number and the word (F09 D-F09-111): after the `step` line, the undo record, the ownership line and the
  request file, and before the helper. The five writes of D-F04-21 keep their order; a note is none of them, and
  the fold of D-F04-27 does not read it.
- *A second word.* On Linux, `pkexec` that finds no authentication agent (127) with a terminal at hand falls back
  to `sudo`, as D-F04-73 says. The launcher calls `asking(terminal)` before `sudo`: a second note, which the page
  reads as where to look now.
- *A note that cannot be written.* The callback's error stops the launcher before it starts anything: the run's
  memory could not be written, and the executor stops the run as for any write that failed (`RunEnd::Stopped`).
  Nobody is asked for an administrator by a run whose journal cannot say so.
- *Who else asks.* An undo's inverse (`Inverse`) and the restart a page asks for (F12 `POST …/restart`,
  `fire_recipe::exec::restart`) are handed a callback that writes nothing in M5: an undo is an operation of the
  server, not a run's events (F12 D-F12-62), and the person asked for the restart on the page that says where
  the prompt comes from.
- *How it is decided.* Which program the launcher starts and which word it says are one function of what it
  observes — whether the process is an administrator, the system, whether `pkexec` is at its place, whether there
  is a terminal, and what `pkexec` answered — tested on every combination, as the launcher's other parsers are.

**Not proven without a test machine:** the programs themselves — the system's prompt on Windows (a shared
desktop session may show none, D-F04-2), `pkexec` with an agent, `sudo` on a terminal. The stand-in's helper says
`system`, which the tests through the built binary read.

- **A-F04-67** (D-F04-148) The launcher's decision, over every combination of administrator, system, `pkexec`
  present, its answer and a terminal: the program it starts, and the words it says before, in order — none for
  an administrator; `system` for Windows; `system` then nothing for `pkexec` that answers; `system` then
  `terminal` for `pkexec` that finds no agent beside a terminal; `terminal` for `sudo`; nothing, and
  `ELEVATION_UNAVAILABLE`, where nobody can be asked.
- **A-F04-68** (D-F04-148) Through the executor with a recording helper: an elevated action writes `step`, undo,
  ownership, `elevation_requested` with the helper's word, `result`, in that order; a helper that asks nobody
  writes no note; a note that cannot be written ends the call `Stopped` and the helper is not asked.

## 18. M6 — what F10 §11 asks of the recipe engine (`AR-F04-M6-1`, `AR-F04-M6-2`)

**D-F04-150 — `Containers` gains four calls for an engine that runs as a container** (`AR-F04-M6-2`; F10 D-F10-81).
Beside the six calls of D-F04-131, on the same trait so that a run's steps and a supervisor's instances reach one
runtime one way:

| Call | Arguments | Says |
|---|---|---|
| `run_detached(runtime, name, args, secrets)` | the container's name, the argument array after the runtime's program, `run` first, and the values of the variables that array only names, for the environment of that one call (F10 D-F10-132) | the runtime's id of the container once it has started; it is not watched |
| `inspect(runtime, name)` | the container's name | `Some(InspectedContainer { image_digest, started, running, labels })` as the runtime reports them, `None` for no such container |
| `stop(runtime, name, grace)` | the container's name and its grace | the runtime asked to stop it, waiting at most the grace before it ends it, and until the runtime reports it ended; one that is not there is no failure |
| `list(runtime, label)` | one `key=value` label | the names of every container carrying it, running or not |

The fake (`RecordingContainers`) records each call with its arguments and answers from what the test set; the
command's real one runs the runtime's own program from the probe's table, with argument arrays, as D-F04-131's
calls do, and reads `inspect`'s answer as the runtime's JSON. No test starts a runtime; the real calls are proven
on a Linux machine with a runtime. The words of each call are the runtime's documented command line and
live only in the real `Containers` (F10's discipline test).

**D-F04-151 — The manifest a Python environment is checked against** (`AR-F04-M6-1`; F10 D-F10-79). `py_env`'s
effect (D-F04-143, §20) writes, beside `.fire-env.json`, a `.fire-manifest.json` in the
unpack's format (D-F04-32) listing every file of the environment with its SHA-256 — `artifact` the lock's pin and `artifact_sha256` the lock's digest, the one input that says which environment it is — and the interpreter — the
environment's `bin/python` (`Scripts/python.exe` on Windows) — marked as a program, so that F10's check finds it
as it finds an unpacked engine's program (D-F10-48). The function that writes it is the unpack's own
(`fire_recipe::exec::write_folder_manifest(folder, (made_from, sha256), programs)`, tested over a folder a test
made).

- **A-F04-70** (D-F04-150, D-F04-151) Over `RecordingContainers`: each of the four calls is recorded with its
  arguments and answered as the test set; the real `Containers` builds each call's argument array as the
  runtime's documentation states (a unit test of the arrays, no runtime). A folder written as an environment's is
  given a manifest that marks the interpreter as a program, and F10's `VerifiedProgram::verify` accepts it; one
  byte of the interpreter changed is a mismatch.

**D-F04-152 — An `http_check` may send a form and expect an answer that is not JSON** (the knowledge base's
K07, D-K07-13 and D-K07-15). The two shapes of F10's D-F10-97, carried out by the check:
`request.multipart` is sent as a probe's form is (a shipped artifact's bytes checked against its pin), and
`expect.body` is resolved into the action's `ResolvedHttpExpect.body` and compared as a probe's is. *A check
that sends a form is asked of the instance*, never through the run's own model endpoint: a form through the
endpoint is the router's to read (F11), and the check proves the engine. `select` does not pass over a variant
whose check sends a form (D-F04-97's `STEP_KIND_NOT_BUILT` for it is withdrawn), and `resolve` does not refuse
a check or a probe that expects an answer that is not JSON. A failed comparison
says what came — the media type and how much of it arrived as far as it was read — and never the bytes.

- **A-F04-71** (D-F04-152) Through the executor and the stand-in engine: a check that sends a form with a
  shipped artifact is answered with the part's length; a check that expects `audio/wav` of at least 1,044 bytes
  holds, and one that expects more is `CHECK_FAILED` with what came; the plan of such a variant is selected
  (no `STEP_KIND_NOT_BUILT`).

## 19. M6 — a model's parts, and a parameter its variant does not use (the knowledge base's `R-K07-4`, `R-K07-11`)

A model of several files — an image model's text encoder and decoder, a speech model's codec — names each part by
its role in its artifact's `parts` (the knowledge base's D-K07-14), and a recipe reads one with a parameter of
`ref: model_part` and `part: <role>` (typed by F01). llama.cpp's `serve` recipe declares the speech
codec (`codec_path`, `part: mmproj`) beside the parameters every text plan reads, and its speech definition reads
neither the plan's context nor its sequences, layers or split: one recipe, several definitions, each reading some of
the recipe's parameters.

**D-F04-153 — `ref: model_part` is the stored file of the part of that role.** `ModelSource` carries the model's
parts by role (`parts`, from the catalog's `CatalogArtifact.parts`), and the parameter binds the stored file of
that part (`ParamValue::ModelFile` of the part's pin), as `ref: model` binds the main file's. Each part is stored
with the model as its own download: a `store/model` step per artifact (F05), counted once per artifact in the plan
(F09, D-F09-98).

**D-F04-154 — A parameter is refused for want of a value only where the selected variant uses it (`R-K07-11`,
amends D-F04-9).** The parameters a variant uses are every `{name}` its steps, checks and rollback write, every
parameter a conditional argument names (`if`), every placeholder of a template it writes, and the same of every
service definition it names (`params::used_by`); where a service or a template cannot be read, every parameter
counts as used. A parameter that resolves is bound, used or not. One that does not — a fact the
plan does not state, a part the model does not have — is refused only when it is used: a part as
`PARAM_UNRESOLVED` naming its role, the rest as before. So a text model is never refused for a speech model's codec,
a speech model is never refused for the text context its definition does not pass, and a text plan, where every
parameter resolves, is byte for byte unchanged: `tests/fixtures_unchanged.rs` holds every recorded resolution of
M3 to M5 unchanged.

- **A-F04-72** The text server of a recipe that declares a codec resolves, for a model without one, to the actions
  of the recipe without the parameter; the speech server is refused naming `mmproj`; with the part, the stored file
  of the part is what the service is given (`tests/exec.rs`
  `a_models_part_is_resolved_only_where_a_step_or_its_service_uses_it`); `fixtures_unchanged` unchanged.

## 20. M6 — `py_env` (`AR-F04-M6-1`)

D-F04-143 decides `py_env` and names two constraints: the tool's program is known only once its archive is
unpacked, and the launcher confines what a step's program may write. Both are answered here.

**D-F04-160 — The runtime article that says how a tool builds an environment** (amends D-F04-143's first bullet;
the knowledge base left the match to Fire, its D-K04-6). It is the active runtime article of the release whose
`pin.tool` is the step's `tool` pin id. None, more than one, one that states no `py_env.args`, or arguments that do
not hold `{dest}` and `{lock}` each at least once (the knowledge base's `C01_PY_ENV_INTERFACE`, checked again) —
the variant is passed over at selection with `STEP_KIND_NOT_BUILT` and a sentence that says which. *Reason:* the
article's `pin.tool` is its own statement of which tool it describes, so a reviewer reads the match in one file.

**D-F04-161 — The tool's folder and the lock.** The tool is the folder an earlier `unpack` step of the same
variant and phase unpacks the `tool` pin into (its `dest`); no such step, or two, is `STEP_KIND_NOT_BUILT` ("the
tool is not unpacked by an earlier step of the variant"). The lock is a pin the release ships in its bundle
(`kb_file`): a lock that is a download is `STEP_KIND_NOT_BUILT` ("a lock is read from the release's bundle").
Both are decided at selection, from the variant and the release, so a plan never holds a `py_env` it cannot carry
out. `py_env` joins the kinds `Capabilities::m4` carries out, on every system.

**D-F04-162 — The action** (amends D-F04-143's second bullet). `ActionBody::PyEnv { env, python, lock, tool,
tool_folder, args, dest }`: `lock` and `tool` the two pins as the release states them, `tool_folder` the unpack's
`dest` (relative to the state root), `args` the article's array with every placeholder a typed element
(`PyEnvArg`: `{ "text": "…" }`, or `python`, `dest`, `lock`, `cache`), `dest` the step's `dest` or `envs/<env>`,
which must be under `envs/` (`PATH_REFUSED` at resolve otherwise). The action holds no program: D-F04-143's `bin`
is `tool_folder` here, because which file is the tool's program is its manifest's to say, and the manifest exists
only once the unpack has run. Class S1, undo `auto`; its preview writes `dest`.

**D-F04-163 — The effect** (amends D-F04-143's third bullet).

1. *In place:* `<dest>/.fire-env.json` names the same lock (pin and SHA-256), the same tool (pin and the SHA-256 of
   its program) and the same Python: nothing is recorded, and the result says `already`. Anything else at `dest` is
   `DEST_EXISTS`, and nothing is recorded: it is not Fire's to remove.
2. *The tool's program* is the one file `<tool_folder>/.fire-manifest.json` marks as a program — none, or more than
   one, is `PATH_REFUSED` — checked against that manifest as a `run` step's program is (`MANIFEST_MISMATCH`).
3. *The five writes* of D-F04-21, with the undo record `remove_path { dest, dir }` and the ownership line
   `created dir dest`, before the tool starts.
4. *The build.* The lock's bytes, read from the release's bundle and checked against the pin, are written to
   `tmp/<run>-<step>.lock`. The tool is started through F10's launcher in the step's working folder
   `tmp/<run>-<step>`, with `{dest}` the folder `env` inside it, `{cache}` the folder `cache` inside it (D-F04-166),
   `{lock}` that file and `{python}` the step's version, each as one whole argument; confined by `Confine::Build`
   (D-F04-164); for at most `Limits.env_build_timeout_s` (1,800 s, an installer's bound: a tool that fetches
   packages is no quick `run`). Its output is the step's log, as a `run` step's (D-F04-39).
5. *What it must have made.* The tool ends with 0 (`EXIT_UNEXPECTED` otherwise); the interpreter is an ordinary
   file at `bin/python`, or `Scripts/python.exe` on Windows (`ASSERT_FAILED`, "the tool made no interpreter",
   otherwise); the folder holds no link (D-F04-165).
6. *Its account.* `.fire-env.json` (`env`, `lock`, `lock_sha256`, `tool`, `tool_sha256`, `python`) and then the
   manifest (D-F04-151's `write_folder_manifest`, `artifact` the lock's pin, the interpreter its one program) are
   written in the folder, which is then renamed to `dest` (its parent made); the working folder and the lock's
   copy are removed. A rename that fails is `WRITE_FAILED`, and the undo record removes whatever reached `dest`.
7. *The result:* `dest`, `files`, `bytes`, `interpreter` (relative to `dest`), `python`, `log`, `sandbox`.

**D-F04-164 — `Confine::Build`: a step's writes, and the network.** A tool that builds an environment writes in its
working folder only, as a `run` step's program does (D-F04-91), and reaches the network, because it fetches the
lock's packages and checks them against the lock's hashes itself (D-F04-86). Linux: the Landlock rules of a step
for the filesystem, and no network rule; macOS: a step's profile without its refusals of the network; Windows:
low integrity in a folder labelled low, as a step. The result's `sandbox` says it (`network: none`, the note
`NETWORK_NEEDED`); `fire_types::confine::Launched::Build` is what the review expects of it. No recipe asks for it:
only `py_env` is launched so.

**D-F04-165 — An environment holds its own files.** A symbolic link anywhere in the built folder is `PATH_REFUSED`
("the environment holds a link"), and nothing is placed: F10's check refuses a link as a program (`NotAFile`), so
such an environment could never be started, and a link to an interpreter elsewhere would put an unchecked program
behind a checked name. A tool's arguments must ask it for an environment that holds its interpreter; which ones do,
for which tool, is the knowledge base's to write and test machines of each family's to prove.

**D-F04-166 — The cache is the step's** (amends D-F04-143's `envs/.cache`). `{cache}` is a folder inside the step's
working folder and goes with it: a program confined to one folder writes in no other, and a cache that several
environments share waits for a confinement of two folders. Each environment fetches its packages again.

- **A-F04-64** (D-F04-163) Through the executor with the stand-in engine as the tool (its `--build-env`, which
  makes the interpreter as a copy of itself, a file from the lock and one in the cache): built from the article's
  array with the four placeholders filled, its record and its manifest written with the interpreter the one
  program, nothing left in `tmp`; in place on a second run with nothing recorded; removed by the undo; a tool
  that ends with another code is `EXIT_UNEXPECTED` and leaves nothing at `dest`.
- **A-F04-75** (D-F04-160, D-F04-161) Selection passes over, with `STEP_KIND_NOT_BUILT` and its sentence, a
  variant whose tool has no runtime article, one without `py_env.args`, arguments without `{lock}`, a tool no
  earlier step unpacks, and a lock that is a download; a variant with all of them is selected and resolves to the
  action of D-F04-162; a `dest` outside `envs/` is `PATH_REFUSED`.
- **A-F04-76** (D-F04-164, D-F04-165) `Confine::Build` per system: Landlock's plan holds the step's write rules and
  no network rule; the macOS profile denies writes outside the folder and no connection; Windows runs it at low
  integrity; `expected(_, Launched::Build, …)` says `NETWORK_NEEDED`. A folder that holds a link is refused before
  its manifest is written (Linux and macOS, where a test can make one).

**Proven where.** On a Windows machine, through the executor and the real launcher with the stand-in engine as
the tool (at a step's low integrity), and by unit tests. *Not proven:* a real tool building a real environment
from a real lock — the knowledge base declares none yet — and whether its interpreter runs from an environment that
holds its own files, on Linux, macOS and Windows: this waits for test machines of each system. The Linux and macOS
confinement is compiled by the pipeline's cross-builds and runs only on those systems.

## 21. M6 — a form's field read from a file of the release (the knowledge base's D-K07-41)

Without this section, stable-diffusion.cpp's `edits` check would run the 600 s a check has and fail on a processor
without AVX2: it asks the engine's default 20 sampling steps, and there a step at 256×256 takes about 38 s. The `draws` check avoids that by asking one step inside its prompt, in the
engine's own block `<sd_cpp_extra_args>{"sample_params":{"sample_steps":1}}</sd_cpp_extra_args>`, from a JSON body
file. The edit route takes a form, and its server reads `prompt` only as a form field, never from a file part; a
form's part is otherwise a literal, and a literal cannot hold a brace (D-F04-13; the knowledge base's
`C02_UNTYPED_PARAM` reads one as a parameter).

**D-F04-167 — A form's part may be the text of a file of the release** (amends D-F04-152). A part of an
`http_check`'s `request.multipart` is one of three shapes: a written value, sent as text; `{ artifact: <pin> }`, a
file the release ships, sent as a file (D-F04-152); or `{ text_ref: <path> }` (`MultipartValue::Text`,
`MultipartText`), the text of a file of the release, **sent as a plain field** — `Content-Disposition: form-data;
name="<part>"`, no file name, no content type — **with its bytes as they are**: no placeholder is read in it, a
brace is a brace, nothing is trimmed or re-encoded. D-F04-13 already says the content of a file is never
substituted; this carries it out for a form, so a recipe can send a value no literal may hold.

- *Its bounds are `body_ref`'s.* `text_ref` names a file the same way: the knowledge base's path beside the
  subject, which its compiler rewrites to the bundle's (`files/…`); only a `files/…` path the verified release's
  manifest lists resolves (`Release::file`), and its size is whatever the bundle allows a file.
- *It must be UTF-8 text*, because a form's field is text and Fire's text is UTF-8 (`FormValue::Text` holds a
  `String`). The knowledge base's validator holds it at the source (D-K07-41); Fire holds it again.
- *Its name follows the schema's.* `text_ref` beside `body_ref`: both are a file of the release, by path.
- *The shapes never mix:* an object with both `artifact` and `text_ref`, or anything else, does not read.

**D-F04-168 — Where it is checked, and what a failure says.** `check` refuses, as `RECIPE_INVALID` on the field
`….request.multipart.<part>.text_ref`, a `text_ref` that is not a file of the release (as a `body_ref`, D-F04-6)
and one whose bytes are not UTF-8; `resolve` runs `check` first, so a recipe refused so is never resolved. The executor reads the file
again when the check is asked and ends it `RECIPE_INVALID` — "the release's manifest lists no such file for the
request's form", or "a file the request's form sends as a field is not UTF-8 text" — never repeating the file's
bytes. A check that sends a form is asked of the instance, never through the run's own model endpoint
(D-F04-152, unchanged). `resolve` carries the request as written, so an action names the file by its bundle path
and the plan's digest covers it; every recorded resolution of M3 to M6 is unchanged (`fixtures_unchanged.rs`). A
service definition's probe reads the same shape (F10, D-F10-107): the knowledge base's schema gives a proof's form
the recipe's, so both read the same three shapes.

*An older Fire* refuses a recipe that states `text_ref` (the part reads as none of its two shapes), and so every
plan that needs that recipe.

- **A-F04-77** (D-F04-167, D-F04-168) `check`: a form's `text_ref` of a listed text file holding braces passes and
  reads as `MultipartValue::Text`; one that names no file of the release, and one whose bytes are not UTF-8, are
  `RECIPE_INVALID` on the part's field; a part with both `artifact` and `text_ref` does not read. Through the
  executor and the stand-in engine (whose form route also answers the text of each plain field, `fields`): a
  check whose form sends an artifact and a `text_ref` is answered with the part's length equal to the file's and
  its field holding the whole text — braces, quotes and a line break — and with the artifact as a file, not a
  field; the same plan asked with a release whose file is not text ends the check `RECIPE_INVALID`.

**Proven where.** Through the executor and the stand-in engine, and by unit tests. *Not proven here:*
stable-diffusion.cpp reading the block from a field this way — the M6 path test with the real engine proves it.

## 22. M8 — the helper acts on what it checked (F20 HR-5)

**D-F04-169 — Every path the helper uses is opened once, without following a link, and held until it is used.**
D-F04-75 checks that the state root and the release's folder hold no link or junction, and D-F10-68 the same of
a firewall rule's program. Checking each by its path and then using it by its path again would leave a
moment between the two in which a program running as the person can put a link or a junction where a checked
folder was, and the elevated action would then read or name another place. So the helper never looks a path up
twice: it opens the way once and works from what it opened.

| | Windows | Linux, macOS |
|---|---|---|
| How each folder and file on the way is opened | from the drive's root down, each part by its full path, without following a reparse point (`FILE_FLAG_OPEN_REPARSE_POINT`, and `FILE_FLAG_BACKUP_SEMANTICS` for a folder) | from `/` down, each part `openat` its parent's descriptor with `O_NOFOLLOW`, and `O_DIRECTORY` for a folder |
| A link or a junction on the way | the opened part is one: `PATH_REFUSED` | the open fails: `PATH_REFUSED` |
| Held | every part stays open. On a way the helper only reads through, each is shared for everything: what is read comes from the handles. On the way to a firewall rule's program, which the helper names by its path after the check, the state root and every part below it are shared for reading and writing but never for deletion, so none of them can be renamed, moved or deleted until the helper lets go; the folders above the state root are the person's and the system's and are only read, because any indexer or sync client may have one of them open for deletion and the rule would then be refused for nothing — instead, once the rule is added, the program's path is looked up again and must still end at the held file, or the rule is taken away (`PATH_REFUSED`). A further guard on Windows: the system refuses to rename a folder while anything below it is open, however it is shared | every part's descriptor stays open; a folder renamed afterwards changes nothing, because what is read is read through the descriptors and nothing is looked up by name again |
| The last check | the final path of the last part, as the system resolves it (`GetFinalPathNameByHandleW`), must be the final path of the root joined with the parts the helper walked, without regard to case (`PATH_REFUSED`) | none is needed |
| A file is read | from its open handle | from its open descriptor |

The helper lets go only after the use: of the release's folder once every file is read into memory (D-F04-75,
check 3); of an artifact once its copy is made (check 8); of a firewall rule's program once the rule is added, and
the rule names the program by the final path the system gave. Every file is read with a bound — at most one byte
more than the bound is read, and reaching it is a refusal: a release's file at `fire_kb::Limits::max_file_bytes`
and all of them together at `max_unpacked_bytes` (`RELEASE_NOT_VERIFIED`); an artifact at its pin's size
(`SIZE_MISMATCH`); the request at its 64 KiB (D-F04-74), in one bounded read rather than measured first and read
whole after, so that a file grown between the two is not read past its bound.

What does not change: the release is still verified in memory, the artifact still copied into the helper's own
folder and the copy checked, and nothing in the request is believed before D-F04-75 has checked it. *Reason:*
holding the way closes the moment between check and use rather than shortening it. Copying what is checked into a
folder only an administrator can write is what checks 3 and 8 already do for what the helper reads, but a firewall
rule must name the program where its engine runs, so it cannot be a copy.

- **A-F04-78** Over folders of the test's own — never holding a folder the test did not make against anything: a
  link (Linux, macOS) or a junction (Windows) on the way to the state root, the release or a firewall rule's program
  is refused; with the way held, renaming a folder on it is refused (Windows), or succeeds and a link put where the
  folder was changes nothing the helper reads (Linux, macOS); a firewall rule names the program the helper checked;
  a release file over its bound and a request over its bound are refused by the read itself.
- The Linux and macOS half is compiled by the pipeline's cross-builds; it runs on a test machine of those
  systems.

## 23. The knowledge base's requests (K11 to K14) — what a recipe may say

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. This section holds the
decisions that are the recipe engine's. §23.1 and §23.2 are group A1; §23.3 is the recipe half of group B;
§23.4 is what is outlined for later, and what is declined. The shapes are F01 §7.2's (`KR-FREQ-n`); nothing here
is built before the knowledge base's schema states them (F01 D-F01-56).

Every effect on the system stays behind the traits of §11, with their recording fakes; nothing below is
engine-specific, and no decision names a tool or a server.

### 23.1 Unpacking, values, a model's folder, a folder a step makes

**D-F04-170 — `unpack` may lay further archives over what is there** (`R-K11-1`; amends D-F04-106). A step may
state `over: [<artifact>, …]` (one to four pins, none of them `artifact` or one of `also`). They are unpacked
after `artifact` and `also`, in their order, into the same folder beside the destination, as the same one
unpack: whole or not at all, one effect, one undo record.

- *What differs from `also`:* an entry of an `over` archive whose name is exactly the name of a **file**
  already written takes that file's place — its bytes, its executable mark. The earlier bytes are not kept.
  An entry whose name is new is written as any entry is.
- *What is still refused* (`UNPACK_REFUSED`, with the archive and the entry's position): a name that an
  earlier entry has but for letter case; a folder where a file is, or a file where a folder is; a link on
  either side — a link is never replaced and never replaces; everything D-F04-32 and D-F04-98 refuse in one
  archive.
- *`also_into`* places the archives of `also` only. An `over` archive is unpacked as it is, on the names as
  they are written, relative to `dest`.
- *Bounds.* D-F04-39's bounds count every byte written, a replaced file's too.
- *The record.* The manifest lists each file once, with the digest of the bytes that are there, and names the
  archives in order: `artifact_sha256`, `also_sha256`, `over_sha256` (absent when there are none). "In place"
  is a manifest naming the same archives in the same three lists and order. The action carries `over`, and the
  step's line in the journal names each archive laid over.
- *Why a list of its own, not a switch on `also`:* which archive may write over another is then stated per
  archive, and an `also` keeps the promise that no archive writes over another.
- *In the code:* a file that a link of an earlier archive ends at is not replaced either — the link would then
  end at a file of another archive, which D-F04-106 already refuses, so the unpack is refused there
  (`a link to a file of another archive`). And `check` refuses, as `RECIPE_INVALID`, an `over` entry that is
  `artifact` or one of `also`. What an entry may replace is a file of an **earlier** archive: a name the
  archive laid over holds twice itself is refused in it as in any archive (D-F04-32), whether the name is new
  or replaces one; of two archives laid over, the later replaces what the earlier wrote.

*First need:* Colibri's CUDA build on Windows, three programs of which replace the main archive's.

**D-F04-171 — `unpack` may drop its archive's one top folder** (`R-K11-8`). A step may state
`drop_top_folder: true`. `artifact` must then hold exactly one folder at its top and nothing beside it; that
folder's own name is dropped and what it holds is unpacked into `dest`. Anything else at the top is
`UNPACK_REFUSED` (`an entry outside the archive's one folder`, the words of D-F04-120). It is about
`artifact` alone: `also` has `also_into`, and `over` lays names as they are written over the result. The
action and the manifest carry it; "in place" asks the same. *Why this and not a program path per architecture:*
a path per system and architecture would be wanted by every `run` step's `bin` as well as by `exec.bin`, and
the folder's name — the archive's own, with its version and platform in it — is not something a recipe should
have to spell. *Rejected again:* a count of folders to strip (D-F04-120). *First need:* whisper.cpp's two
Linux archives, which differ only in that folder's name. *In the code:* an archive of no entry holds no folder at
its top, so it is `UNPACK_REFUSED` (`the archive holds no folder at its top`) and not unpacked as an empty
folder; the same holds for a further archive that `also_into` places (D-F04-120): "exactly one folder" does not
let an archive of no entry through. An archive unpacked as it is may still hold nothing.

**D-F04-172 — A value may be a literal followed by one reference** (`R-K12-3`; amends D-F04-13, which stays the
rule for every other value). `{ "prefix": "127.0.0.1:", "ref": "{port}" }` stands where one whole value
stands: as an element of an argument array, or as an environment value, of a `run` step, a `container` step
and a service definition. It becomes **one** argument or one environment value: the prefix, then the
reference's value.

- *The prefix* is 1 to 64 characters of `[A-Za-z0-9._:=/@,+-]`: no space, no quote, no brace.
- *The reference* is one parameter of the recipe, or in a definition one of the service's own references.
  Its value may be text (`enum`, `int`, `model_id`), a path (`fire_path`, `model`, `model_part`,
  `model_folder`), or late (`{port}`, `{upstream_key_file}`, `{state_dir}`). A `bool` and a `ref: service`
  are refused, and so is `{upstream_key}`: the secret is only ever one whole environment value (F10
  D-F10-13). In the code this is `RECIPE_INVALID`, the code the same reference has when it is refused as a
  whole value; `ARG_MIXED_TEMPLATE` stays what a value that mixes text and a reference is told when it is
  read.
- *Resolved,* a prefixed text is text. A prefixed path or late value is
  `{ "prefix": "…", "then": { … } }` in the action and the instance's record, and is joined at the moment
  the program is started, when a path becomes this machine's absolute path (D-F04-45): the plan, the review
  and the digest never hold one.
- *What it is not:* a template. One literal, one reference, in that order; a suffix, two references or a
  reference in the middle do not read. *Reason:* the array is still handed over as an array, so a value can
  neither become two arguments nor change the text before it; what is given up is only that a reader sees
  each value whole.

*First need:* a server that takes its address and port as one value, or an option only as `--name=value`.

*In the code* (with F10): `fire_types::service::ResolvedValue::Prefixed { prefix, then }`,
where `then` is a `JoinedValue` — `late`, `path` or `stored`, never text and never another prefix, so the
type cannot hold a prefix within a prefix. `ResolvedValue::split` answers the literal (empty for a whole
value) and the value, and every reader — a step's program, a start, a start in a container, the checks a
registration makes — reads both forms through it. A prefixed `stored` becomes a prefixed `path` where a whole
one does. A start refuses the secret after a literal in an argument and in an environment value
(`NotRegistrable`), whatever wrote the record. An installer's arguments stay text only, so a prefixed text
is taken there and a prefixed path is not.

**D-F04-175 — `ref: model_folder` is the folder of the model's build** (`R-K12-7`, `R-K11-3`). A parameter of
`type: ref`, `ref: model_folder` binds `ParamValue::ModelFolder` — the build, by its main pin's id — for a
model whose artifact states a `folder` (F05 D-F05-34). It resolves to `{ "stored_folder": "<pin id>" }`, which
the executor replaces with the folder's path under the state root before a service is registered or a
program is run, as it replaces `stored` (D-F04-45). A model whose build is one file has no folder: the
parameter is unresolved, and refused only where the selected variant uses it (D-F04-154), as
`PARAM_UNRESOLVED` saying that the model's build is one file. `ref: model` on a folder build is still the
stored file of the build's main artifact.

The plan fetches every file of the folder — one `store/model` step per pin, counted once (F09 D-F09-98) —
and then lays the folder out with one built-in action, `store/model_folder` (`ActionBody::StoreModelFolder`):
class S1, in place when the folder is there and whole, undone by removing the folder and never a stored file.

*In the code* (with F05 and F10):

- *The shapes.* `ParamValue::ModelFolder(<pin id>)`; `ResolvedValue::StoredFolder` and, after a literal,
  `JoinedValue::StoredFolder` (`Whole::StoredFolder` to every reader); `ActionBody::StoreModelFolder { slot,
  model, artifact, files }`, carried out as a `link`; the built-in's name, `BuiltinAction::StoreModelFolder`;
  and an inverse of its own, `UndoAction::RemoveModelFolder { artifact, folder }`, where `folder` is the
  folder's id and never a path.
- *Why an inverse of its own.* The record that removes a build's main file names the same pin. With one
  action for both, the folder's removal would be proven by the file's record and the file's by the folder's.
  With two, `Store::remove_folder` takes only its own and removes only the folder of the id it names, and
  `Store::remove` refuses it.
- *The action holds the list.* `files` is every file of the folder — its path, its pin, the pin's size and
  digest — in the paths' order, so the list a person approves, and its digest, say exactly what will be laid
  out. `store_model_folder` holds each to the release once more: a model-file pin with that size and digest,
  the paths' form (F05 D-F05-34), the build's own file exactly once. The folder's place is in no action: the
  store names it from the list.
- *Binding.* `ModelSource.folder` says whether the planned build states a folder. Where it does not, the
  parameter is unbound, and a variant that uses it is refused at `params.<name>` with `PARAM_UNRESOLVED`,
  "the planned model's build is one file"; a variant that only declares it is served as before (D-F04-154).
- *The executor.* `stored_folder` becomes the folder's `path` wherever `stored` becomes a file's — before a
  service is registered, before the program of a `run` step is started, in the values of a written file — by
  asking the store for the folder of that build as the release states it. A folder that is not laid out, or
  one a file of which is no longer its pin's size, is `PARAM_UNRESOLVED`: nothing stands in its place. The
  lay-out itself is in place when the store holds the folder whole, and then records nothing; it is refused
  **before any record** when a file of a folder in place has changed (`SIZE_MISMATCH`), so that such a folder
  is neither laid out over nor removed as if this action had made it; and a file of the build that is not in
  the store is `PARAM_UNRESOLVED`, with the action's own record taken back.
- *The undo* removes the folder, its reference and what a stopped lay-out left beside it. The stored files
  are kept, or removed, by their own `store/model` records, which an undo reaches after the folder's (last
  effect first). A folder whose reference names another build is that build's — two builds of the same files
  are one folder, laid out by the first — and is left where it is.
- *The plan* (F09 D-F09-98; `fire-agent`): one `store/model` step for each distinct pin of the folder, the
  build's own file first, then one `store/model_folder` step, after the engine's install and before what
  serves the model. `fire-eval`'s simulated executor accepts both: a `store/model` step that fetches a file
  of a slot's build — its own, a part, a file of its folder — and a `store/model_folder` step that downloads
  nothing.
- *What a person reads.* `fire plan` lists the action as a `link` with its note — which model, how many
  files, what the undo keeps; `fire undo` says the folder was removed and its stored files stay.
- `Member::ModelFolder` is off the not-built list (F01 D-F01-57).

**Not built here:** at system scope the engines' account must be able to read `store/folders/<id>`, as it
must a stored file; that is F19's (D-F19-79), which shares a folder's tree for reading.
**Not proven:** a real engine loading a folder Fire laid out.

**D-F04-176 — A `run` step may keep its working folder** (`R-K11-3`; amends D-F04-91). `keep_as: <fire_path>`
on a `run` step: when the program ends as `expect` says, the step's working folder — the only place its
program could write — is given a manifest (D-F04-151's writer; no file of it is marked a program) and renamed
to `keep_as`, whole or not at all. The five writes of D-F04-21 are made before the program starts, with the
undo record `remove_path { keep_as, dir }`. In place: a folder at `keep_as` whose manifest names the same
program by its digest and the same arguments; anything else there is `DEST_EXISTS`. `keep_as` lies under
`models/` (`PATH_REFUSED` otherwise), and a `ref: model` parameter may stand in it as one path component: the
first sixteen characters of its pin's SHA-256, so that two builds of one model never meet in one folder. A
later step or a definition reads the folder through a `ref: fire_path` parameter whose default is the same
path. *What it is for:* an engine whose own import step turns a stored file into the folder it loads.
*What it is not:* a way to write outside the working folder — the confinement of D-F04-91 is unchanged.

*In the code:*
- *The action.* A `run` action carries `keep_as`, the folder relative to the state root, absent where the step
  keeps none, so an action of a step that keeps none is unchanged.
- *Resolving it.* `resolve` writes a `ref: model` parameter as the first sixteen characters of its pin's SHA-256.
  It must stand as one whole component, wherever it is written, judged on the path as written, between a `/` or
  the path's ends (`PATH_REFUSED` otherwise). The path must lie under `models/`
  (`PATH_REFUSED`). `check` holds the written path to the same two rules, with any sixteen characters standing for
  the model.
- *Before the program starts.* The executor (`exec/kept.rs`) reads the program's digest from the manifest of the
  folder it was unpacked into. A folder already at `keep_as` is in place when its record, `.fire-kept.json`, names
  the same program path and digest and the same arguments and environment as the action states them (each a value
  of the action, never this machine's path); anything else there is `DEST_EXISTS`. Otherwise it makes the five
  writes with the undo record `remove_path { keep_as, dir }`.
- *Running and keeping.* The program runs as any step's does, confined to its working folder, and the folder is
  kept for the caller. When the program ends as `expect` says, the record and then the manifest are written in the
  folder, and the folder is renamed to `keep_as`. The manifest is D-F04-151's writer, made from the program's path
  and digest, with no file marked a program. Otherwise the working folder is removed and the step fails with the
  program's code.
- `Member::KeepAs` is off the not-built list.

**Not proven here:** a real engine's import step on its machine, and the rename at a system root, where the
working folder is given back to Fire before it is moved (F19 D-F19-69).

### 23.2 `py_env`, with a named program and a pinned interpreter

§20's `py_env` asks three things a published tool cannot meet. Two are answered here; the third, a link in the
built folder, stays refused for a link the tool makes.

**D-F04-173 — The runtime article names the tool's program** (`R-K12-5`; amends D-F04-163, step 2). Where the
article of D-F04-160 states `py_env.program`, the tool's program is that file of the tool's folder: it must be
one the folder's manifest marks as a program (`PATH_REFUSED` otherwise), and is checked against the manifest
as before. Without it, the folder's one program, as D-F04-163 says.

**D-F04-174 — An environment is built on an interpreter the release pins** (`R-K12-6`; amends D-F04-163 and
D-F04-165). A `py_env` step may state `interpreter: <artifact>` and `interpreter_bin: <path>`.

1. The pin is a self-contained interpreter, fetched by an earlier step of the variant. Fire unpacks it **as
   the environment's folder**, in the step's working folder, by `unpack`'s rules and bounds (its pin's
   `format`; D-F04-32, D-F04-39, D-F04-98).
2. `interpreter_bin` is the interpreter inside it: an ordinary file the archive marks executable
   (`ASSERT_FAILED`, "the archive holds no such interpreter", otherwise).
3. The tool is started as in D-F04-163, with one more placeholder, `{interpreter}`: that file's path. The
   article's arguments ask the tool to install the lock's packages into that interpreter.
4. *Links.* A link the interpreter's archive brought is the environment's own: D-F04-98 already holds it
   inside the archive. A link that was not in the archive — one the tool made — is `PATH_REFUSED`, as
   D-F04-165 says.
5. The folder's manifest marks `interpreter_bin` as its one program; `.fire-env.json` also names the
   interpreter's pin and digest, and "in place" asks for the same.

Without `interpreter`, D-F04-163 stands: the tool makes the interpreter and the folder holds no link
at all.

*In the code:*

- *The program.* `pyenv::parts` reads the article's `py_env.program`, held to the form of a path inside a
  folder (an article whose `program` is not one is passed over, as one whose arguments do not read). The
  action carries it as `program`; the executor starts the file of that path that the tool's manifest marks
  as a program, and refuses before any record — `PATH_REFUSED`, "the tool's folder marks no program …" —
  when it marks none. Without it, the folder's one program (D-F04-163); two with none named is refused as
  before.
- *The interpreter.* A step that states `interpreter` and `interpreter_bin` is selected only when the pin is
  of the release and an earlier step of the same list fetches it; `{interpreter}` in the article's arguments
  of a step that states none is passed over, with the sentence. The action carries the pin and the path; the
  executor takes the archive from the store (`PARAM_UNRESOLVED` when it is not there), unpacks it — the
  unpack's own rules and bounds, its pin's format — as `env/` inside the step's own folder, so that the tool,
  confined to that folder, may install into it, and refuses `ASSERT_FAILED` ("the archive holds no such
  interpreter") when the archive does not mark `interpreter_bin` a program. The tool is then started with
  `{interpreter}` as that file's path.
- *Links.* The links under the folder right after the unpack are the archive's — the unpack held each to a
  file beside it (D-F04-98) — and are the environment's own. Any other link when the tool has ended is
  `PATH_REFUSED`.
- *The record.* `.fire-env.json` gains `interpreter` and `interpreter_sha256`, written only when pinned, and
  "in place" compares them; the manifest's one program is `interpreter_bin`; the step's result says it as
  `interpreter`. An action, a record and a manifest of an environment without either are written as before.
- `Member::ToolProgram` and `Member::Interpreter` are off the not-built list.

**Known gap:** at a system install, a step's tool runs as the engines' account, which
cannot yet read and run an interpreter Fire unpacked into the step's folder. Until that is built, a `py_env`
step that pins an interpreter is refused there before anything is written, with `PATH_REFUSED`, naming the
interpreter and the gap (test `at_a_system_root_an_environment_on_a_pinned_interpreter_is_refused_and_says_why`). An
install for one user builds it. The refusal fails closed and gives no wider access.

**Not proven here:** a real tool installing into a real interpreter archive, on each system. A link an interpreter's archive brought is proven kept, and one
a tool made refused, by `exec/pyenv.rs`'s unit test, which makes links on Linux and macOS only. *Why the pin and not links that stay inside the folder* (the other way `R-K12-6` offers): a tool that
brings an interpreter fetches it from an address no pin names, and the release's pins are the one list a
download may come from (F03 §1); and an environment that points at an interpreter by a link written while it
was built in another folder does not survive being moved into place.

### 23.3 A build kept off, and switches that stay off (group B)

**D-F04-177 — A variant says which known-bad combination its condition guards against** (`R-K11-11`).
`guards: [fix.<slug>, …]` on a variant. It changes nothing about selection: `when` decides, as always. It is
what a person is told: a variant that was passed over because its `when` is false, and whose `guards` names a
fix article that applies to this machine, is listed in the review as "not offered here", with that article's
title as the reason (F09 D-F09-143). A `guards` entry that is no fix article of the release is
`RECIPE_INVALID`.

**D-F04-178 — An engine's switches that must stay off are data, and are checked** (`R-K11-15`). An engine
article's `pinned_off` lists, per switch, an argument (`arg`) or an environment name (`env`), optionally the
one literal `value` it may be given, and `why`. `check` (D-F04-6) refuses, as `RECIPE_INVALID` naming the
switch, a recipe of that engine and a definition it registers in which:

- an argument array holds the `arg` — unless the entry states a `value` and the next element is that literal;
  an element that is a reference, a prefixed value or conditional in that place is refused;
- an environment sets the `env` — unless the entry states a `value` and the environment's value is that
  literal;
- a prefixed value's prefix begins with the `arg` followed by `=`.

So no parameter can reach a pinned switch, and therefore no tuning can try one (F06 D-F06-41 varies
parameters only). The review lists them with their `why` (F09 D-F09-143).

### 23.4 Outlined, and declined

**D-F04-179 — `7z`, bounded** (`R-K12-14`, group D). A pin may declare `7z` alongside the four formats of
D-F04-32 and D-F04-90. Only Copy, LZMA and LZMA2 data blocks are admitted, optionally with one x86 or ARM64
branch filter. No encryption. Read the directory and decode each block with the memory limit of D-F04-90.
Check the whole directory against the remaining entry and byte limits before writing. Count the bytes as
they arrive too. Stream solid blocks in order and check their integrity through the end. Apply D-F04-32
to every path. Refuse deletion records, links, reparse points, devices and other special files. Use the
same executable rule as ZIP. An unreadable or unsupported archive is `UNPACK_REFUSED`. Cancellation and
write errors retain their own codes. Nothing is published until the whole unpack succeeds.

The executor uses [sevenz-rust2 0.30.0](https://crates.io/crates/sevenz-rust2/0.30.0)
(Apache-2.0, 107,818 bytes for the crate archive) with default features off. Its LZMA decoder is separate
from the XZ reader of D-F04-90. Only tests need the encoder. No external extraction program is launched.

**Declined: a source archive at a commit as a pin** (`R-K11-16`). No digest is published for one, the hosts
policy leaves such addresses out for that reason, and nothing is built on the user's machine.

*The knowledge base's K15 (index in `specs/README.md`), outlines for group D unless said:*

**D-F04-180 — A pin may state the digest its maker prints, `sha512`** (`R-K15-3`; outline). A pin states
`sha256`, or `sha512` where that is the only digest the publisher prints; Fire checks the one stated, and a
pin that states neither is no pin. The store's address stays a SHA-256 Fire takes itself once the stated
digest held. *Not taken:* a pin checked by a publisher's code signature and a size — a second trust root
per publisher, which the request itself does not propose. Needs the member in the knowledge base's pin
schema (the second schema batch).

**D-F04-181 — `pkg`: the newest version of a named branch, never older than installed** (`R-K15-4`;
outline). The `pkg` step may name a branch of a package (a name pattern the repository holds) in place of one
version; the helper resolves it to the newest the configured repositories hold, refuses a version older than
the one installed, and the action records what it resolved to. *Declined:* running a distribution's own
driver tool as a step — a program Fire neither pins nor can preview, changing the machine for every user.

**D-F04-182 — An `http_check` may make several comparisons on one answer** (`R-K15-8`; outline). `expect.json`
may be a list, every member of which must hold; a comparison may read a string member as JSON and take a
path into it (`as_json`); and a text comparison may fold letter case and punctuation (`fold`), for a
transcription. Each is a closed member of the knowledge base's schema first (the second batch).

**D-F04-183 — The patterns Fire's matcher reads are a list both repositories test** (`R-K15-10`; group B). A
pattern outside the subset makes a recipe invalid, or a release unreadable, on every machine, and the
knowledge base's validator cannot know the subset from prose. Fire keeps one data file — patterns the matcher
accepts and patterns it refuses, each with the place it may stand (a `capture`, a predicate's `matches`, a
host's path) — tested against the matcher here; the knowledge base copies it byte for byte and tests its
validator against it, as Fire copies the schema. The grammar is stated once, beside the file.

**D-F04-184 — A parameter named only in a conditional argument that is not taken is not used** (`R-K13-9`,
the knowledge base's K-52; amends D-F04-154). Counting as used every parameter a conditional argument names,
as D-F04-154 does, would refuse a serve for a value it never hands over: a definition adds
`{ "if": "split", "then": "{gpu_layers}" }`, a plan that places the model whole states no number of layers,
and the step would end `PARAM_UNRESOLVED` for the number. So:

- The **condition** of a conditional argument is always used.
- What the argument **adds** is used where the condition holds. A parameter named only as what conditional
  arguments add — in the variant and in the definitions it names — needs a value only when at least one of its
  conditions is `true`, or has no value itself: then the condition is refused, and what it would add with
  it, since nothing says the conditional is not taken.
- A parameter named anywhere else as well is needed as before, and one that has a value is bound, used or
  not.

*Why not find out by resolving:* every refusal of a recipe is returned together (D-F04-9), so what is needed
is decided from the written recipe and the conditions' values, not by walking the arguments until one fails.
`check` is unchanged: what a conditional adds is held to the rules of any argument (D-F04-105) whatever the
condition says, and F04's `plan_facts_applied` still asks that a plan that splits hands the layers over
(D-F04-104). *First need:* the candidates tier — a candidate states no layer count and is only ever placed
whole, so without this nearly every candidate could be planned and shown and not served.

- **A-F04-87** With a definition that adds `{layers}` only under `split`: a plan with `split` false and no
  layer count registers the service with the arguments of a recipe that never mentions the placement; with
  `split` true and no layer count it is `PARAM_UNRESOLVED` naming `layers`; with no value of `split` both are
  named; a parameter also named outside the conditional is needed whatever `split` says.

**D-F04-185 — A symbolic link of an archive is listed as a link, and checked as one** (amends D-F04-98 and
D-F04-33).
D-F04-98 admits a link of an archive only to a plain name beside it, ending — through other links of the same
archive, without a cycle — at a file of the same archive. On Linux and macOS the link is made as a symbolic
link; a manifest that listed it as a **file**, with the size, digest and mark of the file it ends at, would
fail every archive holding a link at its program check there (`MANIFEST_MISMATCH`), because the program check
looks at a listed file without following a link and finds no file — while on Windows, where the link is made
as a hard link, nothing would show. So:

- *Listed as a link.* `UnpackManifest.links` lists each symbolic link the unpack made — its path, and the
  text it holds (one plain name). It is written only when there is one, so a manifest of an archive without
  links, and every Windows manifest, keeps its bytes. On Windows a link is made as a hard link, a file, and is
  listed among the files as before.
- *Checked as one* (F10's program check, at every start and every `run` step, and the whole check of `fire
  engines verify`): each listed link must still be a symbolic link — a file in its place is `not_a_link` —
  holding exactly the recorded text — other text is `link_target`; and that text, read by the manifest and
  never by following the link on disk, must be a plain name of the same folder that the manifest lists as a
  file, or as a link that does, within as many steps as there are links — an absolute target, one that climbs
  out, one that names nothing listed, and a cycle are `link_target`. A link where the manifest lists a file is
  `not_a_file` as before. The file a link ends at is checked as the file it is. *Order:* every link's own text is checked first, for all links. It must be a plain name, and the text on disk
  must equal the manifest's. Only then are the chains walked. So a refusal names the link whose text is wrong,
  never one whose chain merely runs through it, and a chain that breaks through right texts names the link where
  it breaks. The whole check of `fire engines verify` says each difference once, of the link it is about.
  *An unpack in place:* a destination whose manifest names this unpack's archives and
  layout, but where a file or a link is no longer what was unpacked, is refused with `MANIFEST_MISMATCH`, naming
  that entry. It is never `DEST_EXISTS`, which stays for a destination no manifest of this unpack accounts for, and
  nothing is unpacked over it.
- *A program that is a listed link* is the file it ends at: that file's mark, size and digest are checked,
  and that file — not the link — is opened, held and started.
- *In place* (D-F04-23) asks the same of the links.

A manifest that lists a link of Linux or macOS as a file fails the check. The unpack's refusals of a link stay
as D-F04-98 says and name the entry.

- **A-F04-88** (D-F04-185) An archive shaped like llama.cpp's Linux build — a top folder holding the server,
  a library and two links to it — is unpacked, its program checked and run, and found in place on a second
  run; the links are listed as links on Linux and macOS and as files on Windows; a link changed under its
  manifest stops the next run with `MANIFEST_MISMATCH`. The check refuses, each by its entry, a file where a
  link was, other text, an absolute target, one that climbs out, one that names nothing listed, a cycle, and
  a link where a file was; a program that is a link is the file it ends at.
- The Linux and macOS half runs in the pipeline's `rust` job.

### 23.5 Acceptance

Each through the executor with archives made in the test and the stand-in engine as the program; the Linux and
macOS halves compiled by the pipeline's cross-builds.

- **A-F04-79** (D-F04-170) An `over` archive replaces a file and adds one; the manifest lists each file once
  with the bytes that are there and names the three lists; a second run is in place; the undo removes the
  folder. Refused, each with its archive and position: a name differing only in case, a folder over a file, a
  file over a folder, a link replaced, a link replacing.
- **A-F04-80** (D-F04-171) An archive of one top folder is unpacked without it; one with a file beside the
  folder, and one with two folders, are refused; with `also` and `also_into` the further archives land where
  D-F04-120 places them.
- **A-F04-81** (D-F04-172) A prefixed text, a prefixed path and a prefixed port each reach the stand-in
  engine as one argument and as one environment value; the action and the record hold no absolute path; a
  prefixed secret, a prefixed `bool` and a prefix holding a space are refused at `check`.
- **A-F04-82** (D-F04-175) A model whose artifact states a folder: the plan fetches each file once and lays
  the folder out; the service is handed the folder's path; a second run records nothing; a build of one file
  with a variant that uses the parameter is `PARAM_UNRESOLVED`.
- **A-F04-83** (D-F04-176) A step's kept folder holds what its program wrote and a manifest; in place on a
  second run; `DEST_EXISTS` over another's folder; a program that ends otherwise leaves nothing at `keep_as`.
- **A-F04-84** (D-F04-173, D-F04-174) A tool whose folder holds two programs is started by the one the
  article names; an environment is built on an interpreter archive, its interpreter the manifest's one
  program, the archive's own links kept and a link the tool made refused (Linux and macOS, where a test can
  make one).
- **A-F04-85** (D-F04-177, D-F04-178) `check` refuses a recipe and a definition that set a pinned switch in
  each of the three ways, and accepts the stated `value`; a `guards` entry that names no fix is refused.
- **A-F04-86** (the group's proof; for a made-up release) One new engine's serve, in the
  shape its recipe will have, end to end on the stand-in path: an archive unpacked with its top folder dropped, a model that is a folder of several
  files fetched and laid out, a service registered with the folder as an argument and its address as one
  prefixed value, ready, answering a request through Fire's endpoint, and undone — the stand-in engine
  standing for the engine's program and reading the folder's files.

- A-F04-86's proof is in `fire-recipe`'s `tests/` and, once the knowledge base ships a serve recipe of such an
  engine, runs on a release compiled from it.

**Not proven without a test machine.** Every engine these shapes are for: a real tool building on a real
interpreter archive on each system; a real server reading a folder Fire laid out; Colibri's CUDA archive over
its main one on a Windows machine with an NVIDIA card. Without one, each is proven with archives the tests make and
the stand-in engine.

## 24. Why no variant applies, said (the knowledge base's `R-K15-11`)

**D-F04-186 — Where no variant applies, the refusal names the nearest variant and the first condition it
misses, with the fact's value and what was asked** (`R-K15-11`). A recipe none of whose variants applies
answers `VARIANT_NONE`, "No variant of the recipe applies to this machine"; with that alone, a person under a
build's floor — a Vulkan driver too old for the Vulkan build, say — would not be told it was the driver. So:

- **The conditions counted.** For each variant: each precondition of the recipe (`requires`), each conflict
  (`conflicts`) and the variant's own `when`. A precondition or a `when` that is an `all` counts each of its
  items as one condition; anything else — an `any`, a `not`, a single term — is one. A conflict is one
  condition however it is written. A condition is unmet as `select` already decides (D-F03-26): a
  precondition or a `when` that does not hold, unknown included; a conflict that holds.
- **The nearest.** Of the variants, the one with the fewest unmet conditions; among those with as few, the
  first in the recipe. Which variant is *selected* still never depends on the order of the file (D-F04-6);
  only which one is named here does, and the recipe's order is its author's.
- **The first unmet condition**, in that order: the preconditions, the conflicts, then the items of the
  `when`. It is said by `fire-kb`'s `predicate::deciding_term`, which follows the answer down — under `all`
  and `any`, the first item that answered as the whole did; under `not`, its item — to one term, and says that
  term as it stands on the machine: the fact, its value, and the comparison that is the case
  (`gpus[best].driver.vulkan_api 1.1.130 < 1.2`, `os.family linux != windows`,
  `summary.tags [laptop] has one of [laptop, vgpu]` under a `not`). A fact the machine does not report is
  `… not reported, asked >= 1.2`; a value that cannot be compared with what was asked is
  `… cannot be compared, asked …`; `exists` is `… not reported` or `… reported (value)`; a fact read per card
  (`gpus[any]`, `gpus[all]`) gives every card's value and what each was asked; a figure computed from the
  download gives the figure it came to. A conflict that holds is prefixed `a conflict: `. An `any` none of
  whose alternatives holds names the first and says that the others do not hold either.
- **When it is named.** Only where no variant's conditions held. A variant whose conditions held and that was
  passed over (a step this build lacks, a format not stated, a class above the grant) says why in its own
  reason, as before, and is nearer than any variant named here, so none is named. `select_variant`, which asks
  about one variant, names none: its one reason already says it.
- **Where it shows.** `Selection::nearest()` (`fire_recipe::Nearest`: the variant, how many conditions it
  misses, the first). The agent's refusal of a recipe leads with it, so a plan's line reads
  `engine.example/install: VARIANT_NONE: <variant>: <first unmet>. No variant of the recipe applies to this
  machine. That variant comes nearest: …` and goes on as before (the facts not known, what was passed over,
  what a grant would select). The code stays `VARIANT_NONE` and the line still begins with it.

*Why the first unmet condition and not all of them:* the request asks for one, and one line is read; the
variant's own reason in `select`'s list still names every fact its conditions read.

- **A-F04-89** (D-F04-186) Three variants, none applying: the one under a Vulkan floor (one unmet) is named
  over one missing two, with `gpus[best].driver.vulkan_api 1.1.130 < 1.2`, and with
  `… not reported, asked >= 1.2` on a machine that does not report it; with two variants each missing one,
  the first in the recipe; a precondition counts for every variant and is named first; a conflict that holds
  is named as one; where a variant applied and was passed over, and where one is selected, none is named.
  `fire-kb`'s `the_deciding_term_is_said_with_the_value_and_what_was_asked` says every kind of term; the
  agent's refusal on a recorded machine of another platform leads with the nearest variant (`fire-eval`).

**D-F04-187 — The helper's tools come from the system's own folders.** The helper runs as an administrator, and
the search path it is started with is the person's (`sudo` keeps it on macOS). So, before it does anything, a tool
it starts by its name alone is looked for only in `/usr/sbin`, `/usr/bin`, `/sbin` and `/bin`, and is given that
search path (Linux, macOS; `fire_helper::system_tools_only`). On Windows the system's tools were named by their full
path in `System32` already; `winget` is now the one its package installed for the machine, in the `WindowsApps`
folder of the programs folder Windows names, the newest for the machine's architecture with its publisher's suffix.
A machine without it there refuses a `winget` step as not here, with that folder named. Fire itself, running as
the person, finds its tools as before, and Homebrew is Fire's, as the person (D-F04-81), never the helper's.

- Resolve bare Unix tool names to absolute paths before launch. A relative path with a directory component
  or a name absent from the trusted directories must fail without searching the caller's working directory.
  Windows supplies the system directory through its API. An environment variable must never choose a program
  started with administrator rights. A package version has four unsigned decimal parts. The executable
  and its ancestors must pass the same check for replacement by an ordinary user as a system service
  program (D-F17-88).

- **A-F04-90** (D-F04-187) Once asked, a tool named alone is given the system's search path and found through it
  (Linux, macOS: `sh` prints it); before, the process keeps its own. The `winget` folder chosen is the newest of its
  package for the machine's architecture, and a look-alike of another publisher, another architecture or no
  number is not (`fire-helper`, `sys`). With the package installed for the machine: waits for a Windows test
  machine.

**D-F04-188 — A ledger Fire cannot read is not "nothing was done".** Fire learns how an elevated action ended
from the ledger (D-F04-74). When the helper ran and the ledger cannot be read, by a folder or a file mode that
keeps the person out, the action ends as `Failed` would: an effect that may have begun, with its undo record kept
for `fire undo`. `fire uninstall` keeps the helper then (`may_remove: false`, `open: 0`) and says that the ledger
could not be read and that `fire-helper --open` shows it to an administrator. A helper that wrote nothing for the
action is still "nothing was done", as before.

- **A-F04-91** (D-F04-188) A ledger read that fails after the helper ran gives the action's `Failed` line with the
  reason; an empty ledger is still unavailable, and `sudo`'s exit 1 still declined. `fire uninstall`'s helper part
  keeps a helper whose ledger cannot be read, and lets one with an empty ledger go (`fire-cli`).

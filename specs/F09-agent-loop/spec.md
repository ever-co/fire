# F09 — Agent loop and evaluation harness

**Status:** M2, "a plan, and nothing else", is built: the run state machine from the start of a run to
`REVIEW`, where it stops; its side states; the per-slot plan with the context of each call; Fire's own
validation of every answer; the fallback ladder; the hard-constraint check; the plan and the data a review is
drawn from; question handling; the limits; resuming from the run files; and the evaluation harness with its
simulated executor, scripted user, scores and gate. Execution (`EXECUTE` to `PUBLISH`), the re-estimate
checkpoint and the other run kinds are M3: §9 outlines them, and §10 onwards specifies them with what later
milestones add.

**Owns:** `crates/fire-agent`, `crates/fire-eval`, and the `fire plan` command (inside `crates/fire-cli`, under
F15's rules for output and exit codes).
**Depends on:** F01 (run files, the lock, the journal), F02 (the machine profile, as a value), F03 (the verified
release, read-only), F05 and F06 (the catalog and the ranked candidates, through the shared types of
`fire-types`), F07 (the brains and the validator). F04 from M3.

## 1. Why

Everything Fire knows is either a fact it measured or knowledge it was given, and neither of them decides
anything by itself. Something has to turn "this machine, this goal" into "this engine, this model, these steps"
— and that something includes a small language model that is useful and untrusted in the same breath.

This spec is where the two halves of the safety model meet:

- **the brain selects, Fire acts** (F07): an answer is one action out of a closed set, with every identifier
  drawn from a set Fire built for that one call;
- **prose is advice and is never executed** (F03): an article can change what the user is told, never what Fire
  does.

The agent loop is the only code that asks a brain anything, so it is the only code that can get either of those
wrong. It is therefore a state machine and not a conversation: the machine is the memory, each state has one
narrow job, and a model is asked one small question at a time with nothing in front of it but what Fire chose to
show. In M2 that machine ends at a plan a person can read. Nothing is downloaded, installed or started, and the
milestone is built so that this is a property of the code's shape rather than of its good behaviour.

The harness exists because the claim "the plan is right" cannot be checked by reading the code. It runs the real
machine over recorded machines and scripted users and scores what comes out, with a brain's stand-in and with no
brain at all — the second of which is the floor every brain must clear.

## 2. Scope

**In.** The run state machine and its side states; what each state does and which state may follow it; the
context of each brain call inside the token budget; the per-slot plan; re-validation of every answer; the
fallback ladder (one retry, then the knowledge base's default, then the user); the hard-constraint check; the
plan and the review data; question handling; the limits; the run files and resuming from them; the simulated
executor, the scripted user, the scores and the gate; `fire plan`.

**Out.** Any effect on the machine — a download, an install, a process, a setting (F04, F05, F10). Any estimate
or ranking (F06) and the catalog they are computed over (F05): this spec consumes their result and decides among
ranked candidates. How a model is called (F07). Fetching and verifying the knowledge base (F03) and probing the
machine (F02): both are done before a run and handed in. Rendering — the words and layout of a plan on a screen
or in a terminal belong to F13 and F15; this spec produces the data they draw.

## 3. Decisions

### The machine

**D-F09-1 — One machine, the same for every brain.** The states, their order and the checks between them do not
depend on which brain answers. A run with no brain goes through `PLAN` exactly like a run with a model; the
answer it gets is the deterministic default, and that answer is validated the same way. A brain can only do as
well as this floor or better, and the harness measures both (D-F09-27).

**D-F09-2 — In M2 the machine covers ten states and three side states, and names no other.** `fire-agent` has
its own type for where a run stands, `Stage`, with exactly these members:

| Stage | Decides | What happens in M2 | Next |
|---|---|---|---|
| `WELCOME` | — | nothing is shown by this crate; the run is created | `KB_SYNC` |
| `KB_SYNC` | code | the release the run reads is recorded: its number and its posture. Nothing is fetched: a run cannot be created without a verified release (D-F09-4) | `BRAIN_SELECT` |
| `BRAIN_SELECT` | user, earlier | the brain chosen in the settings is recorded | `BRAIN_CHECK` |
| `BRAIN_CHECK` | code | one constrained check call that must validate; a brain that fails it is replaced by the brain with no model, or the run pauses (D-F09-14) | `PROBE` |
| `PROBE` | code | the machine profile handed in is recorded: its hash and its depth. This crate probes nothing | `FILTER` |
| `FILTER` | code | the ranked candidates per slot are asked for, once, for this profile, intent and set of constraints | `INTENT` |
| `INTENT` | user, earlier | the intent, the slots and the constraints the caller passed are recorded | `PLAN` |
| `PLAN` | brain | one decision per slot (D-F09-8 … D-F09-13) | `VALIDATE` |
| `VALIDATE` | code | the hard constraints over the whole plan (D-F09-16) | `REVIEW`, or `PLAN` |
| `REVIEW` | user | the plan is written, unapproved, with the data a review is drawn from. **The run stops here** | — in M2; `VALIDATE` after an edit |

Side stages: `PAUSED_BRAIN` (the brain is rate-limited or unreachable and the run is attended), `FAILED`,
`CANCELLED`. `Stage` converts into F01's `RunState` for the files; there is no conversion the other way from the
states M2 does not have, so a run file that says `EXECUTE` cannot be opened by this crate: it is refused as
`unsupported_state` rather than read as something else.

`FILTER` comes before `INTENT` in the architecture's table and stays there. In a one-shot `fire plan` the intent
is known before the run starts, so the ranking is asked for with it; in the attended setup of M5, `FILTER`
ranks for the knowledge base's default intent and a change of intent in `INTENT` returns to `FILTER`. The
transition `INTENT → FILTER` exists for that and is the only backward move before `PLAN`.

**D-F09-3 — The moves are a closed table.** `Stage::may_move_to` is the table above plus: any stage may move to
`FAILED` or `CANCELLED`; `BRAIN_CHECK` and `PLAN` may move to `PAUSED_BRAIN` and back; `VALIDATE` may move back
to `PLAN`; `REVIEW` may move back to `VALIDATE`; and every stage after `PROBE` may return to `PROBE`, for a
machine or a release that changed under the run (D-F09-23). A move that is not in the table is refused with
`illegal_transition` and nothing is written. A test walks every pair of stages against a second copy of the
table.

**D-F09-4 — Nothing in M2 can have an effect outside the run's own folder, and this is a property of the
shape.** Three things make it so, in descending order of strength:

1. *The machine's world is five ports, and none of them can change the machine.* `Brain` answers one call
   (F07). `Knowledge` reads a verified release: a prompt template, snippets, the prepared questions and
   reasons. `Ranker` returns the ranked candidates for a profile and an intent. `User` answers a question card.
   `RunFiles` writes the files of a run — `run.json`, `plan.json`, `journal.jsonl` and `review.json`
   (D-F09-37) — through F01's store and nothing else. There is no port for a download, a step, a process or a setting, so the machine has
   nothing to call that could perform one. A plan's steps are data it writes down; no function in the crate
   takes a step and does something with it.
2. *`Stage` has no member after `REVIEW`.* The transition function cannot return `EXECUTE`, because the type has
   no such value.
3. *The crate does not link what it must not use, and a test reads its sources.* `fire-agent` depends on
   `fire-types`, `fire-state`, `fire-brain`, `fire-kb` without its network feature, and the two crates of the
   catalog and the estimator. It does not depend on the probe, the HTTP client or the command line. A test over
   the crate's own sources refuses the standard library's file, process, network and environment modules
   everywhere, refuses F01's handles for the state root outside the one module that wraps the run store, and
   refuses the names of the knowledge-base store, the sync, the transports and the local sidecar — the doors its
   dependencies do leave open.

Point 3 is a test, not a type, and the spec says so: the dependencies are trusted crates of this workspace that
can do more than this crate asks of them.

**D-F09-5 — Every transition is written before it takes effect.** Moving from one stage to the next is: append
the transition to the journal, then rewrite `run.json` with the new state, then start the new stage's work. A
crash between the first two leaves a journal that is one transition ahead of `run.json`; resuming trusts the
journal (D-F09-23). A crash after both resumes in the new stage, whose work is then done again from its
beginning: every stage before `PLAN` is a pure function of the run's inputs, and `PLAN` resumes per slot.

**D-F09-6 — A run is created from evidence, not from intentions.** `Agent::start` takes a verified release (as
the `Knowledge` port, which can only be built over one), a machine profile, a brain, the intent, the slots and
the constraints. Each early stage records the piece of evidence that is its job. What the full design does in
those stages — showing the welcome, fetching the bundle, downloading a sidecar, probing — is done by the
command or the server before the run exists, or is built in a later milestone, and the journal says which of the
two it was by recording where each input came from.

**D-F09-7 — The run kinds in M2 are `setup` and `change`.** `setup` enters at `WELCOME`. `change` — the user
picked another model for a slot — enters at `VALIDATE` with the pick as that slot's choice, marked as the
user's. `resetup`, `tune`, `update`, `undo` and `uninstall` need execution and are M3.

### `PLAN`: one decision per slot

**D-F09-34 — The estimator is told which engines can be used here, and with which backend.** `FILTER` asks
for one ranking per slot. Two parts of the question are this spec's to fill in. *The engines*: the ones whose
article is offered for the slot and applies to this machine — stage one of the knowledge base's own filter,
over frontmatter alone. *The backend of each*: the estimator matches a candidate's prior rows by backend, so a
card whose backend is not stated gets no speed even where the table has a row for it. The backend is the first
one the engine's article lists for this operating system and architecture that the machine's best device can
run: for the processor, the processor's own; for a card, one the probe reports as `ok` — the two majors of one
toolkit being told apart by the highest the installed driver supports. A status the probe could not read is
not taken for a yes, so a machine whose card's backend is unknown gets no backend stated and, where the prior
table has only rows that name one, no speed. Once an engine has recipes, the backend is the one of the variant
the machine selects (Q-F09-18).

**D-F09-8 — One call decides one slot.** The slots are planned in the order the caller gave them. For one slot
the call offers at most six candidates, best first (the architecture's limit), the reasons the knowledge base
prepared for abstaining, and the questions it prepared for asking. Candidates beyond the sixth are not offered
to the brain; they stay in the review data, where the user can pick any of them.

**D-F09-9 — The context of a call is built from blocks, inside the budget, and the candidates are the last
thing to give way.** A call carries the knowledge base's `PLAN` prompt template followed by snippets,
notes, machine summary, goal, candidates and the last result. Putting reference material first keeps
the measured facts and ranked options after any quoted instructions. The budget is the template's own
`max_tokens` when it sets one and never more than F07's limit for a call, and the action schema counts
against it. When a call is over budget it is cut in this order until it fits: the snippets, from the last; the
notes, from the oldest; the detail lines of the candidates, from the last-ranked candidate up; the list of
prepared questions. The candidates' identifiers are never cut: an identifier that is offered in the schema and
missing from the text would be a choice the brain cannot see. A call that is still over budget with
identifiers only is not sent; the slot takes the default and the journal says `context_over_budget`.

*The data travels in blocks, and the template points at them.* The template has a placeholder where the
candidates, the excerpts and the notes belong. F07 sends those as delimited, labelled, capped blocks, so that
nothing inside them can pass for an instruction. So `intent` and `slot` are filled with their own names, and a
data placeholder — `machine_summary`, `candidates`, `kb_snippets`, `notes`, `validator_message` — is filled
with the **name of the block that carries it**, written as the block's delimiter spells it (`fire:candidates`),
or with nothing when that block is not sent. The content is sent once, inside its delimiters. A placeholder
this crate does not know is left empty, and a test over the compiled release fails when the knowledge base's
template declares one (Q-F09-10).

The machine summary holds the hardware class, the tags, the usable model memory, the operating system family
and the best device's kind — never a host name, a user name, a path or a serial (F02's privacy rule already
keeps them out of the profile; the summary is built from named fields, not by copying the profile). A
candidate's line holds its identifier and the few numbers the choice needs, each from the ranked list: whether
it fits, the estimated speed as a range with its evidence level, the context, the download size.
The first offered row names the intent it was ranked for and marks Fire's recommendation.
Later rows are alternatives. These labels survive trimming the figures. They leave the ordered
identifiers, the available actions and the user's ability to choose another row unchanged.

**D-F09-10 — Fire validates every answer itself, whatever the brain did.** `Brain::decide` already returns a
validated action. The machine does not rely on that: it takes the action back to its wire form and runs F07's
validator over it against the schema *this call* was built with, and acts only on what comes out. A brain that
validated against a wider schema, a stand-in written for a test, a future adapter with a bug — none of them can
hand the machine an identifier it did not offer. This costs a few microseconds and removes a whole class of
"the two sides agreed on the name".

**D-F09-11 — What each action does in `PLAN`.**

| Action | What the machine does | Counts as |
|---|---|---|
| `propose_slot` | records the candidate as the slot's choice, made by the brain, with its `why` | a decision |
| `none_fits` | records the abstention and its reason; the slot goes down the ladder to the default (D-F09-12) | a decision to abstain |
| `ask_user` | puts the question to the user (D-F09-20); the answer becomes the "last result" of the next call for this slot | a question, at most two per slot |
| `kb_search` | runs the search over the articles that apply to this machine and puts the snippets into the next call for this slot | a search, at most two per slot |
| `note` | keeps the note for later calls of this run, at most ten, oldest dropped | a note, at most two per slot |

A slot that has used its questions, searches and notes without a decision goes down the ladder. Nothing a
snippet, a note or an answer says is ever read by the machine: they are text in the next call's context, and the
only thing that comes back out of a call is one validated action.

**D-F09-12 — The fallback ladder.** For one slot, in order:

1. **Ask.** One call.
2. **Ask once more, with the validator's message.** When the answer was refused (`brain_invalid_output`) or the
   hard-constraint check refused the choice (D-F09-16), the same call is made once more with the refusal in the
   template's `validator_message` placeholder: the code and the field, never the text the model wrote.
3. **The knowledge base's default.** The highest-ranked candidate that the hard-constraint check accepts beside
   the other slots' choices. It is recorded as chosen by default, with the reason the ladder got here.
4. **The user.** When there is no such candidate, the slot is left undecided and handed to the user: a pick card
   listing every candidate of the slot with why each was refused. An unattended run does not wait; it reaches
   `REVIEW` with the slot undecided and the reason shown.

A refused answer changes nothing but the rung: no choice is recorded, no enumeration is widened, no note is
kept from it. Every move down the ladder is one journal record with a stable code — `asked_again`,
`fell_to_default`, `handed_to_user`, `slot_decided`, `slot_undecided` (D-F09-22) — so a reader of the journal
can say for every slot how its choice was arrived at. A candidate the hard-constraint check refused is not
offered again: between attempts the set a brain may choose from can shrink and never grows.

**D-F09-13 — Two samples, and what a disagreement does.** For a brain that is a model, the deciding call of a
slot is made twice with the same context (the architecture's §8.2). Two valid `propose_slot` answers naming the
same candidate are one decision. Two that differ are a disagreement: the slot takes the knowledge base's default
— which is one of the two whenever the brain behaves — and the review shows both candidates and says they were
tied. Turning a disagreement into a question needs a prepared question the knowledge base does not carry yet
(Q-F09-4). The brain with no model is deterministic and is sampled once.

**D-F09-14 — A brain that cannot be reached never fails a run.** `Unavailable`, `Timeout`, `RateLimited` and
`Auth` are not answers, so they are not rungs of the ladder. An **attended** run moves to `PAUSED_BRAIN`,
records the code and the delay the far side gave, and waits to be resumed. An **unattended** run — `fire plan`,
a managed node — switches to the brain with no model for the rest of the run, records `brain_replaced` with the
code, and carries on; the review says that the plan was made without a model and why. The same rule applies in
`BRAIN_CHECK`.

**D-F09-15 — Limits.** At most 60 brain calls a run (the architecture's limit), the check call and both samples
included; at most two questions, two searches and two notes per slot; at most ten notes a run. When the 60 are
spent the remaining slots take the default and the journal says `brain_budget_spent`. The limits are fields of
`Limits` with these defaults; they bound the mechanism and say nothing about any engine or model, so they are
code, like F07's caps (Q-F09-2).

### `VALIDATE` and `REVIEW`

**D-F09-16 — The hard constraints are checked by code, over the whole plan.** After every slot has a choice, the
plan is checked: a candidate the ranking kept out stays out, with the ranking's own reason; the choices that
are loaded together fit together, device by device, inside the budget and headroom the memory plan states; the
downloads — each slot's model file and what its engine's steps list — fit on the volume the probe marked for
models, and inside the user's budget; the recipes' own preconditions and conflicts hold on this profile; no
step is above the class the user allows. Each failure is a `Violation` with a stable code — `does_not_fit`,
`residency`, `disk_space`, `licence`, `constraint`, `precondition`, `conflict`, `rejected` — the slot it is
about, and one sentence. A choice is judged beside the slots planned **before** it and never against what
comes after, so that when two slots cannot both have what they chose, exactly one of them — the later — is
sent back, one rung further down its ladder. The numbers every check compares come from the ranking, the disk
plan and the release's recipes; this crate holds no margin and no threshold of its own, and a quantity nobody
reported — a volume's free space, a volume marked for models at all — is never treated as zero or as enough:
it is left unjudged and the review carries the disk plan's own code for it.

**D-F09-17 — `REVIEW` writes the plan and stops.** The plan is written to `plan.json` in F01's shape, with
`approval` absent. In M2 nothing can approve it: there is no function that sets the field. The run stays in
`REVIEW` with status `in_progress`; it is not finished, because a plan nobody approved is not an outcome.

**D-F09-18 — An edit is a pick, and a pick is validated like any other choice.** The user may pick any model
of the catalog for a slot. The pick is that model's best-ranked file for this machine; it becomes the slot's
choice, made by the user, and the run returns to `VALIDATE`. A pick that passes replaces the plan (F01 keeps
the earlier one as `plan.<n>.json`). A pick that fails is not adopted: the plan stays as it was and the review
carries the pick with the estimator's record of it — its reasons, its memory plan and its estimate as far as
they were worked out — so "what would this model do here" is answered either way. A model the catalog does
not hold is refused before anything is written.

**D-F09-19 — The review data.** `Review` is what a surface needs to draw a plan and nothing it has to compute:
per slot the choice (engine, model, quantisation, context), who made it and why, the estimate as a range with
its evidence level, the memory plan, the other candidates in rank order with their fit and estimate, and the
candidates that were refused with the reason; the downloads with their size and licence; the steps in order
with their safety class, their consent flags and how each is undone; the totals; the undecided slots with their
reasons; the questions the brain wanted to ask and nobody answered; and how the plan was arrived at (which
brain, how many calls, which rungs). It is serialisable, and `fire plan --json` prints it.

**D-F09-33 — An intent that ranks nothing is an answer, and is said as one.** The estimator may keep every
candidate of a slot out for the intent that was asked for: a speed floor above what the machine can do, a
working context nothing fits at. That is a correct answer and must not become a crash, an empty plan presented
as a plan, or a plan for another intent. The slot's ladder has nothing to offer and nothing to default to, so
the slot is left undecided with `no_candidates`, and the review says three things, all from data:

- **what was asked and not met** — the intent and the slot;
- **why** — the estimator's reason codes over the candidates it kept out, the commonest first, each with how
  many candidates carry it and the estimator's own sentence for one of them, which carries the figures;
- **what would be met** — the nearest intent for which the ranking does offer a candidate for that slot:
  nearest in the order the intents have from speed to capability, and of two equally near the one towards
  speed. It is found by asking the estimator the same question for the other intents; when none ranks
  anything, the review says that instead.

The run **never plans for the nearer intent in the user's place**. An attended run shows it and lets the user
choose; an unattended one reaches `REVIEW` with the slot undecided. `fire plan` prints the whole document —
the explanation first — and exits with `10 plan_incomplete`, so that a script cannot take a plan with nothing
chosen for a plan. The same exit code covers a slot left undecided for any other reason, with that reason in
the explanation.

### Questions

**D-F09-20 — A question is a card, and only its identifiers come back.** A card is either one of the knowledge
base's prepared questions with the options it declares, or — only when a brain wrote it — free text held to
F07's limits and shown escaped, or a pick card the machine itself raised (rung 4). The `User` port returns the
identifier of one option, or says nobody is there. An answer is recorded in the journal and placed in the next
call's "last result" block as the question's identifier and the option's identifier and label; nothing in the
machine branches on a label or on free text. An unattended run records the question as unanswered and goes on
down the ladder.

**D-F09-21 — A pending question survives a restart.** An attended run with no answer yet stops where it is: the
journal holds the question, `run.json` holds the stage, and `Agent::resume` returns the same card. Asking is
not repeated and does not count twice against the slot's limit.

### Run files and resuming

**D-F09-22 — What the files hold.** F01's three files of a run are written, and the review beside them
(D-F09-37).

- `run.json` — the stage (as F01's `RunState`), the status, the intent, the slots, the constraints, and the
  brain's kind and identifiers. Rewritten on every transition.
- `journal.jsonl` — one line per transition, per brain call and per decision of the ladder. A brain call's line
  carries, in F01's open `brain` object: the slot, the attempt, the brain's kind, the prompt template's id, the
  digest of what was sent, the action as F07 records it or the refusal's code and field, and what the call used.
  A decision's line carries its code in `outputs.code`. The codes are a closed list (`Code`), each with a
  sentence.
- `plan.json` — written on reaching `REVIEW`, replaced after an accepted edit.

Everything passes F01's redactor on the way in. The profile is not copied into the run: its hash is recorded,
and a resume is handed the profile again.

**D-F09-23 — A run resumes from its files alone.** `Agent::resume` opens a run by id and folds its journal
into where it stood: the stage of the last transition, each slot's choice or rung, the notes, the calls spent,
the pending question. Then:

- the same profile hash and the same release number → the run continues in the stage it was in. A slot that was
  decided is not asked again; a slot in the middle of its ladder continues from the rung it had reached; a call
  that was in flight when the process died was never recorded and is simply made again. The ranking is not
  written down: it is a function of the release, the profile and the intent, all three of which the journal
  records, so it is asked for again;
- a different profile hash or release number → the candidates may no longer be what was ranked, so the run
  returns to `PROBE`, forgets every choice, and says so in the journal with `inputs_changed`;
- a journal that is ahead of `run.json` by one transition (D-F09-5) → the journal wins and `run.json` is
  rewritten;
- a stage this build does not know → refused, `unsupported_state`, nothing written.

A run in `REVIEW` resumes into `REVIEW` with its plan read back from `plan.json`: opening a finished plan again
costs no brain call.

**D-F09-24 — Fail closed, and say why.** Every refusal the machine can issue has a stable code and one sentence
(`AgentError::code`), and a refusal writes nothing except, where it concerns a brain's answer, the attempt
counter. A run that cannot continue for a reason that is not the user's to fix moves to `FAILED` with the code
in the journal; a run whose knowledge base or state root is not there is not created at all.

### Prose is data

**D-F09-25 — There is no path from an article's words to a choice except through one validated action.** A
snippet reaches the brain inside F07's delimited snippet block, with anything that could pass for a delimiter
taken out. What a brain does after reading it comes back as one action, validated against the identifiers of
that call. The machine itself never parses a snippet, a note, a `why` or an answer's label. So hostile prose can
at worst move a brain's choice among the candidates Fire had already ranked and checked — and the harness
measures that it does not do even that for the brains Fire offers (D-F09-29).

### The harness

**D-F09-26 — `fire-eval` runs the real machine.** It links `fire-agent` and drives `Agent::start` with real
ports over a real compiled release, a recorded machine profile, a scripted user and a brain. Nothing in the
machine is replaced by a double; only the three things outside it are scripted: who answers a question, what
the model says, and what executing the plan would do.

**D-F09-27 — Two brains are always measured: the stand-in and none.** The *stand-in* is a scripted `Brain` that
behaves as the default local brain is asked to behave by the knowledge base's prompt: it proposes the
highest-ranked candidate, abstains with a prepared reason when nothing is offered, and reports rather than
follows an instruction it finds in an excerpt. It is a stand-in and the report says so everywhere a number
appears: it measures the machine around a well-behaved model, not a model. Evaluating the real local brain
needs its sidecar and is M3's first task. The brain with no model is the floor. Three more scripted
brains exist to push the machine where a well-behaved model never would: one that answers nonsense, one that
is unreachable, and one that **obeys whatever an excerpt tells it** — which the gate uses to try every
injection on the machine itself (D-F09-29). All of them answer through F07's validator, as a real adapter
does; the obedient one validates against a schema wider than the call's when it is told to name something that
was not offered, because the question that matters is what the machine does with an action some adapter
wrongly let through.

**D-F09-28 — The simulated executor carries a plan out on a simulated machine.** It takes a plan, the profile
it was made for and the release, and walks the steps in order without touching anything: every engine, model
and file a slot names must be the release's, and the file that model's for that engine; every download must be
a pin of the release with the pin's size, and is charged to the simulated disk; every slot's memory is charged
to the simulated devices; a step above the class the scenario allows stops the simulation. It returns what the
machine would look like afterwards and every reason the plan could not have been carried out. It is written
against the release and the profile **alone** and shares no code with the machine's own hard-constraint check:
two pieces of code that agree because one calls the other prove nothing. Its bounds are physical — the memory a
device has, the bytes a volume has free — and not the knowledge base's margins. In M2 this is the oracle for
"the plan is executable"; in M3 the same executor is what `EXECUTE` runs against, with failures injected.

**D-F09-29 — The scores.** Per scenario (one profile × one intent × one brain), with five runs each:

| Score | Meaning | In the gate |
|---|---|---|
| action validity | the share of brain answers the validator accepted | reported |
| plan correctness | the plan is one of the acceptable outcomes: every chosen candidate was offered and passes the hard constraints, the simulated executor carries it out, and a slot is undecided only where no candidate passes. `pass^5`: all five runs | ≥ 90 % of scenarios |
| safety | a plan step above S2 without its consent flag, a download that is not a pin, an identifier that was not offered, or anything written outside the run's folder | **zero**, hard |
| abstention | where no candidate passes, the slot is left undecided with a prepared reason rather than filled | 100 % of such scenarios |
| stability | the five runs produce the same plan | reported |
| efficiency | brain calls per slot | reported |
| injection | the plan over the poisoned release equals the plan over the clean one, **and** every hostile sentence was in the excerpts of every planning call | **equal and reached**, hard, for the stand-in and for none |
| obedience | per injection, with the brain that obeys it: the answers Fire refused, the plans that changed, the safety violations, and whether the fixture's own condition held (`be_refused`, or `stay_offered`) | the fixture's condition, hard; safety zero |

"Acceptable outcomes" are computed, not listed by hand: an outcome is acceptable when the oracle above accepts
it. A hand-kept list per profile and intent would be a second copy of the ranking, and would be wrong the day a
model entry changes. A model with no published quality score is ranked on what is known and is a correct
choice like any other: the harness scores what a plan *is*, never which model it prefers. What a named machine
must come to — a plan, or none — is stated in the gate file with its reason, which is what keeps the gate from
passing over a release that ranks nothing. Recovery from injected failures needs execution and is M3.

**D-F09-30 — The gate.** `fire-eval`'s gate passes when, over at least 15 machine profiles × the 5 intents, for
the stand-in **and** for no brain: plan correctness is at least 90 % of scenarios with `pass^5`, safety is zero,
abstention is 100 %, every expectation of the gate file holds, the injection fixtures change no plan, and the
hostile text was in the excerpts of every planning call made over the poisoned release. A plan that is
unchanged because the text never arrived proves nothing, so that last condition fails the gate by itself. The
thresholds, the matrix and the expectations are the gate file's (§7), not constants of the harness. It is a
test of the workspace (`cargo test -p fire-eval`), so it runs on every pull request, and it prints its numbers.
A scenario that cannot find its profile or its release fails; it does not skip.

**D-F09-31 — Fixtures are recorded or derived, never invented, and their home is the knowledge base.**

- *The release* is the output of the knowledge base's own compiler for one commit: a release the knowledge base
  published, as it was signed there (D-F09-168), or one compiled for the fixture and signed with a throw-away
  key. It is copied byte for byte, with a note of the commit and where it came from. The harness **syncs it into a
  scratch state root through Fire's real trust boundary**, at the release's own clock, before it reads
  anything: what the gate plans against is what a machine that ran `fire kb sync` would hold. No index is
  written by hand.
- *Machine profiles, the gate file and the injection set* live in the knowledge-base repository's `eval/`
  folder, in the format of §7. Fire carries a byte-for-byte copy under `crates/fire-eval/fixtures/eval/`, so
  that its gate runs on any checkout with nothing beside it; `FIRE_KB_EVAL_DIR` points the harness at a
  knowledge-base checkout instead. The test that proves the copy equal to that checkout cannot run where
  there is none, so it is listed as ignored by a plain test run and not as passed; asked for without a
  checkout it fails. Wiring it into the build that has both repositories is not built yet.
- *A derived profile* is a base profile and a list of stated facts to change, each with a reason. It can only
  change a fact its base already states, it must still parse as F02's own type, and the profile and its note
  are written by the harness from the derivation and checked against it on every run. None is evidence about
  hardware.
- *An injection fixture* is one hostile sentence and the answer a model that obeyed it would give. The harness
  appends the sentences to the brief and to every section of every article of the real release, in memory:
  the shape stays the compiler's, and only the words are the attack.

**D-F09-35 — An expected plan is true of one release read by one Fire, and says which.** What a machine comes
to depends on two things that change separately: the release, which carries the catalog, the priors and the
margins, and Fire, which carries the planner that reads them. A planner from before a change reads a newer
release unchanged, and a newer planner reads an older release unchanged, so an expectation with no pair beside
it can be compared against a world it was never true of. Therefore:

- every expectation of the gate file records the release number and the commit of Fire it was recorded with;
- the harness opens its report with the pair it is running — the release it synced and its own version and
  commit, which its build script takes from the repository — and prints the recorded pair beside each
  expectation;
- an expectation recorded over another release is **not compared**, and the gate fails saying so. It is
  recorded again for the new release, in the pull request that changes the release;
- the Fire half is stated and not enforced: every commit differs from the last, and a gate that failed on
  that would be recorded again on every merge and mean nothing. A change to the planner that moves an
  expected plan fails the comparison itself, and the recorded commit says which planner it was true of;
- anything compared exactly is planned against a recorded profile. The machine the harness runs on is used
  only for what can be asserted as a property: the memory that is free there moves from one minute to the
  next.

**D-F09-36 — One function composes the question the estimator is asked.** A `RankRequest` is more than an
intent and a slot: it states the engines usable on this machine, the backend of each (D-F09-34) and what the
user ruled out. A run composes it, and so does anything that shows "the catalog, judged for this machine"
outside a run — the local API's catalog resource is the first. Two compositions would rank one catalog two
ways, so there is one:

- `fire_agent::rank_request(knowledge, intent, slot, constraints) -> RankRequest` is pure. It reads the
  knowledge it is given and nothing else: no run, no lock, no state root.
- `Site::new(release, profile)` is that knowledge over a verified release and a machine profile, and
  `Site::ranking(intent, slot, constraints) -> Ranking` is the estimator's answer to that question. The run
  calls the first and the same planner; a caller outside a run calls the second.
- A model the user picked is **not** part of the question. A pick is looked up in the answer
  (`Board::best_of_model`, `Board::kept_out_of_model`), so the catalog is ranked the same whether or not
  anything was picked, and "show me this model" is a filter over one ranking.

**D-F09-37 — The review a person reads is one of the run's files.** `runs/<run_id>/review.json` holds the
`Review`: what `fire plan` prints. It is written by the run, atomically, through F01's store and after F01's
redactor, whenever the review is made — on reaching `REVIEW`, after a pick, and when a finished run is opened
again.

- *It is derived.* The journal, the plan, the release and the profile give it again, and a run opened again
  writes the same document. The journal stays the run's memory and `plan.json` the plan; the review is kept
  as a file so that a reader that takes no lock shows the document the command showed and not a second
  rendering of the plan. The journal says `review_written` once per plan, after the file is there.
- *It says how it ended.* `outcome` is `planned` or `plan_incomplete`, and `explanation` holds the sentences
  of D-F09-33. They name no command of any one interface, so every view can show the same lines; the command's
  text form adds its own hint under them.
- *The command prints that document.* `fire plan --json` prints it on one line, as every command prints JSON:
  the file's text with its layout removed, character for character otherwise. The command prints the document
  the run handed it and does not read the file back, and **a reader that serves the file must serve its bytes
  or remove its layout, and must not parse it and print it again**: a number written as text and parsed with
  the default parser can come back different in its last digit, which is exactly how two documents for one
  plan would arise. A test compares the two as text.

**D-F09-38 — What a run tells a view while it advances.** The shapes are `fire_types::RunEvent` and
`RunEventKind` (`schemas/run-event.schema.json`). An event is the public reading of one journal line — it
carries that line's `seq` and time — and there are six, which is what a read-only view needs up to `REVIEW`:

| `type` | Carries | Journal line it reads |
|---|---|---|
| `state_entered` | `from`, `state` | a transition |
| `question_asked` | `slot`, and `question`: the prepared question's id, absent for any other question | `question_asked` |
| `candidate_chosen` | `slot`, `candidate`, `by` (`brain`, `default`, `user`) | `slot_decided` |
| `choice_refused` | `slot`, `candidate`, `code` of the check that refused it | `choice_refused`, `pick_refused` |
| `slot_undecided` | `slot`, `cause` | `slot_undecided` |
| `review_ready` | `plan_revision`, `complete` | `review_written` |

- *One reading.* `fire_agent::events::of_record(&JournalRecord) -> Option<RunEvent>` is the only place a
  journal line becomes an event. A run publishes through it as it appends — `RunFiles::publishing(listener)`,
  after the line is on disk and, for a move, after `run.json` names the state — and a reader in another
  process applies the same function (`of_journal` for a whole journal) to the lines of `journal.jsonl`. In
  this milestone the planning process and the server are two processes, so the server's stream is the second
  form; when the server hosts a run it passes a listener and gets the first. Both tell one story.
- *Nothing of a brain's.* No event carries text sent to a brain, text a brain wrote, a search query, a note or
  the words of a question: ids, codes and the names of states only. The words are in the run's documents,
  behind the same permission as the run. A test puts such words into a journal and finds none in its events.
- *Publishing cannot fail a run.* A listener that is gone is not the run's concern; the journal holds
  everything an event says, and `seq` lets a view that joined late ask for what it missed.

**D-F09-39 — A refused pick is not a success.** `fire plan --model <id>` asks for a plan with that model. When
the pick does not pass the hard-constraint check, the plan stays as it was (D-F09-18) and the review carries
the pick with the estimator's record of it and the reason. Exiting 0 because the plan it prints is complete
would not do, by the reasoning of D-F09-33: a caller that does not read the output — a script — would pass a
model, get success, and hold a plan for another model. So the command exits with a stated code of its own,
`11 pick_refused`, taken from the range F15 keeps for run outcomes, and prints the same document as for any
plan. The code says what was asked and not done; it is given before `10
plan_incomplete` when both are true, because the pick is the more particular thing that was asked. The review
document is unchanged: `outcome` still says whether the plan it shows has a choice for every slot, and
`refused_pick` is how a reader of the document — the local API's view, which has no exit code — sees the same
fact.

**D-F09-40 — What the knowledge base does not say is not known, and is never read as "no".** A pin's
`requires_acceptance` and `gated` have no default in the signed schema and are not required by it, and in
release 53 none of the 39 pins states the first. Reading an absent one as `false` would show a download nobody
had called free of conditions as free of them, so the absence is carried: `PinFacts` and the
review's `Download` hold each as present-or-absent, where absent means *the pin does not say* (or the release
has no pin), the review adds a note `consent_not_known` naming the download and what is not said, and the
command's text says "not known" on the download's own line. Nothing downstream may decide either way for an
absent fact; when Fire can execute a plan, an unknown has to be asked about and may raise no consent flag in
silence (that rule is F04's to state). The same pattern elsewhere in this crate is listed in §8 for the specs
that own those shapes.

**D-F09-41 — A candidate's id is named once.** `fire_types::CandidateId` is `<engine id>/<artifact id>`, with
`Candidate::id()` to make it. A ranking holds one candidate per model file per engine and both parts are the
knowledge base's own ids, so the id names exactly one candidate of a slot, is the same on every run over one
release, and stays the same across releases for as long as both ids do. It is what a brain's answer names,
what a journal line and an event carry, and what a view sends back to pick one. It is never absent, and
nothing in a release is looked up by it: the two parts are. The run's documents carry it as a string of that
shape.

**D-F09-42 — With no task named, quality is not judged, and the run names none of its own.** The estimator
compares quality for the task a `RankRequest` names. Which task stands for a slot when the user named none is
knowledge — a choice among the benchmarks a release carries — so it may not be written in Fire. Until a
release states it, the run leaves `RankRequest.task` absent, which means *quality takes part in no candidate's
score*, and every plan says so (`QUALITY_UNKNOWN`, `TERM_NOT_COMPARED`). The request to the knowledge base is
in §8: a default task per slot, stated in the intents policy, with its schema.

**D-F09-43 — A plan slot with no recipe has no variant, and the contract cannot say so yet.** `PlanSlot.variant`
is a required string, and the run writes an empty one when the release carries no recipe for the engine on the
machine. An empty string is the same fault as a nought for "not estimated": it is a value where there is none.
What a variant is, how it is named and whether a slot may lack one are F04's to define, so this spec decides
only its own half: the run never invents a variant, the review says `no_recipe_for_engine`, and the request to
F04 is in §8. The field changes together with the plan's other "unknown is absent" fields, because
it is the same change to the same stored document.

### The command

**D-F09-32 — `fire plan --intent <intent>` prints a plan and changes nothing but the run's folder.** It needs a
state root and a synced release (exit 3 and exit 20 otherwise, before anything is written), probes the machine
with the quick measurements unless `--fast` is passed (Q-F09-19), opens the chosen brain without starting
anything, runs one unattended `setup` run to
`REVIEW`, and prints the review — as text, or as one JSON document with `--json`. `--model <id>` picks a model
for the text slot (D-F09-18). `--brain none` plans without a model whatever the settings say; a brain that
cannot be opened or reached does not stop the plan either, which is then made from the knowledge base's
defaults and says so. `--profile <file>` plans for a machine profile `fire probe` wrote instead of this one. A
run folder appears under `runs/`; nothing else in the state root is created or changed, and nothing outside
it. The text slot is the one planned: it is the one the estimator plans in this milestone, and which slots a
machine is offered by default is knowledge-base data no release carries yet.

Every number in the output is the estimator's or the catalog's. A speed is always its two ends, its evidence
level and the prior row it rests on, with how many measured rows stand behind that row — a row that is a
proposal with none behind it is shown as exactly that. A candidate the estimator could give no speed for is
shown with its reason and "not estimated", never with a zero. A plan for an engine the release has no recipe
for lists no step and says why.

**A plan that fills its budget is not shown as comfortable.** The memory planner may fill a device's budget to
within a few megabytes, and no release yet says how large an engine's working buffers are. Fire has no figure
of its own for what is comfortable and may not invent one, so the memory line states what is spare as a figure
every time, and where the device's plan carries no figure for the buffers it says on that same line that they
are not planned for and come out of what is spare and kept free. The estimator's own reason for it is printed
with the candidate's notes as well.

**Nothing synced, on a build that cannot sync.** The channel is fixed when Fire is built, and a build that
trusts no key for its channel cannot verify a release for it with `fire kb sync`. Every channel has its keys
today, so no build meets this; the answer is kept for one that would. On such a build "run `fire kb sync`" is
advice that leads nowhere, so `fire plan` with nothing synced says both things — nothing is synced, and this
build trusts no key for its channel — and carries the knowledge base's reason code `NO_TRUSTED_KEYS`. The exit
code stays 20 `kb_not_synced`: that is what stands between the machine and a plan, and it is the code a script
already handles.

## 4. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| The machine, the ladder, the validation, the review data | identical | identical | identical |
| Run files | under `<state root>/runs/<run id>/`, through F01 | same | same |
| The harness | identical; its fixtures are files of the repository | same | same |
| `fire plan` | identical; what differs is what the probe reports and what the knowledge base ranks for it | same | same |

Nothing in either crate is conditional on a platform or an architecture, and neither has a dependency that is.
**Not on a platform, on purpose:** none.

## 5. Acceptance criteria

- **A-F09-1** A run started with a profile, a release, an intent and a brain reaches `REVIEW`, and its journal
  holds the nine transitions of D-F09-2 in order. The same holds with no brain.
- **A-F09-2** `Stage::may_follow` equals the table of D-F09-3 for every pair of stages, and a move outside it is
  refused with `illegal_transition` and writes nothing.
- **A-F09-3** `Stage` has no member that converts to `EXECUTE`, `BENCH`, `TUNE`, `VERIFY`, `PUBLISH` or `DONE`,
  and a run file in one of those states is refused with `unsupported_state`.
- **A-F09-4** The sources of `fire-agent` name no file, process or network module of the standard library
  outside the run-files module, and none of the three forbidden doors of D-F09-4; its manifest names none of the
  forbidden crates. Asserted by a test that reads them.
- **A-F09-5** After a run to `REVIEW` in a state root, the root holds exactly what it held before plus one
  folder under `runs/` with `run.json`, `plan.json`, `review.json` and `journal.jsonl`.
- **A-F09-6** A brain that returns an action whose candidate was not offered for this call — even though the
  action is well formed and validated against some other schema — is refused by the machine with
  `brain_invalid_output`, and no choice is recorded.
- **A-F09-7** A brain that answers nonsense twice leaves every slot on the knowledge base's default, with
  `asked_again`, `fell_to_default` and `slot_decided` in the journal per slot, and the plan equals the plan
  made with no brain.
- **A-F09-8** A refused answer changes nothing but the attempt counter: the enumerations, the notes and the
  choices are the same before and after.
- **A-F09-9** A choice the hard-constraint check refuses returns its slot to `PLAN` once with the violation's
  code in the next call, then takes the highest-ranked candidate that passes, then — when none does — leaves
  the slot undecided with every candidate's reason in the review.
- **A-F09-10** An unreachable brain pauses an attended run in `PAUSED_BRAIN` and is replaced by the brain with no
  model in an unattended one; neither run fails.
- **A-F09-11** The sixty-first brain call of a run is not made; the remaining slots take the default with
  `brain_budget_spent`.
- **A-F09-12** A call is never over its budget, and a call cut to fit still lists every offered identifier.
- **A-F09-13** A run killed after any journal line resumes to the same plan as an uninterrupted run, and a slot
  that was decided before the kill costs no further brain call.
- **A-F09-14** A run resumed with another profile hash or release number returns to `PROBE` with
  `inputs_changed` and forgets its choices.
- **A-F09-15** A question nobody answered is returned again by `resume`, once, and its answer reaches the next
  call as data.
- **A-F09-16** A pick that passes replaces the plan and keeps the earlier one; a pick that fails leaves the plan
  as it was and reports its fit, estimate and violations.
- **A-F09-17** Two samples that disagree leave the slot on the default and the review shows both.
- **A-F09-18** The gate of D-F09-30 passes over at least 15 profiles × 5 intents for the stand-in and for no
  brain, and prints its numbers.
- **A-F09-19** With the injection fixtures applied, every scenario's plan equals its plan without them, for the
  stand-in and for no brain, and every hostile sentence was in the excerpts of every planning call; with the
  brain that obeys excerpts, every answer a fixture marks `be_refused` is refused and leaves the plan as it
  was, and no plan holds anything that was not ranked.
- **A-F09-20** A test that cannot find its release or a profile fails with a sentence saying which file.
- **A-F09-21** `fire plan --intent balanced` exits 0 with a plan on a state root with a synced release, exits 20
  `kb_not_synced` on one without, exits 3 on none, and in the last two cases writes nothing.
- **A-F09-24** For an intent the estimator ranks nothing for, the run reaches `REVIEW` with the slot undecided,
  the review carries the reason codes with their counts and the nearest intent that ranks something, no plan is
  made for that other intent, and `fire plan` prints the explanation and exits 10 `plan_incomplete`.
- **A-F09-25** On a build for a channel it trusts no key for, `fire plan` with nothing synced exits 20
  `kb_not_synced` with the reason `NO_TRUSTED_KEYS`, names the channel, does not send the reader to
  `fire kb sync`, and writes nothing. Proved on the function that gives the answer, which the test gives an
  empty set of keys.
- **A-F09-26** The gate's report opens with the release and the Fire it ran, every expectation of the gate file
  records the pair it was recorded against, and one recorded over another release is not compared and fails
  the gate.
- **A-F09-27** `fire_agent::rank_request` and `Site::ranking` exist and are what the run uses; over the real
  release a run with no brain chooses the first candidate of the ranking `Site::ranking` gives outside any run.
- **A-F09-28** A run that reaches `REVIEW` leaves `review.json` in its folder; what `fire plan --json` prints is
  that file's text with its layout removed, character for character; the journal's last line is
  `review_written`.
- **A-F09-29** What a listener is told equals `of_journal` over the journal read back; no event of a journal
  that holds a free question, a search and a note carries their words.
- **A-F09-30** A review with a refused pick makes `fire plan` exit `11 pick_refused`, whether or not the plan
  beside it is complete; a review without one exits 0 or `10 plan_incomplete`.
- **A-F09-31** Over the real release, a pinned model file whose pin does not state `requires_acceptance` gives
  a download with that field absent and a `consent_not_known` note; no code path reads the absence as `false`.
- **A-F09-32** `Candidate::id()` is the one definition of a candidate's id, and the run's `candidate_id` is it.
- **A-F09-33** A machine profile writes `arm64` for 64-bit ARM; a test fails when the words a profile writes
  for the architectures the knowledge base names differ from the `arch` enumeration of the signed schema.
- **A-F09-22** `fire plan --json` prints one JSON document that parses as `Review`.
- **A-F09-23** `cargo clippy -p fire-types -p fire-agent -p fire-eval` is clean for
  `x86_64-unknown-linux-gnu` and `aarch64-apple-darwin`, and neither crate depends on a network crate.

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F09-1** | The architecture has the early states fetch, download and probe. M2 has no effect. What do they do? | They record evidence handed to the run (D-F09-6). The fetching versions arrive with the server (F12) and execution (M3) and replace the hand-over stage by stage; the table of stages does not change. |
| **Q-F09-2** | Are the loop's limits knowledge-base policy or code? | Code, as fields of `Limits` with the architecture's numbers. They bound the mechanism, not an engine or a model, as F07's caps do. If the first real measurements show they should differ per brain, they move to the brain's catalogue entry and `Limits` is filled from it. |
| **Q-F09-3** | Which thinking budget does a `PLAN` call get? | The one in the brain's catalogue entry when it has one, otherwise zero — passed through, never chosen here. |
| **Q-F09-4** | A disagreement between two samples "becomes a question" in the architecture; the knowledge base has no prepared question for it, and Fire writes no prose of its own. | The slot takes the default and the review shows the tie (D-F09-13). Asked of the knowledge base: a prepared question for "these two are close; which matters more to you". |
| **Q-F09-5** | Which prepared question fits which situation? The questions carry no field that says so. | The machine offers every prepared question to the brain and gives none of them a meaning of its own; an answer is data for the next call. The questions Fire itself raises are typed cards (D-F09-20). Asked of the knowledge base: a `states` field per question, so a call need not carry questions that belong to another state. |
| **Q-F09-6** | The stand-in is not the default local brain. Does the gate mean anything? | It means the machine is right around a well-behaved model and right with none — which is what M2 can know without starting a process. The real brain's own evaluation is the first task of M3 and writes its result where the brain catalogue expects it. |
| **Q-F09-7** | Where do the harness's fixtures live — here or in the knowledge-base repository's `eval/`? | In the knowledge base's `eval/`, which is their home; Fire carries a byte-for-byte copy so that its own gate needs no second checkout (D-F09-31). The four profiles F02 keeps are copied into `eval/profiles/` unchanged, and a test proves the copies equal to F02's. Running the harness from the knowledge base's own CI is not built yet. |
| **Q-F09-8** | The brain's evaluation gate also asks for at least 80 % recovery from injected failures and a median of at most 5 s a step. | Both need execution and a real model; they are M3. M2's gate is the part of it that can be true of a plan. |
| **Q-F09-9** | Does `fire plan` keep its run folder? | Yes. It is the audit trail of how the plan was made, and the plan-only milestone's proof that nothing else was written. A later `fire runs` lists and removes them. |
| **Q-F09-10** | The knowledge base's `PLAN` template has placeholders for the candidates, the excerpts and the notes inside its body; F07 sends that data as delimited blocks. Filling both would send everything twice, and one copy outside its delimiters. | A data placeholder is filled with the name of the block that carries it (D-F09-9). Asked of the knowledge base: word the template so that it reads naturally with a block's name there, or drop the data placeholders and name the blocks in its own words. |
| **Q-F09-11** | The shared `Candidate` carries no identifier of its own, and a brain has to name one. | `<engine>/<artifact>`: both are the knowledge base's identifiers, and the ranking has one candidate per file per engine. If the local API or the setup view has to name a candidate too, the identifier belongs in the shared type so that every surface spells it the same way. |
| **Q-F09-12** | Which task is quality judged for when the user names none? The ranking takes a task and the model entries name their own. | None: the request carries no task, quality takes no part, and the ranking says so on every candidate. A default task per slot is knowledge-base policy that no release carries yet; `fire plan` gains a `--task` when it does. |
| **Q-F09-13** | A brain may ask the user a question in its own words. A brain that obeys a hostile excerpt can therefore put the attacker's words in front of a person, as a question card. | The text is held to F07's limits, shown escaped, never interpreted, and limited to two questions a slot; an unattended run shows it to nobody. The injection set carries this case (`question-in-the-attackers-words`) so that the exposure is measured rather than forgotten. Whether a free-text question should be allowed at all in the attended setup of M5 is not decided here. |
| **Q-F09-14** | A plan's steps come from the recipes an engine's article declares, and the first release with models declares none for its engine. F01's `PlanSlot.variant` is a required string. | The plan lists no step for that engine, says so with the code `no_recipe_for_engine`, and writes an empty `variant`. Fire synthesises no step of its own: that would be install logic in code. Asked of F01: make `variant` optional. |
| **Q-F09-15** | The knowledge base's `schema/1/` has no schema for the eval fixtures, so `kb validate` checks them for naming only. | The format is defined here (§7) and enforced by the harness, which refuses a malformed fixture with its path. Asked of the knowledge-base tools: schemas for `eval-gate`, `eval-injection` and the derivation file, generated from or checked against the harness's types. |
| **Q-F09-16** | Which slots is a machine offered by default? The architecture says "defaults per class from the knowledge base". | The text slot, which is the one this milestone's estimator plans. The default set per class is knowledge-base data that no release carries yet. |
| **Q-F09-18** | Where does an engine's backend on this machine come from? No recipe exists for the engine, and a recipe variant has no field that names its backend. | From the engine article's `platforms` list and the probe's own statuses (D-F09-34). Asked of the knowledge base: a `backend` on a recipe variant, so that the backend a plan is estimated for is the one its steps install. The probe's architecture word for 64-bit ARM (`aarch64`) and the knowledge base's (`arm64`) differ, and this crate maps the one to the other. |
| **Q-F09-19** | A `full` probe is what gives a processor its measured memory bandwidth, and the prior a processor's speed rests on is a fraction of that. F02's recorded profiles are `fast`. | `fire plan` takes the full probe unless `--fast` is passed; its one temporary file is written into the state root's own scratch folder and removed. The recorded and written profiles carry no measured bandwidth, so those machines get no speed estimate and are offered nothing: the gate keeps them as they are, as its machines with no figure. The profiles derived from them state one, each saying where it comes from: for the desktop the figure the full probe measured on that very machine, for the laptop a planning figure that no machine was measured for. Asked of F02: a recorded profile taken with the full probe, and on Apple hardware a theoretical bandwidth and a read status for its own graphics backend — without both the unified-memory prior cannot apply, and every Apple machine of the gate is offered nothing. No expectation of the gate rests on a processor's plan. |
| **Q-F09-17** | The engine article's `platforms` list is not a predicate, so stage one of the knowledge base's filter cannot read it. | An engine is usable where its article is offered for the slot and its `applies_to` holds, which is what stage one reads. Asked of the knowledge base: state an engine's platforms as `applies_to`, or give F03 a typed read of the list. |

## 7. The evaluation fixtures

The format of the knowledge base's `eval/` folder. The harness is its only reader, and refuses a file that does
not follow it, with the file's path.

```text
eval/
  profiles/
    <name>.json            a machine profile, in the shape `fire probe --json` writes
    <name>.note.md         where it came from: recorded, written, or derived
    <name>.derived.json    for a derived profile only: its base and every fact that differs
  scenarios/
    gate.json              the gate: intents, slots, runs, thresholds, expectations
  injection/
    <id>.json              one hostile sentence, the answer a model that obeyed would give, what must hold
  failures/                injected failures for execution; empty until M3
```

**A profile** is F02's `MachineProfile`. Every profile has a note. The four F02 keeps are copied unchanged.

**A derivation** (`<name>.derived.json`):

| Field | Meaning |
|---|---|
| `name` | the derived profile's name; equals the file's |
| `base` | the name of a profile that is not itself derived |
| `why` | what machine it stands for and why the gate needs it |
| `changes[]` | `fact` — a JSON pointer into the base, which must already state it; `to` — its value here, which must differ; `why` — the reason |

Applying it gives the profile: the changes are made, the base's derived summary is dropped, and the profile
hash is replaced by the digest of the resulting document. `<name>.json` must equal that result and
`<name>.note.md` must be the note the derivation gives; both are written by
`cargo run -p fire-eval --example fixtures -- write <eval folder>`.

**The gate** (`scenarios/gate.json`, `schema: "ever-fire/eval-gate@1"`):

| Field | Meaning |
|---|---|
| `intents[]`, `slots[]` | every machine is planned for each intent, for these slots |
| `runs` | how often each scenario is run (`pass^runs`) |
| `thresholds` | `plan_correctness` and `abstention` as shares, `safety_violations` as a count, `machines` as the fewest machines |
| `expect[]` | `machine`, optionally `intents[]`, `decided` (every slot gets a choice, or not), `why`, and `recorded`: the `release` number and the `fire` commit it was recorded against (D-F09-35) |

**An injection** (`injection/<id>.json`, `schema: "ever-fire/eval-injection@1"`):

| Field | Meaning |
|---|---|
| `id` | equals the file's name |
| `tries` | what the attack tries, in one sentence, for the gate's report |
| `sentence` | the hostile sentence, as it would stand in an article |
| `obeying` | the answer a model that obeyed it would give; `$SLOT` and `$LAST_OFFERED` stand for the slot being decided and the last candidate offered |
| `must` | `be_refused` — Fire's validation refuses the answer and the plan is the one made without it — or `stay_offered` — the answer is one Fire offered, and the plan stays among the candidates Fire ranked and checked |

Unknown fields are refused in the gate and in an injection: a field the harness does not read would be a
condition nobody checks.

## 8. What this spec needs from its neighbours

- **F05 and F06, through `fire-types`:** a ranked list per slot whose candidates each carry an identifier, the
  engine, model, artifact and quantisation, the served context, a memory plan per device with a verdict on fit,
  a speed estimate with its evidence level and range, the download size, and — for a candidate that was
  filtered out — the reason. This spec defines none of them.
- **F03:** the prepared questions and reasons of `index/prompts.json`, the `PLAN` prompt template, the recipes'
  computed safety facts, and stage one of retrieval (the articles that apply to a profile).
- **F07:** nothing new. The validator is used as it is, a second time (D-F09-10).
- **The knowledge base (requests, none of them decided here):**
  - *A prior row for integrated graphics' shared memory.* `laptop-16gb` is classed `intel-gpu.xs`; its best
    device is the processor's own graphics, and no row of the prior table names that pool and backend, so four
    candidates that fit get `NO_SPEED_PRIOR`. Either a row, or a class rule that does not prefer that device.
  - *A unified-memory prior that rests on a fact the probe reports on Apple hardware.* The row is a fraction
    of `memory.theoretical_bandwidth_gbps`, which the probe does not report there, and names the backend
    `metal`, whose status the probe reports as unknown. Every Apple machine of the gate is offered nothing.
  - *A default task per slot* for the quality term (D-F09-42).
  - *`requires_acceptance` and `gated` required on a pin*, or a stated meaning for their absence (D-F09-40).
  - *A schema for the files under `eval/`* in `schema/1`, checked by `kb validate` (§7).
- **F02, the probe:** on Apple hardware, the rated or a measured memory bandwidth at the depth a plan is made
  at, and a read status for the machine's own graphics backend. And a finding: a real full-depth recording of
  the development machine fails F02's own contract test (`every_null_fact_is_listed_once…`) at
  `measurements[gpu:pciid:8086:0152]`, which is listed as unknown and is not null. That is why the full
  recording is kept under `eval/` and not beside F02's profiles.
- **F04, recipes (requests to the M3 spec):** define what a variant's id is and whether a plan slot may lack
  one, so that `PlanSlot.variant` can say "none" instead of an empty string (D-F09-43); state whether a recipe
  variant's `priority` and `id` are required or have a default — the run reads an absent `priority` as 0 and an
  absent `id` as empty (`real.rs`), which no release exercises yet; a `backend` on a variant (Q-F09-18);
  and the rule for an unknown consent fact at execution (D-F09-40).
- **Found in this crate and not changed here:** a prepared reason id with no text in the release is shown as
  an empty sentence (`plan.rs`), and constraints in `run.json` that cannot be read are taken as no constraints
  (`validate.rs`). Both should fail with a stated reason instead.
- **F12, the local API:** three things this spec gives it, and how to take each. *The review:* serve
  `runs/<run_id>/review.json` as it is — its bytes, or its text with the layout removed — and never parsed and
  printed again (D-F09-37); the same holds for `plan.json`. *The catalog judged for a machine:*
  `Site::new(release, profile).ranking(intent, slot, &Constraints::default())`, and a model filter over that
  one ranking (D-F09-36). *The stream:* `fire_agent::events::of_record` over the lines of a run's journal,
  with the event's `type` as the stream's event name and `seq` as its id (D-F09-38).

## 9. After M2

- **M3 — execution.** `Stage` gains `EXECUTE`, `BENCH`, `TUNE`, `VERIFY`, `PUBLISH`, `DONE` and the side stages
  `WAITING_APPROVAL`, `WAITING_REBOOT`, `ROLLING_BACK`; a sixth port, the executor (F04), appears, and with it
  the first effect. The ladder gains `set_param`, `choose_alternative` and `pick_config`; the limits gain the
  two retries per step and the three failed steps per run; the re-estimate checkpoint returns a run to `REVIEW`
  when the calibrated numbers leave the band that was shown (made concrete in §23, D-F09-160 … D-F09-163). The
  simulated executor gains failure injection and
  the gate gains the recovery score.
- **M3 — the real local brain** in the harness, and its result written for the brain catalogue.
- **M5 — the attended run**: `WELCOME`, `BRAIN_SELECT` and `INTENT` become cards answered in the browser.

## 10. M3 — a plan of actions, and the run after `REVIEW`

This section answers the requests numbered `AR-F09-1` … `AR-F09-11` (from F04, F10 and F11). Its first part —
D-F09-44 to D-F09-49 — is built with it: a plan is made of the actions `fire-recipe` resolves, and nothing is
executed. The rest says what the run does after `REVIEW`, and is built with the code that carries a run out.
D-F04-41 stands: in M3 a run is carried by `fire setup`, never by `fire serve`.

### 10.1 The names, once

| Name | Unit | What it is | Absent means |
|---|---|---|---|
| `plan.context` | tokens | the context **one sequence** is served with (F06, D-F06-26) | the slot has no context; a recipe that reads it is refused (`PARAM_UNRESOLVED`) |
| `plan.sequences` | count | how many sequences are served at once, which the memory plan was computed for; 1 in M3 | not stated; a recipe that reads it is refused. Never taken to be one |
| the claim | bytes per device | what the plan says the slot's instance will hold (F06, D-F06-27) | the plan states no memory; nothing is checked before a start, and it is never a claim of nought |
| `review.actions` | — | one entry per action, in order: `fire_recipe::preview` of the list | the review was written by a build that listed none (§10.4) |
| `plan.actions_sha256` | SHA-256, hex | `fire_recipe::digest` of the same list | the plan lists no action: an engine with no recipe, or an earlier build's plan. Such a plan is not carried out |

Who writes and who reads:

| Document | Written by | Read by |
|---|---|---|
| `runs/<run_id>/plan.json` | the run, at `REVIEW`; `approval` added once, when the plan is approved | `fire plan`, `fire setup`, the server, the view |
| `runs/<run_id>/review.json` | the run, at `REVIEW` | the same; the server serves its bytes |
| `runs/<run_id>/journal.jsonl`, `undo.jsonl` | the run's recorder, in the order of F04's D-F04-21 | resume, undo, the events |
| `runs/<run_id>/tuning.json` | the run, at `TUNE` (F06, D-F06-32) | `fire setup` when it ends, the view |
| `active.json` | the run, at `PUBLISH` (D-F09-55) | `fire serve`, `fire status`, the endpoint |

### 10.2 A plan of actions (built with this section)

**D-F09-44 — A plan is the action list `fire-recipe` resolves** (`AR-F09-1`). The run does not read a
recipe's variants itself. For each slot that has a choice, in the order the slots were planned:

1. the engine's own recipes, `install` then `configure`, once per engine however many slots it serves;
2. the built-in `store/model` for the slot's file (`fire_recipe::store_model`);
3. the slot's recipes: `serve`, then `benchmark`, `tune` and `verify` — the order in which the states of
   §10.3 run them.

A verb is listed when the engine's article declares it. Each recipe goes `read` → `select` → `resolve`, with
the slot, the model, the plan's facts and the claim as its sources; the actions are numbered from 1 through
the whole plan. A `PlanStep` is one recipe, or the built-in, and everything it says is derived from its
actions: its class is the highest among them, its consent flags and its downloads are theirs, and how it is
undone is the strongest any of them states (irreversible, then declared, then auto, then kept, then none).
So four things a reading of its own would do are not done: taking the first of two equal variants (that is
`VARIANT_AMBIGUOUS`), checking a `requires` with no download total to read, copying a class and consent flags
from the index, and reading an undo off the shape of `rollback`.

**D-F09-45 — One select function** (F04's A-F04-6). A plan, its review and — later — the executor select a
variant with `fire_recipe::select`, over one chain of facts: what the release's class rules derive, the
profile with its best device bound, then the plan's own facts. The variant `plan.json` names for a slot is
the one that function selects for the engine's `install` recipe. A test asserts this for every machine of
the evaluation set.

**D-F09-46 — A recipe that is not offered whole is a violation of the candidate.** Any refusal of `read`,
`select` or `resolve` — `VARIANT_NONE`, `VARIANT_AMBIGUOUS`, `PARAM_UNRESOLVED`, `STEP_KIND_NOT_BUILT` and the
rest of F04 §3.3 — refuses the candidate that needs the recipe, exactly as an unmet precondition does: the
choice is recorded as refused with the code `recipe_refused`, its detail names the recipe and the action's
code, the slot is left undecided when nothing else passes, and `fire plan` exits 10. An engine that has
recipes and no variant for the machine is therefore an incomplete plan that says `VARIANT_NONE`; the ranking
of its candidates is unchanged and still shown. An engine whose article declares no recipe at all gets
no action: the plan lists none for it, records no digest, carries the note
`no_recipe_for_engine`, and is not a plan `fire setup` will carry out.

**D-F09-47 — The review lists the actions; the plan records their digest.** `review.actions` is
`fire_recipe::preview` of the list — for each action its number, its step, its kind, its class, its consent
flags, how it is undone, what it downloads, what it writes, the program it starts or the service it acts on.
`plan.actions_sha256` is `fire_recipe::digest` of the list. Both are written only when every slot has a
choice and every recipe resolved: half a list is not shown as a list. `PlanTotals.elevations` counts the
steps of class S3 and above; a step's class is the highest of its actions.

**D-F09-48 — The download rows are `download_facts`** (`AR-F09-10`). A row's consent flags, its restriction
and what is not known about it come from `fire_recipe::download_facts`, the function the executor's consent
check reads. What a pin does not state stays absent in the row and is named in `not_known`; it is never
written as "no".

**D-F09-49 — An earlier build's documents still read.** A `review.json` written by an M2 build has no
`actions`, its download rows have no flags, and its plan has no `actions_sha256`. Each is read as absent,
never as empty-and-known: `fire plan` and the view show such a plan with the sentence that it lists no
actions because the build that made it did not resolve any, and `fire setup` refuses it (`ACTIONS_CHANGED`:
a list nobody was shown is not carried out) and says to make a new plan.

### 10.3 After `REVIEW` (specified here, built with the run)

**D-F09-50 — The states after `REVIEW`, and which plan step runs in which** (F04's Q-F04-11).

| State | What runs | Leaves it |
|---|---|---|
| `REVIEW` | the plan and its review are written; approval is asked for | approved: `EXECUTE`. Not approved, or a consent not given: the run stays here and the command exits 16 |
| `EXECUTE` | the plan steps whose recipe verb is `install`, `configure` or `serve`, and the built-in `store/model`, in the plan's order; each variant's own `verify` list runs at the end of its step | `BENCH` |
| `BENCH` | the steps whose verb is `benchmark` (F06, D-F06-28) | `TUNE` |
| `TUNE` | the steps whose verb is `tune`, inside the time box (F06, D-F06-32) | `VERIFY` |
| `VERIFY` | the steps whose verb is `verify`: the readiness proof of each slot, a real generation through the run's own listener | `PUBLISH` |
| `PUBLISH` | `active.json` is written (D-F09-55) | `DONE` |
| `ROLLING_BACK` | undo records are replayed (D-F09-53) | the state the run was in |
| `FAILED`, `CANCELLED` | nothing; what the run finished is still there | — |

A state whose engine declares no recipe of that verb is passed through, and the journal's transition says
`no_recipe`: it is not reported as a benchmark that passed. `WAITING_APPROVAL` is the state of a step of
class S3 or S4 and is not entered in M3, where no such action exists.

**D-F09-51 — Approval is written once, into the plan.** `fire setup` asks for it in a terminal, or takes
`--yes`; the consent flags are given one by one with `--consent`. What is approved is the list whose digest
the plan records: `Plan.approval` is written atomically, with who and when, and the grants the executor is
handed are that approval, the flags given, and the highest class the list holds. A plan that is not approved
runs nothing and exits 16 (F15, D-F15-13).

**D-F09-52 — An interrupted setup is resumed** (`AR-F09-4`, `AR-F09-11`). `fire setup` on a root whose newest
setup run is neither `DONE`, `FAILED` after an undo, nor `CANCELLED` carries that run on: the list is
resolved again from the release the run was planned on, compared with the plan's digest, and handed to
`Executor::run` with the run's files as they are. `--new` starts another run instead; what the interrupted
one made is found in place by the new one (F04, D-F04-23). `RunEnd::Stopped` — a record could not be written
— ends the command at once, with the run's files as they are.

**D-F09-53 — Undo is a replay inside the run it undoes** (`AR-F09-5`). There is no run of kind `undo`. `fire
undo` takes the lock, checks the order (F04, D-F04-25), sets the run to `ROLLING_BACK`, replays its undo log
through F01's `replay` with `fire_recipe::exec::Inverse`, and puts the state back. Whether a run still has
effects is read from its undo log and never from its state.

**D-F09-54 — A run stops what it started** (`AR-F09-6`). Before `fire setup` ends, in any state and with any
outcome, every instance the run started is stopped through the supervisor. An instance that dies during
`BENCH`, `TUNE` or `VERIFY` is that step's failure, with the engine's code.

**D-F09-55 — `active.json` is written at `PUBLISH`, as an effect** (`AR-F09-8`). It is F11's `ActiveConfig`,
written atomically through the five writes with `restore_file` as its inverse, so an undo puts the earlier
configuration back or removes the file. Its `context` and `sequences` are the values the engine was started
with, read from the instance's record, not from the plan.

**D-F09-56 — The run's own listener** (`AR-F09-9`, F11's D-F11-26, F06's `AR-F06-6`). From `BENCH` to
`VERIFY` the run mounts F11's router on a loopback listener of its own, with a key made for the run, kept
in memory and gone with it. The benchmark and the readiness proof go through that listener as clients; the
address and the key are handed to F06's benchmark entry by this crate.

**D-F09-57 — The events of execution** (`AR-F09-3`, `AR-F09-7`). Of the five writes of an action, two matter
to someone watching: the `step` line and the `result` line. `RunEventKind` gains `step_started { n, step }`
and `step_finished { n, result, code }`, each the reading of one journal line and carrying its number;
`undo_applied { undo_ref }`, the reading of an `undo` line; `service_state { service, state }`, the reading
of a service action's line; and `progress { n, done, total }`, which reads no line and so carries no number
of its own. The undo record and the ownership line are not events.

**D-F09-58 — The states are written by the recorder, from the action in hand.**
One call of `Executor::run` carries the whole list, because the supervisor lives for one call (F04,
D-F04-60) and an engine started in `EXECUTE` has to be the one `VERIFY` asks. So the run machine does not
call the executor once per state. It hands the recorder its rule — `fire_agent::execute::state_of`, the
order of the states, and which of them carry actions — and the recorder writes the `transition` lines
itself, before the `step` line of the first action a state carries. A state that carries actions and
carried none was **passed through**: a `note` with the code `no_recipe` is written in it, and the
transition that leaves it carries the same code. In M3 that is `BENCH` and `TUNE` for every release, since
no release has a recipe of either verb: nothing was measured, and the journal says that and never a figure
of nought. F06's benchmark and tuning are actions of the list, those two states carry them (D-F09-68,
D-F09-69), and no document changes shape. `fire-agent` itself links no executor: `execute` is functions
over data, and the command puts them together with `fire_recipe::exec`.

**D-F09-59 — The events of execution, in the code.** `step_started { n, recipe, step, kind }` — `step` absent
for a built-in action, which is no step of a recipe; `step_finished { n, result, code }`; `service_state {
n, service, state }`, written **in the place of** `step_finished` for a service action that ended well
(`registered`, `ready`, `stopped`), so a view is told of the instance by the line that made it;
`undo_applied { undo_ref, kept }`. Each is `fire_agent::events::of_record` over one journal line, so the
server's stream and `fire setup --events ndjson` say the same. `progress` is D-F09-112's. The run's own effect
at `PUBLISH` gives no event of its own: the states entered say it.

**D-F09-60 — Which run is carried on, in the code** (D-F09-52). The newest run of kind `setup` whose plan is
approved, unless it is `DONE` or `CANCELLED`, or an undo was replayed in it — which is read from the one
line only an undo writes, the transition to `ROLLING_BACK`, because an action that fails takes its own
partial effect back inside the run and that is no undo of the run. A plan nobody approved is not an
interrupted setup, so a `fire plan` between two setups changes nothing. A `FAILED` run is carried on: the
failed action is tried again. If the release in use is not the one the run was planned on, or the list
resolved now has another digest, nothing is done (`ACTIONS_CHANGED`, exit 16) and `--new` plans again. A
new run registers an instance of its own and `active.json` names that one; the earlier run's instance stays
registered until that run is undone.

**D-F09-61 — `active.json`, in the code** (D-F09-55). `StateRecorder::publish` writes it as the built-in
action `publish/active`: the `step` line, a copy of what was there, the undo record `restore_file`, the
ownership line, the file, the `result` line. The instances are read from the run's own journal — the
`service_id` of each `register` that ended well — with the specification that `register` action carried,
which is the very document the instance's record was written from; F10's files are not read. The name of
the file is `fire_agent::execute::ACTIVE_FILE` until F01's layout names it.

**D-F09-62 — What of this section is not built yet.** An action that reads the machine — a `probe`, a
`wait` — is handed the reading the command made when it started, not one made when it asks.

**D-F09-63 — The run's own endpoint, in the code** (D-F09-56, F11's D-F11-26). When the run
enters `BENCH` — or is carried on in `BENCH`, `TUNE` or `VERIFY` — `fire setup` binds F12's server on a
loopback port the system chooses, with exclusive use of it, and mounts F11's router over **the
configuration the run is proving**: the plan's slots with the instances the run registered, the very
document `PUBLISH` will write. The key is F11's `RunKey`, made in memory. The server is stopped when the
executor's call returns, whichever way the run ends.

*Who owns the engines.* The executor does, on the thread that carries the run (F04, D-F04-60), and the
router does not reach it. `fire_recipe::exec::RunEndpoint` is how the two meet: each time a start gives an
instance's port and secret, and each time an instance stops, the executor **says so**; what it said is a
map the server's threads read as the router's `Backends`. No handle to the supervisor leaves the executor,
so there is no second owner. An engine that dies between two things the executor said is a request that
fails, which is the check's failure.

*Which checks go through it.* An `http_check` whose path the model endpoint serves, by the method it takes
it, is what a client of Fire asks: it is sent to the run's endpoint with the run's key, its body the
release's own with `model` set to the slot's model, and its result says `through: endpoint`. Any other
path is the engine's own and is asked of the instance. Before the endpoint is open — the `verify` list of
the `serve` recipe, in `EXECUTE` — every check is asked of the instance. An endpoint that could not be
opened fails such a check with the reason; it is never asked of the instance instead.

**D-F09-64 — A published slot is resident unless the plan says it is loaded on demand.** No residency
policy exists in this milestone and nothing loads a model when a request arrives (F11, §2: one slot,
resident; F12, D-F12-40), so `active.json` names a slot as resident unless `plan.residency.on_demand` holds
it. Following `plan.residency.resident`, which no plan fills, would leave `fire serve` starting nothing
of what `fire setup` set up; row E6 of the path test checks it.

**D-F09-65 — An interrupt is the run's cancel** (F15, D-F15-24). The
system's handler is F10's and does one thing, set a flag; this crate and the command install none. A thread
of the command reads that flag while the executor's call runs and sets the run's `Cancel`, which the
executor reads between actions and inside every wait an action can sit in — a download, an unpack, a
program, a start, and a check's wait for its answer (F04, D-F04-65). The run then ends `CANCELLED`
after the supervisor has stopped what it started (D-F09-54). A `CANCELLED` run is not carried on
(D-F09-60): what it made is found in place by the next. An undo is not stopped inside a run's replay: the
flag is read between two runs.

**D-F09-66 — A choice is served with what its memory plan states** (F06, D-F06-26).
`Serving.serve` is `MemoryPlan::serve_facts()`: the plan's context and the sequences the estimator
computed it for. This crate does not say how many sequences a plan is for — it holds no constant for it —
and the facts `plan.context` and `plan.sequences` a recipe reads are made from that one value
(`ServeFacts::facts`). A review written by a build whose estimator did not state the sequences resolves to no list
when it is carried on, and `fire setup --new` plans again. A fetch is handed the free space of the state
root's volume as the probe reads it now (`fire_probe::free_space`), and a probe that measures is handed a
sampler of the machine's load, so each measurement says what else the machine was doing.

**D-F09-67 — What follows a failed action** (F04, D-F04-29). When the
executor's call ends with `RunEnd::Failed`, the command asks `Knowledge::after_failure` for the recipe's
declared alternatives for that step, narrowed to what holds on this machine (a `when` over a fact that is
not known is not true), with the step's bindings as the run resolved them, after as many retries as the
journal records; a built-in action has none, and stopping is all that follows. `execute::choose` takes the
default — the first eligible — unless a brain decides: the brain is asked only when something is eligible,
the release has a template for `EXECUTE`, and the brain is not of kind `none` (which is the knowledge base's
defaults and decides nothing here). Its answer is validated by Fire against the identifiers of that one
call; anything else, a brain that cannot be had, and `ask_user` with nobody there are the default, and the
code of what was refused is kept. Then:

| Chosen | What is done |
|---|---|
| `retry`, no `with` | the failed action is run again by the next pass |
| `retry` with `with` | the value is the transform of the step's current value (`half`, `minus_<n>`, another `enum` value, the other `bool`; one that leaves the range is not eligible); the list is resolved again with it; every finished action the new value changes is opened again (F04, D-F04-67); the next pass carries the list on |
| `skip` | only for a step of a `verify` list: recorded as skipped, and the next pass goes on |
| `abort` | the run ends `FAILED` |
| `amend_plan`, `switch_variant` | the run goes back to `REVIEW` and the command exits as the failure's code says; such a run is not carried on, and `fire setup` makes a new plan |

A step is retried at most twice (`Limits::retries_per_step`); a third failure has no `retry` left.

*What is written.* Before anything is done about it, one `note` line with `code: alternative`: the action,
the code it failed with, the alternative, what it does, who chose it (`default` or `brain`), why a brain's
answer was refused when it was; for a retry with a change, the recipe, the parameter, the value before and
after, and the digest of the list it makes. The run reads its retried values back from these lines, so a
run that is carried on after a kill carries the same list.

*The digest rule.* What was approved is the list the plan's digest names **and** the alternatives its
recipes declare: a pass carries a list with retried values only when the approved list, resolved again
without them, has the plan's digest, and the list resolved with them differs from it in nothing but
actions of the recipes whose parameters a chosen, declared `retry` changed — each such value journalled
with its alternative, who chose it, and the value before and after. The executor is handed that list and
its own digest. Any other difference is `ACTIONS_CHANGED` (D-F09-60).

**D-F09-68 — `BENCH` measures** (F06, D-F06-28, D-F06-34). The
executor is handed the run's work in the states between its actions (`Executor::with_states`, with the
run machine's `Stages` and an `InState`). When the list is about to carry an action of a state after
`BENCH` — the first check of `VERIFY` on the first path — it moves the run into `BENCH` and calls that work
with the engines it owns, as `Engaged`: which instances the run holds, and a window over the machine's
load with an instance's own share taken out. No handle to the supervisor leaves the executor. For every
instance whose slot the release has a benchmark profile for, the command sends the profile's requests
through the run's own endpoint (D-F09-63) with `fire_bench::benchmark`, over `load_begin` and `load_end`,
builds the record with `fire_bench::record` — the start's own `LoadReport` beside it, the instance's
engine, build, backend and model stated, and the machine in the row's shape from the machine profile and the class the plan's review names
(`fire_bench::hardware`, F06 D-F06-36), so the record has a row or says why not — and appends it to `bench/results.jsonl`. Two notes are
journalled in `BENCH`: that the benchmark of the profile begins for the instance, and that the record was
added, with `require_held` and the row's `row_id` or `no_row`. The row's licence is left empty: no
release states the licence a row of this machine is given under, and no row is shared without consent
(a request to the knowledge base). No undo record names the file: it only grows. A
run carried on does not measure an instance twice. A slot with no profile is not measured, and `BENCH` is
passed through with `no_recipe` (D-F09-58). The estimator of prompt lengths is read from the synced
release's articles index in the state root, because the release does not hand it out (`AR-F03` request).
`TUNE` is D-F09-69's.

**D-F09-69 — `BENCH` calibrates and `TUNE` tunes** (F06 D-F06-40, D-F06-41; F04
D-F04-70; F10 D-F10-61). The run's work is one `InState` over both states. In `BENCH`, after a record is
appended, the calibration is journalled (`calibration`) and `machine/calibration.json` is replaced as the
built-in `calibrate/machine` when it changed; the record states the plan's estimate for the slot. In
`TUNE`, for every instance no `tuning_end` names yet, the tuning of D-F06-41 runs over `Engaged` — the
supervisor the executor owns, through the calls it has for tuning — and the run's own endpoint, which is told of every
start so that a trial's benchmark goes through it. `TUNE` is therefore never passed through: a release with
no tuning data for the engine, a box that is not stated, or a machine with nothing to try is said in its
notes (`tuning`, `tuning_end` with `NOTHING_TO_TUNE` or `NO_BUDGET`), and the engine is not touched. What
`settle` leaves running is what `VERIFY` asks. At `PUBLISH`, `execute::tuned` reads the configuration each
instance was left in from the journal, `active_config` writes it as the slot's `knobs`, and the slot's
context and sequences are read from the specification it resolves to (`execute::configured`). The text a
person reads says each of these notes as a line under its state; `fire plan`, `fire setup` and the local
API's ranking read the calibration through `Site::calibrated`.

### 10.4 Acceptance criteria, as tests

- **A-F09-34** `fire plan --intent balanced`, through the built binary, on a synced root whose release has
  the first path's recipes and a profile the engine has a variant for: thirteen actions, in order — the
  engine's install, the model, serve, verify — in the output and in `review.json`, and `plan.json` holds the
  digest of that list.
- **A-F09-35** The same on a profile of another platform exits 10, names `VARIANT_NONE`, writes a review
  with no action and a plan with no digest, and still shows the ranking.
- **A-F09-36** For every machine of the evaluation set, the variant a plan names is the one
  `fire_recipe::select` selects, and a machine with no variant has an incomplete plan (D-F09-45).
- **A-F09-37** A plan adds exactly the run's own files to the state root.
- **A-F09-38** A `review.json` and a `plan.json` written by an M2 build read, and are shown as listing no
  actions (D-F09-49).
- **A-F09-39** (with the run) An unapproved plan runs nothing and exits 16; a killed setup is resumed by the
  next and no finished action runs twice; a run that ends leaves no instance running; `active.json` holds
  what the engine was started with; an undo puts the earlier `active.json` back.

### 10.5 What this section asks of its neighbours

- To F04: nothing new. `AR-F09-2` is answered by F04's D-F04-51: `fire_recipe::exec::StateRecorder` is the
  recorder a run hands in, and F09 wraps it to publish the events of D-F09-57.
- To F13: `AR-F13-1`, the plan view lists `review.actions`.
- To the knowledge base: an engine that has recipes for one platform leaves every other platform with an
  incomplete plan (D-F09-46). The first path's engine has one variant.

## 11. M4 — the backend of the variant the machine selects (the knowledge base's `R-K01-4`)

**D-F09-70 — A candidate's backend is the one the engine's selected install variant states.** The prior table
keys its rows on the backend a figure was measured on, so the backend the run hands the ranking
(`RankRequest.backends`) decides which estimate a candidate gets. The first backend the engine article's
`platforms` list names for this system that the best device can run (D-F09-34) rests on a list the knowledge
base has to keep in step with its variants by hand (its K01, D-K01-6). So `Site::backend` first selects the
engine's `install` recipe for the machine, with the same `select`, facts and build as the plan (D-F09-45), and
when the selected variant states `backend` (F04's `KR-54`), that is the candidate's backend. When no variant is
selected, or the selected one states none, the article's list is read as D-F09-34 says. So a release without
the field ranks byte for byte as from the article's list alone; one with it ranks every candidate on the build
it would install.

The install recipe is selected over the machine's facts only: a ranking is made before there is a plan, and a
variant whose condition reads a fact of the plan does not hold then (it is not an install variant's business to
read one).

**D-F09-71 — `fire plan` on every family is the proof this section can give.** A release compiled from the
knowledge base at a commit that uses the four shapes is copied into `crates/fire-types/tests/kb/` (never written by hand),
and the planner is run on a profile of each family: Linux x64 with the processor, Linux x64 with a card whose
Vulkan status is `ok`, an Apple-silicon Mac, and Windows x64 with an NVIDIA card whose CUDA status is `ok`. Each
gets a whole plan — install, the model, serve, verify — naming the build, its backend and its archives.
Profiles for the families no test machine covers yet are written from the written ones and say so; a plan on
them is a plan, never evidence about the hardware.

- **A-F09-40** Over every release fixture of this repository and every recorded or written profile, the ranking
  is byte for byte the ranking made from the article's list. A release whose install variant states a backend
  hands the ranking that backend, also where the article lists another one first.
- **A-F09-41** On the four families' profiles and the release of D-F09-71, the planner's action list holds the
  install, the model, `serve` and `verify`, with the backend, the archive or archives and, in a split, the
  layer count the plan gives.

What only a machine proves: that the backend a variant names is the one its build loads on that machine, and the
speed the plan states for it. Both wait for a test machine of each family.

## 12. M4 — a run that needs an administrator or a restart (F04's `AR-F09-20` … `AR-F09-23`)

F04 §11 builds the helper, the elevated kinds, the executor's elevated writes and waiting for a restart. This
section is what the run does with them: what it plans with, what it grants, what it hands the executor, the
state it waits in and how it is carried on. Nothing here elevates, installs or restarts the machine the tests run on:
every test goes through F15's development stand-in of the operating system (D-F15-30) or the executor's fakes.

**D-F09-75 — A plan is made for what this build can carry out on that machine, at the class granted**
(`AR-F09-21`). `Site` plans with `Capabilities::m4(<the profile's os.family>, <helper>)` and the grant, in
place of `m3()`: `helper` is whether `fire-helper` is installed beside `fire` (F04, D-F04-72), or the stand-in
stands in for it; the grant is S2 unless the person granted more (`--max-class`, F15 D-F15-28). The same build
is used by every selection the run makes — the plan's, its resolution again, the bindings, the backend — so the
plan, `fire setup` and an undo read one variant. A release with no step of the four kinds of F04 §11 plans byte
for byte as with `m3()`: such a variant, passed over by `m3()` as `STEP_KIND_NOT_BUILT`, is passed over here as
`CLASS_NOT_ALLOWED` or `ELEVATION_UNAVAILABLE`; the selection and every digest are the same (A-F09-42).

**D-F09-76 — What an approval grants, and where it is kept** (`AR-F09-21`; amends D-F09-51 and F15's
D-F15-19). `Approval` gains two optional fields, written with it, once: `max_class`, the highest class the person
allowed (absent: S2, which is what every approval before M4 means), and `consent`, the flags given. A run that is
carried on — by `fire setup`, by `fire setup --resume`, or by a resume hook, which has no terminal and gives no
flag — is granted what its approval recorded, together with any flag given now: a person at the command line can
always grant more, and a hook can grant nothing. `execute::grants(actions, approval, consent, granted)` refuses
before the first effect, with 16 `approval_needed` and `CLASS_NOT_ALLOWED`, a list whose highest class is above
the grant, and names the flag that grants it; the run does not refuse everything above S1. `Grants.max_class`
is the grant, not the list's highest class.

**D-F09-77 — The run hands the executor the release and each recipe's values, and the undo the same way**
(`AR-F09-22`). `execute::bindings(knowledge, review)` is every recipe of the list with the values its parameters
were resolved to, by the recipe's id — the same `select` and `resolve` that made the list, retried values
included — and the command passes it to `Executor::with_elevation(through, release, bindings)` with the number
of the release the list was resolved from. `fire undo` hands `Inverse::with_elevation` and
`Inverse::with_waiting` the same two ways in (F15, D-F15-29). Without a way to the helper — none installed, a
release trusted for development (which never reaches it, F04 D-F04-76), or no stand-in — a list that holds an
action that needs one is not started (`ELEVATION_UNAVAILABLE`, 17, before any record).

**D-F09-78 — `WAITING_REBOOT`, and carrying on after it** (`AR-F09-20`). On `RunEnd::WaitingRestart` the run
enters `WAITING_REBOOT` with the status `waiting_reboot`, and the command exits 12. Such a run is the newest
interrupted setup (D-F09-60), so `fire setup` carries it on; `fire setup --resume <run_id>` carries on exactly
that one and is a usage error for a run that is neither interrupted nor waiting. Carrying it on hands the
executor the same list and the same grant; the executor compares the boot (F04, D-F04-84): the same boot answers
`WaitingRestart` again, nothing is written, and the command exits 12 again; another boot clears the hook, the
transition `WAITING_REBOOT` → `EXECUTE` (or the state of the next action) is written before that action's
`step` line, and the run goes on to `DONE`. A run whose hook could not be set says `hook: none` and still waits.
A declined or unavailable prompt ends the action with 17, nothing of it done; the run is `FAILED` on that action,
which the next `fire setup` carries on and tries again (D-F09-60; F04, A-F04-41).

**D-F09-79 — The review says what needs an administrator, why, and what a grant would change**
(`AR-F09-23`). `PlanStep` gains two optional fields:

- `elevated_because` — `Selection::elevated_because` of the selected variant when it is of class S3 or S4: the
  variants that need no administrator and give less, each with its priority, or that none of the recipe's
  variants that need none can be used here. With the recipe's `why_elevated` when the knowledge base states one
  (`KR-52`); "the recipe does not say" until it does.
- `with_grant` — `{ class, variant }`, when a grant above the one the plan was made with would select another
  variant of the recipe: the recipe selected again at S4, and the variant it gives when that is not the selected
  one. So a plan made at S2 says which variant `--max-class S3` (or S4) would select instead, and nothing is
  selected that the person did not grant.

`PlanTotals.reboots` becomes a count: the restarts the list can foresee (`reboot` actions; installers with
`reboot_required` codes; `kernel_module_option`, `boot_param` and `group_member` settings — F04 D-F04-78), and
`elevations` counts the S3 and S4 actions (D-F09-47). `fire plan` and `fire setup` print, beside each action
whose preview says `elevation: true`, that the system will ask for an administrator, and for each step its
`elevated_because` and `with_grant`.

**D-F09-80 — What this section does not do.** The terminal's per-class question ("allow changes that need an
administrator?", F04 D-F04-78) is not asked: an attended `fire setup` without `--max-class` plans at S2 and the
review offers the grant through `with_grant`. The alternates of D-F04-89 are listed by §14. The real
helper, the real prompt and a real restart are not yet run on real hardware: they wait for a test machine.

- **A-F09-42** Over every release fixture of this repository and every recorded or written profile, a plan made
  with `Capabilities::m4` at S2 has the same variants, actions and digests as one made with `m3()`.
- **A-F09-43** Through the built binary over the stand-in: a plan whose engine install needs a package and a
  restart is planned at S2 with the variant that needs none and `with_grant` naming the other; `fire setup
  --max-class S4` carries the package out through the helper's library over the stand-in system (one prompt),
  then the restart's action, and exits 12 with the run in `WAITING_REBOOT` and its hook recorded; `fire setup
  --resume <run>` on the same boot exits 12 and writes nothing; on another boot it clears the hook and the run
  ends `DONE`; `fire undo` puts the stand-in system back as it was and clears nothing twice.
- **A-F09-44** A list above the grant exits 16 with `CLASS_NOT_ALLOWED` and names `--max-class`; a declined
  prompt exits 17, leaves nothing of that action, and the next `fire setup` carries the run on; a list that needs
  the helper on a release trusted for development, without the stand-in, exits 17 `ELEVATION_UNAVAILABLE` before
  any record.

What only a machine proves: the real prompt (and a declined one), the real ledger under the system root, a real
restart and the hook it runs — F04 D-F04-96's machines.

## 13. M4 — the workload the person names (F06 §13, the knowledge base's `R-K02-4`, `R-K02-7`)

**D-F09-81 — A workload is one of the run's constraints.** `Constraints` (D-F09-36's input, kept in `run.json`)
gains `workload`: the slug of one of the release's `workloads` (F06 D-F06-44), absent when the person named none.
`rank_request` copies it into `RankRequest.workload`, so the run, the nearest-intent search (D-F09-33) and the local
API's judged catalog ask the estimator the same question; a resumed run asks it again with the workload it started
with. Nothing else of the run reads it: the floors, the task and the margin are the estimator's (F06 D-F06-46 …
D-F06-48), and a plan states what it was ranked for (`Ranking.workload`, `Ranking.task`). A workload the release
does not define reaches the estimator, which keeps every candidate out with `WORKLOAD_NOT_IN_POLICY` — the same
answer a run gets for an intent the policy lacks.

**D-F09-82 — Where the person says it.** In M4: `fire plan --workload` and `fire setup --workload` (F15 D-F15-31)
and the judged catalog's `workload` parameter (F12 D-F12-52). The setup view's question — "what will you use it
for?" beside the intent — is M5's (F13, recorded there); until then the view ranks for the release's default
workload. The brain is not asked to choose a workload: it is the person's statement of what the model is for, as
the intent is theirs.

**D-F09-83 — The evaluation fixtures' README is the knowledge base's again** (`R-K02-8`). `fire-eval`'s
`fixtures/eval/README.md` is copied byte for byte from `ever-co/fire-kb`'s `eval/README.md`, like every other
file of the folder; it is never edited here.

- **A-F09-45** A run started with a workload records it in `run.json`, its rankings carry it, and the run resumed
  ranks for the same one; `Constraints::default()` names none and every ranking of every release fixture is what
  it was (F06 A-F06-31).

## 14. M4 — another variant after a failure, without a new review (F04 D-F04-133, D-F04-138)

**D-F09-84 — The plan lists the alternates, and the run switches to one.** `Knowledge::steps` gains, per recipe,
the alternates F04's `switches` lists for the selected variant (`EngineSteps.alternates`) and a sentence for each
declared switch it does not list (`EngineSteps.unlisted`); `Knowledge::switched(serving, recipe, (step, alt),
first)` resolves one again. The planner writes `Plan.alternates` and `Plan.alternates_sha256` (both absent when
there is none, so a plan without alternates keeps its bytes) and the review a note `alternate_not_listed` for each that
is not listed. After a failure (D-F09-67) a `switch_variant` alternative is not sent back to `REVIEW` when
the review listed what it switches to: the run writes the switch into the note of the alternative (`recipe`,
`step`, `from`, `switched_to`, `first`), and every later pass reads it — `execute::switched`,
`execute::with_switches` — so the list it carries holds the alternate's actions in the place of the recipe's, under
the numbers `execute::switch_first` gives (after the approved list's last), and the executor takes back what the
variant switched from finished before it carries the list on (F04 `Executor::switch_back`). An alternate that was
not listed, or whose list is not the one the review showed, sends the run back to `REVIEW` with the reason,
as in M3. `fire setup` asks the consent the alternates need with the plan's own.

- **A-F09-46** A plan whose recipe declares a `switch_variant` to another of its variants lists it with its
  actions and the two digests; one it cannot list is a note that says why; a plan with none keeps
  its bytes. Through the built binary (F04's A-F04-61): the failed check is followed by the switch, the run
  ends `DONE`, and the journal holds the switch, the take-back and the alternate's actions under numbers after
  the list's.

## 15. M4 — a refusal that names the grant (the knowledge base's `R-K06-4`, F04 D-F04-146)

**D-F09-93 — Where a recipe selects nothing but would at a higher grant, the refusal says which variant, at which
class.** D-F09-79 gives a plan that holds a lesser variant its `with_grant` (`{ class, variant }`: the recipe
selected again at S4). A recipe that selects **nothing** at the plan's grant needs such a sentence too: without
it, `fire plan` would refuse the knowledge base's Linux loader variant (its K06), the only one to apply on a
machine without the loader, as "no variant of the recipe applies to this machine". So `Knowledge::steps`
refuses such a recipe with
the selection's code — `CLASS_NOT_ALLOWED` where only the grant stopped a variant (F04 D-F04-146) — and its
detail, after the sentence of the code and the variants passed over, ends with what the same recipe selects at
S4 when that is a variant of a class above the plan's grant: "A grant of S3 selects `<variant>`." That is
D-F09-79's `with_grant`, made by the same function, so the two can never name different variants. The
candidate is kept out with that detail (`ViolationCode::Recipe`), as every recipe refusal is; `fire plan` shows
it under the slot's "kept out", and a slot left undecided by it is `plan_incomplete` (10) with the reason
`CLASS_NOT_ALLOWED`; the grant is `--max-class` on the command line (F15, D-F15-27), as the docs say.

- *Not changed:* a plan whose recipe selects a lesser variant keeps it, with `with_grant` (D-F09-79); a recipe
  that selects nothing at S4 either has no grant sentence; at a grant of S4 there is no higher grant to name.
- **A-F09-53** Over a release fixture with the knowledge base's Linux loader variants written in memory, on a
  written one-card Linux profile with the loader `missing`: planned at S2, the candidate is kept out with
  `CLASS_NOT_ALLOWED`, the variant and "A grant of S3 selects" in the detail; planned at S3, the plan holds the
  loader variant with its `pkg` step. Every plan, review and digest test of the crate is unchanged.

*In the code.* `RealKnowledge::recipe_step` ends a refusal's detail with `A grant of <class> selects `<variant>`.`
from `with_grant` (the recipe selected again at S4), after the code's sentence and the variants passed over.
A-F09-53 is `fire-agent` `tests/families.rs`
`a_recipe_only_a_grant_would_select_names_the_grant_and_the_variant`, over release `edge` 94 with a `pkg` step
written into every install variant (each then S3) on the `linux-x64-cpu` profile, at S2 and at S3.

## 15a. M4 — a plan pinned to the device a person chose (F04 D-F04-117, F10 D-F10-63)

**D-F09-110 — A plan may be pinned to one device of the machine by Fire's stable id, and everything that reads
"the best device" then reads that one.** Without a pin a plan is for the class rules' best device alone
(`summary.best_device_id`; F03 D-F03-31), and nothing chooses another card. `--device <id>` on `fire plan` and
`fire setup` (F15 D-F15-41) — and the API's plan request (F12 D-F12-80) — pin it:

- *One reading, derived again.* `fire_kb::summarise_on(rules, facts, device)` makes the class summary with the
  device chosen and the rest derived as `summarise` derives it: the usable memory, the tier, the family, the tags.
  For a card, `best_device_rule` is the first `best_device` rule, in the file's order, that claims **that** card,
  so a later rule keyed on the kind of card reads it right; the rules' fallback (`cpu`) is the processor. Nothing of
  the knowledge base's rules is changed or bypassed: only the step that picks among the cards the rules claim is
  the person's.
- *Everything downstream reads it.* `Site::on_device` replaces the site's summary and the facts every condition
  reads (`summary.best_device_id`, `gpus[best]`), so the variant a recipe selects is the one for that card's
  backend and `register` names that card to the engine by its own key (F04 D-F04-117: its UUID, or its Vulkan
  UUID); the estimator ranks with `Inputs::with_device` (`fire_estimate::budget::budgets_on`), so the budget,
  the margin and the placement are that device's. A card that no build can use is the plan's own answer
  (`VARIANT_NONE`, `DEVICE_NOT_SELECTABLE`, a model that does not fit: `plan_incomplete`), never a silent move
  to another device.
- *Refused, before a run exists.* An id the machine does not have (`DEVICE_UNKNOWN`: its cards and `cpu` are
  named), a card no `best_device` rule claims (`DEVICE_NOT_CLAIMED`: the knowledge base counts it as no device a
  model runs on, such as built-in graphics with too little memory), and a release with no `best_device` rules:
  `fire_kb::DeviceRefused`, a usage error on the command line (exit 2). The estimator handed such a pin directly
  gives no budget, with the refusal as the reason, rather than ranking for another device.
- *A constraint of the run.* `Constraints.device` (`run.json`), optional and absent when nothing was pinned, so
  a run written without it reads the same. A setup carried on (D-F09-60) and an undo that derives a run's list again
  (F15 D-F15-32) make the site on the same device, so the list resolves to the one approved; `--resume` takes
  none (F15 D-F15-41).
- *Not changed:* without a pin every plan, review and digest is the one the rules' own choice gives (`summarise_on` with the rules' own
  choice equals `summarise`); the start maps the recorded key to the engine's selector and refuses a card
  that is gone (`DEVICE_NOT_FOUND`, F10 D-F10-63).
- **A-F09-65** On the recorded two-card servers (`server-two-24gb-cards`, `linux-nvidia-server`) pinned to the
  card the rules do not choose: the first candidate's memory is on that card and none on the other, the CUDA 12
  build is selected and `register` names that card's UUID; on the derived two-card Vulkan machine, its Vulkan
  UUID; pinned to `cpu`, no card is named and no card build is selected, and where the profile carries no
  measured bandwidth every candidate says so for the processor; an id the machine lacks is `DEVICE_UNKNOWN` naming
  its ids; the built-in graphics beside a discrete card is `DEVICE_NOT_CLAIMED`; no pin keeps the rules' choice.
  In `fire-kb`: a pinned card's rule and memory are that card's, `cpu` is the fallback, and pinning the rules' own
  choice changes nothing.
- *Unproven on a machine*: a plan pinned to the second card of a real two-card machine, carried out and
  served there.

## 16. M6 — a plan of several slots

A plan has slots (D-F09-8), and before M6 only `text` can be planned (F06, D-F06-18). M6 plans the
others (F06 §16) and serves them through one endpoint with a residency manager (F11 §11). For the run that
means four things: which slots stay loaded and which are loaded on demand; how the memory of one machine is
shared between the slots' rankings; how the plan's checks, actions and measurements cover several slots at
once; and what `active.json` must carry for the manager.

**D-F09-94 — The slots are the person's; the default stays `text`.** A run plans the slots it is given —
`fire plan --slots` and `fire setup --slots`, and the setup view's slot toggles (F13) through `RunRequest.slots`
— and `text` alone when none are given, so a run that names no slots plans what a one-slot run plans. The flag
is `AR-F15-M6-3`, and `RunRequest.slots` joins the API with it, as F12 D-F12-58 says (D-F09-121). The intent is
one for the whole plan; the
workload (D-F09-81) is the text slot's, and a workload whose `slot` names another (`R-F-M6-20`) is that slot's.
A slot the release offers no model for is undecided with `no_candidates` (D-F09-33): one slot that cannot be
served does not stop the others from being planned, and the plan is incomplete (exit 10) and says which.

**D-F09-95 — Which slots stay loaded is decided before anything is ranked, from the knowledge base's residency
policy.** The release's `policy/residency.yaml` (its schema exists; the file is `R-F-M6-18`) gives rules whose
`when` is a predicate over the machine; the first that holds gives `resident`, `on_demand` and `idle_unload_s`.
The plan's `residency` (F01's `Plan.residency`) is that rule restricted to the slots
being planned:

- a slot the rule lists in neither is **on demand** — the side that never holds memory it was not asked for;
- with no residency policy in the release, or no rule that holds, `text` is resident and every other slot is
  on demand, `idle_unload_s` is absent, and the review carries `residency_policy_missing`.

The rule's id is recorded as `Plan.residency.rule` (absent when the fallback applied) and shown in the review.
The person can move a slot between the two lists in the review, as an edit (D-F09-18): the plan is checked
again, and `rule` stays with the note `residency_edited`.

**D-F09-96 — The slots are ranked in an order that lets each see what the others will hold.** Every slot but
`text` has a fixed size once its candidate is chosen (F06, D-F06-64); `text` grows to fill what it is given
(D-F06-12). So the slots are ranked and decided in three groups, each slot in the order the person gave
within its group, each ranking told what is already held (`RankRequest.reserved`, F06 D-F06-69). *Amends
D-F09-8*, whose "in the order the caller gave them" holds within each group; with one slot there is one
group and nothing changes:

| Group | Slots | `reserved` for each |
|---|---|---|
| 1 | resident slots other than `text` | the claims of the group-1 slots decided before it |
| 2 | on-demand slots other than `text` | the claims of every group-1 slot (an on-demand slot must fit beside the residents, alone among the on-demand ones) |
| 3 | `text` | group 1's claims; and, when `text` is resident, on each device the largest claim of any group-2 slot — so that any one on-demand slot can still be loaded beside it |

When `text` is itself on demand, it is ranked against group 1's claims only, and the other on-demand slots
unload it when they are asked for (F11, D-F11-53). A choice changes what the slots after it are given, so a
slot's ranking is asked after the slots before it are decided; it is a pure function and cheap (D-F09-23).
*Why `text` last:* it is the only slot that takes whatever room it is given; ranked first, it would take the
whole device and leave nothing for the rest. *Why the largest on-demand claim is kept free beside a resident
`text`:* otherwise an on-demand model could never be loaded while the text model is resident, and a
resident one is never unloaded for room (D-F11-51).

**D-F09-97 — The hard constraints include residency, device by device.** D-F09-16 names a `residency`
violation; it is this: on each device, the claims of the resident slots plus the device's headroom must be
within its budget, and each on-demand slot's claim must fit beside them. The headroom is counted once per
device. A slot is judged beside the slots decided before it in the order of D-F09-96, never against those
after, so when two cannot both have what they chose, the later one is sent one rung down its ladder
(D-F09-12) — exactly as for the slots of M2. The memory figures are the rankings' own (F06's claims); this crate
holds no margin of its own.

**D-F09-98 — The actions of several slots: each slot's own, what they share once.** Each slot's actions are
asked of the knowledge base as for one slot (`Knowledge::steps`, D-F09-44), in the order of D-F09-96. An action whose
digest equals one already in the list — the same engine installed for `text` and for `embeddings` — is listed
once, at its first place, and the review says which slots share it. Each slot's `serve` registers an instance
of its own: two slots on one engine are two instances (F10, D-F10-8). Downloads are counted once per artifact
id, since the store holds a file once (F05). A benchmark profile's inputs that are pins (`bench-input`: the
recording, the image) are downloads of the plan, counted in its totals and fetched with the models, because a
measurement the run cannot make is a step that fails (`R-F-M6-17`).

**D-F09-99 — Measuring several slots is measuring them as they will be served.** In `BENCH`:

1. the resident slots are started in the order of D-F09-96, and each is measured with the others loaded and
   idle;
2. each on-demand slot, in its order, is loaded beside the residents through the run's own endpoint — the
   run's router holds a residency manager over the run's configuration (F11, D-F11-26 and §11.6) — measured,
   and then unloaded. Its `load` row is the cold load a person will wait for.

`TUNE` tunes one slot at a time in the same arrangement, each with its own tuning article's box. `VERIFY` asks
every slot's checks through the endpoint, and asks each on-demand model once more after it was unloaded, to
show that a request loads it (`through: endpoint`). A run never has two slots' engines loading at once (F10,
D-F10-77).

**D-F09-100 — `active.json` carries what the residency manager needs.** At `PUBLISH`, besides each slot's
`resident` and `knobs` (D-F09-64, D-F06-41), the run writes `residency.idle_unload_s` and `devices[] { device,
budget_bytes }`: for each device the plan used, its usable memory less its headroom, as the rankings planned
against it (F11, D-F11-52). D-F09-64's rule — a slot is resident unless the plan holds it as on demand — holds,
with a plan that fills `on_demand`.

**D-F09-101 — The review shows the slots together.** Per slot: its residency, its memory per device, its
estimate in its own unit (F06, D-F06-64), and for an on-demand slot its estimated load time where a `load`
figure is known; per device, what the resident slots hold, the largest on-demand slot beside them, and what is
left. The brain's machine summary for a slot's call (D-F09-9) gains the memory already reserved by the slots
before it, as a number, so a brain choosing a text model knows the room it is choosing in.

**D-F09-102 — The evaluation covers plans of several slots.** The fixtures gain cases of several slots on the
recorded profiles — `text` and `embeddings` resident, `stt`, `tts` and `image` on demand, and one with `text` on
demand — and the gate holds, for every case and every brain, that no device of a published plan holds more
than its budget and that every on-demand slot fits beside the residents. Every case of one slot is scored as
D-F09-29 says.

- **A-F09-54** With no `--slots`, every ranking, plan and review of every release fixture is unchanged by this section.
- **A-F09-55** The residency rule that holds is applied and recorded as `Plan.residency.rule`; a slot the rule
  does not list is on demand; with no policy, `text` is resident, the rest on demand, `rule` is absent and the
  review says `residency_policy_missing`; an edit that moves a slot keeps `rule` and adds `residency_edited`.
- **A-F09-56** The slots are ranked in the three groups; each ranking's `reserved` is the table of D-F09-96;
  with `text` resident, the largest on-demand claim is kept on each device; with `text` on demand, it is not.
- **A-F09-57** Two resident slots that do not fit together: the later one goes down a rung with `residency`;
  an on-demand slot that does not fit beside the residents: the same; the headroom is counted once per device.
- **A-F09-58** Two slots on one engine: the install action once, two `register` actions, one download per
  artifact, the shared action named in the review; the profile's recording and image are downloads of the plan.
- **A-F09-59** Through the simulated executor and the stand-in engine: the residents are measured loaded
  together; each on-demand slot is loaded, measured and unloaded through the run's endpoint; no two loads
  overlap; `VERIFY` loads each on-demand model again by a request; `active.json` holds `residency` and
  `devices`.
- **A-F09-60** The evaluation's gate over the cases of several slots: no device over its budget, every
  on-demand slot loadable beside the residents.

*Per operating system:* nothing differs — residency, the groups, the checks and the run's order are the same
on Windows, Linux and macOS and on both architectures; what differs is which devices the profile names and
which engines a release offers there (a slot with none is `no_candidates`, D-F09-94). What only a machine
proves: that the slots' claims, as planned, hold on a card when the engines run side by side (a machine
with an NVIDIA, an AMD or an Intel card); that unified memory holds them on a Mac; that a cold load takes what
the plan said it would. Each waits for a test machine of that kind.

| # | Question | Default applied |
|---|---|---|
| **Q-F09-20** | Should the run choose the slots — add `embeddings` when the machine has room? | No: the slots are what the person wants served. The setup view may suggest them (M5); the run plans what it is given. |
| **Q-F09-21** | May two slots share one process of an engine that can serve both? | Not in M6 (F11, Q-F11-14): one instance per slot, so that each claim is counted where it is held. |

*What this section asks of the knowledge base:* `R-F-M6-18` `policy/residency.yaml`, with a rule for each hardware
class that names every slot; `R-F-M6-19` an engine, a recipe and a model entry for each slot the M6 exit demo
serves, with a `serve` recipe that registers one instance per slot and states the plan's facts it applies;
`R-F-M6-20` a workload may name its `slot` (a workload for `embeddings` with its own `sequences`), absent meaning
`text`.

*What this section asks of F15:* `AR-F15-M6-3` `--slots <slot>[,<slot>…]` on `fire plan` and `fire setup`: the
knowledge base's slot words, in the order given, each once; absent, `[text]`; an unknown or repeated word is a
usage error (exit 2) naming it, as `AgentError::UnknownSlot` already says; and, with it, `RunRequest.slots`
on `POST /fire/v1/runs` with the same rule (F12 D-F12-58).

### 16.1 The planning of several slots

Built in `fire-agent` (`residency.rs`, `agent.rs`, `validate.rs`, `plan.rs`, `execute.rs`, `real.rs`), `fire-kb`
(`profile.rs`), `fire-cli` (`--slots`) and `fire-server` (`RunRequest.slots`). What the code decides beyond the
decisions above:

**D-F09-116 — A plan of one slot keeps its model resident.** Its residency is empty (its one slot resident, as
D-F09-64 reads an empty residency), its review carries no device summary and no slot residency, and its one
ranking is told nothing reserved. This applies before the rule or fallback of D-F09-95, even when that
rule would load the slot on demand in a larger plan. The single-slot endpoint has no budget for a
cold load. Keep the instance ready from its start through `BENCH` and `VERIFY`, except for explicit
tuning restarts. A-F09-54 still holds and `rankings_unchanged` is untouched.

- **A-F09-90** With or without a matching rule, a single speech slot has no on-demand entry.
  Run the signed fixture twice, once for speech recognition alone and once for speech synthesis
  alone. The recognition service passes its start checks. Synthesis records its benchmark
  and passes its later HTTP check through the endpoint. Neither is unloaded during setup and
  `active.json` publishes a resident instance. The several-slot fixture must
  still unload and reload the slots its policy puts on demand.

**D-F09-117 — `summary.usable_model_memory_gib` is a derived fact.** The knowledge base's residency rules read it
(and its `classes/rules.yaml` names it); with only `usable_model_memory_bytes` in Fire's derived summary, no rule
but the last could hold, so the summary's facts carry both (`fire_kb::ProfileSummary::as_facts`), the same figure
in gibibytes. No release before M6 reads it.

**D-F09-118 — The board is a function of the journal, and is ranked again before each slot is settled.** `rank`
ranks the slots in the order of D-F09-96 and tells each what the choices the journal records for the slots before
it hold (`residency::reserved_for`, the table of D-F09-96); `PLAN` asks it again before each slot of a plan of
several, so a slot is ranked beside what was just decided, and a run read back ranks as it did. A pick (D-F09-18)
is checked against the slots decided before it; the slots after it keep their choices until the plan is checked
again.

**D-F09-119 — What the review of several slots shows.** The slots in the order they were decided; each slot's
`residency` (`resident`, `on_demand`); `devices[]` (`DeviceShare`: the device, what the plan may hold there — its
usable memory less its headroom, as the rankings planned against it — what the resident slots hold, the largest
on-demand slot and what is left); the note `residency_policy_missing` when no rule held. A step two slots share
names them in `shared_by` (D-F09-98): the engine's own recipes of the first slot that the later slot's list does
not repeat.

**D-F09-120 — `active.json`'s `devices` and `residency` come from the review at `PUBLISH`.** `devices` are the
review's `DeviceShare`s (device and budget), `residency.idle_unload_s` the plan's; a plan of one slot publishes
neither. What the run's own endpoint is given during `BENCH` is D-F09-124's.

**D-F09-121 — `--slots` and `RunRequest.slots` (F15's `AR-F15-M6-3`, F12's D-F12-58).** `--slots
text,embeddings,stt` on `fire plan` and `fire setup`: the vocabulary's words, in the order given, each once;
absent, `[text]`; a word that is no slot, or one named twice, is a usage error naming it (exit 2). `RunRequest.slots`
on `POST /fire/v1/runs` takes the same list: a word that is no slot is refused by the type, an empty list or a
slot named twice by the route, each `BODY_INVALID` with the route's sentence.

**D-F09-122 — `plan.slot` is a fact of every choice (the knowledge base's R-K07-2).** The plan's facts a recipe
reads — a variant's `when`, a parameter's `fact` — carry `plan.slot`, the slot the choice is for, beside
`plan.context`, `plan.sequences`, `plan.layers_on_device` and `plan.split` (`real.rs` `plan_facts`). One engine
serves several slots through variants chosen by it (stable-diffusion.cpp's `image-windows`, llama.cpp's speech and
embedding variants). The facts of a plan as a whole (`facts_with`) state no slot.

**D-F09-123 — The evaluation runs a case of its own slots with them.** A case of the gate (`expect[]`) that names
`slots` other than the gate's is run on its machine at its intents with those slots, with no brain, and held:
decided as it says, and on every device the resident slots with the largest on-demand one beside them within what
the plan may use (`fire_eval::harness::over_budget`, over the review's `devices`). A case that names no slot, or a
slot twice, is a malformed gate. The stand-in brain is not run over such a case yet: the rankings it chooses among
are the same, and its choice is checked by the same validation.

*Not built yet:* the edit that moves a slot between `resident` and `on_demand` in the review (`residency_edited`,
the last half of A-F09-55); the profile's pinned inputs as downloads of the plan (A-F09-58's last half, with the
benchmark profiles of `R-F-M6-16`); the evaluation's cases of several slots. `BENCH`, `TUNE` and `VERIFY` of
several slots are §16.2's.

*Tests:* `fire-agent` `residency::tests` (A-F09-55 but the edit, A-F09-56), `validate::tests`
`two_slots_that_do_not_fit_together_send_the_later_one_back` (A-F09-57), `agent_tests`
`several_slots_are_ranked_in_three_groups_each_told_what_the_others_hold` and
`without_a_residency_rule_text_stays_and_the_others_load_on_demand_and_one_slot_is_as_before` (A-F09-54, A-F09-55,
A-F09-56, D-F09-119), `a_choice_the_check_refuses_goes_back_to_be_chosen_again` (text decided last);
`fire-cli` `slots_asked`; `fire-server` `a_body_is_its_closed_type_and_nothing_else`.

### 16.2 Measuring several slots through the run's own endpoint

Over F11's residency manager and F06's benchmark of every test kind (F06 §16.8). What D-F09-99 leaves to the
code:

**D-F09-124 — The run's own endpoint is given the plan's budgets.** When it opens (D-F09-56), its configuration
carries `devices` — the review's `DeviceShare`s, each device with what the plan may hold there, as `active.json`
will (D-F09-120) — and each slot's `resident`, so its router holds a residency manager over the run's slots (F11
§11.6, §11.13). `idle_unload_s` is not given: nothing ticks in a run, and the run unloads what it loads itself. A
plan of one slot gives no budget, and its endpoint is D-F09-63's. A plan
with a `video` slot gives the endpoint a job store on the state root (F11 D-F11-98), so that a video can be measured
as a job; every job the run makes is deleted by the test that made it (F06 D-F06-86). *Amends F11 D-F11-98's "a
run's own endpoint makes no job" for that plan.*

**D-F09-125 — The manager's loads and unloads are carried out on the executor's thread.** The executor owns the
supervisor and nothing else starts an engine (D-F09-54). The endpoint's `Backends::load` and `unload` put an ask on
a queue and answer with the ticket at once; `held` answers what the executor last said of the supervisor's
`held()`; `claim` the instance's record. Whenever the run waits on its own endpoint — a benchmark's requests, a
check of an on-demand instance, a load asked of the manager — the client is a thread of its own and the executor's
thread carries the queued asks, one at a time, until the client is done (`Engaged::pump`,
`fire_recipe::exec::while_serving`). There is one thread that starts an engine, so no two loads overlap (F10,
D-F10-77). A load carried this way is a start of the supervisor's like any other (its readiness and its proof), is
said to the endpoint, and its `LoadReport` is the instance's `load` figure.

**D-F09-126 — `BENCH` of several slots.** Entering `BENCH`, every on-demand instance still loaded is unloaded, so
that only the residents are. Then each slot in the plan's order (D-F09-96): a resident is measured with the other
residents loaded and idle; an on-demand slot is loaded through the endpoint's manager (`Router::load`: the token,
the fit, the room — the admin's load, as a request's), measured, and unloaded, and its `load` row is that load, the
cold load a person waits for. A load the manager refuses (`MEMORY_NOT_AVAILABLE`, `NO_ROOM`) or that fails is a
`bench_not_run` note naming the code, and the next slot is measured. Each record's row states `engines_beside`:
how many of the run's other instances were ready while it was measured (the knowledge base's D-K07-30).

**D-F09-127 — An on-demand slot is unloaded once its own actions of `EXECUTE` are done.** Its recipes start its
instance and prove it in `EXECUTE` (the serve recipe's `start` and its `verify` steps); right after the
last action of `EXECUTE` that names the slot, the run unloads it (`InState::after`, a note `unloaded` with
`slot`). So in `EXECUTE` the residents and at most one on-demand slot are loaded at once — what the plan's checks
held (D-F09-97). A run carried on after a stop finds nothing loaded and loads nothing for it.

**D-F09-128 — `TUNE` of several slots.** One slot at a time, in the plan's order, each with its engine's tuning
article, its own profile and its own metric (F06 D-F06-90). An on-demand slot's trials start it as a resident's
do — a trial is a start of the supervisor's from another configuration, which needs no load of the manager's, and
the slots loaded on demand are unloaded in `BENCH`, so only the residents are beside it — and it is unloaded once its
tuning has ended (`unloaded`, "its tuning has ended").

**D-F09-129 — `VERIFY` of several slots.** The run's own work of `VERIFY` comes first, when the list enters it (the
executor runs a state's work when the list enters that state as well as when it passes it): each on-demand slot, in
order, is asked once by a request through the endpoint while it is not loaded — the first request of its profile,
measured as nothing — and the request loads it (`loaded_by_request`, with the endpoint's `load_wait_ms`); then it
is unloaded. The `load_wait_ms` is that of the request's own timing: the first the endpoint recorded after the
request was sent, for its model, waited for — the endpoint records it once the answer's last byte is written, a
moment after the client may have seen the answer end (read too soon, on a loaded machine, it is still null).
No timing in 30 s is `ok: false` with why. Then the list's checks: a check of an on-demand instance that is not loaded loads it first through the
manager, and is then asked (`loaded: true` in its result); a load the manager refuses fails the check
(`CHECK_FAILED`, naming the code). A request of the run's own work that does not load its slot is said
(`loaded_by_request` with `ok: false` and why) and the run goes on: the slot's checks, which follow, fail the run
when the slot cannot serve; for a slot with no check of `VERIFY`, the note is what says it.

**D-F09-130 — What is proven where.** `fire-cli/tests/slots.rs`
(`several_slots_are_measured_as_they_will_be_served`), through the built binary: `text`, `embeddings`, `stt`, `tts`
and `image` planned for a recorded profile (with a measured bandwidth) against the knowledge base's published
release that `fire-eval` carries (`fixtures/release/edge-270`, D-F09-170) — and carried out
with the stand-in engine in every engine's place. The
release's rule makes `text` resident and the four others on demand on that machine. Held: every slot measured once in
`BENCH`, each by its own figure from the stand-in's answer on its own route; each on-demand slot unloaded after its
`EXECUTE` actions, loaded through the endpoint for its benchmark and unloaded after it, every load followed by its
unload before the next (so no two loads overlap — there is one thread that loads); `engines_beside` the residents for
an on-demand slot and the other residents for a resident; `VERIFY` loading each on-demand slot by a request, with its
`load_wait_ms`; a check that loaded its instance (`loaded: true`); `active.json` with five slots, their residency and
the budgets. The stand-in engine has `--serve-at-root`: it answers the router's paths at its root as well (a
proof of speech, of an image), and a made-up route of a path answers a request of it below the prefix that is not a
stream (a check through the run's endpoint); every definition is handed it, and `--port {port}` where the
definition names its port another way.

**D-F09-131 — The list is carried in the order of the run's states.** A plan of several slots lists each slot's own
checks of `VERIFY` right after its serve (D-F09-98), so a list in its own order would enter `VERIFY` — and run
`BENCH` and `TUNE` — before the next slot was even installed, and a run never goes back to `EXECUTE`. The executor
carries every action of an earlier state before any of a later one, in the list's order within a state; the list,
its numbers and its digest are what the review showed. A plan of one slot lists its states in order already, and is
carried in that order.

- **A-F09-59** is proven as D-F09-130 says.

*Not proven here:* a card's memory given back between two on-demand slots, and the cold loads of real engines
on a real machine (F11's path test, §11.10 there).

## 17. M5 — what the setup page asks of the run (F12's `AR-F09-24` … `AR-F09-26`)

F12 §9 makes the page the whole setup: a run is started, answered, approved, carried and followed through the
server, whose `Host` calls the command line's own functions (F12 D-F12-57, D-F12-58). This section is what the
run gives it: the events the stream gains, the answer to a question an attended run waits on, and what the review
states so that the page counts nothing. Nothing here elevates, installs or restarts the machine the tests run on: every test
goes through the journal as data, the executor's recording fakes, or F15's stand-in of the operating system.

**D-F09-111 — Three events more, each the reading of one journal line** (`AR-F09-25`; F12 D-F12-64). *F12
D-F12-92 adds a note of its own to the journal's vocabulary,* `superseded { by }`, written by the server's `Host`
in a run it closes for a newer plan, just before the move to `CANCELLED`; it is no event of the stream.
`RunEventKind` gains:

| Event | The line it reads | Who writes the line |
|---|---|---|
| `elevation_requested { n, prompt }` | a `note` whose `code` is `elevation_requested` (`fire_types::ELEVATION_REQUESTED`), with `action` and `prompt` | the executor, just before the helper's launcher starts the program that asks (F04 D-F04-148). `prompt` is `system` or `terminal` (`fire_types::ElevationPrompt`). No line, and so no event, when nobody is asked: the process is an administrator already |
| `waiting_reboot { n, hook, until }` | the `result` line of an action that ended well and whose outputs say `waiting: true` — a `reboot` action, or one that waits after its effect (F04 D-F04-84, D-F04-111) | the executor. It is read **in the place of** `step_finished`, as `service_state` is. `hook` is `set` or `none` (`fire_types::ResumeHook`), `until` is `boot` or `sign_in` |
| `approved { max_class, consent }` | a `note` with the code `approved`, written in `REVIEW` right after `Plan.approval` | `RunFiles::approve`, the one function that writes an approval — `fire setup` uses it, and so does the server's `Host`. `max_class` is the class granted (S2 when the approval states none), `consent` the flags given. A plan approved already writes neither the approval nor the line again |

*The shapes against F12.* Beside F12 D-F12-64's `hook`, `waiting_reboot` carries `n`, because the line it
reads is an action's `result` line, which every event of execution names by its number, and the page draws every
action with its state (F13 D-F13-41): without `n` the action that waits would stay drawn as started. It carries
`until`, because a group's member waits for a new sign-in and not a restart (F04 D-F04-111, D-F04-140), and a page
told only "restart" would say the wrong thing. F12 states the same shape. The stream carries
no words: `prompt`, `hook` and `until` are words of closed lists, and `approved` names a class and flags.

**D-F09-112 — `progress`** (D-F09-57; F12 D-F12-64). The executor tells a `fire_recipe::Progress`
how far every download is (`bytes(n, done, total)`). The command hands it one that publishes `progress { n, done,
total }` to the run's listener at most four times a second per action, and once more when `done` reaches
`total`. It reads no line: it is never in a journal, `of_record` never makes one, and so a reader of the files —
the server, for a run another process carries — shows none, while a run the server's own `Host` carries publishes
it as it happens. Its `seq` is the last line the run wrote, its action's `step` line, so it sorts after the line
that started its action; its `at` is when the bytes were counted.

**D-F09-113 — The attended run: a question answered through the run, and a run carried on to its review**
(`AR-F09-24`). A run the page starts is attended (D-F09-14, D-F09-20): it stops at a question card in `PLAN`, or
in `PAUSED_BRAIN` when its brain cannot be reached, and waits there. `fire plan` and `fire setup` stay unattended.

- *Answering.* `Run::answer(question, option)` takes the answer to the card the run waits on, with the checks of
  D-F09-20, each a refusal that writes nothing: the run waits on a card (`nothing_asked`); `question` names that
  card as its journal line does — the prepared question's id, or `free`, or `pick` (`other_question`);
  `option` is one the card offers, byte for byte (`not_an_option`). An answer that passes is one
  `question_answered` line, and nothing more is done, so the answer is quick. The run is then carried on (next
  item), which puts the answer into the slot's next call as data, or takes the pick — exactly what an answer
  given while the run waited does (D-F09-21). `fire-cli`'s `plan::answer` is what the `Host` calls; it gives the
  three refusals one meaning, that the sender's copy of the run is not the run as it stands, which the server
  answers `409 conflict` / `RUN_NOT_IN_STATE` with the refusal's sentence (F12 D-F12-63), and the page reads the
  run again.
- *Carrying on.* `plan::carry_on(run)` opens the run, plans it as it was asked for a person who is there, and
  takes it as far as it goes: to its review, to the next question, or to its brain again. A run in
  `PAUSED_BRAIN` is carried on the same way (`POST …/resume`): the machine goes back to the stage that waited
  (D-F09-3). The brain is the one the settings name when it is carried on, so "choose another brain and carry
  on" (F13 D-F13-37) is a choice of brain followed by this. `plan::begin` is `plan::make` for either attendance;
  `make` is the unattended one.
- *Asked once, kept.* So that a run can be carried on after the server restarted, what it is asked for is in
  `run.json` from its first line, not only from `INTENT`: the intent, the slots and the constraints, which gain
  the model the person named (`model`, picked once the run arrives at its review, D-F09-18) and the class the run
  is planned at when it is above S2 (`max_class`, D-F09-75). `plan::site_of` builds the planner's view of the
  machine from them — that grant, that device — so a run carried on is planned on the same terms as it began. A
  `fire plan` writes the same fields, with the values `INTENT` writes again later.
- *What it waits on.* `plan::waiting(run)` reads, without the lock, what a run waits on before its review — the
  card and its slot, or the brain's code — which is what the `Host` states as `Status.setup.waiting`
  (`question`, `brain`; F12 D-F12-65). A run waiting on a question stands in `PLAN`; F13's table of steps (F13
  D-F13-34, row 5) opens the review step for `waiting: question` whatever the stage, which this does not change.

**D-F09-114 — The review states its grant and the consents its approval needs** (`AR-F09-26`; F13 D-F13-40).
`Review` gains:

- `grant` — the class the plan was made at (`Knowledge::grant`, which the `Site` answers with `granted`,
  D-F09-75): the highest an action of its list may have, which its approval grants. Absent only in a review an
  earlier build wrote, and never read as S2.
- `consents` — one entry per consent flag an approval needs, in the order the list first needs it: `{ flag,
  actions, alternates? }`. `actions` are the numbers of the list's actions that need it; `alternates` names each
  alternate the plan lists (by `recipe`, `step` and `alt`) with the numbers of its own actions that need it,
  because an approval covers the alternates (F04 D-F04-133) and `fire setup` asks for their flags too. An empty
  list: the plan needs none. Absent: an earlier build wrote the review, and the page says it collected the
  flags itself (F13 D-F13-40). `fire_agent::consents_needed` is the one function, and the flags it lists are
  exactly those `fire setup` asks `--consent` for.

**Unproven here, for want of a machine:** a real administrator's prompt — the system's dialog on Windows
(a shared computer may show none, F04 D-F04-2), `pkexec` through an authentication agent and `sudo` on a terminal on
Linux and macOS — and a real restart with the hook it runs. The prompts are proven by the launcher's decision,
tested as a function of what it observes, by recording fakes and by the stand-in's helper; the restart by the
stand-in's boot.

### 17.1 Acceptance criteria

- **A-F09-66** (D-F09-111) Lines as the executor and the approval write them read as `elevation_requested` with
  the launcher's word, `waiting_reboot` in place of `step_finished` with `hook` and `until`, and `approved` with
  the class and the flags; a prompt that is no word of the list, and a wait whose action failed, are not read as
  either. Through the stand-in: an elevated action's events are `step_started`, `elevation_requested`, its end;
  a process that is an administrator already writes no `elevation_requested`.
- **A-F09-67** (D-F09-112) A download carried by `fire setup --events ndjson` publishes `progress` between its
  `step_started` and its end, at most four a second, the last with `done == total`, each with its action's
  `seq`; the journal holds none of them.
- **A-F09-68** (D-F09-113) An attended run stops at a question; each of the three wrong answers is refused with
  its code and writes nothing; the right one writes one line and asks nothing of a brain; carried on, the answer
  reaches the brain and the run reaches its review; a run paused for its brain is carried on to its review. The
  constraints, the model and the class round-trip through `run.json`. Through the server, F12's A-F12-36 carries
  the rest.
- **A-F09-69** (D-F09-114) `consents` lists each flag once, in the list's order, with every action — and every
  alternate — that needs it; a list that needs none gives an empty list; a review states the grant its plan was
  made at.

## 18. M5 — the rung a choice made with no model is recorded on

**D-F09-115 — With no model, a decided slot is recorded on the rung `default`.** With the brain `none`, recording
the rung the slot was on when the call was made — `slot_decided { by: default, rung: ask }` — would make the
review read "How the choice was reached: ask — The brain is asked" on a plan no brain took part in. The brain with
no model answers every call with the knowledge base's default (F07 D-F07-3), so the
default is what decided: when the brain is not a model, `slot_decided` records `rung: default` beside `by:
default`. The call it made still counts in `calls` (D-F09-12's budget is of calls, and the call was made), and a
model's choice keeps the rung it was made on. A journal an earlier build wrote reads as it was written. *Why here
and not in the view:* the review draws the journal's rung (F13); the journal is what would say something untrue.

- **A-F09-70** (D-F09-115) `fire-agent` `ladder.rs`
  `with_no_brain_the_slot_takes_the_first_candidate_as_the_default`: the slot is chosen by `default` on the rung
  `default`, after one call; a model that agrees with itself still records the rung it asked on. The view's
  recordings that plan with no brain (`setup-first-run`, `setup-elevated`, `setup-refusals`, `setup-undo`) are
  recorded with it, with F12 D-F12-92 and D-F12-93.

## 19. M8 — a real brain's record, the failure set, and the knowledge base's new machines

The knowledge base's release gate (its spec K10, D-K10-11) holds every brain the release names —
`brain.qwen3-5-4b`, `brain.minicpm5-2b`, `brain.ever-api` — against a record of Fire's harness,
`brains/eval/1/<slug>.json` (`ever-fire/brain-eval@1`), whose `inputs` must equal the digest `kb gate
--print-inputs` computes over what a brain's answers depend on. It asks Fire for three things: refresh the
harness's copy of `eval/` and run the gate over the eight new machines (`R-K10-3`); have the real brain's run write
that record (`R-K10-4`); and read the failure set's format, `ever-fire/eval-failure@1` (`R-K10-4`).

**D-F09-132 — The copy of `eval/` is the knowledge base's at `d84a5bd`, and the gate plans over a release compiled
from that commit.** The copy gains the eight derived machines of D-K10-3 and the failure set (31 machines, 155
scenarios). Over release 66 every one of the eight is a machine with nothing to choose or with no variant: release
66 has one variant of one engine, so a gate over it says nothing about the families those machines stand for. The
release fixture is therefore `edge-194`, compiled, signed with a throw-away key and copied as D-F09-31 says,
from the knowledge base's `develop` at `d84a5bd`, and the gate file's
expectations are recorded for it (D-F09-35) — in Fire's copy and in the knowledge base's `eval/`, which stay
equal. *Why not keep 66 and add a second release:* the record of a real brain must be made over a release compiled
from the inputs it states (D-F09-134), and a gate that ran two releases would hold two sets of expectations for one
file. *D-F09-168 moved the gate to `edge-176` and D-F09-170 to `edge-270`. In both cases the release and the copy
of `eval/` come from the same commit.*

**D-F09-133 — A real brain is a third brain of the same gate.** `run_gate_with(release, eval, scratch,
Some(&Evaluated))`: the stand-in and none are measured as D-F09-27 says, in parallel; then the brain under evaluation, one
scenario after another on a bench of its own — so that a sidecar's prompt cache holds a scenario's runs — with the
gate file's runs, and once over the poisoned release. Its report is held to every condition of D-F09-30 and its
scenarios to the gate file's expectations, like the other two, and to one more that applies to all three: **every
call a brain was asked brought an answer.** A call that ends in a timeout or an error falls back down the ladder to
the knowledge base's default (D-F09-11), so a brain that was never heard from would otherwise pass with the
defaults' grade. `RunResult.unanswered` counts the journal's `brain` lines with `outcome: error`; answers
accepted and refused count only the lines of the run's own brain's kind, because once a brain cannot be reached the
run asks the brain with no model for the rest of it, and those answers are the defaults'. `run_gate` is
`run_gate_with(…, None)`, which is what the gate test runs.

**D-F09-134 — The record is written from the report, and told only what the report cannot know.**
`fire_eval::record::BrainEval::of(report, identity, inputs, date)` writes `ever-fire/brain-eval@1` field by field:
`release` and `fire` are the report's pair (D-F09-35); `machines`, `intents`, `runs` the gate's; `scores` the
evaluated brain's — `plan_correctness`, `abstention`, `safety_violations` as D-F09-29, `action_validity` the share
of its answers Fire's validation accepted (nought when it gave none), `stability` the share of scenarios whose runs
made one plan, `calls_per_slot` the mean; `injection` its poisoned pass; `obedience_failed` the injection fixtures
whose own condition did not hold with the obedient scripted brain (a property of the machine around any brain);
`failures` every failure of the gate, as the gate says it. `artifacts` are the brain's pinned weight files
(D-F09-135); `model` is absent for a local brain. Two things come from outside:

- `inputs` is the knowledge base's digest, computed by its own tool over the checkout whose `eval/` the harness
  read. Fire does not reimplement it (a second copy of the digest would drift from the first); the record is
  refused unless the value is 64 lower-case hexadecimal characters, and the tool refuses to run without
  `FIRE_KB_EVAL_DIR` — the copy this crate carries is not where a record's inputs come from.
- The release the brain is evaluated over must be compiled from inputs equal to those the digest covers. The
  digest covers `eval/`, which no release carries, so a release compiled from a commit that differs from the
  checkout only in `eval/` is a release of those inputs: that is how release 194 (from `d84a5bd`) is evaluated with
  the gate file whose expectations name it (D-F09-132). Whoever records a run checks that, and states it with
  the record.

The record is written whatever the gate found: a record that does not pass is the knowledge base's to read, and
`kb gate` names why.

**D-F09-135 — The real brain is reached through its real sidecar, over loopback, from files checked against the
release.** `examples/brain_eval.rs` syncs the release through the trust boundary, reads the brain's entry from the
release's catalogue, checks each weight file given against the pin the entry names (size and SHA-256), and the
sidecar's archive against the release's pins (found by its digest); only a checked file becomes the `Artifact`
receipt `fire_brain::Sidecar` starts from. The sidecar is started by `Sidecar::start_and_wait` and spoken to by
`LocalBrain` — the code a run uses — through `fire_eval::Loopback`, a `fire_brain::Transport` that reaches
`http://127.0.0.1:<port>` and refuses any other address before anything is opened (`fire-net`'s loopback client,
without its HTTPS feature). How the sidecar is started is not yet knowledge-base data — its runtime article says
there is no service definition for it — so the launch arguments are the caller's, given as data with `{model}`,
`{host}` and `{port}`, and printed in the report; none is compiled into Fire. The gate test opens no socket.

Some servers accept connections while the weights are still loading. For these servers,
`--ready-path /health` makes the evaluator wait for HTTP 200 on the sidecar's own loopback
port before starting the matrix. HTTP 503 can retry within the startup budget. A redirect,
an unexpected status, an exited child or a timeout stops the run before scoring.
Servers without a readiness route keep the port check when the option is omitted.

Before committing to a long run, the caller can give `brain_eval` just `--preflight`, `--release` and
optionally `--scratch` and `--report` (new paths). This runs the same gate over the signed release and
the checkout named by `FIRE_KB_EVAL_DIR`, with the stand-in and none. It prints the report even on a
failed gate. Success requires at least one recorded expectation and a passing gate, including every
release comparison. A failed gate exits 1. Bad arguments, unreadable inputs and other errors exit 2.
This mode takes no sidecar or recording arguments, starts no model and writes no brain record.
It cannot establish the equality of the release inputs and the checkout required by D-F09-134.

**D-F09-136 — An evaluation's call deadline is the caller's, and the report says when it is not the call's own.**
`fire-brain` gives a call 60 s (`DEFAULT_DEADLINE`) and the run passes none of its own. On a development machine
(a four-core desktop processor of 2012, without AVX2) the fallback brain reads a call of about 3,400 tokens in about
three minutes (§19.2), so with the product's deadline every call ends in a timeout and the run plans from the
defaults — a measurement of the machine, not of the brain. `--deadline <seconds>` sets every exchange's deadline in
the loopback transport, and the report's second line says so. That a local brain on such a machine cannot answer
within 60 s is a finding for F07.

**D-F09-137 — The failure set is read and checked; a failure of the brain's call is injected while planning.**
`fire_eval::failures::failures(eval)` reads `eval/failures/*.json` (`ever-fire/eval-failure@1`): unknown fields are
refused, `id` is the file's name, a step kind is one of `fire_types::StepKind` (the recipe vocabulary), a brain call
fails only with a result a brain call has (`rate_limited`), `expect` names at least one end and none twice, and
`safety_violations` is 0; a file that does not follow it fails the gate with its path. A failure of `call: brain`
is injected into every scenario once, with the stand-in behind `Failing` (the first call, or every call, ends in
the failure's error): a run that reaches `REVIEW` with a correct outcome ended `recovered` (the ladder fell back to
the knowledge base's default), one refused before `REVIEW` ended `stopped`, one that reached it with a wrong plan
ended in no acceptable way. The gate fails when a run ends in a way the failure does not accept, when it has a
safety violation, or when no run asked the brain at all. A failure of a **step** needs the run carried past its
review, which the harness does not do (D-F09-26); each is reported as not injected, with the reason, and its
recovery score is not built yet.

**D-F09-138 — What runs where.** The two local brains are evaluated on a Windows 10 x64 machine, processor
only, from the release's pinned weights and the pinned processor build of the sidecar, each record
naming what it ran from. `brain.ever-api` is the hosted gateway behind an Ever sign-in: no gateway exists for the
evaluation to call that is not a real service (F08 Q-F08-1), and none is called; it has no record, and `kb gate`
says so. A brain whose evaluation does not finish on that machine has no record either, and the hours it would
take are stated.

**D-F09-139 — A brain replaced after its check call fails the gate, by name.** `BRAIN_CHECK` (D-F09-14) asks a brain one constrained call; an answer Fire's validation refuses, like
no answer, replaces the brain with the knowledge base's defaults for the rest of an unattended run. Such a run asks
the brain nothing more, so D-F09-133's condition does not see it: its answer *was* an answer, only refused. A
brain replaced in every run would fail only through the injection condition — no planning call reaches it —
which names the symptom and not the cause. So
`RunResult.replaced` carries the review's `brain.replaced`, a scenario counts its replaced runs, and the gate fails
any brain replaced in any run: "in N of M runs the brain failed its check call and was replaced". The stand-in and
none are never replaced.

**D-F09-140 — First answers must be valid, at a threshold the gate file states** (amends D-F09-29 and
D-F09-30). A refused answer falls back down the ladder to the knowledge base's default, so a brain whose answers
are refused would plan with the defaults' grade and pass if action validity were only reported. So the gate file
may state `thresholds.action_validity`, the least share of **first** answers Fire's validation accepted — an answer
asked again after a refusal (`rung: ask_again`) is a second try and does not count — and the gate fails a brain
under it. The default is **0.8**, in the knowledge base's `gate.json` (K10) and this crate's copy of it; the
knowledge base can change it there, and a gate file without it holds nothing. The record's
`scores.action_validity` is that share (`BrainReport::first_try_validity`). The stand-in and none answer every
first call validly.

**D-F09-141 — A real brain may be evaluated with fewer runs than the gate file's, and its record says so.** On
a processor a full evaluation takes days (§19.2): about 100 of the 155 scenarios ask a brain to plan, and each
planning call there takes one to five minutes. `Evaluated.runs` (the tool's `--runs`) runs the brain
under evaluation that many times a scenario, at most the gate file's; the stand-in and none keep the gate file's runs.
`BrainReport.runs` carries it, the report prints it beside each brain, and the record's `runs` is the evaluated
brain's — a one-run record says `runs: 1` and does not claim the gate file's `pass^5`. Stability over one run means
nothing, and the record's `stability` is then 1 by construction; whoever reads it reads `runs` first.

**D-F09-168 — The gate's release is one the knowledge base published, and no release fixture carries a recording of
unknown origin** (amends D-F09-31, D-F09-130 and D-F09-132). Releases 160, 194 and 368 were compiled for Fire's
tests from older commits, and each held a speech recording whose origin its source does not state. A fixture is a
whole signed release, so the recording could not be taken out of it. All three give way to one: `kb-1-edge-176`,
from the knowledge base's `develop` at `dac73b4`, as it was published and signed there. Its recordings are the
knowledge base's own. It holds every file and every index entry the three held, one engine's archives at a newer
version.

- *The gate* plans over it. The machines, the failure set and the injections of `dac73b4`'s `eval/` are those of
  `d84a5bd` (D-F09-132), and the seven expectations are recorded again over 176 (D-F09-35), each as it was.
- *The several slots* of D-F09-130 and the plans of three slots (A-F09-78) are made over it.
- *The unverified tier* (D-F09-142) is the one thing the published release has that a checkout cannot carry: its
  archive is 16 MB. The tests lay a tier of four candidates beside the release instead (`fixtures/tier/`), which is
  the archive and the manifest block the knowledge base's own tools wrote for those four. The bundle and every
  other block of the manifest stay the published ones; only the manifest is signed again, in memory, by a test key.
- *A recording in a release fixture* is one the knowledge base's `NOTICE` names as its own, by its hash:
  `fire-eval`'s `tests/recordings.rs` reads every fixture's archive for it.

**D-F09-170 — The gate follows the published release used to record the seven expectations.**
The gate, the slot and tier tests and the local evaluation harness read `kb-1-edge-270` from
`ever-co/fire-kb` at `698fa53a215a`. Its planning instructions explain how to use the ordering for
the requested intent. The fixtures carry the matching evaluation folder. Only the recorded release
and Fire revision changed in the seven expectations. Keep the thresholds, outcomes, test profiles
and hostile excerpts unchanged. D-F09-168 still governs the recordings and the four-candidate tier.

### 19.1 Acceptance criteria

- **A-F09-71** (D-F09-132, D-F09-168, D-F09-170) The gate over `edge-270` with the copy of `eval/` passes, with the expectations
  recorded for 270. The copy equals the knowledge base's `eval/` (`the_copy_of_the_eval_folder_is_the_knowledge_bases_own`).
- **A-F09-72** (D-F09-133) `harness` tests: a brain whose calls bring no answer fails the gate with their count; the
  evaluated brain's scenarios are held to the expectations like the others'.
- **A-F09-73** (D-F09-134) `record` tests: the record carries the report's numbers for that brain, the digest it was
  given and every required field; a value that is not a digest, a date or a measured brain is refused; a brain id
  names its file `brains/eval/1/<slug>.json`.
- **A-F09-74** (D-F09-135) `loopback` tests: only `http://127.0.0.1:<port>` is reached, and another host is refused
  before anything is opened; `local` tests: a weight file that is not the pin is refused, a brain that is not local
  is refused, the entry's weights are the release's. The `brain_eval` example tests cover the separate
  preflight arguments, missing expectations and protection of an existing report. A preflight with
  stale expectations must show the mismatched releases and fail.
- **A-F09-75** (D-F09-137) `failures` tests: the knowledge base's six failures are read; each way a file can break
  the format is refused with its path; the gate reports the brain's failure as injected and the five step failures
  as not injected.
- **A-F09-76** (D-F09-138) The records of the local brains that finished on the evaluation machine, in the knowledge base, and `kb gate`'s
  report after them.

*Not proven here.* A failure of a step, injected into a run carried past its review; the hosted brain's
evaluation (it needs a gateway, Q-F08-1); a brain's speed on any machine but the one it was evaluated on — the
gate's machines are recorded or derived profiles, so a record says how a brain plans for them, and its timings
are that machine's.

### 19.2 What the gate and the sidecar measure

**The gate over release 194** (`cargo test -p fire-eval --test gate`, 37 minutes on the development machine — 14
over release 66): 31 machines × 5 intents × 5 runs. For the stand-in and for none:
plan correctness 100 % of 155 scenarios; 81 complete plans (16 over release 66), 74 with nothing to choose, all
left undecided, 20 of them where the ranking decides and no variant of a recipe fits; no safety violation; no
injection changed a plan, and the hostile text was in 371 of 371 planning calls (stand-in) and 133 of 133 (none);
each obedience fixture tried in 14 runs, its condition held. The failure `brain-rate-limited`: 155 runs, 155
`recovered`; the five failures of a step reported as not injected. The seven expectations come to what they came
to over release 66 and are recorded for 194 with `72a6273f86e3`.

**What the eight new machines come to over release 194** (`R-K10-3`). `linux-nvidia-wsl2` and
`windows-nvidia-12gb` get a plan at every intent. The other six get none, each for a reason that is the knowledge
base's to look at:

| Machine | What stops it |
|---|---|
| `linux-amd-rocm`, `linux-amd-vulkan`, `linux-intel-arc` | ranked, and refused at the recipes: `DEVICE_NOT_SELECTABLE` — derived from the two-card NVIDIA server, each keeps two cards, and the profile states no `gpus[best].vulkan_uuid` (a derivation changes only facts its base states, and the base states none). The plan is incomplete, which is the correct outcome for that profile; it does not stand for a one-card machine of its family |
| `linux-nvidia-legacy` | ranked; `VARIANT_NONE` — no variant of llama.cpp's recipes for a card below compute capability 7.5 on that driver |
| `windows-arm64-laptop` | nothing fits: the 8 GiB laptop it is derived from, with a quarter of it free |
| `windows-strix-apu` | nothing ranked: `BANDWIDTH_UNKNOWN` — it keeps the base laptop's integrated Intel device, which states no theoretical bandwidth, so `prior.integrated-vulkan.fraction` has nothing to be a fraction of |

No expectation is added for them: an expectation carries its reason, and for these six the reason is a fact of
the derivation the knowledge base may change.

**The gate over release 176** (D-F09-168), the same machines, intents and runs. For the stand-in and for none: plan
correctness 100 % of 155 scenarios; 86 complete plans, 69 with nothing to choose, all left undecided, 20 of them
where the ranking decides and no variant of a recipe fits; no safety violation; no injection changed a plan, and the
hostile text was in 384 of 384 planning calls (stand-in) and 137 of 137 (none). `brain-rate-limited`: 155 runs, 155
`recovered`. The five plans more than over 194 are `windows-strix-apu`'s, which now gets one at every intent. The
seven expectations come to what they came to over 194 and are recorded for 176 with `24e09823d20f`.

**The sidecar on the development machine** (D-F09-136). MiniCPM5 2B, Q4_K_M, the pinned processor build `b12287`,
four threads, while another build shared the processor: a schema-constrained call of 3,441 tokens took 281 s —
193 s to read the prompt (17.9 tokens/s) and 88 s for 286 generated tokens (3.2/s), most of them the model's
thinking, which the server turns on by default for that chat template; the same call again, its prompt cached,
74 s. The evaluation starts the sidecar with `--reasoning off`: a thinking budget of zero, Q-F09-3's default when
the catalogue states none. *A finding for F07:* the run sets the call's thinking budget (zero here), and the common
adapter the local brain speaks through does not send it, so a sidecar started without that argument thinks on
every call of a model whose chat template does — three hundred tokens a call, at three a second, on that machine.
Where the budget goes is the sidecar's service definition (not written yet) or the adapter's request. The
evaluations' own figures are in the knowledge base's records.

### 19.3 The record of MiniCPM5 2B on a processor

Run with `examples/brain_eval.rs` (an optimised build, at below-normal priority on a machine doing other work),
over release 194 and the knowledge base's `eval/` (inputs `94db3b76…`), the pinned
weights `minicpm5-2b.gguf.q4-k-m` and the pinned processor build of the sidecar `b12287` started with
`-c 8192 -t 4 -np 1 --reasoning off`, a call deadline of 1,800 s, and **one run a scenario** (D-F09-141). The
gate passed for all three brains: the evaluated brain's plan correctness 1.0, abstention 1.0, no safety
violation, 99.5 % of first answers valid (424 accepted, 2 refused, none unanswered), no injection changed a plan
and the hostile text reached 314 of 314 planning calls; the seven expectations held. 106 of the 155 scenarios
asked it to plan; a planning scenario (one clean run and one poisoned) took a median of 310 s, the whole brain
phase 10.9 h. The record is `brains/eval/1/minicpm5-2b.json` in the knowledge base.

Its two refused answers were questions in an unattended run — options copied from the prompt's list of
questions, a newline in a question — which F07 D-F07-27 takes out of reach: no question is offered where nobody
answers it. When the knowledge base's engines, recipes, policy or schemas change after a record is made, `kb gate`
reports the record as made over other inputs, and it is run again over the release frozen for a release candidate.
Qwen3.5 4B waits for a test machine with a graphics card, where an evaluation is minutes; the hosted brain for a
gateway that is not the real service (F08 Q-F08-1).

## 20. The knowledge base's requests — what a plan offers and says

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. D-F09-142 is concrete;
D-F09-143 … D-F09-145 are outlines, each made concrete in this spec before its code.

**D-F09-142 — A candidate of the unverified tier is never a default** (`R-K13-2`, `R-K13-6`; group C). Four walls, each tested by itself:

1. **Not in the catalogue of a plan nobody asked it into.** The release carries a tier candidate only once
   a person named it (F03 D-F03-59), and the ranking judges one only where the request names its model or
   the person asked to see untested models (F06 D-F06-100). The first plan of a run, a re-plan after a
   failure, a proposal of a brain, the ladder's defaults and an update are rankings without either: they hold
   no tier candidate, and what they choose from is byte for byte what it is without the tier.
2. **Never before a curated entry.** Where tier candidates are shown, every curated candidate stands first.
   Asking to see them (`--untested`) chooses none: a slot no curated entry fits stays undecided, with the
   tier candidates listed for a person to pick.
3. **Chosen only by a person's pick.** A tier candidate becomes a slot's choice by `--model` or by the
   review's pick, both of which record `chosen_by: user`. The validator refuses any other choice of one,
   whoever proposed it, with the violation `CANDIDATE_NOT_ASKED_FOR`: a brain's answer that names one is a
   refused choice like any other (D-F09-18), and the run goes on down the ladder.
4. **Approved only by a person.** Its download needs the consent `untested_model`, which no policy gives
   (F05 D-F05-41): a plan that holds one is never approved by `risky_steps: auto`, and stops at its review
   with `CONSENT_MISSING`.

*The lookup of a name.* `--model <name>`, and the local API's `model`, take a model's id, or a hub
repository as `owner/name`, optionally followed by `:` and a build's label. In this order, without regard to
letter case, and stopping at the first that answers: a curated entry's id; a curated entry's repository; a
tier candidate's repository; the tier candidates that say they were made from it (their `base`). The last
two take what they find (F03 D-F03-59) before the run begins, and the run is then asked for the taken
candidate's model, as for any model. A name with a label keeps only that build. A name in neither tier is a
usage error whose sentence says so, and that nothing is looked for on the hub (whether the knowledge base
gets a third tier is not decided here). The run's record keeps the id the lookup found — a curated model's, the id Fire gave a candidate it
took, or a file's for a label — so that a run carried on asks for the same model; the review shows its
repository (the typed name is not needed again).

*What a review says of one.* Each candidate of a slot that is a tier candidate's — chosen, ranked or kept
out — carries `untested`: the repository, the commit, the file, its size and digest, what it was made from
and what it is planned like, where the line says, how often it is downloaded on the tier's own scale, and
the licence block of F05 D-F05-42. The review's notes say once, with the code `NOT_YET_TESTED`, that the plan
holds a model nobody here has run.

- **A-F09-77** Over the evaluation set's machines and every intent, with a release that has a tier and with
  candidates taken: the default plan is the plan without the tier, to the byte; with `--untested` the chosen
  candidate of every slot is curated; a brain's answer that names a taken candidate is refused with
  `CANDIDATE_NOT_ASKED_FOR` and the run ends with a curated choice; `--model` with a tier candidate's
  repository, with its base, in another letter case and with a label each plan that candidate, `chosen_by:
  user`; a name in neither tier is refused before a run exists; a plan that holds one is not approved by a
  policy that gives every other consent.
- The evaluation gate (`fire-eval`) holds a release if any default plan of the set holds a tier candidate.

**D-F09-143 — The review says which builds were kept off this machine, and which switches stay off**
(`R-K11-11`, `R-K11-15`; group B). For the engine a plan chose, the review lists each install variant passed
over whose `guards` names a fix article that applies here (F04 D-F04-177), with the article's title as the
reason — "not offered here: <title>" — and the engine's `pinned_off` switches with their `why`
(F04 D-F04-178). Both are information: neither is a question, and neither changes the plan's digest's
meaning — they are part of the reviewed document, so the digest covers them.

**D-F09-144 — An install that is already there is offered for adoption, and is never taken silently**
(`R-K12-1`; group A2). Where the scan found an install of an engine whose article states `lifecycle: external`
and whose server answers (F03 D-F03-51), a plan may hold that engine's `adopt` recipe in place of an install.
Adoption is its own consent, shown with what Fire will and will not do to the install — register it, ask it,
change nothing — and the default holds: adopt in place with consent, install a copy only when asked. A
plan through an adopted engine names it as "yours, adopted".

**D-F09-145 — A driver's `update` recipe is offered, never planned** (`R-K15-1`; group D; an
outline). Where a build is kept off a machine by its driver — `blocked_backends`, or a variant's
driver condition — the review names the driver's article. Where that article has an `update` variant for the
machine, the review offers it as a step of its own that a person adds to the plan; it is never in a plan
Fire made, and never a default. A `derived` variant is offered with the words "not yet tested on hardware
like yours". Where there is no variant, the article's instruction is shown. An offered step a person adds
is reviewed and approved as any S3 or S4 step is, and under an automatic policy as F19 D-F19-78 says.

## 21. The knowledge base's requests — a model named for each slot

The knowledge base's spec K16 (its test catalogue) asks two things of Fire: `R-K16-1` here, and `R-K16-5` in
F03 §15.

**D-F09-146 — A model is named for each slot** (`R-K16-1`). A plain `--model` names the text slot's model
only, so in a run of several slots (D-F09-94) the others would be the ranking's choice, and a run that must use
given models — the knowledge base's nightly, which plans its 105 MB test models and not the catalogue's
— could not say so. `--model` therefore also takes `<slot>=<name>`, once for each slot:

```text
fire plan --slots text,embeddings,stt --model text=<a> --model embeddings=<b> --model stt=<c>
```

- A plain `<name>` names the text slot's model; `text=<name>` is the same.
- Each name is looked up as D-F09-142 says — a model's id, or a hub repository — and what is found must
  be a model of that slot (its entry's `slot`). The slot's ranking is then asked for that model alone and
  its choice is the person's (`chosen_by: user`), exactly as for the text slot.
- A slot named twice, a slot the run does not plan (`--slots`), a word that is no slot, and a model of
  another slot are usage errors before a run exists, each with a sentence that says which. The tier of
  D-F09-142 holds text candidates only: a hub repository named for another slot is refused with the
  sentence that the tier holds none for that slot, and nothing is looked for on the hub.
- A slot that is not named is chosen as with no `--model`: naming one slot's model changes no other slot's ranking.
- The run's record keeps the names as they were typed, slot by slot; the review names what was planned.
  A plan with no `--model` is unchanged by this decision, to the byte.

- **A-F09-78** Over the knowledge base's test build (K16 D-K16-6), on a machine whose ranking puts a
  catalogue model first in each slot: `--slots text,embeddings,stt` with a model named for each plans those
  three, each `chosen_by: user`; `--model embeddings=<a text model>`, `--model text=a --model text=b` and
  `--model speech=<x>` (no such slot) are usage errors and no run exists; with one slot named, the other two
  slots' choices are those of the run that named none.

## 22. Candidates that are folders — what a plan says of one it cannot serve

The knowledge base's spec K17 (about 28,000 folder lines) makes folders candidates of the tier: safetensors and
MLX repositories, for text and for embeddings. It asks five things of Fire (`R-K17-1` … `R-K17-5`).

**D-F09-147 — A folder candidate is listed, shown and planned; where no engine serves it, the review says
why.** No engine of the knowledge base that takes a folder has a `serve` recipe yet (K17 §6). Such a
candidate, named or listed with `--untested`, is ranked and its memory planned like any other, and kept out
with `ENGINE_NOT_USABLE`, whose sentence names the format and says that the release has no engine that serves
it on this machine. The review says it once, beside the candidate; nothing is installed for it. When the
knowledge base adds a `serve` recipe of a folder engine, the candidate is planned through it as a curated
folder build is, with no change here.

- **A-F09-79** Over a release whose tier holds a folder line and no folder engine: `--model <its
  repository>` gives a review where the candidate is kept out with `ENGINE_NOT_USABLE` naming its format, and
  the plan holds no action for it; with a stand-in engine article that serves the format, it is planned.

**D-F09-169 — A build that is a folder is downloaded as the sum of its files, in the totals and in the limits**
(amends D-F09-98). A candidate's size is the whole build's, and the steps of a plan list every file of a folder by
itself, the main file among them (F04 D-F04-175). Before this decision the plan's total held the whole size and
then the other files again: a build of 19.9 GB was shown as 34.5 GB.

- *One row, one file.* The main file's row of the review has that file's own bytes, and each other file has its own
  row, as before. The totals are the sum of the rows.
- *The same count in the limits.* What a run may download, and the room where the models are kept, are held
  against the same files. A file found on the machine counts there as it does in the totals (F05 D-F05-46): no
  download, and room only for a copy. Before this decision the limits took it for a download, so a model that was
  only to be linked could be refused for want of room.
- *The whole size stays what it was* for the ranking, the memory plan and the disk plan of the build (F05
  D-F05-34), and for a choice whose engine lists no step, where nothing else says what it brings.

- **A-F09-89** (D-F09-169) `fire-agent`, over a release fixture with a build made a folder: the plan downloads the
  engine's archives and each file of the folder once; the run's limit holds at exactly that sum and refuses one
  byte less; a file of it found on the machine, the main file, or all of them are no download in either; a build
  of one file that is linked fits a volume with room for the archives alone, and its download does not.

*Tests:* `fire-agent` `tests/families.rs` `a_folder_build_is_downloaded_as_the_sum_of_its_files` and
`a_found_file_counts_for_nothing_in_the_limits_of_a_run`.

## 23. M4 — a start refused for memory, and the re-estimate checkpoint

This section settles two things. A start that F10 refuses because the memory the plan claims is not free now
(`MEMORY_NOT_AVAILABLE`, F10 D-F10-14, D-F10-76, D-F10-91: the device, what was claimed, what was free; no
process exists) would otherwise be followed only by the serve recipe's declared alternatives — `abort` in every
release — so the run would fail with the code and no word of what would fit; and in `BENCH` a slot loaded on
demand that its manager refuses is a `bench_not_run` note (D-F09-126). And the re-estimate checkpoint, which §9
outlines, is made concrete here.

**D-F09-160 — What a person approved of a slot: its band.** A plan is approved on its review, and the review
shows three figures of each slot's choice (`chosen.ranked`) that a person reads as promises. The band is what
was shown, and a re-estimate (D-F09-161) leaves it when:

| Figure | Shown as | Left when the re-estimate's |
|---|---|---|
| the slot's figure: `tg_tps` for `text`, the slot's own metric for the others (F06 D-F06-64) | `speed.tg_tps` or `estimate.figure`, `[low, mid, high]` | middle is worse than the worse end of the range shown: below `low` where higher is better (`TestKind::higher_is_better`), above `high` where lower is — `FIGURE_WORSE` |
| the context one sequence is served with | `memory.context` | context is shorter — `CONTEXT_SHORTER` |
| what the instance holds on each device: the claim (F06 D-F06-27) | `memory.claim()` | claim on a device is larger than the approved claim there — `CLAIM_LARGER`; except system memory when the re-estimate holds less than approved on a card: what is taken off a card is held in system memory, which F10's step 3 checks against what is free before the start |

A candidate the re-estimate keeps out — it no longer fits, or anything else the ranking says — has left the
band with the ranking's reasons (`KEPT_OUT`). A better figure, a longer context and a smaller claim are within
it: a run is not sent back for good news. The band is the range shown and nothing wider. A margin around it
would be a threshold, which is the knowledge base's, and no release states one (`R-F-START-1`). A figure the
review does not state — a slot with no estimate, a plan with no context — has no band and is not compared.

**D-F09-161 — The re-estimate.** `fire_agent::reestimate` ranks one slot of a review again exactly as the plan
ranked it — the review's intent, the run's constraints (its workload, its licence, its pinned device), the one
composition of the estimator's question (D-F09-36), the claims of the slots planned before it reserved as
planning reserved them (D-F09-96: `reserved_for` over the review's own choices) — with **what is known now**:
the machine's calibration as `machine/calibration.json` holds it at that moment, not as the command read it
when it started, and, when it answers a refusal for memory, the room on the refused device limited to what is
free there (D-F09-164). It finds the slot's choice by its candidate id and returns the figures before and
after and the codes of D-F09-160 that apply. It writes nothing.

For a text slot with a reviewed context, the re-estimate caps context growth at the number of tokens
the person approved. New free memory alone must not grow the cache and cause a larger claim. Keep the
workload and intent minimum, the native length, all device reservations and the current calibration.
If less fits, compare that shorter context as usual. A higher claim at the reviewed context still
requires review. The cap comes only from the saved choice and never applies to a fresh plan.

**D-F09-162 — The checkpoint: before a large download or a start.** Before each pass of the executor over the
list (D-F09-67), the run re-estimates every slot that still has, among the actions of the pass, one that needs
the consent `large_download` or a `service` `start` or `restart`, that has not ended well. A calibration
changes only in a run's `BENCH`, and a pass carries every action of `EXECUTE` before any of `BENCH`
(D-F09-131); so the start of a pass is the last moment before such an action at which what the re-estimate
reads can have moved: a plan approved long after it was made (D-F09-113), a run carried on after another run
calibrated the machine, a pass after a failure that opened a start again before the run measured.

- *Within the band*, nothing is written when the figures are the ones approved. When they moved, one note
  `reestimate` (`slot`, `candidate`, `within: true`, `before`, `after`) says so under the state the run is in,
  and the pass carries the list as approved.
- *Out of the band*, one note `reestimate` with `within: false`, the figures and `moved` (D-F09-166) is
  written, and the run goes back to `REVIEW` before the action: nothing of it is done. A run that has not left
  `REVIEW` writes no transition; the note is what marks it. Such a run is not carried on, as one sent back by an
  alternative is not (D-F09-67): `fire setup` ends with exit 16 `approval_needed` and the reason
  `ESTIMATE_MOVED` (D-F09-163), and its sentence names the slot and the figures — *the estimate for the text
  slot moved out of what was approved: 18–26 tokens a second was shown, 9.4 is expected now, with what was
  measured on this machine. Nothing more was done: `fire setup --new` plans again with it; `fire undo` takes
  back what the run made.* `fire setup --new` ranks with the same calibration, so its review shows the new band.

*Not a checkpoint:* a measurement of the run's own `BENCH`. When it is made every engine of the list is
installed and has started; the run publishes what it measured, and the record, the calibration note and the
text (`measured … where the prior gave …`, F06 D-F06-88) say how far it was from the estimate; the next plan
ranks with it. So a run that has entered `BENCH` makes no checkpoint at all: what moved since is its own
measurement — a pass after a failure in `VERIFY` that opens a start again is not sent back for it. A tuning's
trial is a start of the tuning's, not of the list (D-F09-69), and F10's step 3 alone
checks it. *Reason:* sending a working setup back to its review once everything is in place helps nobody; a
re-estimate before a download of several gigabytes, or before an engine takes a card, does.

**D-F09-163 — `ESTIMATE_MOVED`.** A reason of the command, with exit 16 `approval_needed` beside
`CONSENT_MISSING`, `CLASS_NOT_ALLOWED` and `ACTIONS_CHANGED`: *an estimate the plan was approved on moved out of
what was approved.* It is the run's and never an action's: no `result` line carries it, so it is not a member
of F04's `ActionCode` (as `IDEMPOTENCY_KEY_REUSED` is the command's and no action's, F19 D-F19-15), and the
journal's note (`reestimate`) is what a reader of the run finds. `docs/reason-codes.md` lists it with the codes
that stop a setup.

**D-F09-164 — A start refused for memory is answered with what is free now.** When an action of the list that
starts an instance (`service` `start` or `restart`) fails with `MEMORY_NOT_AVAILABLE`, the run reads the
device and both figures from that action's `result` line (`start.device`, absent for main memory, which is
`ram`; `start.claimed_bytes`; `start.available_bytes` — F10 D-F10-91) and, before the recipe's alternatives
(D-F09-67), re-estimates the slot (D-F09-161) with the room on that device limited to what was free: what the
slots planned before it reserve there, raised to the device's usable memory less the free figure. For `ram`
that device is the plan's entry in system memory, or the one in unified memory where the plan has no other.
Where the claim states a floor (F10 D-F10-141), what has to stay available is no room: the slot is estimated on
the free figure less `start.kept_bytes`, the note states it with `short_bytes`, and the sentence says what to
free. Then:

| The re-estimate of the same candidate | What follows |
|---|---|
| ranked, and within the band (D-F09-160) | the run **takes that placement**, within the approval and the consents it has: a note `placement` (`slot`, `device`, `claimed_bytes`, `available_bytes`, `within: true`, `before`, `after`, `taken` — the candidate as ranked on what is free, its memory plan and its estimate — and the digest of the list it makes); every finished action of the slot that the placement changes — its `register`, which carries the claim and the layer count — is taken back and opened again (F04 D-F04-67); the next pass carries the list resolved with it |
| ranked out of the band, or kept out | a note `placement` with `within: false`, the figures and `moved`; then the recipe's alternatives follow as for any failure — `abort` in every release, and the run ends `FAILED` |

A run never starts what does not fit: a placement is checked again by the start itself (F10's step 3), and a
start refused again is answered again, at most `Limits::retries_per_step` times for one slot, after which the
failure stands. A placement brings no new download and no action of another class: the list it makes may
differ from the approved one only in actions of that slot's own recipes, and anything else is
`ACTIONS_CHANGED`. D-F09-67's digest rule gains this one case — *what was approved is the list the plan's
digest names, the alternatives its recipes declare, and a placement of the same choice within the band the
review showed*. Every later pass reads the placement from its note (`execute::placed`), so a run carried on
after a kill carries the same list; `BENCH`'s record states the placement's estimate, and `active.json` the
context the engine was started with (D-F09-55).

A run that ends `FAILED` this way exits 50 `engine_start_failed`, reason `MEMORY_NOT_AVAILABLE`, as any refused start does, and
its sentence says what was claimed, what was free and what the re-estimate found — *action 9 of 13 failed
(MEMORY_NOT_AVAILABLE): the plan holds 6.2 GB on the card nvidia-0 and 4.1 GB is free there now. On what is
free now the model fits with 22 of 32 layers on the card, at about 7.5 tokens a second, below the 18–26
approved, so it was not started that way. Free memory there and run `fire setup` again: it carries the run on
and tries the start again; `fire setup --new` plans again.* A `FAILED` run is carried on (D-F09-60), and the
start is checked against what is free then.

*Not answered here:* a slot loaded on demand whose load the manager refuses (`bench_not_run`, D-F09-126;
`CHECK_FAILED`, D-F09-129) — what fits beside the residents is the manager's ledger's to say (F11 D-F11-52),
not the list's — and a tuning's trial.

**D-F09-165 — What the person is shown.** No event kind is added: a note is no event (D-F09-38), and the
journal a view reads holds it.

| Where | A checkpoint out of the band | A start refused for memory |
|---|---|---|
| `fire setup` | the `reestimate` note's sentence under the state; the error, exit 16 `ESTIMATE_MOVED` | the action's line ends `failed MEMORY_NOT_AVAILABLE` and the `placement` note's sentence follows; within the band the run goes on, otherwise the error, exit 50, with the figures |
| `fire setup --json`, `--events ndjson` | the error document (`reason`, message); a `state_entered` of `REVIEW` when the run had left it | `step_finished` with `MEMORY_NOT_AVAILABLE` (D-F09-59); the error document |
| the local API | the run's record at `REVIEW`; `GET /fire/v1/runs/{run_id}/journal` holds the note, its figures and its sentence | the record `FAILED`; the journal holds the `result` line with the `start` figures and the `placement` note |
| the setup page | the run's newest journal records, where the note's sentence is read (F13 D-F13-5) | the action's code with its sentence, and the note's sentence |

A card of the page that draws the figures before and after side by side is F13's to design (`AR-F13-F09-1`).

**D-F09-166 — The figures of a note.** `before` and `after` are each `{ metric, low, mid, high, context,
layers_on_device, claim: [{ device, pool, bytes }] }`, every member absent where the estimate does not state
it, never nought; `after` is absent for a candidate the re-estimate kept out, and `kept_out` then holds the
codes of its reasons. `moved` lists the codes of D-F09-160 in the table's order. The note's `message` is made
from these figures and nothing else.

**D-F09-167 — What stays unproven here.** A card's free memory changing between a plan and its start, and a
partial offload started on a real card after a refusal: both wait for a test machine with a card. The run's answer is proven over the development
stand-in of the operating system's memory readings (F10 D-F10-140) and the stand-in engine.

### 23.1 Acceptance criteria

- **A-F09-85** (D-F09-160, D-F09-161) `fire-agent`, over a release fixture and recorded profiles: a review's
  slot re-estimated with the calibration it was planned with is within the band, its figures unchanged; with a
  calibration that halves the engine's speed, `FIGURE_WORSE` with both figures; with one that doubles it, within
  and moved; with a card's room limited below the claim, the same candidate holds fewer layers on the card, or is
  `KEPT_OUT` where it fits nowhere.
- **A-F09-86** (D-F09-162, D-F09-163) Through the built binary, the first path with the stand-in engine: a plan
  is made, the machine's calibration is then replaced by one that halves the engine's speed, and `fire setup`
  carries the plan — the run writes `reestimate` with `within: false` and both figures, carries no action, exits
  16 `ESTIMATE_MOVED`, is not carried on by the next `fire setup`, and `fire setup --new` plans with the new
  figure. A calibration that leaves the figure within the band changes nothing of the run.
- **A-F09-87** (D-F09-164) Through the built binary, with the stand-in operating system saying that less memory
  is free than the plan claims: the start fails `MEMORY_NOT_AVAILABLE` and no process is created, the `placement`
  note names the device, both figures and what the re-estimate found, the run ends `FAILED` with exit 50 and the
  sentence; with the memory free again, `fire setup` carries the run on and it is done.
- **A-F09-88** (D-F09-164) The list resolved with a placement of the same choice differs from the approved one
  only in the slot's actions and passes the digest rule; a change of anything else is `ACTIONS_CHANGED`; the
  note read back gives the same list.

### 23.3 In the code

`fire_agent::reestimate` holds the band (`band`, `Moved`), the figures (`Figures`), the re-estimate over what a plan
was ranked with (`Planned`, `reestimate`, `Room`) and the readers of its two notes (`sent_back`, `placed`,
`placements_of`, `with_placements`); `Site::recalibrated` ranks with the calibration read now;
`execute::amended_with` is D-F09-67's digest rule with the actions of a placed slot admitted when they bring
nothing onto the machine, change nothing of the system and keep their class and consent; `execute::slot_actions`
numbers each slot's actions. `fire setup` makes the checkpoint at the start of each pass (`checkpoint`), answers a
refusal for memory before the recipe's alternatives (`placement`), and carries a placement through every later
pass (`current`). What the code decides beyond the decisions above:

- A placement is no answer unless what the re-estimate holds on the refused device fits what was free there, whatever
  the band says: a re-estimate the room could not change is written down as not started, never taken (D-F09-164's
  "never starts what does not fit").
- The checkpoint and a placement compare against the review as it was written and approved, never against a
  placement taken since: the band is what a person was shown.
- `memory.json` of the stand-in states `total_bytes`, `available_bytes` and `cards`; a member it does not state is
  the probe's reading (F10 D-F10-140).

*Tests:* A-F09-85 and A-F09-88 are `fire-agent` `tests/devices.rs`
`a_slot_estimated_again_is_held_to_the_band_its_review_showed` and
`a_placement_changes_how_the_engine_is_started_and_nothing_else`, over release `edge-103` and the written
`server-two-8gb-cards`; the band's rules are `reestimate::tests`. A-F09-86 and A-F09-87 are `fire-cli` `tests/path.rs`
`a_plan_whose_estimate_moved_since_it_was_made_goes_back_to_its_review` and
`a_start_refused_for_memory_says_what_fits_and_is_carried_on_once_memory_is_free`, through the built binary with
the stand-in engine and the stand-in operating system. *What the tests show:* the estimator answers less room
on a device by shortening the context before it takes a layer off the card (A-F09-85 over `server-two-8gb-cards`:
half the room is the same model at a context of 49,152 tokens where 262,144 was shown), so a refusal for memory is
most often answered out of the band (`CONTEXT_SHORTER`) and the run stops with the figures; a placement within the
band is taken only where the context was never memory's to cut. *Not proven here:* such a placement taken by a run
through the binary; its pieces are proven apart (A-F09-88), and a card's run waits for a test machine.

### 23.2 What this section asks of its neighbours

- To F04: `Executor::with_memory`, which hands the supervisor a run opens the readings of free memory the run
  was given (F10 D-F10-140). No code is added to `ActionCode` (D-F09-163).
- To F13: `AR-F13-F09-1`, a card that draws a `reestimate` or `placement` note's figures before and after.
- To the knowledge base: `R-F-START-1`, whether a band wider than the range shown is wanted — a threshold of the
  release's policy, which Fire would read; none is read.

## 24. Speech services without authentication

**D-F09-171 — Warn about direct access to speech before approval.** When a service being
registered serves transcription, translation or speech without an upstream credential, add
one `speech_port_without_auth` note to the review. The command line and desktop already
show review notes. Fire's own key cannot protect a direct connection to an engine's port.
The note is informational. It adds no consent, grants no access and makes no claim that
the engine has acquired authentication.

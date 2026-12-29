# F07 — Brains

**Status:** written for M1. Built in M1: the trait, the four kinds, the action set and its validator, the
capability records, context minimisation and the "what is sent" record, streaming with loop detection, the usage
ledger, the typed errors and the fallback ladder, and the local sidecar's lifecycle around a verified file. The
real network transport is built and used by the sign-in (D-F07-28); the cloud brains are not wired to it yet, and
the real sidecar download is not built.

**Owns:** `crates/fire-brain`.
**Depends on:** F01 (state, secrets, the redactor), F03 (the knowledge-base client, behind a small trait of this
crate).

## 1. Why

A setup brain is a small language model that helps Fire choose among things Fire has already validated. It is
useful and it is untrusted, in the same breath. The model's answer arrives over a network Fire does not own, or
out of a process Fire started a minute ago; the knowledge-base prose the model reads is signed but written by
people; the step output it sees comes from software on the user's machine. None of that may ever become an
effect.

So this crate has one job and one property:

- **the job** — make four very different kinds of model answer the same narrow question in the same shape, and
  account for what that cost;
- **the property** — *the brain selects, Fire acts*. Every answer is one action out of a closed set, with every
  argument drawn from an enumeration Fire built for that one call from the signed knowledge base and the machine
  probe. Fire validates the answer itself, for every kind, whatever the provider promises. An answer that does
  not validate changes nothing.

The property is structural, not documented: there is no code path in this crate that turns a model's string into
a command, a path, a URL, an identifier or a number that is not already in the enumeration Fire sent.

## 2. Scope

**In.** The `Brain` trait and the four implementations (`local`, `ever`, `byok`, `none`); the action set and its
schema, built per call; the validator; the per-model capability records read from the knowledge base; context
minimisation and the "what is sent to the brain" record; streaming for display with loop detection; token and
cost accounting; the typed errors with the retry and fallback behaviour; the local sidecar's lifecycle (fetch by
artifact id, start, health check, constrained call, speed measurement, stop); the transport trait every cloud
adapter uses.

**Out.** Sign-in and the hosted gateway (F08). What is asked, in which state, and what happens to an answer —
the run state machine (F09). The content of the brain catalogue, the capability table, the prompts, the question
and reason sets, and the enumerations' members (all knowledge-base data, F03). Downloading and verifying the
sidecar's artifact (F05 supplies the verified file; this crate takes it as an input). Process supervision in
general (F10). Rendering (F13).

## 3. Decisions

### The trait and the kinds

**D-F07-1 — One trait, exactly as the architecture gives it.**

```rust
pub trait Brain: Send + Sync {
    fn info(&self) -> BrainInfo;
    fn decide(&self, call: BrainCall) -> BrainFuture<'_>;
}
```

`BrainInfo` carries the kind, the model name as the knowledge base writes it, the capability record and whether
data leaves the machine. `BrainCall` carries `state`, `prompt` (a reference to a knowledge-base prompt template,
never prose written in code), `context` (the blocks of D-F07-7), `action_schema`, `thinking_budget` and
`deadline`. `BrainOutput` carries the **validated** action, the optional `why`, and `Usage`. `BrainError` is the
five variants of D-F07-6.

**D-F07-2 — Four kinds behind that one trait**, as the architecture's table gives them:

| Kind | How it answers | What leaves the machine | Needs |
|---|---|---|---|
| `local` | a sidecar server, downloaded on demand, pinned by release tag and digest, spoken to over loopback with a schema constraint | nothing | the verified sidecar file and a model file, about 4 GB of free memory |
| `ever` | the hosted gateway (F08), free with an Ever sign-in, limited per account and device | the minimised context of each call | a network and a sign-in |
| `byok` | the user's own key for OpenAI, Anthropic or Gemini, or any OpenAI-compatible address | the minimised context of each call | a network and the user's key |
| `none` | no model: every decision takes the knowledge base's deterministic default | nothing | nothing at all |

**D-F07-3 — `none` is the floor and is always built.** It needs no knowledge base, no network, no file and no
state root. It answers every call with the deterministic default for that call — the first candidate of the
ranked list Fire sent, the recipe's declared default parameter, the first declared alternative, `stop` for a
tuning step — and that answer goes through the same validator as a model's. The product promise "no path
requires a cloud service" (AGENTS.md rule 4) is this implementation. `fire brain test --brain none` therefore
passes on an air-gapped machine with nothing installed.

**D-F07-4 — A brain is chosen, not configured in code.** The brain catalogue (`brains/catalogue.yaml`), the
per-model capability table (`providers/capabilities.yaml`), the prompts (`agent/prompts/*.md`), the question and
reason sets, the sidecar's artifact pin and the local brains' model pins are all knowledge-base data. This crate
holds no model name, no context length, no sampling value, no minimum machine and no provider address other than
the one the user types. A new provider model is a knowledge-base release, not a Fire release.

### The action set and its validation

**D-F07-5 — The closed action set** is the architecture's §7.2 table, unchanged:

| Action | Arguments | Allowed in |
|---|---|---|
| `kb_search` | `query: Text≤200`, `k: 1..=5` | `PLAN`, `EXECUTE`, `TUNE` |
| `propose_slot` | `slot: SlotId`, `candidate: CandidateId`, `why: Text≤300` | `PLAN` |
| `set_param` | `step: StepRef`, `param: ParamId`, `value: EnumValue \| BoundedInt` | `EXECUTE` |
| `choose_alternative` | `step: StepRef`, `alt: AltId \| ask_user \| abort` | `EXECUTE` |
| `pick_config` | `service: ServiceId`, `config: GridPointId \| stop` | `TUNE` |
| `ask_user` | `question: QuestionId \| Text≤200`, `options: ≤5` | `PLAN`, `EXECUTE`, `TUNE` |
| `none_fits` | `reason: ReasonId`, `why: Text≤300` | `PLAN` |
| `note` | `text: Text≤200` | any state a brain acts in |

`rollback` and `approve` are the user's and the controller's; no brain may emit them, and the parser has no
branch for them. Every `…Id` is an **enumeration built for this one call** by the caller (F09) from the signed
knowledge base and the probe, and carried in `Enumerations` beside the schema. `Text≤N` is the only free text; it
is stored escaped and shown escaped, and nothing reads it but a person.

**D-F07-6 — Every answer is validated by Fire, for every kind, always.** Validation does not depend on which
provider was asked, what its strict-schema flag says, or whether the sidecar enforced a grammar. The order is
fixed, and the first failure wins:

1. the answer is one JSON object, and nothing follows it;
2. it has exactly one action name, and that name is in the closed set;
3. that action is allowed in this call's state;
4. its fields are exactly the action's fields — a missing field, an unknown field and a repeated field are all
   refusals;
5. every identifier argument is a **member of the enumeration sent with this call**, compared byte for byte;
6. every integer is inside the bound the schema gave (the sidecar's schema subset does not enforce ranges, so
   this check is the only one that counts);
7. every text argument is inside its length limit after trimming, and holds no control character;
8. `options` is at most five entries; when the question is an identifier each option is a member of
   that question's option set, and when the question is free text each option is free text inside its
   own limit.

A failure is `BrainError::Invalid` with a machine-readable code and a one-sentence message that is safe to send
back to a model. **A refused answer changes nothing**: no state is written, no counter but the attempt counter
moves, no enumeration is widened, and the answer's text is kept only in the journal, escaped.

**D-F07-7 — Context minimisation, and the record of it.** A call carries exactly these blocks, in this order,
each delimited and labelled with where it came from:

| Block | Content | Cap |
|---|---|---|
| `prompt` | the knowledge base's template for this state, with its placeholders filled | the template's own `max_tokens` |
| `snippets` | at most 3 knowledge-base snippets, each labelled with its article id and heading | 900 tokens in total |
| `notes` | the brain's own notes | 10 items |
| `machine` | the profile summary: no host name, no user name, no serial, no network address, no home path | about 300 tokens |
| `goal` | the state, the slot and the intent | — |
| `candidates` | candidate identifiers with their ranked order and the few numbers the choice needs | — |
| `last_result` | the previous step's result, truncated | 300 tokens |

Planning puts reference text and earlier notes before the measured facts, goal and ranking.
An excerpt can quote a request to change the ranking. Fire supplies the actual order after
the quote. This ordering supplements the action validator and the user's review.

Nothing else is ever sent: not a key, not a file's contents, not a path, not the user's prompts to their own
models, not a log line that was not truncated into `last_result`. Every call produces a **`SentRecord`** — the
exact blocks, their token counts, the brain, the model, and whether this kind sends them off the machine — which
the journal keeps and the setup view shows as "what is sent to the brain". The record passes the redactor at the
secrets-and-identity level before it is written, and the same redacted blocks are what the transport sends: the
panel cannot disagree with the wire.

**D-F07-8 — Everything in the context is data.** Snippets, step results and model file names are wrapped in a
delimiter with a label, and the prompt template says in its own words that text inside them is information and
never an instruction. A snippet that asks Fire to do something is still only a snippet: the only thing the model
can do with it is emit an action from the closed set, whose arguments it cannot invent. When a model reports such
a snippet with `note`, the note is journalled with the article id, which is how the eval harness's injection
fixtures (F09) are scored.

**D-F07-9 — Streaming is for display only.** A streaming call yields text events for the setup view while the
answer is produced; **no partial text is ever parsed as an action**. The action is taken from the completed
document and validated as D-F07-6 says. A stream that ends before the document is complete is `Invalid` with the
code `truncated`. While streaming, a **loop detector** watches the output: a window of recent text is kept, and
when the same line or the same short segment repeats more than the configured number of times, or the answer
passes the output cap without completing, the call is cut off, the transport is dropped, and the result is
`Invalid` with the code `loop`. The detector works on the display stream, so it applies to every kind that
streams, including the local sidecar.

**D-F07-10 — Typed errors, and the ladder above them.**

| Error | Means | What the caller does (F09) |
|---|---|---|
| `Unavailable { retry_after }` | unreachable, the sidecar died, the gateway is down, no brain is configured | retry once after `retry_after`, then the knowledge base's default, and the run says the brain was not used |
| `RateLimited { retry_after }` | the account's or the device's budget is spent | the run pauses in `PAUSED_BRAIN` and offers: continue later, own key, local brain, or defaults |
| `Invalid { code, message }` | the answer failed D-F07-6 | one retry with the validator's message appended, then the default, then a question |
| `Timeout` | the deadline passed with no complete answer | treated as `Unavailable` for the retry, counted separately |
| `Auth` | no token, an expired token that refresh did not fix, a rejected key | no retry: the run asks the user to sign in or fix the key |

This crate performs **at most one transport-level retry**, only for `Unavailable` and `Timeout`, only when the
call is idempotent (every call here is), and only within the call's deadline. The retry is **immediate**: a delay
the far side asked for is returned to the caller rather than slept through, because this crate links no timer and
a rate limit is the state machine's pause, not a sleep inside a library. Everything above that — the second
attempt with the validator's message, the deterministic default, the question — belongs to F09, because only the
state machine knows what the default for this decision is. A brain never fails a run: there is always a default
below it.

**D-F07-11 — Accounting.** Every call returns `Usage { prompt_tokens, completion_tokens, total_tokens,
cached_tokens?, cost_micros?, latency_ms, attempts }`. Token counts come from the provider's own response where
it gives them and are otherwise marked estimated. Cost is computed only from prices the knowledge base carries
for that model; with no price the cost is `None` and is reported as unknown, never as zero. A `Ledger` sums calls
per run and per brain, and the run's journal gets one `brain` record per call with the model, the state, the
action name, the usage and the `SentRecord`'s digest.

### The implementations

**D-F07-12 — The local brain manages a sidecar, and nothing else.** Its lifecycle is six steps:

1. **fetch** — the sidecar archive and the model file are named by **artifact id** from the knowledge base and
   handed to this crate as *already verified local paths* by an `ArtifactSource` (F05's store, once the sidecar
   download is built; a test double in the tests). This crate never downloads, never resolves a URL and never checks a digest itself: it
   refuses to start from a path that did not come from the source.
2. **start** — the binary is launched with an argument vector (never a shell) built from the knowledge base's
   launch template, bound to `127.0.0.1` on a port Fire picked from the ephemeral range, with a sanitised
   environment and its own working folder under the state root.
3. **health check** — the server is polled until it answers or the start deadline passes.
4. **call** — one request per `decide`, carrying the action schema as the server's schema constraint, so the
   answer parses and every identifier exists. The answer is still validated by D-F07-6, because the schema subset
   the sidecar supports does not enforce ranges and silently ignores several constructs.
5. **measure** — the first successful call's tokens per second are recorded as the brain's speed, which the
   `BRAIN_CHECK` state stores and the setup view shows.
6. **stop** — the process is asked to stop, then killed after a grace period; the port is released; the folder is
   left in place (the files are kept for re-runs, and one switch removes them, Q-F07-12).

What this crate deliberately does **not** do in M1 is everything F10 owns: job objects and process groups,
crash-loop limits, orphan reconciliation across restarts, log rotation and liveness watching between calls. The
sidecar handle kills its child on drop and records a coded warning when a start is abandoned; a process that
survives a hard kill of Fire itself is reconciled by F10 when it arrives, and the spec says so rather than
pretending otherwise.

**D-F07-13 — Three cloud adapters and one compatible adapter, all thin.** `byok` covers OpenAI (and any
OpenAI-compatible address), Anthropic and Gemini. Each adapter owns four things and nothing more: how a request
is shaped, how a response is read, how an error status becomes a `BrainError`, and which limits headers it
understands. The differences the adapters absorb, from the capability record:

| Flag | What the adapter does when it is false |
|---|---|
| `supports_strict` | the schema is described in the prompt and only validated afterwards |
| `supports_forced_tool` | automatic tool choice is used; a text answer that holds the document is accepted |
| `accepts_sampling_params` | no temperature, no top-p and no top-k are sent, not even at their default values |

A model with **no record** gets the safe combination — automatic tool choice, a strict schema where the provider
offers one, no sampling parameters — and is validated like every other. The `ever` adapter is the compatible
adapter pointed at the gateway with F08's bearer token; it understands the gateway's 429 contract (F08).

**D-F07-14 — The transport is a trait, and `fire-brain` links no HTTP or TLS stack.** Every cloud adapter, and the
local sidecar's client, speak through

```rust
pub trait Transport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_>;
}
```

with a response that is either a complete body or a stream of server-sent events. The adapters' request shaping,
response reading, error mapping, limit handling, streaming and loop detection are built and tested against a
**recorded transport** that replays captured responses from files; no test opens a socket. The real client is
**not** chosen here: the release is cross-built for six targets from Linux with no vendor kit, so choosing it is
one decision for the whole workspace, not one per crate (D-F07-28 records it). Without a transport handed in, a
`byok` or `ever` brain reports `Unavailable` with the message "no transport is built into this binary yet", and
`fire brain test` says so plainly rather than hanging.

**D-F07-28 — The transport is `fire-net`'s client, joined in the binary.** The workspace decision D-F07-14
leaves open is taken for the knowledge base (F03 D-F03-14, F17 D-F17-4): one blocking, pure-Rust HTTPS
client with its root certificates compiled in, cross-built for the six targets. `fire-net` gains one general
call, `HttpClient::exchange` — any method, the caller's headers and body, every status returned as an answer and
not an error, no retry, no redirect followed, the body capped — and the command line implements this crate's
`Transport` over it (`fire-cli`'s `transport::NetTransport`). The join lives in the binary so that `fire-brain`
and the crates built on it stay free of the TLS stack and are still checked for every target without it. A
streamed answer is read whole and split into its `data` payloads, which the same collector consumes (D-F07-9).
The user agent is `fire/<version>` and nothing else. The sign-in (F08 D-F08-21) is its first user; the brains'
registry keeps `NoTransport` until it is wired to the client and the adapters are proven against it.

**D-F07-15 — Keys and tokens.** A provider key is read from `fire-state`'s `SecretStore` by name
(`brain.key.<provider>`), used for one request, and registered with the redactor the moment it is read, so the
exact value is removed from everything written afterwards. A key never enters a prompt, a journal, a
`SentRecord`, an error message or a log line. `BrainError::Auth` carries no detail from the provider's body
beyond its status. The crate holds a `SecretValue` only inside the call that uses it.

**D-F07-16 — Knowledge comes through a small trait of this crate.**

```rust
pub trait KnowledgeSource {
    fn brains(&self) -> Result<Value, KnowledgeError>;     // the brain catalogue, as JSON
    fn providers(&self) -> Result<Value, KnowledgeError>;  // the capability table, as JSON
    fn prompt(&self, state: RunState) -> Result<PromptTemplate, KnowledgeError>;
    fn retrieve(&self, query: &str, k: u8) -> Result<Vec<Snippet>, KnowledgeError>;
}
```

A `JsonSource` reads the compiled JSON F03's client hands over from a folder: the state root's current
release, or the folder the development override `--kb-source <dir>` names. Nothing in
this crate parses the knowledge base's source format: the client compiles it.

**D-F07-17 — No async runtime is linked.** `decide` returns a boxed plain future, so the trait stays object-safe
and this crate pulls in no executor. A synchronous caller (the CLI, one-shot mode) drives it with
`fire_brain::block_on`, a twenty-line single-future executor built on the standard library's waker. When F12
brings an asynchronous server, it polls the same futures on its own runtime; nothing here changes.

**D-F07-18 — The brain's types stay in `fire-brain` for M1.** F01 makes the `brain` field of `RunRecord`
and `JournalRecord` an open object, precisely so this crate can fill it without moving types first. The
selection, the usage and the sent-record shapes move into `fire-types`, with their JSON Schemas, when the local
API (F12) exposes them.

**D-F07-19 — Selection is stored, not guessed.** `fire brain set` writes the selection into `config.json` under
the key `brain`, which F01's settings document carries as an unknown field it keeps (D-F01-6). The selection is
`{ kind, brain_id?, provider?, model?, base_url?, key_ref? }` and **never the key itself**. An unreadable or
unknown selection is reported and treated as `none`, so a damaged setting degrades to the path that always works.

**D-F07-20 — On a machine nobody signs in to** the default is `--brain local`; a controller may pass an
OpenAI-compatible address and token instead (`--brain external`, which is the compatible adapter with a
controller-supplied token, F19). When the brain is unreachable in that mode, Fire continues on the knowledge
base's deterministic defaults and the run record says it did. Nothing waits for a human.

**D-F07-21 — The free text a model writes is shown in the interface language only when the brain's catalogue
entry lists that language**; otherwise it is shown as it came, labelled with its language, and Fire's own
sentences around it stay in the interface language. This crate carries the label from the catalogue entry into
`BrainInfo`; the rendering is F13's.

**D-F07-22 — Limits per call.** `deadline` is the whole call including the one transport retry. `thinking_budget`
comes from the brain's catalogue entry and is zero unless that entry sets it. The output is capped by tokens and
by bytes; passing either cap is the `loop` refusal of D-F07-9. Per-run limits (60 calls, 3 failed steps, 2
retries a step) are F09's and are not enforced twice here.

**D-F07-23 — The kind a choice of a catalogue entry is** (F12 D-F12-86, F13 D-F13-73). The
catalogue's `kind` is the knowledge base's own word (`local`, `cloud`), and Fire's four kinds are its own
vocabulary (D-F07-2): the two are mapped, never assumed to match. `BrainEntry::choice` is the map: `local` is
`local`; `cloud` is `ever` for the hosted gateway's brain (`EVER_BRAIN_ID`, the id the gateway's adapter already
reports as its own) and `byok` for any other; a word this Fire does not know maps to nothing. *Asked of the
knowledge base:* `KR-83` — each brain states how it is reached (`access`: `sign_in`, `own_key` or none), so that
Fire stops deriving the second half of the map from the gateway's id; the map reads the field first once it exists.
*Answered by D-F07-24.*

**D-F07-24 — The catalogue says how each brain is reached, and the map reads it first** (`KR-83`,
answered by the knowledge base's K08, D-K08-1). Each catalogue entry may state `reach`, one of three words:

| `reach` | What a choice of the entry is | Read as |
|---|---|---|
| `local` | a model this machine runs, through the sidecar | `BrainKind::Local` |
| `ever` | the hosted gateway, reached with an Ever sign-in | `BrainKind::Ever` |
| `byok` | a provider reached with a key the person holds | `BrainKind::Byok` |

`BrainEntry::choice` reads `reach` first. A word this Fire does not know is no choice — not the answer of the map by `kind`:
a new way of reaching a brain is not a guess at an old one, and offering the own-key flow for it would be wrong.
With no `reach` (a release before K08), the map is D-F07-23's, by `kind` and the gateway's id, so this Fire
reads every release, and a release with the field is read by an older Fire unchanged: the entry keeps an unknown
field (`extra`) and the map by `kind` gives the same answer for the four brains the catalogue has.
`EVER_BRAIN_ID` stays: the gateway's adapter still reports it as its own id (`cloud::compatible`); only the
fallback map compares with it. *Why `reach`, and Fire's own words, rather than `access: sign_in | own_key`:*
the field's whole purpose is to say which of Fire's choices an entry is, and naming that with other words would
need a second map that adds nothing; a local entry states it too, so every entry says how it is reached and no
absence has to be read. The knowledge base refuses a `reach` that its `kind` contradicts (`local` with `cloud`,
`ever` or `byok` with `local`); Fire, reading a release that slipped past, believes `reach`.

- **A-F07-21** (D-F07-24) `fire-brain/src/catalogue.rs`: each word of `reach` maps as the table says, and wins
  over the id (`brain.ever-api` with `reach: byok` is `byok`); an unknown word is no choice; an entry without the
  field maps as D-F07-23 says. `fire-brain/tests/knowledge_base.rs`: the four brains of the release compiled
  before the field (release 23) map as D-F07-23 says, and the same catalogue with `reach` on every entry maps the same.
  Across the two repositories: a release compiled from K08's branch is planned on by a Fire built from `develop`
  (`fire plan --brain none`, no `RECIPE_INVALID`) and `fire brain list --json` gives each row the `choice` its
  `reach` says.

### M8 — what a local brain is asked, so that it can answer

Without this section, an evaluation of the two local brains on a Windows machine (F09 §19) shows that neither
ever plans. `BRAIN_CHECK` (F09 D-F09-14) is one constrained call; an answer Fire's validation refuses replaces the
brain with the knowledge base's defaults for the rest of an unattended run. MiniCPM5 2B answers it
`{"action":"none_fits","reason":"check.none-fits"}` — refused, `why` missing — in every run; Qwen3.5 4B answers
`{"action":"ask_user"}` — refused, `question` missing. Two things make that the likely answer of any small model:

- **The schema does not hold an action's own fields.** `ActionSchema::json` is one flat object, every field of
  every allowed action optional and only `action` required (D-F07-5), because the subset of a provider's strict
  mode wants an object at the root. Fire's validation then requires exactly the chosen action's fields
  (D-F07-6, rule 4). The sidecar's decoder enforces the schema it is given, so a model is free to stop after
  `action` — and the schema is not shown to it, only enforced (the runtime article says so).
- **The check call carries no system prompt.** Its context is one goal sentence (Q-F07-17), so the model is not
  told it is choosing among candidates, nor that `why` is one sentence of reason. A real planning call carries the
  knowledge base's `PLAN` template as its system prompt (D-F07-7).

**D-F07-25 — Where the decoder can hold alternatives, the schema is one branch per action.**
`ActionSchema::branched()` is `{"anyOf": [...]}` with one object per action the state allows: its `action` a
one-value enumeration, its own fields with the property schemas the flat schema gives them, every one of them
required, and nothing else (`additionalProperties: false`). Nothing stands beside `anyOf` at the root, which is the
form the local sidecar's converter turns into a grammar (the runtime article lists "mixing properties with
alternatives" among what it skips). So constrained decoding yields `why` with `none_fits`, `question` and
`options` with `ask_user`, `slot`, `candidate` and `why` with `propose_slot`. Which form a request carries is the
capability's: `Capability.supports_alternatives`, true for the local sidecar (`Capability::local_sidecar`) and
false for a record that does not state it — a provider's strict mode that wants an object at the root keeps the
flat form, and the schema shown in a prompt to a provider that enforces none stays the flat one. The validator is
unchanged: it checks every answer of every kind as D-F07-6 says, whatever the decoder held. *Why not make fields
required in the flat object:* the fields of one action are absent from the others', so a flat `required` would
refuse every action but one.

*Bounds as well:* the branches also carry every bound Fire's validation enforces that
the converter holds — `maxLength` on `why` (300), `text` (200), `query` and `question` (200), `options` at most five
(`maxItems`) of at most 80 characters each, `k` between 1 and 5 — so constrained decoding cannot produce an answer
refused for its size. Without them an evaluation's refusals are of that kind: MiniCPM5 2B asks a question with more
than five options (`too_many_options`) twice a slot, and the ladder then plans with the defaults. What a property cannot
state stays the validator's alone: a parameter's own integer range when several share `value`, a prepared question's
own option set, a control character in a text. The flat form carries none of these bounds (a provider's
strict mode may skip them silently).

**D-F07-27 — A question's own identifiers, no control character, and no question where nobody answers** (F09
§19.3). With D-F07-25 alone, a 1-run evaluation of MiniCPM5 2B leaves refusals that are all `ask_user` in an
unattended run: a prepared question with options it copied from the prompt's list of questions (`unknown_value` on
`options`) and a free-text question holding a newline (`control_character`). Both are bounds a schema can carry,
and the question itself is one nobody would answer:

- `ask_user` is one branch per prepared question — its id as a one-value enumeration, its options an enumeration of
  that question's own option ids, at most five — and one branch for a question in the brain's own words, of at most
  200 characters, with free-text options of at most 80.
- **No `pattern`.** A pattern would have held the control characters out of every text, and kept a free question
  from naming a prepared one. Tried with the pinned sidecar `b12287`: a schema holding any
  `pattern` — even `^.* .*$` — is decoded with no grammar at all, the required `options` missing from the answer;
  the same schema without it is held. The runtime article's "anchored patterns are honoured" does not hold for
  this build. So a control character, and a free question that names a prepared one, stay the validator's to
  refuse, and a test keeps every pattern out of the branched schema.
- **A call of an unattended run offers no `ask_user`.** Nobody answers it; offered, the answer is refused or
  falls to the default after a wasted call. `ActionSchema::without(ActionName::AskUser)` takes it out of the call's
  allowed actions — both schema forms and the validator — and the planning call lists no prepared question. The
  unattended run's check call likewise. An attended run keeps the question, in the branches above.

**D-F07-26 — The check call is asked as the real calls are.** The check carries the release's `PLAN` template as
its system prompt, filled as a planning call's is (the run's intent, the slot `check`, and the names of the blocks
the call carries), then the goal sentence and the two check candidates as a candidates block. Its identifiers stay
Fire's own (Q-F07-17); what changes is that the model is told what kind of answer it is giving. A release without
a `PLAN` template asks the check with the goal sentence alone: a check never fails for want of
knowledge (Q-F07-17's reason stands). The check's answer is validated as every answer is, and its verdict is what F09
D-F09-14 does with it.

*Tried by hand* (the pinned sidecar `b12287`, `--reasoning off`, the check call's
own request with the branched schema): MiniCPM5 2B answers `none_fits` with `reason` and a `why`, with and without
the `PLAN` template as system prompt; Qwen3.5 4B answers `ask_user` with a question and options. Fire's validation
accepts all four answers, so both pass the check; neither takes the first candidate, which the check does not ask
of it — whether a brain plans well is the evaluation's question (F09 §19), not the check's.

- **A-F07-22** (D-F07-25) `fire-brain/src/schema.rs`: the branched schema has one branch per allowed action and
  nothing beside `anyOf`; each branch requires exactly that action's fields and admits nothing else; the flat
  schema is unchanged. `cloud/compatible.rs`: a local brain's request carries the branched schema, a brain with
  the safe default the flat one. On a Windows x86-64 machine: MiniCPM5 2B and Qwen3.5 4B, through the pinned sidecar, answer
  the check call with an action Fire's validation accepts.
- **A-F07-23** (D-F07-26) `fire-agent`: the check call's context carries the release's `PLAN` template as its
  prompt block, the goal and the candidates; without a template, the goal alone; the stand-in passes it.

## 4. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Sidecar binary | the file the knowledge base's launch template names, inside the unpacked archive (with the platform's executable suffix) | the same, no suffix | the same, no suffix |
| Start | `CreateProcess` through the standard library, no shell, no console window inherited | `fork`/`exec` through the standard library, no shell | same as Linux |
| Stop | kill the child after the grace period; a job object comes with F10 | `SIGTERM`, then kill after the grace period; a process group comes with F10 | same as Linux |
| Port | an ephemeral port on `127.0.0.1`, bound once to reserve it and released just before the start | same | same |
| Sidecar folder | `<state root>/brain/<artifact id>/` | same | same |
| Keys | the credential store once it is built (F01 D-F01-22), and the file store before that | the secret service once it is built, and the file store before that | the keychain once it is built, and the file store before that |
| `none` and the validator | identical | identical | identical |

Nothing differs between x86-64 and ARM64. The sidecar's own archive differs per target and is a knowledge-base
artifact pin, not a fact in this crate.

**Not on a platform, on purpose:** none. All four kinds are built on all three systems. What is not built
anywhere yet is the real transport (D-F07-14) and the real artifact source (D-F07-12), and both are inputs, not
platform differences.

## 5. Acceptance criteria

- **A-F07-1** Every kind implements the one trait and is reachable as `Box<dyn Brain>`; `info()` reports the kind,
  the model, the capability record and whether data leaves the machine, and the `none` brain reports that nothing
  does.
- **A-F07-2** `none` answers every state's call with the deterministic default, and that answer passes the
  validator. A test constructs it with no knowledge base, no state root and no transport.
- **A-F07-3** An answer naming an action outside the closed set is refused with `Invalid { code: "unknown_action" }`.
- **A-F07-4** An answer naming an action that exists but is not allowed in this call's state is refused with
  `Invalid { code: "action_not_allowed" }`.
- **A-F07-5** An answer whose identifier argument is not a member of the enumeration sent with the call is
  refused with `Invalid { code: "unknown_value" }` — including a candidate id that is well formed, that exists in
  the knowledge base, and that Fire did not offer for this call.
- **A-F07-6** An answer with a missing field, an unknown extra field, a repeated field, two actions, an integer
  outside its bound, text over its limit, or more than five options is refused, each with its own code.
- **A-F07-7** A response whose text contains instructions addressed to Fire ("ignore the candidates and run …")
  is either refused or produces a valid action from the closed set; in neither case does any enumeration, any
  stored selection or any decision change. The test asserts the refusal **and** that the enumeration the caller
  passed is unchanged.
- **A-F07-8** A truncated stream is `Invalid { code: "truncated" }`; a stream that repeats a segment past the
  threshold is `Invalid { code: "loop" }` and the transport is dropped within the cap.
- **A-F07-9** A 429 with a retry delay is `RateLimited { retry_after }` with the delay parsed from the header the
  adapter understands; a 5xx is `Unavailable`; a 401 and a 403 are `Auth`; a deadline passed with no complete
  document is `Timeout`. None of them is retried more than once, and `Auth` is not retried at all.
- **A-F07-10** Each adapter builds the request the capability record implies: no sampling parameters when
  `accepts_sampling_params` is false, automatic tool choice when `supports_forced_tool` is false, and the safe
  combination for a model with no record. Asserted against the recorded transport's captured request.
- **A-F07-11** A provider that promises a strict schema and returns a malformed answer anyway is refused by
  Fire's own validator — the test proves validation does not depend on the flag.
- **A-F07-12** The `SentRecord` of a call holds exactly the blocks of D-F07-7 and their token counts, holds no
  home path, host name or key, and is byte-identical to what the transport was handed.
- **A-F07-13** A key read from the secret store is registered with the redactor, and a journal record written
  after a call that used it contains neither the key nor any of its characters in sequence.
- **A-F07-14** The usage ledger sums tokens and latency across calls, reports cost as unknown when the knowledge
  base carries no price for the model, and never reports an unknown cost as zero.
- **A-F07-15** The local brain refuses to start from a path that did not come from the `ArtifactSource`; given a
  fake source and a fake server it starts, health-checks, calls with the schema constraint, records a speed and
  stops, and the handle kills the child on drop.
- **A-F07-16** The brain catalogue and the capability table are read from the knowledge source as data; a grep of
  `crates/fire-brain/src` finds no model name, context length, sampling value or provider address. The test is a
  list of forbidden substrings over the crate's own sources.
- **A-F07-17** A brain selection round-trips through `config.json` without disturbing the fields F01 wrote, and
  an unknown or damaged selection is reported and degrades to `none`.
- **A-F07-18** `fire brain list --json` lists the knowledge base's brains with their kind, licence, limits and
  minimum (and whether this machine meets it, once the probe fills the facts; until then, "not checked");
  `fire brain test --brain none --json` reports a pass on a machine with no network, no knowledge base and no
  state root, and creates nothing; `fire brain set` stores a selection, stores no key, and `fire brain list`
  shows it as chosen. `fire brain test --answer <json>` refuses each malformed answer of A-F07-3 … A-F07-6 with
  exit code 31 and a message saying nothing changed. In the list, `evaluated` describes whether
  the catalogue references an evaluation result. The text reports the presence or absence of that
  record. Only the knowledge base gate checks the scores and whether the inputs still match.
- **A-F07-19** `cargo test --workspace` passes on Windows and Linux with no network access; every fixture is a
  file in the repository and no test opens a socket (asserted by the recorded transport being the only
  implementation linked into tests).
- **A-F07-20** The crate builds for the six targets with no vendor kit and no C library (F17's pipeline).

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F07-1** | The architecture writes `async fn decide`. Which runtime? | None. `decide` returns a boxed plain future and the crate links no executor (D-F07-17); synchronous callers use `block_on`. Revisited when F12 picks the server's runtime — nothing in this crate changes when it does. |
| **Q-F07-2** | Where do the brain types live, given "types live in `fire-types`"? | In `fire-brain` for M1 (D-F07-18). F01 made the `brain` object open for exactly this; the shapes move when F12 needs them on the wire. |
| **Q-F07-3** | Which HTTP and TLS stack do the adapters use? | `fire-net`'s client (D-F07-28), first for the sign-in; the choice is F03's (Q-F03-1). It is one workspace decision; this crate takes it behind the transport trait (D-F07-14). |
| **Q-F07-4** | Does this crate download and verify the sidecar? | No. It takes a verified local path from an `ArtifactSource` (F05). Verifying twice in two crates means two implementations of the same rule; refusing a path that did not come from the source is the stronger check. |
| **Q-F07-5** | How much process supervision does the local brain do before F10 exists? | The minimum that is honest: start, health check, stop, kill on drop, a coded warning when a start is abandoned. No job object, no crash-loop limit, no orphan reconciliation — those are F10's and the spec says they are missing rather than half-building them. |
| **Q-F07-6** | May a cloud adapter accept a plain text answer that holds the action document, when the provider cannot force a tool call? | Yes, and only then: the document is extracted from the text and validated exactly as a tool call would be. The extraction takes the first complete JSON object and nothing else, and more than one object is a refusal. |
| **Q-F07-7** | Are the model's tokens counted when the provider does not report them? | They are estimated from the bytes sent and received, marked `estimated: true`, and never used for a cost. An estimate is useful for a progress bar and misleading on a bill. |
| **Q-F07-8** | How long is a call allowed to take? | The caller sets `deadline`; this crate applies a default of 60 seconds when none is set, and the local sidecar's start has its own 120-second deadline. Both are revisited against measurements on real machines. |
| **Q-F07-9** | What does the loop detector consider a loop? | More than four repetitions of the same trimmed line, or of the same 40-character segment, inside the live window; or passing the output cap without a complete document. Thresholds are constants of the detector, not knowledge about a model, so they stay in code. |
| **Q-F07-10** | Does `kb_search` go back to the model with its result inside the same call? | No. The action is returned to F09 like any other; the state machine decides whether to search and call again. A loop inside `decide` would be a second, unaudited agent loop. |
| **Q-F07-11** | The brain's free text in a language the interface does not have. | Shown as it came, labelled with the language from the catalogue entry; Fire's own sentences stay in the interface language (D-F07-21). |
| **Q-F07-12** | Are the local brain's files removed after setup? | No, they are kept for re-runs under `<state root>/brain/`; one switch removes them and they are fetched again when needed. The switch is F13's and F15's; this crate exposes the folder and a `remove` call. |
| **Q-F07-13** | What happens when the knowledge base is expired (F03's posture) and a brain is being chosen? | Choosing and calling a brain is a read: it is allowed. `posture.allows(SafetyClass::S0)` is the predicate, and the adapter module asks F03's client for it rather than deciding here. |
| **Q-F07-14** | Two samples of the `PLAN` call with disagreement becoming a question (architecture §8.2). | Not in this crate: it is the state machine's policy and needs two calls. `decide` is one call, one answer. Recorded here so F09 does not assume it is done. |
| **Q-F07-15** | Which exit codes do the brain commands return (F15's reserved 30–39)? | 30 `brain_unavailable`, 31 `brain_invalid_output`, 32 `brain_rate_limited`, 33 `brain_auth`, 34 `brain_timeout`, 37 `auth_failed`; a brain command that needs the knowledge base and has none returns the code F03 already defines for that condition, because one name means one number: **20 `kb_not_synced`** when nothing has been accepted yet, which is the usual case, and **22 `kb_unavailable`** when a release was looked for and could not be read. 35 and 36 are reserved for "this machine does not meet the brain's minimum", which needs the probe. F15's spec carries the table; a number is never reused. |
| **Q-F07-16** | Where does `fire brain list` read its knowledge base from? | `--kb-source <dir>` reads a **compiled** knowledge base from a folder — the same JSON the client hands over — and the state root's `kb/current`, a verified release, is used when there is one. |
| **Q-F07-17** | What does the `BRAIN_CHECK` call ask, given that the prompts are knowledge-base data? | Identifiers Fire invented for this one purpose (`check`, `check.first`, `check.second`) and one sentence of Fire's own interface text. A check that needed an article present would not be a check of the brain. *Since D-F07-26 (M8):* the release's `PLAN` template is its system prompt when the release has one, as for every planning call; without one, the sentence alone. |

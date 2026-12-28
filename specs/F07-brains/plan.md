# F07 — plan

How [spec.md](spec.md) is built. One crate, `fire-brain`, synchronous to link (no runtime) and asynchronous to
call (plain futures). `#![forbid(unsafe_code)]`: nothing here talks to the operating system except through the
standard library's process and socket types.

## Crate and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-brain` | `fire-types`, `fire-state` | `serde`, `serde_json`, `thiserror`; `tempfile` in tests only |

No HTTP client, no TLS, no executor, no YAML parser, no vendor kit, no C library (D-F07-14, D-F07-16,
D-F07-17). The crate cross-builds for the six targets with what the workspace already has.

## Modules

| Module | Contents |
|---|---|
| `lib.rs` | the crate's rules, the re-exports, `block_on` |
| `brain` | the `Brain` trait, `BrainInfo`, `BrainCall`, `BrainOutput`, `BrainFuture`, `BrainKind` |
| `error` | `BrainError`, `InvalidCode`, `RetryAdvice` |
| `action` | the closed action set: `Action`, `ActionName`, `ActionArgs`, which actions a state allows |
| `schema` | `ActionSchema` and `Enumerations`: the JSON Schema built per call from the enumerations, inside the subset the sidecar's converter supports |
| `validate` | `Validator`: the eight ordered checks of D-F07-6 |
| `context` | `ContextBlocks`, `Block`, `PromptTemplate`, `PromptRef`, token counting and the caps |
| `record` | `SentRecord` and its digest; the redaction pass before it is written |
| `usage` | `Usage`, `Ledger`, `Price`, cost from knowledge-base prices only |
| `stream` | `StreamEvent`, `StreamCollector`, `LoopDetector` |
| `transport` | `Transport`, `HttpRequest`, `HttpResponse`, `Body`, `Sse`, `TransportError`; `RecordedTransport` (tests and `--kb-source` demos) |
| `knowledge` | `KnowledgeSource`, `Snippet`, `KnowledgeError`, `JsonSource`, `StaticSource` |
| `catalogue` | `BrainCatalogue`, `BrainEntry`, `Minimum`, `Licence` — typed from the knowledge source's JSON |
| `capability` | `CapabilityTable`, `Capability`, the safe combination for a model with no record |
| `selection` | `BrainSelection`, reading and writing it in `config.json` |
| `none` | the deterministic brain |
| `local` | `LocalBrain`, `ArtifactSource`, `Sidecar`, `SidecarHandle`, the launch template, the health check, the speed measurement |
| `cloud` | `openai`, `anthropic`, `gemini`, `compatible` (also the `ever` gateway), and `shared` for what they have in common |
| `registry` | `open(selection, &dyn KnowledgeSource, &dyn Transport, …) -> Box<dyn Brain>` |

## The types

`?` marks an optional field.

- **`BrainInfo`**: `kind: local | ever | byok | none`, `brain_id?` (`KbRef`), `provider?`, `model?`,
  `capability`, `data_leaves_machine: bool`, `language?`, `speed?: { tokens_per_second, measured_at }`.
- **`BrainCall`**: `state: RunState`, `prompt: PromptRef`, `context: ContextBlocks`, `schema: ActionSchema`
  (which carries `Enumerations`), `thinking_budget: u32`, `deadline: Duration`, `stream: bool`.
- **`BrainOutput`**: `action: Action`, `why: Option<String>`, `usage: Usage`, `sent: SentRecord`.
- **`Action`**: one of the eight of D-F07-5, each a variant with typed arguments; `Action::name()` gives the
  wire name and `Action::to_json()` the record the journal keeps.
- **`Enumerations`**: `slots`, `candidates` (per slot), `steps`, `params` (per step), `param_values` (per param,
  either a value set or an integer bound), `alternatives` (per step), `services`, `grid_points` (per service),
  `questions`, `reasons`, `options` (per question). Empty by default: an argument whose enumeration is empty can
  never validate, which is the behaviour a caller that forgot to fill it should get.
- **`Capability`**: `supports_strict`, `supports_forced_tool`, `accepts_sampling_params`, `limits?`,
  `price?: { input_micros_per_1k, output_micros_per_1k }`, `source: record | safe_default`.
- **`SentRecord`**: `at`, `brain { kind, provider?, model? }`, `state`, `blocks[] { name, label, tokens, text }`,
  `total_tokens`, `leaves_machine: bool`, `digest`.
- **`Usage`**: `prompt_tokens`, `completion_tokens`, `total_tokens`, `cached_tokens?`, `estimated: bool`,
  `cost_micros?`, `latency_ms`, `attempts`.
- **`BrainSelection`**: `kind`, `brain_id?`, `provider?`, `model?`, `base_url?`, `key_ref?` — never a key.

## Phases

1. **The shape that cannot be wrong.** `brain`, `error`, `action`, `schema`, `validate`, `none`, `block_on`.
   Everything the safety property rests on, with no input from outside the process. The validator's tests are
   written here, including the refusals of A-F07-3 … A-F07-7.
2. **What a call carries.** `context`, `record`, `usage`, `stream`. The caps, the redaction pass, the ledger and
   the loop detector.
3. **Talking to something.** `transport` with its recorded implementation, `knowledge` with `JsonSource`,
   `catalogue`, `capability`, `selection`, then the four `cloud` adapters against recorded responses.
4. **The sidecar.** `local`: the artifact source trait, the launch, the health check, the constrained call, the
   measurement, the stop, with a fake server and a fake source.
5. **The surface.** `registry`, the CLI commands, the documentation page.

## Tests

Unit tests beside the code. Fixtures are files under `crates/fire-brain/tests/fixtures/`:

- `transport/<provider>/*.json` — recorded responses: a good answer, a malformed answer, a truncated stream, a
  looping stream, a 429 with its header, a 5xx, a 401.
- `kb/` — a compiled knowledge-base folder (`brains/catalogue.json`, `providers/capabilities.json`,
  `prompts/*.json`) recorded from the published knowledge base, used by `JsonSource` in tests and by
  `fire brain list --kb-source`.
- `answers/*.json` — the malformed answers of A-F07-3 … A-F07-7, one file per refusal.

No test opens a socket, starts a real sidecar or reads the user's state root. The sidecar tests use a local
process built from the test binary itself (a child that prints a canned answer), so they exercise the start,
the health check and the stop on every operating system without downloading anything.

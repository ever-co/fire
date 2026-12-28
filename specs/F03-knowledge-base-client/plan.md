# F03 — plan

How [spec.md](spec.md) is built. One new crate, `#![forbid(unsafe_code)]`, synchronous, plus new modules in
`fire-types` and new commands in `fire-cli`.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (additions) | — | the ones it already has (`serde`, `serde_json`, `schemars`, `thiserror`) |
| `fire-kb` | `fire-types`, `fire-state`, `fire-net` (the `net` feature) | `serde`, `serde_json`, `thiserror`, `sha2` (file and archive hashes), `blake2` (the pre-hashed signature), `ed25519-dalek` (signature verification), `base64` (key and signature files), `ruzstd` (zstd decoding, pure Rust); `tempfile` in tests only |
| `fire-net` | — | the HTTP client and its TLS stack, and `thiserror` (D-F03-14, Q-F03-1) |

Every one is permissive (`ed25519-dalek` and `curve25519-dalek` are BSD-3-Clause, the rest MIT or Apache-2.0) and
pure Rust, so the crate cross-builds for the six targets with no vendor kit (D-F17-4). There is deliberately **no**
tar crate and no regular-expression crate:

- the ustar reader is ours (about eighty lines), so "regular files only, safe paths only" is explicit rather than
  a crate's default;
- the `matches` matcher is ours (D-F03-27).

The HTTP client is not here either, but for a different reason: it is `fire-net`, one crate for the whole
workspace, because F07 and F08 fetch over the same stack (D-F03-14, Q-F03-1). It reaches this crate as
`NetTransport` behind the default-on `net` feature, and it is the only dependency in Fire whose build compiles C
and assembly — which D-F17-4 permits, since the rule bars a vendor kit and not a compiler.

## `fire-types` additions — `fire_types::kb`

New files only; nothing that exists today changes except one `pub mod kb;` line in `lib.rs`.

| Module | Contents |
|---|---|
| `kb/vocab` | `KbSchemaMajor`, `ArticleType`, `Slot`, `ArticleStatus`, `ConsentFlag`, `OsFamily`, `Arch`, `Backend`, `GpuVendor`, `Tier`, `SupplyChain`, `ArtifactKind`, `HostRole`, `IndexName`, `SignaturePolicy`, `SignerRole` |
| `kb/manifest` | `BundleManifest`, `BundleArchive`, `BundleFile`, `ArtifactsIndexRef`, `ManifestKeys`, `ManifestSignatures`, `ManifestSource`, `Sha256Hex`, `KeyIdHex` |
| `kb/latest` | `LatestPointer` |
| `kb/predicate` | `Predicate` (an enum over `all`, `any`, `not`, `Term`), `Term`, `Operator`, `FactPath`, `Scalar`, `Computed` |
| `kb/article` | `ArticleMeta` (common frontmatter + `extra`), `Section`, `SourceRef`, `FixSignal` |
| `kb/index` | the fourteen envelopes: `ArticlesIndex`, `RecipesIndex`, `ModelsIndex`, `ArtifactsIndex`, `ClassesIndex`, `PolicyIndex`, `ServicesIndex`, `AdaptersIndex`, `BenchIndex`, `ScanIndex`, `ProvidersIndex`, `BrainsIndex`, `PromptsIndex`, `ResultsIndex`, with their entry types (`ArticleEntry`, `RecipeEntry`, `RecipeVariantFacts`, `VariantDownload`, `ArtifactEntry`, `ArtifactPin`, `ServiceEntry`, `AdapterEntry`, `PromptEntry`, `ExactResult`) |
| `kb/classes` | `ClassRules`, `UsableMemoryRule`, `MemoryValue`, `MinusMax`, `TierRule`, `FamilyRule`, `TagRule` |
| `kb/hosts` | `HostPolicy`, `HostEntry` |
| `kb/schema` | `all()` → the `(file name, schema)` pairs written to `schemas/kb/`; `KbVocabulary` (one schema for the shared enumerations) |

### Shapes, in outline

`?` marks an optional field; `…` marks an open JSON object kept as `fire_types::Object` (D-F03-22).

- **`BundleManifest`**: `schema`, `channel`, `release`, `created`, `expires`, `min_fire_version`,
  `source {repo, commit}`, `hosts[]`, `bundle {name, sha256, bytes, unpacked_bytes}`,
  `files[] {path, sha256, bytes}`, `artifacts_index {path, sha256}`, `keys {next[]}`,
  `signatures {policy}`, plus unknown fields kept.
- **`LatestPointer`**: `schema`, `major`, `channel`, `release`, `tag`, `bundle`, `manifest`, `signature`,
  `manifest_sha256`, `created`, `expires`.
- **`ArticleMeta`**: `id`, `type`, `title`, `brief?`, `applies_to?` (`Predicate`), `slots[]`, `status`,
  `superseded_by?`, `aliases[]`, `sources[] {url, read}`, `reviewed?`, `extra` (…).
- **`ArticleEntry`**: `id`, `type`, `path`, `meta`, `brief_tokens`, `sections[] {heading, anchor, text, tokens}`.
- **`RecipeEntry`**: `path`, `recipe` (…, F04), `safety`, `consent[]`,
  `variants[] {id, safety, consent[], second_reviewer, downloads[] {artifact, bytes}, download_bytes}`.
- **`ArtifactPin`**: `id`, `kind`, `urls[]`, `image?`, `kb_file?`, `bytes`, `sha256`, `licence?` (…),
  `supply_chain?`, `gated?`, `restricted?`, `requires_acceptance?`, `extra` (…).
- **`ClassRules`**: `rules_version`, `usable_model_memory[] {id, when, value {from, minus_gib?, minus_max?}}`,
  `tiers[] {id, below?}`, `families[] {id, when?}`, `tags[] {id, when}`, `sources[]`, `reviewed`.
- **`HostPolicy`**: `hosts[] {host, role, immutable_paths[], note?}`, `sources[]?`, `reviewed`.
- **`Predicate`**: `All(Vec<Predicate>) | Any(Vec<Predicate>) | Not(Box<Predicate>) | Term(Term)`, with a custom
  `Deserialize` that enforces the one-of rule of the grammar (exactly one combinator, or `fact` plus exactly one
  operator) and a `Serialize` that writes the knowledge base's own shape back.

## `fire-kb` modules

| Module | Contents |
|---|---|
| `error` | `KbError`, `RejectReason` (the closed reason set with `code()`), `Result` |
| `keys` | `TrustedKeys`, `SignerRole` binding, the compiled-in set (`include_str!`), `TrustedKeys::from_dir` for D-F03-13 |
| `minisign` | `PublicKey::parse`, `SignatureBlock`, `parse_blocks`, `verify_block`, `trusted_comment_field` — verification only; nothing here can sign |
| `ustar` | the archive reader: `entries(bytes)` over 512-byte blocks, regular files only, safe paths, bounded |
| `archive` | `unpack(bytes, limits)` — zstd frame, then `ustar`, with `Limits` |
| `verify` | `Verification`, `verify(request)` — the whole order of §3.6, returning `Verified {manifest, files, roles, trust}` |
| `source` | `BundleSource`, `FetchedRelease`, `DirSource` (three shapes), `HttpTransport`, `ReleaseAssetSource<T>` |
| `store` | `KbStore` over `fire-state`: `trust.json`, `current.json`, `releases/<n>/`, the atomic swap, pruning, `TrustRecord`, `CurrentRelease` |
| `release` | `Release`: a loaded, verified release — the fourteen indices behind an `Arc`, `file(bundle_path)`, `manifest()`, `posture(now)` |
| `facts` | `Facts`, `FactValue`, `JsonFacts`, `MapFacts`, `chain` |
| `predicate` | `evaluate(predicate, facts, ctx) -> Outcome { Truth, unknown_paths }`, the version comparison, the `matches` matcher |
| `profile` | `summarise(rules, facts) -> ProfileSummary {usable_model_memory_bytes, tier, family, hardware_class, tags, warnings}` |
| `lexical` | `LexicalIndex::build(sections)`, `::load/save`, `search(query, filter, limit)` — BM25 |
| `retrieve` | `Filter`, `Candidates`, `Rejection`, `signals(...)`, `search(...)`, `budget(...)`, `Snippet`, `RetrieveRequest`, `Retrieved` |
| `hosts` | `host_allowed(url, manifest_hosts, policy) -> HostDecision` |
| `sync` | `sync(store, source, options) -> SyncOutcome` — the one function the command line and F12 call |
| `lib` | `Kb`: open a state root, load the current release, sync; `SUPPORTED_SCHEMA_MAJORS`, `KB_SCHEMA` |

### `test_support` (a module behind `#[cfg(any(test, feature = "test-support"))]`)

A bundle **builder**, so every refusal of §3.6 can be provoked without the knowledge base's tools: a throwaway
Ed25519 key, canonical JSON, the ustar writer, the zstd frame, the manifest and the signature, with hooks to
tamper with any one of them. The feature is off by default and never enabled by `fire-cli`.

## Phases

1. **Types.** `fire_types::kb`, `schemas/kb/`, the drift test. Nothing else compiles against them yet.
2. **The trust boundary.** `minisign`, `ustar`, `archive`, `keys`, `verify`, `test_support`, and the tampering
   tests. This is the half that must be right.
3. **The store.** `store`, `sync`, `source::DirSource`, the posture, pruning.
4. **Knowledge.** `release`, `facts`, `predicate`, `profile`.
5. **Retrieval.** `lexical`, `retrieve`, `hosts`, the injection fixture.
6. **The command line and the docs.** `fire kb sync|status|search|show|verify`, `docs/cli.md`,
   `docs/knowledge-base.md`, `docs/contributing-schemas.md`, the `specs/README.md` row.

## Tests

| Kind | Where | What |
|---|---|---|
| unit | beside each module | the grammar, the evaluator, the class rules, BM25, the budget, the host decision, the ustar reader |
| integration | `crates/fire-kb/tests/trust_boundary.rs` | one good bundle and every refusal of §3.6, built with `test_support` |
| integration | `crates/fire-kb/tests/retrieval.rs` | the four stages, the budget, and the injection fixture |
| integration | `crates/fire-kb/tests/real_tools.rs` | a bundle compiled by `ever-co/fire-kb`'s own `kb` binary; **skipped with a printed notice** unless `FIRE_KB_BIN` names that binary and `FIRE_KB_REPO` names a checkout |
| integration | `crates/fire-cli/tests/kb.rs` | the five commands, their JSON documents and their exit codes, against a temporary state root |
| drift | `crates/fire-types/tests/kb_schema_drift.rs` | `schemas/kb/` against the types; the cross-repository contract points when `FIRE_KB_SCHEMA_DIR` is set |

The real-tools test is gated because CI cannot build a second repository's Cargo workspace, and because
`cargo test --workspace` must stay fast on a busy machine. Its fixtures are copied out of the knowledge-base
checkout into a temporary directory; that checkout is never written to.

## Exit codes added to `fire-cli`

F15 reserves 20–29 for integrity. This spec names three:

| Code | Name | Meaning |
|---|---|---|
| 20 | `kb_not_synced` | no verified release is on disk |
| 21 | `kb_integrity` | a release was refused; `error.reason` carries the code of §3.6 |
| 22 | `kb_unavailable` | the source could not be reached, or the build has no transport (D-F03-14) |

## M4 (D-F03-45)

`schema_recipes.rs` gains the machine profile's enumerations; `tests/kb_schema_drift.rs` copies
`machine-profile.schema.json` with the other files, all again from one knowledge-base commit.

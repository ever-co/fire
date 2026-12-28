# F05 — plan

How [spec.md](spec.md) is built. One new crate, `#![forbid(unsafe_code)]`, with no I/O in M2, plus new modules in
`fire-types`.

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (additions) | — | the ones it already has |
| `fire-store` | `fire-types` | `serde_json` (to carry a reader's message into a problem); `tempfile` never — M2 touches no file |

`fire-store` does not depend on `fire-kb` in M2: the catalog takes the two indices as the types `fire-types`
already defines, so the caller — which holds the verified release — passes them in. That keeps the crate free of
the knowledge-base client's dependencies and, with them, of the TLS stack.

## `fire-types` additions

| Module | Contents |
|---|---|
| `kb/model` | `ModelEntry`, `FamilyEntry` and their parts (`ModelHub`, `ModelLicence`, `Commercial`, `Restriction`, `LicenceBoundary`, `LicenceClass`, `Modalities`, `Modality`, `Capabilities`, `Reasoning`, `ModelParams`, `ModelContext`, `ModelArchitecture`, `AttentionGroup`, `AttentionKind`, `ModelArtifact`, `KbModelFormat`, `ArtifactTrust`, `QualityEntry`, `SizeClass`, `FamilyArchitecture`, `FamilyAttention`, `EngineSupport`), with `from_meta` on the two entries |
| `catalog` | `Catalog`, `CatalogEntry`, `CatalogArtifact`, `CatalogProblem`, `CatalogProblemCode`; `DiskPlan`, `VolumeFit`, `DiskProblem`, `DiskProblemCode` |
| `kb/schema` | the generated schemas `kb-model-entry` and `kb-family-entry`; the contract points for every enumeration and every required list above |
| `schema` | the generated schemas `catalog` and `disk-plan` |

Nothing that exists changes shape: `ModelsIndex` keeps its entries as `ArticleMeta`, and the typed entries are
read out of them.

## `fire-store` — modules in M2

| Module | Public surface |
|---|---|
| `catalog` | `catalog(models: &ModelsIndex, artifacts: &[ArtifactEntry]) -> Catalog`; `for_slot(&Catalog, Slot)`, `offered(&Catalog)` as iterators over entries |
| `disk` | `disk_plan(artifact: &CatalogArtifact, volumes: &[StorageVolume], thresholds: Option<&ThresholdsPolicy>) -> DiskPlan` |

Named for later and absent from the crate until then: `store`, `fetch`, `gated` (M3); `adopt`, `gc` (M4).

## Phases

1. **Types first** (shared with F06): the `fire-types` additions, their schemas, the contract
   points, the compiled-release test, and this spec.
2. **The catalog**: `fire_store::catalog` with its problems, tested against indices copied out of
   a compiled release.
3. **Disk planning**: `fire_store::disk`, tested against the profiles F02 recorded from
   real machines.
4. **The discipline test and the docs page** (with the last of the above).

## Tests

- Unit tests beside the code.
- `crates/fire-types/tests/kb_schema_drift.rs`, both halves (A-F05-1).
- `crates/fire-types/tests/kb_compiled_release.rs` (A-F05-2).
- `crates/fire-store/tests/discipline.rs` (A-F05-8).
- Knowledge-base inputs are copied out of a compiled release into `tests/kb/<channel>-<release>/`, with a note
  saying which commit they were compiled from. They are never written by hand; a sandbox entry that had to be
  written to exercise a field is compiled by the knowledge base's own tools first and says so in its note.

## M3 — the store and its downloads

How [spec.md](spec.md) §10 is built. Synchronous, no asynchronous runtime, `#![forbid(unsafe_code)]` in both
crates.

### Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` (additions) | — | none new |
| `fire-net` (addition) | — | none new: the client it already has; `test-support`, a feature for a test, brings the loopback server and nothing else |
| `fire-store`, feature `store` | `fire-types`; with the feature: `fire-state`, `fire-kb` (default features off), `fire-net` | with the feature: `sha2`, already in the workspace; `tempfile` in tests only |

### Additions

| Where | Contents |
|---|---|
| `fire-types::store` | `StoreRef`, `PartialRecord`, `ArtifactSource`, and their schemas |
| `fire-types::action` | `ActionCode::ConnectionNotSecured`, `ActionCode::WriteFailed` |
| `fire-net::download` | `Request`, `Opened`, `Transport`, `HttpsTransport`, `Pace`, `Sink`, `StreamError`, `stream` |
| `fire-net::test_support` (feature) | a server on the loopback address that a test scripts: ranges, validators, redirects, a throttle, a cut |
| `fire-store::limits` | `Limits` |
| `fire-store::store` | `Store`, `Stored`, `StoreError`; the layout; `path_of`, `verify`, `remove`, `files_of` |
| `fire-store::fetch` | `Store::fetch`, `Consent`, `FetchOptions`, `Progress` |
| `fire-store::source` | `development_source`, `DirTransport` |

### Phases

1. **The spec** (this amendment), first.
2. **`fire-net::download`** and its tests over a scripted body and the loopback server.
3. **`fire-store`'s store half**: layout, placing, the four readers.
4. **`fetch`**, with every end of spec §10.4's table as a test over a scripted transport; the streamed,
   ranged, redirecting and killed cases over the loopback server.
5. **The development source** and the two discipline tests.

### Tests

- `crates/fire-net/tests/download.rs`, `crates/fire-net/tests/discipline.rs`.
- `crates/fire-store/tests/store.rs`: one test per criterion A-F05-11 … A-F05-19; the kill is a second
  process of the test's own binary, ended by its process id and waited for.
- `crates/fire-store/tests/discipline.rs`: the M2 rules, held to the pure half; the store half's own.
- No test names a real host. A pin's address is `https://example.org/…`, and a test's transport maps it to
  the server inside the test.

## What is already on the machine — group A2 (spec §13; F02 §15, F10 §12.4)

The order the pieces are built in; each comes after the pieces it names.

| # | Piece | Decisions | After |
|---|---|---|---|
| 1 | The store adopts a found file by a link or a copy, never changing it | D-F05-45 | — |
| 2 | The digests of found files of a pin's size, remembered; the plan reads them without the lock | D-F05-46 | 1, with the stale-digest test |
| 3 | The release's scan of stores and installs, the bridge list beside it, each install asked once whether it answers | D-F02-73 | — |
| 4 | An external instance held, asked, never driven; only the install's owner listening on its port | D-F10-130 | — |
| 5 | **The plan offers a found model; the setup run reads the digests and the action adopts it** | D-F05-46 | 1 and 2 |
| 6 | F03's `found` facts (D-F03-51), so that a variant can ask for an install found; with them, a plan's `service register` of an external definition, its review, status and dashboard | D-F03-51, D-F10-130 | 5: before the facts, nothing plans an external engine |
| 7 | Its models by its own store's digests, and the request's `model` rewritten | D-F10-131, F11 D-F11-118 | 6 |
| 8 | `fire models found` | D-F05-47 | 2 |

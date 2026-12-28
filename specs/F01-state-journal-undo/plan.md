# F01 — plan

How [spec.md](spec.md) is built. Two crates, both `#![forbid(unsafe_code)]`, both synchronous (no async runtime:
the server wraps blocking state calls where it needs to).

## Crates and dependencies

| Crate | Depends on | Third-party crates |
|---|---|---|
| `fire-types` | — | `serde`, `serde_json`, `schemars` (schema generation), `ulid`, `time`, `thiserror` |
| `fire-state` | `fire-types` | `serde`, `serde_json`, `thiserror`, `time`, `getrandom` (the admin token), `gethostname` (the redactor); `tempfile` in tests only |

All are permissively licensed and none links a C library, so both crates cross-build for the six targets with no
vendor kit (D-F17-4).

## `fire-types` modules

| Module | Contents |
|---|---|
| `ids` | the `typed_id!` macro and the seven id types; `IdError`; `KbRef` |
| `time` | `Timestamp` (UTC, RFC 3339, milliseconds) with its own serde and schema |
| `vocab` | `SafetyClass`, `InstallScope`, `Channel`, `Intent`, `StepKind`, `RunKind`, `RunState`, `RunStatus` |
| `install` | `InstallRecord`, `LockHolder` |
| `config` | `Config`, `Sharing`, `Updates`, `UpdateMode`, `Policy`, `RiskySteps`, `RebootPolicy` |
| `run` | `RunRecord`, `RunPolicy` |
| `plan` | `Plan`, `PlanSlot`, `Placement`, `Estimate`, `EvidenceLevel`, `ChosenBy`, `PlanStep`, `PlanDownload`, `UndoKind`, `Residency`, `PlanTotals`, `Approval`, `ApprovedBy` |
| `journal` | `JournalRecord`, `JournalKind`, `StepRef`, `StepResult`, `Transition` |
| `undo` | `UndoRecord`, `UndoAction`, `BeforeState`, `PathKind` |
| `ownership` | `OwnershipRecord`, `OwnedKind`, `OwnershipChange` |
| `release` | `ReleaseManifest`, `ReleaseArtifact`, `ArtifactKind`, `MinimumOs`, `ReleaseSignature` (F17) |
| `schema` | `all()` → the list of `(file name, schema)` pairs written to `schemas/`; `Vocabulary` |

### Record fields

`?` marks an optional field. Every top-level document also has `schema_version`.

- **`InstallRecord`**: `layout_version`, `scope`, `version`, `channel`, `machine_id`, `created`, plus unknown
  fields kept.
- **`Config`**: `listen` (default `127.0.0.1:3473`), `models_dir?`, `intent?`, `sharing { results: bool = true }`,
  `updates { mode: ask | auto_patch | managed = ask }`, `policy { risky_steps: ask | auto = ask, reboot: ask |
  self | delegate = ask }`, plus unknown fields kept.
- **`RunRecord`**: `run_id`, `machine_id`, `kind`, `state`, `status`, `intent?`, `slots[]`, `constraints` (object,
  owned by F09), `brain?` (object, owned by F07), `policy { risky_steps, reboot }`, `idempotency_key?`, `created`,
  `updated`, `started?`, `finished?`, `plan_revision`.
- **`Plan`**: `plan_id`, `run_id`, `machine_id`, `kb_release`, `profile_hash`, `intent`,
  `slots[] { slot, engine, variant, model, artifact, context?, placement { <device> → { weights_bytes, kv_bytes? } },
  estimate { level: prior | calibrated | measured, <metric> → value }, chosen_by: brain | default | user, why }`,
  `steps[] { n, recipe, variant, safety, consent[], downloads[] { artifact, bytes }, undo: auto | declared |
  irreversible | none }`, `residency { resident[], on_demand[], idle_unload_s }`,
  `totals { download_bytes, disk_bytes, elevations, reboots, minutes [low, high] }`,
  `approval? { by: user | policy, at }`.
- **`JournalRecord`**: `seq`, `at`, `run_id`, `state`, `kind: transition | brain | step | result | undo | note`,
  `transition? { from, to }`, `step? { recipe, variant, n, kind }`, `safety?`, `result?: ok | failed | skipped |
  cancelled`, `duration_ms?`, `outputs` (object), `undo_ref?`, `brain?` (object, owned by F07), `message?`.
- **`UndoRecord`**: `seq`, `at`, `run_id`, `journal_seq`, `step?`, `safety`, `action`, `before?`.
  `action` is one of `remove_path { path, kind: file | dir }`, `restore_file { path }`,
  `restore_setting { setting, key }`, `drop_reference { reference }`, `service { operation, service }`,
  `remove_packages { manager, packages[] }`, `recipe { recipe, variant? }`, `irreversible { reason }`.
  `before` is `{ existed?, sha256?, backup_path?, value?, version? }`.
- **`OwnershipRecord`**: `at`, `run_id?`, `kind: file | dir | service | setting | package`, `target`,
  `change: created | changed | removed`, `detail` (object).
- **`LockHolder`**: `pid`, `purpose`, `version`, `since`.

The plan mirrors the design's outline; the parts another spec owns (`estimate` metrics, `constraints`, `brain`)
are open objects that the owning spec tightens through a types-first pull request.

## `fire-state` modules

| Module | Contents |
|---|---|
| `root` | `Os`, `Env` (injectable environment), `default_root`, `resolve` (`--state-dir`, `FIRE_STATE_DIR`, scope) |
| `path` | `RelPath`: validated root-relative path; conversion to and from the stored forward-slash form |
| `layout` | `LAYOUT_VERSION`, `files` (the names under the root), `init`, `inspect` (exists, initialised, layout version), `check_writable` |
| `atomic` | `write_atomic(path, bytes, AtomicOptions { owner_only })`, temp-file naming, sweep, the Windows retry loop, folder flush on Unix |
| `lock` | `StateLock` (guard; `acquire`, `status`), the error `StateError::Locked { pid, holder }`, `LockStatus` (`Free`, `Held`, `Stale`) |
| `jsonl` | a file opened for appending (open with recovery, append with flush), a tolerant reader, `Recovery` |
| `store` | `StateDir`: read JSON, write JSON with a `Scrub` level or with named free-text fields, ensure a folder — the one generic door for other crates |
| `runs` | `RunStore`, `RunHandle`, `Journal`, `UndoLog`, plan revisions |
| `ownership` | `OwnershipManifest`: append, read, current set |
| `undo` | `UndoEffects` trait, `UndoReport`, `UndoFailure`, `replay` |
| `redact` | `Redactor`, `RedactorConfig`, `Scrub`, the key-shape table |
| `token` | the admin token: `create`, `read`, the owner-only check |
| `secrets` | `SecretStore` trait, `SecretName`, `SecretValue`, `FileSecretStore`, `MemorySecretStore`, `SecretBackend` |
| `error` | `StateError` (one enum, `thiserror`), with the cases the CLI maps to exit codes |

### Details that matter

- **Lock.** `File::try_lock` from the standard library (an exclusive, non-blocking lock that the system releases
  when the handle closes). A status check takes a shared lock for an instant and releases it; to keep that from
  ever refusing a real holder, an acquire that is refused while no `lock.json` exists retries three times, 50 ms
  apart.
- **Atomic write.** Temp file created with "create new" in the target's folder (same volume, so the rename cannot
  cross devices); owner-only mode is set at creation, never after; `sync_all` before the rename; on Unix the
  folder is opened and `sync_all` is called on it after the rename. On Windows the rename is retried on "access
  denied", "sharing violation" and "lock violation" for up to one second.
- **JSONL.** One `write_all` per record (line plus newline), then `sync_data`. Recovery scans the file once from
  the start; the journal uses the same scan to find the last `seq`.
- **Redactor.** Hand-written scanners over the string (no regular-expression engine): registered secret values
  first, then `Authorization` values and bearer tokens, URL credentials, key prefixes, signed-token shape,
  `name=value` pairs with a credential-like name; JSON is walked so a credential-like field name redacts its
  whole value. The identity pass replaces the home folder in both separator styles and the host name at word
  boundaries (host names shorter than three characters and `localhost` are ignored). The typed stores apply
  the identity pass to free-text fields only (`RunRecord`: `constraints`, `brain`; `Plan`: each slot's `why`;
  `JournalRecord`: `outputs`, `brain`, `message`), never to ids or enumerations.
- **Capability by type.** `StateLock` is the write capability. `RunStore::create`, `Journal::append`,
  `OwnershipManifest::append`, `token::create`, `StateDir::write_json` all take `&StateLock`, and a lock of
  another state root is refused.

## Keychain backends (designed, not built in M0)

| Backend | Calls | Why later |
|---|---|---|
| Windows credential store | write, read, delete and free of a generic credential | needs a small module of direct system calls (the workspace rule for unsafe code, Q-F01-9); links without a vendor kit, so it is the first to build |
| macOS keychain | add, copy-matching, update and delete of a generic password | needs the system's security framework at link time, which the build pipeline does not have (D-F17-4); built once macOS binaries are linked on a Mac, or through run-time loading |
| Linux secret service | create, search and delete of an item over the session bus | needs a session bus, which headless machines and the build pipeline lack; the file backend is what those use anyway |

Selection order at run time: the platform keychain when it answers a no-op query, otherwise the file backend, and
always the file backend in system scope and with `--headless`. The chosen backend is reported by `fire state`.

## Phases

1. **Types** — ids, vocabulary, records, schemas and the drift test.
2. **Files** — root, paths, layout, atomic writes, lock, JSONL.
3. **Run store and undo** — runs, journal, undo log, plan revisions, ownership, replay with fake effects.
4. **Privacy and secrets** — redactor, admin token, secret-store trait and the file backend.
5. **Later:** keychain backends (M1, with F07/F08, which are the first to store a secret); the machine-profile
   types (F02); TypeScript generation (M2); real undo effects and the power-loss test (M3, with F04); uninstall
   over the ownership manifest (M7, with F17); the Windows owner-only access list (before system scope on
   Windows, M4).

In M0 the phases ship as one branch.

## Testing

- Unit tests beside the code; every test that touches files uses its own temporary folder and an explicit root.
  No test reads or writes the real default state root.
- State-root resolution is tested for all three operating systems on any host through the injected `Env`.
- Cross-process locking is tested by the CLI's integration tests (F15), which start two `fire` processes.
- The schema drift test lives in `crates/fire-types/tests/schema_drift.rs` and is also a named CI step.

# F05 — Model catalog, store and downloads

**Status:** written for M2 and amended for M3. Built in M2: the catalog view over the knowledge base's model
entries, and disk planning. Built in M3 (§10): the store under the state root and downloads by artifact id.
Gated models with the user's own token, adoption and garbage collection are named with their module boundaries
and are **not** built in M3; §13 makes adoption concrete.

**Owns:** `crates/fire-store`, and in `crates/fire-types`: `catalog`, `store` and the model-entry types of
`kb::model`; in `crates/fire-net`, the download half (`download.rs`), which F03 owns the crate of.
**Depends on:** F01 (`fire-types`; from M3 the state root and its lock), F03 (the release's indices; from M3 the
host policy and `fire-net`). F02 supplies the volumes.

## 1. Why

A plan names a model file before anything is fetched. To do that honestly Fire must know, from the signed
knowledge base alone, what exists, in which quantisations, at what size, under which licence and for which
slot — and what fetching it would cost on the disk this machine really has. That is the catalog and the disk
plan. Neither changes anything: both are arithmetic over data that was verified when the release was synced.

It goes wrong when a knowledge-base shape is typed from one's own reading and tested against a file one wrote
oneself: it passes every gate while disagreeing with the signed schema about what a field means. So this spec
starts from one rule (D-F05-3) and three sentences:

1. **The signed schema is the contract.** `ever-co/fire-kb/schema/1/article-model.schema.json`,
   `article-family.schema.json` and `artifacts.schema.json` win over any Rust type.
2. **Nothing is filled in.** A size that the release does not state is absent, never estimated.
3. **Nothing is dropped in silence.** An entry Fire cannot read, a file with no pin, a volume with no free-space
   figure — each is reported with a code and a sentence.

## 2. Scope

**In (M2).** `fire_store::catalog`: the catalog built from `index/models.json` and `index/artifacts.json`.
`fire_store::disk`: what one model file would cost, per volume, against the free space the probe reported, and
whether it is a large download by the knowledge base's own threshold.

**Named, not built (M3 and M4).** These modules have their names and their boundaries now so that nothing built
in M2 has to move:

| Module | Milestone | What it will own |
|---|---|---|
| `fire_store::store` | M3 | the content-addressed blob store under the state root: layout, atomic placement, the reference file per model |
| `fire_store::fetch` | M3 | downloads by artifact id only: ranged, resumable, hashed while streaming, size-capped, host-allowlisted (F03 hands over the allowlist), bandwidth cap |
| `fire_store::gated` | M3 | gated models with the user's own hub token, read from the keychain and sent to the allowlisted host only |
| `fire_store::adopt` | M4 | adopting files the probe found: link or reference, never move or delete, de-duplicate by size and hash |
| `fire_store::gc` | M4 | removing blobs no model references, only ones Fire's ownership manifest lists |

**Out.** Model metadata itself (the knowledge base). Whether a model fits in memory or how fast it is (F06).
Reading other tools' stores (F02 produces the inventory). Which volume holds the model store (F02 marks it; the
user chooses it in setup, F13).

## 3. What the catalog reads

Every field below is read from a verified release. The catalog adds nothing of its own.

| Catalog field | Index | Field |
|---|---|---|
| the entry itself: slot, family, hub revision, licence, gated, modalities, capabilities, parameters, context, layers, quality, size class, intents hint, known issues, status | `index/models.json` | `models[]`, each read through `ModelEntry::from_meta` |
| the family's licence class | `index/models.json` | `families[].licence_class`, joined on `models[].family` |
| per file: format, quantisation, bits per weight, trust, engines | `index/models.json` | `models[].artifacts[]` |
| per file: size, SHA-256, gated, restriction, acceptance | `index/artifacts.json` | `items[].pin.bytes`, `.sha256`, `.gated`, `.restricted`, `.requires_acceptance`, joined on `models[].artifacts[].artifact` = `items[].pin.id` |
| the large-download size | `index/policy.json` | `thresholds.large_download_bytes` |

And from the machine profile (F02): `storage[].id`, `.mount`, `.holds`, `.free_bytes`, `.read_only`.

## 4. Decisions

### The crate

**D-F05-1 — `fire-store` in M2 is two pure modules.** `catalog` and `disk` take data and return data. They read
no file, open no socket and read no clock, so a planning harness can call them ten thousand times, and the crate
does not link the TLS stack: it depends on `fire-types` and on `fire-kb` without its network feature. The crate
forbids unsafe code.

**D-F05-2 — The catalog is a view, not a cache.** `catalog(models, artifacts) -> Catalog` is built from the
release's indices each time it is asked for. Nothing derived is written to disk, so there is nothing to
invalidate when the knowledge base syncs.

### Reading the knowledge base

**D-F05-3 — The signed schema wins, and the types follow it field for field.** `fire_types::kb::ModelEntry` and
`FamilyEntry` require exactly what `article-model.schema.json` and `article-family.schema.json` require, leave
optional what they leave optional, and list exactly their enumeration members. `licence.commercial` is the three
words `yes`, `no`, `limited`; a boolean there is refused. Three tests hold the line: a table of contract points
that is compared with the generated schema of each type, the same table compared with the knowledge base's own
schema files when `FIRE_KB_SCHEMA_DIR` names a checkout of them, and `tests/kb_compiled_release.rs`, which reads
every entry of a real compiled release when `FIRE_KB_INDEX_DIR` names its `index/` folder.

**D-F05-4 — Entries are read one by one.** `index/models.json` carries each entry as plain frontmatter (F03,
D-F03-22), so a release still loads when it carries an entry a slightly older Fire cannot read. The catalog reads
each through `ModelEntry::from_meta`. One that does not fit is `ENTRY_UNREADABLE` with the reader's own message
as the sentence, and it is **not** in `entries`: it cannot be planned, and it is not hidden either. A family that
does not fit is `FAMILY_UNREADABLE`.

**D-F05-5 — A file joins its pin by id, and the pin is the only source of its size.** For each
`models[].artifacts[]` the catalog looks up the pin with the same id. The size, the SHA-256, `gated`, `restricted`
and `requires_acceptance` come from the pin and from nowhere else. A file with no pin is `PIN_MISSING`; a pin that
is not of kind `model-file` is `PIN_NOT_A_MODEL_FILE`. In both cases the file stays in the entry with no size, so
a reader sees that the model has such a file and sees why it cannot be used. Its size is never derived from
parameters and bits per weight.

**D-F05-6 — A model joins its family by id.** The family gives the licence class. A model whose family the
release does not carry is `FAMILY_MISSING`, and its `licence_class` is absent; the model's own licence block still
decides what the ranking filters on (F06).

**D-F05-7 — A text model must carry what the planner needs.** The schema requires `context` and `architecture` of
a text model. The type keeps both optional, because the other slots have neither, so the catalog checks: a text
model without one of them is `PLANNING_FIELDS_MISSING`. It stays in the catalog, because it can still be shown,
and F06 keeps it out of every ranking with the same reason.

**D-F05-8 — The catalog keeps the release's order.** Entries are in the order `index/models.json` lists them,
which the compiler sorts by id. `Catalog::entry(id)` and the views `for_slot` and `offered` are filters over that
list; an article status that is not offered (F03, `ArticleStatus::is_offered`) is filtered by `offered`, not
removed from the catalog.

### Disk planning

**D-F05-9 — Disk planning is arithmetic.** `disk_plan(artifact, volumes, thresholds) -> DiskPlan` compares the
pin's size with each volume's free space. Nothing is reserved and nothing is written. A model file is stored as
it arrives — the store keeps blobs by hash and unpacks nothing — so the bytes downloaded and the bytes on disk are
the pin's size, both.

**D-F05-10 — The store's volume is the one the probe marked, and by default that is the state root's.** The
model store is under the state root unless the settings name another folder (`Config::models_dir`), and the
probe marks a volume as `model_store` only in that second case: a real probe of a machine with default settings
marks `state_root` and no `model_store`. So the target is the volume marked `model_store`, and otherwise the one
marked `state_root`; this crate does not choose a volume. When neither is marked, the plan's `target` is absent
with `NO_STORE_VOLUME`, and every volume is still listed with whether the file fits on it, so the caller can
show the choice.

**D-F05-11 — No margin is invented.** The knowledge base states no amount of disk to leave free, so a file fits
when its size is at most the free space the probe reported, exactly. A volume that did not report free space
gives `fits` absent with `FREE_SPACE_UNKNOWN`; a file that is larger gives `DOES_NOT_FIT`; a read-only store
volume gives `STORE_VOLUME_READ_ONLY`. (Q-F05-1.)

**D-F05-12 — A large download is what the knowledge base says it is.** `large_download` is true when the size is
at or above `thresholds.large_download_bytes`, which is how the policy file words it. When the release states no
such size the field is absent with `LARGE_DOWNLOAD_SIZE_NOT_STATED`: the consent cannot be judged, and it is not
assumed either way.

**D-F05-13 — What is already on disk is not counted yet.** A file the probe found in another tool's store, with
the same size and hash, would cost no download. Recognising it is adoption (M4). Until then the plan counts every
file as a download, which over-states and never under-states. *Replaced by D-F05-45 and D-F05-46 (§13).*

## 5. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| A volume | a drive letter or a mounted folder, as the probe reports it (`C:\`) | a mount point | a mount point |
| Free space | what the probe read for the calling user, which honours a quota | the same; inside a container it is the container's view | the same; purgeable space is not counted |
| The model store's volume | the one the probe marked `model_store` | the same | the same |

Nothing in this crate differs between systems or between x86-64 and ARM64: it reads the profile and does
arithmetic. **Not on a platform, on purpose:** nothing.

## 6. What the other specs get

| Spec | What it calls | Promise |
|---|---|---|
| F06 estimator | `catalog(models, artifacts)`, `Catalog::for_slot`, `CatalogEntry::artifact` | every size is the pin's; a file without a size says so |
| F09 agent | `disk_plan(artifact, volumes, thresholds)` | the answer is arithmetic over the profile it was given; nothing is reserved |
| F12 server, F15 command line | `Catalog` as JSON (`schemas/catalog.schema.json`), `DiskPlan` (`schemas/disk-plan.schema.json`) | the catalog resource and the plan's download rows |
| F04 recipes (M3) | `fire_store::fetch` | a download is by artifact id only |

## 7. Acceptance criteria

- **A-F05-1** The contract points of `ModelEntry`, `FamilyEntry` and their parts agree with
  `ever-co/fire-kb/schema/1/` (`FIRE_KB_SCHEMA_DIR`), and with the types' own generated schemas.
- **A-F05-2** Every entry of a real compiled release reads through the typed doors (`FIRE_KB_INDEX_DIR`).
- **A-F05-3** A `commercial` that is a boolean, a missing required field and an unknown enumeration member are
  each refused; an unknown field is kept.
- **A-F05-4** The catalog of a release lists every readable entry with each file's size from its pin; an
  unreadable entry, a missing pin, a pin of the wrong kind, a missing family and a text model without its planning
  fields each give their code and a sentence naming the id.
- **A-F05-5** `disk_plan` over a recorded profile: a file smaller than the free space fits and reports what is
  left; a larger one does not; a volume without a free-space figure answers "not known", never "fits".
- **A-F05-6** With no volume marked as the model store the target is the state root's volume; with neither
  marked, the plan has no target, says `NO_STORE_VOLUME`, and still lists every volume.
- **A-F05-7** `large_download` follows `thresholds.large_download_bytes` at the boundary (equal is large), and is
  absent with its code when the release states none.
- **A-F05-8** The crate's sources hold no engine name, no model name and no constant that sounds like a decision
  (`tests/discipline.rs`).
- **A-F05-9** `fire-store` is checked for Windows, Linux x86-64 and macOS ARM64, and does not depend on the TLS
  stack.

## 8. Where the knowledge base and the catalog differ

Each is a place where the signed contract could not give this spec what it needed.

| Topic | What the catalog needs | What the contract gives | What Fire does |
|---|---|---|---|
| Free space to leave | a margin, so a download cannot fill a system volume to the last byte | nothing: `policy/thresholds.yaml` has `headroom` for memory only | compares exactly and keeps no margin (D-F05-11, Q-F05-1) |
| Bits per weight | a number per file, for the quantisation floor (F06) | `artifacts[].bpw` is optional | carries it when present; F06 says what happens when it is not |

## 9. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F05-1** | How much of a volume must stay free after a download? | Nothing is kept: the knowledge base states no figure and Fire's code may not hold one. The plan reports the bytes left, so a caller can show them. A `headroom.disk_gib` in `policy/thresholds.yaml` would be read here the day it exists. |
| **Q-F05-2** | The probe marks `model_store` only when the settings name a folder for the store. What is the target otherwise? | The volume that holds the state root, because that is where the store is by default (D-F05-10). Without it, every real disk plan would say `NO_STORE_VOLUME`. |
| **Q-F05-3** | A pin and a model entry both state a licence restriction. Which one filters? | The model entry's licence block (F06). The pin's `restricted` is carried on the catalog file for the consent step; that the two agree is the knowledge base's check 11, not Fire's. |
| **Q-F05-4** | Is a multi-file model one artifact or several? | One artifact per model file in this schema version. A model split into shards is several pins; the entry's `artifacts[]` has no way to say "these belong together" yet, so M2 treats each as its own file. Raised with the knowledge base before the first split model is added. |

## 10. M3 — the store and its downloads

M2 planned a download. M3 makes one: F04's `fetch` and `store/model` actions name an artifact id and nothing
else (F04, D-F04-4, D-F04-31, D-F04-38), and this section is what they call. It answers `AR-F05-1` …
`AR-F05-6` of F04's spec and `AR-F03-5` of the same. It carries out nothing of a recipe.

One sentence decides most of what follows: **the pin of the signed release is the only link between what was
reviewed and what is on this disk.** So a file has its stored name only after the bytes on the disk were
compared with the pin, a name on the disk is never taken from a release or from a server, and an address is
asked of the host policy before every request.

### 10.1 Scope

**In.** `fire_store::store`: the layout, placing a verified file, `path_of`, `verify`, `remove`, `files_of`.
`fire_store::fetch`: one download by artifact id — resumable, size-checked while it arrives, verified before it
is stored, under the release's host policy, with a rate cap and a cancel flag. `fire_store::source`: the
development source. `fire_net::download`: one ranged request that follows no redirect, and the loop that moves
a body into a sink.

**Not in M3, on purpose.**

| Not built | Why not in M3 | Comes with |
|---|---|---|
| `fire_store::gated`: the user's own hub token | no pin of the first path is gated, and a token needs the keychain and a host it may be sent to | the first gated pin |
| A model store outside the state root (`Config::models_dir`) | a path the store answers is relative to the state root (F04, D-F04-45); another volume needs a second root in that sentence | M4, with adoption |
| Trying a pin's second address when the first fails | no pin states two; rotating changes which validator a partial was started against | the first pin with a mirror |
| Unpacking | it is F04's `unpack` | F04 |

### 10.2 The names, once

"Absent" is never nought, never an empty string and never `false`.

| Name | Where | Meaning | Unit | Absent means |
|---|---|---|---|---|
| `Stored` | `fire-store` | what the store holds for one artifact: `{ artifact, sha256, bytes, path, fetched, source }` | `bytes` in bytes; `path` relative to the state root, forward slashes | — ; it is returned only for a verified file |
| `Stored.fetched` | | whether this call downloaded it | — | `false` is stated: it was already there and verified again |
| `Stored.source` | | `network`, or `development` when the bytes came from a folder | — | — |
| `Consent` | `fire-store` | what was agreed for this download: `{ facts, grants }` — the `DownloadFacts` of F04's one function, and the `Grants` | — | `grants.approval` absent: nothing is fetched |
| `FetchOptions.free_bytes` | `fire-store` | the free space of the state root's volume, as the probe reads it now | bytes | not known: nothing is refused before the request; a write that fails for want of space still is `DISK_FULL` |
| `FetchOptions.rate` | `fire-store` | the most that may arrive per second | bytes per second | no cap |
| `Progress` | `fire-store` | `{ artifact, done, total }` after every block | bytes | — |
| `Watch` | `fire-store` | `{ progress, cancel }`: what a fetch reports to, and the flag that stops it | — | — |
| `Via` | `fire-store` | where a fetch's bytes come from: `Via::network(transport)`, or the development source's own | — | — |
| `StoreError` | `fire-store` | `{ code, detail, partial_bytes }`: an `ActionCode`, a sentence, and what was left | bytes | `partial_bytes` absent: no partial download is on the disk |
| `StoreRef` | `fire-types::store` | `store/refs/<sha256>.json`: `{ sha256, bytes, artifacts[] }` — which artifacts a stored file is | bytes | — |
| `PartialRecord` | `fire-types::store` | `downloads/<sha256>.json`: `{ artifact, sha256, bytes, validator?, source }` — what an unfinished download is of | bytes | `validator` absent: the server gave nothing to resume against, and the download starts again |
| `Request` | `fire-net` | one request: `{ url, offset, if_range? }` | `offset` in bytes from the start | `if_range` absent: the range is asked for without a condition |
| `Opened` | `fire-net` | the answer before any byte of its body is read: a body `{ from, total?, validator?, body }`, or `Redirect { to }` | bytes | `total` absent: the server did not say how long the file is |
| `Pace` | `fire-net` | `{ idle, rate?, block_bytes }`: how long nothing may arrive, the cap, the size of one read | time, bytes per second, bytes | `rate` absent: no cap |

### 10.3 The files of the store

Everything is under the state root, in two folders of the store's own. No recipe path can begin with either:
a recipe's path begins with `engines`, `envs` or `models` (F04, D-F04-13).

| File | Is | Written by | Read by | Removed by |
|---|---|---|---|---|
| `store/blobs/<sha256>` | a verified artifact: exactly the pin's bytes, named by the pin's SHA-256 | `fetch`, by one rename, after the digest of the bytes on disk equals the pin's | `path_of`, `verify`; F10's start, through the path F04's executor hands it; F04's `unpack` | `remove`, when the last artifact that names it goes; `fetch`, when it no longer verifies |
| `store/refs/<sha256>.json` | which artifacts that file is | `fetch`, after the rename; `remove` | `path_of`, `verify`, `files_of`, `remove` | `remove`, with the blob |
| `downloads/<sha256>.part` | the bytes of a download that is not finished, or is finished and not yet verified | `fetch`, appending | `fetch` | `fetch`, when its bytes are wrong; `remove` |
| `downloads/<sha256>.json` | what the partial is of, and what to resume it against | `fetch`, before the first byte | `fetch`, `files_of`, `remove` | with the partial; `fetch`, when the file is stored |

The journal, the undo log and the ownership manifest are not written here: F09's recorder writes them at the
executor's call, before `fetch` is called (F04, D-F04-21). Every write takes the single-writer lock by
reference, as every write under the state root does (F01).

### 10.4 Decisions

**D-F05-14 — The crate has two halves, and a feature between them.** The catalog and the disk plan stay what
D-F05-1 says: pure, linking nothing but the shared types. The store and its downloads are behind the feature
`store`, which adds `fire-state`, `fire-kb` without its network feature, `fire-net` and a SHA-256. `fire-agent`
and `fire-eval` depend on the crate without the feature, so a planner still links no TLS stack and touches no
file; `fire-recipe`'s `exec` and `fire-cli` turn it on. *Reason:* it is F04's own arrangement, for the same
reason.

**D-F05-15 — A file of the store is named by the pin's SHA-256, and by nothing else.** Not by the artifact's
id, not by a file name in an address, not by anything a server sent: a name that came from outside would have
to be made safe as a file name on three systems, and a digest already is. Two pins with the same content are
one file with two artifacts in its reference. The store is under the state root in M3 (§10.1).

**D-F05-16 — A stored file is a verified file, and "verified" is about the bytes on the disk.** A partial
becomes a blob by one rename inside the state root, and only after its length equals the pin's `bytes` and
the SHA-256 **of the file as it is on the disk** equals the pin's `sha256`. The digest is taken by reading the
file back after its last byte, not while it streams. *Reason:* a resumed download has a first part this
process never saw, and what a program is later started from is the disk, not the stream. A blob whose
reference is missing — the process died between the rename and the reference — is verified again before it
is given one.

**D-F05-17 — `path_of` answers only for a file the store verified, and for the pin it is asked about.** It
takes the pin and returns the path of the blob named by **that pin's** digest, relative to the state root,
when the blob's reference lists the artifact and the blob is there with the pin's size. So an artifact whose
pin moved to other content in a newer release is not answered with the file of the old one. It does not read
the file. `verify` takes the pin too, reads the file and compares both; it answers "not held" as absent and
removes nothing. `fetch` on an artifact that is already stored
verifies it, lists the artifact in the reference, and returns `fetched: false`; a blob that no longer
verifies is removed and fetched again.

**D-F05-18 — What is checked before a byte is written, in this order.** The artifact is a pin of the
release and a download (`urls`); the consent (D-F05-19); what is already stored (D-F05-17); the host policy
for the address (D-F05-20); the partial (D-F05-22); the free space (D-F05-25). A refusal at any of them
writes nothing and opens no connection.

**D-F05-19 — The store checks the consent and does not compute it.** What a download needs agreed is
`DownloadFacts`, from F04's one function over a pin. The store reads no pin for consent itself — a second
reading is how a review and a run come to differ — and takes `Consent { facts, grants }`. It refuses, before
anything else, a plan that is not approved, facts that are another artifact's, a flag of the facts that the
grants do not hold (`CONSENT_MISSING`), and grants that allow no write under the state root
(`CLASS_NOT_ALLOWED`). The executor checks the same before its first record (F04, D-F04-19); this is the
second check, at the door the bytes come through.

**D-F05-20 — The host policy is asked before the first request and before every redirect, and `fire-net`
follows none.** `fire_net::download` makes one request and hands a redirect back as an address (`AR-F03-5`).
The store asks `fire_kb::host_allowed` about the pin's address as a first request and about every address a
redirect names as a redirect; a refusal is `HOST_NOT_ALLOWED` or `REDIRECT_NOT_ALLOWED`, and no request is
made to the refused address. A chain longer than `Limits::redirects` is refused as a redirect that is not
allowed. The address of a redirect is never written down: it may carry a signature. For the same reason the
sentence of a failed fetch is the store's own and never the transport's, which may repeat the address it asked.

**D-F05-21 — The first address of a pin that the policy allows is the address.** A pin's other addresses
are not tried when it fails (§10.1).

**D-F05-22 — A partial download is resumed against the server's validator, or not at all.** The partial is
`downloads/<sha256>.part`; its length on the disk is how much arrived. Beside it, written before its first
byte, is a record of the pin it is of and of the validator the server gave: a strong `ETag`, else
`Last-Modified`. A resume asks for the rest with that validator as the condition. A server that answers with
the whole file — because the file changed, or because it does not serve ranges — starts the partial again
from nothing; the two parts are never joined. A partial with no record, with a record of another size or of another
source, with no validator, or longer than the pin is discarded and the download starts again. A partial that already has
the pin's length is not asked for again: it is verified.

**D-F05-23 — The size is the pin's, and is checked three times.** A total the server declares that is not
the pin's `bytes` is `SIZE_MISMATCH` before the body is read. A block that would take the file past the pin
is `SIZE_MISMATCH` the moment it arrives, and is not written. A body that ends short of the pin is an
interruption when the server had declared the pin's total — the partial is kept and the code is `TIMEOUT`,
"the download stopped arriving" — and is `SIZE_MISMATCH` when the server declared nothing, because the server
then said that this was the whole file.

**D-F05-24 — When a partial is kept and when it goes** (`AR-F05-3`).

| The fetch ended with | Stored file | Partial |
|---|---|---|
| success | the blob and its reference | gone |
| `OFFLINE`, `TIMEOUT`, `HTTP_STATUS`, `GATED`, `CONNECTION_NOT_SECURED` | none | kept, with what arrived |
| `CANCELLED`; the process was killed | none | kept |
| `DISK_FULL`, `WRITE_FAILED` | none | kept, with what was written |
| `SIZE_MISMATCH`, `DIGEST_MISMATCH` | none | removed: its bytes are wrong |
| `HOST_NOT_ALLOWED`, `REDIRECT_NOT_ALLOWED`, `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` | none | none is written; one an earlier attempt left is not touched |
| — and `remove` (an undo) | removed | removed, a model's included (F04, D-F04-26) |

**D-F05-25 — The free space is the probe's reading, handed in.** The standard library has no reading of free
space, and a second way to read it would be a second counter (F10 made the same choice for memory). The
caller hands `free_bytes` in; when it is less than what is still to arrive, the fetch is `DISK_FULL` before a
request is made, and a partial is kept. A write that the system refuses for want of space is `DISK_FULL` too,
with what was written kept; any other refused write is `WRITE_FAILED`.

**D-F05-26 — A download has no time limit, and three bounds instead.** The connection must be made within
`connect`; some byte must arrive within `idle`, however long the whole takes; and no more than `rate` may
arrive per second when a cap is set (`AR-F05-5`). The cancel flag is read between blocks and, while nothing
arrives, every tenth of a second: a stalled line does not hold a cancel. *How:* the body is read on a thread
of its own, so that waiting for it can end. A body that stalled is abandoned and not joined; its thread ends
when its connection does.

**D-F05-27 — Nothing is tried twice inside a fetch.** A failure that may pass keeps the partial and ends the
fetch with its code; the run that called it can be resumed (F04, D-F04-27, exit 24). The one exception is
not a retry of a failure: a server that refuses the range of a partial is asked once for the whole file.

**D-F05-28 — `remove` takes the undo record as its proof** (`AR-F05-2`, `AR-F05-6`). The caller hands the
`UndoRecord` it is applying; the store removes only when the record's action is `remove_artifact` for that
artifact, and refuses anything else with `UNDO_FAILED`. It removes the artifact from its reference, the blob
and the reference when no other artifact names them, and the partial; it succeeds when there is nothing. It
does not ask the release, so an artifact of an older release is removed as well as one of the release in use. Whether a
verified model is **kept** is the executor's answer before it calls (F04, D-F04-26); the store has one
removal and no rule about models. There is no other way to remove a stored file.

**D-F05-29 — The development source is a transport, and only a development release may have one**
(`AR-F05-4`). `development_source(dir, trust)` gives a transport that reads `<dir>/<the last segment of the
address>` instead of opening a connection, and refuses to be made (`HOST_NOT_ALLOWED`) unless the release was
trusted as `development`. A file that is not in the folder is a status, as a host's would be. Everything else is unchanged: the host policy is asked, the size and the digest are compared,
a partial is resumed against the file's own validator. `Stored.source` and the partial's record say
`development`, so that a run made this way says so.

**D-F05-30 — The codes are F04's, and two were missing.** A failed fetch is one `ActionCode` of F04 §3.3.
Two ends had no code: a connection that could not be secured is not "no connection" — it may be somebody in
the middle — and a write the system refused for another reason than space is not a full disk.

| Code | Exit | When |
|---|---|---|
| `CONNECTION_NOT_SECURED` (new) | 24 | the connection was made and its certificate or handshake was not accepted |
| `WRITE_FAILED` (new) | 14 | the system refused to write a file, for another reason than space |
| `OFFLINE`, `TIMEOUT`, `HTTP_STATUS` | 24 | not reached; nothing arrived within `idle`, or the body ended early; a status that is not a success |
| `GATED` | 24 | the host answered 401 or 403 for a pin that states `gated: true` |
| `SIZE_MISMATCH`, `DIGEST_MISMATCH`, `HOST_NOT_ALLOWED`, `REDIRECT_NOT_ALLOWED` | 23 | D-F05-23, D-F05-16, D-F05-20 |
| `DISK_FULL` | 14 | D-F05-25 |
| `CANCELLED` | 13 | the flag was set |
| `CONSENT_MISSING`, `CLASS_NOT_ALLOWED` | 16 | D-F05-19 |
| `RECIPE_INVALID`, `STEP_KIND_NOT_BUILT` | 10 | the artifact is no pin of the release; the pin is not a download |
| `UNDO_FAILED` | 15 | `remove` without its proof |

**D-F05-31 — The bounds of the mechanism are one value.** `Limits`: `redirects` 5, `connect` 15 s, `idle`
60 s, `block_bytes` 64 KiB. `fire_store::https(user_agent, &limits)` makes the transport of a real download,
so that the two a transport keeps are applied by the crate that states them. None says anything about a model, an engine or a host, so they are code, as
F04's are.

**D-F05-32 — No proxy is read from the environment for a download.** A download goes to the hosts the
signed policy lists, directly. *Reason:* a variable in a shell must not be able to put a third machine
between Fire and a host the release names.

**D-F05-33 — Two readers the executor needs, and neither promises a file.** `place_of(pin)` is where the
verified file of a pin is or will be, relative to the state root: what an ownership line names before the
fetch is made. `stored_path(dir, artifact)` is the verified file the store holds for an artifact's id, read
from the store's references alone and with no release: what an undo needs to tell a kept model from a
download that never finished, for which it answers nothing (F04's D-F04-55).

### 10.5 Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Placing a verified file | a rename that replaces, inside one volume | the same, then the folder is flushed | the same |
| A partial after the process was killed | what the system had accepted is there; its length is read from the file | the same | the same |
| A full disk | the system's "disk full" and "quota exceeded" | the same | the same |
| Names of the store's files | 64 hexadecimal characters and a suffix: valid, and distinct without regard to case, on every file system | the same | the same |

Nothing differs between x86-64 and ARM64. **Not on a platform, on purpose:** nothing.

### 10.6 Acceptance criteria

Every criterion is a test, and **no test contacts a host**: a scripted transport, or a server inside the
test bound to the loopback address.

- **A-F05-10** `fire_net::download`: a request names its offset and its condition; a redirect is handed back
  and not followed; a body is streamed into the sink block by block; a status that is not a success is its
  code; a body that stalls ends with a timeout within `idle`; the rate cap holds; a cancel ends a stream
  that is stalled.
- **A-F05-11** A fetch stores exactly the pin's bytes under the pin's digest, returns a path that `path_of`
  repeats, and leaves no partial. A second fetch requests nothing and says `fetched: false`.
- **A-F05-12** A host that is not in the policy, and an address that is not one of its immutable paths, are
  `HOST_NOT_ALLOWED` with no request made. A redirect that leaves the list, and a chain past the limit, are
  `REDIRECT_NOT_ALLOWED` with no request made to the refused address and not a byte written.
- **A-F05-13** Another digest is `DIGEST_MISMATCH`; one byte more than the pin, declared or not, is
  `SIZE_MISMATCH`. After each: no stored file, no partial.
- **A-F05-14** A line that goes away half-way leaves the partial with what arrived; the next fetch asks only
  for the rest, with the validator, and the stored file verifies. The same after the process was **killed**
  half-way, and after a cancel.
- **A-F05-15** A file that changed on the server between two attempts is fetched again from its first byte;
  the two parts are never joined. A partial with no validator starts again.
- **A-F05-16** Less free space than is still to arrive is `DISK_FULL` with no request made; a write that
  reports a full disk is `DISK_FULL` with the partial kept; another refused write is `WRITE_FAILED`.
- **A-F05-17** A flag that was not granted, an unapproved plan and another artifact's facts are each refused
  with nothing written and no request made.
- **A-F05-18** `remove` without a `remove_artifact` record for that artifact is refused; with it, the blob,
  the reference and the partial are gone, a blob another artifact names stays, and a second `remove`
  succeeds. `files_of` lists exactly the files the store holds for an artifact.
- **A-F05-19** The development source is refused for a release trusted as built in; with a development
  release it stores the file under the same checks, a wrong file in the folder is `DIGEST_MISMATCH`, and
  `Stored.source` says `development`.
- **A-F05-20** The sources of `fire-store` and of `fire-net` hold no engine name, no model name, no host
  name outside their tests and no reading of a proxy from the environment; the pure half of `fire-store`
  still touches no file and holds no number; without its feature `fire-store` links neither the state root
  nor the network (`tests/discipline.rs` in both crates).

### 10.7 The requests this section answers, and the ones it makes

| Request | Answer |
|---|---|
| `AR-F05-1` `fetch(pin, grants, progress, cancel) -> Stored` | `Store::fetch(artifact, release, consent, via, options, watch)`. It takes the artifact's id and reads the pin from the release itself; it takes where the bytes come from (`Via`), so that a test and the development source replace the network and nothing else; `watch` is the progress and the cancel flag. It never returns a path to bytes it has not verified |
| `AR-F05-2` `remove`, `path_of`, `verify`, `files_of` | D-F05-17, D-F05-28. `path_of(dir, pin)` and `verify(pin, cancel)` take the pin; `files_of(dir, artifact)` and `remove(artifact, record)` take the id and ask no release; `remove` takes the undo record |
| `AR-F05-3` when a partial is kept | D-F05-24 |
| `AR-F05-4` a development source | D-F05-29 |
| `AR-F05-5` a rate cap | D-F05-26, `FetchOptions.rate` |
| `AR-F05-6` no second way to remove a model | D-F05-28 |
| `AR-F03-5` a download `fire-net` can be built on | `fire_net::download`: streamed to a sink, ranged, no time limit on the whole, no redirect followed (D-F05-20, D-F05-26) |

**To F04 (the executor).** `AR-F04-1` It calls `fetch` after its `step` line, its undo record and its
ownership line (D-F04-21), turns a `stored` value into the `path` that `path_of` answers (D-F04-45), and
decides "kept" before it calls `remove`. **To F02.** `AR-F02-2` The probe offers the free space of the state
root's volume as one function a run calls before a fetch (D-F05-25). **To F15.** `AR-F15-2` `fire setup
--artifact-source <dir>` hands the folder and the trust of the release the command holds
(`Kb::current().trust`) to `development_source`, and passes the transport it gives to the run; a refusal is
shown as it is. **To F10.** `AR-F10-2` A `path` value of a start may begin with `store/`: the stored file of
a model is under the store's folder, not under a recipe's. **To F03.** `AR-F03-6` Whether a knowledge-base
sync may read a proxy from the environment: the HTTPS client of a sync still lets its library do so; a
download does not (D-F05-32).

### 10.8 Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F05-5** | A server that gives no validator: resume anyway, and let the digest catch a changed file? | No: the download starts again (D-F05-22). The digest would catch it, but only after the whole file arrived, and the fetch would then end `DIGEST_MISMATCH` for a file that is in fact right. Whether every host of today's policy sends one has **not** been checked: no test may contact a host. The first real download, at the milestone's demo, is where it is seen; a host that sends none still downloads, and only loses the resume. |
| **Q-F05-6** | Should `fetch` try once more by itself when a line drops? | No (D-F05-27): the run that called it resumes, and a second attempt inside would double the wait before a person is told. |
| **Q-F05-7** | Is verifying an artifact that is already stored, on every run, worth one read of a file of several gibibytes? | Yes: F04's "already in place" asks that it verifies (D-F04-17), and a damaged file is otherwise found only when an engine fails to load it. |
| **Q-F05-8** | Where is the store when the settings name a `models_dir`? | Under the state root in M3, and the setting is not read (§10.1). |

## 11. The knowledge base's requests (K11 to K14) — builds, formats and stores

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. §11.1 is group A1's; §11.2 is
small or outlined; §11.3 is the candidates tier's part, group C.

### 11.1 A build that is a folder (group A1)

Without a folder, a build is one file, named in the store by its SHA-256 and handed to an engine by that name, with
further files as `parts` an engine is handed one by one (the knowledge base's K07). Five of the new engines
load none of that: they are given **one folder** and find a configuration, a tokenizer and one or more weight
files in it by name (`R-K12-7`; `R-K11-3`; the knowledge base's K-19, request 1).

**D-F05-34 — A build may state its folder: every file of it, by path, each a pin.** A model entry's artifact
may carry `folder: [{ path, artifact }, …]` (F01 §7.2, `KR-FREQ-8`): each `artifact` a pin of kind
`model-file`, the build's own `artifact` among them. The store keeps what it kept — one verified file per
pin, under its digest (D-F05-15, D-F05-16) — and gains one thing, the folder laid out from those files:

```text
<state root>/
  store/folders/<id>/<path>        the build's files, each under the path the release states
  store/refs/folders/<id>.json     which build it is: the model, the main pin, each path with its SHA-256 and size
```

- *`<id>`* is the SHA-256 of the build's list of paths and digests, written one `<sha256> <path>` line each in
  the paths' byte order. Two builds with the same files under the same paths are one folder; a build that
  changes one file is another.
- *A path is the release's, and is held to a form before it names anything on the disk* — the first name in
  the store that is not a digest. Relative, forward slashes, at most eight components and 256 characters; each
  component of `[A-Za-z0-9_. -]`, starting with a letter, a digit or an underscore, not ending in a dot or a
  space, and not a name the system reserves for a device, in any letter case; no two paths equal without
  regard to letter case; no path a folder of another. A build that breaks one is not offered
  (a new catalog problem, `FOLDER_PATH_REFUSED`, on that build; the other builds and models are read as
  before, D-F05-4).
- *A file of the folder is a hard link to its stored file*, so a build's bytes are on the disk once, and
  where the file system refuses a link, a copy, hashed as it is written. Never a symbolic link: an engine
  that resolves one would be given a name under `store/blobs/`, and F10 hands an engine no link.
- *Laid out whole or not at all:* built beside its place and renamed into it, the reference written last.
  `fire_store::lay_out(model, artifact)` answers the folder only when every file of the build is stored and
  verified; "in place" is the reference, and under it every path an ordinary file of its pin's size.
- *What is counted.* A folder's size is the sum of its pins' sizes; the catalog's `bytes` for the build,
  the disk plan (D-F05-9) and the estimator's weights (F06) read that sum. A link costs no room, a copy
  does, and the disk plan asks for a copy's room unless the store's volume is known to link.
- *Removal and collection.* `remove` of a build removes its folder and its reference first, then each stored
  file no other build names (D-F05-28's proof, per file). A folder with no reference, or a reference whose
  build no release names, is collected like an unreferenced file.
- *Never both.* A build with a `folder` states no `parts`: a part is a file handed over by its role, a folder
  is handed over whole. `CatalogArtifact` gains `folder` (each path with its pin, size and digest).

*What the engine may do with it.* Read it. In system scope the files are another account's (F19); in user
scope an engine that writes into a file of the folder would write into the stored file behind a link, so the
store marks a stored file read-only when a folder first links it, and a file that is no longer its pin's
size is `SIZE_MISMATCH` at the next lay-out, never served.

*In the code* (the store's half; the recipe's and the supervisor's are F04 D-F04-175 and F10 D-F10-123):

- `fire-types`: `CatalogArtifact.folder` (`CatalogFolderFile`: path, pin, size, digest), absent where a build
  states none; the catalog problem `FOLDER_PATH_REFUSED`; the reference document `FolderRef`
  (`schemas/folder-ref.schema.json`); and the paths' rule, `recipe::build_folder_refusal`, beside the
  `FolderPath` it adds to — the catalog's half of `fire-store` holds no number of its own.
- `fire-store` `catalog`: a build's folder is joined to its pins and its `bytes` become their sum. A build is
  kept out — it stays in the entry with no size and no folder, as a file without a pin does, and a problem
  says why — for a path of a refused form, two paths that are one name, a file that is a folder of another, a
  member of a folder file this Fire does not read, `parts` beside the folder, or a folder that does not name
  the build's own file exactly once (`KR-FREQ-8`: without it the folder is not that build's; with it under two
  paths the file would be counted, and fetched, twice). A file of the folder without a pin, or whose pin is no model file, is `PIN_MISSING` or
  `PIN_NOT_A_MODEL_FILE` on that pin.
- `fire-store` `folder`: `folder_id`, `Store::lay_out(model, build, cancel)`, `folder_of`, and
  `Store::remove_folder(record)`, which takes a proof of its own — a record whose action is
  `remove_model_folder`, naming the build and the folder's id (F04 D-F04-175) — removes that folder, its
  reference and what a stopped lay-out left beside it, and leaves the stored files to their own records.
  `folder_standing` tells a folder that is not there from one a file of which has changed, and
  `folders_of_build` finds the folders laid out of the builds of a main pin: two builds may share one and differ in the files beside it, so every build of the pin is asked, not the first the catalog lists; a start is handed the folder when exactly one is in place, and more than one is `PARAM_UNRESOLVED` naming them, since the pin alone does not say which model's files were meant (test `builds_that_share_a_main_pin_are_found_by_the_folder_laid_out`). `lay_out` answers nothing while a file of the build is not stored and listed
  for its pin; a folder in place is answered and nothing is written. The codes are the store's own:
  `SIZE_MISMATCH` for a file of a folder in place that is no longer its pin's size, `DIGEST_MISMATCH` for a
  copy whose bytes are not the pin's, `PATH_REFUSED` for a path the catalog would have refused.
- `fire-store` `disk`: of a folder, `download_bytes` is the sum and `disk_bytes` is the sum twice — the files
  and a copy of each, since nothing known here says the store's volume links; the consent for a large
  download is asked of what arrives.
- On Windows a read-only file is not removed as it is; the store takes the mark off the stored file it is
  removing. A build's removal by a run's undo is F04's (D-F04-175): the folder by its own record, then
  each file by its own. **Not built here:** the collection of a folder no release names — the store collects
  nothing yet, of files either.

- **A-F05-21** Over a development source: a build of four files, two of them in a sub-folder, is fetched file
  by file and laid out; its files are links where the volume links and copies where it does not (a volume
  that refuses, by a fake); a second lay-out records nothing; a path of each refused form keeps the build out
  with its code and leaves the others; one file's length changed is `SIZE_MISMATCH`; `remove` takes the folder
  and leaves a file another build names. *As tested:* the files are put in the store by its own reference
  writing, as a fetch leaves them (a fetch of each pin is the path the store's own tests cover).
- **Not proven here:** a real engine reading the folder; hard links on each system's usual file system are,
  by the tests.

### 11.2 Levels, formats and other stores

**D-F05-35 — `signed-feed` is what the pin's author did, not a check Fire makes** (`R-K11-6`; declined as a
check). Fire compares a download with the digest the signed release states, and that is the whole check
(D-F05-16). `supply_chain` is carried and shown; no level makes Fire fetch or verify a publisher's feed, which
would be a second trust root with a key per publisher. *Asked of the knowledge base:* say so in the level's
description. `docs/` says the same where the levels are listed.

**D-F05-36 — A format of an engine's own is `own`** (`R-K12-16`; changed; group D). The catalog's format list
gains one word, for any engine: a file in a format only the engines its build names load. Fire never opens
such a file — no header is read, no tensor type checked — and offers it only with one of those engines,
once the knowledge base's shared list states the word.

**D-F05-37 — Declined: a model inside its engine's image, and a format that runs code when opened**
(`R-K12-11`). A planned model is bytes the store fetched and compared with a pin of its own, with a size the
memory plan reads and a licence block of its own; a model that arrives inside an image has none of the three.
And a serialisation that can run code when it is opened is never a build (architecture §16.2), whichever
program would open it.

**D-F05-38 — A model in another program's store is known by its digest** (`R-K12-4`; changed; outline, group
A2). Where a scan found a store (F02 D-F02-73), a file in it whose SHA-256 is a curated pin's **is** that
build: Fire references it and never moves, links into or deletes anything of that store. For an
adopted engine that serves from its own store, the name a request must carry is read from the store's own
records for that file, and F11 rewrites `model` to it (F11 D-F11-118). The knowledge base states no table of
names. *Made concrete by D-F05-45 (§13), which amends "references it": for Fire's own
engines the file is brought into the store by a link or a copy, and the other store is never written.*

**D-F05-39 — A file's tensor types are compared with the build's before it counts as usable** (`R-K11-13`;
outline, group D). An engine article states the tensor type numbers its pinned build reads; after a fetch,
and before the file is offered to that engine, the header the probe already reads (F02) is compared with
that list. A type outside it is `MODEL_FILE_NOT_READABLE_BY_BUILD`, on that file with that engine. It matters
most for a candidate (§11.3), whose file nobody here has loaded.

### 11.3 A candidate build (group C)

The tier, how it is read and what "taken" means are F03 §12.4.

**D-F05-40 — A build of a taken candidate is a pin Fire writes from its line, and is fetched as a pin is**
(`R-K13-4`). For each build of a taken line (F03 D-F03-59) the release carries one pin:

| The pin's | Is |
|---|---|
| `id` | `candidate.<repo8>.<the build's SHA-256>`, `<repo8>` the first eight digits of the SHA-256 of the repository in lower case. The hub holds one file in many repositories, each under its own licence, and a pin's licence and the consent it asks are its repository's: an id of the file alone would let one repository's pin stand for another's. The id is the same in every release that holds that build of that repository |
| `kind` | `model-file` |
| `urls` | one address: the manifest block's `url` form with `{repo}`, `{revision}` and `{file}` filled, each exactly once. A form that does not hold each exactly once gives no pin |
| `bytes`, `sha256` | the build's own, as the hub published them at that commit |
| `licence` | the line's `licence.spdx` |
| `restricted` | the line's `licence.restricted`, the word |
| `requires_acceptance` | whether the licences policy's row for the line's `licence.class` asks the consent `licence`. Absent when the policy has no such row it can read: then nothing says, and the candidate is kept out by the ranking with `LICENCE_CLASS_UNKNOWN`, whatever its restriction (F06 D-F06-21) |
| `gated` | whether the line's `gated` is anything but `false` |
| `supply_chain` | `hashed-archive`: a digest the hub publishes, and nothing more |

The address is held to the release's host policy like any address (D-F05-20) — before a pin is made, so a
tier whose form names a host the release does not allow gives no pin at all — and again on every request
and redirect of the fetch. The bytes are counted against the pin as they arrive and compared with its digest
from the disk before the file is given its stored name (D-F05-23, D-F05-16). It is stored under its digest
like any file, and `store/refs/` lists it under its id. A `gated` build needs the user's own hub token, as
a gated curated file does; `fire_store::gated` is not built yet (plan, "the first gated pin"), so until it
is such a fetch ends `GATED`, and the plan says before it is approved that the hub hands the file only to an
account that accepted its terms. Nothing about a candidate is fetched by a default plan, a sync or an
update.

*When a candidate is promoted.* Its digest becomes a curated pin's and the build leaves the tier (the
knowledge base's D-K13-12). The stored file is the same file: the store names it by its digest, and the
curated pin finds it there without a second download.

**D-F05-41 — The consent `untested_model` is the download's own flag** (`R-K13-4`, `R-K13-2`). A consent in
Fire is a flag of the action that downloads, made by the one function that reads a pin for consent
(`fire_recipe::download_facts`), checked by the store before the first request and by the executor before
the action, and given by an approval. `untested_model` is one more such flag: it is raised for a pin that
the release says is a taken candidate's, beside whatever the pin's licence and size raise. It is asked for
and recorded like any consent; without it the action is `CONSENT_MISSING`. **No policy gives it**
(`fire_agent::policy_gives` answers no, whatever the operator's policy says): an approval by policy
therefore never covers a plan that holds a candidate, which is the last of the walls of F09 D-F09-142. The
word has to stand in the knowledge base's `consent_flag` first (`KR-FCAND-2`, F01 §8.2).

**D-F05-42 — The licence of a candidate is shown as the tier states it, with the step its class asks**
(`R-K13-8`, `R-K13-3`). Nothing about a licence is in Fire: the classes, their steps and their sentences are
the release's. Wherever a candidate is shown — a plan, a list, a document of the local API — it carries one
block, `UntestedLicence`, made of:

| Member | From | Shown as |
|---|---|---|
| `claim` | the manifest block's `claim`, word for word | the tier's own sentence, first. Absent in a release from before the sentence: then none is shown, and none is made up |
| `tag`, `name` | the line's `licence.tag` and `name` | "tagged `<tag>` by its uploader", with the name behind `other` |
| `spdx`, `commercial` | the line's | the licence the terms shown are those of |
| `class` | the line's `licence.class` | the class, by its word |
| `says` | the line's `licence.says`, word for word | what the licence restricts. Absent on a permissive one |
| `by`, `model_licence` | the line's | "the terms shown are the model's own (`<model_licence>`), by its `<base | architecture>`", where the line says so |
| `step` | the `ui` of the policy's row for `class` | nothing, a notice, an acceptance, or "off unless you switch it on" |
| `describe` | that row's sentence | what the class means |
| `consent` | that row's `consent` | the flags the class asks, beside `untested_model` |
| `page` | the block's `url` form up to and with `{repo}`, filled | where the repository's own page is: the tier carries no licence text |

A class the policy has no readable row for gives no `step`: the candidate is kept out with
`LICENCE_CLASS_UNKNOWN` (F03 D-F03-53), and its block says so instead of a step.

**D-F05-43 — A class that is off by default is switched on by saying what it asks, for one run.** The two
such classes ask for a statement only the person can make: that the machine is not used commercially, or
that it is used for research or evaluation. `fire plan` and `fire setup` take `--licence-use <class>[,…]`,
and the local API's run request the same list: each word a class of the release whose step is
`off-by-default`. It is kept in the run's constraints (`licence.enabled`) and so in its record, and it
switches the class on for that run and no other. A word that is no such class of the release is a usage
error that names the classes that are. An operator's policy (F19 D-F19-13) switches classes on as before;
the flag adds to it and never takes away. *Why a statement per run and not a setting:* a setting made once
would be read by every later plan, and "I use this machine for research" is true of a use, not of a machine. The person's own statement, made for
one run, is enough.

- **A-F05-22** (D-F05-40, D-F05-41) Over a development source and a tier of the test: a taken candidate's
  build is fetched to its digest and listed under `candidate.<repo8>.<sha256>`; a body one byte longer, a body with
  another digest, a redirect to a host the release does not allow and a form that names such a host are each
  refused with the code a curated pin gets; without `untested_model` the store answers `CONSENT_MISSING`
  before any request, and an approval by a policy that gives every other flag does not give it; a gated
  build the host answers 401 for is `GATED`; a build whose digest a curated pin of a later release states is found
  in the store by that pin with no request.
- **A-F05-23** (D-F05-42, D-F05-43) A line of each class of the release gives a block whose `step`, `describe`
  and `consent` are that class's row and whose `claim`, `says`, `tag`, `by` and `model_licence` are the
  tier's bytes; a class with no row gives no step; a candidate of an off-by-default class is kept out with
  `LICENCE_NOT_ENABLED` until `--licence-use` names its class, and the run's record then holds the word; a
  word that is no off-by-default class of the release is refused.
- *In the code:* the pins of a taken line and the fetch are `fire-store`'s `candidates.rs`; `untested_model`
  is a word of `fire-types`, raised in `fire-recipe`'s `class.rs` and given by `policy_gives`. **Not proven
  here:** a fetch from the hub itself — the tests download no model; the address, the checks and the redirects
  are proven over the development source, as every curated pin's are.

## 12. Candidates that are folders — their pins and their folder

The knowledge base's spec K17 (rule A decided, about 28,000 folder lines) makes folders candidates of the tier:
safetensors and MLX repositories, for text and for embeddings. It asks five things of Fire (`R-K17-1` …
`R-K17-5`).

**D-F05-44 — A folder candidate is pinned file by file and laid out as a curated folder is** (`R-K17-1`).
For a build with `folder`, the release in use carries one pin `candidate.<repo8>.<sha256>` for each of its files,
each written from the line's `repo` and `revision` and the file's `path` in the block's address form, and
held to the release's hosts exactly as a single file's is (D-F05-40). The build's own pin is its first
weights file's — its `file` — so a plan names it by one id, as it names a curated folder build, and the store
lays the folder out from the pins' paths under its own rules (D-F05-34): a path the store refuses costs that
build, with the store's reason. The consent `untested_model` is asked once for the build, and the step of
its licence's class once, whatever the number of its files.

- **A-F05-24** A taken folder line with a configuration, a tokenizer and two weights files gives one pin per
  file and one folder; a file whose address leaves the release's hosts, or whose path the store refuses,
  costs the build and not the line's other builds; the review asks `untested_model` once.

## 13. What is already on the machine — models (group A2)

The review of the probe's gaps ranks "use what is already on the machine" seventh: a person who already keeps
models in another program's store, or in a model hub's cache, should not download them again. This section
makes D-F05-38 concrete for the files Fire's own engines load, and replaces D-F05-13's "not counted yet". An
engine already installed is F10 §12.4.

**D-F05-45 — A file found on the machine whose SHA-256 is a pin's is adopted into the store, never moved or
changed** (`R-K12-4`, for Fire's own engines; amends D-F05-13, and D-F05-38's "references it").

- *Found.* The files the probe lists in the stores the scan found (F02 D-F02-22; the release's scan, D-F02-73),
  each with its path and its size. Nothing else on the disk is looked at.
- *Which build it is.* A found file is a candidate for a pin only when its size is exactly the pin's `bytes`;
  only then are its bytes read, all of them, for their SHA-256. Equal to the pin's: the file **is** that build.
  Anything else is reported and not used — a file of no pin's size, or of a pin's size and another digest —
  with its reason (D-F05-47).
- *Never.* A found file is never moved, renamed, written, truncated or removed; its mode, owner, access list
  and attributes are never changed; nothing is written in the other store. Fire's store adds a name of its
  own, or a copy, and that is all.
- *Into the store as a download's bytes arrive.* The bytes reach a staging name of the store,
  `downloads/<sha256>.found` (never a download's partial), and are compared with the pin from the disk before
  the one rename to `store/blobs/<sha256>` (D-F05-23, D-F05-16): a file that is not the pin's when it is
  brought in is not stored, and nothing of the found file is touched.
- *Verified before use as any stored file.* A linked file is checked wherever a downloaded one is (D-F05-16):
  its bytes are another program's to change, and a linked file changed behind Fire's back is refused there
  with `DIGEST_MISMATCH`, as a downloaded file changed on the disk is.
- *Linked or copied.* The store adds a name for the same file — a hard link made under the state root — only
  when all of these hold; otherwise it copies, reading the digest as it copies:
  - the scope is `user`. In `system` scope the store is the administrator's alone, and a share of a stored
    file to the engines' account reaches every name of a linked file (F19 D-F19-81, D-F19-82): a copy, always;
  - the other store names its files by their digest (the layouts `content_addressed` and `hub_cache`): such a
    store never rewrites a file in place. A file of a plain folder may be rewritten by its owner, and is copied;
  - the found file is on the store's volume, and the system makes the link. A refused link is a copy.
- *A linked file is never marked.* The store changes no attribute of a stored file whose reference says it is
  linked: a folder that holds it lays out a copy of it, not a link (D-F05-34's read-only mark would change the
  other program's file).
- *What the reference says.* `source: found` (`ArtifactSource`), and `linked: true` for a link. Removing the
  artifact (D-F05-17) removes Fire's names — the link or the copy, and the reference — and never the found file.
- *Consent.* Adopting is no download: the pin's `large_download` and `metered_network` are not asked for it.
  `licence`, `restricted_licence` and `untested_model` are asked as for a download — the terms are the build's,
  wherever its bytes are.

**D-F05-46 — What was read of a found file is remembered, and the plan says it is adopted.**

- *Read when.* A setup run, which holds the lock, reads before it plans the digest of every found file whose
  size is the `bytes` of a pin of the release in use, and that it has not read already. Few files have a pin's
  size exactly; each is read once. The run says so as it goes — in the text voice, one line on the standard
  error per file read, with its bytes; no event is written, since the run does not exist yet — and its
  cancel is read between blocks. A plan without the lock (`fire plan`) reads no file and uses what is
  remembered.
- *Remembered.* `store/found.json`: for each file read, its path, size, modification time and identity, and its
  SHA-256. The identity is the device and the file's number on Linux and macOS; on Windows it is the file's
  creation time, which the store can read without a handle's file id. A remembered digest counts only while
  the size, the time and the identity are the same; otherwise the file is read again, or, without the lock,
  not offered.
- *It only saves work in planning.* A creation time is a weak identity — whoever may write a file may set its
  times — and so is a modification time anywhere. What `store/found.json` says decides only what a plan
  offers. **Adoption never trusts it:** the file adopted is read whole at adoption time, through the store's
  own name for a link and as it is copied for a copy, and compared with the pin before it is stored; a file
  that is not the pin's is refused there, whatever was remembered (D-F05-45), and checked again before use as
  every stored file is. Where the store can later read a volume's file id, as F19 D-F19-81 does through a
  handle, the identity becomes that.
- *In the plan.* A `fetch` or `store_model` action of a pin a remembered found file is: the review's download
  row says `found: { store, link }` — the store's kind from the scan, and whether it would be linked — and the
  disk plan counts no download and, for a copy, the file's bytes once. The plan's digest covers it, so a plan
  approved as an adoption is carried out as one.
- *A plan made through `fire serve`* passes the same lookup. That covers the run the local API is asked
  for (the page's **Plan**), a pick, and a plan carried on after its question is answered. The lookup is over what
  `store/found.json` remembers, with the root's scope deciding link or copy, as `fire setup` decides it. Such a
  plan reads no file. Reading a model file can take minutes, a plan the page asks for is made while the page
  waits, and a server takes no work of minutes for a request. So a file first seen is offered once a setup run
  has read it: `fire setup`, or a run that `fire serve` carries out. The next plan then offers it.
- *A run carried on keeps to what was approved*. That is a run approved and then resumed, or a run
  that `fire serve` carries out after its approval. It resolves its list again for the check against the
  approved digest. For each found file it then uses what its own review recorded, not what `store/found.json`
  says now. Without this, a file the run itself has just read, which its plan did not offer, would change the
  list, and the run would stop with `ACTIONS_CHANGED` before doing anything although nothing it was approved for
  had changed. So the list it checks is the one that was approved, and each adoption still reads its file when
  it is carried out, as the next point says.
- *Carried out.* The action adopts the file (D-F05-45), and downloads nothing when it cannot: no consent was
  asked for a download. When the file is no longer the one the plan saw — its size, times or identity differ
  from what was read, or it is gone — the action fails with `FOUND_FILE_CHANGED`. When it is still as it was
  read and its bytes do not hash to the remembered digest — a remembered digest made stale — the store's
  verification refuses it with `DIGEST_MISMATCH`, as it refuses any file whose bytes are not the pin's
  (A-F05-25, A-F05-26). Either way nothing is stored, and a plan made again offers the download.

**D-F05-47 — What is found and not used is reported.** `fire models found` lists, without the lock and
reading nothing, the found files the last setup or probe saw: each with its store, its size, and one of
`adoptable` (with the pin's id), `stored` (the store already holds the build), `not_read` (of a pin's size,
not read yet), `no_pin` (no pin of the release has its size) or `another_digest`. Paths are shown to the person
at the machine and never leave it: no event to the Ever API, no telemetry carries one.

- **A-F05-25** (D-F05-45) Over temporary folders: a found file of a digest-named store in `user` scope is linked
  (the store's file and the found one are the same file) and its reference says `source: found, linked: true`;
  a file of a plain folder is copied; in `system` scope a file of a digest-named store is copied; a file whose
  bytes are not the pin's is not stored and leaves no partial; the found file keeps its bytes, mode, time and
  name through every case and through the artifact's removal; a folder build holding a linked file lays out a
  copy and marks nothing; a linked file changed through the found name after adoption is refused by the store's
  verification with `DIGEST_MISMATCH`, as a downloaded file changed on the disk is.
- **A-F05-26** (D-F05-46) A setup run reads the digest of a found file of a pin's size and no other; a second run
  reads none; a file whose time changed is read again; a plan made without the lock offers a remembered file
  and offers none whose time changed; an adoption's review row says `found` and asks no `large_download`; a
  found file changed between approval and run fails the action with `FOUND_FILE_CHANGED` and fetches nothing;
  a remembered digest made stale — the file's bytes changed and its size and times set back to what was read —
  is still offered by the plan, and the adoption refuses the file with `DIGEST_MISMATCH` and stores nothing.
- **A-F05-27** (D-F05-47) `fire models found` lists each state, reads no file, and takes no lock.
- **A-F05-28** (D-F05-46) Through `fire serve` over the path's fixture, with a found file of the model's
  pin in a store the profile lists:
  1. While nothing has read the file, the plan the local API makes offers the download, and `store/found.json`
     stays unwritten. The approved run reads the file and still carries out the download it was approved for:
     it does not stop at `ACTIONS_CHANGED`, the stored file says `source: development` (the fixture's source),
     and `store/found.json` now remembers the found file.
  2. Once the file is remembered, the plan the local API makes offers it: its download row says
     `found: { store, link: false }` and asks no `large_download`. The approved run adopts it: the stored file
     says `source: found`.
- *In the code:* `fire-store`'s `adopt`, `ArtifactSource::Found`, `StoreRef.linked` and the folder's copy of a
  linked file (D-F05-45); `store/found.json`, the setup run's reading, the plan's `found` row and disk count and
  the action's adoption (D-F05-46) — plans made through `fire serve` pass the lookup over what is remembered,
  and a run carried on resolves its list on what its review recorded; `fire models found` (D-F05-47, F15).
- **Not proven here:** a real other store on a machine; the fixtures stand for its layouts.

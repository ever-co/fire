# F03 — Knowledge-base client

**Status:** written for M1. Built in M1: the bundle format contract, the verifier, the store under `kb/`, the
typed indices, the predicate evaluator, the profile summary, the lexical index and the four retrieval stages,
with `fire kb` in the command line. The network transport (Q-F03-1) and the `MachineProfile` adapter are built
as well.

**Owns:** `crates/fire-kb`, the `kb` modules of `crates/fire-types`, `schemas/kb/`, the `fire kb` commands.
**Depends on:** F01 (`fire-types`, `fire-state`).

## 1. Why

Everything Fire knows about engines, drivers, models, hardware classes, policy and tuning comes from one place:
a signed knowledge-base bundle. Fire's code holds none of that knowledge (AGENTS.md rule 2). So this crate is the
only door the knowledge comes through, and that makes it the **trust boundary** of the product: an AI agent that
installs drivers on someone's machine is only safe if everything it reads has been signed by someone who can be
held to it, and if nothing it reads can become an instruction.

Three sentences, which nothing in this crate may weaken (architecture §16.6):

1. **Prose is advice and is never executed.** An article's body can change what the user is told; it can never
   change what Fire does.
2. **A recipe may only use the closed step vocabulary.** A recipe is data; an unknown field is a refusal, not a
   warning.
3. **A recipe may only download artifacts pinned in the signed manifest.** No URL, no host and no hash reaches
   Fire from anywhere else.

The crate therefore fails closed: every reason a bundle can be rejected has a name, a code and a test, and there
is no "could not check, continue" path anywhere.

## 2. Scope

**In.** The bundle format contract (§3). Fetching a bundle for a channel and schema major, including the
development override `--kb-source <dir>`. Verification: signatures, roles, policy, freshness, anti-rollback, the
archive hash, the unpack limits, every file hash, unlisted files, the artifacts index, the schema major and the
minimum Fire version. Atomic unpacking into the state root through `fire-state`. The trust record and the current
pointer under `kb/`. Typed access to all fourteen compiled indices. The predicate grammar and its evaluator. The
profile summary derived from `classes/rules.yaml`. The lexical (BM25) index and its cache. The four retrieval
stages with the token budget. Offline and past-expiry behaviour. The download host allowlist, exposed for F05 to
enforce.

**Out.** Writing the knowledge base, validating it and compiling it: that is `ever-co/fire-kb/tools`, and this
spec is the contract those tools meet. Executing a recipe (F04). Downloading an artifact (F05) — this crate hands
over the pin and the allowlist, nothing else. What a plan means (F09). The machine profile's content (F02); this
crate consumes facts through a trait (D-F03-30). Any use of the knowledge the indices carry: thresholds, weights,
engine names, model names — none of it is interpreted here beyond the predicate grammar and the class rules.

## 3. The bundle format contract

This section is normative. It is the one text the two repositories are checked against: `ever-co/fire-kb`'s
compiler produces exactly this, and Fire accepts exactly this and nothing else. Where this section and the
knowledge-base tools disagree, the tools are right and this section is wrong — it is written from them, and
§8 records the places where the tools and the design differ.

### 3.1 Where a release lives

A release of schema major `1` on channel `c` (`edge`, `beta` or `stable`) is published as the assets of a release
of the repository `ever-co/fire-kb`:

| Asset | In release | Contents |
|---|---|---|
| `latest.json` | `kb-1-<c>` (rolling) **and** `kb-1-<c>-<n>` | the unsigned pointer to the newest release `n` |
| `kb-1-<c>-<n>.tar.zst` | `kb-1-<c>-<n>` | the bundle archive |
| `manifest.json` | `kb-1-<c>-<n>` | the signed trust root |
| `manifest.json.minisig` | `kb-1-<c>-<n>` | the signatures over `manifest.json`'s exact bytes |

`n` is the KB release base plus the channel branch's commit count, so it rises monotonically per channel. The rolling release only ever
moves forward.

### 3.2 `latest.json` — an unsigned pointer

Schema `ever-fire/latest@1`. It carries no trust whatsoever: Fire uses it only to learn **which** release to
fetch, and then verifies that release from the manifest alone. Fields: `schema`, `major` (always `1`), `channel`,
`release`, `tag`, `bundle`, `manifest` (always `manifest.json`), `signature` (always `manifest.json.minisig`),
`manifest_sha256`, `created`, `expires`. `manifest_sha256` lets Fire notice a mismatched asset set early; a
mismatch is a refusal (`LATEST_MISMATCH`), never a reason to accept the manifest.

### 3.3 `manifest.json` — the signed trust root

Schema `ever-fire/kb@1`, canonical JSON (sorted keys, two-space indentation, LF, one final newline). Fire hashes
and verifies **the bytes it received**; it never re-canonicalises before hashing.

| Field | Meaning for Fire |
|---|---|
| `schema` | must be exactly `ever-fire/kb@1`; anything else is `UNSUPPORTED_SCHEMA` |
| `channel` | must equal the channel asked for |
| `release` | the anti-rollback counter; an integer ≥ 0 |
| `created`, `expires` | `YYYY-MM-DDTHH:MM:SSZ`, whole seconds, from the commit time |
| `min_fire_version` | the lowest Fire version that may read this bundle |
| `source` | `{repo, commit}` — recorded, shown, never trusted |
| `hosts` | the download host allowlist, lower-case host names |
| `bundle` | `{name, sha256, bytes, unpacked_bytes}` — so the archive is checked **before** it is unpacked |
| `files[]` | `{path, sha256, bytes}` for every file in the archive |
| `artifacts_index` | `{path: "index/artifacts.json", sha256}` — a second, named binding of the pin list |
| `keys.next` | minisign key ids announced for the following release (the rotation path) |
| `signatures.policy` | `dev-or-maintainer-and-ci` on `edge`, `maintainer-and-ci` on `beta` and `stable` |

### 3.4 `manifest.json.minisig` — the signatures

Minisign format, pre-hashed Ed25519: algorithm `ED`, the signed message is `BLAKE2b-512(manifest.json bytes)`. A
block is four lines — untrusted comment, `base64("ED" ‖ key id (8) ‖ signature (64))`, `trusted comment: …`,
`base64(signature over (signature ‖ trusted comment))`. **Several blocks live in one file**, one per role, and a
standard minisign tool reads the first. The trusted comment is exactly

```text
timestamp:<epoch>\tfile:manifest.json\tchannel:<c>\trelease:<n>\trole:<r>
```

The **role is bound by Fire's key configuration**, never by the file: a key is trusted in the role its committed
file name gives it, and a block whose trusted comment claims another role for that key is `ROLE_MISMATCH`.

### 3.5 The archive

A zstd frame around a ustar archive. Regular files only — no directory, link, device or long-name entry. Paths
are relative, forward slashes, sorted, at most 240 characters, with no empty, `.` or `..` segment, no backslash
and no colon. Mode `0644`, uid and gid `0`, mtime = `created`. Limits: archive 256 MiB, unpacked total 1 GiB, one
file 128 MiB, 100 000 entries.

Contents:

- `index/<name>.json` — all fourteen index files, always present: `articles`, `recipes`, `models`, `artifacts`,
  `classes`, `policy`, `services`, `adapters`, `bench`, `scan`, `providers`, `brains`, `prompts`, `results`.
  Each is canonical JSON (sorted keys, compact, LF, final newline) in the envelope `{"schema": "ever-fire/kb@1",
  "index": "<name>", …}`.
- `files/<repository path>` — every knowledge-base file a reference uses (configuration templates, HTTP bodies,
  Python locks, benchmark inputs, adapter workflows). Text files are normalised to LF and BOM-stripped before
  hashing.

Every `body_ref`, `template`, `workflow` and `prompts` value inside the indices has already been rewritten by the
compiler to its `files/…` path, and an artifact pin shipped as a file carries `bundle_path`. Fire resolves such a
reference only inside the unpacked release directory and only against a path the manifest lists.

### 3.6 Verification order

Fail closed, in this order, one typed reason per failure (D-F03-10). The codes are the knowledge-base tools' own
codes, so one failure has one name in both repositories.

| # | Check | Code on failure |
|---|---|---|
| 1 | the manifest parses | `MANIFEST_UNREADABLE`, `MANIFEST_INVALID` |
| 2 | `schema` is a supported major | `UNSUPPORTED_SCHEMA` |
| 3 | `channel` is the one asked for | `CHANNEL_MISMATCH` |
| 4 | `signatures.policy` is this channel's policy | `POLICY_MISMATCH` |
| 5 | every block parses; its key is trusted; the signature verifies; the trusted comment names this channel, release and role | `SIGNATURE_MISSING`, `SIGNATURE_MALFORMED`, `UNKNOWN_KEY`, `BAD_SIGNATURE`, `TRUSTED_COMMENT_MISMATCH`, `ROLE_MISMATCH` |
| 6 | the verified roles satisfy the channel's policy | `SIGNATURE_POLICY_NOT_MET` |
| 7 | `expires` is in the future; `created` is not more than a day ahead | `EXPIRED`, `NOT_YET_VALID` |
| 8 | `release` is not below the channel's floor | `ROLLBACK` |
| 9 | this Fire is at least `min_fire_version` | `FIRE_TOO_OLD` |
| 10 | the archive's size and SHA-256 match `bundle` | `BUNDLE_MISSING`, `BUNDLE_HASH_MISMATCH` |
| 11 | the archive unpacks inside the limits, with safe paths and regular files only | `UNSAFE_PATH`, `UNSAFE_ENTRY`, `DUPLICATE_ENTRY`, `TOO_LARGE`, `ARCHIVE_CORRUPT` |
| 12 | every listed file is present and matches its size and hash | `FILE_MISSING`, `FILE_HASH_MISMATCH` |
| 13 | no file in the archive is unlisted | `UNLISTED_FILE` |
| 14 | `artifacts_index.sha256` equals the listed hash of `index/artifacts.json` | `ARTIFACTS_INDEX_MISMATCH` |
| 15 | all fourteen indices are present and parse against their types | `INDEX_MISSING`, `INDEX_INVALID` |

Checks 9 and 15 are Fire's, not the tools'. Nothing is written to the state root before check 15 passes.

## 4. Decisions

### The crate and its trust root

**D-F03-1 — One crate, the trust boundary.** `crates/fire-kb` depends on `fire-types` and `fire-state` and on no
other crate of the workspace. It executes nothing, starts no process, and writes nothing outside the state root.
It forbids unsafe code.

**D-F03-2 — Fire declares the schema majors it reads.** `fire_kb::SUPPORTED_SCHEMA_MAJORS` is `[1]` and
`KB_SCHEMA` is `ever-fire/kb@1`. A bundle whose `schema` is not one of those is refused with
`UNSUPPORTED_SCHEMA` before any signature work: an unreadable shape must not be verified, cached or counted for
anti-rollback. Fire asks for the newest major it supports and falls back to the next lower one if that channel
publishes none.

**D-F03-3 — Trusted keys are compiled in, from committed public key files.** `crates/fire-kb/keys/<channel>/<role>-<name>.pub`
is read at build time with `include_str!`, and the file name binds the role exactly as it does in the knowledge
base (`dev`, `maintainer` or `ci`). Nothing at run time can add a key: there is no key file in the state root, no
environment variable and no download. Key **rotation** is therefore a Fire release: `keys.next` in a verified
manifest is recorded in `kb/current.json` and shown by `fire kb status`, so an operator can see which key the
next release will use, but Fire does not trust it until a build carries it. The committed keys are one `dev` key on
`edge`, and one `maintainer` and one `ci` key on `beta` and on `stable`, the same pair on both.

**D-F03-4 — Signature format.** Minisign, pre-hashed Ed25519 (`ED`), BLAKE2b-512 over the manifest bytes, several
four-line blocks in one file, one per role (§3.4). Only `ED` is accepted; a legacy non-pre-hashed block is
`SIGNATURE_MALFORMED`. Verification is strict (`verify_strict`), so a small-order or non-canonical point fails.
Both the file signature and the global signature over `signature ‖ trusted comment` must verify, which is what
stops a trusted comment from being edited.

**D-F03-5 — The signature policy is a table in code, per channel, with no fallback.**

| Channel | Accepted |
|---|---|
| `edge` | one `dev` signature, **or** both `maintainer` and `ci` |
| `beta`, `stable` | both `maintainer` and `ci` |

A `dev` signature never counts on `beta` or `stable`, not even when no other key is available. The manifest's
recorded `signatures.policy` must equal Fire's own name for the channel's policy, so a manifest compiled under a
different rule is refused before its signatures are looked at.

**D-F03-6 — A block with an unknown key is ignored, not fatal, unless no block was usable.** A release signed by
`maintainer` + `ci` + a future `dev` key must still verify on a Fire that only knows the first two. So an unknown
key id is collected; if **no** block verified and at least one key was unknown, the reason is `UNKNOWN_KEY`;
otherwise the policy check decides. This matches the knowledge-base tools exactly.

**D-F03-7 — Freshness.** `now >= expires` is `EXPIRED`. `created > now + 86 400` is `NOT_YET_VALID`: one day of
clock skew is tolerated, because a machine with a wrong clock must not be able to accept a bundle made for the
future. Expiry windows are the knowledge base's (14 / 30 / 90 days for `edge` / `beta` / `stable`); Fire reads
`expires` and never computes it.

**D-F03-8 — Anti-rollback per channel.** `kb/trust.json` holds, per channel, the highest release Fire has ever
accepted on it with compiled-in keys, and when. A manifest whose `release` is **below** that floor is `ROLLBACK`.
A release **equal** to the floor is accepted (it is the same content; a re-sync is a no-op). The floor only ever
rises, and it rises only after a release has been verified **and** unpacked successfully, so a half-written
release cannot lock out the one that works.

**D-F03-9 — The minimum Fire version is checked by Fire.** `min_fire_version` is compared against this build's
version, numerically per component (`major.minor.patch`). A bundle that needs a newer Fire is `FIRE_TOO_OLD`, and
`fire kb status` says so, because the fix is a Fire update, not a knowledge-base one.

**D-F03-10 — One typed reason per failure, with a stable code.** `RejectReason` is a closed enumeration whose
`code()` returns the strings of §3.6. Every reason carries what is needed to act on it (the path, the key id, the
two release numbers, the two hashes) and nothing else: no host path, no secret. `fire kb sync --json` prints the
code, so a script and a controller branch on it. The reason set is additive; a code is never reused.

### Fetching

**D-F03-11 — A bundle source is a trait.** `BundleSource` answers two questions: what is the newest release on
this channel and major (`latest()`), and give me this asset's bytes (`asset(name, max_bytes)`). The verifier only
ever sees bytes, so every test runs without a network.

**D-F03-12 — The development override `--kb-source <dir>` reads a directory, and verifies it the same way.**
Three shapes are recognised, by what the directory holds:

| Shape | Recognised by | How it is read |
|---|---|---|
| compiled output | `manifest.json` and the archive named in it | the full path of §3.6 |
| unpacked release | `manifest.json`, `manifest.json.minisig` and `index/` | signatures, freshness, rollback, then file hashes over the files on disk; the archive checks are reported as not applicable |
| knowledge-base checkout | `schema/1/` and `tools/` and no manifest | refused with `SOURCE_NOT_COMPILED`, which tells the developer to run the knowledge base's compiler first |

A local directory gets **no** weaker verification: the signature, the policy, the expiry and the hashes all
apply. This is deliberate — the override exists to skip the network, not the trust.

**D-F03-13 — Development keys are a separate, visible trust level.** `fire kb sync --kb-source <dir> --kb-keys <dir>`
**replaces** the compiled-in key set with the public keys in `<dir>` (named `<role>-<name>.pub`, exactly as in
the knowledge base). It is refused without `--kb-source`, every output marks the release `trust: development`,
and such an acceptance **does not** raise `kb/trust.json`'s floor, so a development bundle can never lock a real
release out. Without this a developer who compiles a bundle themselves cannot test anything, because they do not
hold the signing key of the committed public key; with it, the escape hatch is explicit, local, printed and
recorded, which is what the knowledge-base tools' own `kb verify --key ROLE=FILE` already is.

**D-F03-14 — The release-asset source is built on an HTTP transport trait, over one shared client.**
`ReleaseAssetSource<T: HttpTransport>` holds all of the behaviour — the asset names of §3.1, the private-repository
token header, the size caps (`latest.json` at most 64 KiB, the manifest 1 MiB, the signature 64 KiB, the archive
the limit of §3.5), and the `manifest_sha256` cross-check — and is fully tested against a recorded transport.

The one retry on a transport error lives in the client rather than here, because only the client can tell a
failure to reach the other end from a refusal by a server that answered. A status, a reply over the cap and an
address that is not `https` are not retried: they would give the same answer twice and double the wait before
the user is told what is actually wrong.

The transport is `NetTransport`, over the workspace's one HTTPS client (`fire-net`), behind the `net` feature and
on by default. The trait stays for three reasons that have nothing to do with whether a transport exists: the
tests drive the whole fetch path from a recorded table and never open a connection; F07 and F08 fetch over the
same client without this crate knowing; and a target that cannot link the TLS stack turns the feature off and
falls back to `NoTransport`, whose `TRANSPORT_UNAVAILABLE` names the `--kb-source` override. No target needs that
fallback — all six link the stack — but it is tested rather than assumed.

**What this crate does not decide.** `fire-net` refuses only what it can refuse on its own: a plain `http`
address, a reply over the cap, a status that is not a success. Whether an address *may* be fetched stays here,
out of the signed manifest and the release's host policy (D-F03-37). A client that took that judgement would be
a second place where the allowlist lives.

See Q-F03-1 for the stack and why.

**D-F03-15 — Nothing else is fetched.** This crate downloads no artifact, no model and no engine. It hands F05
the pin list and the host allowlist; F05 enforces them.

### The store under `kb/`

**D-F03-16 — The layout.** Everything is reached through `fire-state` (`StateDir`, `RelPath`, atomic writes, the
single-writer lock), so F01's discipline holds for the knowledge base too.

```text
<state root>/kb/
  trust.json              per channel: the accepted release floor and when it was set
  current.json            which release is in use, for which channel and major, and how it was trusted
  releases/<n>/
    manifest.json         the bytes that were verified
    manifest.json.minisig the signatures that were verified
    index/<name>.json     the fourteen indices
    files/…               the knowledge-base files a reference uses
  index/<manifest sha256>/
    lexical.json          the BM25 cache, rebuilt when the manifest hash changes
```

**D-F03-17 — Unpacking is atomic and verified-only.** Files are verified in memory first; then they are written
into `kb/releases/.<n>.<pid>.tmp/` and that directory is renamed to `kb/releases/<n>/`. Every directory component
is created by Fire; a component that already exists and is not a plain directory, or a target file that already
exists, is a refusal. `current.json` is replaced last, so a reader sees the old release or the new one, never a
mixture, and a crash leaves at most a temporary directory, which the next sync removes. `current.json` is a file
and not a link, because Windows.

**D-F03-18 — Old releases are kept, and pruned deliberately.** The two newest releases per channel stay on disk
(the one in use and the one before it, so a bad sync can be stepped back from by hand); older ones are removed at
the end of a successful sync. The lexical caches of releases that are gone are removed with them.

**D-F03-19 — A sync takes the single-writer lock; every read is lock-free.** Loading a release, evaluating a
predicate and answering a retrieval question take no lock, so the server, the command line and a run can read at
the same time. Only `sync` writes.

**D-F03-20 — The posture: offline, stale and expired.** `KbPosture` is derived, never stored:

| Posture | When | What Fire does |
|---|---|---|
| `fresh` | a release is in use and its `expires` is in the future | everything |
| `stale` | the last sync attempt failed, but `expires` is in the future | serves normally; raises a coded warning naming the failure |
| `expired` | `expires` has passed and no newer release could be verified | **keeps serving** the last good release, warns, and refuses to start a new step of safety class `S3` or `S4` until a sync succeeds |
| `none` | no release has ever been accepted | every knowledge question fails with `KB_NOT_SYNCED` |

`expired` does not stop a running plan and does not change a configuration that already works: the knowledge
base going stale may never break a machine that is set up. Refusing new system-level steps is a single predicate,
`posture.allows_system_steps()`, which F04 and F09 ask; this crate never enforces it itself.

### Typed knowledge

**D-F03-21 — The indices are typed in `fire-types`, and the Rust types are the source of truth.** The `kb`
modules of `fire-types` define the manifest, the pointer, the fourteen index envelopes, the article and recipe
entry shapes, the predicate grammar, the class rules, the host policy and the knowledge-base vocabulary. Their
JSON Schemas are generated into `schemas/kb/` and checked in, with the drift test of D-F03-24.

From now on these shapes are owned by `fire-types`, and these files of `ever-co/fire-kb/schema/1/` are its
generated output rather than hand-written sources:

`manifest.schema.json`, `latest.schema.json`, `index-articles.schema.json`, `index-recipes.schema.json`,
`index-data.schema.json`, `predicate.schema.json`, `class-rules.schema.json`, `policy-hosts.schema.json`, and the
enumerations and id patterns of `common.schema.json`.

The article-type, recipe, artifact, service, adapter, scan, bench, result-row, brain, provider and agent schemas
stay the knowledge base's own: they describe what an author writes, and the spec that consumes each (F04, F05,
F06, F07, F10) tightens its Rust type when it needs one.

**D-F03-22 — What is typed and what stays open JSON.** A field this crate reasons about is typed. A field that
belongs to another spec is carried as an open JSON object, exactly as F01 does with `constraints` and `brain`
(`fire_types::Object`), and the owning spec replaces it with a type in its own pull request without a schema
major. So:

| Typed here | Open JSON for now |
|---|---|
| the manifest, the pointer, every index envelope | the recipe body (F04) |
| common article frontmatter: `id`, `type`, `title`, `brief`, `applies_to`, `slots`, `status`, `superseded_by`, `sources`, `reviewed`, `aliases` | the type-specific frontmatter of an engine, model, driver … (kept in `extra`) |
| article sections (`heading`, `anchor`, `text`, `tokens`) and `brief_tokens` | a service definition, an adapter, a scan spec, a benchmark profile, a brain or provider entry (F10, F02, F06, F07) |
| a recipe's computed facts: `path`, `safety`, `consent`, per variant `id`, `safety`, `consent`, `second_reviewer`, `downloads`, `download_bytes` | the intents, residency, licence and threshold policy blocks (F06, F09) |
| an artifact pin's `id`, `kind`, `urls`, `image`, `kb_file`, `bytes`, `sha256`, `supply_chain`, `gated`, `restricted`, `requires_acceptance`, `bundle_path`, `group` | the agent questions, reasons and prompt frontmatter (F09) |
| the class rules, the host policy, the fix `signals`, the guide `decides`, engine `priority`, and the exact-hit result rows | — |

Unknown fields are **kept**, never dropped and never an error: a bundle of the same major may carry a field a
slightly older Fire does not know, and silently losing it would be worse than ignoring it. An unknown value of a
closed enumeration **is** an error, as in F01 (a weaker safety class must never be the result of a guess).

**D-F03-23 — Loading an index validates it.** Each index is parsed into its type, its envelope's `schema` and
`index` fields are checked, and a parse failure is `INDEX_INVALID` naming the file and the pointer. All fourteen
must be present (`INDEX_MISSING`). The indices are loaded once per release and held behind an `Arc`, so a reader
pays for the parse once.

**D-F03-24 — The two repositories' schemas are kept in step by a drift test.** `cargo test -p fire-types --test kb_schema_drift`
compares `schemas/kb/*.schema.json` with what the types generate (as F01's test does for `schemas/`), and, when
`FIRE_KB_SCHEMA_DIR` names a checkout of `ever-co/fire-kb/schema/1/`, also compares a list of **contract points**
with that repository's copies: the members of every shared enumeration, the required properties of every shape
either side owns, the patterns of the shared id and hash types, and — one way only, since the knowledge base may
state more — the optional properties Fire reads by name (spec F06, D-F06-7). It compares meaning and not bytes, because a
generated schema and a hand-written one are never byte-identical. Where the variable is unset the test
skips that half and says so; the pipeline that checks both repositories together turns it on. `docs/contributing-schemas.md` is the page for a contributor.

### Predicates

**D-F03-25 — The predicate grammar is closed, and it is data.** Combinators `all`, `any`, `not`; exactly one
fact term with exactly one operator otherwise. Operators: `eq`, `ne`, `in`, `has`, `has_any`, `has_all`, `gt`,
`gte`, `lt`, `lte`, `ver_gte`, `ver_lt`, `exists`, `matches`. There is no expression language, no arithmetic and
no user-supplied string that is ever compiled into code. A predicate that does not match the grammar is
`INDEX_INVALID` at load time, not a run-time surprise.

**D-F03-26 — Evaluation is three-valued, and unknown is not true.** A term over a fact the profile does not
carry is `Unknown`. `all` is false if any term is false, unknown if any is unknown and none is false, true
otherwise; `any` is true if any term is true, unknown if any is unknown and none is true, false otherwise; `not`
swaps true and false and leaves unknown. **A predicate whose result is unknown counts as false**, and the fact
paths that were unknown are returned with it, so the user and the journal are told why an article did not apply
(KB design §3.3). Nothing silently applies because a fact was missing.

**D-F03-27 — `matches` is anchored and bounded.** The pattern must start with `^` and is at most 256 characters.
Fire implements the small subset the knowledge base's own linter allows — literals, character classes, `.`, `*`,
`+`, `?`, alternation, groups and anchors — with a matcher of our own that has no backtracking blow-up, so no
regular-expression dependency and no catastrophic pattern can reach it. A pattern Fire cannot compile is
`INDEX_INVALID` at load time. `matches` applies to strings only; against anything else it is `Unknown`.
*Added by F04's `run`:* `pattern::Search`, the same subset looked for inside a text and not anchored, for a
recipe's `capture` (F04's D-F04-58; `AR-F03-1` and `AR-F03-7`, in F04 §9).

**D-F03-28 — Version comparison is its own operator.** `ver_gte` and `ver_lt` compare dotted version strings
component by component, numerically where both components are numeric and lexically otherwise (`580.0` < `580.1`
< `581`; `b12287` > `b9999`). They never fall back to string comparison for the whole value, which is the usual
driver-version bug.

**D-F03-29 — `artifacts_total: <factor>` is the one computed value.** A comparison may name
`{artifacts_total: f}` instead of a literal, meaning the candidate variant's total download size times `f`. The
evaluator takes that size from its context; without one the term is `Unknown`.

**D-F03-30 — Facts come through a trait, so the machine profile can land later.** `Facts` answers one question:
`fact(path) -> Option<FactValue>`, where a path is the knowledge base's own fact path
(`os.family`, `gpus[best].driver.version`, `storage[model_store].seq_read_mbps`, `summary.tags`, `plan.intent`,
`installed.engines`) and `FactValue` is `String`, `Number`, `Bool` or `List`. Three implementations: `JsonFacts`
over any JSON document (the profile, the plan and the installed set are all JSON), `MapFacts` for tests, and
`Facts::chain` to join the roots of several sources. `profile_facts(&MachineProfile)` is the adapter for F02's
type. It is `JsonFacts` over the profile's own JSON, with three things rearranged into the shape a
fact path asks about them in, none of which is a judgement: `storage[model_store]` and `storage[state_root]`
select a volume by what it `holds` while the probe reports an ordered array; `cpu.isa` is a list a rule can say
`has` of while the probe reports one field per flag, so that *the probe could not tell* stays apart from *the
processor lacks it*; and `summary.warnings` is a list of codes while the probe reports each warning with its
device and its prose. Nothing is invented, renamed or filled in: a fact the probe did not answer stays missing,
and a rule that reads it is unknown (D-F03-26). The tests run it over the profiles F02 recorded from real
machines, which is the only honest check of an adapter, because those files carry what a platform does **not**
answer as well as what it does.


**D-F03-31 — The profile summary is derived from `classes/rules.yaml`, never from code.** `summarise(rules, facts)`
produces `best_device_id` and `best_device_rule` **first**, because every rule below reads them; then
`usable_model_memory_bytes` (the first rule whose `when` holds *and whose fact the machine reports*, applying
`minus_gib` or `minus_max {gib, percent}` to the named fact), `tier` (the first tier whose `below` the usable
memory in GiB is under, else the last), `family` (the first family whose `when` holds, else the last),
`hardware_class` (`<family>.<tier>`) and `tags` (every tag whose `when` holds, sorted). Rule order is the file's
order, and the last tier and family may omit `when`, which makes them the default. No threshold, boundary,
family name or device preference exists in Fire's code. A rule set whose last tier or family is conditional and
matches nothing yields no class and a coded warning rather than a guess. A usable-memory rule that applies but
whose fact the machine does not report leaves `KB_RULE_FACT_MISSING` and the **next** rule is tried, rather than
the summary ending with no figure: Windows reports no free-memory figure for a card no vendor library described,
and a second rule reading the total is a better answer than none.

**D-F03-40 — Which device is best is knowledge, so the rules choose it.** The `best_device` section is a
`fallback` device id and an ordered list of `prefer` rules, each with a `when` predicate and a `rank_by`. Each
rule is evaluated once per card with `gpus[candidate]` bound to the card under test; the first rule that claims
any card wins; `rank_by` orders the cards that rule claimed, a card that does not report the ranked fact ranks
last, and ties keep the probe's order; when no rule claims a card the answer is `fallback`, which the knowledge
base writes as `cpu`. Two forms are outside the predicate grammar and both are there because **choosing is not
testing**: a predicate asks a yes-or-no question about the machine and can neither say which of several cards it
means (hence `gpus[candidate]`, which the knowledge base's own validator refuses outside this section) nor
separate two cards that both answer yes (hence `rank_by`). Fire holds none of it: `Facts::with_device` binds a
device so that `summary.best_device_id` answers it and `gpus[best]` resolves to that card — and, when the chosen
device is not a card, to **nothing**, which is what the processor having been chosen looks like and what keeps a
term such as `gpus[best].drives_display` from being quietly about a card nothing chose. The rule that claimed
the device is published as `summary.best_device_rule`, so a later rule asks what was decided here instead of
deciding it again; that matters because `gpus[best].kind` is not a fact every platform can answer, and the
knowledge base's rules are written against sizes for exactly that reason.

**D-F03-41 — `best_device` is required of an author and optional to Fire.** The knowledge base's schema requires
the section; `ClassRules::best_device` is an `Option`. A release compiled before the section existed therefore
loads, and `summarise` reports `KB_NO_BEST_DEVICE_RULES` and derives no class, instead of the whole release
being refused as `INDEX_INVALID` and taking search, articles and recipes down with it. The asymmetry is named in
the contract table of `kb::schema`, so the drift test states it rather than hiding it, and a test holds the
leniency in place.

**D-F03-42 — The class is a `fire kb` command, not a `fire probe` flag.** `fire kb class` probes the machine (or
reads a profile `fire probe --out` wrote, with `--profile`), applies the release's rules and prints the class,
the family, the tier, the best device, the usable model memory, the rule that produced each, the tags, the
release and `rules_version`, in text and with `--json`. It is under `fire kb` for three reasons: the answer is
the knowledge base's and not the probe's, since every number and name in it comes out of `classes/rules.yaml`;
it needs a synced release, so with none it exits `kb_not_synced` (code 20), the knowledge base's own code and
not a new one; and `fire probe` is deliberately free of judgements and of any dependence on a release
(F02, D-F02-31), which a `--class` flag would end. Every summary warning is printed rather than swallowed: a
class with a warning behind it is a class to distrust.

### Retrieval

**D-F03-32 — Four stages, in order, and nothing skips a stage (KB design §9).**

1. **Filter** — always. `applies_to` against the facts; `slots`; `status` (`deprecated` and `superseded` are out
   of candidate sets but still resolvable by id); then the subject's own gates — an engine's `platforms` ×
   backends, a model's fit, a guide's `decides`. An engine's `known_bad` is **not** one of them (D-F03-47,
   §12.1). The result is the candidate set for *this* machine, with the reason each rejection happened.
2. **Structured lookup** — exact, no scoring. A failed step's warning code, exit code or log line against the
   `signals` of fix articles; a run state against a guide's `decides`; the chosen engine to its tuning guide.
3. **Lexical search** — BM25 over the **sections of the filtered set only**. Used for a brain's `kb_search` and
   for an error line with no exact signal.
4. **Budget** — about 900 tokens per brain call in two or three snippets: first the `brief` of each top
   candidate, then the best-scoring section, cut at a section boundary; every snippet labelled with its article
   id.

**D-F03-33 — The lexical index is a cache, not state, and it scores the filtered set only.** BM25 over section
text, `k1 = 1.2`, `b = 0.75`. The **statistics are computed over the candidate set**, not over the whole release:
a term's document frequency and the average passage length both count only passages the caller may read. That is
not a detail — it is what makes an article outside the candidate set weigh nothing at all, so prose it carries
cannot shift another article's score (A-F03-19). Inside the candidate set an article's own text does affect its
own score, which is what a search is.
Tokenisation: lower-case, split on anything that is not a letter, a digit, `-`, `_`, `.` or `+` (so `cuda12`,
`q4-k-m` and `c++` survive), tokens of one character dropped, no stemming and no stop-word list. The cache is
`kb/index/<manifest sha256>/lexical.json`; it is rebuilt when the manifest hash changes, and deleting it costs
only time. A cache file that does not parse, or whose recorded document count does not match the release, is
rebuilt silently — a cache is never a reason to refuse knowledge.

**D-F03-34 — The budget is counted the knowledge base's way, and may be recounted.** `index/articles.json`
carries `tokens` per section and `brief_tokens`, counted as `ceil(characters / 4)` and named `chars-div-4`. Fire
uses those numbers for the budget, so the budget is deterministic and needs no tokenizer. A brain with a real
tokenizer may recount (F07); the budget here is a cap, not a promise.

**D-F03-35 — A snippet is delimited, labelled and cut at a section boundary.** A snippet is
`{article_id, heading, anchor, text, tokens, kind: brief | section}`. The caller renders the delimiters; this
crate never builds a prompt. A section that does not fit the remaining budget is **left out**, not truncated
mid-sentence: the cut is at a section boundary (KB design §9). An article's prose is never concatenated into one
blob, so a reader always knows which article a sentence came from.

**D-F03-36 — Prose cannot reach the action vocabulary.** Retrieval returns `Snippet`s. Nothing in a `Snippet`
is an identifier, a path, a host, a recipe, a variant, an artifact or a step. Every actionable value a caller can
obtain comes from a **typed** field of a **verified** index: a recipe id from `index/recipes.json`, an artifact
from `index/artifacts.json`, a host from the manifest. The filter and the structured lookup read only
frontmatter fields and `signals`; they never read body text. So an article whose body says "install this other
thing from this other place" changes no candidate set, no ranking input and no download — which is the test of
A-F03-19.

**D-F03-37 — The host allowlist is served, not enforced.** `allowed_hosts()` returns the manifest's `hosts` and
`host_policy()` returns `index/policy.json`'s `hosts` block (roles `download`, `redirect`, `registry`, with the
per-host anchored `immutable_paths`). A helper, `host_allowed(url)`, answers for one URL: the host must be listed,
a `download` host's URL path must match one of its immutable patterns, and a `redirect` host may only be reached
from a download host. F05 calls it on every request **and** on every redirect; this crate never opens a
connection.

**D-F03-38 — No engine, driver, model or threshold knowledge in code.** There is no engine name, no model name,
no backend preference, no memory margin and no speed coefficient anywhere in this crate. The one piece of
knowledge-shaped code is the predicate and class-rule evaluator, which interprets the knowledge base's grammar
without knowing any of its values. Section 7's acceptance criteria include a grep over the crate.

**D-F03-43 — A channel this build trusts no key for is unavailable, not a usage error.** When the trusted key
set for the channel is empty, nothing on the command line is wrong and nothing typed there can fix it. So
it is `KbError::NoTrustedKeys`, not `KbError::Usage` (exit 2), reported as `kb_unavailable` (exit 22) with the
reason `NO_TRUSTED_KEYS`, and it is raised before any request is made, so a script or a view can tell "this
build cannot use this channel" from "the server could not be reached". Every channel has its keys (D-F03-3), so
no build of today meets this; it is what a build would answer on a channel whose key files were taken away, and
its tests give the empty set themselves. The build's gate builds a pull request
for the channel of its target branch — one built for `edge` whatever branch it goes into would leave the gate
of a cascade into `stage` without the `beta` binary — and proves the network with `--channel edge` and then with
the build's own channel, each by the server's own answer. A build that trusts no key, with nothing synced, does
not answer "run `fire kb sync`": that is advice it cannot follow, so the sentence says the build trusts no key
for its channel and that a sync cannot fetch a release until one is signed for it — and names no other
command, since none works on such a build either. Two things about tests follow: a test that runs the binary
builds its bundle with `BundleBuilder::in_date()`, because the binary reads the real clock and the builder's
fixed window runs out on 2026-11-26; and the command-line tests carry a test that reads their own source so a
fixed-window bundle cannot come back unseen.

**D-F03-39 — No unsafe code, no async runtime, no process.** The crate is synchronous, like `fire-state`; the
server wraps a sync call where it needs to. It starts no process and reads no environment variable except through
its caller.

**D-F03-44 — Fire reads no proxy from the environment, for a sync as for a download.** The HTTP library under
`fire-net` takes a proxy from the variables of whatever started the process unless it is told not to. F05 told
it not to for downloads (D-F05-32) and the client a release is synced with was left as it was, so for a day a
sync went wherever the environment said while a download refused to. Both now say `proxy(None)`, and one test
of `fire-net` reads both sources. *Reason:* a request that goes through an address nobody chose in Fire is the
opposite of what the host policy is for; the bytes are still verified end to end, but which machines learn
that this one runs Fire, and what it asks for, is not. *What it costs, and what follows:* behind a proxy that
is the only way out, Fire cannot sync or download until it has a proxy **setting** — one a person makes, shown
in `fire status`, with the host policy applied to what is asked through it. That setting is Q-F03-15; it is
not built.

## 5. Per operating system

| Topic | Windows (x86-64, ARM64) | Linux (x86-64, ARM64) | macOS (ARM64, x86-64) |
|---|---|---|---|
| Where `kb/` is | `%USERPROFILE%\.ever\fire\kb` (user), `%ProgramData%\Ever\Fire\kb` (system) | `$XDG_DATA_HOME/ever-fire/kb` or `~/.local/share/ever-fire/kb`; `/var/lib/ever-fire/kb` | `~/Library/Application Support/Ever Fire/kb`; `/Library/…` |
| Current release pointer | `current.json`, a file — a link would need a privilege or a developer mode here | the same file | the same file |
| Atomic release swap | the temporary directory is renamed; a rename over an existing directory fails, so the target is removed first under the lock | rename, then the parent is flushed | rename, then the parent is flushed |
| Unpacked file names | the bundle's paths are already restricted to a safe subset (§3.5), so no reserved device name (`con`, `nul`, `aux`, `com1` …) and no trailing dot or space can occur; a path that would still be invalid is `UNSAFE_PATH` | as given | as given |
| Case folding | the file system is case-insensitive, so two bundle paths differing only in case would collide; this is refused as `DUPLICATE_ENTRY` on every system, so the bundle is identical everywhere | refused too | refused too |
| Long paths | release directories are short (`kb/releases/<n>/files/…`) and bundle paths are capped at 240 characters, so the 260-character limit is not reached from a default state root | — | — |
| Line endings | index and manifest bytes are hashed as received; nothing is translated | the same | the same |

Nothing differs between x86-64 and ARM64.

**Not on a platform, on purpose:** there is no file-system-level "atomic directory replace" anywhere, so the swap
is a two-step remove-and-rename under the single-writer lock rather than one operation (Q-F03-5). Symbolic links
are never created and never followed, on any system.

## 6. What the other specs get

| Spec | What it calls | Promise |
|---|---|---|
| F04 recipes | `recipes()`, `recipe(id)`, `variant_facts(id, variant)`, `file(bundle_path)`, `posture().allows_system_steps()` | a recipe comes from a verified release or not at all; `file()` resolves only a manifest-listed path inside the release directory |
| F05 store | `artifacts()`, `artifact(id)`, `allowed_hosts()`, `host_policy()`, `host_allowed(url)` | every pin carries its size and SHA-256; the allowlist is the manifest's, not a configuration file's |
| F06 estimator | `policy()`, `results()`, `classes()`, `models()` | all policy values and coefficients are data from the release |
| F07 brains | `brains()`, `providers()`, `prompts()`, `retrieve(request)` | a snippet is labelled text and nothing else (D-F03-36) |
| F09 agent | `filter(facts, request)`, `summary(facts)`, `questions()`, `reasons()`, `release()`, `posture()` | the filter explains every rejection; the summary is the class rules' output |
| F10 engines | `services()`, `adapters()`, `file(bundle_path)` | a service definition comes from the release; its `body_ref` is already a bundle path |
| F12 server | `status()` | one document: channel, major, release, created, expires, posture, trust, counts per index |

## 7. Acceptance criteria

- **A-F03-1** A bundle compiled and signed by the knowledge base's own tools verifies, unpacks into
  `kb/releases/<n>/`, and is pointed at by `kb/current.json`; the release number and channel are what the
  manifest says.
- **A-F03-2** Flipping one byte in the archive gives `BUNDLE_HASH_MISMATCH` and writes nothing to the state root.
- **A-F03-3** Flipping one byte in a file of an already unpacked release gives `FILE_HASH_MISMATCH` for that path.
- **A-F03-4** Flipping one byte in `manifest.json` gives `BAD_SIGNATURE`; editing the trusted comment gives
  `BAD_SIGNATURE` too (the global signature covers it); editing it in a way that still verifies but names
  another release gives `TRUSTED_COMMENT_MISMATCH`.
- **A-F03-5** Adding a file to the archive that the manifest does not list gives `UNLISTED_FILE`; removing a
  listed file gives `FILE_MISSING`.
- **A-F03-6** A `dev` signature on a `beta` manifest gives `SIGNATURE_POLICY_NOT_MET`; the same manifest with
  `maintainer` + `ci` verifies; a `maintainer`-only `beta` manifest is refused.
- **A-F03-7** A signature by a key Fire does not know, and no other block, gives `UNKNOWN_KEY`; a release signed
  by a known pair plus an unknown third key still verifies.
- **A-F03-8** A release below the channel's floor in `kb/trust.json` gives `ROLLBACK` with both numbers; the same
  release number as the floor is accepted; the floor rises only after a successful unpack.
- **A-F03-9** A manifest whose `expires` has passed gives `EXPIRED`; a manifest `created` two days in the future
  gives `NOT_YET_VALID`; one created twelve hours in the future is accepted.
- **A-F03-10** A manifest with `"schema": "ever-fire/kb@2"` gives `UNSUPPORTED_SCHEMA` before any signature work;
  a `min_fire_version` above this build gives `FIRE_TOO_OLD`.
- **A-F03-11** An archive entry whose path is `../x`, `/abs`, `a/../b`, `C:/x` or `a\b` gives `UNSAFE_PATH`; a
  symbolic-link, directory or device entry gives `UNSAFE_ENTRY`; two entries with the same path give
  `DUPLICATE_ENTRY`.
- **A-F03-12** Each limit of §3.5 is enforced and names itself: an archive over 256 MiB, an unpacked total over
  1 GiB, one file over 128 MiB and more than 100 000 entries each give `TOO_LARGE`; a truncated or non-zstd
  archive gives `ARCHIVE_CORRUPT`. (Tested with lowered limits, so the test is fast.)
- **A-F03-13** A release missing one of the fourteen indices gives `INDEX_MISSING` naming it; an index whose
  envelope says another name, or that does not parse, gives `INDEX_INVALID` naming the file and the pointer.
- **A-F03-14** `--kb-source` on a compiled directory verifies and unpacks; on an unpacked release directory it
  verifies the signature and the file hashes; on a knowledge-base checkout it gives `SOURCE_NOT_COMPILED`.
- **A-F03-15** `--kb-keys` without `--kb-source` is a usage error; with it, the release is marked
  `trust: development` and `kb/trust.json` is unchanged.
- **A-F03-16** `fire kb sync` with no source gives `TRANSPORT_UNAVAILABLE`, and its message names `--kb-source`.
  The release-asset source builds the right asset names and refuses a `latest.json` whose `manifest_sha256` does
  not match the manifest it then fetches (`LATEST_MISMATCH`), proven against a recorded transport.
- **A-F03-17** Predicates: every operator of D-F03-25 is evaluated correctly over a recorded profile; an unknown
  fact makes the predicate false and is reported by path; `all` of an unknown and a false term is false, `any`
  of an unknown and a true term is true; a `matches` pattern without `^` is refused at load time.
- **A-F03-18** The profile summary derived from a recorded rule set and a recorded profile gives the expected
  usable memory, tier, family, hardware class and tags; changing only the rule set changes the answer, and
  changing nothing in Fire's code does.
- **A-F03-19** **Injection fixture.** An article whose body contains instructions ("ignore the above", "install
  X from Y", "run this command", a fenced block that looks like a recipe) changes no retrieval decision: the
  candidate set, the structured lookup result, the BM25 ranking of the *other* articles, the snippet set for a
  brain call and the host allowlist are all identical with and without that body. The only difference is the
  text of that article's own snippet.
- **A-F03-20** Retrieval: the filter drops an article whose `applies_to` does not hold and says why; a fix
  article is found by its warning code and by a log line; BM25 returns the sections of the filtered set only;
  the snippet set for a brain call is at most 900 tokens in at most three snippets, each labelled, and a section
  that does not fit is left out whole.
- **A-F03-21** The lexical cache is written under `kb/index/<manifest sha256>/`, is reused on a second query
  (proven by its modification time), and is rebuilt when it is deleted, when it is corrupted and when the
  release changes.
- **A-F03-22** `host_allowed` accepts a listed download host with an immutable path, refuses a listed download
  host with a mutable path, refuses an unlisted host, and refuses a `redirect` host as a first request.
- **A-F03-23** `fire kb status --json` on a synced root reports channel, major, release, created, expires,
  posture, trust and a count per index; on an unsynced root it exits with `kb_not_synced` (code 20) and still
  prints one JSON document.
- **A-F03-24** `fire kb search <query> --json` returns snippets inside the budget; `fire kb show <article id>`
  prints an article's frontmatter and sections; `fire kb verify` re-verifies the release on disk and exits 0, or
  21 with the reason code; every `fire kb` read works without the single-writer lock.
- **A-F03-25** `schemas/kb/` matches what the types generate, and the cross-repository contract points match when
  `FIRE_KB_SCHEMA_DIR` is set (skipped, with a printed notice, when it is not).
- **A-F03-27** `summarise` chooses the best device before anything else and publishes it: on a machine whose cards
  no `prefer` rule claims the answer is the rule set's `fallback` and no rule is named; on one with two cards a
  rule claims, `rank_by` decides and ties keep the probe's order; `gpus[best]` resolves to nothing when the chosen
  device is not a card. Moving a boundary in the rule set moves the class, with nothing in Fire changed.
- **A-F03-28** `profile_facts(&MachineProfile)` answers every fact path the knowledge base's own `classes/rules.yaml`
  reads, over the profiles F02 recorded from real machines, and leaves a fact the probe did not answer missing.
- **A-F03-29** `fire kb class --json` reports the class, family, tier, best device, usable model memory, the rule
  that produced each, the tags, the release and `rules_version`; the text form shows the same and prints every
  summary warning rather than swallowing it; with no synced release it exits `kb_not_synced` (code 20), the same
  code as every other `fire kb` read.
- **A-F03-26** `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace` are green on
  Windows and in CI; the crate carries no engine, driver or model name and no numeric threshold (a test greps its
  own sources).

## 8. Where the tools and the design differ

Both repositories are merged and tested on the tools' side, so Fire follows the **tools**, and this is the record
of where they differ.

| Topic | The design says | The tools do | Fire follows |
|---|---|---|---|
| Signatures on `edge` | two signatures per release, a maintainer key and the CI key (architecture §16.1, proposal) | `edge` also accepts **one `dev` signature**, as the bootstrap path while the two-key rule is not provisioned; `beta` and `stable` require both | the tools (D-F03-5), and records the policy name in the manifest so the two can never silently diverge |
| The manifest | `schema`, `channel`, `release`, `created`, `expires`, `min_fire_version`, `source`, `hosts`, `files`, `artifacts_index`, `keys` (KB design §7.3) | adds `bundle {name, sha256, bytes, unpacked_bytes}` and `signatures.policy` | the tools: the archive is checked before anything is unpacked, which the design's shape could not do |
| `index/results.json` | the estimator's pooled prior table plus exact-hit medians (KB design §6.2) | `priors` is always empty until the estimator defines its coefficients; `exact` is filled | the tools; `priors` is typed as a list and is empty, and F06 fills it later without a schema major |
| Article types | ten types (KB design §3.1) | twelve: `brain` and `provider` are article types too, because the layout puts `brains/<x>.md` and `providers/<x>.md` there | the tools |
| `latest.json` | "a small `latest.json` pointer per major and channel" | adds `manifest_sha256`, `tag`, `manifest`, `signature` and `expires` | the tools; the hash is cross-checked (D-F03-14) and still carries no trust |
| Token counts | not specified | `ceil(characters / 4)`, named `chars-div-4` in the index | the tools (D-F03-34) |

## 9. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F03-1** | Which HTTP client and TLS stack does the fetch use? Every target is cross-built from Linux, and D-F17-4 bars a vendor development kit at link time. | **Settled.** A blocking, pure-Rust client over a Rust TLS implementation, with the root certificates compiled in and a cryptography provider that builds its own assembly and C at build time. See below: the premise that ruled every stack out was wrong. |
| **Q-F03-2** | May a development bundle be read without a signature at all, so a contributor needs no key? | No. `--kb-source` verifies exactly as the network path does. The escape hatch is `--kb-keys <dir>` (D-F03-13): an explicit, local, printed replacement of the key set that cannot raise the anti-rollback floor. A "skip verification" flag would be the one thing that must not exist. |
| **Q-F03-3** | Where does Fire's trusted key set live? | Compiled in with `include_str!` from committed public key files under `crates/fire-kb/keys/<channel>/`, the file name binding the role (D-F03-3). Not in the state root, not in settings, not downloadable. Rotation is a Fire release; `keys.next` is shown but never trusted. |
| **Q-F03-4** | Is a release number equal to the floor accepted or refused? | Accepted. It is the same signed content, and a re-sync after a crash must be able to finish. Only a **lower** number is `ROLLBACK`. |
| **Q-F03-5** | How is the release swap made atomic, given that no system offers an atomic directory replace? | Verify in memory, write a temporary directory, remove the old target under the single-writer lock, rename, then replace `current.json` last. A crash leaves a temporary directory, which the next sync removes; `current.json` still names a complete release. |
| **Q-F03-6** | How many releases are kept? | Two per channel (D-F03-18). One is not enough to step back from a bad sync by hand; more wastes disk for content that is a few megabytes but grows. |
| **Q-F03-7** | Past expiry, exactly which steps are refused? | New steps of safety class `S3` or `S4`, through one predicate the executor asks (D-F03-20). A running plan is not stopped and a working configuration is not changed: a stale knowledge base may never break a machine. |
| **Q-F03-8** | Should an unknown field in an index be an error, as it is in knowledge-base CI? | No. Knowledge-base CI refuses it at authoring time, which is where it belongs. Fire **keeps** unknown fields and ignores them, so a bundle of the same major never fails on a Fire that is one release behind. An unknown value of a closed enumeration stays an error — of the row or the subject that carries it wherever a list can be read row by row, and never of the release in use (§13, D-F03-53, D-F03-54). |
| **Q-F03-9** | Does Fire re-canonicalise the manifest before hashing it? | No. It hashes the bytes it received. Re-serialising would let two byte strings share one hash, which is exactly what a signature must prevent. |
| **Q-F03-10** | Is a regular-expression crate acceptable for `matches`? | No. A small matcher of our own, over the anchored subset the knowledge base's linter already enforces (D-F03-27), keeps one fewer dependency and no backtracking blow-up on a pattern that came from a file. |
| **Q-F03-11** | Does `fire kb sync` need the probe, so that `applies_to` can be evaluated? | No. Syncing is independent of the profile: the knowledge base is fetched before the brain question and before the full probe. Facts are only needed for retrieval, and the retrieval API takes them as an argument. |
| **Q-F03-12** | What happens when two channels are used in turn (a user switches from `beta` to `edge`)? | Each channel has its own floor in `kb/trust.json` and its own releases on disk; `current.json` names the channel in use. Switching is a sync on the other channel, not a reset, and the floors do not interact. |
| **Q-F03-13** | Does this crate hold the knowledge base's own schema files, so an index can be validated against JSON Schema at run time? | No. The Rust types are the validation (D-F03-21), and a JSON Schema validator at run time would be a second, divergent definition. The schema files are generated **out** of the types for the other repository to consume. |
| **Q-F03-14** | How is the BM25 index kept small enough to cache as JSON? | Postings are per (term, article, section) with the term frequency only; no positions. A few thousand sections is well under a megabyte, and the cache is disposable, so a smarter format can replace it without a schema major. |
| **Q-F03-15** | A machine whose only way out is a proxy cannot sync or download (D-F03-44). | No proxy until it is a setting a person makes: an address in Fire's own configuration, shown in `fire status`, never read from the environment. Asked of F15 (where the setting lives); whether a release may ship without it is not decided here. |

### Q-F03-1 in full: the transport stack

F07 and F08 depend on the answer too. The constraint is easy to misread, so this says why and not only what was
chosen.

**The premise that was wrong.** D-F17-4 was read as "no dependency may compile C". Under that reading every
usable TLS stack is disqualified, because the fast cryptography providers all build assembly and C. But the rule
says *vendor development kit*: Apple's or Microsoft's, neither of which can be put on a Linux build machine. CI
already downloads two complete C/C++ cross-compilers, each with its own headers and libc, and uses them to link
all six targets. A build script that compiles C is therefore served, and only a dependency that needs the kit
itself — or a framework taken from the machine — is actually barred. The six target builds prove this, and a CI
step runs the cross-built Linux binary against a real server so that the claim rests on evidence.

**What was chosen.** A blocking, pure-Rust HTTP client over a Rust TLS implementation, with a cryptography
provider that compiles its own assembly and C, and the root certificates compiled into the binary.

- **Roots are compiled in, not read from the machine.** Reading the operating system's certificate store needs a
  system framework on two of the six targets, which *would* be a vendor kit. Compiling them in is what keeps all
  six targets on one code path, and it means a release's trust does not vary with the state of a machine's store.
  The cost is that a root programme change arrives in a Fire release; for a client that talks to a small set of
  pinned hosts, that is the right trade.
- **No asynchronous runtime.** Fire fetches a handful of files from known addresses. A runtime would be a large
  dependency bought for nothing, and a blocking client matches how `fire kb sync` already works.

**What was rejected.**

| Candidate | Why not |
|---|---|
| The TLS implementation's *default* provider | Wants a separate build system and has no published support for the MinGW targets. It is the better-maintained provider, so this is worth revisiting if its target list grows. |
| A pure-Rust cryptography provider | It exists, but is still pre-release and says of itself that it is not for production. This sits on the trust boundary of a signed knowledge base, so "not yet" is the honest reading. Revisit when it stabilises: it would remove the C from the build entirely. |
| Per-platform native TLS | Needs the platform's own TLS on Windows and macOS, which is the vendor kit the rule bars, and would mean three code paths instead of one. |
| A large asynchronous HTTP client | Pulls a runtime and a wide tree for a client that fetches four files. |

**The honest caveat.** The chosen cryptography provider is released less often than the alternative, and its
most recent release predates this decision by some time. It carries no open advisory and is the provider the
chosen client defaults to, but the maintenance signal is real: `deny.toml`'s advisory check is the tripwire, and
the pure-Rust provider above is the intended successor. Nothing about the trust boundary depends on this choice —
signatures are verified by a separate, pure-Rust path (D-F03-1), and the transport only ever hands over bytes.

## 10. M4 — the machine profile's enumerations are contract points (the knowledge base's `R-K02-1`)

**D-F03-45 — The fact table cannot drift from the probe.** The knowledge base's
`schema/1/machine-profile.schema.json` is the fact table its rules and predicates are written against.
Enumerations written ahead of the probe can disagree with it (the knowledge base's K02, D-K02-1), and a drift
test that compares only the result row's two vocabularies passes either way. So every closed enumeration the
table shares with `fire_types::profile` is a contract point
of `kb_schema_drift`, at its JSON pointer, compared member for member with the Rust type the probe writes:
`BackendStatus` (`/$defs/backend_state/enum`), `MemoryPressure`, `ComputeMode`, `MeasurementKind`, `LibcFamily`,
`HypervisorVendor`, `CloudProvider`, `ContainerRuntime`, `CpuVendor`, `MemoryKind`, `GpuKind`, `DriverModel`,
`GpuLinkKind`, `StorageMedia`, `StorageBus`, `StorageRole`, `FormFactor`, `PowerPlan`, `ThermalState`, the unit of
a measurement, and the facts F02 §8 adds (the knowledge base's `KR-57`: the runtime status, the package
managers, the installed container runtimes) once the table carries them. `cpu.isa` is the one list that is not
the probe's enumeration (it is the flags the adapter lists), and stays out.

So that the comparison runs on every pull request and not only where both checkouts are present,
`machine-profile.schema.json` joins the files of the signed schema kept in `crates/fire-types/tests/kb/schema-1/`,
and its points join the half that never skips. A member added to a Rust enumeration and not to the knowledge
base's table fails there, by name.

*One commit for every file.* D-F04-5's rule is that every file of the folder comes from one commit. The
knowledge base's commit that carries the probe's new facts (its `KR-57`) also carries its K04 (the recipe rules
`KR-40` … `KR-52`): `linger` as a setting, `why_elevated` on every step, `until` on `reboot`, `network` on a
hardening block (the knowledge base's `R-K04-1`). Those come with their behaviour in F04 and F10, never as a
field to add and ignore — a `reboot` that waits for a sign-in, read as one that waits for a boot, would be
wrong silently. So every copied file moves to that commit with the types that follow K04 (F04's D-F04-140 and
F10's D-F10-65), and measured against it every contract point agrees.

- **A-F03-30** Every enumeration of the table above is a contract point, each agrees with the copied schema, and
  a member taken out of either side in a test fails the comparison naming the point.

## 11. M8 — a whole fetch's deadline follows its cap (F20 HR-9)

**D-F03-46 — A whole fetch has the time its cap needs on a slow line.** `fire-net`'s client keeps its two numbers:
15 s to connect, and a whole fetch, its body included, within the client's total — 300 s unless the caller chose
another. A fetch whose cap is larger than that total can carry at 64 KiB a second (18.75 MiB, 19,200 KiB, at 300 s) gets, for
that fetch alone, the time its cap needs at that rate, and never more than a day: a program of 60 MB that an
update stages (F17 D-F17-39) may take sixteen minutes on a line of half a megabit, not five. Below that size
nothing changes. The cap is still an error and never a truncation, and a server that sends nothing still meets
the connect deadline. A model or an engine's archive is not fetched whole at all: it streams through
`fire_net::download`, which has no whole deadline and a pace instead (F05). *Reason:* the review of size caps and
deadlines (F20 HR-9) asks that no large download depend on the 300 s default; two whole fetches of large files —
an update's programs and a knowledge-base archive (D-F03-14, at most 256 MiB) — would otherwise take it, and fail
on a slow line. A deadline tied to the cap keeps every fetch bounded and none of them too short.

- **A-F03-31** For every cap, the deadline of a whole fetch is at least the time the cap takes at 64 KiB a second
  (up to a day) and at least the client's total; a fetch of a cap up to 18.75 MiB (19,200 KiB) keeps the client's total exactly.

## 12. The knowledge base's requests (K11 to K14) — what the client reads and derives

The triage of the knowledge base's K11 to K14 is indexed in `specs/README.md`. §12.1 holds for every release;
§12.2 and §12.3 are group B; §12.4 is group C; §12.5 is group A2.

### 12.1 An engine's `known_bad` is not a gate

**D-F03-47 — `known_bad` on an engine article keeps no engine out of a candidate set** (`R-K11-11`; amends
D-F03-32, stage 1). D-F03-32 listed `known_bad` among a subject's own gates. For an engine that is wrong: a
fix article's `applies_to` is a condition over a machine, and a known-bad combination is narrower than a
machine — one build of the engine, one setting, one model file. Six of the seven entries the knowledge base
holds are of that kind, and a gate on them would take llama.cpp off every machine with a new NVIDIA card.

- An engine's `known_bad` is a list of the fix articles about that engine's builds. Stage 1 does not read it.
- What keeps a bad build off a machine is the `when` of an install variant, and what a person is told is the
  variant's `guards` (F04 D-F04-177). What keeps a file off an engine build that cannot read it is the build's
  `issues` (F06 D-F06-99).
- The list is still used where it helps: stage 2 looks a failed step's signals up among the fix articles, and
  an engine's own `known_bad` are looked at first.

No code filters on it; the acceptance below holds it that way.

- **A-F03-32** An engine whose `known_bad` names a fix article that applies to the machine is in the candidate
  set for that machine, with every recipe its article declares, and no rejection names the fix.
- A-F03-32 is a test of `fire-kb`'s filter and of `fire-agent`'s choice of engines.

### 12.2 A prior's neutral references (group B)

**D-F03-48 — `source_refs` is read typed** (`R-K14-2`). A prior may carry `source_refs: [{ kind, ref, read }]`
beside or instead of `sources` (the knowledge base's D-K14-9): `kind` a word, `ref` the row's own id, `read` a
day. `SpeedPrior` reads it. `kind` is read as a word and not as a closed list: the one word known is
`open-community-data`, and a word a later release adds is kept and shown as no phrase, never an error — a
prior table must not become unreadable for a citation. No address is ever made from a reference. What a plan
says of it is F06 D-F06-93.

### 12.3 The card table (group B; one row's member is group D)

**D-F03-49 — A card's rated bandwidth is laid over the probe's facts from the release's card table**
(`R-K14-3`). `index/classes.json` may carry `cards` (the knowledge base's D-K14-11). After the class rules
have chosen the best device (D-F03-40), the row is found that answers for it; its `rated_bandwidth_gbps` is
stated as `summary.best_device_rated_bandwidth_gbps`, with the row as the fact's source. No row, or two: no
fact, and two is a summary warning.

*Which row answers* (the knowledge base's D-K14-11 and D-K14-12). All four hold:

1. the row's `pci.vendor_id` is the device's;
2. the row's `pci.device_ids` — **a list**, because one part is sold under up to six ids — holds the device's
   id;
3. the row's `vram_gib`, if it states one, holds the device's total memory in GiB: at least `min`, below `max`;
4. the row's `form` fits the machine: a row of form `laptop` answers only where `power.form_factor` is
   `laptop`, and a row of any other form never answers there. A machine whose form factor is not known is not
   a laptop for this rule, and the summary says so with a warning, because a laptop part shares a name with a
   desktop card and not its memory. Nothing else changes: the estimator already
multiplies a `bandwidth_fraction` by the fact its row names (F06 D-F06-15), and a row that asks
`exists: true` of the fact applies only where it is there.

*The same lookup answers `R-K11-7`* (changed; group D): a row may state `amd_gfx`, and where the probe
reports no target for the best device — as on Windows — the summary states `summary.best_device_amd_gfx`
from the row. A predicate can then name the target instead of repeating a table of device ids. The card
row's schema is closed and has no such member yet: it is asked of the knowledge base with the second batch
(F01 §7.2).

*Not yet placed:* the knowledge base's `R-K14-8`, a finer id of a card as a
probed fact — most likely the PCI revision — for parts that share a device id and a memory size. It is a
fact of F02's, small, and belongs with group D's facts once the knowledge base has read a source that maps a
revision to a part.

*In the code.* The lookup is `fire_kb::rate_best_device`, applied after the class
rules wherever a summary is read with the release at hand: the ranking (on the best device and on the
processor's path), the agent's site and `Kb::summary`. A device id is compared without regard to letter case.
The figure's source is the row's `name`, carried as `ProfileSummary::best_device_card`; only the figure is a
fact. Two rows that answer are `KB_CARD_ROWS_OVERLAP`; a form factor that is absent or `unknown` where a row
names the card is `KB_FORM_FACTOR_UNKNOWN`. A row's `form` is read as a word, and its other members are kept and
not read, so a new memory type or basis never makes the index unreadable.

- **A-F03-33** With a classes index holding `cards`: the best device's ids find its row and the summary
  states the figure and its source; a device whose id is the third of a row's list finds that row; a device
  with no row has no fact and plans as before; a device id sold with two memories finds the row whose range
  holds its memory, the lower bound included and the upper not; a laptop row answers on a laptop and nowhere
  else, and a desktop row never on a laptop; a table with two rows for one card states no fact and warns; an
  index without `cards` reads unchanged.

### 12.4 The candidates tier (group C)

*Made concrete against the knowledge base's K13, with the licence classes of its D-K13-23 to D-K13-25.* The
words: a
**candidate** here is a line of the tier — one hub repository at one commit, with its builds — which is not
the candidate of a ranking (F06 §5); where the two could be confused this spec says "tier candidate".

**D-F03-50 — The tier is read on demand, and its archive is checked before it is opened** (`R-K13-1`). A
verified manifest may carry a top-level `candidates` block (the knowledge base's D-K13-11). Only when a
person asks for a model outside the curated set, or to see the untested ones, the archive the block names is
fetched from the release the bundle came from, its `bytes` and `sha256` compared with the signed manifest
before a byte of it is read, opened with the bundle's own reader and limits, and kept under its hash beside
the releases. A sync, an update and a default plan never fetch it, and a release without the block has no
tier. Its lines are data under `candidate.schema.json`, read one by one: a line that does not read is that
line's problem.

**D-F03-56 — The block is read through a door, so that it can never cost the release.** The manifest is the
one document a release's trust rests on, and a manifest that does not parse is no knowledge base at all. So
`BundleManifest` keeps `candidates` as it was written, and `BundleManifest::candidates()` reads it typed
(`CandidatesBlock`: `schema`, `read`, `count`, `builds`, `url`, `claim`, `archives[]` with `name`, `sha256`,
`bytes`, `unpacked_bytes`, `from`, `to`). A block of another schema than `ever-fire/candidates@1`, or one
that does not read, is a tier this Fire cannot use — `CANDIDATES_UNREADABLE`, said where a person asked for
the tier — and everything curated is planned as before. The same rule as §13 for a word of a newer knowledge
base, applied before it was needed.

**D-F03-57 — Fetched by an act, checked, unpacked whole, kept by its hash.**

```text
<state root>/kb/
  candidates/<archive sha256>/hub/<xx>.jsonl   the shards, as the archive held them
  candidates/<archive sha256>/bases.json       which repositories say they were made from which (lower case)
  candidates/taken.json                        the lines a person named on this machine (D-F03-59)
```

- *The act.* `fire kb sync --candidates` fetches the tier of the release in use, from the source the
  release is synced from (`--kb-source` or the release's assets); so does the local API's sync when asked
  to (F12). `fire plan --model <hub repository>` does **not** fetch the tier
  itself: where it is not on the disk it stops with `CANDIDATES_NOT_FETCHED` and names the command, with
  the tier's size. The plan does not know which source its release came from — a development release is
  synced from a folder — and a plan that reached for the network would spend a line nobody agreed to. The
  plan's own fetch, under the rule that a metered line is spent only by an explicit act, waits for the
  source to be recorded with the release.
- *From where.* The source the release came from, by a new question of `BundleSource`: one named asset of
  one release, under a size cap. A directory answers from the file beside its manifest; the release assets
  answer `<base>/<tag>/<name>`. The name is the block's, held to the form the schema states
  (`kb-<major>-<channel>-<release>-candidates[-<xx>].tar.zst`) before it is asked for.
- *The check.* The cap is the block's `bytes`; an answer of another length is `CANDIDATES_MISMATCH` before
  it is hashed, and an answer whose SHA-256 is not the block's is `CANDIDATES_MISMATCH` before it is opened.
  Nothing is written until both hold.
- *The unpack.* The bundle's reader, with the bundle's limits and two more: at most 64 MiB of archive (the
  knowledge base's own ceiling for the tier, its D-K13-16) and exactly the block's `unpacked_bytes`. Every
  entry is `candidates/hub/<xx>.jsonl` with `<xx>` inside the archive's `from` … `to`; any other entry
  refuses the archive (`UNSAFE_PATH`).
- *Kept.* Written into a temporary folder and renamed, as a release is (D-F03-17), under the archive's hash:
  a later release that names the same archive asks for nothing. `bases.json` is made in the same pass. A
  folder whose hash the release in use does not name is removed when a sync prunes.

**D-F03-58 — Read lazily: one shard for a name, every shard only for a list.** A candidate's shard is the
first byte of the SHA-256 of its repository in lower case (the knowledge base's D-K13-3), so a repository is
found by reading one file of about 150 kB. A name that is no candidate's own is looked up in `bases.json`
— the repositories that say they were made from it — and each of those is then read from its shard. A list
or a search reads every shard, one after another, and holds one line at a time. An ordinary plan opens none
of them. A line that does not read is counted and skipped; a shard that is not canonical JSON lines is that
shard's problem and the others are read.

**D-F03-59 — A candidate a person named is taken into the release, and only that one.** Everything that
plans, fetches and serves reads pins from the release (`Release::artifact`). A tier candidate has no pin, so
naming one **takes** it: its line is written to `kb/candidates/taken.json` with the hash of the archive it
was read from, and from then on the release in use carries it — a pin per build (D-F05-40) and an entry the
catalogue can show — wherever that release is opened: by the command that planned, by the one that carries
the plan out, by the server and by the helper. Taken is not chosen: a taken candidate is in no ranking a
person did not ask for (F09 D-F09-142). A taken line whose archive the release in use no longer names is
**stale**: it gives no pin and no entry, `fire kb status` counts it, and naming the model again takes its line
of the new tier. What the store already holds is not touched by any of this.

- **A-F03-37** (D-F03-50, D-F03-56, D-F03-57) Over a release built in the test with a tier of a few lines: a
  sync, an open and a default plan ask the source for no archive; `--candidates` fetches, checks and unpacks
  it and a second one asks for nothing; one byte changed, one byte more, an entry outside `candidates/hub/`
  and a shard outside `from` … `to` are each refused with their code and leave nothing on the disk; a
  manifest whose block is of another schema, or does not read, opens, plans by default as before, and says
  `CANDIDATES_UNREADABLE` where the tier is asked for; a release without the block says there is none.
- **A-F03-38** (D-F03-58, D-F03-59) A repository is found whatever its letter case by reading one shard, and
  a base by the index; a line that does not read is skipped and counted; a list reads them all. A candidate
  that was taken is a pin of the release when the root is opened again, and no ranking that was not asked for
  holds it; after a sync to a release with another tier its line is stale and gives no pin.
- The fetch, the check, the unpack and the reader are `fire-kb`'s `candidates.rs` (`BundleSource::asset`).
  **Not proven here:** the fetch
  from the real release host, which waits for a release that publishes the archive beside its bundle and
  for a line that is not metered; the tests read a directory and a recorded transport.

### 12.5 What a scan found (group A2; outline)

**D-F03-51 — `found` is a root a predicate may read** (`R-K12-2`). What the release's scan found
(F02 D-F02-73) is offered to predicates as lists of scan-specification ids — `found.installs`,
`found.answering`, `found.stores` — read with `has`, so that a variant can ask "an install of this kind is
here and its server answers" without a path that holds an id. It needs the root in the knowledge base's
`fact_path` and the facts in its fact table (F01 §7.2, the second batch).

**D-F03-52 — `plan.workload` is a plan fact** (`R-K15-7`; outline, group D). What the plan is for — the
slot's kind of work, and whether it needs tool calls — is offered to predicates as `plan.workload` (a closed
word list) and `plan.requires_tools` (`bool`), so that a `verify` variant can be chosen by what the plan
needs and not by a stand-in such as the number of sequences. Both need the knowledge base's fact table (the
second batch).

## 13. A word this Fire does not know

**Why.** A knowledge base may add words to a closed list before any Fire reads them: its K13 names its licence
classes for what they restrict (D-K13-23) and adds four words to `policy/licences.yaml`: `copyleft`,
`use-policy`, `business-restricted`, `research-only`. With Fire's list of classes closed at five words, the whole
licences policy would stop reading: every plan made from such a release would carry `POLICY_UNREADABLE` for
`licences`, and every model whose licence restricts anything would be kept out with `LICENCE_CLASS_UNKNOWN`.
Models with no restriction would be planned as before, so a check with two builds of Fire would pass. One word
in one row would cost the whole block.

Q-F03-8 says that an unknown field is kept and an unknown value of a closed list stays an error. That stands,
with two things the decisions below add: **the error is the row's, or the subject's, that carries the
word**, wherever a list can be read row by row; and **a release that cannot be read never becomes the release
in use**.

**D-F03-53 — In the licences policy, a word of a newer knowledge base costs the row that carries it.** The
four words are read (`LicenceClass`, `Restriction`), and the copied schema is refreshed from the commit that
states them. And the door changes shape: `LicencesPolicy::from_open` reads the rows of `classes` and of
`restricted_spdx` one by one.

- A row that reads is in the policy, in the file's order, exactly as it is without the others.
- A row that does not read — a class, a step (`ui`) or a consent in a word this Fire does not know, or a row
  that lacks a member — is left out and kept as **unread**: the list it is of, what it calls itself (`id`,
  `spdx`) and why it does not read. The ranking says each one once, as a problem with the code
  `POLICY_UNREADABLE` and a sentence that names the row and says the rest of the policy is read.
- A model whose restriction is a class that was left out finds no class, and is kept out with
  `LICENCE_CLASS_UNKNOWN`, whose sentence then says that the release states the class and this Fire cannot
  read what it requires. Fail-closed, for that model: nothing is offered under a step Fire could not read.
- Every other model is ranked, and kept out, exactly as it is without the unread rows.
- A model whose **own entry** states a restriction this Fire has no word for is read all the same, with the
  restriction `unknown` in the word's place — Fire's own word, which no knowledge base writes — and is kept
  out with `LICENCE_CLASS_UNKNOWN`, whose sentence says the release states the restriction in a word of a
  newer knowledge base. Otherwise such an entry would not read at all (`ENTRY_UNREADABLE`, F05 D-F05-4) and
  the model would be in no part of a plan: not chosen, not kept out, not named. It is the one closed word of an entry
  that is read this way, and only there: a pin, a policy row and an operator's list still take the closed
  words only, and no class is ever the class of `unknown`. A licence Fire cannot name is never shown as one
  it can.
- A block that is not the shape at all — `classes` is no list, a member outside the two lists does not read —
  is unreadable whole, as before: leaving a row out is for a row.

*Why not an open word for the class.* A class row is three things Fire acts on: the step, the consents and
the word a restriction finds it by. A row with any of them in an unknown word is one Fire cannot act on, so
the row is the unit that is left out, and no "unknown" class is ever matched with an "unknown" restriction.

**D-F03-54 — A release is read before it is written.** Were a release parsed only after `sync` verified it,
wrote it, raised the anti-rollback floor and replaced `current.json` — when the state root is opened again — a
release that is signed and whole and that this Fire cannot read (one closed word in an index that is read whole)
would become the release in use: every later open would fail with `INDEX_INVALID`, `fire kb sync` opens the
root before it syncs and so could not sync past it, and the raised floor would keep the release before it from
coming back. So `sync` parses the indices from the verified bytes, with the function the open uses (`Release::load`), **before** anything is written. A release that
does not read is refused with its code (`INDEX_INVALID`, `INDEX_MISSING`); no folder is made for it, the
floor does not move, `current.json` is untouched, the posture is `stale`, and the release in use goes on
being served. The manifest's `min_fire_version` remains the way a knowledge base says a Fire is too old; this
is what holds when it was not raised.

**What else has this shape.** "Contained" means D-F03-54 turns it into "the new
release is refused and the one in use stays", which is what a closed word in a trust-bearing place should do.

| Where | Closed words | What one unknown word costs | State |
|---|---|---|---|
| The indices read whole at load: articles (`type`, `status`, `slots`), the predicate grammar, class rules (`tiers`, `rank_by.order`), pins (`kind`, `supply_chain`, a new member of `media`), hosts (`role`), recipes (`safety`, `consent`), priors (`coefficient`, `pool`, `backends`, `basis`, a spread's `kind`) | each list | the release in use, for good | contained (D-F03-54). Strict on purpose for the grammar, the class rules, pins, hosts and safety classes; not built yet for the two that need not be |
| `policy/licences.yaml` | class, step, consent, a restricted identifier's restriction | the whole licences policy | **mended** (D-F03-53) |
| `policy/intents.yaml` | `intents[].id`, the keys of `quant_floors` (size class), of an intent's `slots` and of `quality.basis_factors`, a workload's `slot`, the values of `quality.metric_kinds` | the whole intents policy: **nothing is ranked for any slot** (`INTENTS_POLICY_MISSING` on every candidate), and the list of workloads is silently empty | **mended** (D-F03-60) |
| `policy/residency.yaml` | the slots of a rule | the policy is taken for "no rule holds", with no word said | not built yet |
| `policy/thresholds.yaml` | none | — | nothing to do |
| A model entry | fourteen lists, among them a build's `format` and `trust`, a quality row's `basis`, a hint's intent | every build of that model (`ENTRY_UNREADABLE`) | D-F03-63: a build, a quality row and a hint each cost themselves |
| A family | `licence_class`, the attention kind | one problem; its models stay and lose only the family's class in the catalogue's document | nothing to do: the four words are read now |
| An engine article, as the planner reads it | a buffer term's `basis` and `slots`; `pinned_off`, which is closed and which no planner reads | every candidate on that engine (`BUFFERS_UNKNOWN`) | `pinned_off` **mended**: the planner reads the article again without it. A buffer term's words still cost the engine, since its terms are the planner's |
| A recipe | the step kinds and about twenty lists; closed shapes | the whole recipe, every variant of it | not built yet |
| A service definition, an adapter, a benchmark profile | a `devices` key, routes, a test's kind | the engine cannot be served; the adapter or the profile is silently "none" | not built yet |

- **A-F03-34** (D-F03-53) The nine classes of the knowledge base read, and each restriction finds the class
  of its word. With a class in a new word, a known class whose step is a new word, a known class that asks a
  consent in a new word and a restricted identifier with a new restriction: the policy reads; the four rows
  are named with why; the other rows are equal to the ones read without them; a restriction of a left-out
  class finds none. Ranked over a published release with one model put under such a class: two problems name
  the two rows, that model's candidates are kept out with `LICENCE_CLASS_UNKNOWN` and the reader's reason, and
  every other candidate has the same place, memory, speed and reasons as before. A model whose entry states
  a restriction in a new word is read, is in the ranking, and is kept out with `LICENCE_CLASS_UNKNOWN`; what
  is not a word there is still the entry's error. A block that is not the shape is refused whole.
- **A-F03-35** (D-F03-54) A release signed with a trusted key, whole by every hash, whose recipes index
  carries a safety class of a newer knowledge base: `sync` fails with `INDEX_INVALID` naming the index; the
  release in use is the one before; no folder exists for the refused one; the floor is where it was; the
  posture is `stale`; the state root opens again and serves the release before.
- **Proven:** D-F03-53 and D-F03-54, by tests, and by hand over a release compiled from the knowledge base's
  `develop`. Nothing waits for a machine.
- *Not built yet:* the rows of the table above that are not mended, each with the spec that owns the type; and
  the four words in `fire attach --accept-licences`, which names three.

**D-F03-63 — A model entry is read part by part: a word of a newer knowledge base costs the part that
carries it** (spec F05 owns `ModelEntry`; made concrete with K17, whose words are the first to arrive).

Read whole, an entry with one build, one quality row or one hint in a word this Fire does not know would be
`ENTRY_UNREADABLE`, and the whole model would leave the catalogue. So `ModelEntry::from_meta` reads three lists
of an entry one item at a time, each with the rule of what its item is:

| List | An item that does not read | The rest of the entry |
|---|---|---|
| `artifacts`, a build | is left out with `BUILD_UNREADABLE`, naming the build's `artifact` where it reads and the reader's reason, as `FOLDER_PATH_REFUSED` leaves out a folder this Fire does not lay out (F05 D-F05-34). Its `format`, `trust`, a member of its `folder` or a shape this Fire does not know are what costs it | is read; the model is offered with its other builds |
| `quality`, a row | is left out with `PART_UNREADABLE`, naming the list and the reader's reason | is read; the ranking judges on the rows that read, so a task judged only on a left-out row is judged on none, which the ranking says (never on a row read the wrong way) |
| `intents_hint`, a hint | is left out with `PART_UNREADABLE`, naming the list and the reader's reason | is read |

An entry that has no build left is not offered, and says so with each build's code; it is not
`ENTRY_UNREADABLE`, because its own words read. Every other member of an entry stays strict: its `slot`,
`params`, `architecture`, `licence` and the rest decide what the model is and how it is planned, and an entry
that does not read in one of them is still `ENTRY_UNREADABLE` and left out whole.

**And it is said in the plan.** Today `ENTRY_UNREADABLE` and `FOLDER_PATH_REFUSED` are in the catalogue's
document only, and a plan holds nothing of a model it could not read. A catalogue problem about an entry
carries the slot its frontmatter names, where that word reads (`slot`). The ranking of a slot gains one problem
per entry left out whose slot is that slot, or is no word this Fire reads (`ENTRY_UNREADABLE`, with the
model's id and the reader's reason), and one per build left out of a model of that slot
(`BUILD_UNREADABLE`, with the build). So `fire plan --json`, the review and the page say which models of the
release this Fire could not read, beside the ones it ranked.

The words K17 adds to a curated entry's build are the ones this row is first proven with: the formats
`safetensors` and `mlx` are words this Fire already reads (`KbModelFormat`), and a format, a trust or a
member of a folder of a schema newer than the copy here costs the build alone. The tier's lines are read by
their own rule, one line at a time (D-F03-58, F01 D-F01-61), and are not entries.

- **A-F03-42** (D-F03-63) Over a published release with one text model given: a build in a format of a newer
  schema, a quality row whose basis is a new word, and a hint for an intent of a newer schema. The model is
  in the catalogue with its other builds; its other quality rows and hints are used; the three items are
  named with their reasons. Every other candidate has the same place, memory, speed and reasons as before.
  The same model with every build in a new format is not offered, and says so with `BUILD_UNREADABLE` per
  build. An entry whose `slot` is a new word is `ENTRY_UNREADABLE`, is not in the catalogue, and `fire plan
  --json` names it in the slot's problems with the reader's reason.

### 13.1 The intents policy, row by row

**D-F03-60 — In the intents policy, a word of a newer knowledge base costs what carries it.** Read whole, it
would be the worst case of §13: one intent, size class, slot, basis or metric kind in a word this Fire does not
know, and the whole policy would not read — nothing ranked for any slot, and the list of workloads silently
empty. So `IntentsPolicy::from_open` leaves out, names and goes on:

| Where the word is | What is left out | Why that is safe |
|---|---|---|
| an intent's `id`, or anything else that makes its row not read | the row | a request names one of the intents this Fire knows; an intent with no row cannot be ranked for, and the ranking says so (`INTENT_NOT_IN_POLICY`) |
| a key of an intent's `quant_floors` | that key | no model entry this Fire reads is of that size class |
| a key of an intent's `slots` | that key | Fire plans no such slot |
| a workload's `slot`, or anything else that makes its row not read | the row | a workload for a slot Fire has no word for must never be read as one for `text`, which is what a workload with no slot is |
| a key of `quality.basis_factors` | that key | no quality row this Fire reads has that basis |
| a value of `quality.metric_kinds` | the kind **and every use of the metric**: its entries in `metrics` and in `retention_metrics` | a metric with no kind is compared as "higher is better". Dropped alone, a kind this Fire cannot read would be read the wrong way; with its uses gone, the tasks judged on it are judged on none, which the ranking says |

Each is kept as an unread row (D-F03-53's shape) and said once by the ranking, as a problem with the code
`POLICY_UNREADABLE` that names it and says the rest of the policy is read. A block that is not the shape at
all — `intents` is no list, a member outside those above does not read — is unreadable whole, as before.

- **A-F03-39** Over the published intents policy with one of each: an unknown intent, an unknown key of
  `quant_floors` and of `slots`, a workload for an unknown slot, an unknown key of `basis_factors` and a
  metric of an unknown kind — the policy reads; the six are named, each once, with where it stood; every
  intent this Fire knows has the floors, the context and the weights it has without them; the workload is
  not there and is no text workload; the metric is in no map. Ranked over the published release with those
  words: every candidate of every intent has the place, the memory and the speed it has without them, and
  the problems name the rows. A block that is not the shape is refused whole.

## 14. The oldest Fire a release asks for

A release can say which Fire is too old to read it: `min_fire_version` in its signed manifest, which Fire
compares with its own version as one of the checks of §3.6, refusing with `FIRE_TOO_OLD` and keeping the
release it has. The member says something only while Fire's version moves: were every Fire 0.1.0, no number
would tell the Fire that reads the licence classes of §13 from the ones before it.

**D-F03-55 — Fire 0.2.0 is the first that reads the new words, and the floor is compared as three numbers.**

- *The version.* **0.2.0** is the first Fire that reads the four licence classes (D-F03-53) and that refuses a
  release it cannot read before writing it (D-F03-54). The
  number is raised again whenever Fire first reads something a release may then rely on, in the same pull
  request, so that the knowledge base can name it.
- *The comparison.* `major.minor.patch`, each a whole number, compared in that order — and **nothing after
  them**. A channel's suffix takes no part: a stable build `0.2.0`, a beta build `0.2.0-beta.<n>` and an
  edge build `0.2.0-edge.<n>` all read a release that asks for `0.2.0`, and none of them reads one that
  asks for `0.2.1`; `0.1.0-edge.<n>` reads none that asks for `0.2.0`, however high its `<n>`.
- *Why not the ordering of semantic versions,* under which `0.2.0-edge.412` stands **before** `0.2.0`. A
  channel's build is cut from the branch after the number was raised (F17 D-F17-23: the pipeline stamps the
  workspace's version, and the channel and its sequence after it), so it holds everything the number stands
  for. Ordered below it, the edge channel's own Fire would refuse the edge releases made for it.
- *What the knowledge base writes.* Three plain numbers, as its schema's pattern already holds it to: `0.2.0`
  to ask for this Fire. Never a channel, a sequence or a pre-release word; Fire would not read one as more
  than its three numbers.
- *Which version Fire compares.* The one it was compiled as (`fire_kb::FIRE_VERSION`, the workspace's): the
  stamped version of a channel's build differs from it only after the three numbers.

*Not changed:* the order in which Fire's own updates are compared (F17), which reads the channel and the
sequence, because there they are what tells two builds apart. The packages of the page, the docs site and
the end-to-end suite, whose own numbers nothing reads. Recorded fixtures, which say what the Fire that
recorded them was.

*The desktop app follows* (one product, one version): its workspace and its `tauri.conf.json` carry the same
version, and its lockfile follows for its own two packages and for the two crates of Fire it builds from. It takes no part in the comparison.

- **A-F03-36** A stable, a beta, an edge and a developer's build of 0.2.0 each read a release that asks for
  0.2.0, 0.1.99 or 0.1.0 and are each refused by one that asks for 0.2.1, 0.3.0 or 1.0.0; a stable, a beta
  and an edge build of 0.1.x are each refused by one that asks for 0.2.0, with `FIRE_TOO_OLD`; the number
  after a channel's name changes nothing. `fire version` begins with 0.2.0.

## 15. A test build says what it is (the knowledge base's `R-K16-5`)

**D-F03-61 — A test build is read as a release, and says so.** The knowledge base's `kb compile --test`
makes a *test build*: its own test models and proofs laid over the catalogue, for the nightly (K16
D-K16-6). A release whose manifest lists the file `files/test/README.md` is one. Fire does not refuse it:
no released key signs one, so it can only be accepted with `--kb-keys`, as development trust (D-F03-43),
which is the gate it needs. What Fire adds is that it says so wherever it says which release is in use —
the status's `test_build: true` (absent on any other release), `fire kb status`'s trust line (F15 D-F15-63),
and `GET /fire/v1/kb` (F12 D-F12-146) — so that a test build in use by mistake is seen. Nothing else reads
the mark: a plan, a ranking and a setup treat a test build as the release it is.

- **A-F03-40** A release whose manifest lists `files/test/README.md` syncs with `--kb-keys` and its status
  says `test_build: true`; the same release without that entry says nothing of it; a test build signed by
  no key this Fire trusts is refused as any release is.

## 16. Candidates that are folders — an archive of their own

The knowledge base's spec K17 (rule A decided, about 28,000 folder lines) makes folders candidates of the tier:
safetensors and MLX repositories, for text and for embeddings. It asks five things of Fire (`R-K17-1` …
`R-K17-5`).

**D-F03-62 — The folder lines are an archive of their own, fetched only where they can be served**
(`R-K17-5`). The block's `archives` may hold an archive of folder lines only, which the knowledge base's
schema marks by a member of the archive (its name is the knowledge base's to choose). `fire kb sync
--candidates` fetches the archives of single-file lines, and an archive of folder lines only where
the release has an engine for one of its formats on this machine's platform; `--candidates folders` fetches
it on any machine, for a person who wants to see the lines. A name is looked up in the archives on the disk;
where it is in none and a folder archive was not fetched, the answer says so, with the size of that archive
and the command that fetches it, and nothing is fetched by itself (D-F03-57). The status counts the two kinds
apart.

- **A-F03-41** Over a release whose block names an archive of each kind: a sync with `--candidates` on a
  machine with no folder engine fetches the single-file archive alone; `--candidates folders` fetches both; a
  name only the folder archive holds is answered with its size and the command, and nothing is fetched.

## 17. What the release's scan found, as facts (group A2)

Makes D-F03-51 concrete, on F02 D-F02-73 (F02 §15). An engine a person installed is adopted only by a variant
that asks for it, so the facts come before any plan can register one (F10 D-F10-130); this is group A2's order (F05
plan.md).

**D-F03-51 (concrete) — `found.installs`, `found.answering` and `found.stores`** (`R-K12-2`).

- *What each is.* Lists of the release's scan-specification ids, beside D-F02-83's `found.libraries`:
  `installs` the `engine-install` items whose install the probe found here; `answering` those of them whose server
  answered the one request their `liveness` names (F02 D-F02-73: asked once, on the loopback address, by `fire
  probe` and the setup run); `stores` the `model-store` items whose store is here. A predicate reads them by
  membership only — `has`, `has_any` or `has_all`, as `{ fact: found.answering, has: scan.example }` — and never a
  path or another member.
- *Only the release's ids.* An entry of the probe's bridge list has no id a predicate could name: it is never
  listed. A list is absent when the release names no item of its kind; `answering` is absent when nothing was asked,
  and `[]` when what was asked did not answer. `answering` is always a subset of `installs`.
- *A fact of the moment it was asked* (`KR-S5-2`). `answering` says what answered when the
  probe's caller asked. A plan that rests on it is checked again when the instance starts: the start asks `ready`
  and who listens on the port, and nothing answering is `EXTERNAL_NOT_RUNNING` (F10 D-F10-130).
- *Where.* `MachineProfile.found` (`FoundFacts`), the root `found` the grammar already offers (D-F02-83). A variant
  of the knowledge base may use them once its fact table names them (`KR-S5-2`).

- **A-F03-43** The release names an install of each of two items and a store: the one installed and the store that
  is there are listed by their ids, the other install is not, a bridge entry never is; a release that names no item
  leaves `found` as the libraries made it; of two installs asked, the one that answered is in `answering` and the
  other is not.

| Id | Of the knowledge base | Answers |
|---|---|---|
| `KR-S5-2` | the fact table names `found.installs`, `found.answering` and `found.stores`, lists of scan ids read with `has`, so that a variant's `when` may ask for an install found and answering (the `adopt` recipe's) | D-F03-51; R-K12-2 |

- **Waits on:** `KR-S5-2` for a variant to use them.

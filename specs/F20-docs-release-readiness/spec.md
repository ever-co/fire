# F20 — Documentation and release readiness

**Status:** M0 is specified in full (§3–§6), and the later milestones are outlined in §7. M8 — the release
checklist, the threat model and the hardening review, the checks of the repository as a whole, the
pairing-readiness checks and the docs M8 completes — is specified in §8 and built (§8.11 to §8.13). The end-to-end
suite, and what the pipeline covers, is §9; §9.11 says what is built of it.

**Owns:** `docs/` (content), `apps/docs` (the site), `scripts/demo-*` (milestone demos).
**Depends on:** every spec — each one ships its page with its behaviour.

## 1. Why

The docs site is live from the first day and is the one place a reader can check what Fire does **today**. A page
that describes something not built yet misleads; a feature with no page does not exist for its user. And "done"
for a milestone must be something anyone can run and compare, not a claim.

## 2. Scope

**In.** The structure and voice of the docs site; the duty every milestone has towards it; the pages M0 adds;
the milestone demo scripts; contributor rules as a page; later, licence headers, the third-party licence
inventory, the release checklist and the pairing-readiness checks.
**Out.** Knowledge-base articles (their own repository). Marketing pages. The API reference's content (generated
from F12's description of the API).

## 3. Decisions (M0)

**D-F20-1 — Content lives in `docs/`, the site in `apps/docs`.** A new page is a Markdown file in `docs/` plus
its entry in `apps/docs/sidebars.ts`; the sidebar is explicit so the reading order stays deliberate.

**D-F20-2 — Voice.** Plain language, short sentences, one idea per paragraph. No engine-specific detail outside
the pages that are about engines, and no third-party product names in M0 pages beyond the toolchain a
contributor needs to build. No dates and no promises.
What is not decided is marked "to be defined".

**D-F20-3 — Status is honest.** Every page that describes behaviour carries the note "Status: in development".
A page describes only what the code in the same pull request does; planned behaviour goes under a heading that
says it is planned.

**D-F20-4 — Every milestone updates the site in the same pull request as the behaviour**, and moves its line on
the roadmap page.

**D-F20-5 — Pages added in M0.**

| Page | File | Holds |
|---|---|---|
| The `fire` command | `docs/cli.md` | the commands, flags, output rules and exit codes of F15's M0 commands — and nothing that does not exist |
| State on disk | `docs/state-on-disk.md` | where the state root is per operating system and scope, what is in it, the single writer, what undo and uninstall rely on |
| Building from source | `docs/building.md` | the toolchain, the commands, the checks a change must pass, the six targets, the contributor rules in short |
| Roadmap | `docs/roadmap.md` | a "Foundations" line marked as built |

**D-F20-6 — Each milestone has a demo script** in `scripts/`, in two forms: `demo-m<n>.sh` (Linux, macOS, and a
POSIX shell on Windows) and `demo-m<n>.ps1` (Windows). A demo uses a throw-away state root, changes nothing else
on the machine, prints a transcript, and exits non-zero if a step does not behave as the milestone says. The M0
demo: `fire --version`; `fire state init` in a temporary root; the layout; a second lock holder refused with exit
code 4.

**D-F20-7 — The README's layout table** is updated whenever a top-level path appears.

## 4. Per operating system

The docs site is the same for every reader. Pages that differ by operating system (state roots, building) show
all three in one table. The demo script exists for both shell families; it is run by hand on one machine per
operating system for the milestone's exit, since the pipeline has only Linux x86-64 (D-F17-3).

## 5. Acceptance criteria (M0)

- **A-F20-1** The three new pages exist, are in the sidebar, and carry the status note.
- **A-F20-2** Every command, flag and exit code on the CLI page exists in the binary of the same commit, and
  every M0 command of the binary is on the page.
- **A-F20-3** The state page's table of roots equals D-F01-11 and its layout equals what `fire state init`
  creates.
- **A-F20-4** No M0 page names an engine, a model or a third-party product, except the build toolchain on the
  building page.
- **A-F20-5** The docs site builds with no broken internal link.
- **A-F20-6** `scripts/demo-m0.sh` and `scripts/demo-m0.ps1` run to the end on a machine with the toolchain and
  exit 0; each fails if the second lock holder is **not** refused.
- **A-F20-7** The roadmap page shows Foundations as built and still gives no dates.

## 6. Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F20-1** | Should the demo build `fire` itself or take a path to a binary? | Both: it uses `FIRE_BIN` when set (this is how a pipeline-built binary is demonstrated), otherwise it builds a release binary from the source tree. |
| **Q-F20-2** | Where are demo transcripts kept? | Outside this repository. The site describes what the demo shows, not one machine's output. |
| **Q-F20-3** | Is the specs folder published on the site? | No. Specs are for contributors and are read in the repository. |
| **Q-F20-4** | Does the docs build get a check in `ci`? | Not in M0: the docs image has its own workflow, and `ci` skips docs-only pushes. The link check on pull requests is §9's (D-F20-43). |

## 7. Later milestones (outline)

| Milestone | Docs | Readiness |
|---|---|---|
| M1 | the machine report; the knowledge-base client (sync, channels, expiry); choosing and testing a brain; sign-in | — |
| M2 | `fire plan` and reading a plan; the local API reference (generated) | — |
| M3 | the first setup walkthrough; the endpoint; undo | third-party licence inventory generated from the lock file |
| M4 | supported platforms with their status table; approvals and reboots | — |
| M5 | the setup view | accessibility and small-viewport checks |
| M6 | every model type on the endpoint | — |
| M7 | install, update, uninstall; the dashboard; what is shared, with a real payload | licence headers check in `ci`; signed-release checklist |
| M8 | managed mode | the release checklist; pairing-readiness checks (every object names its machine, nothing assumes one node) — **written in §8** |

## 8. M8 — the release checklist and security

M8 ends when a fake controller drives Fire end to end (F19) **and the release checklist passes**. This section is
that checklist and what stands behind it: the threat model as a public page, the hardening review, the checks of the
repository as a whole, the pairing-readiness checks, and the docs M8 completes.

*Numbers.* D-F20-8 … D-F20-40, A-F20-8 … A-F20-22, Q-F20-5 and Q-F20-11, the checklist items RC-1 … RC-17 and
RC-P1 … RC-P13, the threats TM-1 … TM-19, the review items HR-1 … HR-11, the pairing checks PAIR-1 … PAIR-7, and the
requests `AR-<spec>-F20-n` and `KR-F20-1`. The licence headers and the signed-release checklist of the M7 row of §7
are this section's D-F20-18 and RC-3, RC-4.

### 8.1 What M8 adds

| Added | Decision |
|---|---|
| The release checklist: one list with ids, one page, one command | D-F20-8 … D-F20-11 |
| No tool publishes | D-F20-9 |
| The threat model as a public page | D-F20-12 |
| The hardening review, and fuzzing on the pinned toolchain | D-F20-13, D-F20-14 |
| How a vulnerability is reported | D-F20-15 |
| The history scan | D-F20-16 |
| The third-party notices, generated and shipped | D-F20-17 |
| Licence headers | D-F20-18 |
| How others contribute | D-F20-19 |
| The pairing-readiness checks | D-F20-20 |
| The docs M8 completes, and the audit of what is still "to be defined" | D-F20-21 |
| The M8 demo | D-F20-22 |

### 8.2 The release checklist

**D-F20-8 — One checklist, with ids.** The checklist is the page `docs/releasing.md`. Every item has an id that never
changes meaning, says what must be true, how it is checked, and who signs it off. `RC-n` is an item of every release.
`RC-Pn` is an item about the repository as a whole, which only the command lists.

| Items | When | Who |
|---|---|---|
| **Every release** (RC-1 … RC-17) | before a release is published on any channel | mechanical items by `cargo xtask release-check` (D-F20-11); the rest by a maintainer, in the release's notes |
| **The repository** (RC-P1 … RC-P13) | when a maintainer asks for them, with `--repository` | as each item's line says |
| **Maintainers' sign-off** | the items whose sign-off is the maintainers' | the maintainers, in writing |

A release is ready when every RC-n item is met or the maintainers have accepted, in writing, the one that is
not.

**D-F20-9 — No tool publishes.** These acts are the maintainers' (the release maintainers', for a key), and no
script, check or command performs them: changing a repository's settings; changing who can reach the docs site or an
install path; publishing a release on `beta` or `stable`; creating, rotating or handing out a
signing key; accepting a licence question on the project's behalf. The build prepares each — the checks pass, the
pages are written, the commands are ready — and stops.

**D-F20-10 — The checklist.**

*Every release:*

| Id | What must be true | Checked by |
|---|---|---|
| RC-1 | The release is built from the tip of its branch (`develop` → `edge`, `stage` → `beta`, `main` → `stable`) by the project's own pipeline, and that run is green: format, lints, tests, the schema drift test, `cargo-deny` (licences, bans, sources, advisories) over the root workspace and the desktop shell's, the advisory check of the pages' production packages (D-F20-39), the six cross-builds, and what §9 adds to the run (the desktop app's job, the docs site's build, the lints for a Windows and an Apple target) | the commit's status (mechanical) |
| RC-2 | `stable` is reached only through `develop` → `stage` → `main`, each by an ordinary merge on a green run; nothing is picked out | the branches' history (mechanical) |
| RC-3 | `release.json` and `bundles.json` list every program and bundle of the release with sizes and hashes (D-F17-8 as grown in F17 §9); on `beta` and `stable` both are signed and verify against the release keys compiled into Fire for the channel (D-F17-19, D-F17-25) | `xtask release-check` |
| RC-4 | On `beta` and `stable` the Windows programs carry a valid Authenticode signature of the project's publisher, and on `stable` the macOS programs are signed and notarised (F17, M7; what each channel does without Apple's secrets is F17 D-F17-85) — until the code-signing certificates exist, no release is offered on those channels | `xtask release-check`; the release maintainers |
| RC-5 | The knowledge-base release this build trusts verifies on the channel, is not expired, and the brain evaluation gate holds for it (F09, the knowledge base's own gate) | `xtask release-check` |
| RC-6 | The docs site builds with no broken link; the CLI page matches the binary's command tree; the local API page matches the OpenAPI document; the reason-codes page lists every code the binary has | `xtask release-check` |
| RC-7 | The third-party notices are regenerated, equal to what is committed, and inside every package (D-F20-17) | `xtask release-check` |
| RC-8 | Every source file carries its licence header (D-F20-18) | `xtask release-check` |
| RC-9 | The naming check passes over the whole tree and over every commit since the previous release | `xtask release-check` |
| RC-10 | The secret scan passes over every commit since the previous release (D-F20-16) | `xtask release-check` |
| RC-11 | The pairing-readiness checks pass (D-F20-20) | `cargo test` (mechanical) |
| RC-12 | The fake controller's scenarios pass (F19, D-F19-30) | `cargo test` (mechanical) |
| RC-13 | Each fuzz target ran its release budget with no new failure (D-F20-14) | `xtask fuzz --budget release`, in the pipeline's push run (D-F20-39) |
| RC-14 | The updater moves from the channel's previous release to this one, and rolls back when the health check is made to fail (F17's test) | the pipeline (mechanical) |
| RC-15 | The milestone demos pass with this release's binaries on each system a machine exists for, and the platforms page states which hardware families are proven on real hardware and which are "derived" | a maintainer |
| RC-16 | With sharing off, a capture of a whole setup shows no connection but the knowledge-base sync and the downloads the plan names (M7's exit demo) — once per `stable` release | a maintainer |
| RC-17 | The hardening review of this release is recorded and every finding is closed or accepted by the maintainers (D-F20-13) | a maintainer; the maintainers for an accepted finding |

*The repository as a whole* (`--repository`): the RC-P items cover the history scan (D-F20-16), the check for internal
references, the security and contribution files, the licence files and the licence questions the maintainers sign
(RC-P6), the trusted keys, whether each page says what is true (RC-P10) and the repository's settings (RC-P12). The
command's line for an item says what it looks at or who signs it.

**D-F20-11 — `cargo xtask release-check`.** One command runs every item a program can check and prints one line per
item: its id, `pass`, `fail`, `manual` (an item a person signs) or `skipped` (an item not asked for), and for a
failure the one sentence that says what to look at — never the matched text of a word list or a secret. It exits
non-zero when a mechanical item fails. Options: `--channel <edge|beta|stable>`, `--since <tag or commit>` (the
previous release, for RC-9 and RC-10), `--repository` (adds the RC-P items), `--naming-checker <path>` and the paths
of two optional word lists (D-F20-16). It reads and builds nothing it does not need, changes
no file, and opens no network connection: the pipeline's status (RC-1) is read by a maintainer, not by the command.

### 8.3 Security

**D-F20-12 — The threat model is one public page.** `docs/security.md` gathers, in plain words, the threats the
product creates and the control for each, with the decision that fixes it so a reader can follow it into the specs.
Rows that a spec already holds keep that spec's id (F12's T1 … T25, F19's C1 … C14); the product-level rows are:

| # | The threat | The control | Where |
|---|---|---|---|
| TM-1 | A web page makes the browser call the local API (cross-site requests, DNS rebinding) | `Host` and `Origin` checks, no CORS, the token in a header only | F12 T5, T6, T19 |
| TM-2 | A local program without the token reads or changes the machine | every request authenticated; one answer for every refusal | F12 T2 … T4 |
| TM-3 | A program running as the person | not defended: it can read the token, and is the person as far as Fire can tell — said plainly | F12 §3 |
| TM-4 | Another account on the machine | the state root owner-only; the system root only an administrator's | D-F01-21, D-F04-93 |
| TM-5 | A machine on the network | the control plane on loopback only; the extra address serves the data plane with TLS and a key | F12 T1, F19 D-F19-22 |
| TM-6 | A tampered, old or expired knowledge base | signatures, the channel's policy, anti-rollback, expiry, every file's hash | F03 |
| TM-7 | A malicious recipe that is signed anyway | a closed step vocabulary, typed values, pinned artifacts, the plan review, consent, the helper's own verification; two signatures on `beta` and `stable` | F04, F03 |
| TM-8 | A tampered download | size and SHA-256 pinned by the signed release, the host allowlist, TLS with compiled-in roots, no "hash unavailable" path | F05, F03 |
| TM-9 | A malicious model file | declared weight formats only, none that executes code; header readers with limits | F02, F05 |
| TM-10 | A compromised engine process | kept off the network; a step's writes kept in its folder | F10 §10.3 |
| TM-11 | Instructions hidden in knowledge-base text, machine strings or model metadata | the brain only selects among typed actions; its output validated; untrusted text escaped and never a command | F07, F09, F13 |
| TM-12 | A program asks the helper for an arbitrary change | the helper carries out one action of a signed recipe with values that recipe allows, behind the system's prompt, and undoes only what its own ledger holds | F04 D-F04-75 |
| TM-13 | A secret leaks through logs, journals, errors or addresses | the keychain; the redactor; no token in an address; fixed error sentences | F01, F12 T7, T8 |
| TM-14 | Data leaves the machine unannounced | only scrubbed result rows while sharing is on, with a preview and receipts; the "what is sent to the brain" record; a controller pulls, Fire never pushes | F18, F07, F19 |
| TM-15 | A tampered or older Fire is installed | a signed manifest, anti-rollback (for a controller too), hashes, a health check with rollback, platform signing | F17, F19 D-F19-18 |
| TM-16 | A controller with more reach than was agreed | the attachment shown everywhere, the consent prompt, policy limited to reviewed recipes, detach | F19 |
| TM-17 | Fire's own supply chain | build tools pinned by SHA-256, `cargo-deny`, `--locked`, reproducible packages, signing only on `stage` and `main` | F17 |
| TM-18 | The local API is flooded | named limits on connections, headers, bodies, streams and time | F12 T12 … T16 |
| TM-19 | Another account on the machine calls an engine's own port directly, around Fire's keys | **partly open**: engines listen on loopback ports Fire allocates, which every account of the machine can reach. Where the engine's definition says how it takes a credential, each start gets a secret of its own that only the router presents (F10 D-F10-13; a settings file too, D-F10-142); an engine that takes none is open to every local program, and the preview says so (`upstream_auth: none`). The hardening review decides the rest (HR-6) | F10 D-F10-13, F11 |

Each row says what it does not defend against, as F12 §3 does. The page is public with the docs; a threat whose
control is not built yet is not on it until it is (D-F20-3), and TM-19 is stated as partly open until HR-6
closes it. The page also says, in system scope, that Fire's service runs with administrator rights and its engines
under that account until HR-11 is done (F19 D-F19-35, C15).

**D-F20-13 — The hardening review.** Before each release candidate of `beta` and `stable`, a second
reader — not the one who built the part — goes through these items and records what was found:

| # | Item | How |
|---|---|---|
| HR-1 | Every `unsafe` block has its reason and is still needed | the discipline tests list the files; the reader reads each |
| HR-2 | Every parser of outside input survives hostile input | the fuzz targets of D-F20-14 at their release budget |
| HR-3 | No token, key or secret reaches a file, a log, an error or an event | a test writes each kind (admin, launch, session, controller, data-plane key, provider key, hub token) through every writer and greps the result |
| HR-4 | Every file Fire writes has the mode or access list its spec says, in both scopes | the tests per system; the reader compares them with F01 and D-F04-93 |
| HR-5 | The helper's surface: the request, the path checks (links, junctions, a path changed between check and use), the ledger | the reader, against D-F04-75 |
| HR-6 | An engine's loopback port reachable by other accounts (TM-19), for the engines whose definition takes no credential (F10 D-F10-13 covers the rest) | a decision per engine: ask the knowledge base for its credential option (a `KR`), the port bound for the person alone where the system allows it, or the risk stated on the security page |
| HR-7 | Dependencies: advisories, unmaintained crates, duplicates; the packages compiled into the page | `cargo-deny`; the page's lock file against the advisory database |
| HR-8 | No program is started through a shell, and every argument is an array element | the tests that read the sources; the reader |
| HR-9 | Every outbound fetch and every inbound request has a size cap and a deadline | the reader, against F03, F05, F07, F12 and F19 |
| HR-10 | Every string from outside shown by the page is drawn as text | F13's tests; the reader |
| HR-11 | In system scope, engines run under an unprivileged account of their own, not the service's administrator account (F19 D-F19-35, Q-F19-9) | F19's tests (D-F19-61 … D-F19-64: Linux and macOS, proven as root in the pipeline's Linux container); Windows by D-F19-65 … D-F19-68, proven on a Windows test machine once one exists; steps, builds and container instances (D-F19-69, D-F19-70); a card's device groups and `container` steps (D-F19-74, D-F19-75); the acts through handles (D-F19-76) and, on Windows, D-F19-77; the files a start hands the engine (D-F19-79); the reader |

The record is kept with the release's notes **outside the repository** while any finding is open, so that an
unfixed weakness is not published with the code; a closed finding becomes an ordinary task and test. *Reason:*
whatever is committed can be read by anyone who reads the repository; a fix lands first, and then the finding.

**D-F20-14 — Fuzzing runs on the pinned stable toolchain, with a harness of our own.** Each crate that parses
outside input exposes its parsers as `fuzz` functions over bytes behind a `fuzz` feature: the request head and the
JSON bodies (`fire-server`), the knowledge-base manifest and bundle (`fire-kb`), the archive readers (`fire-recipe`),
the model file headers (`fire-probe`, `fire-store`), the journal, ledger and helper request (`fire-state`,
`fire-helper`), the release manifest (`fire-update`), the recipe validator. `cargo xtask fuzz` drives them from a
committed seed corpus with deterministic mutations (bit flips, truncations, splices, repeated and huge lengths),
catching panics, with two budgets: `smoke` (a fixed seed and a few thousand inputs per target, inside `cargo test`
on every pull request) and `release` (ten minutes per target, RC-13). A failing input is saved under the crate's
`fuzz/regressions/` and becomes a test. *Reason:* the toolchain is pinned to a stable release, and
the usual coverage-guided tools need a nightly compiler; a smaller harness that always runs beats a better one that
never does. Coverage guidance is an addition when a stable route exists.

**D-F20-15 — How a vulnerability is reported.** `SECURITY.md` at the root says how to report one privately, what
answer to expect, and that no reward is offered. The default channel is the repository host's private
vulnerability reporting, which needs no address of our own and is turned on with the repository's settings
(RC-P12); an address of the project's own may replace it (Q-F20-7). The security page links to it.

### 8.4 The history scan, the notices, the headers, and contributions

**D-F20-16 — The history scan.** A repository publishes every commit it holds, not only the last one. `cargo xtask
history-scan` walks every commit reachable from any branch or tag of a checkout and runs three checks over each
commit's message and the text it adds:

1. **the naming check** — the existing checker (`kb naming-check`) with an optional word list given on the command
   line, whose words are never printed (AGENTS.md rule 8);
2. **the internal-reference check** — the same checker with a second optional list, for names and addresses that
   belong to one installation and not to Fire;
3. **the secret check** — patterns of the scan's own: Fire's token prefixes followed by their hex body, private-key
   blocks, the release and knowledge-base signing-key formats, and the token shapes of the code host and of cloud
   providers.

It prints, per finding, the commit, the path and which check and which line of a list matched — never the matched
text. It runs over both repositories (`ever-co/fire` and `ever-co/fire-kb`). RC-9 and RC-10 run the same checks over
the commits since the previous release.

For both word lists, the caller sends complete UTF-8 lines to `kb naming-check`. A long line stays
in one request, and the next line retains its original line number. Each request must finish writing
and return either the checker's clean report with exit code 0 or a nonempty set of in-range finding
lines with exit code 1. An incomplete exchange or any other reply fails the check. Diagnostics must
not reproduce the checker's output.

**D-F20-17 — The third-party notices are generated and shipped.**
`cargo xtask notices` writes `THIRD-PARTY-NOTICES.txt` at the root from two sources: the resolved dependency graph
of the shipped programs (`fire`, `fire-helper`; `cargo metadata --locked`, normal dependencies only) — for each
crate its name, version, licence expression and the text of each licence file its package carries — and the
packages compiled into the page (`apps/web`'s production dependencies, as its own package tool lists them with their licences), the same way, and the desktop shell's own Cargo workspace and page packages (`apps/desktop`, shipped as the `desktop` program; F16's `AR-F20-F16-1`). The file
is committed; RC-7 regenerates it and fails on any difference. F17's packages carry it beside `LICENSE`
(`AR-F17-F20-1`), and `docs/open-source.md` links to it. A crate whose package carries no licence text gets the
standard text of its licence identifier, marked as such. `NOTICE` at the root reads "Ever Fire" and "Copyright 2026
Ever Co. LTD and contributors", names the licence, and points to the notices file.

**D-F20-18 — Licence headers.** Every source file of the repository — Rust, TypeScript and TSX, JavaScript, shell
and PowerShell, the docs site's configuration — begins with `SPDX-License-Identifier: Apache-2.0` in that
language's comment form, after a first line that must stay first (a `#!` line, a `<?xml` declaration). Generated
files carry their generator's notice instead and are listed in the check. `xtask release-check` (RC-8) and a test
in `ci` fail on a file without it. Files carry the SPDX line only; the copyright line is `NOTICE`'s (D-F20-17). This is
the M7 row of §7, and M8 adds it to the checklist.

**D-F20-19 — How others contribute.** `CONTRIBUTING.md` at the root says, from `docs/building.md` and AGENTS.md:
how to build and test, spec first, the naming rule in public words ("we do not name other products"), the docs
duty, the branches and that pull requests target `develop`. The contribution terms are the Apache License's own
clause 5, with no separate agreement and no sign-off line.

### 8.5 Pairing readiness

**D-F20-20 — The pairing-readiness checks.** v1 looks after one machine, and the design keeps pairing machines
an addition rather than a rewrite (architecture §19). These checks make that a test:

| # | Check | How |
|---|---|---|
| PAIR-1 | Every document Fire stores or serves that describes something of this machine names it (`machine_id`), or is only ever held inside one that does | a test over `fire_types::schema::all()` with an exemption table in the test, each exemption with its reason (a knowledge-base file, a document held inside a plan, the lock record) |
| PAIR-2 | No document keys anything by "the machine" without an id: every endpoint record, run, plan and the status carry `machine_id` (each does today), and the benchmark record, which may belong to no run, gains it (`AR-F01-F20-1`) | the same test, for the documents listed |
| PAIR-3 | The model registry's backend is an upstream at an address with a memory claim, and each entry states `location: local` | F11's test (`AR-F11-F19-2`) |
| PAIR-4 | `/fire/v1/peers` is reserved: not served (`404`), and listed under `x-fire-reserved` in the OpenAPI document so no other route takes the name | F12's route-table test (`AR-F12-F20-1`) |
| PAIR-5 | Every state root has a machine key, its public half in `fire.json` | F01's test (`AR-F01-F19-3`) |
| PAIR-6 | Ids of things that could one day be merged across machines are globally unique (`<prefix>_<ULID>`); a counter is only ever local to one run (a journal's line numbers) | a test over the id types |
| PAIR-7 | "Someone else coordinates this machine" is one document, the attachment, so a later coordinator of another kind is a new value, not a new mechanism | F19's shapes; a test that `attachment.json` keeps an unknown field |

### 8.6 The docs M8 completes

**D-F20-21 — The pages, and the audit of what is still open.**

| Page | File | Change |
|---|---|---|
| Managed by a controller | `docs/managed-mode.md` (new) | F19's page (D-F19-32) |
| Security | `docs/security.md` (new) | D-F20-12; links to `SECURITY.md` |
| Releasing | `docs/releasing.md` (new) | the checklist of D-F20-10, for maintainers |
| With Ever One | `docs/with-ever-one.md` | Ever One as the first controller; its "to be defined" list resolved by F19 |
| Privacy | `docs/privacy.md` | what a controller may read, and that it pulls; its "to be defined" list resolved by F18 and F19 |
| Open source | `docs/open-source.md` | the notices, `NOTICE`, how to report a vulnerability, how to contribute |
| Roadmap | `docs/roadmap.md` | line 8 |
| The `fire` command, the local API, reason codes | `docs/cli.md`, `docs/local-api.md`, `docs/reason-codes.md` | F19's commands, routes and reasons |

The sidebar (`apps/docs/sidebars.ts`, one explicit list) gains `managed-mode` after `confinement`, and `security`
and `releasing` before `open-source`. A
check in `xtask release-check` lists every "to be defined" left on the site with its page; it fails nothing — a
maintainer reads the list for RC-P10 — because an honest "to be defined" is allowed (D-F20-2). The status note on
each page ("in development") is changed by the maintainers, not by a build.

**D-F20-22 — The M8 demo.** `scripts/demo-m8.sh` and `scripts/demo-m8.ps1` (D-F20-6's rules: a throw-away state
root, nothing changed on the machine, a transcript, non-zero on a step that does not behave): F19's fake controller
end to end against the built binaries, then `cargo xtask release-check --channel edge` with the
mechanical items of every release. The RC-P items are not run by the demo: their sign-offs are the maintainers'.

### 8.7 Per operating system

The checklist, the scans, the notices and the headers are tools of the repository and run where the workspace
builds (Windows here, Linux in the pipeline). The fuzz harness runs on every system; its release budget runs in the
pipeline's Linux job. RC-4's signatures are checked on Linux for both platforms' files (D-F17-19's tools); their
real proof — the prompt naming the publisher, Gatekeeper accepting the notarised program — needs a Windows and a
macOS test machine. RC-15 needs one machine per system and family it claims.

### 8.8 Acceptance criteria (M8)

- **A-F20-8** The three new pages exist, are in the sidebar, carry the status note, and the site builds with no
  broken link.
- **A-F20-9** `docs/releasing.md` lists every RC-n item of D-F20-10 with its id, what, how and who; a test compares
  the ids on the page with the every-release ids `xtask release-check` knows.
- **A-F20-10** `cargo xtask release-check` prints one line per item, exits non-zero when a mechanical item fails,
  and on a fixture checkout with a header missing, a stale notices file and a broken link reports RC-8, RC-7 and
  RC-6 as failed with their sentences; it opens no network connection (it runs with networking refused in its
  test) and changes no file.
- **A-F20-11** `docs/security.md` has every TM row with its control and its source, says for each what it does not
  defend against, and lists TM-19 as partly open until HR-6 is decided.
- **A-F20-12** `cargo xtask fuzz --budget smoke` runs every target of D-F20-14 inside `cargo test`; a saved
  regression input is replayed as a test.
- **A-F20-13** `cargo xtask history-scan` over a fixture repository with a planted listed word, an internal
  name and a fake token in three commits reports three findings by commit, path and check, and prints none of the
  three matched texts; over a clean fixture it reports none.
- **A-F20-14** `THIRD-PARTY-NOTICES.txt` lists every crate of the shipped programs' graph, of the desktop shell's
  workspace, and every production package of the page and of the shell's pages, each with its licence text; a
  dependency added without regenerating it fails RC-7.
- **A-F20-15** Every source file carries the header of D-F20-18; a fixture file without it fails the check.
- **A-F20-16** `SECURITY.md`, `CONTRIBUTING.md` and `NOTICE` exist and say what D-F20-15, D-F20-17 and D-F20-19
  say.
- **A-F20-17** PAIR-1 and PAIR-2 pass, and each fails on a fixture schema that describes the machine without
  `machine_id` and is not exempted; PAIR-4 and PAIR-6 pass.
- **A-F20-18** The "to be defined" audit lists every occurrence on the site with its page.
- **A-F20-19** `scripts/demo-m8.sh` and `scripts/demo-m8.ps1` run to the end with the pipeline's binaries and exit 0;
  each fails if a scenario of the fake controller or a mechanical checklist item fails.
- **A-F20-20** Nothing in this section changes a repository's settings, lifts a gate, publishes a release or
  creates a key: the commands have no option that does, and a test reads `xtask`'s sources for calls to the code host's
  repository-settings or release endpoints.

### 8.9 Open questions

| # | Question | Default applied |
|---|---|---|
| **Q-F20-5** | Is the release checklist a docs page or a file for maintainers only? | A docs page, `docs/releasing.md`: what a release promises is part of what a user can check. |
| **Q-F20-7** | How are vulnerabilities reported? | The repository host's private vulnerability reporting, with no address of our own. No reward programme. |
| **Q-F20-11** | Should the M8 exit demo's restart run on a throw-away Linux virtual machine? | Not yet: the restart is the stand-in's, in the pipeline's Linux container, and the real restart waits for a test machine. |

### 8.10 What this section asks of others

Taken up here from others: F16's `AR-F20-F16-1` — the desktop workspace in the notices (D-F20-17); its
`docs/desktop.md` is F16's own page, shipped with the shell in M7.


| Request | Of | What |
|---|---|---|
| `AR-F17-F20-1` | F17 | `THIRD-PARTY-NOTICES.txt` and `NOTICE` in every package beside `LICENSE` (D-F17-12's table) |
| `AR-F12-F20-1` | F12 | `/fire/v1/peers` listed under `x-fire-reserved` in the OpenAPI document and never routed (PAIR-4) |
| `AR-F11-F19-2` | F11 | `location: local` on each registry entry (PAIR-3; asked by F19 §9) |
| `AR-F01-F20-1` | F01 | `BenchRecord.machine_id`, written by every new record (PAIR-2); an older record without it is read as this machine's |
| `KR-F20-1` | the knowledge base | the same checks of its own repository: the history scan of D-F20-16; the licence of its articles and of shared result rows stated; its own `SECURITY.md`, `CONTRIBUTING.md` and `NOTICE` |

### 8.11 The docs pass and the pages

What is built: the pages of D-F20-21 that are not F19's (`security`, `releasing`, `with-ever-one`, `privacy`,
`open-source`), `SECURITY.md`, `CONTRIBUTING.md`, the M8 demo, and a pass over every page so that it says what is
built. The release check, the notices and `NOTICE`, the headers, the history scan, fuzzing and the pairing checks
are §8.12; the pipeline's checks that the first hardening review asked for are §8.13.

**D-F20-23 — The checklist page says where each item stands.** `docs/releasing.md` carries a **Today** column
beside each item: built, by hand, not built, or waiting for the maintainers. *Reason:* D-F20-3 — a page
that lists a check nobody runs yet as if it ran would mislead.

**D-F20-25 — The security page lists only built controls.** TM-5 is the loopback listener, with the one extra
address an attached controller may name (F19 D-F19-22); TM-16 is a controller's reach (F19); TM-13 says secrets
are kept in `secrets.json`, readable only by its owner, because the keychain of D-F01-22 is not built yet; TM-15
says which programs carry their publisher's signature and that the macOS ones wait for Apple's certificate (F17
D-F17-19, D-F17-85).

**D-F20-26 — The pass over the pages.** Every page is compared with the specs and the code, and says what is
true: among others, the CLI and local API pages are not "read-only" and name `fire stop`, `fire uninstall` and
every route; the reason-codes page lists every code a person can meet; the state page its real layout and
`secrets.json`; the building page every crate, the page's and the desktop app's toolchains and the pipeline's
checks; `updates` is in the sidebar. What waits for the maintainers or a test machine is said where it applies.

**D-F20-27 — The M8 demo runs every step and names what is missing.** `scripts/demo-m8.*` runs F19's fake controller
(`cargo test --locked -p fire-fake-controller`, with `FIRE_BIN` set to the `fire` under test) and then `cargo xtask
release-check --channel edge`; a step whose piece is not in the tree (`tests/controller/Cargo.toml`, or
`release-check` in `xtask`'s commands) is reported as not met by name, and the demo goes on to the next step, then
exits 1 if any step was not met. RC-9's checker and word list are passed from `FIRE_NAMING_CHECKER` and
`FIRE_NAMING_DENYLIST` as `--naming-checker` and `--naming-denylist`, the options of `release-check`. *Reason:* a
demo that stops at the first missing piece hides the second; one that passes without them would claim M8.

### 8.12 The release check and the tools behind it

What is built: `cargo xtask release-check`, `cargo xtask notices` with `THIRD-PARTY-NOTICES.txt` and `NOTICE`,
`cargo xtask headers` (the check and its `--fix`), `cargo xtask history-scan`, the help text of `fire` brought up to
what it does, the fuzz harness and the pairing checks.

**D-F20-28 — Five words, and what is missing is named.** `release-check` prints `pass`, `fail`, `manual`,
`skipped` and a fifth, `not-run`: a mechanical item whose input was not given (`--release`, `--kb-release`,
`--fire`, a checker and its list), with the option that gives it. An item the maintainers sign begins `maintainers:`. On
`beta` and `stable`, RC-3 without a release folder and RC-4 fail with `maintainers:` sentences: until the release key and the
certificates exist no release is offered there (D-F20-9), and a pass there would claim otherwise. RC-11, RC-12 and
RC-13 are proved by other commands; each fails while its piece is not in the tree, naming the file
(`crates/fire-types/tests/pairing.rs`, `tests/controller/Cargo.toml`, `crates/fire-fuzz/Cargo.toml`), and is `manual`
with the command that proves it once it is. The pipeline's status (RC-1) is never read: the command opens no network
connection. *Reason:* a check that passes for want of its input fails silently, which is what M8 must not do.

**D-F20-29 — What the notices are made of.** The crates: `cargo metadata --locked --offline --filter-platform
<target>` for each of the six release targets, normal dependencies only, from `fire-cli`, `fire-helper` and
`fire-launch` (the Windows launcher ships too) and, in `apps/desktop`'s own workspace, from `ever-fire-desktop`; the
workspace's own crates are left out, being under `LICENSE`. The pages: the production packages `pnpm-lock.yaml`
resolves for `apps/web` and `apps/desktop/ui`, their texts read from `node_modules`; where it is not installed, the
committed file's texts for the same name and version stand in, so that a package added or changed without
regenerating still fails RC-7 and an unchanged one does not need the page's toolchain. Each licence text is written
once and named `L<n>`. A package with no licence file gets the standard text of each identifier of its expression
that the tool keeps (`crates/xtask/licences/`: MIT, BSD-3-Clause, MPL-2.0; Apache-2.0 is `LICENSE`), marked as such.
What no lock file names is listed in the tool itself, with its texts in `crates/xtask/bundled/`: the web view's loader
and the installer's own code on Windows, the runtime in front of each AppImage with the libraries linked into it
(libfuse among them, under LGPL-2.1: the notice says where its source is), and the runtimes the build tools link into
the programs. A test holds their versions to the ones the pipeline pins.
*Recorded (AGENTS.md rule 9):* the desktop app's graph holds one crate under MPL-2.0 (`selectors`, which the
webview's HTML parsing pulls in), a file-level copyleft licence, used unmodified; it is listed for RC-P6. Packages carry `LICENSE`, `NOTICE` and the notices file beside the programs, and the Linux system packages put
them in `/usr/share/doc/ever-fire` (`AR-F17-F20-1`).

**D-F20-30 — Which files carry a header.** By extension: `.rs`, `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.mjs`,
`.cjs` (`// …`), `.sh`, `.ps1`, `.psm1`, `.py` (`# …`), `.css` (`/* … */`). A `#!` line (not a Rust `#![…]`
attribute), an `<?xml` declaration or a CSS `@charset` stays first, and a byte-order mark stays before everything.
Generated files are listed in the check with their generator: `*.gen.*` (the page's API types) and
`crates/fire-server/web/` (the page as built). Markdown, TOML, YAML, JSON and HTML carry none. The check is RC-8 and,
once every file has its header, a test of `xtask` over the tracked tree; `--fix` adds the header to every file
without one, so a branch that conflicts runs it again rather than merging by hand.

**D-F20-31 — The secret check's own patterns, and what is not a secret.** Shapes matched as bytes: Fire's tokens
(`fire_adm_`, `fire_lch_`, `fire_ses_`, `fire_key_`, `fire_ctl_` and 32 to 128 hexadecimal characters), the code
host's tokens, cloud providers' access keys and tokens, hosted model providers' keys, a minisign
secret key (the knowledge base's signing keys), a private-key block, and a release signing seed (64 hexadecimal
characters assigned to a name with `seed`, `sign_key` or `signing_key`). A value a person made up is skipped: fewer
than eight different characters, or a short run repeated. A value public by design is listed with its fingerprint
and why (today one: the secret key of RFC 8032's first Ed25519 test vector, used by `xtask`'s tests). A finding prints
its kind and a fingerprint — the first 12 hexadecimal characters of the SHA-256 of what matched — so the same value
can be told across commits; never the value.

**D-F20-32 — The history scan in detail.** The commits reachable from every branch, tag and remote branch (`--since`
for a range); each commit's message and the lines it adds, with the line each has in its file; a merge's message
but not its diff, every line it brings being added by a commit that is read too. A fourth check finds a file over 1
MiB in any commit, with the commit that first has it. The naming checker prints the line of a hit and never which
entry matched, so a finding names the commit, the path and line, and the check — not the list's line, which
D-F20-16 asked for and the checker does not give. `--internal-list` needs the internal list, which the maintainers
keep outside both repositories.

**D-F20-33 — RC-6 reads the Markdown, and a `fire` program.** Every `[text](target)` outside code: the page
(`/route` by file name or `slug`, or `file.md`), a file of the site's `static/` folder, and the anchor — a heading's,
made as the site makes it, or an HTML `id` — must exist. The local API page must name every `/fire/v1/` route of the
OpenAPI document as `` `METHOD /path` `` (`{…}` parameters compared by place, the `` `/stop` `` shorthand after a full
route read as its sibling), and the model endpoint page every `/v1/` route, and neither may name one the document
lacks. The reason-codes page must list every word of the document's closed vocabularies whose words are all upper
case, except three that are states or classes and are listed with why (`RunState`, `SafetyClass`, `MaxClass`). With
`--fire <path>`, every command the program's help lists, at every depth, must be named on the command page as
`fire <command>` (`fire keys create\|list\|revoke` names three). This needs no Node toolchain, and builds nothing.
So the reason-codes page lists the ingest's refusals, the catalogue's, the disk plan's and the extra listener's,
and the command page names the default subcommands (`fire state show`, `fire share status`).

**D-F20-34 — The checklist page keeps its Today column** beside what the command prints, because a reader of the
page does not run the command; each row says what the command does with the item. The page has a section on the
command: its words, its options, and the history scan.

**D-F20-35 — The help says what is true.** The top-level help lists what this build does instead of "a placeholder
machine report"; `fire serve` is no longer "read-only"; the exit codes after the help are made from the exit-code
type itself (`ExitCode::ALL`, a few words each), and a test fails when a code is reached by its number but missing
from the list.

**D-F20-37 — The fuzz harness is a crate of its own, over the crates' public parsers.** `crates/fire-fuzz` (never
shipped) holds the harness and the targets, and `cargo xtask fuzz --budget <smoke|release>` runs it; `xtask` stays
light for the pipeline's package jobs, which build it on every run. A target calls the crate's own public function
where there is one (the knowledge base's archive, manifest and signature readers; the GGUF, safetensors and firmware
table readers; the release documents and key files; the service tools' answers; the documents a controller or the
helper is handed, through their types; the catalogue's query; a recipe as the knowledge base carries it), and the one
private parser, the local API's request head, is handed over by `fire-server`'s `fuzz` feature, which only
`fire-fuzz` turns on (a workspace build, which unifies features, compiles that one function into its `fire-server`
too; a release build of `fire` does not). Seeds are built in code, read from the repository's test fixtures, or made
from the checked-in JSON Schemas (each required field with a value of its type), plus any files under
`crates/fire-fuzz/corpus/<target>/`. The mutations are deterministic (a SplitMix64 generator of the crate's own):
bit flips, edge bytes, truncations, cut ranges, inserted bytes, a piece repeated up to 4096 times, 1 to 8 byte
integers set to edge values in either order, splices of two seeds, decimal numbers made huge or negative, swaps;
inputs are capped at 1 MiB. `smoke` is 3000 inputs a target from a fixed seed, inside `cargo test`; `release` is ten
minutes a target from the clock's seed, printed. A failing input of a release run is saved as
`crates/fire-fuzz/regressions/<target>/<hash>.bin`, and a test replays every saved input; a test never writes one
into the repository — it prints the input instead. *Reason:* the plan put each crate's targets behind its own
feature; reaching public functions from one crate changes no other crate but `fire-server`.

**D-F20-38 — The pairing checks in detail** (`crates/fire-types/tests/pairing.rs`, RC-11). PAIR-1 reads every
checked-in schema (`fire_types::schema::all()`): a document with no `machine_id` of its own must be in the test's
exemption table with one of six reasons — a document of the knowledge base or of a release; kept inside a run's
folder, whose run record names the machine; kept in the state root, whose install record names it (PAIR-5); an
answer of one machine's local API, whose `status` names it; a request sent to the machine; or a row shared
anonymously, which must not name it (F18). An exemption that names no document, or a document that has gained a
`machine_id`, fails too, so the table cannot go stale. PAIR-2 holds `active`, `attachment`, `install-record`,
`machine-profile`, `plan`, `run` and the served `Status` to `machine_id`. **Owed:** the benchmark record — which may
belong to no run — has no `machine_id` yet (`AR-F01-F20-1`); its exemption says so, and RC-11 passes with that one
named debt. PAIR-4: the OpenAPI document gains `x-fire-reserved: ["/fire/v1/peers"]` (`AR-F12-F20-1`), and
no path under it is routed. PAIR-6: every id type of `fire-types` is `<prefix>_<ULID>`, and a counter is refused.
PAIR-7: an attachment with a field this Fire does not know (a coordinator of another kind) is read and written back
with it. PAIR-3 and PAIR-5 stay F11's and F01's tests.

### 8.13 The pipeline's checks of dependencies and parsers

The first hardening review asked for these.

**D-F20-39 — Three more steps in the pipeline.**

| Step | Job | When | What it adds |
|---|---|---|---|
| `cargo-deny` over the desktop shell's own workspace (`apps/desktop`, with its own `apps/desktop/deny.toml`) | `rust` | every run | the root's licences, bans, sources and advisories policy, over the program the desktop package ships (F16), which until now only the notices read; under a minute, the binary being already downloaded |
| the pages' production packages against the npm registry's advisory database (`cargo xtask page-packages`, then the registry's bulk advisory endpoint) | `rust` | every run | every production package compiled into the setup view and the desktop shell's pages (`solid-js` and what it brings), as `pnpm-lock.yaml` resolves them for `apps/web` and `apps/desktop/ui` — the reader the notices use (D-F20-29), so no Node is needed — sent by name and version; any advisory fails the step and the registry's answer, which names the package, the version range and the advisory, is printed; seconds |
| the fuzz release budget, `cargo xtask fuzz --budget release --jobs <cores>` | `rust` | a push to `develop`, `stage` or `main`, and a run started by hand; never a pull request, which keeps the smoke budget inside `cargo test` | RC-13 for every release the pipeline publishes. Each target still runs ten minutes; `--jobs` runs as many at once as `nproc` counts, so on a runner with 16 cores or more all 16 targets run in one round. *This is RC-13's whole budget, not a shorter one:* D-F20-14's release budget is time — ten minutes a target — and every target runs its full ten minutes; they run side by side, so the runner's cores are shared among them (on a runner limited to eight cores, about half a core each) and the step takes ten minutes, not 160. The push run's `rust` job grows by about 13 minutes; its time limit goes from 45 to 90 minutes so that a runner with few cores (rounds of ten minutes each) still fits |

The pages' check reads the two pages' production packages and nothing else: `pnpm audit` has no way to look at
one project of the workspace, and over the whole workspace it reports the docs site's build tools, which are not
shipped. `cargo xtask page-packages` opens no connection; it prints the request's body, and fails when the lock names
no package of the pages, so that the check is never over nothing. A failing seed of the release budget is printed with its target and the run's seed, so that
`cargo xtask fuzz --target <name> --seed <seed> --budget release` walks the same inputs on any machine; the input
itself is not kept by the pipeline, and is saved under `crates/fire-fuzz/regressions/` by that run.

**D-F20-40 — The desktop workspace's policy, and what it leaves open.** `apps/desktop/deny.toml` is the
root's policy — the same allowed licences, the same bans, the same sources, advisories denied — with two lists of
its own, each entry named one by one with its reason:

- *Licences, not decided.* The crates under MPL-2.0 that the webview's HTML and CSS
  parsing and the folder lookup bring — `cssparser`, `cssparser-macros`, `dtoa-short`, `selectors`, `option-ext` —
  are per-crate exceptions marked as waiting for RC-P6. MPL-2.0 is a file-level copyleft: the crates are used
  unmodified and their source is public, but whether that is acceptable in a program Fire ships is a licence
  decision, and those are the maintainers' (D-F20-9). RC-P6 names it. A new MPL-2.0 crate fails the step until it is
  listed the same way.
- *Advisories the shell's framework brings and cannot drop.* Any advisory the desktop graph carries when the step
  lands — on the Linux webview's toolkit bindings, which the framework pins — is ignored by its id, with the crate,
  why it is accepted and what ends it (the framework moving on). A new advisory fails the step.

*Reason:* a check that fails on its first run on what is already known is turned off by the next person; a check
that lists what is known, one entry each, still stops the line on anything new.

- **A-F20-21** The `rust` job runs `cargo-deny` over `apps/desktop` with its own policy; each MPL-2.0 crate is an
  exception of its own that names RC-P6; `docs/releasing.md`'s RC-1, RC-13 and RC-P6 say what the pipeline does.
- **A-F20-22** `fire_fuzz::run_all` with four threads gives, target for target and in the order of
  `fire_fuzz::targets()`, the outcome one thread gives; a bad `--jobs` value prints the usage. `cargo xtask
  page-packages` names every production package of the pages and none of their build tools; the registry answers
  `{}` for today's packages and names the package of a version it lists an advisory for (tried by hand
  once).

## 9. The end-to-end suite, and what the pipeline covers

*Numbers.* D-F20-41 … D-F20-57, A-F20-23 … A-F20-37, Q-F20-12, Q-F20-13, the checks E2E-1 … E2E-12. This section
puts the docs on pull requests and, for what one Linux machine can do, builds F16's desktop app (the `desktop`
job).

### 9.1 What the suite starts from

Without this section, every test of Fire runs in one of three places: the Rust tests and the tests of the pages,
which drive the built `fire` against a stand-in engine and a stand-in operating system on Linux x86-64; a few steps
of the pipeline that run a cross-built `fire` in the job's own container; and runs by hand on a Windows machine, on
the processor. What no test does without it:

| Not done by a test without it | What it leaves unproven |
|---|---|
| open Fire's page in a real browser | the page Fire embeds, its content-security policy, the launch address and the session it opens, a click, the layout at a width, what an accessibility checker finds in the rendered page |
| compare the pages' recordings with what Fire answers today | a recording fits the contract's schema and is still not what the server sends for that flow |
| build or test the desktop app in the pipeline | `apps/desktop` compiles and its tests pass only where someone runs them by hand |
| build the docs site on a pull request | a page that breaks the site's build is found by the push that deploys it |
| lint the Windows-only and the Apple-only code in the pipeline | the pipeline's lint is Linux's; the Apple-only code is linted nowhere |
| install the `.deb` or the `.rpm` with a package tool | the packages' file lists are read back; no `apt` or `dnf` installs one |
| register a service with a real service manager | the service, an update's restart and its rollback run over a stand-in for the service manager |
| run a real engine | every figure of a pipeline run is the stand-in's |

### 9.2 The tiers

**D-F20-41 — One suite, four tiers; every check is in exactly one.** A check is placed by what it needs, and a
check that outgrows its tier moves down the table, never out of it.

| Tier | Runs | May use | Answers |
|---|---|---|---|
| **1 — every change** | in the pipeline's run of a pull request and of a push | one Linux x86-64 runner, containers on that runner's own container daemon, the stand-ins, no graphics processor; minutes | "does this change break what a person does with Fire, on the systems one Linux machine can stand in for?" |
| **2 — nightly** | in the pipeline once a night, and by hand | the same runner; real engines on the processor with small pinned models; a container restarted as a machine is; tens of minutes | "does the newest `develop` still set up, serve and undo real engines, and survive a restart?" |
| **3 — release candidate** | on real test machines, per release candidate, as they exist | a Windows machine with a graphics card, a Linux desktop with one, a Mac, ARM64 machines | everything a container cannot be: drivers, the system's prompt, a real restart, the desktop app's window, signing |
| **4 — a person** | by hand, recorded in the notes beside the recordings | a person | what a screen reader says; whether someone who has not seen Fire completes a setup |

| Id | Tier | Check | Where | Decision |
|---|---|---|---|---|
| E2E-1 | 1 | the desktop app: `shell-core`'s tests and lints, the shell's pages' tests, the program linted, tested and linked on Linux | job `desktop` | D-F20-42 |
| E2E-2 | 1 | the docs: the site built, and RC-6's reading of the Markdown, on every pull request | job `docs`; a step of job `rust` | D-F20-43 |
| E2E-3 | 1 | the lints for one Windows and one Apple target | job `targets` | D-F20-44 |
| E2E-4 | 1 | the browser suite: every clause of the two exit demos, at two widths, with an accessibility scan | job `e2e` | D-F20-45 … D-F20-48 |
| E2E-5 | 1 | the recording-drift gate | job `e2e` | D-F20-49 |
| E2E-6 | 1 | the `.deb` installed by `apt` and the `.rpm` by `dnf`, in five distributions | job `targets` | D-F20-50 |
| E2E-7 | 2 | a real service manager: the system and the per-user service, an update committed and one rolled back | `nightly.yml`, job `service-manager` | D-F20-51 |
| E2E-8 | 2 | the M8 Linux demo's machine phases, a container restart standing in for the machine's | `nightly.yml` | D-F20-51 |
| E2E-9 | 2 | real engines on the processor: setup, serve, each model type, undo | `nightly.yml` | D-F20-52 |
| E2E-10 | 2 | *named, not built yet:* the ARM64 `fire` under emulation; a real container runtime for one `container` step | — | — |
| E2E-11 | 3 | the release candidate's list (§9.9) | test machines | — |
| E2E-12 | 4 | the passes by a person (§9.9) | a person | — |

*Reason:* "is there an end-to-end suite" has to have one answer that names what is covered and what is not. A
single list with tiers gives it, and gives a new check its place without a new argument about what the pipeline
is for.

### 9.3 The pipeline's cheap coverage

**D-F20-42 — The `desktop` job.** A job of `ci.yml`, on every run, with the toolchain of the `rust` job and the
Node and pnpm of the `web` job:

| Step | What | Needs |
|---|---|---|
| `shell-core` | `cargo fmt --check`, `cargo clippy -p shell-core --all-targets -- -D warnings` and `cargo test -p shell-core`, in `apps/desktop` with its own lock | nothing of the system |
| the shell's pages | `typecheck`, `test` and `build` of `apps/desktop/ui` | Node |
| the program | the development packages of GTK 3, WebKitGTK 4.1, libsoup 3 and the tray library, from the runner's own distribution; then `cargo clippy --workspace --all-targets -- -D warnings` and `cargo test --workspace`, which compiles and links `ever-fire-desktop` against them | the pages built (the program embeds them) |
| the release build | on a push and on a run started by hand: `cargo build --release -p ever-fire-desktop`; its file type, its SHA-256 and the newest glibc symbol it asks for are printed | the same |

What this is not: F16's D-F16-20 asks for the program built at the glibc floor in a container of the floor's
distribution, for Linux ARM64, and for Windows with LLVM MinGW. Those stay F16's; this job builds on the
runner's distribution, so the glibc it prints is information, not a gate. Nothing is bundled or published.
*Reason:* the tests and the lints are what a change breaks; they cost minutes once the libraries are there. The
four-target build is a release's question, and F16's.

**D-F20-43 — The docs on every pull request.** Two checks, because each sees what the other cannot:

- `cargo xtask release-check --only RC-6 --fire <the debug fire the tests built>`, a step of the `rust` job. It
  reads the Markdown: every link and anchor between pages, the two API pages against the OpenAPI document, the
  reason-codes page against the vocabularies, the command page against the program's own command tree. It names
  a file and a line and needs no Node. `--only <id>[,<id>…]` is new: the command prints and judges only the
  items named, and refuses an id it does not know; without it nothing changes (D-F20-11).
- a job `docs`: `pnpm --filter ever-fire-docs build` on the pinned Node. It is the build the docs image runs, so
  a page that breaks it — a sidebar entry without a file, Markdown the site cannot compile, a link the site's
  own check refuses — fails on the pull request and not on the push that deploys.

Both run on every pull request whatever it touches: a change to a command or to the OpenAPI document breaks a
docs page without touching `docs/`. A push that touches only the docs still starts the docs image's own workflow
and not `ci` (Q-F20-4's default stands for pushes).

**D-F20-44 — Lints for one Windows and one Apple target.** In the `targets` job, after the six builds, where the
two cross toolchains already are: `cargo clippy --workspace --all-targets --keep-going -- -D warnings` for
`x86_64-pc-windows-gnullvm` (with the compiler and archiver names its build step uses) and for
`aarch64-apple-darwin` (through the same driver its build step uses). `--keep-going` so that one run lists every
crate's findings. One target per operating system: the code differs by system. The processor-specific branches
are few and are linted by the Linux x86-64 run and the Apple ARM64 one; Linux ARM64 has none of its own that those
two miss today, and gains a third run when it does. *Reason:* without them, `#[cfg(windows)]` code is linted only on
a developer's Windows machine, and `#[cfg(target_os = "macos")]` code nowhere.

### 9.4 The browser suite

**D-F20-45 — The tool, its package and its pins.** The suite is a workspace package of its own, `apps/e2e`
(`ever-fire-e2e`): Playwright's test runner and the axe accessibility engine, both as exact versions, both
development dependencies. It is never shipped, never compiled into a page, and so is in neither the notices nor
the pages' advisory check (D-F20-29, D-F20-39). The browser is the headless shell of Chromium that the pinned
Playwright names in its own `browsers.json`:

| Pin | Value | Where |
|---|---|---|
| `@playwright/test` | 1.65.1, exact | `apps/e2e/package.json`, `pnpm-lock.yaml` |
| `@axe-core/playwright` | 4.14.0, exact | the same |
| the browser | Chrome Headless Shell 159.0.8154.6, Playwright's revision 1255, Linux x86-64 | `ci.yml` (`CHROMIUM_VERSION`, `CHROMIUM_REVISION`) |
| the browser's archive | SHA-256 `77a6442fd3c8acd3bef9e1067fc26f5ef464277d22f0e8cb58dc3e4077a3e458` (125.7 MB) | `ci.yml` (`CHROMIUM_SHA256`) |

In the pipeline the archive is fetched with `curl`, verified before it is unpacked, and placed where Playwright
looks for that revision; Playwright's own downloader is turned off there. A step first compares the two
`CHROMIUM_` values with the `browsers.json` of the installed package and fails, saying which three values move
together, when a bump changed one and not the others. The browser's system libraries come from the runner's own
distribution through the tool's own list. On a contributor's machine `pnpm --filter ever-fire-e2e browser` uses
Playwright's downloader (the version is the package's; the digest is the pipeline's check). In both places the
browser goes into `apps/e2e/.browsers`, which Git ignores — never into a person's profile.
*Reason:* the same rule as Node, pnpm and the cross toolchains (D-F17-5): a tool the gate downloads is named by
version and by digest, and a bump is one visible commit.

**D-F20-46 — What the suite drives.** The page under test is the one `fire` embeds and serves, opened by the
launch address — not the development server's page. Each worker starts its own machine, in a scratch folder under
`apps/e2e/.state` (ignored) or the runner's temporary folder:

1. the recorder's fixture of F12's path test (`the_recorders_fixture`, with the elevated variant and the
   generating stand-in engine), started through `cargo test` and waited for by its `FIXTURE` line: a new state
   root, the development release and its key, the artifacts, the recorded machine and another one, and the
   stand-in's folder;
2. `fire serve --port 0 --json` with the arguments that line gives, waited for by the line it prints once it
   listens;
3. `fire open --no-browser --json`, whose `address` the browser is sent to.

What stands in is what stands in on the exit demos (F13 D-F13-54, F14 D-F14-24): the stand-in engine, the
stand-in's folder for the administrator's prompt and the restart, a recorded profile swapped in for a hardware
change. The server is stopped as a person stops it where `fire` has a command for it, and otherwise by ending the
process the fixture itself started. The launch address and the session it opens belong to a scratch root that is
removed with the worker; they are never written to the log, and a kept trace of a failed test holds them only as
dead values.

**D-F20-47 — The journeys: every clause of the two exit demos.** One journey per width, each on a machine of its
own, its steps in order and serial (a later step needs what an earlier one set up):

| Clause | Step of the journey |
|---|---|
| *F13 §9* chooses a brain | the page opens on a new root; the knowledge base is synced from the page; "Plan with no brain" stores the choice |
| reads the machine card | the quick look; "Measure this machine"; the recorded profile's class is shown |
| picks an intent | an intent is chosen; the ranked list and what was kept out, with its code |
| replaces the recommended model and sees the estimate change | another model of the list is chosen; the plan's estimate is another figure |
| approves a plan that holds a step needing an administrator | "Plan again with this permission"; the consent; the confirmation with its totals; the stand-in's prompt; `WAITING_REBOOT`; "Restart now" (confirmed); "Carry on"; `DONE` |
| watches the benchmark and tuning charts | step 8 for the `DONE` run: the measured figures beside the plan's, what has no figure with its reason, the tuning's outcome |
| copies a working test command from the endpoint card | the address and the command are shown; "Make a key"; "Copy the command" puts the command on the clipboard; that command, run by the test with the key, is answered with a completion |
| after the hardware changes, is offered a new plan | the server started again with the other recorded profile; the page says `PROFILE_CHANGED` and "Plan again for this machine" plans for the other class |
| *A-F14-17* every page shows its documents | each of the nine dashboard pages, from the page's own buttons, shows what its documents hold |
| … and its live events | a change made by an act below is drawn without a reload |
| a service stopped and started | Services: Stop (confirmed), Start, the last lines of its log |
| a model unloaded and loaded | Models: Unload (confirmed), Load |
| a key made and revoked | Connect: a named key made, then revoked (confirmed) |
| a benchmark run | not offered by any Fire yet (F14 D-F14-35): the test holds the page to saying so, and fails the day a route is served and the page still says it |
| a setting changed and changed back | access without a key on and off; the update mode changed and back |
| sharing turned off and on | Settings, Sharing: off, then on (confirmed) |
| an update checked | Settings, Fire: "Check now"; Fire's own sentence and code |
| usable at 1470 × 695 and at 320 pixels | the whole journey runs once at each width; at every step and page there is no sideways scroll |

Not in the suite, and where they are instead: the page in F16's window (tier 3); the graphics-processor page live
on a card (tier 3); "a person who has not seen Fire" and the screen-reader passes (tier 4).

**D-F20-48 — Rules of the suite.**

- *A test waits for an event, never for a length of time.* It waits for an element, a text, a response of the
  server or a line of a process; every time limit is the bound of such a wait. No test, fixture or helper calls a
  fixed wait; a test of the suite reads its own sources and fails on one.
- *Accessibility.* At every step and page, at both widths, the rendered page is scanned by axe for the rules of
  WCAG 2.0, 2.1 and 2.2 at levels A and AA, and no violation is allowed. A rule is never turned off for the
  suite. An element may be left out only by an entry of one list, `apps/e2e/src/a11y-known.ts`, that names the
  element, the rule, why, and the task that removes the entry; the list starts with what the first run finds and
  is meant to end empty.
- *No retries.* A test that passes on its second try is a failure the first try showed.
- *What a failure leaves.* The trace, a screenshot and the page's snapshot of each failed test are kept under
  `apps/e2e/test-results`; in the pipeline the failed tests' snapshots and errors are also printed into the log,
  because the pipeline's runner keeps no file once a run ends. Beside each snapshot goes Fire's
  side (D-F20-56).
- *Nothing of the machine.* The suite writes only under `apps/e2e` and the runner's temporary folder, starts only
  the processes above, and ends them by the handles it holds.

**D-F20-56 — A failed test leaves Fire's side beside the page's snapshot.** The snapshot says what the person
saw, and nothing of whether Fire had moved on: a journey that stalled at 1470 pixels on "Step 7: Setting up" for
twelve minutes, while the same step passed at 320 pixels in the same run, could not
be told apart from a page that missed an event or a run that stalled. So after a failed
test of the journey the machine writes `fire-side.md` beside the snapshot, and the pipeline prints it with it: the
status as `GET /fire/v1/status` gives it, the setup's run (`GET /fire/v1/runs/{run_id}`) and its newest 25
journal records, and the server's last 60 lines of output — each line cut at 600 characters, each question bounded
at ten seconds, since the server may be what stalled. Every credential is taken out before it is written, as
Fire's own redactor takes it out (spec F01, D-F01-53): its five token prefixes followed by key characters,
every `Bearer` value, and the admin token itself, which is read only to ask (`apps/e2e/src/fire-side.ts`).
*Reason:* a red that cannot be read twice is a red nobody can fix.

### 9.5 The recording-drift gate

**D-F20-49 — The recordings are recorded again on every change and compared in a normal form.** The nine sets
that are flows of `apps/web/scripts/flows.ts` — the five of a whole setup and `dash-served`, `dash-settings`,
`dash-usage`, `dash-refusals` — are recorded again by the pages' own recorder (`record-fixtures.ts`, which gains
`--out <folder>` so that it writes somewhere other than the committed sets), against the same fixture, through
the same forwarder, on the roots and in the order the sets' notes give. Each pause of a flow is answered by the
gate as its note says a person answered it: the stand-in's `prompt` file, `fire state hold` on the root, the
other recorded profile copied over the first.

The committed sets were recorded on Windows and the pipeline is Linux, at another time, with other ids; bytes
cannot be compared. Both sides are reduced to a **normal form**, and the normal forms must be equal:

| Part | Normal form |
|---|---|
| the exchanges | in order: name, method, path, status, content type — in the path an id is replaced by its kind and the order it first appeared in (`run_#1`), and a moment by `<time>` |
| a JSON body | its *outline* — every pointer with the JSON types found there, array positions as `*` — and, at each pointer, the set of the contract's words found there: codes in upper case and words in lower case |
| the stream | the event names that occurred; each event's outline by name; for each run, its states in order |

What depends on the machine that recorded — the quick look at the real hardware, an operating system's name, a
command for its shell — is listed once in `apps/e2e/drift/machine-dependent.json`, each entry with the set, the
exchange, the pointer and the reason; an entry removes that pointer from both sides, and an entry that removes
nothing fails the gate. A difference is printed as set, exchange and pointer, with the sentence "record the set
again (apps/web/fixtures/README.md)". *Not compared, and why:* `edge-*` and `beta-empty` (states of other
builds and roots, recorded by resource and not by flow), `dash-stream` (one stream's whole lifetime, fifteen
minutes). *Reason:* the replay tests are only as true as the recordings; A-F13-4 holds a recording to the schema,
and a field the server stopped sending, a status that changed or an event that no longer comes still fits a
schema.

**D-F20-54 — What a recording holds of the instant it was made is not compared, and what was left to the
machine's load is no longer left to it** (from the first recordings the gate made). Two recordings of
one flow, minutes apart on one machine, did not have the same normal form as D-F20-49 words it: forty places
differed, and a few more on each of the next runs. Each is one of five things:

| What differed | Why | What is done |
|---|---|---|
| the body of an answer `202` | the contract's own words for it are "the record as it is stored now", while the work goes on: which state the run had reached and which members it had gained is the instant's | its line is compared — name, method, path, status, content type — and its body is not outlined; the documents the flow reads once the work has ended are |
| `status` and `services` on the stream | each carries a whole document as it stood when Fire next looked: two changes may be one event, and a change undone within a short flow may be none | not part of a flow's normal form; the documents are compared where the flow reads them |
| `sample` on the stream | sent by the clock, every ten seconds: whether one falls into a flow is the clock's doing, and a sample of a machine too busy to be read holds no reading | not part of a flow's normal form; `dash-stream` is the set that records samples |
| the benchmark's figure for generation | the stand-in engine answered three tokens at once, and whether they reached the client within one millisecond (`TOO_SHORT`) or not (a figure) was the machine's load that millisecond | every root that carries a run out is recorded with the stand-in generating (`FIRE_RECORD_GENERATES=1`), which always has a time to measure |
| what Fire measures of the machine it runs on | the quick look at its hardware, with the warnings the look itself gives, and the class of that look, whose tier follows the memory free at that moment; the readings taken while an engine instance loaded, which hold the processor's only when the load took long enough; the readings a telemetry series holds, none on a machine too busy to be read; the series of a graphics adapter, which the flow asks once for each adapter the machine has; how the operating system confines an engine instance and a recipe's step — an integrity level on Windows, Landlock on Linux; and, in every set that carries a run out, whether the benchmark's requirement held (mains power, the other programs at 20% of the processor or less), which is the recording runner's own load — recordings of one flow measured 99.9%, 18.75% and 52% — with what follows from it (D-F20-57) | the entries of `machine-dependent.json`, each with its reason; the endpoint's example command, written for the shell of the machine that recorded, is one more; what follows from the requirement is taken out only where the two recordings measured different outcomes (D-F20-57) |

The list `machine-dependent.json`: an entry's `set` is a set's name or `*`; its `exchange` is an
exchange's name, in which `*` stands for any run of characters, or `stream:<event>` for the events of that name;
its `pointer` is taken out with everything below it, and the empty pointer is the whole body. An entry with
`itself` in place of a pointer says that the exchange is itself the machine's — asked only where the machine has
the hardware — and takes it out of both sides whole; it is not held to taking something out, since a set
recorded on a machine without that hardware holds no such exchange. Nor is an entry with `requirement`, which
names what follows from whether the benchmark's requirement held and takes it out only where the two recordings
measured different outcomes (D-F20-57). The command is `gate.ts` and the judgement
`judge.ts`: a command file runs whenever it is loaded and is imported by nothing, so that no check of "is this
the program that was started" can make the gate compare nothing and pass. The sets are recorded by `apps/e2e/drift/record.ts`, which
starts each root's pair as the set's note says and answers each pause; `pnpm --filter ever-fire-e2e record --out
../web/fixtures` records the committed sets themselves again, keeping their notes. *Reason:* a gate that fails
one run in three for nothing is merged around, and then holds nothing; what it leaves out is named here, with
where each thing is held instead.

**D-F20-57 — What follows from whether the benchmark's requirement held is taken out only where two recordings
measured different outcomes**. The benchmark's requirement — the machine
on mains power, its other programs at 20% of the processor or less — is judged in every set that carries a run
out, not only in `setup-rerun`, and the runner's load decides it. The committed sets were recorded where it was
not met; a runner quiet for that half second records `held`. The gate then named 21 places in `setup-elevated` and
`setup-undo` in one run, and 65 in those and the four dashboard sets in another, on changes that touched none of it, while the runs before and after them, on busier
runners, passed. Every place follows from the outcome:

| What follows | Where the requirement was not met | Where it held |
|---|---|---|
| the benchmark's record, on its own, among the benchmarks and in the capabilities' measured record (`require/held`), and the journal's note of it (`require_held`) | `not_met` | `held` |
| the calibration's judgement, in the journal (`speed`, `working_set`, `buffers`) | `REQUIREMENT_NOT_HELD` | what it judged |
| the calibration's document, `GET /fire/v1/machine/calibration` | `404` | `200` and the document |
| the tuning's base value, in the journal and in the tuning | `null`, and not sent | a figure |
| why the record is not shared, in the sharing preview (`/not_shared/*/code`) | `REQUIREMENT_NOT_HELD` | the next reason: `DEVELOPMENT_TRUST`, since the recorder's release is a development build |

The *outcome* of a recording is the set of values of `held` in the `require` members of its answers. An entry of
`machine-dependent.json` with `requirement` names one of these places: it takes its pointer — or, with `itself`,
the exchange — out of both sides only where both recordings have an outcome and the outcomes differ, and takes
nothing out where they are the same. A flow recorded on a runner as busy as the one the committed set was made on
is therefore compared whole, the requirement's words and the calibration's status included; and a recording that
holds no outcome where the other holds one is compared whole too, since a benchmark record that stopped saying
whether its requirement held is drift. Such an entry is not held to taking something out — whether two recordings
measured different outcomes is the runners' doing — and the gate's own tests hold each one to being needed
instead (A-F20-37). These entries replace the ones that named `setup-rerun` alone, and `sometimes` with them.
*Not chosen:* a recording made deterministic. The recorder's release without the load requirement, as the path
test's own tuning tests have it, would hold the requirement everywhere, and the calibration and the tuning would
then measure the runner: figures this gate compares no better. A requirement no machine meets would serve a release
unlike any Fire is given. Either needs the seven sets recorded again. *Reason:* a gate that fails on unrelated
changes is merged around (D-F20-54); one that always left these places out would no longer see the sharing
preview's codes or the calibration's status change.

### 9.6 Packages and services

**D-F20-50 — The packages are installed by the distributions' own tools.** In the `targets` job, after the `.deb`
and `.rpm` are built, `scripts/e2e/package-install.sh` runs each x86-64 package in a container of each
distribution, the image named by digest:

| Distribution | Tool | Image |
|---|---|---|
| Ubuntu 22.04 (the glibc floor's) | `apt` | `ubuntu@sha256:9abcaffc92a5279fff3a6a41635c0800ea33e528425fb389658806476e7defde` |
| Ubuntu 24.04 | `apt` | `ubuntu@sha256:73b999393d07f2bf65a40373778a44dc9a6d54ad7718d29247d8ff9413c4d6a8` |
| Debian 12 | `apt` | `debian@sha256:268fb24c39bca92d326dd83ea3abebe4a3f7751c804ffef23bb6d857dd343ff8` |
| Fedora 45 | `dnf` | `fedora@sha256:a7d72ba2745b100a3351087472e5ee7b2450af7cf331e7673007e3817612839c` |
| Rocky Linux 9 | `dnf` | `rockylinux@sha256:03303863808e9cd79f0c58c833db3e5f9cde9f2abe16804a267b05dc54af86e4` |

In each: the package installed from the local file by the tool (dependencies resolved by it, no network package
of ours); the tool's database names `ever-fire` at the release's version; every file of D-F17-32 is at its place
with its mode; `fire --version`, `fire version --json`, `fire probe --json`, `fire state init` and `fire state
--json` on a root of the test's; the install manifest says `method: package`, so `fire update` changes nothing
and says who owns the files (D-F17-29); the package removed, then purged where the tool has the word: no file of
the package is left, and the state root the test made is left, since no package script touches a person's data.
The package and the script go into the container as files — nothing is mounted — so the step works on any
container daemon the runner reaches. A distribution whose C library is older than the floor of D-F17-2 must be
refused by the package tool or run the program; which of the two holds for Rocky Linux 9 is recorded in §9.11 (it
runs), and the page of supported platforms says it.

**D-F20-51 — A real service manager, in a container whose first process is systemd.** An image built in the job
from the Ubuntu 24.04 image above with systemd, D-Bus and polkit, started privileged with its own control-group
namespace; `scripts/e2e/systemd/` holds the image's file, the script outside and the script inside. Before systemd
starts, the container's entry gives the container a boot identity of its own (a new value over the kernel's,
which a container shares with its host), so that a restart of the container is a new boot to Fire as a machine's
restart is.

Tier 1, in the `targets` job, with the release it built and two more built for it (as the step of A-F17-28
builds B and C):

| Scenario | Held to |
|---|---|
| the system service | `fire install --scope system` from the `.deb`'s files registers and starts the unit; systemd says it is active and Fire answers on its port; stopped and started by `fire service` and by `systemctl`; after a container restart it is up again by itself; uninstalled, the unit is gone |
| the per-user service | for an account made in the container, with a session of its own: `install.sh` registers the user unit; started, stopped, started; uninstalled |
| an update committed | with the service running release A, `fire update` to B: the program is B, the service runs B, the update's history says committed |
| an update rolled back | an update to a release whose program passes the preflight and cannot serve: the health check fails, the program and the service are A's again, the history says rolled back |

Tier 2, in `nightly.yml`: `scripts/demo-m8-linux.sh before-reboot` in such a container with the source tree and
a toolchain, the container restarted where the script restarts the machine, and `after-reboot` run at the new
boot by the unit the script wrote; the transcript printed. It builds two releases and the fake controller inside
the container, which is why it is nightly.

*What is built* (job `demo` of `nightly.yml`, `scripts/e2e/systemd/demo.sh` and `Dockerfile.build`): the image of the
scenarios with a C compiler, Git and `ip` added from the distribution; the job's own Rust toolchain — the version
`rust-toolchain.toml` names, already on the runner — copied in and put on the default path, where the unit that
runs `after-reboot` finds it too; the checkout copied in with its history and without its build output. The
container is seen to stop after the demo's `systemctl reboot`, started again — a new boot, which the step checks
— and the unit's run waited for with a bound; the transcript is printed whole and held to the demo's own
`M8 Linux demo (after-reboot): OK`.

systemd cannot restart a machine from inside a container and ends instead, so the step starts the container again,
on a new boot identity. The demo then expects the run `DONE` by the service, metrics and the telemetry cursor, a key
and the endpoint answering with the pinned key, the update to B, the detach, the uninstall, and a dependency graph
with nothing of the controller in it.

If a runner cannot start a container whose first process is systemd, the scenarios do not move to a stand-in:
the script inside is written to run on any machine with systemd, the step is turned into one that says what the
runner refused, and the scenarios wait for a virtual machine (Q-F20-11).

*Where the scenarios run.* The pipeline's runner does start such a container (a probe, §9.11), so nothing waits for
a virtual machine. And the four scenarios do not fit tier
1: the update committed needs a second release build and the update rolled back a third — a program of its own
version, behind a wrapper that refuses `serve`, since an update's preflight runs the staged program and holds it
to its version — while tier 1's budget was used up by the browser suite (D-F20-53, §9.11). So **the four
scenarios are tier 2**: the job `service-manager` of `nightly.yml` builds the three releases for the runner's own target
and runs `scripts/e2e/systemd/run.sh`; E2E-7 is a check of `nightly.yml`, not of the `targets` job. The order
there is: the system service; the container restarted, which is another boot by the container's own boot
identity, and the service up again by itself; the update committed; the update rolled back; the uninstall; the
per-user service. The M8 Linux demo's machine phases (E2E-8) are a further job of the same file.

*What the scenarios hold to:*

- The job is not named `services`: a runner may read a job of that name as the job's service containers.
- The update and the rollback go through the server's routes, not through `fire update --from`. From the command line
  the preflight is the whole check and the person starts the service again (D-F17-58); the probation that restarts
  the unit, holds the new program to serving and rolls back is the server's (D-F17-41, D-F17-64). The unit is given
  `--update-source` and `--update-keys` (D-F17-76) by a drop-in of the test's.
- A release offered by the server's check is applied with `POST /fire/v1/update/apply` and held, once the history has
  its line, to `committed` with the service answering as the new release from a new process, or to `rolled_back` with
  the release before serving again.
- A command states `Content-Length: 0` when it has no body, since the server refuses one without a length
  (`LENGTH_REQUIRED`, F12 D-F12-56), and each answer is held to its status.
- The watchdog runs from `update/previous/<from>/` and serves the manifest the swap keeps with the release before; on
  a root of the whole machine it refuses to guess one (D-F17-77). It writes `rolled_back` under the lock it puts the
  previous release back with, before that release starts (D-F17-78).
- The scenario prints, on success too, what the watchdog said and when each outcome landed.

### 9.7 Real engines, nightly

**D-F20-52 — `nightly.yml`: real engines on the processor.** A workflow of its own, started by a schedule and
by hand, never by a pull request. It builds `fire` from `develop`, compiles a knowledge-base release trusted for
development from the knowledge base's `develop` with one addition — a catalogue of **test models** that the
public catalogue never carries — and on the runner's processor does what a person does:

| Step | Held to |
|---|---|
| `fire setup` for a text model | the engine's real archive downloaded and verified by its pin, the model downloaded and verified, the engine started, the benchmark measured, `DONE` |
| `fire serve`, a completion and an embedding by `curl` with a key | an answer of the right shape from the real engine; a figure above zero |
| a transcription by `curl` | the same, once the knowledge base has a speech engine for Linux |
| `fire undo --all --models` | the root is what `fire state init` made |

The test models are small and pinned by digest in the knowledge base's test catalogue, never in Fire's code
(AGENTS.md rule 2): a text model under 100 MB, a small embedding model, the smallest speech model. Downloads are
kept between nights in a cache keyed by digest, where the runner has one. *The first step*:
the workflow, its script `scripts/e2e/real-engines.sh` and the text and embedding legs as far as the knowledge
base's `develop` serves them on Linux; what it finds missing there is asked of the knowledge base (`KR-F20-3`), not
worked around in Fire. *Scheduling:* once a night by the workflow's schedule, and by hand.

**D-F20-55 — The job `engines`, over the knowledge base's test build** (the knowledge base's answer to
`KR-F20-3` is its spec K16). It makes D-F20-52 concrete, and changes two of its words: the driver is a
program of the suite's own (`apps/e2e/nightly/real-engines.ts`, waits bounded as D-F20-48 has them) and not a
shell script, and the three legs run as one setup, since one plan sets up the three slots.

| Step | What | Held to |
|---|---|---|
| the knowledge base | its `develop` checked out beside Fire's tree, read with the job's own token (`FIRE_KB_READ_TOKEN` when one is set); its tool built; `kb compile --test --channel edge`, a key made for the night and thrown away, `kb sign --role dev`, `kb verify --allow-test` | the test build verifies; it is a release trusted for development, which no released Fire trusts |
| a new root | `fire state init`; `fire kb sync --kb-source <the build> --kb-keys <the night's key> --channel edge` | the sync succeeds |
| the plan | `fire plan --intent fastest --workload chat --slots text,embeddings,stt --brain none --device cpu`, with the full probe, which measures the memory bandwidth a processor's estimate needs | every slot is decided, and each by a test entry (`model.test-…`): until Fire can name the model of each slot (K16's `R-K16-1`) the ranking chooses, and a plan that chose a catalogue model would download hundreds of megabytes more — the step stops there and says so, before anything is downloaded |
| the system's libraries | `libstdc++6` and `libgomp1` from the runner's distribution, which the speech engine's Linux build loads (K16, D-K16-15; `R-K16-2` for the fact that will say so) | installed |
| the setup | `fire setup` with the plan's arguments, `--yes`, `--headless` and the consents the plan's review lists | exit code 0; the run `DONE` |
| the endpoint | `fire serve`; a key made; for each model the status names, the request of its slot: a chat completion, an embedding, a transcription of the knowledge base's three-second recording (`bench/clips/speech-en-3s.wav`) | each answered `200`, in its route's shape: a choice with text or an ending, a vector of numbers, a text that is not empty |
| the run's logs (`R-K16-4`) | for each recipe variant the run's journal carried out, one document of the knowledge base's `run-log.schema.json` (`ever-fire/run@1`): the recipe, the variant, the class, the system, the day, the outcome, Fire's version, the release, each step with its result and time; printed into the log, one per line after `KB-RUN-LOG `, and kept under the work folder | one document per variant; the knowledge base takes them from the log into `results/runs/`, where its gate cell `c6-linux` cites them as `run:<run_id>` |
| the undo | the server stopped as a person stops it; `fire undo --all --models` | the store holds no file and no engine folder is left |

*What it cannot do yet*, each with where it is asked: name each slot's model (`R-K16-1`); say whether a benchmark
whose requirement did not hold can end a setup `DONE` (`R-K16-3`) — the first run shows what Fire does on a
shared runner; keep the logs anywhere but the run's log (§9.12). *Reason:* it is the first time Fire
sets up, serves and undoes a real engine anywhere but a person's own machine, and the first evidence the
knowledge base has for its Linux processor variants.

*What the job's runs settled:*

- **Cores of one kind.** The serve recipes bind their parameter `threads` to the fact `cpu.cores.performance`. On an
  x86-64 server without cores of two kinds Linux has no per-core capacity files, so the probe counts every core as a
  performance core there. Without that fact the plan is refused in all slots (`PARAM_UNRESOLVED`,
  `fact_not_reported`). The job prints the probe's processor and the facts the serve recipes read before it plans.
- **Links in an archive.** A Linux archive of an engine can hold chains of symbolic links such as
  `libggml-base.so -> libggml-base.so.0 -> libggml-base.so.0.29.0`. F04's D-F04-185 lists a link as a link with its
  text, and the program check accepts it only as a name of a listed file beside it. On Windows a link is unpacked as
  a hard link, so only a Linux run shows a fault here.
- **When a setup stops,** the job prints the failed action's records whole, the engines' folders and each archive's
  listing.
- **What the run logs are evidence for.** The knowledge base takes the run logs byte for byte, and the variants of
  its catalogue that they carried out cite them as verified on `c6-linux`. `verify#text` is the test build's stand-in
  and cites nothing: the catalogue's own text proof, whose question has a known answer, stays derived. A leg that runs
  one catalogue model's text proof on this processor would close that; the job runs test models only, so that leg is
  not built.

A-F20-34 holds for the three model types the knowledge base serves on Linux.

### 9.8 The budget

**D-F20-53 — Tier 1 is bounded.** Each addition
states its measured time in §9.11 when it lands; together they may add no more than about 30 minutes, and a check
that does not fit is moved to tier 2 with its reason. A step that downloads says how much, and downloads once.
*Reason:* the pipeline's queue is shared, and a gate nobody waits for is merged around.

### 9.9 What stays unproven

*Tier 3, on test machines, per release candidate:* Windows 11 x64 with an NVIDIA card — the shipped
`*-pc-windows-gnullvm` programs, `install.ps1`, the scheduled task and the service, the system's prompt and a
restart, CUDA and Vulkan, the desktop app through its web view's own driver; a Linux desktop with a graphics
card — drivers, the polkit prompt, the tray; macOS on ARM64 — launchd, Metal, signing with the code-signing certificate; ARM64 at run time.

*Tier 4, a person:* the screen-reader and keyboard passes of F13 §9.4; "a person who has
not seen Fire" (Q-F12-16).

*Inside tier 1, by construction:* everything is the stand-in's — no driver, no real prompt, no real restart, no
figure that means anything; one browser engine, headless; Linux only.

### 9.10 Acceptance criteria

- **A-F20-23** (D-F20-41) Every check of E2E-1 … E2E-9 names its job or workflow, and `docs/building.md` lists
  the tiers with what each covers and does not.
- **A-F20-24** (D-F20-42) The `desktop` job runs `shell-core`'s tests and lints, the pages' tests, and the
  program's lints and tests against the system's libraries; a failing test of `apps/desktop` fails the run.
- **A-F20-25** (D-F20-43) `release-check --only RC-6` prints one line, for RC-6, and exits by it alone;
  `--only RC-99` is a usage error; a broken link in a fixture checkout fails it. A pull request whose page breaks
  the site's build fails the `docs` job.
- **A-F20-26** (D-F20-44) The two cross lints run with `-D warnings` and are green on `develop`.
- **A-F20-27** (D-F20-45) The pipeline refuses a browser archive whose digest is not the pinned one, and refuses
  to run when the package's `browsers.json` and the workflow's pins disagree.
- **A-F20-28** (D-F20-46, D-F20-47) Each clause of the table of D-F20-47 is a named step of the journey, and the
  journey passes at both widths against Fire's own page.
- **A-F20-29** (D-F20-48) No source of the suite holds a fixed wait (a test reads them); every step is scanned
  and has no violation outside the named list; the suite runs with no retry.
- **A-F20-30** (D-F20-49) The gate passes on `develop`; with one field removed from a committed body, with one
  status changed in a committed `recording.json`, and with a `machine-dependent.json` entry that matches nothing,
  it fails and names the place (the gate's own tests, on copies).
- **A-F20-37** (D-F20-57) Every committed set that carries a run out, copied with its benchmark's requirement held
  where it was not met and with everything that follows from it, has the normal form of the committed set; without
  any one entry marked `requirement` it does not. With the outcomes the same, a sharing preview's code or the
  calibration's status changed is named; in a copy whose outcome differs, a field removed elsewhere is still named,
  and so is a `require` that no longer says whether it held (the gate's own tests, on copies).
- **A-F20-31** (D-F20-50) The five containers install, run, remove and purge the package; a package with a file
  missing from D-F17-32's list fails the step.
- **A-F20-32** (D-F20-51) The four scenarios pass in a container whose first process is systemd — or the spec
  records what the runner refused and the scenarios are a script for a machine.
- **A-F20-33** (D-F20-51) The nightly run prints the M8 Linux demo's `OK` for `before-reboot` and `after-reboot`
  across a container restart.
- **A-F20-34** (D-F20-52) Started by hand, `nightly.yml` sets up, serves, asks and undoes a real engine on the
  runner's processor for each model type the knowledge base serves on Linux, and says by name which it skipped.
- **A-F20-35** (D-F20-53) §9.11 states the measured time of every tier-1 addition.
- **A-F20-36** (D-F20-56) Fire's side of a failed test holds the status, the setup's run, the newest journal
  records and the server's last lines, bounded, and no credential of Fire's shape, no `Bearer` value and not the
  admin token; with no server, or one that does not answer, it says so (`apps/e2e/src/fire-side.test.ts`).

### 9.11 What is built, and what its runs measured

For each part of this section: what is built, what the first run measured, and what it found.

**The pipeline's cheap coverage.** Measured on the pipeline's own runs. The jobs of one run follow one another on
one runner, so each time below is added to a run's length. On a busy pipeline each step takes about half as long
again.

| Check | Built as | Time | What the first runs found |
|---|---|---|---|
| E2E-1 | job `desktop` | 10 min 30 s — the toolchain 40 s, `shell-core` 2 min 44 s, Node and the pages 27 s, the system's libraries 40 s, the program linted, tested and linked 5 min 47 s | one test of `shell-core` read a Windows path on Linux: the desktop app's tests had never run in the pipeline |
| E2E-2 | a step of job `rust`; job `docs` | RC-6 1 min 13 s, with the `fire` the tests built; `docs` 3 min 52 s, of which the site's build 3 min 29 s | no finding in the docs |
| E2E-3 | the last step of job `targets` | the Windows target 2 min 9 s, and the Apple target its one finding after 1 min 37 s; both whole on the green run, 5 min 29 s (2 min 55 s and 2 min 31 s) | Windows: nothing. Apple: a helper of `fire-engines`' launch tests that only the Windows and the Linux tests of a step's confinement call — dead code on macOS, which has no such test yet |

Together about 21 minutes of D-F20-53's 30 on a quiet pipeline. What §9.3 did not say and the build settled: the cross lints are the
`targets` job's very last step, after a push's release is published and the channel's pointer moved, so a finding
makes the run red and holds back no release the six builds made; both targets are linted before the step fails.
The release build of the desktop program runs only on a push and on a run started by hand, so no pull request's
run has measured it. `--only` asks for the parts of an item that sums others up (RC-P5) by name. F16 keeps
what one Linux runner cannot do (`AR-F16-F20-1`).

**The browser suite.** `apps/e2e` and the job `e2e`, as §9.4 lays them down.
Nine tests: three of the suite's own rules, and the journey in three parts — a setup to `DONE`, the dashboard, the
hardware change — at each of the two widths, each width on a machine of its own.

*What the first runs against a real `fire serve` settled* (the journey was written from the page's sources):

- **What a step waits for.** Fire tells the page of most changes on its stream, and the page then asks nothing:
  a step waits for what the page draws, or for the answer to the command it pressed, and never for a read of the
  status. One wait is outside the page: after "Restart now" the journey waits for the stand-in's computer to have
  restarted — the boot the stand-in keeps is another one — and only then presses "Carry on".
- **The model is chosen once.** The first runs had to choose it twice: a plan made again with a wider permission
  went back to the knowledge base's own choice (the third finding below), and the fixture holds the artifacts of
  one model. Since F13's D-F13-101 the plan made again is for the model chosen before, and the journey holds the
  page to that: the request for the plan names the model, and the review that comes back is for it.
- **Acts on a form, as a person does them.** The page draws a part again each time it reads the part's document
  again, and what was chosen on the form is then gone (the fourth finding below). Where a step is several acts on
  one form — a consent ticked and "Approve…", a mode chosen and "Use this mode", a confirmation opened and
  confirmed — the journey does them again on the form that is there, a few seconds for each act inside the run's
  bound. Nothing else is tried twice, and no test is retried.
- **The endpoint's command** is run as copied, by the system's shell, and held to exit code 0 and to an answer
  that counts what the engine generated: the stand-in's answer, passed on by Fire.
- **The scan** must have held the page to at least one rule, so that a scan that judged nothing is a failure.

*What it found:*

| # | Finding | What was done |
|---|---|---|
| 1 | The dashboard opened its event stream again at every `status` event, and lost what Fire said until the next one was open: an instance stopped or started from the Services page stayed as it was until the page was read again. The effect that opens the stream followed the status, not whether the status had been answered | **Fixed here:** that check is a memo, as the setup view's is (`apps/web/src/dashboard/Dashboard.tsx`); a test plays a `status` and then a `services` event to the open stream over the recorded sets (`stream.test.tsx`); the embedded page rebuilt |
| 2 | A step of class S4 that also asks for an administrator shows the notice of the restart only. The sentence that says the system will ask for an administrator, with the review's `elevated_because`, is drawn for class S3 alone (the confirmation still counts the requests) | recorded: `AR-F13-F20-1`; not fixed yet |
| 3 | "Plan again with this permission" forgets the model the person chose on the plan before, and says nothing of it | **fixed since** (F13 D-F13-101): the request for the plan names the chosen model, and the journey no longer chooses twice |
| 4 | Every new reading of a document draws everything drawn from it again: a ticked consent is unticked, a chosen update mode is put back, a list that was opened is folded, a confirmation that was open is closed, and the keyboard's place is lost | recorded: `AR-F13-F20-1`; not fixed yet |
| 5 | The button "Choose this one instead" is named with a space before its colon ("… instead : model") for a screen reader | **fixed since** (F13 D-F13-102): one sentence of the catalogue names the button |

The accessibility scan found no violation at either width at any step, and no step scrolls sideways at 320
pixels: `apps/e2e/src/a11y-known.ts` is empty from its first run.

*Times.* On a Windows machine, with other builds running beside it, the suite takes between 5 min 54 s and
7 min 54 s with one worker for each width (the setup part about 3 min, the dashboard 2 to 3 min, the hardware
change under 1 min). In the pipeline, the job's first run: the toolchain 1 min, `fire`, the fixture and the
stand-in engine built without debug information 2 min 53 s, Node and the packages 27 s, the browser's archive
(126 MB, verified) 10 s, its system libraries 24 s, the types 2 s — 5 minutes before the first test — and a
setup to `DONE` in 34 s where the Windows machine takes three times as long. That run failed at one step, which is how
the last of the acts "as a person" was found: "Copy the command" pressed while the card was being drawn again.

*The first green run in the pipeline* is `develop`'s own: nine tests passed in 4 min 4 s with one worker for each width — the setup about 2 min 10 s, the
dashboard about 1 min 20 s, the hardware change 18 s — and the job took about 10 min 45 s: the toolchain 44 s,
the build's cache 6 s and the build 4 min 22 s, Node and the packages 22 s, the pins 2 s, the browser 11 s, its
libraries 32 s, the types 3 s, the journeys, and 18 s to put the cache back.

**The sets recorded again, and the gate that holds them.** Built: the recorder's
`--out`, with a set's note kept when the set is recorded; `apps/e2e/drift/` — `record.ts`, which starts the five
roots' pairs and answers the pauses as the notes say; `normal.ts` and `compare.ts`, the normal form and its
comparison; `gate.ts`; the list `machine-dependent.json`; and the gate's own tests on copies of the committed
sets (A-F20-30: a field removed, a status changed, an entry that takes nothing out, each named by set, exchange
and pointer). The gate's step in the `e2e` job, and what differs between the Windows
machine that records the committed sets and the Linux runner, follow below.

*What the gate sees and a schema does not.* A member Fire has gained, a document the page now reads on every load, a
new event on the stream, or a run that ends through another state all fit the contract's schema, so the test of A-F13-4
has nothing to say about them. The gate names each place where Fire no longer answers what was recorded.

*What the page's tests said of the sets recorded again:* 971 of 977 passed. The six that did not are five
findings, none of them a recording's fault:

| # | Finding | What was done |
|---|---|---|
| 6 | The setup view lists every event of the stream, and Fire now sends the dashboard's on it: its list "What arrived" fills with `sample` and whole status documents, each "an event this page does not know", and they push the run's own events out | **fixed here** (F13 D-F13-103): the setup view leaves `status`, `services` and `sample` out of its list; the embedded page rebuilt |
| 7 | The flow `setup-first-run` did not record `sharing`, which the page reads on a load wherever it is served: the replay of a new root asked for a document its set did not hold | the flow reads it where the status names it, as the other flows' loads do |
| 8 | The test of A-F14-5 — a part this Fire does not serve asks nothing — had no older Fire of its own: it used `setup-rerun` because that set happened to be old | what the Fire of milestone 5 answered is kept as a set of its own, `m5-rerun`, recorded by an older build as `edge-*` and `beta-empty` are, and not compared |
| 9 | Whether the stand-in's benchmark has a generation figure was the machine's load (D-F20-54); two tests of "a missing figure says why" needed the recording to have been made on a quiet machine | the roots are recorded with the stand-in generating; the two tests read the benchmark of `m5-rerun`, which holds `TOO_SHORT` |
| 10 | A test of the live chart took the first `sample` of `dash-served`'s stream, and a stream's first sample — like any sample of a machine too busy to be read — holds no reading | it takes the first sample with a reading from `dash-stream`, the set recorded for its samples |

*Times.* The nine sets, on a Windows machine with other builds beside it, two roots at a time: between
3 min 22 s and 5 min 21 s.

**The gate in the pipeline.** Two steps of the `e2e` job: the gate's own tests, and the
gate, which runs whether or not the journeys passed. *The first run in the pipeline* (started by
hand): the gate's own tests 5 s; the nine sets recorded again, three
roots at a time, and compared, **1 min 29 s** — against four to five minutes on a Windows machine. It named 77
places, and they were four things, none of them drift: how the operating system confines an engine instance
(`/services/*/confinement`, 28) and a recipe's step (`/records/*/outputs/sandbox`, 28) — Landlock's words on
Linux, an integrity level's on Windows; how an instance's last process ended (`/services/*/last_exit`, 20) — a
signal on Linux, an exit code on Windows; and one status read the moment a carried run can be cancelled, which
the quick runner read while Fire still said `new`. Each is an entry of `machine-dependent.json` with its reason. A fifth
came from a run on a Windows machine under load: the generation speed of the usage, which the stand-in's whole
answers give only when their first and last byte arrive a millisecond or more apart.
Nothing else differed between sets recorded on Windows 10 and the same flows on the Linux runner: every other
exchange, outline, word, event and run state was the same.

*Two moments the flows now fix instead of listing.* The status read the moment a carried run can be
cancelled, and the cancel itself, landed before or after the run entered EXECUTE as the machine's load decided: a
keyless `develop` run found the cancelled run of `setup-refusals` stopped before
any step — no step record, no `undo` offered, no `step_finished` — where the committed set was cancelled during
its first step, the engine's download. The flow now waits, recording nothing, for the journal's first step record
before it reads the status and cancels, so the cancel always stops a step (the committed set's shape, which needs
no recording again), and the list's entry for that status is gone. The usage flow's readings were the
other.

*A wait met by what stood before the act.* Fire answers a restart of an engine instance before the instance has
stopped, and `/fire/v1/services` says what stood before until it has. The flow `dash-served` waited for the
instance to offer `stop`, which it did before the restart too: on a busy machine the flow went on at once, read the
residency while the instance was `stopping`, and ended with "no model offers an unload". It now waits for the
instance to be `ready` since another moment than before (`since`), and a test of the flow gives every wait the
earlier document first (`apps/web/scripts/flows.test.ts`).

*The budget (D-F20-53).* The gate adds about a minute and a half to tier 1, which was already a little over its
thirty minutes. It stays in tier 1: it is what makes the page's thousand replay tests true of the Fire they are
merged with, and a recording that has drifted is cheapest to record again in the change that moved it.

*The budget (D-F20-53).* With this job the additions stand at about 30 minutes of a run on a quiet pipeline: the
whole of the budget. What §9.5 and §9.6 add after it is measured against that, and what does not fit is moved to
tier 2 with its reason, or the budget is raised by a decision that says why.

**What the runner allows for D-F20-51 (a probe).** The pipeline's runner (container daemon 29.6.2, control groups
version 2) **does** start a container whose first process is systemd:

| Asked | Answer |
|---|---|
| the image | the pinned Ubuntu 24.04 with `systemd systemd-sysv dbus dbus-user-session polkitd libpam-systemd`, built in 29 s |
| started with | `--privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock` (also with the host's control-group namespace, and with neither option) |
| systemd 255 as the first process | `systemctl is-system-running` says `running` within seconds, with no failed unit |
| a person's own session | an account made in the container, `loginctl enable-linger`: `user@<uid>.service` is active and `/run/user/<uid>` is there |
| a restart of the container | systemd is `running` again |
| the boot's identity | `/proc/sys/kernel/random/boot_id` is the kernel's, the same before and after the restart: the container needs the boot identity of its own that D-F20-51 gives it |

So the tier-1 scenarios of D-F20-51 do not move to a virtual machine, and Q-F20-11 is not needed for them.

**The packages installed by the distributions' own tools.** A step of the `targets` job,
after the packages are built: `scripts/e2e/package-install.sh` and, inside each container,
`scripts/e2e/package-inside.sh`. The package and the script are copied in; nothing is mounted.

| Distribution | Its C library | The first run | Time |
|---|---|---|---|
| Ubuntu 22.04 | 2.35, the floor | installed by `apt`; the image's own dpkg setting keeps `/usr/share/doc` out, so the licence and the two notices are in the package's list of files and not on the disk | 25 s |
| Ubuntu 24.04 | 2.39 | the same | 22 s |
| Debian 12 | 2.36 | installed by `apt`, every file at its place | 19 s |
| Fedora 45 | 2.44 | installed by `dnf`, every file at its place | 56 s |
| Rocky Linux 9 | 2.34, one below the floor | **installed by `dnf`, and the program runs**: `fire --version`, `fire version`, `fire probe`, `fire state init` and `fire state` all answered | 23 s |

The step takes 2 min 26 s for the five. *What the first run settled:* the tools' databases write the version
their own way (`0.1.0~edge.<n>` in dpkg's), so the step holds the database to the version's numbers and the
program to the whole version; `fire update` on a package install ends with exit code 7 and
`INSTALL_NOT_UPDATABLE`, "this Fire was installed by a package manager: update it the same way", and changes no
file; Ubuntu's container images tell dpkg to leave documentation out, which is the image's setting and not the
package's, so there the three files of D-F20-17 are held to the tool's list of the package's files. *What the
second run found, in the removal* (3 min 17 s for the five): `apt-get
purge` cannot find a package that came from a file once it is removed — no index names it — so the purge is
dpkg's own, and the tool's database is then held to no longer naming `ever-fire`; and **the `.rpm` left its three
folders behind** — `/usr/libexec/ever-fire`, `/usr/share/ever-fire`, `/usr/share/doc/ever-fire`, each empty —
because rpm removes only a folder a package owns, where dpkg removes one it has emptied. The packages now own
the three folders (`packaging/linux/nfpm.yaml`), and the step holds both tools to leaving none. *Rocky Linux
9:* D-F20-50 asked which of the two held — refused by the package tool, or running. It runs. The floor of
D-F17-2 stays 2.35: the programs are built for it and promised from it, and that the x86-64 `fire` of this build
needs nothing newer than glibc 2.34 is what was seen, not what is promised. *The budget (D-F20-53):* with these
two and a half minutes tier 1's additions stand a little over the 30 minutes; the step stays in tier 1 because
it is the only place a package tool ever installs the packages a release ships, and the budget's next addition is
the one that has to give.

### 9.12 Open questions, and what this section asks of others

| # | Question | Default applied |
|---|---|---|
| **Q-F20-12** | Should the browser suite also run in a second engine (Firefox's, Safari's)? | Not in tier 1: one engine keeps the run short. The other two are a tier-2 leg once the first is steady. |
| **Q-F20-13** | Should the nightly's failures page someone? | No: its result is a commit status on `develop`'s head, read with the others. |

- **A place that keeps a failed run's files** (the browser suite's traces) for some days, with what the job needs
  to write there: asked of the pipeline's configuration, which is outside this repository.
- `KR-F20-3` **The knowledge base's test catalogue.** Read against the knowledge base's `develop`, what the
  nightly's real engines asked of it, in order of need:
  1. *a place for test models that the public release never carries*: today `kb compile` has no switch that
     leaves anything in or out, an unknown folder is refused, and every pin must be used — so a test catalogue
     needs a folder or tier the tools accept, a switch (or a key of its own) that puts it only into a build
     signed for development, and a check that nothing of the public catalogue refers to it;
  2. *a text model under about 100 MB, pinned*: the smallest text model of the catalogue is 1.28 GB. The
     unverified tier already names one that fits the quantisation floor — SmolLM2 135M Instruct, GGUF `Q4_K_M`,
     105 MB, Apache-2.0, context 8192 — which a test entry can pin by digest; its context fits the intent
     `fastest` with the workload `chat` only, so the nightly asks for that pair;
  3. *a small embedding model for `llama-server --embedding`, pinned*, with the entry's input limit: the only one
     is 639 MB, and the embeddings' speed floor of `fastest` is above what a processor gives it;
  4. *the smallest speech model, pinned* (the base model, 148 MB, is the smallest today), and a written need or
     fact for the libraries the speech engine's Linux build loads from the system (`libgomp`, `libstdc++`),
     which a bare container lacks;
  5. *a proof a tiny model can pass*: the engine's verify recipe asks for the word "paris" and, with two
     sequences, a correct tool call — a test tier needs a proof of its own (an answer of the right shape);
  6. *benchmark requirements a server meets*: every profile requires mains power and less than a fifth of the
     processor busy with other work, and a missed speed floor ends a setup in review, not `DONE` — say what an
     unknown power reading counts as, and give the test tier no speed floor;
  7. *the engine's processor-only archive under the engine's own name*: the Linux x86-64 processor build is
     pinned under the brain sidecar's artifact, and the engine's install variant `linux-x64-cpu` takes it from
     there; nothing of it has run on Linux yet, so the nightly's first run is its first evidence (the gate cell
     `c6-linux` can take the run's id).

  With 1, 2, 5 and 6 the text leg can reach `DONE`; 3 adds the embedding leg and 4 the speech leg. The
  knowledge base answers with its spec K16 (D-F20-55); without a test catalogue, a run against the public catalogue would download
  1.28 GB a night and stop at the first speed floor or power requirement.
- `AR-F16-F20-1` **The rest of F16's desktop build**: the shell built at the glibc floor, for Linux ARM64 and for Windows.
- `AR-F13-F20-1` **What the browser suite found in the page** (§9.11, findings 2 … 5). Mended in F13's
  §11: the chosen model carried to a plan made again (D-F13-101) and the name of "Choose this one instead"
  (D-F13-102). Open: the administrator's notice on a step of class S4; a form's state, an opened list, an open
  confirmation and the keyboard's place kept when a document is read again — the journey's `asAPerson` goes
  when that one is done.

# F20 — plan

How [spec.md](spec.md) is built in M0.

## The site

`apps/docs` is a Docusaurus app that reads Markdown from the repository's `docs/` folder and serves it at the
site root. Nothing in the app changes in M0 except `sidebars.ts`.

Reading order after M0:

1. What Fire is → how setup works → the brain → principles → scope → knowledge base → with Ever One → privacy
   (unchanged).
2. **Using it today:** the `fire` command → state on disk.
3. **Project:** roadmap → building from source → open source.

Each new page has front matter `title`, `description`, `sidebar_position`, and opens with the status note.

## Page outlines

**`docs/cli.md`** — what exists today (one paragraph); global flags; `fire --version` and `fire version`;
`fire state`, `fire state init`, `fire state hold`; `fire probe` (a stub); output rules (`--json`); the exit-code
table; what comes next (one line, no dates).

**`docs/state-on-disk.md`** — why files and no database; the table of roots; how to use another folder; the
layout as created today and the folders that appear later; one writer at a time; how files are written (atomic
replace, append-only logs); what is kept out of files (secrets, and identity in logs); what undo and uninstall
rely on (planned behaviour, marked as such).

**`docs/building.md`** — what you need (the Rust toolchain version, nothing else); build, test, the checks; the
schema files and how to regenerate them; the six targets and where they are built; the demo; contributor rules
in short, linking to `AGENTS.md` and `specs/`.

## Demo scripts

Both scripts follow the same steps and print the same headings:

1. Locate `fire` (`FIRE_BIN`, or build with `cargo build --release -p fire-cli`).
2. `fire --version`.
3. Create a temporary folder; `fire state init --state-dir <tmp>`; `fire state --json --state-dir <tmp>`.
4. List the layout.
5. Start `fire state hold --seconds 20` in the background; wait until `fire state --json` shows `held`.
6. Start a second `fire state hold --seconds 1`; expect exit code 4 and a message naming the first pid.
7. Stop the first holder (only the process the script started, by its id); remove the temporary folder.

Any unexpected exit code ends the script with a non-zero code.

## Checks

- The docs build fails on a broken internal link (already configured in the site).
- A-F20-2 and A-F20-3 are checked by review in M0; from M2 the CLI page's command list is generated from the
  command tree, which makes the check mechanical.

## M8 — the release checklist and security (spec §8)

### Where each piece goes

| Where | What | Spec |
|---|---|---|
| `crates/xtask/src/release_check.rs` | `cargo xtask release-check`: the item table (id, tier, check, sentence), each mechanical check as a function, the output lines | D-F20-10, D-F20-11 |
| `crates/xtask/src/history_scan.rs` | `cargo xtask history-scan`: the commit walk through the `git` program (argument arrays), the two runs of the naming checker, the secret patterns | D-F20-16 |
| `crates/xtask/src/notices.rs` | `cargo xtask notices`: the shipped programs' graph from `cargo metadata --locked`; the page's production packages from `pnpm licenses list --prod --json` in `apps/web` (the page's own toolchain, reading its installed packages); the same two for `apps/desktop`'s own workspace and pages (`--manifest-path apps/desktop/Cargo.toml`); the licence texts | D-F20-17 |
| `crates/xtask/src/headers.rs` | the header check and `--fix` for new files | D-F20-18 |
| `crates/fire-fuzz` (D-F20-37; first planned as `crates/xtask/src/fuzz.rs`) | the mutation harness, the targets, the two budgets, saving a failing input; `cargo xtask fuzz` runs it | D-F20-14 |
| `crates/fire-server/src/fuzz.rs` behind a `fuzz` feature (the one private parser); `crates/fire-fuzz/corpus/`, `crates/fire-fuzz/regressions/` | the targets of D-F20-14 and their seeds (D-F20-37) | D-F20-14 |
| `crates/fire-types/tests/pairing.rs` | PAIR-1, PAIR-2, PAIR-6, PAIR-7 | D-F20-20 |
| `docs/security.md`, `docs/releasing.md`, `docs/managed-mode.md`; the pages of D-F20-21; `apps/docs/sidebars.ts` | the docs | D-F20-12, D-F20-21 |
| `SECURITY.md`, `CONTRIBUTING.md`, `NOTICE`, `THIRD-PARTY-NOTICES.txt` at the root | the security, contribution and notice files | D-F20-15, D-F20-17, D-F20-19 |
| `scripts/demo-m8.sh`, `scripts/demo-m8.ps1` | the M8 demo | D-F20-22 |

`xtask` is never shipped (D-F17-9), so its new code adds nothing to Fire. It gains no new third-party crate: the
walk uses the `git` program, the patterns are plain string matching over bytes, the two package lists are JSON read
with the JSON reader the workspace already has, and the harness's randomness is a seeded generator of its own.

### Order of work

1. **The checklist and the security page** — `docs/releasing.md` with every item, `docs/security.md` with every
   TM row, `xtask release-check` with the items that can already be checked (RC-3, RC-6, RC-9).
2. **Notices and headers** — `xtask notices` and the committed file; the header check, its `--fix`, every file
   given its header in one pull request of its own (a mechanical diff, reviewed as such).
3. **The scans** — `xtask history-scan`; the internal list, kept outside the repositories; the first full run over
   both repositories, its findings to the maintainers.
4. **Fuzzing** — the harness, the targets crate by crate, the smoke budget in `cargo test`.
5. **Pairing checks** — with F19's types and F11's field.
6. **The security, contribution and notice files, and the remaining pages** — `SECURITY.md`, `CONTRIBUTING.md`,
   `NOTICE`, the pages of D-F20-21, the "to be defined" audit.
7. **The M8 demo, the first hardening review, the checklist run** — with F19's exit demo.

Steps 1 to 4 need nothing from M5 to M7 and can start at once; 5 waits for F19's types; 7 waits for F19.

### Risks

| Risk | What is done about it |
|---|---|
| The history scan finds something in an old commit | that is what it is for; what is done with a finding is the maintainers' decision, and a secret found is revoked at its source |
| A header on every file is a large diff that collides with every open branch | it is its own pull request, made by `--fix`, merged when the fewest branches are open; a branch that conflicts runs `--fix` again rather than resolving by hand |
| The fuzz harness finds less than a coverage-guided one would | it always runs on the pinned toolchain; its targets are written so a coverage-guided driver can call the same functions later |
| The notices miss a package compiled into the page | the page's production packages are listed by its own package tool, and A-F20-14 fails on a planted package missing from the file |
| The checklist grows items no one checks | every item names who checks it, and A-F20-9 keeps the page and the command in step |
| Writing the threat model publishes a weakness before it is fixed | the page lists only built controls, an open threat (TM-19) is stated without detail of how to use it, and the review's findings stay outside the repository until fixed (D-F20-13) |

## The end-to-end suite (spec §9)

### Where each piece goes

| Where | What | Spec |
|---|---|---|
| `.github/workflows/ci.yml`, job `desktop` | `apps/desktop`: `shell-core`, the shell's pages, the program on Linux | D-F20-42 |
| `.github/workflows/ci.yml`, job `docs`; a step of job `rust`; `crates/xtask/src/release_check.rs` (`--only`) | the site built on a pull request; RC-6 on every change | D-F20-43 |
| `.github/workflows/ci.yml`, job `targets` | the lints for one Windows and one Apple target; the package installs; the systemd scenarios | D-F20-44, D-F20-50, D-F20-51 |
| `apps/e2e` (`ever-fire-e2e`): `playwright.config.ts`, `src/` (the machine, the scan, the helpers), `tests/` (the journey), `drift/` (the gate) | the browser suite and the recording-drift gate | D-F20-45 … D-F20-49 |
| `.github/workflows/ci.yml`, job `e2e` | the debug `fire` and the recorder's fixture built once; the browser by digest; the suite; the gate | D-F20-45, D-F20-49 |
| `apps/web/scripts/record-fixtures.ts` | `--out <folder>` | D-F20-49 |
| `scripts/e2e/package-install.sh`, `scripts/e2e/systemd/` | what runs outside and inside the containers | D-F20-50, D-F20-51 |
| `.github/workflows/nightly.yml`, `scripts/e2e/real-engines.sh` | tier 2 | D-F20-51, D-F20-52 |
| `docs/building.md`, `docs/releasing.md` | the tiers; the checklist's rows that the suite changes | A-F20-23 |

`apps/e2e` is a package of the pnpm workspace (`apps/*`) and of nothing else: no page imports it, the `web` job
does not install it, and Fire's crates do not know it. It imports the flows of `apps/web/scripts/flows.ts` by
path, so that the gate and the recorder cannot drift apart.

### Order of work

1. The pipeline's cheap coverage: three small additions to `ci.yml` and one option of `xtask`.
2. The browser suite: the package and its machine first, then one journey a pull request.
3. The drift gate.
4. The packages, then systemd — only the pipeline can run them, so each is proven by its own pull request's run.
5. Nightly.

### Risks

| Risk | What is done about it |
|---|---|
| The accessibility scan finds violations in the pages as they are | a finding is fixed where the fix is small, and otherwise named in the one list with its task (D-F20-48); the scan is on from the first day, so nothing new is added to what it found |
| A journey is slow or flaky on a shared runner | every wait is for an event with a generous bound; no retries hide a flake; the journey runs on its own machine per width |
| The lints find much in code no lint has read | `--keep-going` lists it in one run; it is fixed in the same pull request, by the build's own messages, since no Apple machine is at hand |
| The runner cannot start systemd in a container | the scenarios are a script for a machine and the spec says so (D-F20-51); nothing is replaced by a stand-in |
| The run grows past what contributors will wait for | D-F20-53: each addition states its time; what does not fit moves to tier 2 |
| The drift gate fails on what depends on the machine | such places are listed one by one with reasons, and an entry that matches nothing fails (D-F20-49) |

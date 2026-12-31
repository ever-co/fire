---
title: "Building from source"
description: "How to build and test Ever Fire from source, the checks every change must pass, the six targets, and the rules for contributors."
sidebar_position: 13
---

Ever Fire is written in Rust. This page is for people who work on it.

:::note[Status: in development]

The workspace builds `fire`, the helper `fire-helper` and, for Windows, the launcher `fire-launch`. Fire's own page — the setup view and the dashboard — is compiled into `fire`. The desktop app builds in a workspace of its own. For every change the pipeline also makes a pre-release: the packages, the Linux `.deb` and `.rpm`, the one-line installers and the release documents; the documents are signed once a change lands. See [The fire command](/cli) and [Installing](/installing).

:::

## What you need

- The Rust toolchain, version 1.99. The file `rust-toolchain.toml` pins it, so `rustup` picks it by itself. With the C compiler and linker your Rust install already uses, that is all `fire` needs: the page it serves is a built copy checked in under `crates/fire-server/web/`, so building `fire` needs no Node.
- For the page (`apps/web`) and the documentation site (`apps/docs`): Node 24 or newer, and pnpm 9.15.0, the version the root `package.json` names.
- For the desktop app (`apps/desktop`): the system's web view, and on Linux the development packages of the system's windowing and web-view libraries.
- No database and no container. The pipeline's cross-builds use tools it downloads at a pinned version and checks by digest; you need them only to cross-build yourself.

## Build and test

```text
cargo build -p fire-cli          # the fire binary, and the same program as ever-fire, in target/debug/
cargo build -p fire-helper       # the helper
cargo test --workspace           # every test
cargo run -p fire-cli -- state   # run it
```

Tests never touch your real state root. Each one works in its own temporary folder.

The page and the desktop app:

```text
pnpm install                                # once, at the top of the repository
pnpm --filter ever-fire-web dev             # the page's development server, in front of a running fire serve
pnpm --filter ever-fire-desktop-ui build    # the desktop app's own pages, first
cargo build --manifest-path apps/desktop/Cargo.toml    # then the desktop app
```

The desktop app's development mode, which runs a `fire` you built on a scratch state root, is on [The desktop app](/desktop#development-mode).

## The checks a change must pass

The same checks run in the pipeline; run them before you push.

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
cargo test -p fire-types --locked --test schema_drift
cargo deny check licenses bans sources advisories
(cd apps/desktop && cargo deny check licenses bans sources advisories)
```

The last two check every dependency, of Fire's crates and of the desktop app's: its licence must be permissive, it must come from an allowed source, and it must have no known security advisory. The desktop app's policy lists, one by one, the crates whose licence waits for the maintainers' decision and the advisories its window framework brings. Both need `cargo-deny`; the pipeline pins its version.

The pipeline also asks the npm registry's advisory database about every package compiled into the pages (`cargo xtask page-packages` prints the request), and on every push that publishes a release it runs each fuzz target for ten minutes (`cargo xtask fuzz --budget release --jobs <cores>`).

The page has checks of its own. The pipeline runs them on every change, a Rust-only one too, because a change to the server's contract has to fail there:

```text
pnpm install --frozen-lockfile --filter ever-fire-web...
pnpm --filter ever-fire-web typecheck
pnpm --filter ever-fire-web test
pnpm --filter ever-fire-web build
```

The page's tests also check that the copy compiled into `fire` is what a fresh build gives.

The desktop app is a workspace of its own, so it has its own run of the same checks. The first three need nothing of the system; the last two compile and link the program, which on Linux needs the development packages of GTK 3, WebKitGTK 4.1 and libsoup 3 and the pages built first:

```text
cd apps/desktop
cargo fmt --all -- --check
cargo clippy -p shell-core --all-targets --locked -- -D warnings
cargo test -p shell-core --locked
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo test --workspace --locked
```

```text
pnpm --filter ever-fire-desktop-ui typecheck
pnpm --filter ever-fire-desktop-ui test
```

And the docs. The first command reads the Markdown — every link and anchor, the two API pages against the OpenAPI document, the reason codes, the command page against the `fire` you built — and the second builds the site, which fails on a broken link too. The pipeline runs both on every pull request:

```text
cargo xtask release-check --only RC-6 --fire target/debug/fire
pnpm --filter ever-fire-docs build
```

After its cross-builds the pipeline also lints the code for one Windows target and one Apple target, which no Linux lint reads. Code you write for Windows or macOS only is held to the same lints there.

### Check a setup brain's evaluation before loading the model

Before spending hours running a local brain, check the signed release against the
expectations in your knowledge base checkout. In a POSIX shell, run these
commands from the Fire repository with `FIRE_KB_EVAL_DIR` set to that
checkout's `eval/` folder.

```sh
export FIRE_KB_EVAL_DIR="$HOME/fire-kb/eval"
cargo run --release --locked -p fire-eval --example brain_eval -- \
  --preflight --release "$HOME/signed-release" --report preflight.txt
```

Use a release folder with its manifest, signature, archive and trusted public
keys in `keys/`. The example runs the stand-in and the no-brain control, including
the gate's failure and injection tests. It prints the results and optionally
writes a **new** report file. To keep the state, pass `--scratch` with a new
directory name. The example creates the directory.

Exit 0 means the controls passed and the recorded expectations held. Exit 1
means the gate failed or had no expectations. If a release number differs,
inspect the machine table and record the outcomes for the intended release
before trying again. Exit 2 means the example could not complete the check.

Preflight starts no sidecar and writes no brain record. Before a real run,
check that the release was built from the same inputs and get the digest
with `kb gate --print-inputs` over the final checkout. Changes under `eval/`
affect that digest. See [F09 §19](https://github.com/ever-co/fire/blob/develop/specs/F09-agent-loop/spec.md#19-m8--a-real-brains-record-the-failure-set-and-the-knowledge-bases-new-machines).

### The end-to-end suite

The checks above test pieces. The end-to-end suite uses Fire as a person does. It has four tiers, and every check is in exactly one:

| Tier | Runs | Covers | Does not cover |
|---|---|---|---|
| 1 — every change | in the pipeline, on every pull request and push | the page in a real browser against `fire serve` and the stand-ins (below); the recordings the page's tests replay, recorded again and compared with the committed ones (below); the desktop app linted, tested and linked on Linux; the docs; the lints for a Windows and an Apple target; the six cross-builds, their packages and the installer; the `.deb` and the `.rpm` installed, run and removed by `apt` and `dnf` in containers of five distributions | anything real: the engine, the administrator's prompt and the restart are stand-ins, on Linux x86-64, in one headless browser |
| 2 — nightly | on the project's own runners once a night, and by hand (`nightly.yml`) | Fire under systemd, in a container whose first process is systemd: the system service, a restart of the container as a machine's, an update committed and one rolled back through the server's probation, and a person's own service (job `service-manager`); the M8 Linux demo before and after that restart (job `demo`); real engines on the processor with the knowledge base's three test models — the plan, the setup to `DONE`, each model type answered, the run logs, the undo (job `engines`) | a graphics card; a real machine's restart; macOS and Windows |
| 3 — release candidate | on real machines, for each release candidate | drivers, the system's own prompt, a real restart, the desktop app's window, signing, ARM64 at run time | — |
| 4 — a person | by hand | what a screen reader says; whether someone who has not seen Fire completes a setup | — |

The browser suite is the package `apps/e2e`. Playwright drives the page that `fire` itself serves, opened by a launch address as `fire open` opens it, against a `fire serve` on a scratch state root with the stand-in engine and a folder standing in for the operating system. One journey follows every clause of the two exit demos: a setup from the first page to `DONE` with an administrator's step and a restart, the benchmark's figures, the endpoint's command copied and run, every page and act of the dashboard, and a hardware change. It runs once in a window of 1470 × 695 pixels and once at 320 pixels wide. At every step the page must not scroll sideways, and a scan by axe for the rules of WCAG 2.0, 2.1 and 2.2 at levels A and AA must find nothing.

```text
pnpm install --frozen-lockfile --filter ever-fire-e2e... --filter ever-fire-web...
pnpm --filter ever-fire-e2e browser             # Chromium's headless shell, into apps/e2e/.browsers
pnpm --filter ever-fire-e2e browser:libraries   # Linux only: the system libraries it links
pnpm --filter ever-fire-e2e test
```

The first run builds `fire` and the fixture through `cargo test`. The browser goes into the package's own folder, never into your profile. A failed test leaves its trace, a screenshot, the page's snapshot and Fire's side — the status, the setup's run and its newest journal records, the server's last lines, with every key and token taken out (`fire-side.md`) — under `apps/e2e/test-results`. The suite waits for events and never for a length of time, and it retries nothing: a test that passes on its second try has failed.

The nightly's jobs are long because each builds Fire in release: `service-manager` builds three releases of the same commit (about 13 minutes) before its scenarios, `demo` builds two and the fake controller inside its container (a run takes about 30 minutes), and `engines` builds Fire and the knowledge base's `kb` tool (about 7 of its 10 minutes). The scenarios are scripts you can read and run on a machine made for them: `scripts/e2e/systemd/run.sh` and `demo.sh` need a container daemon that may start a privileged container, and change only the container they start; `apps/e2e/nightly/real-engines.ts` needs a checkout of the knowledge base beside Fire's, downloads the engines' Linux builds and three small models into the folder you give it with `--work`, and undoes its setup at the end.

### The recordings the page's tests replay

The page's tests replay what a real `fire serve` sent, kept in `apps/web/fixtures`. Nine of those sets are flows: a whole setup, its refusals, an undo, a hardware change, and the dashboard's acts. One command records them again from your build, on scratch state roots with the stand-ins, and answers what a person did outside the page while they were first recorded:

```text
pnpm --filter ever-fire-e2e record --out ../web/fixtures   # the nine sets, recorded again; their notes are kept
pnpm --filter ever-fire-e2e drift                          # records into a scratch folder and compares
pnpm --filter ever-fire-e2e test:drift                     # the comparison's own tests; records nothing
```

The pipeline runs `test:drift` and `drift` on every pull request and push, in the `e2e` job. `drift` compares each set with the committed one in a normal form: the exchanges in order, the outline of every JSON body with the contract's words in it, the stream's events and each run's states. Ids, moments and the hardware of the machine that recorded are left out, so a set recorded on your machine compares with one recorded on another. If your change moves what Fire answers — a member added or dropped, a status, an event — `drift` names the set, the exchange and the pointer. Record the sets again, bring each changed set's `NOTE.md` up to date, run the page's tests, and commit the recordings with your change.

### The schema files

Three sets of generated files are checked in, and a test fails when one differs from what the code gives:

- `schemas/`, from the types in `crates/fire-types` (the test `schema_drift`);
- `schemas/kb/`, the knowledge base's shapes, from the same types (the test `kb_schema_drift`; see [Schemas across the two repositories](/contributing-schemas));
- `crates/fire-server/openapi/fire-v1.json`, the description of the [local API](/local-api) (the test `openapi` of `fire-server`).

One switch rewrites all three. If you change a type or a route on purpose, regenerate them and commit the result:

```text
FIRE_UPDATE_SCHEMAS=1 cargo test -p fire-types --test schema_drift --test kb_schema_drift
FIRE_UPDATE_SCHEMAS=1 cargo test -p fire-server --test openapi
```

Then bring the page up to date. Its client types come from the OpenAPI document, and `fire` carries a built copy of it:

```text
pnpm --filter ever-fire-web generate        # the client types, from fire-v1.json
pnpm --filter ever-fire-web build           # the page, into apps/web/dist/
pnpm --filter ever-fire-web embed           # the built page, copied into crates/fire-server/web/
pnpm --filter ever-fire-web embed --check   # fails when that copy is not what a fresh build gives
```

## The layout

| Path | What |
|---|---|
| `crates/fire-types` | shared types and ids, with their JSON Schemas; no behaviour |
| `crates/fire-state` | the only code that touches the state root |
| `crates/fire-probe` | what this machine is: facts read without changing anything, measurements, what is installed |
| `crates/fire-net` | the one HTTPS client that everything that fetches goes through |
| `crates/fire-kb` | the knowledge-base client: it verifies a release before anything reads it |
| `crates/fire-brain` | the setup brains, and the check of every answer they give |
| `crates/fire-auth` | signing in to Ever: Ever ID by default, or Rauthy |
| `crates/fire-store` | the model catalogue, disk planning, and the store of verified downloads |
| `crates/fire-estimate` | the memory planner, the speed estimate and the ranking |
| `crates/fire-recipe` | a recipe read, checked and carried out as typed steps |
| `crates/fire-helper` | the one program that runs as an administrator, one checked action at a time |
| `crates/fire-agent` | a setup run, from the machine to a plan you review |
| `crates/fire-engines` | starts and watches engines, and confines them |
| `crates/fire-router` | the model endpoint: keys, routes, forwarding |
| `crates/fire-bench` | the benchmark, and what it records |
| `crates/fire-server` | the local API, and the page it serves (`web/`, a built copy) |
| `crates/fire-telemetry` | local telemetry, and the stats you agree to share |
| `crates/fire-update` | Fire's own releases: verify, install, update; the per-user service and the machine's service of system scope |
| `crates/fire-launch` | Windows only: what the per-user service starts, so that no console window opens, and what speaks to the service control manager for the machine's service |
| `crates/fire-cli` | the `fire` command |
| `crates/fire-eval` | the harness that runs a setup over recorded machines, and evaluates a real setup brain for the knowledge base's record of it (`cargo run -p fire-eval --example brain_eval`, spec F09 §19); never shipped |
| `crates/fire-standin-engine` | a program the tests start in place of an engine; never shipped |
| `crates/fire-fuzz` | the fuzz harness: every parser of outside input driven by deterministic mutations, a smoke budget in `cargo test` and `cargo xtask fuzz --budget release`; never shipped |
| `crates/xtask` | release tooling for the pipeline, run as `cargo xtask <command>` (an alias in `.cargo/config.toml`): release manifests, packages, signing, the stamped installers; the release checklist (`release-check`), the scan of every commit (`history-scan`), the third-party notices (`notices`) and the licence headers (`headers`), on [Releasing](/releasing); never shipped |
| `services/` | code of two services on Ever's side, never shipped with Fire: the hosted setup brain's contract, and the stats ingest |
| `apps/web` | the page: the setup view and the dashboard, served from inside `fire` |
| `apps/desktop` | the desktop app, a Cargo workspace of its own |
| `apps/docs` | the documentation site |
| `apps/e2e` | the browser suite: the page in a real browser, against `fire serve` and the stand-ins; never shipped |
| `docs/` | these pages |
| `packaging/` | the one-line installers, and the files of the Linux packages |
| `schemas/` | generated JSON Schema files |
| `specs/` | what is built and why, written before the code |
| `scripts/` | the milestone demos; `scripts/ci/`, what several jobs of the pipeline share |
| `.github/workflows/` | the pipeline |

## Six targets

Every change is built for Windows, Linux and macOS, each on x86-64 and ARM64. The pipeline runs on Linux x86-64 and cross-builds all six:

| Target | Floor | Programs |
|---|---|---|
| `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | glibc 2.35 | `fire`, `fire-helper`, the desktop app |
| `x86_64-apple-darwin`, `aarch64-apple-darwin` | macOS 14 | `fire`, `fire-helper` |
| `x86_64-pc-windows-gnullvm`, `aarch64-pc-windows-gnullvm` | see [Platforms](/platforms) | `fire`, `fire-helper`, `fire-launch`, the desktop app |

It checks that the Linux programs need no newer glibc than the floor, and that the Windows ones import only the system's own libraries. The desktop app is linted and tested on Linux x86-64 and built for the four Windows and Linux targets: the Linux ones in a container of the glibc floor's distribution, against its windowing and web-view packages, and the Windows ones with the same toolchain as `fire`. On Windows it imports one library that is not the system's, the web view's loader, which the installer places beside it. From those programs the pipeline makes a Windows installer and a Linux AppImage for each processor ([The desktop app](/desktop#installing-it)). The macOS desktop app is not built: it links Apple's frameworks, which need a Mac.

Because everything is cross-built:

- a dependency must not need a vendor development kit — Apple's or Microsoft's — or a library taken from the
  machine it links on. A dependency that compiles its own C or assembly is fine: the pipeline carries two
  complete C cross-compilers, and the six builds are the test of whether something is within the rule;
- code that differs by operating system is written for all three, and says so when one of them is not done yet.

The pipeline can run only the Linux x86-64 binary. It runs that one against a real server over TLS, installs and removes its Linux package, and updates it from one build to another. The others are run by hand for each milestone; what has been tested where is on [Platforms](/platforms).

## Try it

```text
scripts/demo-m0.sh       # Linux, macOS, or a POSIX shell on Windows
scripts/demo-m0.ps1      # Windows PowerShell
```

This demo of the foundations builds `fire`, creates a state root in a temporary folder, shows what is in it, and shows a second lock holder being refused. It changes nothing else on the machine.

```text
scripts/demo-m8.sh       # the M8 demo, in the same two forms
scripts/demo-m8.ps1
```

The M8 demo runs the fake controller's scenarios against the `fire` you built (or the one `FIRE_BIN` names), then the mechanical items of the [release checklist](/releasing) for an `edge` release. Both pieces are still being built, so today it names each one that is missing and exits non-zero. The demos of the milestones between these two are not written as scripts.

```text
scripts/demo-m8-linux.sh local           # any machine: what needs neither root nor a restart
scripts/demo-m8-linux.sh container       # as root, where no service manager runs
scripts/demo-m8-linux.sh before-reboot   # as root, on a throw-away Linux machine with systemd
scripts/demo-m8-linux.sh after-reboot    # the same machine after its restart (run at boot)
```

The M8 exit demo on Linux: a fake controller installs Fire for the whole machine, headless, with automatic risky
steps, managed updates and restarts it makes itself; receives `reboot_required`, restarts the machine, sees the run
finish, reads the metrics and the telemetry, makes a key and reaches the endpoint on the machine's address, updates
Fire to a newer build and detaches — and Fire's dependency graph holds nothing of the controller. `local` runs
everything that needs neither root nor a restart over a stand-in of the machine; the pipeline runs `container`.
`before-reboot` and `after-reboot` change the machine they run on: run them only on a machine made for it.

To see the rest, start Fire's own page from the `fire` you built, on a scratch state root:

```text
cargo run -p fire-cli -- serve --open --state-dir ./try-fire
```

`fire serve --open` creates the state root if there is none, starts the server, and opens the page in your browser — see [`fire serve`](/cli#fire-serve). A sync from the network needs a token when the release host asks for one, and is refused without it. The page can plan nothing until a release is synced ([`fire kb sync`](/cli#fire-kb-sync)). A setup carried out from the page changes this machine as any setup does, and `fire undo` takes it back.

## Rules for contributors

The full list is in `AGENTS.md` at the top of the repository. In short:

1. **One job.** Fire sets up, tunes and runs local inference on one machine. Nothing else belongs here.
2. **No install knowledge in code.** What to install on which machine lives in the [knowledge base](/knowledge-base). Code here must not name an engine or a model.
3. **Specification first.** Behaviour is written in `specs/` before it is built, and the specification changes in the same pull request as the behaviour.
4. **Docs with the change.** Anything a user can see updates these pages in the same pull request.
5. **State goes through one crate.** Only `fire-state` reads and writes the state root.
6. **Permissive licences only.** Fire is Apache-2.0; every dependency must be compatible. Every source file begins with
   `SPDX-License-Identifier: Apache-2.0` in its comment form; a test fails on a new file without it, and
   `cargo xtask headers --fix` adds it.
7. **No secrets in the repository,** and none in files Fire writes. **No path of somebody's machine either:** a test (`crates/xtask/tests/tracked_files.rs`) reads every tracked file and fails on a path under a user's profile or home folder with a real name in it, and on a real temporary folder. It prints the file and the line, never the text. A recording, a transcript or a log goes into the repository only with such paths taken out; a test that writes one for a person writes it only into a folder it was given in full.
8. **Small commits, conventional commit messages,** on a feature branch, into `develop`.

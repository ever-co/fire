---
title: "Releasing"
description: "The checklist a release of Ever Fire must pass, how each item is checked, who signs it off, and how the programs are signed."
sidebar_position: 17
---

This page is for the people who make releases of Ever Fire, and for anyone who wants to know what a release
promises. It is one checklist. Every item has an id that never changes meaning, `RC-n`, and says what must be true,
how it is checked, and who signs it off.

What a release is, how it is signed and how Fire checks it is on
[Releases, updates and the service](/updates).

:::note[Status: in development]

Pre-releases are published for testing; there is no stable release yet. Every change is built into a pre-release on `edge`. A merge into `stage` publishes
`beta` and one into `main` publishes `stable`, with no further step, so only the maintainers make those merges. The
**Today** column says where each item stands.

:::

## What no tool does

These acts are the maintainers' (the release maintainers', for a key). No script, check or command performs them:

- changing a repository's settings;
- changing who can reach the docs site or an install path;
- deciding on a release on `beta` or `stable`: the merge into `stage` or `main`, which the pipeline then builds, signs
  and publishes;
- creating, rotating or handing out a signing key;
- accepting a licence question on the project's behalf.

Everything else is prepared — the checks pass, the pages are written, the commands are ready — and stops there.

## Who signs what

| Items | When | Who |
|---|---|---|
| **Every release** (RC-1 … RC-17) | before a release is published on any channel | the mechanical items by the pipeline and `cargo xtask release-check`; the rest by a maintainer, in the release's notes |
| **Maintainers' sign-off** | the items marked *maintainers* | the maintainers, in writing |

A release is ready when every item is met, or the maintainers have accepted in writing the one that
is not.

## The command

`cargo xtask release-check` runs every item a program can check and prints one line for each item of the list: its
id, what it came to, and one sentence. It reads the repository and changes nothing in it, and it opens no network
connection.

| It says | Which means |
|---|---|
| `pass` | a mechanical item that holds |
| `fail` | a mechanical item that does not hold, or a piece of it that is not built yet; the sentence says what to look at, and the command exits non-zero |
| `manual` | an item a person signs; one the maintainers sign begins `maintainers:` |
| `not-run` | a mechanical item whose input was not given; the sentence names the option that gives it |
| `skipped` | an item about the repository as a whole (`--repository` adds them), or of another channel |

```text
$ cargo xtask release-check --channel edge --fire target/release/fire
RC-1    manual   a maintainer: the pipeline's run of the release's commit is green (…)
RC-6    pass     no broken link; the API pages, the reason codes and the command page match
RC-7    pass     THIRD-PARTY-NOTICES.txt is current
…
release-check (edge): 5 pass, 3 fail, 5 manual, 3 not-run, 14 skipped
```

`--channel <edge|beta|stable>` chooses the channel; `--since <tag or commit>` adds the commits since the previous
release to the naming and secret checks; `--repository` adds the items about the repository as a whole (`RC-P…`: the
licence files, the security and contribution files, the trusted keys, internal references), each of which says in its
line what it looks at; `--release <dir>` is a
folder with `release.json` and `bundles.json` (RC-3), `--kb-release <dir>` a knowledge-base release as `fire kb sync
--kb-source` reads it (RC-5), and `--fire <path>` the `fire` program whose commands the command page must name (RC-6).
The naming check and the check for internal references are optional: they run when a checker and a word list of your
own are given, `--naming-checker <path>` with `--naming-denylist <path>` and `--internal-list <path>`. A finding is printed as a
place — a file and a line, or a commit — and never as the text that matched. `--only <id>[,<id>…]` runs and judges the
items it names and no other: the pipeline runs `--only RC-6` on every change.

Use the knowledge base's `kb` executable as the checker. For each batch it reads complete lines on stdin.
It exits 0 with a clean report or exits 1 with the line numbers of its findings. An empty reply, an
unexpected format or an incomplete write fails the check. If this happens, verify the executable and
list paths and retry with a matching version of `kb`. Keep both lists outside the checkout.

`cargo xtask history-scan` runs the naming check, the check for internal references, the secret check and a check
for files over 1 MiB over every commit of a checkout (`--repo <dir>`; `--since <commit>` for a range): the
message and every line it adds. A secret is printed as its kind and a fingerprint, never itself.

## Every release

When changing the workspace version, check all four Rust lockfiles. The USB Creator
and its GUI have their own workspaces. Both depend on Fire's network client, whose
version follows the root workspace even when the Creator's own version stays the same.
Refresh the local package entries in each affected lockfile and review the diff for
unrelated dependency changes. From the repository root, verify that a clean checkout
can resolve every workspace without rewriting a lockfile.

```sh
for manifest in Cargo.toml apps/desktop/Cargo.toml apps/creator/Cargo.toml apps/creator/gui/Cargo.toml; do
  cargo metadata --locked --format-version 1 --manifest-path "$manifest" > /dev/null || exit 1
done
```

| Id | What must be true | Checked by | Today |
|---|---|---|---|
| RC-1 | The release is built from the tip of its branch (`develop` → `edge`, `stage` → `beta`, `main` → `stable`) by the project's own pipeline, and that run is green: format, lints, tests, the schema drift test, the dependency check (licences, bans, sources, advisories) over Fire's crates and over the desktop app's, the advisory check of the packages compiled into the pages, the desktop app's lints and tests, the docs site's build, the six cross-builds, the desktop app built for its four Windows and Linux targets with an installer or an AppImage for each, and the lints for a Windows and an Apple target | the commit's status | built: the pipeline runs every one of these; the macOS desktop app is not built, because it needs a Mac |
| RC-2 | `stable` is reached only through `develop` → `stage` → `main`, each by an ordinary merge on a green run; nothing is picked out of one branch onto another | the branches' history | the rule is followed by hand; no check reads the history yet |
| RC-3 | `release.json` and `bundles.json` list every program, package and desktop bundle of the release with sizes and hashes; on `beta` and `stable` both are signed and verify against the release keys built into Fire for the channel | `xtask release-check` | the command reads a release folder as Fire does and checks each file it holds against its size and hash, the desktop bundles in its `bundles` folder included; the pipeline refuses to write a `bundles.json` without the four desktop bundles and runs this item over each release before it publishes it, so a `stage` or `main` build that was not given the release key publishes nothing; `edge` is signed with the development key, `beta` and `stable` with the release key (`release-ever-1`); a `beta` or `stable` release built before that key existed is unsigned and fails here |
| RC-4 | On `beta` and `stable`, the Windows programs carry a valid signature of the project's publisher, and on `stable` the macOS programs are signed and notarised — until the certificates exist, no release is offered on those channels | `xtask release-check`; *maintainers* | the pipeline signs the Windows programs of every `stage` and `main` build as Ever Co. LTD, with a timestamp, and fails the run when one of them does not verify or when it was not given the signing credentials; the desktop app's Windows installers, and the uninstaller inside each, are signed the same way as they are made; the macOS programs are signed and notarised the same way once the pipeline holds [Apple's certificate and key](#apples-certificate-and-key), which it does not yet: until then a `stage` build says so and goes on, and a `main` build stops before it publishes. The command, which reads no program's signature, fails it on `beta` and `stable` |
| RC-5 | The knowledge-base release this build trusts verifies on the channel, has not expired, and passes the knowledge base's own gate for the brain | `xtask release-check` | the command verifies a release folder with the keys built into this build, its expiry included; the brain's evaluation gate is the knowledge base's own |
| RC-6 | The docs site builds with no broken link; the [`fire` command page](/cli) matches the program's commands, the [local API page](/local-api) its description of the API, and the [reason codes page](/reason-codes) every code the program has | `xtask release-check` | the command checks every link and anchor, the two API pages against the OpenAPI document, the reason codes page against its vocabularies, and the command page against a `fire` program; the pipeline runs this item on every change and builds the site on every pull request |
| RC-7 | The third-party notices are regenerated, equal to what is committed, and inside every package | `xtask release-check` | built: `cargo xtask notices` writes the file, the command fails when it is not current, and every package carries it |
| RC-8 | Every source file carries its licence header | `xtask release-check` | built: every source file carries it; a test fails on a file without it, and `cargo xtask headers --fix` adds it |
| RC-9 | The naming check passes over the whole tree and over every commit since the previous release | `xtask release-check` | the command runs the checker over the tree and, with `--since`, over the commits since |
| RC-10 | The secret scan passes over every commit since the previous release | `xtask release-check` | built: over the tree and, with `--since`, over the commits since |
| RC-11 | The pairing-readiness checks pass: everything Fire stores about this machine names it, so that pairing machines later is an addition, not a rewrite | `cargo test` | built: `cargo test` holds every document to naming its machine, or to a stated reason it need not; the benchmark record's machine id is still owed |
| RC-12 | The scenarios of the fake controller pass | `cargo test` | built: every `cargo test` runs the fake controller's scenarios (`tests/controller`), and the pipeline's Linux job runs its exit demo as root in a container; a scenario that waits for something not built is an ignored test that names what it waits for |
| RC-13 | Each fuzz target ran its release budget with no new failure | `xtask fuzz --budget release` | built: the harness and its 16 targets run a smoke budget in every `cargo test`, and the pipeline runs the whole release budget on every push that publishes a release — each target for its full ten minutes, all of them side by side, so the step takes about ten minutes plus the build |
| RC-14 | The updater moves from the channel's previous release to this one, and rolls back when the new one is made to fail its health check | the pipeline | the pipeline updates one `edge` build to the next and refuses one that cannot start; the rollback is proven by tests with a stand-in for the service manager |
| RC-15 | The milestone demos pass with this release's programs on each system a machine exists for, and the [platforms page](/platforms) states which hardware families are proven on real hardware and which are not | a maintainer | one machine: Windows x86-64, processor only; the other systems wait for test machines (*maintainers*) |
| RC-16 | With sharing off, a capture of a whole setup shows no connection but the knowledge-base sync and the downloads the plan names — once per `stable` release | a maintainer | not yet run |
| RC-17 | The hardening review of this release is recorded and every finding is closed or accepted by the maintainers (below) | a maintainer; *maintainers* for an accepted finding | the first review is still to do |

## The hardening review

Before each release candidate of `beta` and `stable`, someone who did not build the part goes through this list and records what was found:

| # | Item |
|---|---|
| HR-1 | every `unsafe` block has its reason and is still needed |
| HR-2 | every reader of outside input survives hostile input (the fuzz targets, at their release budget) |
| HR-3 | no token, key or secret reaches a file, a log, an error or an event |
| HR-4 | every file Fire writes has the permissions its specification says, for one person and for the whole machine |
| HR-5 | the helper's surface: what it is asked, its checks of paths, its ledger |
| HR-6 | an engine's loopback port that other accounts can reach (TM-19 on the [security page](/security)): a decision per engine |
| HR-7 | dependencies: advisories, unmaintained crates, duplicates, and the packages compiled into the page |
| HR-8 | no program is started through a shell, and every argument is passed on its own |
| HR-9 | every download and every request Fire answers has a size cap and a deadline |
| HR-10 | every string from outside shown by the page is drawn as text |
| HR-11 | for the whole machine, engines run under an account of their own, not the service's administrator account |

While a finding is open, its record is kept outside the repository, so that a weakness is not published before its
fix. A closed finding becomes an ordinary task and test.

## Apple's certificate and key

The pipeline tests both Mac architectures on Linux with a temporary identity. Each invocation
verifies its own copy of the signing tool. Pull requests, manual tests and `develop` builds
use no Apple credentials.

On a push to `stage` or `main`, a separate step signs the programs with the company's Developer ID
Application certificate and submits them to Apple for notarisation. It reports the outcome and
keeps the notary log private. That step reads three values from the pipeline's secret store.

| Secret | What it holds |
|---|---|
| `FIRE_MACOS_DEVELOPER_ID_P12` | the Developer ID Application certificate with its private key, exported as a `.p12` file, in base64 |
| `FIRE_MACOS_DEVELOPER_ID_PASSWORD` | the password of that file |
| `FIRE_MACOS_NOTARY_API_KEY` | an App Store Connect team key with the Developer role, as the JSON document that `rcodesign encode-app-store-connect-api-key <issuer id> <key id> <AuthKey_….p8>` writes |

Signing credentials must be available only to builds of the release branches, `stage` and `main`. This is a
requirement on the pipeline that runs the jobs, whichever runner it uses: a job of a pull request, a manual run or a
`develop` build must not be able to read them. Check it with dummy values before you supply the real ones.

| What is missing | A `stage` build (`beta`) | A `main` build (`stable`) |
|---|---|---|
| the certificate or its password, or the certificate has ended | publishes unsigned macOS programs, with a warning | stops |
| the notary key, or Apple refuses (an agreement to accept, a membership to renew, a program it rejects) | publishes signed programs that are not notarised, with a warning | stops |

[Apple's original Developer ID authority](https://developer.apple.com/news/?id=w4atic4c) expires on
1 February 2027. The account holder should select G2 for replacements and renew each year.
The step prints the issuer and expiry date and warns in the final 30 days. Programs already
signed and notarised with a secure timestamp keep working after the authority expires.

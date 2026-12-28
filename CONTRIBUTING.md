# Contributing to Ever Fire

Read the [code of conduct](CODE_OF_CONDUCT.md) and [trademark guidance](TRADEMARKS.md).
Send security reports privately as described in [SECURITY.md](SECURITY.md).

Thank you for wanting to help. Ever Fire makes one machine run AI inference the best possible way; read
[README.md](README.md) and [AGENTS.md](AGENTS.md) first — `AGENTS.md` holds the rules every change follows.

Pull requests are welcome.

## Build and test

You need the Rust toolchain pinned in `rust-toolchain.toml`; `rustup` picks it by itself. The page Fire serves,
the desktop app's pages and the documentation site also need Node 24 or newer and pnpm.

```text
cargo build -p fire-cli
cargo test --workspace
```

Before you push, run the checks the pipeline runs:

```text
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

A change to the page also passes its own checks (`pnpm --filter ever-fire-web typecheck`, `test` and `build`).
The full list, the generated files and how to regenerate them are in
[docs/building.md](docs/building.md).

## How a change is made

1. **Specification first.** Behaviour is written in `specs/` before it is built, and the specification changes
   in the same pull request as the behaviour.
2. **Docs with the change.** Anything a user can see updates the pages in `docs/` in the same pull request.
3. **No install knowledge in code.** What to install on which machine, and how to tune it, lives in the
   knowledge base, its own repository. Code here probes, reads the knowledge base, runs a recipe step safely,
   supervises and measures — and names no engine and no model.
4. **Tests next to the code.** Recorded machine profiles drive the planning tests, so a plan can be checked
   without the hardware. A test never changes the machine it runs on.
5. **Branches.** Work on a feature branch and open a pull request into `develop`. Changes reach `stage` and `main`
   only by merging the whole branch forward. Commit messages follow conventional commits.

## Naming

We do not name other products in this repository — not in code, comments, commits, issues or docs. The engines
and models Fire installs, hardware makers and their public libraries, and the build toolchain are named plainly. A
source whose work is used under its licence is credited in [CREDITS.md](CREDITS.md).

## Secrets and privacy

No secret enters the repository, and no path of anybody's machine either: a test reads every tracked file and
fails on one. Fire never collects user names, host names, paths, keys or prompts; a change must keep it that way.

## Keeping release numbers in order

Run `bash .github/release-number.sh` in a full checkout to see the sequence for its commit.
The number in `.github/release-base` stays fixed for the lifetime of that Git history.
It starts at zero in the original history. If a replacement history is needed, pause publishing
and check the highest number ever distributed across **all** channels, including older repositories
and mirrors. Put that number in the new root commit as the base, in plain decimal with no leading
zeros. The first release then has that number plus one. Check it before resuming publication.
Fire and its knowledge base have separate histories and separate numbers.

## Licence of contributions

Ever Fire is licensed under the Apache License 2.0 ([LICENSE](LICENSE)). Every source file begins with the line
`SPDX-License-Identifier: Apache-2.0` in its comment form; `cargo xtask headers --fix` adds it to a new one. Unless
you say otherwise, a contribution you submit is under the same licence, as its section 5 says. There is no separate agreement to sign and no
sign-off line.

## Security problems

Do not report them in a public issue. See [SECURITY.md](SECURITY.md).

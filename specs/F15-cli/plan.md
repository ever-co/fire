# F15 — plan

How [spec.md](spec.md) is built in M0, and where later milestones attach.

## Crate

`crates/fire-cli`, package `fire-cli`, binary `fire`.

| Depends on | Why |
|---|---|
| `fire-types` | ids, records, versions |
| `fire-state` | state-root resolution, layout, lock |
| `clap` (derive) | command-line parsing |
| `serde`, `serde_json` | JSON output |
| `tempfile` (tests only) | throw-away state roots |

No async runtime in M0.

## Modules

| Module | Contents |
|---|---|
| `main.rs` | parses arguments, runs the command, maps the result to output and an exit code; nothing else |
| `cli.rs` | the `clap` types: `Cli`, global flags, `Command`, `StateCommand` |
| `exit.rs` | `ExitCode` (the table of D-F15-4), `CliError { code, message, holder_pid }`, the mapping from `StateError` |
| `output.rs` | `emit(json, value, text)`, the error document, writing through locked `stdout`/`stderr` handles (no `println!`) |
| `build_info.rs` | version, commit, target, profile from the build script |
| `commands/version.rs`, `commands/state.rs`, `commands/probe.rs` | one function per command, each returning a serialisable report |
| `build.rs` | captures `FIRE_GIT_COMMIT` or asks the repository, with `unknown` as the fallback; exports target and profile |

## Notes

- `--version` is handled by the CLI itself, not by the parser's built-in flag, so the line has the shape of
  D-F15-5 and exit code 0.
- The parser's own failures already exit 2; with `--json` present on the command line the usage error is printed
  as the error document too.
- `fire state hold` writes its line, flushes, then sleeps in steps of 100 ms so an interrupt ends it promptly;
  the lock is released when the process ends, however it ends.
- The build script emits `rerun-if-changed` only for paths that exist, so a source tree without repository data
  does not rebuild on every invocation.

## Tests

`crates/fire-cli/tests/cli.rs` runs the built binary (`CARGO_BIN_EXE_fire`) with `--state-dir` in a temporary
folder and checks A-F15-1 … A-F15-9. The two-process lock test starts a `fire state hold --seconds 20`, waits
until `fire state --json` shows the lock as held, runs the second holder, then ends the first process by its
handle.

## Later

From M2, `commands/` gains a client module for the local API (base address and admin token from the state
root) and each command picks "call the API" or "one-shot" in one place. Report types shared with the API move to
`fire-types` then (D-F15-11).

## M4: the workload (D-F15-31)

`--workload` on `Plan` and `SetupArgs` (`cli.rs`), checked against the synced release's workloads before a run
is written, carried as `Constraints.workload`; the plan text names the workload and task. Docs: `apps/docs` CLI page.

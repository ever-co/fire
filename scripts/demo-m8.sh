#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Ever Fire: the M8 demo (spec F20, D-F20-22; the managed half is F19's fake controller).
#
# Shows: F19's fake controller driving the built `fire` end to end — attach, the policy, a run,
# a delegated restart through the stand-in, metrics and telemetry pulled, a key and the extra
# address, an update, detach — then the mechanical items of the release checklist for an `edge`
# release (`cargo xtask release-check --channel edge`, docs/releasing.md). Every state root is a
# throw-away one made by the tests; nothing else on the machine changes. It runs every step,
# then exits non-zero if any step did not behave as M8 says — including a step whose piece is
# not built in this tree yet, which it names.
#
# The items about the repository as a whole (RC-P) are not run here: their sign-offs are the
# maintainers'.
#
#   scripts/demo-m8.sh                          builds `fire` (release) from this source tree
#   FIRE_BIN=/path/to/fire scripts/demo-m8.sh   uses that binary, for example the pipeline's
#
# RC-9's naming check needs a checker and a word list of your own:
# set FIRE_NAMING_CHECKER and FIRE_NAMING_DENYLIST to pass them on; without them RC-9 is
# reported as not run.
#
# For Linux, macOS and a POSIX shell on Windows. On Windows PowerShell use demo-m8.ps1.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

step() { printf '\n== %s ==\n' "$*"; }
failed=""
miss() { printf 'NOT MET: %s\n' "$*" >&2; failed="${failed}  - $*"$'\n'; }

if [ -n "${FIRE_BIN:-}" ]; then
  fire="$FIRE_BIN"
else
  step "build fire (release)"
  (cd "$here" && cargo build --release --locked -p fire-cli -p fire-launch)
  fire="$here/target/release/fire"
  [ -x "$fire" ] || fire="$fire.exe"
fi
if [ ! -x "$fire" ]; then
  printf 'FAILED: no fire binary at %s\n' "$fire" >&2
  exit 1
fi
# The controller uses this binary except where the machine's stand-in needs a debug build.
export FIRE_BIN="$fire"

step "1. the binary"
printf '$ fire --version\n'
"$fire" --version

step "2. the managed half: the fake controller drives fire end to end (F19)"
if [ ! -f "$here/tests/controller/Cargo.toml" ]; then
  miss "the fake controller (package fire-fake-controller, tests/controller) is not in this tree yet"
else
  step "build the debug CLI and launcher for the system stand-in scenarios"
  (cd "$here" && cargo build --locked -p fire-cli -p fire-launch) || exit 1
  printf '$ cargo test --locked -p fire-fake-controller\n'
  if ! (cd "$here" && cargo test --locked -p fire-fake-controller); then
    miss "a scenario of the fake controller failed (see above)"
  fi
  # What is still owed: each ignored scenario names the piece or the machine that owes it.
  printf '$ cargo test --locked -p fire-fake-controller -- --ignored --list\n'
  (cd "$here" && cargo test --locked -q -p fire-fake-controller -- --ignored --list 2>/dev/null) \
    | grep ': test$' | sed 's/^/owed: /' || true
fi

step "2b. FC-3 and FC-4 over the path's development release and the operating system's stand-in (F19)"
printf '$ cargo test --locked -p fire-cli --test path -- %s\n' "an_attached_machine_whose_policy_says_auto a_restart_the_controller_makes"
# shellcheck disable=SC2086
if ! (cd "$here" && cargo test --locked -p fire-cli --test path -- an_attached_machine_whose_policy_says_auto a_restart_the_controller_makes); then
  miss "approval by policy (FC-3) or a delegated restart (FC-4) failed (see above)"
fi

step "3. the release checklist, every-release tier, for an edge release (docs/releasing.md)"
if ! grep -q '"release-check"' "$here/crates/xtask/src/main.rs"; then
  miss "cargo xtask release-check is not in this tree yet"
else
  # RC-6 compares the command page with the binary under test.
  fire_abs="$(cd "$(dirname "$fire")" && pwd)/$(basename "$fire")"
  args=(release-check --channel edge --fire "$fire_abs")
  if [ -n "${FIRE_NAMING_CHECKER:-}" ] && [ -n "${FIRE_NAMING_DENYLIST:-}" ]; then
    args+=(--naming-checker "$FIRE_NAMING_CHECKER" --naming-denylist "$FIRE_NAMING_DENYLIST")
  else
    printf 'RC-9 runs without the naming checker: FIRE_NAMING_CHECKER and FIRE_NAMING_DENYLIST are not set\n'
  fi
  printf '$ cargo xtask %s\n' "${args[*]}"
  if ! (cd "$here" && cargo xtask "${args[@]}"); then
    miss "a mechanical item of the checklist failed (see above)"
  fi
fi

if [ -n "$failed" ]; then
  printf '\nM8 demo: NOT MET\n%s' "$failed"
  exit 1
fi
printf '\nM8 demo: OK\n'

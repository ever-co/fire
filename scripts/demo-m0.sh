#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Ever Fire: the M0 "Foundations" demo for one machine (spec F20, D-F20-6).
#
# Shows: the binary, a state root created in a throw-away folder, its layout, and a second
# lock holder being refused with exit code 4. It changes nothing else on the machine and
# exits non-zero if a step does not behave as M0 says.
#
#   scripts/demo-m0.sh                 builds `fire` (release) from this source tree
#   FIRE_BIN=/path/to/fire scripts/demo-m0.sh    uses that binary, for example one from the pipeline
#
# For Linux, macOS and a POSIX shell on Windows. On Windows PowerShell use demo-m0.ps1.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

step() { printf '\n== %s ==\n' "$*"; }
fail() { printf 'FAILED: %s\n' "$*" >&2; exit 1; }

if [ -n "${FIRE_BIN:-}" ]; then
  fire="$FIRE_BIN"
else
  step "build fire (release)"
  (cd "$here" && cargo build --release --locked -p fire-cli)
  fire="$here/target/release/fire"
  [ -x "$fire" ] || fire="$fire.exe"
fi
[ -x "$fire" ] || fail "no fire binary at $fire"

work="$(mktemp -d)"
root="$work/state"
holder=""
cleanup() {
  # Only the process this script started.
  if [ -n "$holder" ]; then kill "$holder" 2>/dev/null || true; fi
  rm -rf "$work"
}
trap cleanup EXIT

# run <args...>: print the command, then run it.
run() {
  printf '$ fire %s\n' "$*"
  "$fire" "$@"
}
lock_state() {
  "$fire" state --json --state-dir "$root" | sed -n 's/.*"state":"\([a-z]*\)".*/\1/p'
}

step "1. the binary"
run --version

step "2. create the state root in a throw-away folder"
run state init --state-dir "$root"

step "3. the layout"
printf '$ ls -la %s\n' "$root"
ls -la "$root"
run state --json --state-dir "$root"
for entry in fire.json config.json admin.token ownership.jsonl lock runs tmp; do
  [ -e "$root/$entry" ] || fail "$entry is missing from the state root"
done

step "4. the single-writer lock: a second holder is refused"
printf '$ fire state hold --seconds 30 --state-dir %s &\n' "$root"
"$fire" state hold --seconds 30 --state-dir "$root" &
holder=$!
tries=0
until [ "$(lock_state)" = "held" ]; do
  tries=$((tries + 1))
  [ "$tries" -lt 200 ] || fail "the first holder never took the lock"
  sleep 0.1
done
run state --state-dir "$root"

printf '$ fire state hold --seconds 1 --state-dir %s      # the second holder\n' "$root"
set +e
"$fire" state hold --seconds 1 --state-dir "$root"
code=$?
set -e
echo "exit code: $code"
[ "$code" -eq 4 ] || fail "expected exit code 4 (state_locked), got $code"

step "5. the first holder ends; the lock is free again"
kill "$holder"
wait "$holder" 2>/dev/null || true
holder=""
run state --state-dir "$root"
run state hold --seconds 1 --state-dir "$root"
run state --state-dir "$root"
[ "$(lock_state)" = "free" ] || fail "the lock is not free at the end"

printf '\nM0 demo: OK\n'

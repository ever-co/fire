#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Puts Fire's system scope on this machine back to fresh, for a job that installs or sets up Fire
# at system scope as root (the `e2e` job's elevated flows, the `targets` job's exit demo).
#
# On a hosted runner each job has a fresh machine of its own. The project's self-hosted runner
# runs every job of the workflow one after another in ONE machine, as root, in an order that may
# change from run to run, so what one job left at system scope would meet the next: the engines'
# account (`fire install --scope system` makes it, F19 D-F19-61) and the system root with its
# `machine/calibration.json` (a setup writes it, F06 D-F06-40).
#
# This is a guard: no red has come from such a leak. The exit demo refuses a machine that has the
# account or the root and removes what it made, and no job of a run checked so far left either.
# Two things read like a leak and are not:
#   - "an account named ever-fire is already on this machine" (exit 48) in the `targets` log is the
#     exit demo's own check (F19 D-F19-73): it makes such an account, expects the refusal, then
#     removes it. It is in every run, green or red.
#   - the recording-drift gate's requirement `held`, calibration 200 and DEVELOPMENT_TRUST follow
#     the runner's load, whichever job ran first (F20 D-F20-57).
#
# What it removes is what Fire writes at system scope on Linux, by the names the code uses:
#   the engines' account   `ever-fire` (crates/fire-engines/src/account.rs, LINUX_NAME), and its group
#   the system root        /var/lib/ever-fire (crates/fire-state/src/root.rs)
#   the system unit        /etc/systemd/system/ever-fire.service (crates/fire-update/src/service)
#   the exit demo's own    /var/lib/ever-fire-demo, /var/log/ever-fire-demo.log (scripts/demo-m8-linux.sh)
# Each is shown before and after, so a red step later says what the job started from. Run as the
# job's first step and again as its last (`if: always()`):
#
#   - name: Fire's system scope, fresh
#     run: scripts/ci/fresh-system-scope.sh
set -uo pipefail

if [ "$(uname -s)" != Linux ]; then
  echo "not Linux: Fire's system scope here is not this script's"
  exit 0
fi

as_root() { if [ "$(id -u)" -eq 0 ]; then "$@"; else sudo -n "$@"; fi; }

account=ever-fire
paths=(
  /var/lib/ever-fire
  /etc/systemd/system/ever-fire.service
  /var/lib/ever-fire-demo
  /var/log/ever-fire-demo.log
)

show() {
  echo "--- Fire's system scope, $1"
  id "$account" 2>&1 || true
  for path in "${paths[@]}"; do
    if [ -e "$path" ]; then ls -la "$path" 2>&1 | head -n 20; else echo "$path: absent"; fi
  done
}

show "as the job found it"

if id "$account" >/dev/null 2>&1; then
  # An engine a job left running holds the account; userdel refuses an account in use.
  as_root pkill -KILL -u "$account" 2>/dev/null || true
  as_root userdel "$account" || echo "::warning::userdel $account failed"
fi
if getent group "$account" >/dev/null 2>&1; then
  as_root groupdel "$account" || echo "::warning::groupdel $account failed"
fi
for path in "${paths[@]}"; do
  as_root rm -rf -- "$path"
done

show "now"

left=0
if id "$account" >/dev/null 2>&1; then
  echo "::error::the account $account is still there"
  left=1
fi
for path in "${paths[@]}"; do
  if [ -e "$path" ]; then
    echo "::error::$path is still there"
    left=1
  fi
done
exit "$left"

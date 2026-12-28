#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Fire under a real service manager, in a container whose first process is systemd (spec F20,
# D-F20-51; E2E-7 and the machine's restart of E2E-8).
#
#   scripts/e2e/systemd/run.sh <work>
#
# <work> holds what the job built: A, B and R (three releases of this commit, each a folder with
# `fire-<target>` and its release.json, A with `fire-helper-<target>` too), R-real (the program R's
# wrapper runs), keys (the public key B and R are signed with), package (A's package, unpacked) and
# target (the programs' target, one line).
#
# The scenarios are `inside.sh`'s, in this order: the system service registered, started, stopped
# and started; the container restarted, which is a new boot to Fire (`entry.sh`), and the service
# up again by itself; an update committed; an update rolled back; the uninstall; and a person's own
# service through install.sh. Everything goes into the container as files; nothing is mounted.
set -euo pipefail

work="${1:?the folder with A, B, R, R-real, keys, package and target}"
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
for need in A B R R-real keys package target; do
  test -e "$work/$need" || { echo "::error::$work/$need is not there"; exit 1; }
done
image=fire-e2e-systemd
name="fire-e2e-systemd-$$"

docker version --format 'the container daemon: {{.Server.Version}}' \
  || { echo "::error::no container daemon answers this job"; exit 1; }
docker build --quiet --tag "$image" "$here"

# Waits until systemd says the boot has finished. `degraded` is a finished boot with a failed
# unit of the image's, which the scenario's own checks do not depend on; it is printed.
booted() {
  local state=starting
  for _ in $(seq 1 120); do
    state="$(docker exec "$name" systemctl is-system-running 2>/dev/null || true)"
    case "$state" in
      running) return 0 ;;
      degraded)
        docker exec "$name" systemctl list-units --failed --no-pager --plain || true
        return 0
        ;;
    esac
    sleep 1
  done
  echo "::error::the container's systemd did not finish its boot: $state"
  docker logs "$name" 2>&1 | tail -n 40 || true
  return 1
}
inside() {
  echo "::group::$1"
  local status=0
  docker exec "$name" sh /e2e/inside.sh "$1" || status=$?
  echo "::endgroup::"
  if [ "$status" -ne 0 ]; then
    echo "::error::the scenario \"$1\" did not pass (exit $status; its transcript is above)"
    docker exec "$name" journalctl --no-pager --lines 60 --unit ever-fire.service 2>/dev/null || true
    return 1
  fi
}
cleanup() { docker rm --force "$name" > /dev/null 2>&1 || true; }
trap cleanup EXIT

# Privileged, with a control-group namespace of its own: what systemd needs to be the first
# process. The pipeline's runner allows it (spec F20, §9.11).
docker run --detach --name "$name" --privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock "$image" > /dev/null
booted

docker exec "$name" mkdir -p /e2e
for item in A B R R-real keys package target; do
  docker cp "$work/$item" "$name:/e2e/$item"
done
docker cp "$here/inside.sh" "$name:/e2e/inside.sh"

inside system
echo "== the machine restarts =="
docker restart "$name" > /dev/null
booted
inside after-restart
inside update
inside rollback
inside uninstall
inside user
echo "Fire under a real service manager: OK"

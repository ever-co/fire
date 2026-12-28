#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# The M8 Linux demo's machine phases, across a restart of the machine (spec F20, D-F20-51; E2E-8;
# spec F19, D-F19-60): `scripts/demo-m8-linux.sh before-reboot` and `after-reboot`, run on a
# machine that is a container whose first process is systemd (`Dockerfile`, `Dockerfile.build`).
#
#   scripts/e2e/systemd/demo.sh
#
# Run from the checkout, on a machine with a container daemon and the Rust toolchain the
# repository names. The checkout — its history too, since a release names its commit — and that
# toolchain are copied into the container; nothing is mounted. Inside, `before-reboot` builds two
# releases and the fake controller, installs Fire with the system service, starts a setup that
# waits for a restart, writes a unit that runs `after-reboot` at the next boot, and restarts the
# machine. Here the container is then seen to stop, is started again — a new boot to Fire, by
# `entry.sh` — and the unit's run is waited for. The transcript, `/var/log/ever-fire-demo.log`, is
# printed whole, and the step holds it to the demo's own `OK` of `after-reboot`.
#
# Every wait is for something the container or systemd says, each with its bound.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
repo="$(cd "$here/../../.." && pwd)"
image=fire-e2e-systemd
build_image=fire-e2e-systemd-build
name="fire-e2e-demo-$$"
log=/var/log/ever-fire-demo.log

docker version --format 'the container daemon: {{.Server.Version}}' \
  || { echo "::error::no container daemon answers this job"; exit 1; }
docker build --quiet --tag "$image" "$here"
docker build --quiet --tag "$build_image" --build-arg "BASE=$image" --file "$here/Dockerfile.build" "$here"

sysroot="$(rustc --print sysroot)"
[ -x "$sysroot/bin/cargo" ] || { echo "::error::no cargo beside rustc in $sysroot"; exit 1; }
rustc -vV | sed -n 's/^release: /the toolchain copied in: rustc /p'

# What `systemctl is-system-running` says once the boot has finished, within the bound.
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
# The transcript, from the container whether it runs or has stopped.
transcript() { docker cp "$name:$log" - 2>/dev/null | tar -xO 2>/dev/null || true; }
boot_id() { docker exec "$name" cat /proc/sys/kernel/random/boot_id; }
cleanup() { docker rm --force "$name" > /dev/null 2>&1 || true; }
trap cleanup EXIT

docker run --detach --name "$name" --privileged --cgroupns=private --tmpfs /run --tmpfs /run/lock "$build_image" > /dev/null
booted

echo "::group::the toolchain and the checkout, copied in"
docker cp "$sysroot" "$name:/opt/rust"
# On the default path, where the unit that runs `after-reboot` at boot finds them too.
docker exec "$name" sh -c 'for tool in /opt/rust/bin/*; do ln -sf "$tool" "/usr/local/bin/$(basename "$tool")"; done'
docker exec "$name" cargo --version
# Everything the checkout tracks or ignores but the build's own output and installed packages.
tar -C "$repo" --exclude=./target --exclude='./target-*' --exclude=./node_modules --exclude='./apps/*/node_modules' \
  --exclude='./apps/e2e/.browsers' --exclude='./apps/e2e/.state' -cf - . \
  | docker exec -i "$name" sh -c 'mkdir -p /src && tar --no-same-owner -xf - -C /src'
docker exec "$name" git -C /src log -1 --format='the checkout: %H %s'
echo "::endgroup::"

before="$(boot_id)"
echo "the boot before the restart: $before"
echo "::group::before-reboot — the transcript as it is written"
status=0
docker exec --env "FIRE_DEMO_SEQUENCE=${FIRE_DEMO_SEQUENCE:-100}" "$name" /src/scripts/demo-m8-linux.sh before-reboot || status=$?
echo "::endgroup::"
echo "before-reboot ended with $status (the machine restarting ends it from outside)"

# The phase restarts the machine as its last act; before that, it fails on its own.
if ! transcript | grep -q '== the controller restarts the machine =='; then
  echo "::group::the transcript"
  transcript
  echo "::endgroup::"
  echo "::error::before-reboot did not reach the restart (exit $status; the transcript is above)"
  exit 1
fi

# systemd stops the container when it is told to restart a machine it cannot restart.
if ! timeout 300 docker wait "$name" > /dev/null; then
  echo "::error::the container did not stop after systemctl reboot"
  exit 1
fi
echo "the container stopped: the machine went down"
docker start "$name" > /dev/null
booted
after="$(boot_id)"
echo "the boot after the restart: $after"
[ "$before" != "$after" ] || { echo "::error::the same boot after the restart: the container has no boot identity of its own"; exit 1; }

# The unit `before-reboot` wrote runs `after-reboot` at boot: it builds what the fake controller
# needs and runs it, so its run is waited for with a bound of its own.
state=activating
for _ in $(seq 1 360); do
  state="$(docker exec "$name" systemctl is-active ever-fire-demo-resume.service 2>/dev/null || true)"
  case "$state" in
    activating | active) sleep 10 ;;
    *) break ;;
  esac
done
echo "the unit that ran after-reboot: $state"
docker exec "$name" systemctl status --no-pager --lines 0 ever-fire-demo-resume.service 2>/dev/null || true

echo "::group::the transcript, /var/log/ever-fire-demo.log"
transcript
echo "::endgroup::"
if transcript | grep -q '^M8 Linux demo (after-reboot): OK$'; then
  echo "the M8 Linux demo across a restart of the machine: OK"
else
  echo "::error::after-reboot did not end with OK (the transcript is above; the unit says $state)"
  docker exec "$name" journalctl --no-pager --lines 80 --unit ever-fire.service 2>/dev/null || true
  exit 1
fi

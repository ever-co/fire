#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Ever Fire: the M8 exit demo on Linux (spec F19, D-F19-60; the roadmap's M8 exit demo).
#
# A fake controller installs Fire headless at system scope on a clean Linux machine, sets
# automatic risky steps, managed updates and delegated restarts, receives `reboot_required`,
# restarts the machine, sees the run finish, scrapes the metrics and pulls the telemetry cursor,
# makes a data-plane key and registers the endpoint, updates Fire to a newer release and detaches
# — and Fire's dependency graph holds nothing of Ever One.
#
#   scripts/demo-m8-linux.sh local          any machine, no root: what needs neither root nor a
#                                           restart, over the machine's stand-in (the default)
#   scripts/demo-m8-linux.sh container      as root where no service manager runs (the pipeline's
#                                           Linux job): the engines' account made, an engine run
#                                           as it and the account removed; then the real system
#                                           root, the server started by this script as a service
#                                           would start it
#   scripts/demo-m8-linux.sh before-reboot  as root on a clean, throw-away machine with systemd:
#                                           builds, installs with the system service, starts a
#                                           setup that waits for a restart, and restarts the
#                                           machine; a unit runs the next phase at boot
#   scripts/demo-m8-linux.sh after-reboot   the same machine after the restart (run at boot by the
#                                           unit, or by hand)
#
# The machine phases need the source tree and a Rust toolchain on the machine (the fake
# controller is a test of this repository). They change the machine: run them only on a machine
# made for it. The transcript of the machine phases is /var/log/ever-fire-demo.log.
#
# The development flags the service is given in before-reboot are the demo's, not Fire's: on a
# machine with nothing to install, only a knowledge-base release trusted for development can make
# a run need a restart, and such a release reaches only the operating system's stand-in. The
# restart itself, the service at boot and the run it carries on are real.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
phase="${1:-local}"
work="${FIRE_DEMO_DIR:-/var/lib/ever-fire-demo}"
log="/var/log/ever-fire-demo.log"

step() { printf '\n== %s ==\n' "$*"; }
failed=""
miss() { printf 'NOT MET: %s\n' "$*" >&2; failed="${failed}  - $*"$'\n'; }
finish() {
  if [ -n "$failed" ]; then
    printf '\nM8 Linux demo (%s): NOT MET\n%s' "$phase" "$failed"
    exit 1
  fi
  printf '\nM8 Linux demo (%s): OK\n' "$phase"
}

need_root() {
  if [ "$(id -u)" -ne 0 ]; then
    printf 'FAILED: the %s phase runs as root (it installs Fire for the whole machine)\n' "$phase" >&2
    exit 1
  fi
}

# The controller's half, one scenario of the fake controller for the phase.
controller() {
  local test="$1"
  printf '$ FIRE_DEMO_PHASE=%s cargo test -p fire-fake-controller --test linux_demo -- --ignored --exact %s\n' "$phase" "$test"
  (cd "$here" && FIRE_DEMO_PHASE="$phase" FIRE_DEMO_DIR="$work" \
    cargo test --locked -p fire-fake-controller --test linux_demo -- --ignored --exact "$test" --nocapture)
}

# The dependency graph and the vocabulary hold nothing of a controller (spec F19, D-F19-29).
independence() {
  step "Fire's dependency graph holds nothing of Ever One (D-F19-29)"
  printf '$ cargo test -p fire-cli --test independence\n'
  if ! (cd "$here" && cargo test --locked -p fire-cli --test independence); then
    miss "the dependency-graph or vocabulary test failed (see above)"
  fi
  if (cd "$here" && cargo tree --locked -p fire-cli -e normal --prefix none) | grep -i 'ever[-_]one'; then
    miss "a package named for Ever One is in fire-cli's graph"
  fi
}

# Builds `fire` (release) as version $1 into $2, and its release document, unsigned or signed.
build_release() {
  local version="$1" sequence="$2" dist="$3"
  local target
  target="$(rustc -vV | sed -n 's/^host: //p')"
  (cd "$here" && FIRE_BUILD_VERSION="$version" cargo build --release --locked -p fire-cli -p fire-helper)
  mkdir -p "$dist"
  cp "$here/target/release/fire" "$dist/fire-$target"
  cp "$here/target/release/fire-helper" "$dist/fire-helper-$target"
  (cd "$here" && cargo xtask release-manifest --dist "$dist" --channel edge \
    --commit "$(git -C "$here" rev-parse HEAD)" --sequence "$sequence" --version "$version")
}

case "$phase" in
  local)
    step "build fire and its launcher, which the fake controller places"
    (cd "$here" && cargo build --locked -p fire-cli -p fire-launch)
    step "the fake controller: the demo's steps over the machine's stand-in, FC-1 at system scope, FC-7 applied, and the rest"
    printf '$ cargo test -p fire-fake-controller\n'
    if ! (cd "$here" && cargo test --locked -p fire-fake-controller); then
      miss "a scenario of the fake controller failed (see above)"
    fi
    step "a restart the controller makes, carried on by the server (FC-4 over the path's development release)"
    if ! (cd "$here" && cargo test --locked -p fire-cli --test path -- a_restart_the_controller_makes); then
      miss "FC-4 failed (see above)"
    fi
    independence
    printf '\nWaiting for a machine: the real system service at boot and the real restart\n'
    printf '(scripts/demo-m8-linux.sh before-reboot, then after-reboot, as root on a throw-away machine).\n'
    finish
    ;;

  container)
    need_root
    step "build fire (release) and place it as a controller's installer places it"
    fire="${FIRE_BIN:-}"
    if [ -z "$fire" ]; then
      (cd "$here" && cargo build --release --locked -p fire-cli)
      fire="$here/target/release/fire"
    fi
    target="$("$fire" version --json | sed -n 's/.*"target": *"\([^"]*\)".*/\1/p')"
    version="$("$fire" version --json | sed -n 's/.*"version": *"\([^"]*\)".*/\1/p')"
    prefix="$work/usr-local"
    rm -rf "$work" && mkdir -p "$prefix/bin" "$prefix/share/ever-fire" "$work/dist"
    install -m 0755 "$fire" "$prefix/bin/fire"
    cp "$fire" "$work/dist/fire-$target"
    (cd "$here" && cargo xtask release-manifest --dist "$work/dist" --channel edge \
      --commit "$(git -C "$here" rev-parse HEAD)" --sequence 1 --version "$version")
    cp "$work/dist/release.json" "$prefix/share/ever-fire/release.json"
    [ -d /var/lib/ever-fire ] && { printf 'FAILED: /var/lib/ever-fire exists: this phase wants a machine without Fire\n' >&2; exit 1; }
    getent passwd ever-fire > /dev/null && { printf 'FAILED: the account ever-fire exists: this phase wants a machine without it\n' >&2; exit 1; }

    step "engines under an account of their own (F19 D-F19-61 ... D-F19-64, D-F19-69, D-F19-71, D-F19-74): made by the install in a card's device groups, an engine and a run step run as it, removed by the uninstall"
    # A card's device groups, as a machine with an AMD or Intel card has them: made here where
    # the image has none, so that the install finds both (F19 D-F19-74).
    for group in render video; do
      getent group "$group" > /dev/null || /usr/sbin/groupadd --system "$group"
      getent group "$group"
    done
    printf '$ fire install --scope system --method script --release ... --unsigned --headless --no-service\n'
    if first="$("$prefix/bin/fire" install --scope system --method script \
      --release "$prefix/share/ever-fire/release.json" --unsigned --headless --no-service --json)"; then
      printf '%s\n' "$first"
      case "$first" in
        *'"device_groups":["render","video"]'*) ;;
        *) miss "the install's document does not say the engines' account is in render and video" ;;
      esac
    else
      miss "the system install for the engines' account failed (see above)"
    fi
    if getent passwd ever-fire; then
      id ever-fire
      in_groups=" $(id -nG ever-fire) "
      for group in render video; do
        case "$in_groups" in
          *" $group "*) ;;
          *) miss "the engines' account is not in the card's device group $group" ;;
        esac
      done
      engine_test=in_a_container_an_engine_runs_as_its_account_and_reaches_its_own_folders_only
      printf '$ FIRE_DEMO_PHASE=container cargo test -p fire-engines --test supervisor -- --ignored --exact %s\n' "$engine_test"
      if ! (cd "$here" && FIRE_DEMO_PHASE=container \
        cargo test --locked -p fire-engines --test supervisor -- --ignored --exact "$engine_test" --nocapture); then
        miss "an engine of a system root did not run as ever-fire, or reached beyond its own folders (see above)"
      fi
      # What Fire does to the account's folders it does to what it opened, never to what a link
      # put in an entry's place names (F19 D-F19-76): each act, tried here as root with the
      # account itself, a link swapped in between the act's look and its change.
      printf '$ FIRE_DEMO_PHASE=container cargo test -p fire-engines --lib -- account::modes::tests\n'
      if ! (cd "$here" && FIRE_DEMO_PHASE=container \
        cargo test --locked -p fire-engines --lib -- account::modes::tests --nocapture); then
        miss "an act on the account's folders changed what a link names, or was not tried as root with the account (see above)"
      fi
      # Where the kernel refuses to set a child's groups and would still change its user, the
      # start is refused: nothing runs as ever-fire in root's groups (F10 D-F10-113, A-F19-39).
      groups_test=in_a_container_a_start_whose_groups_the_kernel_refuses_changes_no_user
      printf '$ FIRE_DEMO_PHASE=container cargo test -p fire-engines --test launch -- --ignored --exact %s\n' "$groups_test"
      if ! (cd "$here" && FIRE_DEMO_PHASE=container \
        cargo test --locked -p fire-engines --test launch -- --ignored --exact "$groups_test" --nocapture); then
        miss "a start whose groups the kernel refused was not refused, or its user could not be changed at all (see above)"
      fi
      step_test=in_a_container_a_step_runs_as_the_account_and_reaches_its_own_folder_only
      printf '$ FIRE_DEMO_PHASE=container cargo test -p fire-recipe --test exec -- --ignored --exact %s\n' "$step_test"
      if ! (cd "$here" && FIRE_DEMO_PHASE=container \
        cargo test --locked -p fire-recipe --test exec -- --ignored --exact "$step_test" --nocapture); then
        miss "a run step of a system root did not run as ever-fire, or reached beyond its own folder (see above)"
      fi
      # Installed again, the account that is there is checked from the user database and
      # adopted; the record keeps that an install made it, so the uninstall below removes it
      # (F19 D-F19-73).
      printf '$ fire install --scope system ... again: the account there is checked and kept as made\n'
      if again="$("$prefix/bin/fire" install --scope system --method script \
        --release "$prefix/share/ever-fire/release.json" --unsigned --headless --no-service --json)"; then
        printf '%s\n' "$again"
        case "$again" in
          *'"made":false,"name":"ever-fire"'*) ;;
          *) miss "a second system install did not adopt the engines' account it found" ;;
        esac
      else
        miss "a second system install refused the engines' account an install made (see above)"
      fi
    else
      miss "fire install --scope system did not make the engines' account ever-fire"
    fi
    printf '$ fire uninstall --scope system --headless --purge --purge-models --yes\n'
    if ! "$prefix/bin/fire" uninstall --scope system --headless --purge --purge-models --yes --json; then
      miss "the system uninstall after the engines' account failed (see above)"
    fi
    if getent passwd ever-fire; then
      miss "fire uninstall --scope system left the engines' account ever-fire"
    fi
    if [ -e /var/lib/ever-fire ]; then
      miss "the system root is still there after the uninstall with --purge-models"
      rm -rf /var/lib/ever-fire
    fi

    step "the fake controller: install at system scope, read, scrape, key, endpoint, update, detach, uninstall"
    export FIRE_DEMO_FIRE="$prefix/bin/fire" FIRE_DEMO_RELEASE="$prefix/share/ever-fire/release.json"
    if ! controller in_a_container; then
      miss "the controller's half failed in the container (see above)"
    fi
    [ -e /var/lib/ever-fire/fire.json ] && miss "the system root is still there after the uninstall"
    getent passwd ever-fire > /dev/null && miss "the engines' account is still there after the controller's uninstall"

    step "an account of the engines' name that can sign in is refused, and kept (F19 D-F19-73)"
    /usr/sbin/useradd --system --no-create-home --shell /bin/sh ever-fire
    printf '$ fire install --scope system ... over an ever-fire whose shell signs in\n'
    refused=0
    "$prefix/bin/fire" install --scope system --method script --release "$prefix/share/ever-fire/release.json" \
      --unsigned --headless --no-service --json || refused=$?
    if [ "$refused" -ne 48 ]; then
      miss "an account of the engines' name with a shell that signs in was not refused with exit 48 (exit $refused)"
    fi
    getent passwd ever-fire > /dev/null || miss "the refused install removed an account it did not make"
    /usr/sbin/userdel ever-fire
    rm -rf /var/lib/ever-fire
    rm -rf "$work"
    finish
    ;;

  before-reboot)
    need_root
    [ "$(cat /proc/1/comm 2>/dev/null)" = "systemd" ] || { printf 'FAILED: systemd is not this machine'"'"'s init\n' >&2; exit 1; }
    exec > >(tee -a "$log") 2>&1
    [ -e /var/lib/ever-fire ] && { printf 'FAILED: /var/lib/ever-fire exists: this phase wants a clean machine\n' >&2; exit 1; }
    mkdir -p "$work" && chmod 0700 "$work"
    sequence="${FIRE_DEMO_SEQUENCE:-100}"
    version_a="$(cd "$here" && cargo xtask version --channel edge --sequence "$sequence")"
    version_b="$(cd "$here" && cargo xtask version --channel edge --sequence $((sequence + 1)))"

    step "release B, newer, signed with a key made here; then release A, the one installed"
    build_release "$version_b" $((sequence + 1)) "$work/B"
    (cd "$here" && cargo xtask keygen --role dev --name demo --out "$work/keys" --seed-file "$work/seed")
    (cd "$here" && FIRE_DEMO_KEY="$(cat "$work/seed")" cargo xtask sign --document "$work/B/release.json" --sign-key-env FIRE_DEMO_KEY)
    build_release "$version_a" "$sequence" "$work/A"
    target="$(rustc -vV | sed -n 's/^host: //p')"

    step "place A as a controller's installer places it"
    install -m 0755 "$work/A/fire-$target" /usr/local/bin/fire
    install -d /usr/libexec/ever-fire /usr/local/share/ever-fire
    install -m 0755 "$work/A/fire-helper-$target" /usr/libexec/ever-fire/fire-helper
    cp "$work/A/release.json" /usr/local/share/ever-fire/release.json

    step "the development release, stand-in engine and operating system's stand-in (the path's recorder)"
    fixture="$work/fixture"
    rm -rf "$fixture"
    (cd "$here" && FIRE_RECORD_FIXTURE="$fixture" FIRE_RECORD_ELEVATED=1 \
      cargo test --locked -p fire-cli --test path -- --ignored --exact the_recorders_fixture --nocapture) \
      > "$work/recorder.log" 2>&1 &
    recorder=$!
    # The recorder says FIXTURE once every file of the folder is written.
    until grep -q '^FIXTURE ' "$work/recorder.log" 2>/dev/null; do
      kill -0 "$recorder" 2>/dev/null || { cat "$work/recorder.log"; printf 'FAILED: the recorder ended without a fixture\n' >&2; exit 1; }
      sleep 1
    done
    # The stand-in's boot follows the machine's own, so the real restart is the one it sees.
    ln -sf /proc/sys/kernel/random/boot_id "$fixture/os/boot"
    touch "$fixture/stop"
    wait "$recorder" || true

    step "the service's development flags (a drop-in of the demo's; Fire writes the unit itself)"
    install -d /etc/systemd/system/ever-fire.service.d
    cat > /etc/systemd/system/ever-fire.service.d/10-demo.conf <<UNIT
[Service]
ExecStart=
ExecStart=/usr/local/bin/fire serve --scope system --state-dir /var/lib/ever-fire --kb-source $fixture/bundle --kb-keys $fixture/keys --artifact-source $fixture/source --os-standin $fixture/os --profile $fixture/profile.json
UNIT

    step "the fake controller: install at system scope with the service, the policy, a setup that waits for a restart"
    address="${FIRE_DEMO_ADDRESS:-$(ip -4 -o addr show scope global | awk '{print $4}' | cut -d/ -f1 | head -n 1)}"
    export FIRE_DEMO_ADDRESS="$address" FIRE_DEMO_FIXTURE="$fixture"
    if ! controller before_the_reboot; then
      miss "the controller's half before the restart failed (see above)"
      finish
    fi

    step "a unit that runs the next phase once the machine is back"
    cargo_bin="$(dirname "$(command -v cargo)")"
    cat > /etc/systemd/system/ever-fire-demo-resume.service <<UNIT
[Unit]
Description=Ever Fire M8 Linux demo, after the restart
After=ever-fire.service network-online.target
Wants=network-online.target

[Service]
Type=oneshot
Environment=PATH=$cargo_bin:/usr/local/bin:/usr/bin:/bin
Environment=HOME=$HOME
Environment=FIRE_DEMO_DIR=$work
Environment=FIRE_DEMO_RELEASE_B=$work/B
Environment=FIRE_DEMO_KEYS=$work/keys
Environment=FIRE_DEMO_VERSION_B=$version_b
ExecStart=$here/scripts/demo-m8-linux.sh after-reboot

[Install]
WantedBy=multi-user.target
UNIT
    systemctl daemon-reload
    systemctl enable ever-fire-demo-resume.service
    step "the controller restarts the machine"
    printf 'the transcript goes on in %s after the restart\n' "$log"
    systemctl reboot
    ;;

  after-reboot)
    need_root
    exec > >(tee -a "$log") 2>&1
    systemctl disable ever-fire-demo-resume.service >/dev/null 2>&1 || true
    export FIRE_DEMO_RELEASE_B="${FIRE_DEMO_RELEASE_B:-$work/B}" FIRE_DEMO_KEYS="${FIRE_DEMO_KEYS:-$work/keys}"
    step "the run carried on by the service at boot; read, scrape, key, endpoint, update to B, detach, uninstall"
    if ! controller after_the_reboot; then
      miss "the controller's half after the restart failed (see above)"
    fi
    rm -f /etc/systemd/system/ever-fire.service.d/10-demo.conf /etc/systemd/system/ever-fire-demo-resume.service
    systemctl daemon-reload || true
    independence
    finish
    ;;

  *)
    printf 'usage: %s [local|container|before-reboot|after-reboot]\n' "$0" >&2
    exit 2
    ;;
esac

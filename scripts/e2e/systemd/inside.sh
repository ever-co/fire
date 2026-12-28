#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# Fire under a real service manager (spec F20, D-F20-51): what `run.sh` runs inside the container
# of `Dockerfile`, as root, one phase at a time. It runs on any machine whose first process is
# systemd; it changes that machine, so it is run only on one made for it.
#
#   sh /e2e/inside.sh <system|after-restart|update|rollback|uninstall|user>
#
# /e2e holds what `run.sh` copied in: A, B and R (three releases of this commit, each with its
# release.json; R's program passes an update's preflight and cannot serve), `keys` (the public
# key B and R are signed with), `package` (A's package, as the installer takes it), `target`
# (the programs' target) and this script.
set -eu

phase="${1:?a phase}"
target="$(cat /e2e/target)"
unit=ever-fire.service
root=/var/lib/ever-fire

say() { printf '\n== %s ==\n' "$*"; }
fail() { printf '::error::%s\n' "$*"; exit 1; }
[ "$(cat /proc/1/comm)" = systemd ] || fail "systemd is not this machine's first process"

# The version a release's document names.
version_of() { sed -n 's/.*"version": *"\([^"]*\)".*/\1/p' "/e2e/$1/release.json" | head -n 1; }
# `fire --version` says "fire <version> …".
running_version() { /usr/local/bin/fire --version | cut -d ' ' -f 2; }
active() { systemctl is-active --quiet "$unit"; }
# The newest line of the update's history.
last_update() { tail -n 1 "$root/update/history.jsonl"; }
# A release's sequence, as its document names it.
sequence_of() { jq -r '.sequence' "/e2e/$1/release.json"; }
main_pid() { systemctl show --property MainPID --value "$unit"; }
# The server of the root, asked as any client of its API is, with the root's admin token.
api() {
  method="$1"
  path="$2"
  shift 2
  curl --silent --show-error --max-time 30 --request "$method" \
    --header "Authorization: Bearer $(cat "$root/admin.token")" \
    "$@" "http://127.0.0.1:3473/fire/v1$path"
}
# A command to the server, answered with its status code last: a body is sent as JSON, and no
# body as none. Not named `command`, which would hide the shell's own.
post() {
  path="$1"
  shift
  if [ "$#" -gt 0 ]; then
    api POST "$path" --header 'Content-Type: application/json' --data "$1" --write-out ' %{http_code}'
  else
    api POST "$path" --header 'Content-Length: 0' --write-out ' %{http_code}'
  fi
}
served_version() { api GET /status | jq -r '.version'; }
# Whether the service answers within the bound: a restart takes a moment.
serving() {
  tries=0
  until api GET /status > /dev/null 2>&1; do
    tries=$((tries + 1))
    [ "$tries" -le 60 ] || return 1
    sleep 1
  done
}
# The server checks its folder, says the release is available, and applies it on probation.
apply_through_the_server() {
  sequence="$1"
  checked="$(post /update/check)"
  echo "check: $checked"
  case "$checked" in
    *' 200' | *' 202') ;;
    *) fail "the server refused the check" ;;
  esac
  tries=0
  until [ "$(api GET /update | jq -r '.available.sequence // empty')" = "$sequence" ]; do
    tries=$((tries + 1))
    [ "$tries" -le 120 ] || { api GET /update; echo; fail "the server never offered release $sequence"; }
    sleep 1
  done
  applied_at="$(date -u +%s)"
  echo "applied at $(date -u +%H:%M:%S)"
  answer="$(post /update/apply "{\"sequence\": $sequence}")"
  echo "$answer"
  case "$answer" in
    *' 202') ;;
    *) fail "the server did not take the apply of release $sequence" ;;
  esac
}
# What the watchdog of a release said: it runs as a transient unit of its own (D-F17-41), and
# prints what it saw of the server while it waited (D-F17-78).
watchdog_said() {
  echo "-- the watchdog of release $1 --"
  journalctl --no-pager --output short-precise --lines 60 --unit "ever-fire-update-$1" || true
}
# Waits until the history has a line for the release: the watchdog's commit or its rollback.
# Its bound is the probation's, `updates.health_timeout_seconds` (300), and a minute more. What
# the watchdog said is printed either way, so that every run shows how long each step took.
landed() {
  sequence="$1"
  tries=0
  until tail -n 1 "$root/update/history.jsonl" 2> /dev/null | jq -e --argjson s "$sequence" '.sequence == $s' > /dev/null 2>&1; do
    tries=$((tries + 1))
    if [ "$tries" -gt 360 ]; then
      watchdog_said "$sequence"
      echo "-- the service --"
      journalctl --no-pager --output short-precise --lines 40 --unit "$unit" || true
      echo "-- the probation: $(cat "$root/update/watch.json" 2> /dev/null || echo none)"
      fail "no outcome for release $sequence"
    fi
    sleep 1
  done
  echo "the outcome landed at $(date -u +%H:%M:%S)"
  watchdog_said "$sequence"
  service_said
}
# What the service manager and the servers said since the apply: when each program ended, how,
# and when the next one listened.
service_said() {
  echo "-- the service since the apply --"
  journalctl --no-pager --output short-precise --unit "$unit" --since "@${applied_at:-0}" 2> /dev/null \
    | grep -E 'systemd\[|listening on|exited|refus|error' | head -n 40 || true
}

case "$phase" in
  system)
    say "release A, placed as an installer places it for the whole machine"
    install -m 0755 "/e2e/A/fire-$target" /usr/local/bin/fire
    install -d /usr/libexec/ever-fire /usr/local/share/ever-fire
    install -m 0755 "/e2e/A/fire-helper-$target" /usr/libexec/ever-fire/fire-helper
    cp /e2e/A/release.json /usr/local/share/ever-fire/release.json

    say "fire install --scope system registers the unit and starts it"
    fire install --scope system --method script --release /usr/local/share/ever-fire/release.json --unsigned --json
    [ -f "/etc/systemd/system/$unit" ] || fail "no /etc/systemd/system/$unit was written"
    systemctl --no-pager --lines 0 status "$unit" || true
    active || fail "$unit is not active after the install"
    systemctl is-enabled --quiet "$unit" || fail "$unit is not enabled, so it would not start at boot"
    fire service status --scope system --json
    fire status --scope system --json > /e2e/status.json || fail "fire status does not answer"
    head -c 400 /e2e/status.json; echo

    say "stopped and started by fire service"
    fire service stop --scope system --json
    active && fail "$unit is still active after fire service stop"
    fire service start --scope system --json
    active || fail "$unit is not active after fire service start"

    say "stopped and started by systemctl"
    systemctl stop "$unit"
    active && fail "$unit is still active after systemctl stop"
    systemctl start "$unit"
    active || fail "$unit is not active after systemctl start"
    fire service status --scope system --json

    cat /proc/sys/kernel/random/boot_id > /e2e/boot-before
    echo "OK system"
    ;;

  after-restart)
    say "after a restart of the machine the service is up again by itself"
    before="$(cat /e2e/boot-before)"
    now="$(cat /proc/sys/kernel/random/boot_id)"
    echo "the boot before: $before; this boot: $now"
    [ "$before" != "$now" ] || fail "this is the same boot: the container has no boot identity of its own"
    # Nothing here starts it: `run.sh` waited for the boot to finish, and the unit is enabled.
    active || { systemctl --no-pager status "$unit" || true; fail "$unit did not come up at boot"; }
    fire service status --scope system --json
    echo "OK after-restart"
    ;;

  update)
    # An update is applied by the server, which puts it on probation: the watchdog — the release
    # before — restarts the service and commits the release once its program serves, or puts the
    # one before back (spec F17, D-F17-41, D-F17-64). From the command line the preflight is the
    # whole check and nothing restarts the service (D-F17-58), so the command line is not what is
    # tested here. The server reads the test's releases from a folder through its development
    # flags (D-F17-76), which the unit is given by a drop-in of the test's.
    say "the service started with the update's folder, as a test gives it"
    rm -rf /e2e/source
    cp -r /e2e/B /e2e/source
    install -d "/etc/systemd/system/$unit.d"
    printf '%s\n' '[Service]' 'ExecStart=' \
      'ExecStart=/usr/local/bin/fire serve --scope system --update-source /e2e/source --update-keys /e2e/keys' \
      > "/etc/systemd/system/$unit.d/10-e2e.conf"
    systemctl daemon-reload
    systemctl restart "$unit"
    serving || fail "$unit does not answer with the update's folder"
    a="$(served_version)"
    b="$(version_of B)"
    say "an update committed: $a to $b, through the server, with the service running"
    pid_before="$(main_pid)"
    apply_through_the_server "$(sequence_of B)"
    landed "$(sequence_of B)"
    last_update
    last_update | grep -q '"outcome": *"committed"' || { watchdog_said "$(sequence_of B)"; fail "the update's history does not say committed"; }
    serving || fail "$unit does not answer after the update"
    [ "$(served_version)" = "$b" ] || fail "the service answers as $(served_version), not $b"
    [ "$(running_version)" = "$b" ] || fail "the program is $(running_version), not $b"
    [ "$(main_pid)" != "$pid_before" ] || fail "the service was not restarted: its process is still $pid_before"
    echo "OK update"
    ;;

  rollback)
    b="$(served_version)"
    r="$(version_of R)"
    say "an update rolled back: $r passes the preflight and cannot serve, so $b is put back"
    rm -rf /e2e/source
    cp -r /e2e/R /e2e/source
    apply_through_the_server "$(sequence_of R)"
    landed "$(sequence_of R)"
    last_update
    last_update | grep -q '"outcome": *"rolled_back"' || { watchdog_said "$(sequence_of R)"; fail "the update's history does not say rolled_back"; }
    serving || fail "$unit does not answer after the rollback"
    [ "$(served_version)" = "$b" ] || fail "the service answers as $(served_version), not $b again"
    [ "$(running_version)" = "$b" ] || fail "the program is $(running_version), not $b again"
    say "the unit's own command line again"
    rm -rf "/etc/systemd/system/$unit.d"
    systemctl daemon-reload
    systemctl restart "$unit"
    serving || fail "$unit does not answer with its own command line"
    echo "OK rollback"
    ;;

  uninstall)
    say "uninstalled: the unit is gone"
    fire uninstall --scope system --yes --json
    [ ! -e "/etc/systemd/system/$unit" ] || fail "/etc/systemd/system/$unit is left"
    active && fail "$unit is still active after the uninstall"
    echo "OK uninstall"
    ;;

  user)
    say "a person's own service: an account with a session of its own, and install.sh"
    id person > /dev/null 2>&1 || useradd --create-home --shell /bin/sh person
    loginctl enable-linger person
    uid="$(id -u person)"
    # The session is started for the account by the service manager; it is waited for, with a bound.
    tries=0
    until systemctl is-active --quiet "user@$uid.service" && [ -d "/run/user/$uid" ]; do
      tries=$((tries + 1))
      [ "$tries" -le 60 ] || fail "person has no session of their own"
      sleep 1
    done
    # The account's own folder, as the system's account database names it: nothing here says where it is.
    home="$(getent passwd person | cut -d: -f6)"
    [ -n "$home" ] && [ -d "$home" ] || fail "the account person has no folder of its own"
    cp -r /e2e/package "$home/package"
    chown -R person: "$home/package"
    as_person() { runuser -u person -- env "HOME=$home" "XDG_RUNTIME_DIR=/run/user/$uid" "PATH=$home/.local/bin:/usr/bin:/bin" "$@"; }
    as_person sh "$home/package/install.sh" --unsigned
    [ -f "$home/.config/systemd/user/$unit" ] || fail "no user unit was written"
    as_person systemctl --user is-active --quiet "$unit" || fail "the user's $unit is not active after install.sh"

    say "started, stopped, started"
    as_person fire service stop --json
    as_person systemctl --user is-active --quiet "$unit" && fail "the user's $unit is still active after fire service stop"
    as_person fire service start --json
    as_person systemctl --user is-active --quiet "$unit" || fail "the user's $unit is not active after fire service start"
    as_person fire service status --json

    say "uninstalled: the user unit is gone"
    as_person sh "$home/package/install.sh" --uninstall
    [ ! -e "$home/.config/systemd/user/$unit" ] || fail "the user unit is left"
    echo "OK user"
    ;;

  *) fail "no phase $phase" ;;
esac

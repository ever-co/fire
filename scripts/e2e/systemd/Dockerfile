# SPDX-License-Identifier: Apache-2.0
# A machine with a real service manager, as a container (spec F20, D-F20-51): systemd is its
# first process, with D-Bus and polkit, and a boot identity of its own at every start
# (`entry.sh`). Ubuntu 24.04, the image the package step pins, by digest.
#
# Built by `scripts/e2e/systemd/run.sh`; it holds nothing of Fire, which is copied in when a
# scenario runs.
FROM ubuntu@sha256:73b999393d07f2bf65a40373778a44dc9a6d54ad7718d29247d8ff9413c4d6a8
RUN apt-get update \
 && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
      systemd systemd-sysv dbus dbus-user-session polkitd libpam-systemd ca-certificates curl jq \
 && rm -rf /var/lib/apt/lists/*
COPY entry.sh /usr/local/sbin/fire-e2e-entry
RUN chmod 0755 /usr/local/sbin/fire-e2e-entry
# What systemd takes as "power off".
STOPSIGNAL SIGRTMIN+3
CMD ["/usr/local/sbin/fire-e2e-entry"]

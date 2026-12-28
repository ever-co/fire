#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
# The first thing the container of `Dockerfile` runs (spec F20, D-F20-51): it gives the container a
# boot identity of its own, and then becomes systemd.
#
# A container shares its kernel with its host, and with it the kernel's identifier of the boot
# (`/proc/sys/kernel/random/boot_id`), which stays the same when the container is restarted. Fire
# tells one boot from the next by that identifier. So each start of the container puts a new one
# over the kernel's, and a restart of the container is to Fire what a restart is to a machine.
set -eu
identity=/etc/fire-e2e-boot-id
cat /proc/sys/kernel/random/uuid > "$identity"
mount --bind "$identity" /proc/sys/kernel/random/boot_id
exec /sbin/init

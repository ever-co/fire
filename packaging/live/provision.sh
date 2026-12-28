#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Run only inside this builder's private mount namespace.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
build=$(realpath "${1:?bootstrap directory}")
[[ $EUID == 0 && -f $build/.bootstrap-complete && -f $build/root/etc/debian_version && $build != / ]]
if [[ ${FIRE_PRIVATE_MOUNTS:-} != 1 ]]; then
  exec unshare -m --propagation private env FIRE_PRIVATE_MOUNTS=1 bash "$here/provision.sh" "$build"
fi
root="$build/root"
mount -t proc proc "$root/proc"
mount -t sysfs -o ro sysfs "$root/sys"
mount --rbind /dev "$root/dev"
printf '#!/bin/sh\nexit 101\n' > "$root/usr/sbin/policy-rc.d"
chmod 755 "$root/usr/sbin/policy-rc.d"
cat > "$root/etc/apt/sources.list" <<'LIST'
deb https://deb.debian.org/debian trixie main non-free-firmware
deb https://deb.debian.org/debian trixie-updates main non-free-firmware
deb https://deb.debian.org/debian-security trixie-security main non-free-firmware
LIST
export DEBIAN_FRONTEND=noninteractive LC_ALL=C
printf 'Acquire::Retries "5";\nAcquire::Languages "none";\n' > "$root/etc/apt/apt.conf.d/90firelive"
chroot "$root" apt-get -o APT::Update::Error-Mode=any update
mapfile -t packages < <(sed 's/#.*//' "$here/packages" | tr ' ' '\n' | sed '/^$/d')
chroot "$root" apt-get --no-install-recommends --no-remove -y install "${packages[@]}"
chroot "$root" dpkg-query -W -f='${Package}\t${Version}\n' > "$build/packages.tsv"
touch "$build/.packages-complete"

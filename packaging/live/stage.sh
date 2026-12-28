#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
# Create a clean OS tree in a fresh directory. Only the private namespace sees chroot mounts.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
build=$(realpath "${1:?provisioned directory}")
out=$(realpath -m "${2:?new OS staging directory}")
[[ $EUID == 0 && -f $build/.packages-complete && ! -e $out ]]
if [[ ${FIRE_PRIVATE_MOUNTS:-} != 1 ]]; then
  exec unshare -m --propagation private env FIRE_PRIVATE_MOUNTS=1 bash "$here/stage.sh" "$build" "$out"
fi
mkdir "$out"
root="$out/root"
mkdir "$root"
rsync -aH --numeric-ids --exclude=/etc/machine-id --exclude=/var/lib/dbus/machine-id \
  --exclude=/etc/resolv.conf --exclude=/etc/hostname --exclude=/etc/hosts \
  --exclude=/usr/sbin/policy-rc.d --exclude='/var/log/*' --exclude='/var/cache/apt/*' \
  --exclude='/var/lib/apt/lists/*' --exclude=/var/lib/systemd/random-seed \
  --exclude='/var/lib/NetworkManager/*' --exclude='/run/*' --exclude='/tmp/*' \
  --exclude='/dev/*' --exclude='/sys/*' --exclude='/proc/*' "$build/root/" "$root/"
mount -t proc proc "$root/proc"
mount -t sysfs -o ro sysfs "$root/sys"
mount --rbind /dev "$root/dev"
printf 'fire-live\n' >"$root/etc/hostname"
printf '127.0.0.1 localhost\n127.0.1.1 fire-live\n::1 localhost ip6-localhost\n' >"$root/etc/hosts"
ln -s /run/NetworkManager/resolv.conf "$root/etc/resolv.conf"
touch "$root/etc/machine-id"
printf '# Fire Live has no host mounts.\n' > "$root/etc/fstab"
chroot "$root" useradd --create-home --shell /bin/bash --groups audio,video,render,netdev fire
chroot "$root" passwd -l root
install -m 0644 "$here/profile" "$root/home/fire/.profile"
chown --reference="$root/home/fire" "$root/home/fire/.profile"
install -m 0755 "$here/init-hook" "$root/etc/initramfs-tools/hooks/fire"
install -m 0755 "$here/firelive" "$root/etc/initramfs-tools/scripts/firelive"
printf 'overlay\nsquashfs\nfuse\nsd_mod\nusb_storage\nuas\nxhci_pci\nehci_pci\n' >> "$root/etc/initramfs-tools/modules"
printf 'RESUME=none\n' > "$root/etc/initramfs-tools/conf.d/resume"
units="$root/etc/systemd/system"
mkdir -p "$units/getty@tty1.service.d"
cat > "$units/getty@tty1.service.d/fire.conf" <<'UNIT'
[Unit]
Wants=fire-media.service
After=fire-media.service
[Service]
ExecStart=
ExecStart=-/sbin/agetty --autologin fire --noclear %I linux
UNIT
install -m 0644 "$here/fire-media.service" "$units/fire-media.service"
ln -s ../fire-media.service "$units/multi-user.target.wants/fire-media.service"
for unit in NetworkManager-wait-online.service serial-getty@ttyS0.service apt-daily.timer apt-daily-upgrade.timer e2scrub_all.timer e2scrub_reap.service fstrim.timer; do
  ln -s /dev/null "$units/$unit"
done
# No automated partition mounting, service exposure or passwordless root shell.
printf '[Journal]\nStorage=volatile\nRuntimeMaxUse=32M\n' > "$out/journal.conf"
install -Dm0644 "$out/journal.conf" "$root/etc/systemd/journald.conf.d/10-live.conf"
install -Dm0644 "$build/packages.tsv" "$root/usr/share/doc/fire-live/packages.tsv"
kernel=$(basename "$(find "$root/boot" -name 'vmlinuz-*' -print -quit)")
chroot "$root" update-initramfs -u -k "${kernel#vmlinuz-}"
cp "$root/boot/$kernel" "$out/vmlinuz"
cp "$root/boot/initrd.img-${kernel#vmlinuz-}" "$out/initrd.img"
chroot "$root" lsinitramfs "/boot/initrd.img-${kernel#vmlinuz-}" > "$out/initrd.files"
grep -q 'scripts/firelive$' "$out/initrd.files"
touch "$out/.stage-complete"

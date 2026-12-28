#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Exercise the actual Linux Creator in KVM. No host device argument or passthrough."""
import argparse
import gzip
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import socket
import stat
import subprocess
import time

from media import BASE, MIB

# This script only exists in the ephemeral test initramfs. The per-run serial is
# baked into the test and matched against the sole USB disk's own sysfs ancestor.
SCRIPT = r"""
mountroot() {
    exec >/dev/ttyS0 2>&1
    trap 'echo "Writer VM: FAIL"; poweroff -f' EXIT
    set -eu
    [ "$(cat /sys/class/dmi/id/sys_vendor)" = QEMU ]
    for m in virtio_blk xhci_pci sd_mod usb_storage ext4; do modprobe "$m"; done
    for n in $(seq 1 45); do
        if [ -b /dev/vda ] && [ -b /dev/sda ]; then break; fi
        sleep 1
    done
    udevadm settle --timeout=15
    [ "$(cat /sys/block/vda/ro)" = 1 ]
    [ "$(cat /sys/block/sda/removable)" = 1 ]
    [ "$(cat /sys/block/sda/size)" = 31250000 ]
    [ "$(echo /sys/block/sd*)" = /sys/block/sda ]
    p=$(readlink -f /sys/block/sda)
    while [ ! -f "$p/idVendor" ]; do
        [ "$p" != / ] && [ -n "$p" ] || exit 1
        p=$(dirname "$p")
    done
    [ "$(cat "$p/serial")" = @SERIAL@ ]
    [ "$(cat /sys/block/sda/device/vendor | tr -d ' ')" = QEMU ]
    head -c 1048576 /dev/sda >/run/blank
    head -c 1048576 /dev/zero | cmp - /run/blank
    mkdir /run/input /run/cache
    mount -t ext4 -o ro,noload /dev/vda /run/input
    fire-usb drives >/run/list
    cat /run/list
    if grep -qw 'firewriter.protected' /proc/cmdline; then
        [ "$(cat /sys/block/sda/ro)" = 1 ]
        [ "$(cat /run/list)" = '[]' ]
        echo "Writer VM: refused protected drive"
        trap - EXIT
        poweroff -f
        exit 1
    fi
    [ "$(grep -c '"id":' /run/list)" = 1 ]
    id=$(sed -n 's/^ *"id": "\([a-f0-9]*\)",*$/\1/p' /run/list)
    [ "$(printf %s "$id" | wc -c)" = 64 ]
    phrase=$(sed -n 's/^ *"confirmation": "\(ERASE [0-9A-F]*\)",*$/\1/p' /run/list)
    [ -n "$phrase" ]
    set -- write --manifest /run/input/live.json --cache /run/cache --offline --id "$id" --backup-verified
    if fire-usb "$@" --confirm INVALID; then exit 1; fi
    head -c 1048576 /dev/sda | cmp - /run/blank
    echo "Writer VM: rejected incorrect confirmation"
    fire-usb "$@" --confirm "$phrase"
    sync
    echo "Writer VM: PASS removable write and read-back"
    trap - EXIT
    poweroff -f
}
"""


def archive(files):
    """Small newc overlay using the executable and libraries of this test build."""
    data = bytearray()
    for ino, (name, body) in enumerate([*files.items(), ("TRAILER!!!", b"")], 1):
        fields = [ino, stat.S_IFREG | 0o755, 0, 0, 1, 0, len(body),
                  0, 0, 0, 0, len(name) + 1, 0]
        data.extend(("070701" + "".join(f"{n:08x}" for n in fields) + name + "\0").encode())
        data.extend(bytes(-len(data) % 4))
        data.extend(body)
        data.extend(bytes(-len(data) % 4))
    return gzip.compress(data, mtime=0)


def prepare(stage, creator, release, run, serial):
    run.mkdir(mode=0o700)
    for path in (stage, creator, release, run):
        if "," in str(path.absolute()):
            raise ValueError("unexpected comma in path")
    directory = run / "input"
    directory.mkdir()
    for name in ("live.json", "live.json.sig"):
        shutil.copyfile(release / name, directory / name)
    sha = json.loads((directory / "live.json").read_bytes())["image"]["sha256"]
    if not re.fullmatch("[0-9a-f]{64}", sha):
        raise ValueError("invalid digest")
    source = (release / sha).resolve(strict=True)
    if not source.is_file() or source.stat().st_size != BASE:
        raise ValueError("regular 5 GiB base required")
    try:
        os.link(source, directory / sha)
    except OSError:
        shutil.copyfile(source, directory / sha)
    with (run / "source.img").open("xb") as f:
        f.truncate(6 * 1024**3)
    subprocess.run(["mkfs.ext4", "-q", "-F", "-d", directory, run / "source.img"], check=True)
    with (run / "stick.img").open("xb") as f:
        f.truncate(16_000_000_000)
    library = "usr/lib/x86_64-linux-gnu/libgcc_s.so.1"
    with (run / "initrd").open("xb") as f, (stage / "initrd.img").open("rb") as src:
        shutil.copyfileobj(src, f)
        f.write(bytes(-f.tell() % 4))
        f.write(archive({"scripts/firewriter": SCRIPT.replace("@SERIAL@", serial).encode(),
                         "usr/bin/fire-usb": creator.read_bytes(),
                         library: (stage / "root" / library).read_bytes()}))


def unplug(run):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(15)
        sock.connect(str(run / "writer.sock"))
        with sock.makefile("rwb") as stream:
            json.loads(stream.readline())["QMP"]
            for command in [{"execute": "qmp_capabilities"},
                            {"execute": "device_del", "arguments": {"id": "testusb"}}]:
                stream.write(json.dumps(command).encode() + b"\n")
                stream.flush()
                while True:
                    reply = json.loads(stream.readline())
                    if "error" in reply:
                        raise RuntimeError("virtual USB disconnect failed")
                    if "return" in reply:
                        break


def uncommitted(run):
    with (run / "stick.img").open("rb") as file:
        if file.read(512) != bytes(512):
            raise RuntimeError("interrupted write published a boot table")
        file.seek(BASE + MIB)
        if file.read(4096) != bytes(4096):
            raise RuntimeError("interrupted write published the data marker")


def attempt(base, run, mode):
    log = run / ("serial.log" if mode == "write" else mode + ".log")
    args = base + ["-serial", "file:" + log.name, "-qmp", "unix:writer.sock,server=on,wait=off",
                   "-append", "boot=firewriter root=/dev/vda ro noresume console=ttyS0,115200n8 panic=1"
                   + (" firewriter.protected" if mode == "protected" else ""),
                   "-drive", "if=none,id=stick,format=raw,file=stick.img"
                   + (",readonly=on" if mode == "protected" else "")]
    with subprocess.Popen(args, cwd=run) as vm:
        try:
            if mode in ("remove", "powercut"):
                deadline = time.monotonic() + 900
                while vm.poll() is None and time.monotonic() < deadline:
                    time.sleep(0.5)
                    if log.exists() and b"Writing  10%" in log.read_bytes():
                        break
                else:
                    raise RuntimeError("writer did not reach the interruption point")
                if mode == "powercut":
                    vm.kill()
                else:
                    unplug(run)
            code = vm.wait(timeout=1200)
        finally:
            if vm.poll() is None:
                vm.kill()
    evidence = log.read_bytes()
    if mode != "powercut" and code != 0:
        raise RuntimeError(f"VM failed in {mode}")
    if mode != "write":
        uncommitted(run)
        if b"PASS removable" in evidence:
            raise RuntimeError("writer reported success before commit")
        if mode == "remove" and (b"Writer VM: FAIL" not in evidence or b"USB disconnect" not in evidence):
            raise RuntimeError("missing unplug evidence")
        if mode == "protected" and b"refused protected drive" not in evidence:
            raise RuntimeError("missing write protection evidence")
        print("PASS: incomplete media never committed in", mode, flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("stage", "creator", "release", "run"):
        parser.add_argument(key, type=Path)
    parser.add_argument("--faults", action="store_true", help="simulate write protection, removal and power loss")
    args = parser.parse_args()
    if os.getuid() == 0:
        parser.error("run as a normal KVM user")
    serial = "FIRE" + secrets.token_hex(8)
    prepare(args.stage, args.creator, args.release, args.run, serial)
    base = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm", "-cpu", "host", "-smp", "2",
        "-m", "1024", "-no-reboot", "-nic", "none", "-display", "none",
        "-kernel", (args.stage / "vmlinuz").absolute(), "-initrd", "initrd",
        "-drive", "if=virtio,format=raw,file=source.img,readonly=on",
        "-device", "qemu-xhci",
        "-device", f"usb-storage,id=testusb,drive=stick,removable=true,serial={serial}",
    ]
    if args.faults:
        for mode in ("protected", "remove", "powercut"):
            attempt(base, args.run, mode)
    attempt(base, args.run, "write")
    output = (args.run / "serial.log").read_bytes()
    if not all(s in output for s in (b"Writer VM: rejected incorrect confirmation",
                                     b"Writer VM: PASS removable write and read-back")):
        raise SystemExit("FAIL: missing writer evidence in serial.log")
    print("PASS: verified virtual USB at", args.run / "stick.img")


if __name__ == "__main__":
    main()

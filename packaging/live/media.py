#!/usr/bin/python3
# SPDX-License-Identifier: Apache-2.0
"""Only the verified boot medium can supply persistent storage. Never accept a device argument."""
import json
import os
from pathlib import Path
import pwd
import re
import stat
import struct
import subprocess

MIB = 1024**2
BASE = 5 * 1024**3
ESP = 256 * MIB
MARKER = b"FIRE-DATA-INIT-1\n".ljust(4096, b"\0")
LIVE = Path("/usr/lib/ever-fire-live")
STATE = Path("/run/fire-state")
DATA = Path("/run/fire-data")
EXTRAS = Path("/run/fire-extras")


def require(ok, message):
    if not ok:
        raise ValueError(message)


def table(mbr, sectors):
    require(len(mbr) == 512 and mbr[510:] == b"\x55\xaa" and any(mbr[440:444]), "invalid MBR")
    require(16_000_000_000 <= sectors * 512 and sectors < 2**32, "unsupported USB size")
    end = MIB // 512
    layout = []
    for i, kind in enumerate([0xef, 0x83, 0xda, 0x83]):
        flags, actual, start, size = struct.unpack_from("<B3xB3xII", mbr, 446 + 16 * i)
        require(flags in (0, 128) and kind == actual and start == end and size, "unexpected partition")
        end = start + size
        layout.append((start, size))
    require(layout[0][1] * 512 == ESP and layout[2][0] * 512 == BASE, "wrong system layout")
    require(layout[2][1] % 2048 == 0 and end == sectors and layout[3][1] * 512 >= 4 * 1024**3,
            "wrong data layout")
    return layout


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "duplicate pack field")
    return dict(pairs)


def index(header, size):
    require(len(header) == MIB and size >= MIB, "short pack")
    magic, raw, tail = header.split(b"\n", 2)
    require(magic == b"FIREPACK1" and not any(tail), "invalid pack header")
    info = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    require(type(info) is dict and list(info) == ["blobs"], "unknown pack")
    items = info["blobs"]
    require(type(items) is list and len(items) <= 4096, "oversize pack")
    spans, seen = [], set()
    for item in items:
        require(type(item) is dict and set(item) == {"offset", "bytes", "sha256"}, "bad pack entry")
        offset, length, digest = item["offset"], item["bytes"], item["sha256"]
        require(type(digest) is str and re.fullmatch("[0-9a-f]{64}", digest) and digest not in seen,
                "invalid or repeated digest")
        require(type(offset) is int and type(length) is int and offset >= MIB and offset % 4096 == 0
                and length > 0 and offset + length <= size, "invalid pack range")
        seen.add(digest)
        spans.append((offset, length, digest))
    spans.sort()
    for (offset, length, _), (following, _, _) in zip(spans, spans[1:]):
        require(following >= offset + length, "overlapping pack entries")
    return spans


def read(path, size):
    with path.open("rb") as src:
        return src.read(size)


def run(*args, **kwargs):
    return subprocess.run(args, check=True, text=True, **kwargs)


def boot_parts():
    system = Path(Path("/run/fire-boot-device").read_text().strip())
    require(system.is_block_device() and system.parent == Path("/dev"), "invalid root device")
    sys = Path("/sys/class/block")
    part = (sys / system.name).resolve(strict=True)
    disk = part.parent
    require((part / "partition").read_text().strip() == "2", "wrong root partition")
    require(any(re.fullmatch("usb[0-9]+", name) for name in disk.parts), "boot device is not USB")
    require((disk / "queue/logical_block_size").read_text().strip() == "512", "unsupported sector size")
    require((disk / "ro").read_text().strip() == "0", "read-only drive")
    mbr = read(Path("/dev") / disk.name, 512)
    parts = table(mbr, int((disk / "size").read_text()))
    identity = f"{int.from_bytes(mbr[440:444], 'little'):08x}-02"
    require("root=PARTUUID=" + identity in Path("/proc/cmdline").read_text().split(), "boot ID mismatch")
    # Require exactly one match, even if a clone is plugged in during startup.
    ids = run("lsblk", "-nrpo", "PATH,PARTUUID", stdout=subprocess.PIPE).stdout.splitlines()
    require([s.split()[0] for s in ids if s.split()[1:] == [identity]] == [str(system)], "ambiguous boot disk")
    devices = {}
    for entry in disk.glob("*/partition"):
        i = int(entry.read_text())
        node = entry.parent
        require(1 <= i <= 4 and i not in devices, "unexpected partition count")
        require((int((node / "start").read_text()), int((node / "size").read_text())) == parts[i-1],
                "kernel and disk layout disagree")
        devices[i] = Path("/dev") / node.name
        require(devices[i].is_block_device(), "partition unavailable")
    require(len(devices) == 4 and devices[2] == system, "missing partition")
    return devices[3], parts[2][1] * 512, devices[4]


def existing(marker, code, tags):
    # A blank MBR partition can still report DEVNAME and PART_ENTRY_* fields.
    # Ambiguous (8), unsupported and failed probes must never authorize formatting.
    tags = {k: v for k, v in tags.items() if not k.startswith("PART_ENTRY_") and k != "DEVNAME"}
    if code in (0, 2) and not tags and marker == MARKER:
        return False
    require(code == 0 and tags.get("TYPE") == "ext4" and tags.get("LABEL") == "FIRE-DATA",
            "unknown data partition, refusing to format")
    return True


def directory(path, mode=0o755):
    path.mkdir(mode, exist_ok=True)
    require(stat.S_ISDIR(path.lstat().st_mode), "unexpected cache link")


def main():
    require(os.geteuid() == 0 and not Path("/run/fire-ready").exists(), "unexpected invocation")
    pack, size, data = boot_parts()
    spans = index(read(pack, MIB), size)
    directory(EXTRAS)
    if spans:
        rows = "".join(f"{digest} {start} {length}\n" for start, length, digest in spans)
        run(LIVE / "firepack", pack, EXTRAS, input=rows)
    else:
        directory(EXTRAS / "blobs")
    result = subprocess.run(["blkid", "-p", "-o", "export", data], capture_output=True, text=True)
    tags = dict(row.split("=", 1) for row in result.stdout.splitlines() if "=" in row)
    if not existing(read(data, 4096), result.returncode, tags):
        run("mkfs.ext4", "-q", "-L", "FIRE-DATA", "-m", "0", "-E", "nodiscard", data)
        print("Fire Live: initialized USB cache", flush=True)
    else:
        print("Fire Live: reused USB cache", flush=True)
    directory(DATA, 0o700)
    run("mount", "-t", "ext4", "-o", "nodev,nosuid,noexec,noatime", data, DATA)
    owner = pwd.getpwnam("fire")
    directory(STATE, 0o700)
    run("mount", "-t", "tmpfs", "-o", f"size=65%,mode=0700,uid={owner.pw_uid},gid={owner.pw_gid},nosuid,nodev",
        "tmpfs", STATE)
    directory(STATE / "store")
    directory(DATA / "cache", 0o700)
    directory(DATA / "work", 0o700)
    # The lower blobs directory belongs to root. Precreate writable upper directories,
    # otherwise the first new download fails when promoting its temporary file.
    for folder in (DATA / "cache", DATA / "cache/blobs", DATA / "cache/downloads"):
        directory(folder, 0o700)
        os.chown(folder, owner.pw_uid, owner.pw_gid)
        os.chmod(folder, 0o700)
    run("mount", "-t", "overlay", "-o", f"nodev,nosuid,noexec,lowerdir={LIVE}/store:{EXTRAS},"
        f"upperdir={DATA}/cache,workdir={DATA}/work", "overlay", STATE / "store")
    # Trust no saved reference or activation. A cache hit must be verified against a fresh KB.
    for name in ("refs", "folders"):
        target = STATE / "store" / name
        directory(target)
        run("mount", "-t", "tmpfs", "-o", f"mode=0700,uid={owner.pw_uid},gid={owner.pw_gid},nodev,nosuid",
            "tmpfs", target)
    Path("/run/fire-ready").touch()
    print(f"Fire Live: private session ready, {len(spans)} optional files", flush=True)


if __name__ == "__main__":
    main()

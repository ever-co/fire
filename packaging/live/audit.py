#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Check the signed executable, its bound root and the actual files inside the image."""
import hashlib
from pathlib import Path
import re
import struct
import subprocess
import tempfile

from media import BASE, ESP, MIB, require

OFFSET = MIB + ESP
PREFIX = "usr/lib/ever-fire-live/"


def binding(header, command):
    disk = struct.unpack_from("<I", header, 440)[0]
    expected = (rf"boot=firelive root=PARTUUID={disk:08x}-02 ro fire.sha256=([0-9a-f]{{64}}) "
                r"fire.bytes=([1-9][0-9]*) systemd.gpt_auto=no fstab=no noresume systemd.swap=no panic=0 "
                r"console=tty0 console=ttyS0,115200n8")
    match = re.fullmatch(expected, command.rstrip(b"\0").decode("ascii"))
    require(match and 0 < int(match[2]) <= BASE - OFFSET, "invalid signed boot arguments")
    return match[1], int(match[2])


def check_root(image, command):
    with image.open("rb") as f:
        sha, remain = binding(f.read(512), command)
        f.seek(OFFSET)
        content = hashlib.sha256()
        while remain:
            block = f.read(min(MIB, remain))
            require(block, "truncated system")
            content.update(block)
            remain -= len(block)
        require(content.hexdigest() == sha, "system differs from signed digest")


def check_names(names, prepared, production):
    for subdir in ("blobs", "kb", "kb-keys"):
        expected = {PREFIX + subdir + "/" + p.name for p in (prepared / subdir).iterdir()}
        require(expected == {p for p in names if p.startswith(PREFIX + subdir + "/")},
                "image differs from staged " + subdir)
    for name in (PREFIX + "development", PREFIX + "proof.py", PREFIX + "offline_smoke.py",
                 "etc/systemd/system/fire-proof.service"):
        require((name in names) != production, "unexpected test configuration")
    for name in ("usr/bin/fire", "usr/bin/fire-helper", "usr/bin/ever-fire-desktop",
                 PREFIX + "updates.py", PREFIX + "session", PREFIX + "catalog.py"):
        require(name in names, "incomplete Live installation")


def verify(image, prepared, cert, production):
    with tempfile.TemporaryDirectory(prefix="live-audit-") as work:
        efi = Path(work) / "kernel.efi"
        cmd = Path(work) / "cmdline"
        subprocess.run(["mcopy", "-i", f"{image}@@{MIB}", "::/EFI/BOOT/BOOTX64.EFI", efi], check=True)
        subprocess.run(["sbverify", "--cert", cert, efi], check=True)
        subprocess.run(["objcopy", "--dump-section", ".cmdline=" + str(cmd), efi,
                        Path(work) / "copied.efi"], check=True)
        check_root(image, cmd.read_bytes())
    reader = ["unsquashfs", "-processors", "2", "-o", str(OFFSET)]
    entries = subprocess.check_output([*reader, "-ls", image], text=True)
    names = {line.removeprefix("squashfs-root/") for line in entries.splitlines()}
    check_names(names, prepared, production)
    for subdir in ("kb", "kb-keys", "blobs"):
        for p in (prepared / subdir).iterdir():
            path = PREFIX + subdir + "/" + p.name
            with subprocess.Popen([*reader, "-cat", image, path], stdout=subprocess.PIPE) as proc:
                actual = hashlib.file_digest(proc.stdout, "sha256").hexdigest()
                require(proc.wait() == 0, "could not extract " + path)
            with p.open("rb") as source:
                expected = p.name if subdir == "blobs" else hashlib.file_digest(source, "sha256").hexdigest()
            require(actual == expected, "embedded input mismatch " + path)

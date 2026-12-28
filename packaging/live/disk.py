#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Generate a UEFI boot image in regular files only."""
from hashlib import file_digest
import argparse
import os
from pathlib import Path
import secrets
import shutil
import struct
import subprocess

from media import MIB, BASE, ESP, require


def partition(kind, offset, length, active=False):
    sentinel = b"\xfe\xff\xff"
    return struct.pack("<B3sB3sII", 128 if active else 0, sentinel, kind, sentinel,
                       offset // 512, length // 512)


def mbr(identity):
    result = bytearray(512)
    struct.pack_into("<I", result, 440, identity)
    result[446:462] = partition(0xef, MIB, ESP, True)
    result[462:478] = partition(0x83, MIB + ESP, BASE - ESP - MIB)
    result[510:] = b"\x55\xaa"
    return result


def signed_kernel(stage, out, command, key, cert, stub):
    """Keep signing material outside the staging tree. Never enroll firmware here."""
    for path in (key, cert, stub):
        require(path.is_file() and not path.is_symlink(), "invalid Secure Boot input")
    owners = {os.geteuid()}
    if os.geteuid() == 0 and os.environ.get("SUDO_UID", "").isdecimal():
        owners.add(int(os.environ["SUDO_UID"]))
    require(not key.stat().st_mode & 0o077 and key.stat().st_uid in owners,
            "Secure Boot key must be private and owned by the signer")
    require(not key.resolve().is_relative_to(stage) and not key.resolve().is_relative_to(out),
            "keep the signing key outside the image and staging directories")
    unsigned = out / "kernel.unsigned.efi"
    signed = out / "BOOTX64.EFI"
    require(not unsigned.exists() and not signed.exists(), "EFI output already exists")
    subprocess.run(["openssl", "x509", "-in", cert, "-noout", "-checkend", "0"], check=True)
    subprocess.run(["ukify", "build", "--config=/dev/null", "--stub", stub,
                    "--linux", stage / "vmlinuz", "--initrd", stage / "initrd.img",
                    "--os-release", "@" + str(stage / "root/usr/lib/os-release"),
                    "--cmdline", command, "--output", unsigned], check=True)
    subprocess.run(["sbsign", "--key", key, "--cert", cert, "--output", signed, unsigned], check=True)
    subprocess.run(["sbverify", "--cert", cert, signed], check=True)
    require(signed.stat().st_size < ESP - 4 * MIB, "signed UKI exceeds EFI partition")


def build(stage, out, key=None, cert=None, stub=None):
    def run(*cmd):
        subprocess.run(cmd, check=True, cwd=out)

    system = out / "root.sqfs"
    length = system.stat().st_size
    require(0 < length <= BASE - MIB - ESP, "SquashFS exceeds the fixed 5 GiB budget")
    with system.open("rb") as src:
        sha = file_digest(src, "sha256").hexdigest()
    identity = secrets.randbelow(2**32 - 1) + 1
    disk = f"{identity:08x}"
    command = (f"boot=firelive root=PARTUUID={disk}-02 ro fire.sha256={sha} fire.bytes={length} "
               "systemd.gpt_auto=no fstab=no noresume systemd.swap=no panic=0 console=tty0 console=ttyS0,115200n8")
    if any((key, cert, stub)):
        require(all((key, cert, stub)), "signing needs a key, certificate and EFI stub")
        signed_kernel(stage, out, command, key, cert, stub)
    else:
        # The signed catalogue binds the EFI payload to this root. Keep the kernel
        # inside the same standalone executable so firmware disk numbering is irrelevant.
        with (out / "grub.cfg").open("x") as cfg:
            cfg.write(f"""set root=memdisk
echo 'Starting Ever Fire Live (development)'
linux /vmlinuz {command}
initrd /initrd.img
boot
""")
        run("grub-mkstandalone", "-O", "x86_64-efi", "--locales=", "--fonts=",
            "-o", "BOOTX64.EFI", "boot/grub/grub.cfg=grub.cfg",
            f"vmlinuz={stage / 'vmlinuz'}", f"initrd.img={stage / 'initrd.img'}")
    with (out / "esp.fat").open("xb") as fat:
        fat.truncate(ESP)
    run("mkfs.vfat", "-F", "32", "-i", disk, "-n", "FIRE-BOOT", "esp.fat")
    run("mmd", "-i", "esp.fat", "::/EFI", "::/EFI/BOOT")
    run("mcopy", "-i", "esp.fat", "BOOTX64.EFI", "::/EFI/BOOT/")
    with (out / "base.img").open("xb") as image:
        image.write(mbr(identity))
        image.seek(MIB)
        for part in (out / "esp.fat", system):
            with part.open("rb") as src:
                shutil.copyfileobj(src, image, MIB)
        image.truncate(BASE)
    print(f"Base {BASE} bytes, root {length} bytes, remaining system space {BASE-ESP-MIB-length} bytes")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("stage", type=Path)
    parser.add_argument("out", type=Path)
    for name in ("key", "cert", "stub"):
        parser.add_argument("--" + name, type=Path)
    args = parser.parse_args()
    build(args.stage.resolve(strict=True), args.out.resolve(strict=True), args.key, args.cert, args.stub)

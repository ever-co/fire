#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Boot a regular creator image offline with a sacrificial second disk. No host paths in the guest."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import socket
import stat
import subprocess
import sys
import time
import uuid

from media import MIB, ESP


def firmware(run, certificate):
    template = "/usr/share/OVMF/OVMF_VARS_4M.fd"
    if not certificate:
        shutil.copyfile(template, run / "vars.fd")
        return "OVMF_CODE_4M.fd"
    # Test-only enrollments, confined to a fresh per-run firmware variables file.
    owner = str(uuid.uuid4())
    subprocess.run(["virt-fw-vars", "-i", template, "--no-microsoft", "--sb",
                    "--set-pk", owner, certificate, "--add-kek", owner, certificate,
                    "--add-db", owner, certificate, "-o", run / "vars.fd"], check=True)
    return "OVMF_CODE_4M.secboot.fd"


def damaged_copy(stick, run):
    """Keep the original boot loader and geometry, replace the system with a hole."""
    damaged = run / "damaged.img"
    with stick.open("rb") as src, damaged.open("xb") as dest:
        for _ in range(1 + ESP // MIB):
            part = src.read(MIB)
            if len(part) != MIB:
                sys.exit("Short boot image")
            dest.write(part)
        dest.truncate(stick.stat().st_size)
    return damaged


def rejected(args, run, corrupt=False):
    with subprocess.Popen(args, cwd=run) as vm:
        try:
            end = time.monotonic() + (480 if corrupt else 100)
            while time.monotonic() < end:
                time.sleep(1)
                path = run / "serial.log"
                if not path.exists():
                    if vm.poll() is not None:
                        sys.exit("FAIL: virtual firmware did not start")
                    continue
                serial = path.read_bytes()
                if corrupt:
                    if b"Fire Live: system verified" in serial or b"(initramfs)" in serial:
                        sys.exit("FAIL: invalid root was accepted or opened a console")
                    if (b"secure boot enabled" in serial.lower() and b"Fire system checksum mismatch" in serial
                            and b"Halting automatically due to panic=" in serial):
                        print("PASS: verified EFI refused an altered root without a shell")
                        return
                elif b"Linux version " in serial or b"Fire Live:" in serial:
                    sys.exit("FAIL: untrusted kernel ran")
                elif re.search(rb"(Access Denied|Security Violation|Image failed to verify)", serial, re.I):
                    print("PASS: firmware refused the untrusted EFI executable")
                    return
                if vm.poll() is not None:
                    break
            sys.exit("FAIL: missing explicit boot rejection")
        finally:
            if vm.poll() is None:
                vm.terminate()


def digest(path):
    with path.open("rb") as src:
        return hashlib.file_digest(src, "sha256").hexdigest()


def check_pair(first, second):
    """Verify both completed test runs, including their separate witness disks."""
    seen = set()
    for run, cache, proof in [
        (first, "initialized", "atomic store promotion succeeded"),
        (second, "reused", "verified a cached file from an earlier boot"),
    ]:
        before = (run / "before.sha256").read_text().strip()
        after = (run / "after.sha256").read_text().strip()
        if before in seen or before != after or digest(run / "other.img") != before:
            sys.exit(f"FAIL: missing independent or unchanged witness disk in {run}")
        seen.add(before)
        serial = (run / "serial.log").read_text(errors="replace")
        for marker in [
            "Fire Live: system verified",
            f"Fire Live: {cache} USB cache",
            f"Fire proof: {proof}",
            "Fire proof: private user, offline, delivery cache verified",
            "Fire proof: signed KB accepted, asking the local brain",
        ]:
            if marker not in serial:
                sys.exit(f"FAIL: missing in {run}: {marker}")
        if not re.search(r"Fire proof: PASS local plan, [1-9][0-9]* calls,", serial):
            sys.exit(f"FAIL: missing local inference in {run}")
    print("PASS: two offline local plans, persistent content, fresh sessions and unchanged witness disks")


def check_chat(serial):
    """Require the actual response and service shutdown from this boot, in order."""
    cursor = 0
    for pattern in (
        rb"Fire Live: system verified",
        rb"Fire proof: private user, offline, delivery cache verified",
        rb"Fire proof: signed KB accepted, asking the local brain",
        rb"Fire proof: PASS local plan, [1-9][0-9]* calls,",
        rb"Fire proof: PASS activated bundled model and engine",
        rb"Authenticated local chat (?i:blue)[ \t]*\r?$",
        rb"Stopped local service and revoked the test key",
        rb"Fire proof: PASS authenticated offline chat and revocation",
    ):
        match = re.compile(pattern, re.MULTILINE).search(serial, cursor)
        if not match:
            sys.exit(f"FAIL: missing or out-of-order chat evidence: {pattern.decode()}")
        cursor = match.end()


def check_engines(serial):
    """Require two distinct CPU engines in the same authenticated chat boot."""
    check_chat(serial)
    cursor = 0
    for marker in (b"Fire proof: signed KB accepted, asking the local brain",
                   b"Colibri proof: verified 2.4.0 and referenced the embedded 4B file",
                   b"Colibri proof: authenticated CPU chat HTTP 200 blue",
                   b"Colibri proof: server stopped",
                   b"fire live brain.qwen3-5-4b backend=cpu layers=0 validated runtime=",
                   b"Fire proof: PASS local plan,",
                   b"Fire proof: PASS activated bundled model and engine",
                   b"Authenticated local chat ",
                   b"Fire evidence: ",
                   b"Fire proof: PASS authenticated offline chat and revocation"):
        start = serial.find(marker, cursor)
        if start < 0:
            sys.exit(f"FAIL: missing or out-of-order engine evidence: {marker.decode()}")
        cursor = start + len(marker)
    headers = re.findall(rb"Fire evidence: (\{[^\r\n]+\})", serial)
    records = re.findall(rb"Fire recipe: (\{[^\r\n]+\})", serial)
    if len(headers) != 1 or not records or len(records) != json.loads(headers[0])["count"]:
        sys.exit("FAIL: incomplete recipe evidence")
    rows = [json.loads(row) for row in records]
    ids = {row["run_id"] for row in rows if row.get("kind") in ("step", "result")}
    if len(ids) != 1 or not any(row.get("kind") == "result" and row.get("result") == "ok"
                                and row["step"]["recipe"].endswith("/verify") for row in rows):
        sys.exit("FAIL: expected a single verified setup run")
    print("PASS: optional CPU chat, managed CPU chat and complete recipe evidence")


def finish_chat(run):
    """Finish an existing chat proof, leaving failed guests available for inspection."""
    before = (run / "before.sha256").read_text().strip()
    after = run / "after.sha256"
    log = run / "serial.log"
    screen = run / "chat.png"
    if not re.fullmatch(r"[a-f0-9]{64}", before) or screen.exists() or screen.is_symlink():
        sys.exit("FAIL: expected a fresh chat test directory")
    deadline = time.monotonic() + 3600
    while True:
        if after.exists():
            sys.exit("FAIL: guest already exited")
        serial = log.read_bytes() if log.exists() else b""
        if b"Fire proof: PASS authenticated offline chat and revocation" in serial:
            check_chat(serial)
            break
        if time.monotonic() >= deadline:
            sys.exit("FAIL: timed out waiting for the authenticated chat")
        time.sleep(3)

    # The desktop starts after the proof service exits. Its screenshot is for
    # human inspection. Only the ordered guest transcript proves inference.
    time.sleep(30)
    control(run, "screen", screen)
    control(run, "poweroff", None)
    deadline = time.monotonic() + 120
    while not after.exists() or after.stat().st_size == 0:
        if time.monotonic() >= deadline:
            sys.exit("FAIL: no post-shutdown disk digest")
        time.sleep(1)
    if after.read_text().strip() != before or digest(run / "other.img") != before:
        sys.exit("FAIL: witness disk changed")
    print("PASS: authenticated answer, revocation and unchanged witness disk")


def check_small(serial):
    """A low-memory plan must actually use the optional brain, without a model override."""
    if not re.search(rb"fire live brain[.]minicpm5-2b backend=cpu layers=0 validated runtime=", serial):
        sys.exit("FAIL: no validated call to the optional 2B setup model")
    if b"fire live brain.qwen3-5-4b backend=" in serial:
        sys.exit("FAIL: the 4B setup model was launched below its RAM minimum")
    if b"Fire proof: PASS automatic served model selection" not in serial:
        sys.exit("FAIL: no automatic served model selection on the smaller machine")


def boot(stick, run, verify, chat=False, cert=None, reject=False, isolated=False, snapshot=False,
         corrupt=False, small=False):
    if os.getuid() == 0:
        sys.exit("Run the emulator as an ordinary user with KVM access.")
    if not stat.S_ISREG(stick.lstat().st_mode) or stick.stat().st_size < 16_000_000_000:
        sys.exit("Use a complete, regular creator image, never a device.")
    if "," in str(stick.absolute()):
        sys.exit("QEMU drive paths cannot contain commas")
    if reject and corrupt:
        sys.exit("Choose one negative boot test")
    if small and chat:
        sys.exit("Use a separate boot for low-memory planning and approved chat")
    verify = verify or small
    reject = reject or corrupt
    if reject and (not cert or chat or verify):
        sys.exit("Rejection test requires a certificate and no positive check")
    if isolated and (chat or verify or reject):
        sys.exit("Network UI tests cannot be combined with offline proofs")
    run.mkdir(mode=0o700)
    if corrupt:
        stick = damaged_copy(stick, run)
    code = firmware(run, cert)
    sentinel = run / "other.img"
    with sentinel.open("xb") as f:
        f.write(os.urandom(65536))
        f.seek(64 * 1024**2 - 65536)
        f.write(os.urandom(65536))
    before = digest(sentinel)
    (run / "before.sha256").write_text(before + "\n")
    args = [
        "qemu-system-x86_64", "-machine", "q35,accel=kvm" + (",smm=on" if cert else ""), "-cpu", "host",
        "-smp", "2" if reject or isolated else "6" if chat else "4",
        "-m", "1024" if reject else "4096" if isolated else "11776" if chat else "7168" if small else "9216",
        "-no-reboot", "-nic", "user,model=virtio-net-pci,restrict=on" if isolated else "none",
        "-display", "none", "-vga", "std",
        "-qmp", "unix:control.sock,server=on,wait=off", "-serial", "file:serial.log",
        "-drive", f"if=pflash,format=raw,unit=0,readonly=on,file=/usr/share/OVMF/{code}",
        "-drive", "if=pflash,format=raw,unit=1,file=vars.fd",
        "-drive", "if=virtio,format=raw,file=other.img", "-device", "qemu-xhci",
        "-device", "usb-tablet", "-device", "usb-kbd",
        "-drive", f"if=none,id=stick,format=raw,file={stick.absolute()}" + (",snapshot=on" if snapshot else ""),
        "-device", "usb-storage,drive=stick,removable=true,bootindex=1",
    ]
    if cert:
        args.extend(["-global", "driver=cfi.pflash01,property=secure,value=on"])
    if reject:
        args.append("-snapshot")
    if verify or chat:
        args.extend(["-fw_cfg", "name=opt/ever-fire/verify,string=1"])
    if chat:
        args.extend(["-fw_cfg", "name=opt/ever-fire/chat,string=1"])
    if small:
        args.extend(["-fw_cfg", "name=opt/ever-fire/small,string=1"])
    try:
        if reject:
            return rejected(args, run, corrupt)
        subprocess.run(args, cwd=run, check=True)
    finally:
        after = digest(sentinel)
        (run / "after.sha256").write_text(after + "\n")
        if after != before:
            sys.exit("FAIL: an unrelated disk was changed")
        print("Unrelated disk SHA-256 unchanged:", after)
    serial = (run / "serial.log").read_bytes()
    if cert and b"secure boot enabled" not in serial.lower():
        sys.exit("FAIL: Linux did not confirm Secure Boot")
    if verify and not re.search(rb"Fire proof: PASS local plan, [1-9][0-9]* calls,", serial):
        sys.exit("FAIL: no validated local plan in the serial log")
    if chat:
        check_chat(serial)
    if small:
        check_small(serial)


def control(run, action, output):
    with socket.socket(socket.AF_UNIX) as sock:
        sock.settimeout(30)
        sock.connect(str(run / "control.sock"))
        with sock.makefile("rwb") as stream:
            def command(name, **args):
                stream.write(json.dumps({"execute": name, "arguments": args}).encode() + b"\n")
                stream.flush()
                while True:
                    answer = json.loads(stream.readline())
                    if "error" in answer:
                        sys.exit(str(answer["error"]))
                    if "return" in answer:
                        return
            json.loads(stream.readline())["QMP"]
            command("qmp_capabilities")
            if action == "screen":
                if not output or output.exists() or output.is_symlink():
                    sys.exit("Name a new screenshot PNG file")
                command("screendump", filename=str(output.absolute()), format="png")
            else:
                command("system_powerdown")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("action", choices=["boot", "screen", "poweroff", "check-pair", "finish-chat", "check-engines"])
    parser.add_argument("folder", type=Path)
    parser.add_argument("file", type=Path, nargs="?")
    parser.add_argument("--verify", action="store_true", help="require an offline local model decision")
    parser.add_argument("--verify-small", action="store_true",
                        help="require automatic selection of the preloaded 2B brain with 7 GiB RAM")
    parser.add_argument("--secure-boot-cert", type=Path, help="trust only this public PEM in temporary OVMF")
    parser.add_argument("--expect-rejected", action="store_true", help="require a firmware rejection")
    parser.add_argument("--expect-corrupt", action="store_true", help="boot a damaged copy and require a halt")
    parser.add_argument("--isolated-network", action="store_true",
                        help="UI test with private virtual DHCP and no external network routing")
    parser.add_argument("--snapshot", action="store_true", help="discard changes to the input USB after exit")
    parser.add_argument("--verify-chat", action="store_true",
                        help="approve S1 setup in a disposable offline VM and require a real chat answer")
    args = parser.parse_args()
    if args.action == "check-engines":
        if args.file:
            parser.error("supply only the completed chat test directory")
        check_engines((args.folder / "serial.log").read_bytes())
    elif args.action == "finish-chat":
        if args.file:
            parser.error("supply only the running chat test directory")
        finish_chat(args.folder)
    elif args.action == "check-pair":
        if not args.file:
            parser.error("supply the second completed VM folder")
        check_pair(args.folder, args.file)
    elif args.action == "boot":
        if not args.file:
            parser.error("supply the stick image as the third argument")
        boot(args.file, args.folder, args.verify, args.verify_chat, args.secure_boot_cert, args.expect_rejected,
             args.isolated_network, args.snapshot, args.expect_corrupt, args.verify_small)
    else:
        control(args.folder, args.action, args.file)

#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Build a test-key creator, write a sparse synthetic USB image and independently parse it.
Runs on Linux with Python cryptography. No block device is used, read or discovered.
"""
import hashlib
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

BASE = 5 << 30
MIB = 1 << 20
CAP = 16_000_000_000


def verify(work):
    crate = Path(__file__).resolve().parents[1]
    key = Ed25519PrivateKey.generate()
    env = dict(os.environ, FIRE_LIVE_PUBLIC_KEY=key.public_key().public_bytes(
        Encoding.Raw, PublicFormat.Raw).hex())
    target = Path(env.get("CARGO_TARGET_DIR", work / "target")).resolve()
    env["CARGO_TARGET_DIR"] = str(target)
    subprocess.run(["cargo", "build", "--release", "--locked", "--bin", "fire-usb"],
                   check=True, env=env, cwd=crate)
    image = work / "unsigned.img"
    sector = bytearray(512)
    sector[510:] = b"\x55\xaa"
    for off, kind, start, count in [(446, 239, 2048, 131072), (462, 131, 133120, 262144)]:
        sector[off+4] = kind
        struct.pack_into("<II", sector, off+8, start, count)
    with image.open("xb") as f:
        f.write(sector)
        f.seek(BASE-8)
        f.write(b"END-FIRE")
    with image.open("rb") as f:
        digest = hashlib.file_digest(f, "sha256").hexdigest()
    image.rename(work / digest)
    release = {"schema": "ever-fire/live@1", "version": "fixture",
               "image": {"url": "https://example.invalid/base", "bytes": BASE,
                         "sha256": digest}, "extras": []}
    for kind, body in [("model", b"sample" * 2049), ("engine", b"runtime" * 300)]:
        sha = hashlib.sha256(body).hexdigest()
        (work / sha).write_bytes(body)
        release["extras"].append({"kind": kind, "id": kind, "title": kind,
                                  "url": "https://example.invalid/" + kind,
                                  "bytes": len(body), "sha256": sha})
    manifest = work / "live.json"
    manifest.write_text(json.dumps(release))
    signature = work / "live.json.sig"
    signature.write_text(key.sign(manifest.read_bytes()).hex() + "\n")
    output = work / "result.img"
    cmd = [str(target / "release" / "fire-usb"), "image", "--offline",
           "--cache", str(work / "absent-cache"),
           "--manifest", str(manifest), "--output", str(output), "--extra", "engine",
           "--extra", "model", "--capacity", str(CAP)]
    subprocess.run(cmd, check=True)
    assert output.stat().st_size == CAP
    with output.open("rb") as f:
        mbr = f.read(512)
        assert mbr[:478] == sector[:478] and mbr[510:] == sector[510:]
        assert mbr[482] == 0xda and mbr[498] == 0x83
        pack, length = struct.unpack_from("<II", mbr, 486)
        data, rest = struct.unpack_from("<II", mbr, 502)
        assert pack * 512 == BASE and length * 512 == 2 * MIB
        assert pack + length == data and (data + rest) * 512 == CAP
        f.seek(BASE-8)
        assert f.read(8) == b"END-FIRE"
        assert f.readline() == b"FIREPACK1\n"
        extras = json.loads(f.readline())["blobs"]
        assert len(extras) == 2
        for blob, item in zip(extras, release["extras"]):
            assert blob["offset"] % 4096 == 0
            f.seek(BASE + blob["offset"])
            assert hashlib.sha256(f.read(blob["bytes"])).hexdigest() == item["sha256"]
        f.seek(data*512)
        assert f.read(4096) == b"FIRE-DATA-INIT-1\n".ljust(4096, b"\0")
    assert not (work / "absent-cache").exists()
    protected = subprocess.run(cmd, capture_output=True)
    assert protected.returncode and b"Existing files are protected" in protected.stderr
    inspect = [cmd[0], "inspect", "--manifest", str(manifest)]
    signed = manifest.read_bytes()
    for changed in [
        dict(release, schema="ever-fire/live@2"),
        dict(release, image=dict(release["image"], bytes=BASE - 1)),
        dict(release, image=dict(release["image"], url="http://example.invalid/x")),
        dict(release, extras=release["extras"] * 2),
        dict(release, extras=[dict(release["extras"][0], id="../bad")]),
        dict(release, extras=[dict(release["extras"][1], sha256=digest)]),
        dict(release, command="no"),
    ]:
        manifest.write_text(json.dumps(changed))
        signature.write_text(key.sign(manifest.read_bytes()).hex())
        assert subprocess.run(inspect, capture_output=True).returncode
    signature.write_text(key.sign(signed).hex())
    manifest.write_bytes(signed + b" ")
    refusal = subprocess.run(cmd, capture_output=True)
    assert refusal.returncode and b"signature verification failed" in refusal.stderr
    print("Signed offline image, both preloads, MBR, data marker and tamper rejection passed.")


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("Pass a dedicated filesystem directory with capacity for two sparse images.")
    verify(Path(tempfile.mkdtemp(prefix="creator-check-", dir=sys.argv[1])))

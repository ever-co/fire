#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Sign or verify an entire offline kit, including its Windows and Linux programs."""
import argparse
import hashlib
import os
from pathlib import Path
import re
import stat
import tempfile

import catalog
import updates

NAME = "SHA256SUMS"


def enumerate_files(root):
    catalog.require(stat.S_ISDIR(root.lstat().st_mode), "expected a real folder")
    names = []
    for path in root.rglob("*"):
        relative = path.relative_to(root).as_posix()
        catalog.require(relative.isprintable() and "\\" not in relative, "unsupported filename")
        if stat.S_ISDIR(path.lstat().st_mode):
            continue
        catalog.regular(path)
        if relative not in (NAME, NAME + ".sig"):
            names.append(relative)
    catalog.require(names, "no files in release")
    return sorted(names)


def checksums(root):
    lines = []
    for name in enumerate_files(root):
        path = root / name
        with path.open("rb") as src:
            sha = hashlib.file_digest(src, "sha256").hexdigest()
        if re.fullmatch(updates.DIGEST, path.name):
            catalog.require(sha == path.name, "corrupt content-addressed asset")
        lines.append(f"{sha}  {name}\n")
    data = "".join(lines).encode()
    catalog.require(len(data) <= catalog.BLOCK, "oversized checksum list")
    return data


def check_creator_notices(root):
    """Keep the CLI and desktop portable even when a user copies just one folder."""
    for folder, suffix in (("Windows", ".exe"), ("Linux", "")):
        stage = root / folder
        if not any(os.path.lexists(stage / (name + suffix))
                   for name in ("fire-usb", "ever-fire-usb-creator")):
            continue
        catalog.require(stat.S_ISDIR(stage.lstat().st_mode), "invalid Creator folder")
        for name in ("LICENSE.txt", "NOTICE.txt", "THIRD-PARTY-NOTICES.txt"):
            path = stage / name
            catalog.require(path.is_file() and catalog.regular(path).stat().st_size > 0,
                            f"missing or empty {folder}/{name}")


def sign(root, key):
    catalog.require(not key.resolve().is_relative_to(root.resolve()), "private key inside kit")
    public = catalog.signing_key(key)
    catalog.require(public.hex() == updates.local(root / "Release/public.hex", 128).decode().strip(),
                    "unexpected catalogue signing key")
    catalog.require(not any(os.path.lexists(root / n) for n in (NAME, NAME + ".sig")),
                    "signed files already exist")
    check_creator_notices(root)
    data = checksums(root)
    with tempfile.TemporaryDirectory() as work:
        staged = Path(work)
        catalog.sign_document(staged, NAME, data, key)
        sig = (staged / (NAME + ".sig")).read_bytes()
        updates.signature(data, sig, public.hex(), staged)
        for name, body in ((NAME, data), (NAME + ".sig", sig)):
            with (root / name).open("xb") as out:
                out.write(body)
                out.flush()
                os.fsync(out.fileno())


def verify(root, key):
    public = updates.local(key, 128).decode("ascii").strip()
    catalog.require(re.fullmatch(updates.DIGEST, public), "expected trusted Ed25519 public key")
    data = updates.local(root / NAME, catalog.BLOCK)
    sig = updates.local(root / (NAME + ".sig"), 512)
    with tempfile.TemporaryDirectory() as work:
        updates.signature(data, sig, public, Path(work))
    catalog.require(data == checksums(root), "missing, unexpected or modified file")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    flags = parser.add_mutually_exclusive_group(required=True)
    flags.add_argument("--sign-key", type=Path)
    flags.add_argument("--verify-key", type=Path)
    args = parser.parse_args()
    if args.sign_key:
        sign(args.folder, args.sign_key)
        print("Signed offline kit")
    else:
        verify(args.folder, args.verify_key)
        print("Verified offline kit")

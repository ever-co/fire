#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Build-host tooling for Fire Live. See catalog.md."""

import argparse
import base64
from datetime import datetime, timezone
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import struct
import subprocess
import sys
import tempfile
from urllib.parse import urlsplit
from urllib.request import build_opener, HTTPRedirectHandler

BASE_BYTES = 5 * 2**30
BLOCK = 2**20


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read(path):
    return json.loads(path.read_bytes())


def encode(obj):
    return (json.dumps(obj, ensure_ascii=False, sort_keys=True, separators=(",", ":")) + "\n").encode()


def regular(path):
    require(stat.S_ISREG(path.lstat().st_mode), f"expected a regular file: {path.name}")
    return path


def https(url):
    parsed = urlsplit(url)
    require(parsed.scheme == "https" and parsed.hostname and parsed.username is None
            and parsed.port != 0 and "#" not in url and "\\" not in url
            and url.isprintable() and " " not in url,
            "expected HTTPS without credentials or fragment")
    return url


class SecureRedirect(HTTPRedirectHandler):
    def redirect_request(self, req, fp, code, msg, headers, newurl):
        return super().redirect_request(req, fp, code, msg, headers, https(newurl))


def transfer(source, size, target=None):
    digest = hashlib.sha256()
    remaining = size
    while remaining:
        block = source.read(min(BLOCK, remaining))
        require(block, "file shorter than pinned size")
        remaining -= len(block)
        digest.update(block)
        if target is not None:
            target.write(block)
    require(not source.read(1), "file longer than pinned size")
    return digest.hexdigest()


def stage_kb(source, keys, output, production):
    kb = output / "kb"
    trust = output / "kb-keys"
    kb.mkdir()
    trust.mkdir()
    require(production == (keys is None), "provide --keys only for development")
    for path in (() if production else keys.glob("dev-*.pub")):
        require(re.fullmatch(r"dev-[A-Za-z0-9._-]+\.pub", path.name), "invalid key name")
        lines = regular(path).read_bytes().splitlines()
        require(len(lines) == 2 and lines[0].startswith(b"untrusted comment:"), "invalid public key")
        raw = base64.b64decode(lines[1], validate=True)
        require(len(raw) == 42 and raw[:2] == b"Ed", "invalid Ed25519 public key")
        # Never pass free-form comments or auxiliary files through to the image.
        (trust / path.name).write_bytes(b"untrusted comment: Fire Live development\n" + lines[1] + b"\n")
    require(production or any(trust.iterdir()), "no public development keys")
    for name in ("manifest.json", "manifest.json.minisig"):
        shutil.copyfile(regular(source / name), kb / name)
    # This untrusted filename is used only to stage the archive for Fire's verifier.
    archive = read(kb / "manifest.json")["bundle"]["name"]
    channel = "stable" if production else "edge"
    require(re.fullmatch(rf"kb-1-{channel}-[0-9]+\.tar\.zst", archive), "invalid channel or bundle name")
    shutil.copyfile(regular(source / archive), kb / archive)


def verified(fire, prepared, production=False):
    with tempfile.TemporaryDirectory(prefix="live-state-") as scratch:
        state = Path(scratch) / "state"

        def run(*args):
            result = subprocess.run([fire, "--state-dir", state, *args, "--json"],
                                    check=True, stdout=subprocess.PIPE)
            return json.loads(result.stdout)

        run("state", "init")
        channel = "stable" if production else "edge"
        flags = ["kb", "sync", "--channel", channel, "--kb-source", prepared / "kb"]
        keys = prepared / "kb-keys"
        if production:
            require(not os.path.lexists(prepared / "development") and not keys.is_symlink()
                    and (not keys.exists() or not any(keys.iterdir())), "development material in production")
        else:
            flags += ["--kb-keys", keys]
        status = run(*flags)
        roles = {"maintainer", "ci"} if production else {"dev"}
        require(status["synced"] and status["channel"] == channel and status["major"] == 1
                and status["trust"] == ("built_in" if production else "development")
                and status["posture"] == "fresh" and roles.issubset(status["roles"])
                and type(status["release"]) is int,
                "expected a fresh stable KB with built-in trust" if production
                else "expected a fresh development-signed edge KB")
        release = state / "kb/releases" / str(status["release"])
        return select(read(release / "files/brains/live.json"),
                      **{name: read(release / f"index/{name}.json")
                         for name in ("artifacts", "recipes", "models", "articles", "brains")})


def unrestricted(pin):
    return (pin.get("gated") is False and pin.get("requires_acceptance") is False
            and pin.get("restricted") == "none" and pin.get("urls"))


def asset(pin):
    require(unrestricted(pin), f"restricted pin: {pin['id']}")
    require(re.fullmatch("[a-f0-9]{64}", pin["sha256"]) and type(pin["bytes"]) is int
            and 0 < pin["bytes"] < 2**41, "invalid asset digest or size")
    return {"url": https(pin["urls"][0]), "bytes": pin["bytes"], "sha256": pin["sha256"]}


def select(live, artifacts, recipes, models, articles, brains):
    require(live["schema"] == "ever-fire/live-brain@1", "unknown launch schema")
    pins = {item["pin"]["id"]: item["pin"] for item in artifacts["items"]}
    require(len(pins) == len(artifacts["items"]), "duplicate pin")
    model = pins[live["brains"][0]["model"]]
    choices = {}
    for variant in live["variants"]:
        if (variant["os"] == "linux" and variant["arch"] == "x86_64"
                and ("models" not in variant or model["id"] in variant["models"])):
            choices.setdefault(variant["backend"], variant["artifact"])
    require("cpu" in choices and "vulkan" in choices, "no eligible Vulkan and CPU service pair")
    servers = [pins[choices[backend]] for backend in ("vulkan", "cpu")]
    require(model["kind"] == "model-file" and model["format"] == "gguf"
            and all(s["kind"] in ("engine-archive", "runtime-archive")
                    and s["format"] == "tar.gz" for s in servers), "wrong bootstrap pin kind")
    required = [asset(p) for p in (model, *servers)]
    seen = {a["sha256"] for a in required}
    require(len(seen) == 3, "expected three distinct bootstrap assets")
    extras = []

    def offer(artifact, kind, title):
        pin = pins.get(artifact)
        if not pin or not unrestricted(pin) or pin["sha256"] in seen:
            return
        expected = "model-file" if kind == "model" else "engine-archive"
        if pin["kind"] != expected or (kind == "model" and pin["format"] != "gguf"):
            return
        require(re.fullmatch(r"[a-zA-Z0-9._-]{1,128}", artifact)
                and title.strip() and title.isprintable() and len(title.encode()) <= 256,
                "invalid optional item identity")
        extras.append(dict(asset(pin), id=artifact, kind=kind, title=title))
        seen.add(pin["sha256"])

    # A smaller local setup brain can be offered even when it is absent from the
    # catalogue of models intended for application workloads.
    local = {b["id"]: b for b in brains["items"] if b["kind"] == "local"}
    for row in live["brains"]:
        entry = local[row["id"]]
        require(row["model"] in entry["artifacts"], "wrong model for local brain")
        offer(row["model"], "model", entry["title"])
    for entry in models["models"]:
        for build in entry["artifacts"]:
            if build["format"] == "gguf" and not build.get("folder"):
                offer(build["artifact"], "model", f"{entry['title']} · {build['quant']}")
    titles = {a["id"]: a["meta"]["title"] for a in articles["items"] if a["type"] == "engine"}
    for item in recipes["items"]:
        recipe = item["recipe"]
        if recipe["verb"] != "install" or recipe["subject"] not in titles:
            continue
        for variant in recipe["variants"]:
            eq = {p["fact"]: p["eq"] for p in variant["when"].get("all", [])
                  if "fact" in p and "eq" in p}
            if (eq.get("os.family") != "linux" or eq.get("os.arch") != "x86_64"
                    or eq.get("os.distro", "debian") != "debian"):
                continue
            for step in variant["steps"]:
                if step["kind"] == "fetch":
                    offer(step["artifact"], "engine", f"{titles[recipe['subject']]} · {variant['id']}")
    require(len(extras) <= 4096, "too many extras")
    return required, sorted(extras, key=lambda a: (a["kind"], a["bytes"], a["id"]))


def prepare(args, output):
    stage_kb(args.kb, args.keys, output, args.production)
    required, extras = verified(args.fire, output, args.production)
    blobs = output / "blobs"
    blobs.mkdir()
    for pin in required:
        sha = pin["sha256"]
        path = args.cache / sha
        if path.exists() or path.is_symlink():
            stream = regular(path).open("rb")
        else:
            require(args.download, f"cache miss: {sha} (use --download to fetch)")
            stream = build_opener(SecureRedirect).open(pin["url"], timeout=90)
        with stream, (blobs / sha).open("xb") as target:
            require(transfer(stream, pin["bytes"], target) == sha, f"corrupt asset: {sha}")
    (output / "extras.json").write_bytes(encode(extras))


def check_image(stream):
    header = stream.read(512)
    require(len(header) == 512 and header[510:] == b"\x55\xaa" and any(header[440:444])
            and not any(header[478:510]), "expected an unmodified two-partition base")
    offset = 2048
    for i, kind in enumerate((0xef, 0x83)):
        boot, actual, start, size = struct.unpack_from("<B3xB3xII", header, 446 + 16 * i)
        require(boot in (0, 128) and kind == actual and start == offset and size
                and (i != 0 or size == 256 * 2048), "incorrect base partition geometry")
        offset += size
    require(offset * 512 == BASE_BYTES, "invalid base size")
    stream.seek(0)
    return transfer(stream, BASE_BYTES)


def signing_key(path):
    mode = regular(path).stat()
    require(mode.st_uid == os.geteuid() and stat.S_IMODE(mode.st_mode) == 0o600,
            "expected your private key with mode 0600")
    public = subprocess.check_output(["openssl", "pkey", "-in", path, "-passin", "pass:",
                                      "-pubout", "-outform", "DER"])
    # RFC 8410 SubjectPublicKeyInfo: Ed25519 algorithm identifier and 32 raw key bytes.
    require(len(public) == 44 and public[:12] == bytes.fromhex("302a300506032b6570032100"),
            "expected an Ed25519 signing key")
    return public[12:]


def sign_document(output, name, raw, key):
    manifest = output / name
    manifest.write_bytes(raw)
    signature = subprocess.check_output(["openssl", "pkeyutl", "-sign", "-rawin", "-inkey",
                                         key, "-passin", "pass:", "-in", manifest])
    require(len(signature) == 64, "invalid Ed25519 signature size")
    (output / (name + ".sig")).write_text(signature.hex() + "\n", encoding="ascii")


def sign(args, output):
    cert = getattr(args, "efi_cert", None)
    require(not args.production or cert, "production signing requires --efi-cert")
    require(args.version.strip() and args.version.isprintable() and len(args.version.encode()) <= 100,
            "invalid release version")
    url = https(args.url)
    public = signing_key(args.key)
    required, extras = verified(args.fire, args.prepared, args.production)
    require(regular(args.prepared / "extras.json").read_bytes() == encode(extras),
            "prepared extras differ from verified KB")
    blobs = args.prepared / "blobs"
    require({p.name for p in blobs.iterdir()} == {p["sha256"] for p in required},
            "unexpected prepared blob set")
    for pin in required:
        with regular(blobs / pin["sha256"]).open("rb") as stream:
            require(transfer(stream, pin["bytes"]) == pin["sha256"], "prepared blob changed")
    with regular(args.image).open("rb") as stream:
        sha = check_image(stream)
    if cert:
        import audit
        audit.verify(args.image, args.prepared, regular(cert), args.production)
    require(all(pin["sha256"] != sha for pin in extras), "image also listed as an extra")
    raw = encode({"schema": "ever-fire/live@1", "version": args.version, "extras": extras,
                  "image": {"url": url, "bytes": BASE_BYTES, "sha256": sha}})
    require(len(raw) <= BLOCK, "catalogue exceeds 1 MiB")
    now = datetime.now(timezone.utc).replace(microsecond=0)
    expires = read(args.prepared / "kb/manifest.json")["expires"]
    require(datetime.fromisoformat(expires) > now, "embedded KB expired while signing")
    sequence = args.sequence if args.sequence is not None else int(now.timestamp())
    require(0 < sequence < 2**63, "sequence out of range")
    sign_document(output, "live.json", raw, args.key)
    sign_document(output, "updates.json", encode({
        "schema": "ever-fire/live-update@1", "sequence": sequence,
        "created": now.isoformat().replace("+00:00", "Z"), "expires": expires,
        "manifest_sha256": hashlib.sha256(raw).hexdigest(),
    }), args.key)
    (output / "public.hex").write_text(public.hex() + "\n", encoding="ascii")
    (output / sha).symlink_to(args.image.resolve(strict=True))


def build(args):
    output = args.output
    require(not os.path.lexists(output), "output already exists")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent, prefix=".live-") as scratch:
        staged = Path(scratch) / "staged"
        staged.mkdir()
        args.action(args, staged)
        require(not os.path.lexists(output), "output already exists")
        staged.rename(output)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    prep = commands.add_parser("prepare")
    prep.set_defaults(action=prepare)
    for name in ("kb", "cache", "output"):
        prep.add_argument("--" + name, type=Path, required=True)
    prep.add_argument("--keys", type=Path, help="trusted development public keys for edge only")
    prep.add_argument("--fire", default="fire")
    prep.add_argument("--download", action="store_true", help="fetch missing bootstrap inputs over HTTPS")
    signing = commands.add_parser("sign")
    signing.set_defaults(action=sign)
    for name in ("prepared", "image", "key", "output"):
        signing.add_argument("--" + name, type=Path, required=True)
    signing.add_argument("--fire", default="fire", help="verify the prepared KB again before signing")
    signing.add_argument("--version", required=True)
    signing.add_argument("--efi-cert", type=Path, help="expected UKI signer, mandatory for production")
    signing.add_argument("--sequence", type=int, help="increasing release number (default: UTC epoch seconds)")
    signing.add_argument("--url", required=True, help="HTTPS location of the base image")
    for command in (prep, signing):
        command.add_argument("--production", action="store_true", help="require stable KB with built-in trust")
    try:
        build(parser.parse_args())
    except (OSError, ValueError, KeyError, TypeError, IndexError, subprocess.CalledProcessError) as exc:
        sys.exit(f"catalog: {exc}")


if __name__ == "__main__":
    main()

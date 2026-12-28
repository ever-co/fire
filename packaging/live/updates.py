#!/usr/bin/python3 -I
# SPDX-License-Identifier: Apache-2.0
"""Authenticated Fire Live refresh. This helper never opens a target device."""

import argparse
from contextlib import contextmanager
from datetime import datetime, timezone
import hashlib
from http.client import HTTPException
import json
import os
from pathlib import Path
import re
import stat
import subprocess
import sys
import tempfile
import time
from urllib.parse import urlsplit
from urllib.request import build_opener

# Isolated Python deliberately omits the script directory. Only the installed
# read-only code supplies helpers. No path in the update store is imported.
sys.path.insert(0, str(Path(__file__).resolve().parent))
import catalog as cat  # noqa: E402

ROOT = Path("/usr/lib/ever-fire-live")
STATE = Path("/run/fire-state")
KB_MAX = 64 * cat.BLOCK
DIGEST = r"[0-9a-f]{64}"
ERRORS = (OSError, ValueError, TypeError, KeyError, IndexError, RecursionError,
          HTTPException, subprocess.SubprocessError)


def require(ok, message):
    if not ok:
        raise ValueError(message)


def folder(path):
    path.mkdir(mode=0o700, exist_ok=True)
    require(stat.S_ISDIR(path.lstat().st_mode), "unexpected directory link")
    return path


def local(path, limit):
    require(cat.regular(path).stat().st_size <= limit, "oversized local input")
    with path.open("rb") as stream:
        raw = stream.read(limit + 1)
    require(len(raw) <= limit, "oversized input")
    return raw


def unique(pairs):
    require(len(dict(pairs)) == len(pairs), "duplicate field")
    return dict(pairs)


def parse(raw):
    value = json.loads(raw.decode("utf-8"), object_pairs_hook=unique)
    require(isinstance(value, dict), "expected an object")
    return value


def digest(raw):
    return hashlib.sha256(raw).hexdigest()


def number(value):
    require(type(value) is int and 0 < value < 2**63, "invalid release number")
    return value


def atomic(path, raw):
    with tempfile.TemporaryDirectory(dir=path.parent) as tmp:
        staged = Path(tmp) / "new"
        with staged.open("xb") as stream:
            stream.write(raw)
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(staged, path)
        if os.name == "posix":
            fd = os.open(path.parent, os.O_DIRECTORY)
            try:
                os.fsync(fd)
            finally:
                os.close(fd)


@contextmanager
def locked(path):
    # A process exit releases the lock, including after interrupted downloads.
    flags = os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0)
    with os.fdopen(os.open(path / ".lock", flags, 0o600), "r+b") as lock:
        require(stat.S_ISREG(os.fstat(lock.fileno()).st_mode), "unexpected lock type")
        if os.name == "nt":
            import msvcrt
            msvcrt.locking(lock.fileno(), msvcrt.LK_NBLCK, 1)
        else:
            import fcntl
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
        yield


def endpoint(url):
    parsed = urlsplit(cat.https(url))
    require(not parsed.query and "?" not in url, "use an HTTPS directory without a query")
    return url.rstrip("/") + "/"


class Source:
    def __init__(self, value, network=False):
        self.base = None
        if isinstance(value, Path):
            require(stat.S_ISDIR(value.lstat().st_mode), "expected a local release directory")
            self.base = value
        else:
            require(network, "HTTPS refresh requires explicit consent")
            self.url = endpoint(value)
            self.deadline = time.monotonic() + 15

    def get(self, name, limit):
        require(re.fullmatch(r"[a-zA-Z0-9][a-zA-Z0-9._-]*", name), "unsafe input name")
        if self.base:
            return local(self.base / name, limit)
        data = bytearray()
        require(time.monotonic() < self.deadline, "refresh deadline")
        with build_opener(cat.SecureRedirect).open(self.url + name, timeout=4) as stream:
            while True:
                require(time.monotonic() < self.deadline, "refresh deadline")
                chunk = stream.read1(min(cat.BLOCK, limit + 1 - len(data)))
                if not chunk:
                    return bytes(data)
                data.extend(chunk)
                require(len(data) <= limit, "oversized response")


def cursor(path):
    if not os.path.lexists(path):
        return 0, ""
    doc = parse(local(path, 1024))
    require(re.fullmatch(DIGEST, doc["digest"]), "invalid saved digest")
    return number(doc["sequence"]), doc["digest"]


def allowed(identity, floor):
    serial, sha = identity
    return serial > floor[0] or identity == floor


def remember(path, identity):
    atomic(path, cat.encode({"sequence": identity[0], "digest": identity[1]}))


def offline_pair(root, installed, live):
    # Fire verifies digests again at use. Here check that an otherwise valid KB
    # cannot retire every offline model or every CPU server in this image.
    index = parse(local(installed / "index/artifacts.json", 8 * cat.BLOCK))
    pins = {row["pin"]["id"]: row["pin"] for row in index["items"]}

    def embedded(name):
        pin = pins[name]
        require(re.fullmatch(DIGEST, pin["sha256"]), "invalid digest")
        path = root / "blobs" / pin["sha256"]
        return path.exists() and cat.regular(path).stat().st_size == pin["bytes"]

    return any(embedded(brain["model"]) and any(
        row["os"] == "linux" and row["arch"] == "x86_64" and row["backend"] == "cpu"
        and ("models" not in row or brain["model"] in row["models"])
        and embedded(row["artifact"]) for row in live["variants"]
    ) for brain in live["brains"])


def sync(fire, state, root, source, channel, initialize):
    def run(*args):
        result = subprocess.run([fire, "--state-dir", state, *args, "--json"],
                                timeout=45, capture_output=True, check=True)
        return parse(result.stdout)

    if initialize:
        run("state", "init")
    args = ["kb", "sync", "--channel", channel, "--kb-source", source]
    dev = (root / "development").is_file()
    if dev:
        args += ["--kb-keys", root / "kb-keys"]
    status = run(*args)
    require(status["synced"] and status["channel"] == channel and status["major"] == 1
            and status["posture"] == "fresh"
            and status["trust"] == ("development" if dev else "built_in")
            and ({"dev"} if dev else {"maintainer", "ci"}).issubset(status["roles"]),
            "untrusted or stale release")
    release = number(status["release"])
    installed = state / "kb/releases" / str(release)
    live = parse(local(installed / "files/brains/live.json", cat.BLOCK))
    require(live["schema"] == "ever-fire/live-brain@1", "missing live setup")
    require(offline_pair(root, installed, live), "no compatible offline model and processor pair")
    return release, digest(local(installed / "manifest.json", cat.BLOCK))


def candidate(source, stage, channel, floor):
    raw = source.get("manifest.json", cat.BLOCK)
    doc = parse(raw)
    identity = number(doc["release"]), digest(raw)
    require(allowed(identity, floor), "rollback or conflicting manifest")
    require(doc["channel"] == channel, "wrong channel")
    name = doc["bundle"]["name"]
    require(name == f"kb-1-{channel}-{identity[0]}.tar.zst", "unexpected archive name")
    size = number(doc["bundle"]["bytes"])
    require(size <= KB_MAX, "KB archive too large")
    stage.mkdir()
    (stage / "manifest.json").write_bytes(raw)
    (stage / "manifest.json.minisig").write_bytes(source.get("manifest.json.minisig", 65536))
    data = source.get(name, size)
    require(len(data) == size and digest(data) == doc["bundle"]["sha256"], "damaged KB archive")
    (stage / name).write_bytes(data)
    return identity


def boot(args):
    # Do not let an expired base or cached release stop a newer, valid inbox update.
    base = args.root / "kb"
    raw = local(base / "manifest.json", cat.BLOCK)
    doc = parse(raw)
    channel = doc["channel"]
    require(channel == ("edge" if (args.root / "development").is_file() else "stable"),
            "unexpected image channel")
    cache = folder(args.state / "store/updates")
    with locked(cache), tempfile.TemporaryDirectory(prefix="live-check-") as work:
        floor_path = cache / "accepted.json"
        saved = cursor(floor_path)
        base_id = number(doc["release"]), digest(raw)
        require(saved[0] != base_id[0] or saved == base_id, "conflicting base and accepted KB")
        floor = saved if saved[0] > base_id[0] else base_id
        inputs = [("base", base)]
        if saved[0]:
            inputs.append(("saved", cache / saved[1]))
        inbox = cache / "inbox"
        if os.path.lexists(inbox):
            inputs.append(("inbox", inbox))
        try:
            if os.path.lexists(cache / "https-url"):
                url = local(cache / "https-url", 2048).decode().strip()
                if url:
                    inputs.append(("https", endpoint(url)))
        except ERRORS:
            print("Fire Live: ignored invalid HTTPS configuration", file=sys.stderr)
        best = None
        for label, location in inputs:
            try:
                stage = Path(work) / label
                identity = candidate(Source(location, label == "https"), stage, channel, floor)
                if best and identity[0] <= best[0][0]:
                    continue
                actual = sync(args.fire, Path(work) / ("state-" + label), args.root, stage, channel, True)
                require(actual == identity, "verification identity mismatch")
                best = identity, stage, label
            except ERRORS:
                print(f"Fire Live: {label} KB unavailable or rejected", file=sys.stderr)
        require(best is not None, "no fresh verified KB at or above the saved release")
        identity, stage, label = best
        if identity != base_id and label != "saved":
            target = cache / identity[1]
            # A prior interrupted copy cannot be published without a full verification.
            folder(target)
            for item in stage.iterdir():
                atomic(target / item.name, item.read_bytes())
        if identity != base_id and identity != saved:
            remember(floor_path, identity)
        installed = sync(args.fire, args.state, args.root, stage, channel, False)
        require(installed == identity, "activation identity mismatch")
        print(f"Fire Live: accepted {channel} KB {identity[0]} from {label}")


def configure(_args):
    cache = folder(STATE / "store/updates")
    result = subprocess.run(["zenity", "--entry", "--title=Fire Live knowledge base",
                             "--text=Check an HTTPS folder on each boot? Enter its address to opt in.\n"
                                    "Leave blank to disable online checks. Only signed releases are accepted."],
                            capture_output=True, text=True)
    if result.returncode:
        return
    url = result.stdout.strip()
    try:
        raw = (endpoint(url) if url else "").encode()
        require(len(raw) <= 2048, "address too long")
        atomic(cache / "https-url", raw)
    except ERRORS:
        subprocess.run(["zenity", "--error", "--text=Use an HTTPS folder without credentials, query or fragment."])
        return
    message = "Online checks enabled for the next boot." if url else "Online checks disabled."
    subprocess.run(["zenity", "--info", "--text=" + message])


def signature(raw, encoded, public, scratch):
    text = encoded.decode("ascii").strip()
    require(re.fullmatch(r"[0-9a-f]{128}", text), "invalid signature encoding")
    key = scratch / "key.der"
    key.write_bytes(bytes.fromhex("302a300506032b6570032100" + public))
    data = scratch / "data"
    data.write_bytes(raw)
    sig = scratch / "signature"
    sig.write_bytes(bytes.fromhex(text))
    subprocess.run(["openssl", "pkeyutl", "-verify", "-rawin", "-pubin", "-inkey", key,
                    "-keyform", "DER", "-in", data, "-sigfile", sig], check=True, capture_output=True)


def metadata(source, public, scratch, floor, minimum):
    feed_raw = source.get("updates.json", 4096)
    signature(feed_raw, source.get("updates.json.sig", 512), public, scratch)
    feed = parse(feed_raw)
    require(feed["schema"] == "ever-fire/live-update@1", "unsupported release feed")
    now = datetime.now(timezone.utc)
    require(datetime.fromisoformat(feed["created"]) <= now < datetime.fromisoformat(feed["expires"]),
            "release is not yet valid or has expired")
    identity = number(feed["sequence"]), feed["manifest_sha256"]
    require(allowed(identity, floor) and identity[0] >= minimum, "rollback or conflicting catalogue")
    raw = source.get("live.json", cat.BLOCK)
    require(digest(raw) == identity[1], "wrong catalogue")
    sig = source.get("live.json.sig", 512)
    signature(raw, sig, public, scratch)
    info = parse(raw)
    image = info["image"]
    require(info["schema"] == "ever-fire/live@1" and image["bytes"] == cat.BASE_BYTES
            and re.fullmatch(DIGEST, image["sha256"]), "invalid image descriptor")
    cat.https(image["url"])
    return identity, image, raw, sig


def creator(args):
    if args.output_image is not None:
        require(not os.path.lexists(args.output_image), "image output already exists")
    public = local(args.public_key, 128).decode("ascii").strip()
    require(re.fullmatch(DIGEST, public), "expected a trusted 32-byte public key")
    source = Source(args.source if args.source.startswith("https://") else Path(args.source),
                    args.download)
    cache = folder(args.cache)
    with locked(cache), tempfile.TemporaryDirectory(dir=cache) as tmp:
        scratch = Path(tmp)
        pointer = cache / "accepted.json"
        identity, image, raw, sig = metadata(source, public, scratch, cursor(pointer), args.minimum)
        dest = folder(cache / identity[1])
        image_file = dest / image["sha256"]
        if os.path.lexists(image_file):
            with cat.regular(image_file).open("rb") as stream:
                require(cat.check_image(stream) == image["sha256"], "cached image changed")
        else:
            if source.base:
                # The local signer supplies a digest-named link to the assembled image.
                stream = cat.regular((source.base / image["sha256"]).resolve(strict=True)).open("rb")
            else:
                stream = build_opener(cat.SecureRedirect).open(image["url"], timeout=90)
            staged = scratch / "image"
            with stream, staged.open("xb") as out:
                require(cat.transfer(stream, cat.BASE_BYTES, out) == image["sha256"], "wrong image bytes")
                out.flush()
                os.fsync(out.fileno())
            with staged.open("rb") as check:
                require(cat.check_image(check) == image["sha256"], "image changed during staging")
            staged.rename(image_file)
        atomic(dest / "live.json", raw)
        atomic(dest / "live.json.sig", sig)
        remember(pointer, identity)
        manifest = dest / "live.json"
        if args.output_image is not None:
            subprocess.run([args.creator_bin, "image", "--manifest", manifest.resolve(),
                            "--cache", cache.resolve(), "--offline", "--output",
                            args.output_image.absolute()], check=True)
        else:
            print(manifest)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(required=True)
    run = commands.add_parser("boot")
    run.set_defaults(action=boot)
    run.add_argument("--root", type=Path, default=ROOT)
    run.add_argument("--state", type=Path, default=STATE)
    run.add_argument("--fire", default="fire")
    commands.add_parser("configure").set_defaults(action=configure)
    refresh = commands.add_parser("creator")
    refresh.set_defaults(action=creator)
    refresh.add_argument("--source", required=True, help="local folder or opt-in HTTPS directory")
    refresh.add_argument("--public-key", required=True, type=Path)
    refresh.add_argument("--cache", required=True, type=Path)
    refresh.add_argument("--minimum", type=int, default=1)
    refresh.add_argument("--download", action="store_true")
    refresh.add_argument("--output-image", type=Path, help="also create a new offline image file")
    refresh.add_argument("--creator-bin", default="fire-usb", help="trusted creator executable")
    args = parser.parse_args()
    try:
        args.action(args)
    except ERRORS as error:
        # Keep server URLs and local paths out of the boot transcript.
        message = str(error) if type(error) is ValueError else type(error).__name__
        sys.exit(f"Fire Live: refresh failed ({message})")


if __name__ == "__main__":
    main()

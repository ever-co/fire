#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Exercise an optional, pinned Colibri CPU build against the same immutable GGUF.

An isolated development check only. No package install, model conversion, global
library replacement, saved credential, or change to the Fire runtime catalogue.
"""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import secrets
import signal
import socket
import subprocess
import sys
import tarfile
import tempfile
import time

# https://github.com/JustVugg/colibri/releases/tag/v2.4.0, Linux x86_64, 2026-12-15
ARCHIVE = "0391c357e8100bdc45c31dfa90aca9968a8012fd359171c6fd174b49ce105a76"
MODEL = "00fe7986ff5f6b463e62455821146049db6f9313603938a70800d1fb69ef11a4"
ALIAS = "qwen3-5-4b"
HOST = "127.0.0.1"


def verify(stream, expected):
    if hashlib.file_digest(stream, "sha256").hexdigest() != expected:
        raise ValueError("unexpected SHA-256")
    stream.seek(0)


def extract(archive, directory):
    with archive.open("rb") as stream:
        verify(stream, ARCHIVE)
        with tarfile.open(fileobj=stream, mode="r:gz") as package:
            if any(not (entry.isfile() or entry.isdir()) for entry in package):
                raise ValueError("links and special entries are forbidden")
            package.extractall(directory, filter="data")


def request(port, path, key, payload=None):
    connection = http.client.HTTPConnection(HOST, port, timeout=3 if payload is None else 180)
    try:
        headers = {"Content-Type": "application/json"}
        if key:
            headers["Authorization"] = "Bearer " + key
        body = json.dumps(payload) if payload is not None else None
        connection.request("POST" if body else "GET", path, body=body, headers=headers)
        response = connection.getresponse()
        return response.status, response.read(65536)
    finally:
        connection.close()


def exercise(server, port, key):
    deadline = time.monotonic() + 180
    while time.monotonic() < deadline:
        if server.poll() is not None:
            raise RuntimeError("the optional server exited during startup")
        try:
            status, data = request(port, "/v1/models", key)
            if status == 200 and any(row["id"] == ALIAS for row in json.loads(data)["data"]):
                break
        except OSError:
            pass
        time.sleep(1)
    else:
        raise RuntimeError("the optional server did not start")
    body = {"model": ALIAS, "max_tokens": 24, "temperature": 0, "stream": False,
            "enable_thinking": False,
            "messages": [{"role": "user", "content": "Answer with the single word blue."}]}
    path = "/v1/chat/completions"
    if request(port, path, None, body)[0] not in (401, 403):
        raise RuntimeError("unauthenticated chat was not refused")
    status, data = request(port, path, key, body)
    if status != 200 or json.loads(data)["choices"][0]["message"]["content"].strip().casefold() != "blue":
        raise RuntimeError(f"unexpected chat response, HTTP {status}")
    print("Colibri proof: authenticated CPU chat HTTP 200 blue", flush=True)


def stop(server):
    # The gateway can have a separate model worker. Close both even if the
    # gateway exited early. The test owns a unique process group.
    try:
        os.killpg(server.pid, signal.SIGTERM)
    except ProcessLookupError:
        pass
    try:
        server.wait(timeout=10)
    except subprocess.TimeoutExpired:
        pass
    try:
        os.killpg(server.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass
    server.wait(timeout=10)


def run(archive, model):
    if os.geteuid() == 0:
        raise PermissionError("use an ordinary account")
    with model.open("rb") as stream:
        verify(stream, MODEL)
    with tempfile.TemporaryDirectory(prefix="fire-colibri-") as work:
        root = Path(work).resolve()
        engine, imported = root / "engine", root / "model"
        extract(archive, engine)
        link = root / "model.gguf"
        link.symlink_to(model.resolve(strict=True))
        env = {"HOME": str(root), "TMPDIR": str(root), "PATH": "/usr/bin:/bin",
               "OMP_NUM_THREADS": "4", "PYTHONDONTWRITEBYTECODE": "1"}
        subprocess.run([sys.executable, "-B", engine / "tools/gguf_import.py", link, imported,
                        "--mode", "link"], cwd=root, env=env, check=True, timeout=120)
        metadata = json.loads((imported / "gguf.json").read_text())
        if (metadata["mode"] != "link" or metadata["arch"] != "qwen35"
                or not Path(metadata["gguf"]).samefile(model)):
            raise ValueError("expected an in-place import of the embedded model")
        print("Colibri proof: verified 2.4.0 and referenced the embedded 4B file", flush=True)
        with socket.socket() as sock:
            sock.bind((HOST, 0))
            port = sock.getsockname()[1]
        key = secrets.token_hex(32)
        cmd = [sys.executable, "-B", engine / "coli", "serve", "--gpu", "none",
               "--no-think", "--ctx", "2048", "--model", imported, "--model-id", ALIAS,
               "--host", HOST, "--port", str(port)]
        server = subprocess.Popen(cmd, cwd=engine, env={**env, "COLI_API_KEY": key},
                                  start_new_session=True, stdin=subprocess.DEVNULL,
                                  stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            exercise(server, port, key)
        finally:
            stop(server)
        print("Colibri proof: server stopped", flush=True)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    parser.add_argument("model", type=Path)
    args = parser.parse_args()
    run(args.archive, args.model)

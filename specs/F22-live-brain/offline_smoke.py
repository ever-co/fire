# SPDX-License-Identifier: Apache-2.0
"""Linux smoke test for an explicitly provided development fixture. No network downloads."""

import argparse
import http.client
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import tempfile


def serve(fire, env, model, key):
    # The endpoint and its own engine run only for this check.
    with subprocess.Popen(
        [fire, "serve", "--port", "0", "--json"],
        env=env, stdout=subprocess.PIPE, start_new_session=True,
    ) as child:
        try:
            with selectors.DefaultSelector() as selector:
                selector.register(child.stdout, selectors.EVENT_READ)
                if not selector.select(300):
                    raise TimeoutError("local API did not start")
                ready = json.loads(child.stdout.readline())
            if not any(item["serving"] for item in ready["engines"]):
                raise RuntimeError("no serving engine")
            payload = json.dumps({
                "model": model,
                "messages": [{"role": "user", "content": "Answer with the single word blue."}],
                "temperature": 0, "max_tokens": 64, "stream": False,
                "chat_template_kwargs": {"enable_thinking": False},
            })
            conn = http.client.HTTPConnection("127.0.0.1", ready["port"], timeout=300)
            try:
                conn.request("POST", "/v1/chat/completions", body=payload, headers={
                    "Content-Type": "application/json", "Authorization": f"Bearer {key}",
                })
                response = conn.getresponse()
                if response.status != 200:
                    raise RuntimeError(f"chat HTTP {response.status}")
                reply = json.loads(response.read(1024 * 1024))
                content = reply["choices"][0]["message"]["content"].strip()
                if content.casefold() != "blue":
                    raise RuntimeError("the served model did not return the requested word")
                print("Authenticated local chat", content, flush=True)
            finally:
                conn.close()
        finally:
            if child.poll() is None:
                child.send_signal(signal.SIGINT)
                try:
                    child.wait(timeout=30)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()


def check_service(fire, env, model, run):
    key = run("keys", "create", "live-smoke")
    try:
        serve(fire, env, model, key["key"])
    finally:
        revoked = run("keys", "revoke", key["key_id"])
        if not revoked.get("revoked"):
            raise RuntimeError("smoke test key was not revoked")
    print("Stopped local service and revoked the test key", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--fire", required=True, type=Path)
    parser.add_argument("--image", required=True, type=Path)
    parser.add_argument("--test-keys", required=True, type=Path)
    parser.add_argument("--model", required=True)
    parser.add_argument("--channel", default="edge")
    args = parser.parse_args()
    fire = args.fire.resolve(strict=True)
    image = args.image.resolve(strict=True)
    keys = args.test_keys.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="ever-fire-smoke-") as scratch:
        root = Path(scratch)
        empty = root / "no-downloads"
        empty.mkdir()
        state = root / "state"
        env = dict(os.environ, FIRE_STATE_DIR=str(state), FIRE_LIVE_ROOT=str(image))
        env.pop("FIRE_SCOPE", None)
        env.pop("FIRE_LIVE_EXTRAS", None)

        def run(*command):
            result = subprocess.run(
                [fire, *command, "--json"], env=env, stdout=subprocess.PIPE,
                timeout=3600, check=False,
            )
            document = json.loads(result.stdout)
            if result.returncode:
                raise RuntimeError(f"{command[0]} failed with status {result.returncode}")
            return document

        run("state", "init")
        synced = run("kb", "sync", "--channel", args.channel,
                     "--kb-source", image / "kb", "--kb-keys", keys)
        if synced["trust"] != "development":
            raise RuntimeError("requires an isolated development fixture")
        diagnostic = run("brain", "test", "--brain", "local")
        if (not diagnostic["passed"] or diagnostic["brain"]["kind"] != "local"
                or diagnostic["action"].get("candidate") != "check.first"
                or diagnostic["usage"]["completion_tokens"] <= 0):
            raise RuntimeError("the embedded model did not select the test candidate")
        print("Local answer", diagnostic["action"], diagnostic["usage"], flush=True)
        requested = ["--intent", "balanced", "--model", args.model]
        plan = run("plan", *requested)
        if (plan["outcome"] != "planned" or plan["brain"]["kind"] != "local"
                or plan["brain"].get("calls", 0) <= 0):
            raise RuntimeError("the live planner did not complete locally")
        if any(action["safety"] not in ("S0", "S1") for action in plan["actions"]):
            raise RuntimeError("unexpected setup class in the fixture")
        consent = []
        for item in plan["consents"]:
            if item["flag"] != "large_download":
                raise RuntimeError("unexpected consent in the fixture")
            consent.extend(["--consent", item["flag"]])
        # Exercise the normal setup independently of the already verified live plan.
        # Its alternate transport is an empty directory, so any missing pin fails.
        run("setup", *requested, "--brain", "none", "--yes", *consent,
            "--artifact-source", empty)
        active = json.loads((state / "active.json").read_text(encoding="utf-8"))
        model = active["slots"][0]["model"]
        check_service(fire, env, model, run)


if __name__ == "__main__":
    main()

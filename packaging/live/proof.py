#!/usr/bin/python3
# SPDX-License-Identifier: Apache-2.0
"""Offline VM test. Setup requires a second, explicit development-only firmware flag."""
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import runpy
import subprocess
import time


def check(ok, message):
    if not ok:
        raise RuntimeError(message)


def ask(*args):
    result = subprocess.run(["/usr/bin/fire", *args, "--json"], stdout=subprocess.PIPE)
    parsed = json.loads(result.stdout)
    if result.returncode:
        code = (parsed.get("error") or {}).get("code") or f"exit status {result.returncode}"
        raise RuntimeError(f"Fire refused {args[0]}: {code}")
    return parsed


def check_journal(events, root):
    results = [e["outputs"] for e in events if e["kind"] == "result" and e.get("result") == "ok"]
    found = {a["sha256"] for a in results if a.get("fetched") is False and "sha256" in a}
    check(len(found) >= 2 and all((root / "blobs" / h).is_file() for h in found),
          "expected bundled engine and model")
    check(not any(a.get("fetched") for a in results), "unexpected download")
    phases = {e["state"] for e in events}
    check({"BENCH", "TUNE", "VERIFY", "PUBLISH"} <= phases, "setup phases incomplete")
    # The journal records transitions on the state being left.
    check(events[-1].get("transition") == {"from": "PUBLISH", "to": "DONE"},
          "publication did not finish")


def recipe_records(events):
    """Project only the fields read by apps/e2e/nightly/run-logs.ts."""
    def token(value, form):
        check(isinstance(value, str) and re.fullmatch(form, value), "invalid recipe identifier")
        return value

    for event in events:
        kind = event["kind"]
        output = event.get("outputs") or {}
        step = event.get("step") or {}
        if kind == "note" and output.get("code") == "profile_recorded":
            hardware = token(output["hardware_class"], r"[a-z0-9-]+\.(?:xs|s|m|l|xl|xxl)")
            yield {"kind": kind, "outputs": {"code": "profile_recorded", "hardware_class": hardware}}
        elif kind == "note" and output.get("code") == "release_recorded":
            release = output["kb_release"]
            check(type(release) is int and release > 0, "invalid KB release")
            yield {"kind": kind, "outputs": {"code": "release_recorded", "kb_release": release}}
        elif kind in ("step", "result") and all(step.get(k) for k in ("recipe", "variant", "id")):
            row = {"kind": kind, "run_id": token(event["run_id"], r"run_[A-Z0-9]{26}"),
                   "step": {"recipe": token(step["recipe"], r"[a-z]+\.[a-z0-9.-]+/[a-z]+"),
                            "variant": token(step["variant"], r"[a-z0-9-]{1,128}"),
                            "id": token(step["id"], r"[a-z0-9-]{1,128}")}}
            if kind == "result":
                row["result"] = event.get("result") if event.get("result") in ("ok", "skipped") else "failed"
                duration = event.get("duration_ms")
                if type(duration) is int and duration >= 0:
                    row["duration_ms"] = duration
            yield row


def emit_evidence(events):
    version = subprocess.check_output(["/usr/bin/fire", "--version"], text=True).split()[1]
    check(re.fullmatch(r"[a-zA-Z0-9.+_-]+", version), "invalid build version")
    system = platform.freedesktop_os_release()
    metadata = {"os": "linux " + system["ID"] + " " + system["VERSION_ID"],
                "date": time.strftime("%Y-%m-%d", time.gmtime()), "fireVersion": version}
    records = list(recipe_records(events))
    print("Fire evidence: " + json.dumps({"where": metadata, "count": len(records)}), flush=True)
    for record in records:
        print("Fire recipe: " + json.dumps(record, separators=(",", ":")), flush=True)


def chat(root, state, start):
    """Run the same planner, executor and authenticated API in one isolated boot."""
    check(Path("/sys/class/dmi/id/sys_vendor").read_text().strip() == "QEMU", "requires QEMU")
    check(not (state / "active.json").exists(), "unexpected prior activation")
    trial = root / "colibri_smoke.py"
    if trial.exists():
        check((root / "development").is_file(), "development trial only")
        smoke = runpy.run_path(str(trial))
        smoke["run"](root / "colibri-test.tar.gz", root / "blobs" / smoke["MODEL"])
    denied = state / "no-downloads"
    denied.mkdir(mode=0o700)
    model = "model.qwen3-5-4b"
    request = ["--intent", "balanced", "--model", model]
    preview = ask("plan", *request, "--brain", "none")
    check(preview["outcome"] == "planned" and preview["actions"]
          and all(a["safety"] in ("S0", "S1") for a in preview["actions"]),
          "unexpected action class in test fixture")
    flags = [c["flag"] for c in preview["consents"]]
    check(flags in ([], ["large_download"]), "unexpected fixture consent")
    consent = ["--consent", "large_download"] if flags else []
    argv = ["/usr/bin/fire", "setup", *request, "--brain", "local",
            "--max-class", "S2", "--yes", *consent,
            "--artifact-source", str(denied), "--json"]
    print("Fire proof: starting approved offline S1 setup", flush=True)
    seen = set()
    with subprocess.Popen(argv, stdout=subprocess.PIPE) as process:
        while True:
            try:
                data, _ = process.communicate(timeout=3)
                break
            except subprocess.TimeoutExpired:
                for path in (state / "runs").glob("*/journal.jsonl"):
                    for row in path.read_bytes().splitlines():
                        try:
                            event = json.loads(row)
                        except ValueError:
                            continue  # in-progress append
                        stage = event.get("state")
                        if stage and stage not in seen:
                            seen.add(stage)
                            print(f"Fire proof: {stage} at {time.monotonic()-start:.1f}s", flush=True)
    report = json.loads(data)
    if process.returncode:
        for path in (state / "runs").glob("*/journal.jsonl"):
            for entry in path.read_text().splitlines()[-12:]:
                row = json.loads(entry)
                detail = row.get("outputs", {})
                print("Fire proof: detail", row.get("state"), detail.get("action"),
                      detail.get("code"), detail.get("failed"), flush=True)
        raise RuntimeError("offline setup refused: " + str(report.get("error", {}).get("code")))
    check(report["status"] == "succeeded", "installation did not succeed")
    directory = state / "runs" / report["run_id"]
    review = json.loads((directory / "review.json").read_text())
    brain = review["brain"]
    check(brain["kind"] == "local" and brain["calls"] > 0 and not brain["leaves_machine"],
          "setup did not plan locally")
    check(all(a["safety"] in ("S0", "S1") for a in review["actions"]), "non-local action")
    print(f"Fire proof: PASS local plan, {brain['calls']} calls, {time.monotonic()-start:.1f}s", flush=True)
    events = [json.loads(row) for row in (directory / "journal.jsonl").read_text().splitlines()]
    check_journal(events, root)
    check(json.loads((directory / "run.json").read_text())["state"] == "DONE", "run incomplete")
    active = json.loads((state / "active.json").read_text())
    check(active["run_id"] == report["run_id"] and active["slots"][0]["model"] == model,
          "wrong activation")
    print("Fire proof: PASS activated bundled model and engine", flush=True)
    smoke = runpy.run_path(str(root / "offline_smoke.py"))
    smoke["check_service"]("/usr/bin/fire", os.environ.copy(), model, ask)
    check(all(k.get("revoked") for k in ask("keys", "list")["keys"]), "key still active")
    emit_evidence(events)
    print(f"Fire proof: PASS authenticated offline chat and revocation, {time.monotonic()-start:.1f}s",
          flush=True)


def main():
    start = time.monotonic()
    root = Path(os.environ["FIRE_LIVE_ROOT"])
    state = Path(os.environ["FIRE_STATE_DIR"])
    check((root / "development").is_file() and os.getuid() != 0, "test requires development user")
    check({iface.name for iface in Path("/sys/class/net").iterdir()} == {"lo"}, "test requires no NIC")
    check(not (state / ".first-session").exists(), "old session was reused")
    check(not any(" /dev/vd" in row or row.startswith("/dev/vd")
                  for row in Path("/proc/mounts").read_text().splitlines()), "other disk mounted")
    check(len(Path("/proc/swaps").read_text().splitlines()) == 1, "swap active")
    # Use the same private directory as the desktop session for this account.
    temporary = Path.home() / "tmp"
    temporary.mkdir(exist_ok=True, mode=0o700)
    os.environ["TMPDIR"] = str(temporary)
    # Only a synthetic digest in this test image. Re-run to prove real cache reuse.
    sample = b"Ever Fire Live cache self-test v1\n"
    digest = hashlib.sha256(sample).hexdigest()
    stored = state / "store/blobs" / digest
    if stored.exists():
        check(stored.is_file() and not stored.is_symlink() and stored.read_bytes() == sample,
              "invalid saved cache fixture")
        print("Fire proof: verified a cached file from an earlier boot", flush=True)
    else:
        part = state / "store/downloads" / (digest + ".part")
        with part.open("xb") as file:
            file.write(sample)
        part.rename(stored)
        check(stored.read_bytes() == sample, "promotion failed")
        print("Fire proof: atomic store promotion succeeded", flush=True)
    for path in Path(os.environ["FIRE_LIVE_EXTRAS"]).iterdir():
        with (state / "store/blobs" / path.name).open("rb") as src:
            check(hashlib.file_digest(src, "sha256").hexdigest() == path.name, "bad optional file")
    print("Fire proof: private user, offline, delivery cache verified", flush=True)
    ask("state", "init")
    subprocess.run([root / "updates.py", "boot", "--root", root, "--state", state], check=True)
    print("Fire proof: signed KB accepted, asking the local brain", flush=True)
    if Path("/sys/firmware/qemu_fw_cfg/by_name/opt/ever-fire/chat/raw").exists():
        return chat(root, state, start)
    # A setup brain is independent of the model a user wants to serve. On a
    # smaller host let Fire choose the served model from the eligible shortlist.
    small = Path("/sys/firmware/qemu_fw_cfg/by_name/opt/ever-fire/small/raw").exists()
    request = [] if small else ["--model", "model.qwen3-5-4b"]
    result = ask("plan", "--intent", "balanced", *request)
    brain = result.get("brain", {})
    check(brain.get("kind") == "local" and brain.get("calls", 0) > 0, "planner fell back")
    check(result.get("outcome") == "planned", "no applicable plan")
    if small:
        print("Fire proof: PASS automatic served model selection", flush=True)
    print(f"Fire proof: PASS local plan, {brain['calls']} calls, {time.monotonic()-start:.1f}s", flush=True)


if __name__ == "__main__":
    main()

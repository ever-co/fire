#!/usr/bin/python3
# SPDX-License-Identifier: Apache-2.0
"""A local test child packaged in a temporary archive by the Linux supervisor tests."""

import http.server
import json
import os
from pathlib import Path
import sys


if sys.argv[1:2] == ["--enumerate"]:
    print("VK2: Test Adapter (8192 MiB, 6144 MiB free)")
    if sys.argv[2:] == ["oversize"]:
        print("extra output\n" * 8192)
    if sys.argv[2:] == ["error"]:
        sys.exit(1)
    sys.exit(0)

mode, journal, host, port, model, alias, *device = sys.argv[1:]
assert host == "127.0.0.1"
assert Path(model).read_bytes() == b"model fixture"
assert alias == "fixture.weights"
assert device == ([] if mode.startswith("cpu") else ["VK2", "8"])


def record(event, data=None):
    line = dict(mode=mode, event=event, pid=os.getpid(), data=data)
    with open(journal, "a", encoding="utf-8") as log:
        print(json.dumps(line), file=log)


if mode.startswith("cpu"):
    # The preceding child must already have been reaped. A zombie still has /proc.
    for previous in Path(journal).read_text(encoding="utf-8").splitlines():
        assert not Path("/proc", str(json.loads(previous)["pid"])).exists()
record("start")
if mode == "exit":
    sys.exit(23)


class Handler(http.server.BaseHTTPRequestHandler):
    def answer(self, status, document):
        data = json.dumps(document).encode()
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def do_GET(self):
        assert self.path == "/health"
        self.answer(200, {"status": "ok"})

    def do_POST(self):
        assert self.path == "/v1/chat/completions"
        request = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        assert request["response_format"]["json_schema"]["strict"]
        record("question", request["messages"])
        if mode in ("failure", "cpu-failure"):
            self.answer(503, {"error": "fixture rejected inference"})
            return
        action = {"action": "propose_slot", "slot": "text",
                  "candidate": "fixture.first", "why": "fixture accepted"}
        content = "not JSON" if mode == "invalid" else json.dumps(action)
        self.answer(200, {"choices": [{"message": {"content": content}, "finish_reason": "stop"}],
                          "usage": {"prompt_tokens": 10, "completion_tokens": 9}})


http.server.HTTPServer((host, int(port)), Handler).serve_forever()

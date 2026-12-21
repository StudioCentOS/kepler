#!/usr/bin/env python3
"""A stand-in for an OpenAI-compatible model, used only by the smoke test.

It answers POST /v1/chat/completions with a streamed chat-completions body, so the smoke test
proves the control plane's client, the SSE parser and the turn persistence without a real model and
without a key. The answer is canned: the last user message chooses between a valid order and an
order that breaks a rule.

This file is a fixture, not a product: do not deploy it.
"""

import argparse
import json
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

VALID_ORDER = """---
model: opencode/nemotron-3-nano
kind: file
files:
  - src/greet.rs
  - src/greet_test.rs
read: src/lib.rs
verify: cargo test
---
GOAL: `greet` returns the name it is given.
1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`.
2. In `src/greet_test.rs` write one test that calls `greet("ciro")`.
CHECK:
- `greet` is exported from `src/greet.rs`.
- The test in `src/greet_test.rs` passes."""

BROKEN_ORDER = """---
model: opencode/nemotron-3-nano
kind: file
files:
  - src/greet.rs
read: src/lib.rs
verify: cargo test
---
GOAL: `greet` returns the name it is given.
1. Create `src/greet.rs` with `pub fn greet(name: &str) -> String`."""


def answer_for(messages):
    last = ""
    for message in reversed(messages):
        if message.get("role") == "user":
            last = message.get("content", "")
            break
    order = BROKEN_ORDER if "no-check" in last else VALID_ORDER
    return f"Here is the plan.\n\n```\n{order}\n```\n\nOne point remains open: the name of the reviewer."


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *args):  # keep the CI log quiet
        pass

    def do_GET(self):
        if self.path == "/health":
            self._json(200, {"status": "ok"})
        else:
            self._json(404, {"error": "not found"})

    def do_POST(self):
        length = int(self.headers.get("content-length", "0"))
        try:
            body = json.loads(self.rfile.read(length) or b"{}")
        except json.JSONDecodeError:
            return self._json(400, {"error": "the request is not JSON"})

        if self.path != "/v1/chat/completions":
            return self._json(404, {"error": "not found"})
        messages = body.get("messages") or []
        if not messages or messages[0].get("role") != "system":
            return self._json(400, {"error": "the system prompt is missing"})
        if not body.get("stream"):
            return self._json(400, {"error": "the request does not ask for a stream"})

        text = answer_for(messages)
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-store")
        self.send_header("connection", "close")
        self.end_headers()

        for start in range(0, len(text), 24):
            delta = {"choices": [{"delta": {"content": text[start:start + 24]}}]}
            self.wfile.write(f"data: {json.dumps(delta)}\n\n".encode())
            self.wfile.flush()
        self.wfile.write(b"data: [DONE]\n\n")
        self.wfile.flush()

    def _json(self, status, payload):
        body = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--port", type=int, default=18083)
    args = parser.parse_args()
    server = ThreadingHTTPServer(("127.0.0.1", args.port), Handler)
    server.serve_forever()


if __name__ == "__main__":
    main()

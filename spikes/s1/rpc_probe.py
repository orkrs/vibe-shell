#!/usr/bin/env python3
"""SP-1: drive `vibe-app-server` over stdio JSON-RPC (newline-delimited JSON).

Usage:
  rpc_probe.py --scenario steps.json --transcript out.jsonl [--stderr err.log]

Scenario is a JSON list of steps:
  {"send":   {...request...}}      send, wait for the matching response (timeout)
  {"notify": {...notification...}} send with no id, no response expected
  {"sleep":  ms}                   let notifications arrive
  {"note":   "text"}               mark a point in the transcript

Every server message is written verbatim to the transcript, in arrival order.
"""
import argparse
import json
import os
import select
import subprocess
import sys
import time

SERVER = os.environ.get("SP1_SERVER", "vibe-app-server")


class Conn:
    def __init__(self, stderr_path):
        self._err = open(stderr_path, "wb")
        self.proc = subprocess.Popen(
            [SERVER],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=self._err,
            bufsize=0,
        )
        self.buf = b""
        self.closed = False
        self.transcript = []
        self.pending = []  # messages read while waiting for something else

    def send(self, obj):
        line = json.dumps(obj, separators=(",", ":")).encode() + b"\n"
        try:
            self.proc.stdin.write(line)
            self.proc.stdin.flush()
        except (BrokenPipeError, ValueError):
            self.transcript.append({"t": round(time.monotonic() - self.t0, 3),
                                    "dir": "out", "msg": obj,
                                    "error": "broken_pipe: server closed stdin"})
            self.closed = True
            return False
        self.transcript.append({"t": round(time.monotonic() - self.t0, 3),
                                "dir": "out", "msg": obj})

    def read_one(self, timeout):
        deadline = time.monotonic() + timeout
        while True:
            if b"\n" in self.buf:
                line, self.buf = self.buf.split(b"\n", 1)
                if line.strip():
                    msg = json.loads(line)
                    self.transcript.append({"t": round(time.monotonic() - self.t0, 3),
                                            "dir": "in", "msg": msg})
                    return msg
                continue
            left = deadline - time.monotonic()
            if left <= 0:
                return None
            r, _, _ = select.select([self.proc.stdout], [], [], min(left, 0.2))
            if self.proc.stdout in r:
                chunk = os.read(self.proc.stdout.fileno(), 65536)
                if not chunk:
                    return None
                self.buf += chunk

    def wait_response(self, want_id, timeout):
        for idx, msg in enumerate(self.pending):
            if msg.get("id") == want_id and ("result" in msg or "error" in msg):
                return self.pending.pop(idx)
        deadline = time.monotonic() + timeout
        while time.monotonic() < deadline:
            msg = self.read_one(max(0.05, deadline - time.monotonic()))
            if msg is None:
                return None
            if msg.get("id") == want_id and ("result" in msg or "error" in msg):
                return msg
            self.pending.append(msg)
        return None

    def pump(self, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            msg = self.read_one(min(0.2, max(0.01, deadline - time.monotonic())))
            if msg is not None:
                self.pending.append(msg)

    def close(self):
        try:
            self.proc.stdin.close()
        except OSError:
            pass
        try:
            self.proc.wait(timeout=10)
        except subprocess.TimeoutExpired:
            self.proc.kill()
            self.proc.wait()
        self._err.close()


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--scenario", required=True)
    ap.add_argument("--transcript", required=True)
    ap.add_argument("--stderr", required=True)
    ap.add_argument("--timeout", type=float, default=45.0)
    a = ap.parse_args()

    steps = json.load(open(a.scenario))
    conn = Conn(a.stderr)
    conn.t0 = time.monotonic()
    report = {"server_pid": conn.proc.pid, "steps": []}
    try:
        for step in steps:
            if "send" in step:
                req = step["send"]
                if conn.send(req) is False:
                    report["steps"].append({"sent": req,
                                            "response": None,
                                            "error": "broken_pipe"})
                    continue
                resp = conn.wait_response(req.get("id"), a.timeout)
                report["steps"].append({"sent": req, "response": resp})
            elif "notify" in step:
                conn.send(step["notify"])
            elif "sleep" in step:
                conn.pump(step["sleep"] / 1000.0)
                notifs = [m for m in conn.pending if "id" not in m]
                report["steps"].append({"sleep_ms": step["sleep"],
                                        "notifications": notifs})
                conn.pending = [m for m in conn.pending if "id" in m]
            elif "note" in step:
                report["steps"].append({"note": step["note"]})
    finally:
        conn.close()
        with open(a.transcript, "w") as f:
            for row in conn.transcript:
                f.write(json.dumps(row, ensure_ascii=False) + "\n")
        report["server_rc"] = conn.proc.returncode

    print(json.dumps(report, ensure_ascii=False, indent=1))
    return 0


if __name__ == "__main__":
    sys.exit(main())

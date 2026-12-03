#!/usr/bin/env python3
"""SP-1: spawn a command in a real PTY, log every byte, wait for a marker, never
send input to the child (no prompts to the model), then terminate the whole
process group.

Usage:
  pty_probe.py --log OUT --timeout 60 --marker '\\x1b]7501;state=' -- CMD [ARG...]

Prints one JSON object on stdout: pid, marker_seen, marker_at_s, bytes, rc, tail.
"""
import argparse
import json
import os
import pty
import select
import signal
import struct
import sys
import termios
import fcntl
import time


def main() -> int:
    ap = argparse.ArgumentParser()
    ap.add_argument("--log", required=True)
    ap.add_argument("--timeout", type=float, default=60.0)
    ap.add_argument("--marker", default="\x1b]7501;state=")
    ap.add_argument("--cols", type=int, default=100)
    ap.add_argument("--rows", type=int, default=30)
    ap.add_argument("--keep-alive", type=float, default=0.0,
                    help="seconds to keep the child alive after the marker")
    ap.add_argument("cmd", nargs=argparse.REMAINDER)
    a = ap.parse_args()

    cmd = a.cmd[1:] if a.cmd and a.cmd[0] == "--" else a.cmd
    if not cmd:
        print("no command", file=sys.stderr)
        return 2

    master, slave = pty.openpty()
    fcntl.ioctl(master, termios.TIOCSWINSZ,
                struct.pack("HHHH", a.rows, a.cols, 0, 0))

    child = os.fork()
    if child == 0:
        try:
            os.close(master)
            os.setsid()
            os.dup2(slave, 0)
            os.dup2(slave, 1)
            os.dup2(slave, 2)
            if slave > 2:
                os.close(slave)
            fcntl.ioctl(0, termios.TIOCSCTTY, 0)
            os.execvp(cmd[0], cmd)
        except BaseException as exc:  # pragma: no cover
            os._exit(127)
    os.close(slave)

    started = time.monotonic()
    marker_at = None
    marker_buf = b""
    marker = a.marker.encode()
    total = 0
    eof = False
    with open(a.log, "wb") as log:
        while True:
            elapsed = time.monotonic() - started
            if marker_at is not None and a.keep_alive <= 0:
                break
            if marker_at is not None and elapsed - marker_at >= a.keep_alive:
                break
            if elapsed > a.timeout:
                break
            r, _, _ = select.select([master], [], [], 0.2)
            if master in r:
                try:
                    chunk = os.read(master, 65536)
                except OSError:
                    chunk = b""
                if not chunk:
                    eof = True
                    break
                total += len(chunk)
                log.write(chunk)
                log.flush()
                if marker_at is None:
                    marker_buf = (marker_buf + chunk)[-8192:]
                    if marker in marker_buf:
                        marker_at = time.monotonic() - started
    # terminate the whole group
    try:
        os.killpg(child, signal.SIGTERM)
    except ProcessLookupError:
        pass
    deadline = time.monotonic() + 5
    rc = None
    while time.monotonic() < deadline:
        pid, status = os.waitpid(child, os.WNOHANG)
        if pid == child:
            rc = os.waitstatus_to_exitcode(status)
            break
        time.sleep(0.05)
    if rc is None:
        try:
            os.killpg(child, signal.SIGKILL)
        except ProcessLookupError:
            pass
        _, status = os.waitpid(child, 0)
        rc = os.waitstatus_to_exitcode(status)
        forced = True
    else:
        forced = False
    os.close(master)

    tail = b""
    try:
        with open(a.log, "rb") as f:
            f.seek(0, os.SEEK_END)
            size = f.tell()
            f.seek(max(0, size - 4096))
            tail = f.read()
    except OSError:
        pass

    print(json.dumps({
        "cmd": cmd,
        "pid": child,
        "marker_seen": marker_at is not None,
        "marker_at_s": None if marker_at is None else round(marker_at, 2),
        "bytes": total,
        "eof_before_timeout": eof,
        "rc": rc,
        "killed": forced,
        "tail_text": tail.decode("utf-8", "replace")[-1200:],
    }, ensure_ascii=False))
    return 0


if __name__ == "__main__":
    sys.exit(main())

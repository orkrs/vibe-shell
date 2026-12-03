#!/usr/bin/env python3
"""vibe-shell / T27: маркер-снимок дерева и детектор изменений.

Формат маркера (v1), разделитель — табуляция, `\\`, `\\t`, `\\n` экранируются:

    # vibe-shell/untouched-marker v1
    # root: logs/session
    # generated_at: 2026-12-02T19:40:00Z
    # files: 4270
    # dirs: 1329
    # bytes: 519229685
    f <sha256> <size> <mtime_ns> <path>
    d <path>
    l <sha256(target)> <target> <path>

Пути — только относительные внутри logs/session, поэтому маркер не светит
домашний каталог. Каталоги хранятся без метаданных: их mtime меняется вместе
с содержимым, а содержимое уже покрыто файлами.
"""

from __future__ import annotations

import hashlib
import os
from dataclasses import dataclass
from datetime import datetime, timezone
from pathlib import Path

MARKER_FORMAT = "vibe-shell/untouched-marker"
MARKER_VERSION = 1
KIND_ORDER = {"MODIFIED": 0, "ADDED": 1, "REMOVED": 2, "TOUCHED": 3, "OTHER": 4}


class MarkerError(Exception):
    """Маркер не разбирается: печатается как FAIL, код возврата 2."""


@dataclass
class Entry:
    kind: str  # "f" | "d" | "l" | "o"
    path: str
    size: int = 0
    mtime_ns: int = 0
    sha: str = ""
    target: str = ""


@dataclass
class Change:
    kind: str
    path: str
    detail: str


def _escape(text: str) -> str:
    return text.replace("\\", "\\\\").replace("\t", "\\t").replace("\n", "\\n")


def _unescape(text: str) -> str:
    out: list[str] = []
    index = 0
    while index < len(text):
        char = text[index]
        if char == "\\" and index + 1 < len(text):
            nxt = text[index + 1]
            out.append({"t": "\t", "n": "\n", "\\": "\\"}.get(nxt, nxt))
            index += 2
            continue
        out.append(char)
        index += 1
    return "".join(out)


def _sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1 << 20), b""):
            digest.update(chunk)
    return digest.hexdigest()


def snapshot_tree(root: Path) -> list[Entry]:
    """Полный обход: файлы (sha256+size+mtime_ns), каталоги, симлинки."""
    entries: list[Entry] = []
    stack: list[Path] = [Path(".")]
    while stack:
        relative = stack.pop()
        with os.scandir(root / relative) as iterator:
            items = sorted(iterator, key=lambda item: item.name)
        for item in items:
            child = relative / item.name
            info = item.stat(follow_symlinks=False)
            if item.is_dir(follow_symlinks=False):
                entries.append(Entry(kind="d", path=str(child)))
                stack.append(child)
            elif item.is_symlink():
                target = os.readlink(root / child)
                entries.append(
                    Entry(
                        kind="l",
                        path=str(child),
                        target=target,
                        size=len(target),
                        mtime_ns=info.st_mtime_ns,
                        sha=hashlib.sha256(target.encode("utf-8")).hexdigest(),
                    )
                )
            elif item.is_file(follow_symlinks=False):
                entries.append(
                    Entry(
                        kind="f",
                        path=str(child),
                        size=info.st_size,
                        mtime_ns=info.st_mtime_ns,
                        sha=_sha256_file(root / child),
                    )
                )
            else:
                entries.append(
                    Entry(kind="o", path=str(child), size=info.st_size, mtime_ns=info.st_mtime_ns)
                )
    entries.sort(key=lambda entry: entry.path)
    return entries


LIVE_HEADER = "live"


def render_marker(
    entries: list[Entry],
    generated_at: str,
    root_label: str,
    live: dict[str, int] | None = None,
) -> str:
    files = [entry for entry in entries if entry.kind == "f"]
    dirs = [entry for entry in entries if entry.kind == "d"]
    total = sum(entry.size for entry in files)
    lines = [
        f"# {MARKER_FORMAT} v{MARKER_VERSION}",
        f"# root: {root_label}",
        f"# generated_at: {generated_at}",
        f"# files: {len(files)}",
        f"# dirs: {len(dirs)}",
        f"# bytes: {total}",
    ]
    if live is not None:
        pairs = ",".join(f"{sid}={pid}" for sid, pid in sorted(live.items()))
        lines.append(f"# {LIVE_HEADER}: {pairs or '-'}")
    for entry in entries:
        if entry.kind == "f":
            lines.append(f"f\t{entry.sha}\t{entry.size}\t{entry.mtime_ns}\t{_escape(entry.path)}")
        elif entry.kind == "d":
            lines.append(f"d\t{_escape(entry.path)}")
        elif entry.kind == "l":
            lines.append(f"l\t{entry.sha}\t{_escape(entry.target)}\t{_escape(entry.path)}")
        else:
            lines.append(f"o\t{entry.size}\t{entry.mtime_ns}\t{_escape(entry.path)}")
    return "\n".join(lines) + "\n"


def parse_marker(text: str) -> tuple[list[Entry], dict[str, str]]:
    entries: list[Entry] = []
    header: dict[str, str] = {}
    for line in text.splitlines():
        if not line:
            continue
        if line.startswith("#"):
            body = line.lstrip("#").strip()
            if ":" in body:
                name, _, value = body.partition(":")
                header[name.strip()] = value.strip()
            continue
        parts = line.split("\t")
        tag = parts[0]
        if tag == "f" and len(parts) >= 5:
            entries.append(
                Entry(
                    kind="f",
                    path=_unescape(parts[4]),
                    sha=parts[1],
                    size=int(parts[2]),
                    mtime_ns=int(parts[3]),
                )
            )
        elif tag == "d" and len(parts) >= 2:
            entries.append(Entry(kind="d", path=_unescape(parts[1])))
        elif tag == "l" and len(parts) >= 4:
            entries.append(Entry(kind="l", sha=parts[1], target=_unescape(parts[2]), path=_unescape(parts[3])))
        elif tag == "o" and len(parts) >= 4:
            entries.append(Entry(kind="o", path=_unescape(parts[3]), size=int(parts[1]), mtime_ns=int(parts[2])))
        else:
            raise MarkerError(f"неразобранная строка {line[:80]!r}")
    if "root" not in header:
        raise MarkerError("нет строки '# root:'")
    entries.sort(key=lambda entry: entry.path)
    return entries, header


def parse_live_header(header: dict[str, str]) -> dict[str, int]:
    """`# live: sid=pid,sid=pid` -> {sid: pid} (пусто, если снимок без лиза)."""
    raw = header.get(LIVE_HEADER, "")
    result: dict[str, int] = {}
    if not raw or raw == "-":
        return result
    for pair in raw.split(","):
        sid, _, pid = pair.partition("=")
        sid = sid.strip()
        try:
            value = int(pid)
        except ValueError:
            continue
        if sid:
            result[sid] = value
    return result


def compare_entries(before: list[Entry], after: list[Entry]) -> list[Change]:
    old_map = {entry.path: entry for entry in before}
    new_map = {entry.path: entry for entry in after}
    changes: list[Change] = []
    for path in sorted(set(old_map) | set(new_map)):
        old = old_map.get(path)
        new = new_map.get(path)
        if old is None and new is not None:
            changes.append(Change("ADDED", path, f"{new.kind} {human_size(new.size)}"))
            continue
        if old is not None and new is None:
            changes.append(Change("REMOVED", path, f"{old.kind} {human_size(old.size)}"))
            continue
        assert old is not None and new is not None
        if old.kind != new.kind:
            changes.append(Change("MODIFIED", path, f"тип {old.kind} -> {new.kind}"))
        elif old.kind in ("f", "l", "o"):
            if old.sha != new.sha or old.size != new.size:
                changes.append(
                    Change(
                        "MODIFIED",
                        path,
                        f"sha256 {old.sha[:12]} -> {new.sha[:12]}, "
                        f"размер {old.size} -> {new.size}, "
                        f"mtime {fmt_mtime(old.mtime_ns)} -> {fmt_mtime(new.mtime_ns)}",
                    )
                )
            elif old.mtime_ns != new.mtime_ns:
                changes.append(
                    Change(
                        "TOUCHED",
                        path,
                        f"содержимое то же, mtime {fmt_mtime(old.mtime_ns)} -> {fmt_mtime(new.mtime_ns)}",
                    )
                )
    changes.sort(key=lambda change: (KIND_ORDER.get(change.kind, 9), change.path))
    return changes


def human_size(size: int) -> str:
    value = float(size)
    if value < 1024:
        return f"{int(value)}Б"
    for unit in ("КиБ", "МиБ", "ГиБ"):
        value /= 1024
        if value < 1024 or unit == "ГиБ":
            return f"{value:.1f}{unit}"
    return f"{value:.1f}ГиБ"


def fmt_mtime(ns: int) -> str:
    stamp = datetime.fromtimestamp(ns / 1e9, tz=timezone.utc)
    return stamp.strftime("%Y-%m-%dT%H:%M:%S.") + f"{stamp.microsecond // 1000:03d}Z"


def now_iso() -> str:
    return datetime.now(tz=timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")

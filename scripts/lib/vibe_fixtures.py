#!/usr/bin/env python3
"""vibe-shell / T27: сборка фикстур, проверка анонимности и сверка «ничего не изменено».

Команды (вызываются из scripts/*.sh, вручную не нужны):

    harvest   прочитать ~/.vibe ТОЛЬКО НА ЧТЕНИЕ, записать анонимизированные
              фикстуры в tests/fixtures/vibe/ и маркер-снимок дерева;
    validate  структура фикстур, форма id, отсутствие реальных путей/id/секретов;
    snapshot  снять маркер дерева;
    check     сравнить дерево с маркером и объяснить различия;
    selftest  самопроверка harvest/validate/check на синтетическом дереве в /tmp.

Раскладка результата harvest:

    tests/fixtures/vibe/listing-summary.root.json    корневая сессия (1 шт.)
    tests/fixtures/vibe/listing-summary.child.json   дочерняя сессия (1 шт.)
    tests/fixtures/vibe/meta.root.json               meta.json корня
    tests/fixtures/vibe/subagents-closed.jsonl       закрытые вложения корня
    tests/fixtures/vibe/lock.json                    лиз сессии (active/*.lock.json)
    tests/fixtures/vibe/untouched.marker.sample      форматная выборка маркера
    tests/fixtures/vibe/harvested/                   vibe home: >=4 проекта, >=10 сессий
    tests/fixtures/vibe/harvested-subagents/          vibe home: 1 родитель + все дети

Деревья `harvested*` — это именно «vibe home», то есть `VibeStore::open(<каталог>)`
ждёт внутри `logs/session/{unified,active,CURRENT}`.
"""

from __future__ import annotations

import argparse
import json
import os
import re
import sys
import tempfile
from collections import Counter
from pathlib import Path
from typing import Any, Iterable

sys.dont_write_bytecode = True  # не оставлять __pycache__ в репозитории
sys.path.insert(0, str(Path(__file__).resolve().parent))

import vibe_anon as anon  # noqa: E402
import vibe_marker as mk  # noqa: E402
from vibe_anon import (  # noqa: E402
    CHILD_RE,
    FOREIGN_HOME_RE,
    PREVIEW_MAX,
    SESSION_SUBDIR,
    UUID_RE,
    FixtureError,
    PathMap,
    Session,
    anon_closed_record,
    anon_current,
    anon_lock,
    anon_meta,
    anon_session_id,
    anon_summary,
    path_counts,
    scan_sessions,
    select_board,
    select_child,
    select_single_root,
)
from vibe_marker import MarkerError  # noqa: E402

REQUIRED_SINGLE = (
    "listing-summary.root.json",
    "listing-summary.child.json",
    "meta.root.json",
    "lock.json",
    "untouched.marker.sample",
)
ANON_RULES = {
    "session_id": "sha256('vibe-shell-anon-v1:<вид>:<id>') -> uuid-подобный id / child-<24hex>",
    "cwd": "по частоте: /home/user/project, /home/user/project-2, ... (/tmp сохраняется)",
    "preview_title_instructions": "нейтральный текст (<= 60 символов) или null",
    "digests": "sha256('vibe-shell-anon-v1:digest:<значение>')",
}


# --------------------------------------------------------------------------
# вывод
# --------------------------------------------------------------------------


def report_line(status: str, name: str, detail: str = "") -> None:
    line = f"{status:<4} {name}"
    if detail:
        line += f": {detail}"
    print(line)


def disp(path: Path) -> str:
    text = str(path)
    home = str(Path.home())
    if text == home:
        return "~"
    if text.startswith(home + "/"):
        return "~" + text[len(home):]
    return text


def _dump_json(path: Path, obj: Any) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(obj, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")


def _dump_text(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


# --------------------------------------------------------------------------
# запись деревьев фикстур
# --------------------------------------------------------------------------


def _write_tree(dest: Path, name: str, sessions: list[Session], pmap: PathMap, notes: dict[str, str]) -> dict:
    session_root = dest / SESSION_SUBDIR
    unified = session_root / "unified"
    active = session_root / "active"
    project_counts: Counter = Counter()
    entries: list[dict[str, Any]] = []
    leases = 0
    for session in sorted(sessions, key=lambda item: item.sid):
        anon_id = anon_session_id(session.sid)
        directory = unified / anon_id
        _dump_json(directory / "listing-summary.json", anon_summary(session.summary, pmap))
        if session.meta is not None:
            _dump_json(directory / "meta.json", anon_meta(session.meta, pmap))
        if session.closed:
            lines = [
                json.dumps(anon_closed_record(record, pmap), ensure_ascii=False, separators=(",", ":"))
                for record in session.closed
            ]
            _dump_text(directory / "subagents-closed.jsonl", "\n".join(lines) + "\n")
        if session.lease is not None:
            _dump_json(active / f"{anon_id}.lock.json", anon_lock(session.lease, pmap))
            leases += 1
        project = pmap.project_id(session.cwd)
        project_counts[project] += 1
        summary_session = (session.summary.get("entry") or {}).get("session") or {}
        entries.append(
            {
                "session_id": anon_id,
                "kind": session.kind,
                "parent_session_id": anon_session_id(str(session.parent_id)) if session.parent_id else None,
                "project_id": project,
                "status": (summary_session.get("status") or {}).get("type"),
                "has_meta": session.meta is not None,
                "has_subagents_closed": bool(session.closed),
                "lease": session.lease is not None,
            }
        )
    for session in sessions:
        if session.current is not None:
            _dump_json(session_root / "CURRENT", anon_current(session.current, pmap))
            break

    manifest = {
        "fixture": name,
        "generated_by": "scripts/harvest-fixtures.sh",
        "source": "~/.vibe/logs/session, только чтение, затем анонимизация",
        "anonymization": ANON_RULES,
        "layout": "vibe home: logs/session/{unified,active,CURRENT}; VibeStore::open(<этот каталог>)",
        "notes": notes,
        "counts": {
            "projects": len(project_counts),
            "sessions": len(sessions),
            "roots": sum(1 for item in sessions if item.kind == "root"),
            "subagents": sum(1 for item in sessions if item.kind != "root"),
            "leases": leases,
        },
        "projects": [{"id": project, "sessions": count} for project, count in sorted(project_counts.items())],
        "sessions": sorted(entries, key=lambda item: item["session_id"]),
    }
    _dump_json(dest / "manifest.json", manifest)
    return manifest


def _harvest(vibe_home: Path, out: Path, marker_path: Path, generated_at: str | None) -> dict[str, Any]:
    tree = vibe_home / SESSION_SUBDIR
    if not tree.is_dir():
        raise FixtureError(
            f"нет дерева сессий Vibe ({tree}) — harvest невозможен; "
            "проверьте --vibe-home или переменную VIBE_HOME"
        )
    home = str(vibe_home.parent) if vibe_home.name == ".vibe" else str(Path.home())
    sessions = scan_sessions(tree)
    pmap = PathMap(
        path_counts(sessions),
        home,
        {session.sid: anon_session_id(session.sid) for session in sessions},
    )

    root = select_single_root(sessions)
    child = select_child(sessions, root)
    if root.meta is None:
        raise FixtureError(f"у корня {root.sid} нет meta.json — без него фикстура неполна")

    out.mkdir(parents=True, exist_ok=True)
    _dump_json(out / "listing-summary.root.json", anon_summary(root.summary, pmap))
    _dump_json(out / "listing-summary.child.json", anon_summary(child.summary, pmap))
    _dump_json(out / "meta.root.json", anon_meta(root.meta, pmap))
    if root.closed:
        lines = [
            json.dumps(anon_closed_record(record, pmap), ensure_ascii=False, separators=(",", ":"))
            for record in root.closed
        ]
        _dump_text(out / "subagents-closed.jsonl", "\n".join(lines) + "\n")
    lease = root.lease
    if lease is None:
        for session in sorted(sessions, key=lambda item: item.sid):
            if session.lease is not None:
                lease = session.lease
                break
    if lease is not None:
        _dump_json(out / "lock.json", anon_lock(lease, pmap))

    roots = [item for item in sessions if item.kind == "root"]
    board = select_board(roots, pmap.order, limit=10)
    board_manifest = _write_tree(
        out / "harvested",
        "harvested",
        board,
        pmap,
        {
            "purpose": "доска M0: минимум 4 проекта и 10 корневых сессий (T21, T26)",
            "scope": "только файлы, которые читает VibeStore; journal/ и chunks/ не включены",
        },
    )

    child_counts = Counter(item.parent_id for item in sessions if item.parent_id)
    richest = max(
        roots,
        key=lambda item: (child_counts.get(item.sid, 0), item.sid),
    )
    children = sorted(
        [item for item in sessions if item.parent_id == richest.sid], key=lambda item: item.sid
    )
    sub_manifest = _write_tree(
        out / "harvested-subagents",
        "harvested-subagents",
        [richest, *children],
        pmap,
        {
            "purpose": "вложения M2: один родитель и все его дети (T37: 48 вложений)",
            "scope": "identity.depth == 1, meta.json только у родителя, instructions = null",
        },
    )

    stamp = generated_at or mk.now_iso()
    sample = mk.snapshot_tree(out / "harvested" / SESSION_SUBDIR)
    _dump_text(out / "untouched.marker.sample", mk.render_marker(sample, stamp, "logs/session"))

    entries = mk.snapshot_tree(tree)
    marker_path.parent.mkdir(parents=True, exist_ok=True)
    # в снимке фиксируем живые лизи: при сверке их изменения объяснимы
    marker_path.write_text(
        mk.render_marker(entries, stamp, "logs/session", live_leases(tree)), encoding="utf-8"
    )

    files = [entry for entry in entries if entry.kind == "f"]
    return {
        "sessions_scanned": len(sessions),
        "root_id": anon_session_id(root.sid),
        "child_id": anon_session_id(child.sid),
        "closed_records": len(root.closed),
        "board": board_manifest["counts"],
        "subagents": sub_manifest["counts"],
        "marker_files": len(files),
        "marker_dirs": sum(1 for entry in entries if entry.kind == "d"),
        "marker_bytes": sum(entry.size for entry in files),
        "marker_path": marker_path,
    }


# --------------------------------------------------------------------------
# проверка фикстур
# --------------------------------------------------------------------------


def _iter_fixture_files(root: Path) -> Iterable[Path]:
    for path in sorted(root.rglob("*")):
        if path.is_file():
            yield path


def _text_of(path: Path) -> str:
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError):
        return ""


def _kind_of(summary: dict) -> str:
    return str(((summary.get("entry") or {}).get("identity") or {}).get("kind") or "")


def _parent_of(summary: dict) -> Any:
    return ((summary.get("entry") or {}).get("identity") or {}).get("parent_session_id")


def _project_of(summary: dict) -> str:
    return str(((summary.get("entry") or {}).get("metadata") or {}).get("cwd") or "")


class Validation:
    def __init__(self) -> None:
        self.ok: list[str] = []
        self.warnings: list[str] = []
        self.problems: list[str] = []

    def check(self, condition: bool, message: str) -> bool:
        (self.ok if condition else self.problems).append(message)
        return condition


def _check_single(fixtures: Path, result: Validation) -> tuple[dict | None, dict | None]:
    for name in REQUIRED_SINGLE:
        result.check((fixtures / name).is_file(), f"фикстура на месте: {name}")
    try:
        root_summary = json.loads((fixtures / "listing-summary.root.json").read_text(encoding="utf-8"))
        child_summary = json.loads((fixtures / "listing-summary.child.json").read_text(encoding="utf-8"))
        json.loads((fixtures / "meta.root.json").read_text(encoding="utf-8"))
        json.loads((fixtures / "lock.json").read_text(encoding="utf-8"))
        result.ok.append("одиночные фикстуры: JSON валиден")
    except (OSError, ValueError) as exc:
        result.problems.append(f"одиночные фикстуры: не читаются или битый JSON: {exc}")
        return None, None

    entry = root_summary.get("entry") or {}
    identity = entry.get("identity") or {}
    result.check(root_summary.get("summary_version") == 1, "root: summary_version == 1")
    result.check(identity.get("kind") == "root", "root: identity.kind == root")
    root_id = str(entry.get("session_id") or "")
    result.check(bool(UUID_RE.match(root_id)), "root: session_id в uuid-формате")
    child_entry = child_summary.get("entry") or {}
    child_identity = child_entry.get("identity") or {}
    child_id = str(child_entry.get("session_id") or "")
    result.check(child_identity.get("kind") == "subagent", "child: identity.kind == subagent")
    result.check(bool(CHILD_RE.match(child_id)), "child: session_id в формате child-<24hex>")
    result.check(
        child_identity.get("parent_session_id") == root_id,
        "child: parent_session_id указывает на корень фикстуры",
    )
    result.check(int(child_identity.get("depth") or 0) == 1, "child: depth == 1")
    status_type = ((entry.get("session") or {}).get("status") or {}).get("type")
    result.check(status_type in {"idle", "running", "failed"}, "root: статус из файлов не Blocked")

    try:
        lock = json.loads((fixtures / "lock.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        lock = {}
    result.check(str(lock.get("session_id") or "") in {root_id, child_id}, "lock.json: сессия из набора фикстур")
    result.check(isinstance(lock.get("process_id"), int), "lock.json: process_id — число")
    result.check(bool(lock.get("acquired_at")), "lock.json: acquired_at заполнен")
    result.check(isinstance(lock.get("lease_version"), int), "lock.json: lease_version — число")
    return root_summary, child_summary


def _check_tree(fixtures: Path, tree_name: str, result: Validation, minimums: dict[str, int]) -> None:
    tree = fixtures / tree_name
    result.check(tree.is_dir(), f"{tree_name}: есть дерево")
    if not tree.is_dir():
        return
    unified = tree / SESSION_SUBDIR / "unified"
    result.check(unified.is_dir(), f"{tree_name}: есть logs/session/unified")
    if not unified.is_dir():
        return
    sessions: list[dict] = []
    for directory in sorted(unified.iterdir()):
        summary_path = directory / "listing-summary.json"
        if not summary_path.is_file():
            result.problems.append(f"{tree_name}/{directory.name}: нет listing-summary.json")
            continue
        try:
            sessions.append(json.loads(summary_path.read_text(encoding="utf-8")))
        except ValueError as exc:
            result.problems.append(f"{tree_name}/{directory.name}: битый JSON ({exc})")
    manifest_path = tree / "manifest.json"
    result.check(manifest_path.is_file(), f"{tree_name}: есть manifest.json")
    if not manifest_path.is_file():
        return
    manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
    counts = manifest.get("counts") or {}
    projects = {_project_of(summary) for summary in sessions}
    result.check(counts.get("sessions") == len(sessions), f"{tree_name}: manifest.sessions == файлов ({len(sessions)})")
    result.check(counts.get("projects") == len(projects), f"{tree_name}: manifest.projects == реальных ({len(projects)})")

    for summary in sessions:
        entry = summary.get("entry") or {}
        sid = str(entry.get("session_id") or "")
        if not (UUID_RE.match(sid) or CHILD_RE.match(sid)):
            result.problems.append(f"{tree_name}: session_id вне формата: {sid!r}")
        status_type = ((entry.get("session") or {}).get("status") or {}).get("type")
        if status_type == "blocked":
            result.problems.append(f"{tree_name}: файловый статус blocked запрещён инвариантом §4.2")
        if status_type not in {"idle", "running", "failed"}:
            result.problems.append(f"{tree_name}: неизвестный статус {status_type!r}")

    if tree_name == "harvested":
        result.check(len(projects) >= minimums["projects"], f"harvested: проектов >= {minimums['projects']} (сейчас {len(projects)})")
        result.check(len(sessions) >= minimums["sessions"], f"harvested: сессий >= {minimums['sessions']} (сейчас {len(sessions)})")
        result.check(all(_kind_of(s) == "root" for s in sessions), "harvested: только корневые сессии (дети — в harvested-subagents)")
    else:
        children = [s for s in sessions if _kind_of(s) != "root"]
        parents = {str((s.get("entry") or {}).get("session_id") or "") for s in sessions if _kind_of(s) == "root"}
        result.check(len(children) >= minimums["subagents"], f"harvested-subagents: вложений >= {minimums['subagents']} (сейчас {len(children)})")
        result.check(bool(parents), "harvested-subagents: есть родитель")
        result.check(all(str(_parent_of(s)) in parents for s in children), "harvested-subagents: дети ссылаются на родителя дерева")


def _check_anonymity(fixtures: Path, vibe_home: Path | None, result: Validation) -> None:
    leaks: list[str] = []
    for path in _iter_fixture_files(fixtures):
        text = _text_of(path)
        if not text:
            continue
        relative = path.relative_to(fixtures)
        for match in FOREIGN_HOME_RE.finditer(text):
            leaks.append(f"{relative}: путь {match.group(0)!r}")
        for pattern, _replacement in anon.SECRET_VALUE_RES:
            if pattern.search(text):
                leaks.append(f"{relative}: похоже на секрет ({pattern.pattern})")
        for preview in re.findall(r'"preview":"((?:[^"\\]|\\.)*)"', text):
            if len(preview) > PREVIEW_MAX:
                leaks.append(f"{relative}: preview длиной {len(preview)} > {PREVIEW_MAX}")
    if vibe_home is not None and (vibe_home / SESSION_SUBDIR).is_dir():
        tokens: set[str] = {str(vibe_home), str(vibe_home.parent)}
        try:
            real = scan_sessions(vibe_home / SESSION_SUBDIR)
        except FixtureError:
            real = []
        for session in real:
            tokens.add(session.sid)
            if session.cwd:
                tokens.add(session.cwd)
        copies = {path: _text_of(path) for path in _iter_fixture_files(fixtures)}
        for token in sorted(token for token in tokens if len(token) >= 8):
            for path, text in copies.items():
                if token in text:
                    leaks.append(f"{path.relative_to(fixtures)}: реальное значение {token[:12]}…")
    else:
        result.warnings.append("анонимность: живое ~/.vibe недоступно — сверка с реальными id пропущена")
    if leaks:
        for leak in leaks[:20]:
            result.problems.append(f"утечка: {leak}")
    else:
        result.ok.append("анонимность: чужих /home, секретов и реальных id не найдено")


def _check_dead_pids(fixtures: Path, result: Validation) -> None:
    """В фикстурах не должно быть живых pid машины сбора: иначе lease-тесты флапают."""
    paths = sorted(fixtures.rglob("*.lock.json")) + [fixtures / "lock.json"]
    checked = 0
    for path in paths:
        if not path.is_file():
            continue
        try:
            lock = json.loads(path.read_text(encoding="utf-8"))
        except (OSError, ValueError) as exc:
            result.problems.append(f"{path.name}: битый JSON ({exc})")
            continue
        pid = lock.get("process_id") if isinstance(lock, dict) else None
        if pid is None:
            continue
        checked += 1
        if pid != anon.FIXTURE_DEAD_PID:
            result.problems.append(
                f"{path.relative_to(fixtures)}: process_id={pid} — в фикстурах допустим только "
                f"FIXTURE_DEAD_PID={anon.FIXTURE_DEAD_PID}"
            )
    result.check(checked > 0, f"lock-файлы: process_id обезличен (проверено {checked})")


def _check_term_fixtures(fixtures: Path, result: Validation, required: bool = True) -> None:
    """OSC-фикстуры TERM: на месте, непустые, содержат настоящий OSC 7501."""
    if not required:
        return
    for name in ("osc7501.bytes", "osc7501.synthetic.bytes"):
        path = fixtures / name
        if not result.check(path.is_file(), f"терминальная фикстура на месте: {name}"):
            continue
        data = path.read_bytes()
        result.check(b"\x1b]7501;" in data, f"{name}: содержит OSC 7501")
        result.check(len(data) > 100, f"{name}: непустая ({len(data)} Б)")
    frames = fixtures / "vibe-frames.bin"
    if result.check(frames.is_file(), "терминальная фикстура на месте: vibe-frames.bin"):
        size = frames.stat().st_size
        result.check(size > 1024, f"vibe-frames.bin: непустая ({size} Б)")


def _check_marker_sample(fixtures: Path, result: Validation) -> None:
    sample = fixtures / "untouched.marker.sample"
    if not sample.is_file():
        return
    try:
        entries, header = mk.parse_marker(sample.read_text(encoding="utf-8"))
    except (MarkerError, OSError) as exc:
        result.problems.append(f"untouched.marker.sample: {exc}")
        return
    result.check(bool(entries), f"untouched.marker.sample: разобран ({len(entries)} записей)")
    result.check(header.get("root") == "logs/session", "untouched.marker.sample: root == logs/session")
    result.check(
        not FOREIGN_HOME_RE.search(sample.read_text(encoding="utf-8")),
        "untouched.marker.sample: только относительные пути",
    )


def validate_fixtures(
    fixtures: Path,
    vibe_home: Path | None,
    minimums: dict[str, int],
    counts_fatal: bool = True,
    require_term: bool = True,
) -> Validation:
    result = Validation()
    if not fixtures.is_dir():
        result.problems.append(f"нет каталога фикстур {fixtures}")
        return result
    _check_single(fixtures, result)
    _check_tree(fixtures, "harvested", result, minimums)
    _check_tree(fixtures, "harvested-subagents", result, minimums)
    _check_anonymity(fixtures, vibe_home, result)
    _check_dead_pids(fixtures, result)
    _check_term_fixtures(fixtures, result, require_term)
    _check_marker_sample(fixtures, result)
    if not counts_fatal:
        moved = [item for item in result.problems if ">=" in item]
        result.problems = [item for item in result.problems if ">=" not in item]
        result.warnings.extend(moved)
    return result


# --------------------------------------------------------------------------
# команды
# --------------------------------------------------------------------------


def pid_alive(pid: int) -> bool:
    """pid есть в /proc и это не зомби (иначе лиз считается мёртвым)."""
    if pid <= 0:
        return False
    proc = Path(f"/proc/{pid}")
    if not proc.exists():
        return False
    try:
        stat = (proc / "stat").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return True
    closing = stat.rfind(")")
    if closing < 0 or closing + 2 >= len(stat):
        return True
    return stat[closing + 2] != "Z"


def live_leases(tree: Path) -> dict[str, int]:
    """Живые лизи: `active/*.lock.json` -> `session_id`, если process_id жив."""
    active = tree / "active"
    result: dict[str, int] = {}
    if not active.is_dir():
        return result
    for lock_path in sorted(active.glob("*.lock.json")):
        try:
            lock = json.loads(lock_path.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            continue
        if not isinstance(lock, dict):
            continue
        sid = lock.get("session_id")
        pid = lock.get("process_id")
        if isinstance(sid, str) and isinstance(pid, int) and pid_alive(pid):
            result[sid] = pid
    return result


def session_of_path(path: str) -> str | None:
    """`unified/<sid>/…` или `active/<sid>.lock[.json]` -> <sid>."""
    parts = path.split("/", 2)
    if len(parts) >= 2 and parts[0] == "unified":
        return parts[1]
    if len(parts) == 2 and parts[0] == "active":
        name = parts[1]
        for suffix in (".lock.json", ".lock"):
            if name.endswith(suffix):
                return name[: -len(suffix)]
    return None


def is_vibe_pid(pid: int) -> bool:
    """pid жив и это процесс Vibe: comm = vibe, vibe-rs, vibe-app-server, ..."""
    if not pid_alive(pid):
        return False
    try:
        comm = Path(f"/proc/{pid}/comm").read_text(encoding="utf-8", errors="replace")
    except OSError:
        return False
    return comm.strip().startswith("vibe")


def vibe_owner_pids(live: dict[str, int]) -> set[int]:
    """Живые лизы, удерживаемые процессом Vibe (comm начинается с «vibe»).

    Лиз с pid стороннего процесса (например, самопроверка скриптов под
    python3) живым Vibe не считаем: whitelist его записей не включается.
    """
    return {pid for pid in live.values() if is_vibe_pid(pid)}


# Пути, которые пишет сам Vibe, а не конкретная сессия: лизы `active/`,
# continue-указатели, blob'ы и данные плагинов, мета-лизы хранилища.


def _live_vibe_path(path: str) -> bool:
    """Путь, который мог написать только сам Vibe (не наша сторона)."""
    parts = path.split("/")
    if parts and parts[0] in ("active", "continue-pointers", "plugins"):
        return True
    # мета-лизы хранилища в корне `unified/`: `.vibe-meta-<NN>.lock`
    return len(parts) == 2 and parts[0] == "unified" and parts[1].startswith(".vibe-meta-")


def looks_like_vibe_session(tree: Path, sid: str) -> bool:
    """Каталог `unified/<sid>/` — связная сессия Vibe (видно её метаданные).

    Сессия, начавшаяся и закончившаяся между двумя снимками, живого лиза уже
    не имеет, но её каталог создал сам Vibe. Доказательство связности:
      * `meta.json` (корневые сессии): session_id == <sid>;
      * `listing-summary.json` (дочерние сессии): entry.session_id == <sid>.
    Наш код под ~/.vibe не пишет вообще, поэтому полный, связный каталог
    сессии — письмо Vibe; отдельный «мусорный» файл им не считается.
    """
    root = tree / "unified" / sid
    try:
        meta = json.loads((root / "meta.json").read_text(encoding="utf-8"))
        if isinstance(meta, dict) and meta.get("session_id") == sid:
            return True
    except (OSError, ValueError):
        pass
    try:
        listing = json.loads((root / "listing-summary.json").read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return False
    entry = listing.get("entry") if isinstance(listing, dict) else None
    return isinstance(entry, dict) and entry.get("session_id") == sid


def attribute(
    changes: list[mk.Change],
    live: dict[str, int],
    tree: Path | None = None,
    vibe_live: set[int] | None = None,
) -> tuple[list[mk.Change], list[tuple[mk.Change, int]]]:
    """Разделить изменения на «объяснены живым Vibe» и «наши нарушения».

    Объяснением считается:
      1. изменение внутри `unified/<id>/` сессии с живым лизом — журнал,
         chunks, generations, listing-summary пишет сама сессия;
      2. изменение внутри `unified/<id>/` без лиза, если это связная сессия
         Vibe (meta.json / listing-summary.json с совпадающим session_id) и
         живой лиз удерживает процесс Vibe: сессия успела начаться и
         закончиться между снимками, её лиза в `active/` уже нет;
      3. изменение в `active/`, `continue-pointers/`, `plugins/` и мета-лизах
         `unified/.vibe-meta-*.lock`, если живой лиз удерживает процесс Vibe
         (comm = vibe/vibe-rs/vibe-app-server): лизы дочерних сессий,
         continue-указатели и данные плагинов пишет сам Vibe.

    «Свежий mtime» как признак не используется: у файла нельзя надёжно
    узнать процесс-владельца, а свежесть относительно устаревшего снимка
    объяснила бы вообще любое изменение. Надёжный признак — сам живой
    процесс Vibe, удерживающий лиз (pid из `active/*.lock.json`, comm в
    /proc/<pid>/comm начинается с «vibe»).

    Всё остальное — нарушение: корень дерева, файлы в `unified/` вне
    сессий, «мусор» в каталогах сессий, любые записи без живого Vibe, —
    потому что наш код под ~/.vibe не пишет вообще (кроме подтверждённых
    кликом Install/Uninstall профилей — пока не реализованы и whitelist'ями
    не считаются).
    """
    violations: list[mk.Change] = []
    explained: list[tuple[mk.Change, int]] = []
    vibe_pids = sorted(vibe_live or set())
    for change in changes:
        sid = session_of_path(change.path)
        pid = live.get(sid) if sid is not None else None
        if pid is not None and change.path.startswith("unified/"):
            explained.append((change, pid))
        elif (
            vibe_pids
            and tree is not None
            and sid is not None
            and looks_like_vibe_session(tree, sid)
        ):
            explained.append((change, vibe_pids[0]))
        elif vibe_pids and _live_vibe_path(change.path):
            explained.append((change, vibe_pids[0]))
        else:
            violations.append(change)
    return violations, explained


def cmd_harvest(args: argparse.Namespace) -> int:
    vibe_home = Path(args.vibe_home).expanduser().resolve()
    out = Path(args.out).expanduser().resolve()
    marker = Path(args.marker).expanduser().resolve()
    stats = _harvest(vibe_home, out, marker, args.generated_at)
    report_line("OK", "harvest: источник прочитан только на чтение", disp(vibe_home / SESSION_SUBDIR))
    report_line("OK", "одиночные фикстуры", f"корень {stats['root_id'][:8]}…, ребёнок {stats['child_id'][:8]}…, "
                                           f"subagents-closed.jsonl: {stats['closed_records']} записей")
    report_line("OK", "harvested/", f"{stats['board']['projects']} проекта, {stats['board']['sessions']} сессий, "
                                    f"{stats['board']['leases']} лизов")
    report_line("OK", "harvested-subagents/", f"{stats['subagents']['roots']} родитель, "
                                              f"{stats['subagents']['subagents']} вложений")
    report_line("OK", "маркер дерева", f"{stats['marker_files']} файлов, {stats['marker_dirs']} каталогов, "
                                       f"{mk.human_size(stats['marker_bytes'])} -> {disp(marker)}")
    minimums = {"projects": args.min_projects, "sessions": args.min_sessions, "subagents": args.min_subagents}
    validation = validate_fixtures(out, vibe_home if args.check_source else None, minimums, counts_fatal=False)
    for message in validation.ok:
        report_line("OK", "фикстуры", message)
    for message in validation.warnings:
        report_line("WARN", "фикстуры", message)
    for message in validation.problems:
        report_line("FAIL", "фикстуры", message)
    return 0 if not validation.problems else 1


def cmd_validate(args: argparse.Namespace) -> int:
    fixtures = Path(args.fixtures).expanduser().resolve()
    vibe_home = Path(args.vibe_home).expanduser().resolve() if args.vibe_home else None
    minimums = {"projects": args.min_projects, "sessions": args.min_sessions, "subagents": args.min_subagents}
    result = validate_fixtures(fixtures, vibe_home, minimums, counts_fatal=not args.allow_small)
    for message in result.ok:
        report_line("OK", "fixtures", message)
    for message in result.warnings:
        report_line("WARN", "fixtures", message)
    for message in result.problems:
        report_line("FAIL", "fixtures", message)
    if result.problems:
        print(f"FAIL validate: {len(result.problems)} проблем(ы) в {disp(fixtures)}")
        return 1
    print(f"OK validate: {len(result.ok)} проверок пройдено ({disp(fixtures)})")
    return 0


def cmd_snapshot(args: argparse.Namespace) -> int:
    vibe_home = Path(args.vibe_home).expanduser().resolve()
    tree = vibe_home / SESSION_SUBDIR
    if not tree.is_dir():
        print(f"SKIP snapshot: нет {disp(tree)}")
        return 0
    entries = mk.snapshot_tree(tree)
    target = Path(args.out).expanduser().resolve()
    target.parent.mkdir(parents=True, exist_ok=True)
    target.write_text(mk.render_marker(entries, args.generated_at or mk.now_iso(), "logs/session"), encoding="utf-8")
    files = [entry for entry in entries if entry.kind == "f"]
    print(f"OK snapshot: {len(files)} файлов, {len(entries) - len(files)} каталогов, "
          f"{mk.human_size(sum(entry.size for entry in files))} -> {disp(target)}")
    return 0


def cmd_check(args: argparse.Namespace) -> int:
    vibe_home = Path(args.vibe_home).expanduser().resolve()
    tree = vibe_home / SESSION_SUBDIR
    if not tree.is_dir():
        print(f"SKIP untouched: нет {disp(tree)} — нечего сверять (машина без Vibe)")
        return 0

    snapshot_path = Path(args.snapshot or args.save).expanduser().resolve() if (args.snapshot or args.save) else None
    compare_path = Path(args.compare or args.baseline).expanduser().resolve() if (args.compare or args.baseline) else None

    if snapshot_path is not None:
        live = live_leases(tree)
        entries = mk.snapshot_tree(tree)
        snapshot_path.parent.mkdir(parents=True, exist_ok=True)
        snapshot_path.write_text(
            mk.render_marker(entries, args.generated_at or mk.now_iso(), "logs/session", live),
            encoding="utf-8",
        )
        files = [entry for entry in entries if entry.kind == "f"]
        lease_note = f", живых лизов: {len(live)}" if live else ", живых лизов нет"
        print(f"OK untouched: снимок снят ({len(files)} файлов, "
              f"{mk.human_size(sum(entry.size for entry in files))}{lease_note}) -> {disp(snapshot_path)}")
        return 0

    if compare_path is None:
        print("FAIL untouched: не задан режим (--snapshot FILE или --compare FILE)")
        return 2
    if not compare_path.is_file():
        print(f"FAIL untouched: нет снимка {disp(compare_path)} — сначала ./scripts/harvest-fixtures.sh")
        return 2
    try:
        old_entries, header = mk.parse_marker(compare_path.read_text(encoding="utf-8"))
    except (MarkerError, OSError) as exc:
        print(f"FAIL untouched: снимок не разбирается: {exc}")
        return 2

    entries = mk.snapshot_tree(tree)
    changes = mk.compare_entries(old_entries, entries)
    if args.ignore_mtime:
        changes = [change for change in changes if change.kind != "TOUCHED"]
    files = [entry for entry in entries if entry.kind == "f"]
    total = mk.human_size(sum(entry.size for entry in files))
    limit = args.max_report if args.max_report > 0 else 10 ** 9
    stamp = header.get("generated_at", "?")

    # живые сессии: те, что были живы при снимке, плюс те, что живы сейчас
    live = {sid: pid for sid, pid in mk.parse_live_header(header).items()}
    live.update(live_leases(tree))

    explained: list[tuple[mk.Change, int]] = []
    if changes and not args.strict:
        changes, explained = attribute(changes, live, tree, vibe_owner_pids(live))

    if not changes:
        verdict = "OK untouched"
        if args.strict:
            print(f"{verdict}: под {disp(tree)} ничего не изменилось ({len(files)} файлов, {total}, "
                  f"снимок от {stamp})")
        else:
            print(f"{verdict}: наших записей нет ({len(files)} файлов, {total}, снимок от {stamp})")
            if explained:
                pids = sorted({pid for _change, pid in explained})
                print(f"  объяснено живым Vibe: {len(explained)} изменени(й) у pid "
                      f"{', '.join(str(pid) for pid in pids[:6])}{' …' if len(pids) > 6 else ''} "
                      f"(unified/<id>/ живых и закрытых сессий, active/, continue-pointers/, plugins/)")
                for change, pid in explained[:limit]:
                    print(f"    pid {pid:<8} {change.kind:<8} {change.path} — {change.detail}")
                if len(explained) > limit:
                    print(f"    … ещё {len(explained) - limit} (полный список: --max-report 0)")
        return 0

    if args.strict:
        print(f"FAIL untouched: {len(changes)} изменени(й) под {disp(tree)} — режим --strict, "
              f"любое изменение считается провалом (снимок от {stamp}: {disp(compare_path)})")
    else:
        print(f"FAIL untouched: {len(changes)} изменени(й) под {disp(tree)}, не объяснённых живым Vibe "
              f"(снимок от {stamp}: {disp(compare_path)})")
    for change in changes[:limit]:
        print(f"  {change.kind:<8} {change.path} — {change.detail}")
    if len(changes) > limit:
        print(f"  … ещё {len(changes) - limit} (полный список: --max-report 0)")
    print("  наш код под ~/.vibe не пишет: изменение мог сделать живой Vibe без лиза, "
          "тест с VIBE_SHELL_LIVE=1 или сторонний процесс")
    if explained:
        print(f"  отдельно: {len(explained)} изменени(й) объяснены живым Vibe — не считаются нарушением")
    return 1


# --------------------------------------------------------------------------
# самопроверка
# --------------------------------------------------------------------------

SECRET_PREVIEW = "ПРИВАТНЫЙ ТЕКСТ ПРОМПТА " * 12


def _fake_session(sid: str, kind: str, parent: str | None, cwd: str, status: dict) -> dict:
    return {
        "summary_version": 1,
        "entry": {
            "session_id": sid,
            "key": {
                "current_sha256": "a" * 64,
                "journal_path": "journal/0000000000000001.jsonl",
                "journal_size": 10,
                "journal_mtime_ns": "1",
            },
            "session": {
                "id": sid,
                "rootSessionId": parent or sid,
                "parentSessionId": parent,
                "title": "Kova monorepo" if parent is None else None,
                "titleSource": "auto",
                "preview": SECRET_PREVIEW,
                "status": status,
                "createdAt": 1796158911157,
                "updatedAt": 1796228458587,
                "tokenUsage": {"inputTokens": 1, "outputTokens": 2, "totalTokens": 3, "cachedInputTokens": 0},
                "contextUsage": None,
            },
            "metadata": {
                "cwd": cwd,
                "origin_cwd": None,
                "active_model": "demo-model-1",
                "agent_name": "accept-edits",
                "approval_policy": "",
                "reasoning_effort": "high",
                "completion_catalogue": json.dumps(
                    {"context_window": 1000, "endpoint": "https://api.mistral.ai/v1/models", "model": "m"},
                    ensure_ascii=False,
                ),
                "root_session_id": parent or sid,
                "parent_session_id": parent,
                "subagent_spawn_key": "6f934119-e2d1-5e43-8127-b4716689b6d3",
                "subagent_template_digest": "b" * 64,
                "subagent_policy_ceiling_digest": "c" * 64,
                "external_import": None,
                "hook_bindings": [{"id": "builtin:agents_md", "point": "post_tool_call", "order": 0,
                                   "selector": {"type": "always"}}],
            },
            "identity": {
                "kind": kind,
                "session_id": sid,
                "root_session_id": parent or sid,
                "parent_session_id": parent,
                "depth": 0 if parent is None else 1,
            },
            "import_provenance": None,
        },
    }


FAKE_ROOT = "11111111-2222-3333-4444-555555555555"
FAKE_ROOT2 = "99999999-8888-7777-6666-555555555555"
FAKE_CHILD = "child-abcdef0123456789abcdef01"


def _make_fake_vibe_home(root: Path) -> Path:
    """Синтетическое дерево с «настоящими» PII: на нём проверяется анонимизация."""
    tree = root / SESSION_SUBDIR
    unified = tree / "unified"
    active = tree / "active"
    home = str(Path.home())
    for sid, kind, parent, cwd, status in (
        (FAKE_ROOT, "root", None, home + "/secret-proj", {"type": "running", "activeTurnId": "turn-1"}),
        (FAKE_ROOT2, "root", None, home + "/other", {"type": "failed", "message": "ПРИВАТНАЯ ошибка"}),
        (FAKE_CHILD, "subagent", FAKE_ROOT, home + "/secret-proj", {"type": "idle"}),
    ):
        _dump_json(unified / sid / "listing-summary.json", _fake_session(sid, kind, parent, cwd, status))
    _dump_json(
        unified / FAKE_ROOT / "meta.json",
        {
            "session_id": FAKE_ROOT,
            "parent_session_id": None,
            "start_time": "2026-12-01T21:01:51.157000+00:00",
            "end_time": "2026-12-02T15:41:14.567000+00:00",
            "git_commit": None,
            "git_branch": None,
            "environment": {"working_directory": home + "/secret-proj"},
            "origin_directory": home + "/secret-proj",
            "username": os.environ.get("USER") or "tester",
            "child_sessions": [],
            "loops": [],
            "title": "Kova monorepo",
            "title_source": "auto",
            "bumped_at": None,
            "pinned_at": None,
            "archived_at": None,
            "unseen_at": None,
            "seen_at": None,
            "experiments": None,
            "config": {"active_model": "demo-model-1"},
            "runtime_path": "session_api",
            "context_tokens": 10,
            "context_tokens_position": 1,
            "runtime": "local",
            "artifacts": [],
            "worktrees": [],
            "owed_replies": [],
            "awaiting_answer_from": None,
            "spawned_by_session_id": None,
            "earlier_session_ids": [],
            "started_session_ids": [],
            "repository_root": home + "/secret-proj",
            "checkout_root": None,
            "skill_pins": [],
        },
    )
    _dump_text(
        unified / FAKE_ROOT / "subagents-closed.jsonl",
        json.dumps(
            {
                "admission_sequence": 0,
                "agent_name": "test-generic",
                "agent_type": None,
                "child_session_id": FAKE_CHILD,
                "depth": 1,
                "instructions": "ПРИВАТНАЯ ИНСТРУКЦИЯ СУБАГЕНТА",
                "spawn_action_id": "1e46a90f-98c0-5fe9-aa33-f315a2e21e31",
                "spawn_request_digest": "d" * 64,
                "policy_ceiling_digest": "e" * 64,
                "template_digest": "f" * 64,
                "state": {"type": "tombstone"},
            },
            ensure_ascii=False,
        )
        + "\n",
    )
    _dump_json(
        tree / "CURRENT",
        {
            "generation": "0000000000000001",
            "manifest_sha256": "0" * 64,
            "session_id": FAKE_ROOT,
            "snapshot_sequence": 1,
            "store_format": "mistral.vibe.unified-session-store/v1",
            "store_format_minor": 10,
        },
    )
    for sid, pid in ((FAKE_ROOT, os.getpid()), (FAKE_CHILD, 999999)):
        _dump_json(
            active / f"{sid}.lock.json",
            {"acquired_at": "2026-12-02T12:28:08.615Z", "lease_version": 1, "process_id": pid, "session_id": sid},
        )
    return root


class _SelfTest:
    def __init__(self) -> None:
        self.failures: list[str] = []

    def check(self, condition: bool, name: str, detail: str = "") -> None:
        if condition:
            report_line("OK", "selftest", name)
        else:
            self.failures.append(name)
            report_line("FAIL", "selftest", f"{name} — {detail}" if detail else name)


def cmd_selftest(_args: argparse.Namespace) -> int:
    suite = _SelfTest()
    stamp = "2026-01-01T00:00:00Z"
    with tempfile.TemporaryDirectory(prefix="vs-fixtures-") as tmpdir:
        tmp = Path(tmpdir)
        fake = _make_fake_vibe_home(tmp / "fake")
        before = {entry.path: entry for entry in mk.snapshot_tree(fake / SESSION_SUBDIR)}
        out1, out2 = tmp / "out1", tmp / "out2"
        marker1, marker2 = tmp / "m1.marker", tmp / "m2.marker"
        try:
            stats = _harvest(fake, out1, marker1, stamp)
        except FixtureError as exc:
            suite.check(False, "harvest синтетического дерева", str(exc))
            print(f"FAIL selftest: {len(suite.failures)} провал(ов)")
            return 1

        suite.check(stats["sessions_scanned"] == 3, "harvest: прочитаны 3 сессии", str(stats["sessions_scanned"]))
        suite.check(stats["board"]["projects"] == 2, "harvest: доска содержит оба проекта")
        suite.check(stats["closed_records"] == 1, "harvest: subagents-closed.jsonl разобран")
        after = {entry.path: entry for entry in mk.snapshot_tree(fake / SESSION_SUBDIR)}
        suite.check(before == after, "harvest не изменил исходное дерево (sha256+size+mtime)")

        leaks: list[str] = []
        tokens = [
            str(Path.home()),
            "secret-proj",
            "ПРИВАТНЫЙ ТЕКСТ",
            "ПРИВАТНАЯ ИНСТРУКЦИЯ",
            "ПРИВАТНАЯ ошибка",
            FAKE_ROOT,
            FAKE_CHILD,
            "6f934119-e2d1-5e43-8127-b4716689b6d3",
            "https://api.mistral.ai",
            os.environ.get("USER") or "нет-такого-пользователя",
        ]
        for path in _iter_fixture_files(out1):
            text = _text_of(path)
            for token in tokens:
                if token and token in text:
                    leaks.append(f"{path.relative_to(out1)}: {token[:24]}")
            if FOREIGN_HOME_RE.search(text):
                leaks.append(f"{path.relative_to(out1)}: чужой /home")
        suite.check(not leaks, "анонимизация: нет путей, имён, приватных текстов и реальных id",
                    "; ".join(leaks[:4]))

        long_previews = []
        for path in _iter_fixture_files(out1):
            for preview in re.findall(r'"preview":"((?:[^"\\]|\\.)*)"', _text_of(path)):
                if len(preview) > PREVIEW_MAX or "ПРИВАТНЫЙ" in preview:
                    long_previews.append(f"{path.relative_to(out1)}: {len(preview)}")
        suite.check(not long_previews, f"preview: только нейтральный текст <= {PREVIEW_MAX}",
                    "; ".join(long_previews[:4]))

        _harvest(fake, out2, marker2, stamp)
        files1 = {path.relative_to(out1): path.read_bytes() for path in _iter_fixture_files(out1)}
        files2 = {path.relative_to(out2): path.read_bytes() for path in _iter_fixture_files(out2)}
        sample_key = Path("untouched.marker.sample")
        suite.check(
            set(files1) == set(files2)
            and all(files1[key] == files2[key] for key in files1 if key != sample_key),
            "детерминизм: повторный harvest даёт те же байты",
        )
        # выборка маркера описывает mtime только что записанных файлов, поэтому
        # сверяем её без mtime: пути и sha256 обязаны совпадать.
        def _marker_without_mtime(raw: bytes) -> str:
            rows = []
            for line in raw.decode("utf-8").splitlines():
                if line.startswith("f\t"):
                    parts = line.split("\t")
                    rows.append("\t".join([parts[0], parts[1], parts[2], parts[4]]))
                elif not line.startswith("#"):
                    rows.append(line)
            return "\n".join(rows)

        suite.check(
            _marker_without_mtime(files1[sample_key]) == _marker_without_mtime(files2[sample_key]),
            "детерминизм: выборка маркера совпадает по путям и sha256",
        )
        suite.check(marker1.read_bytes() == marker2.read_bytes(), "детерминизм: маркер совпадает байт в байт")

        text = marker1.read_text(encoding="utf-8")
        entries, header = mk.parse_marker(text)
        suite.check(
            mk.render_marker(
                entries,
                header.get("generated_at", ""),
                header.get("root", ""),
                mk.parse_live_header(header),
            )
            == text,
            "маркер: parse/render без потерь",
        )
        suite.check(
            not FOREIGN_HOME_RE.search(text) and str(Path.home()) not in text,
            "маркер: только относительные пути",
        )
        suite.check(mk.compare_entries(entries, mk.snapshot_tree(fake / SESSION_SUBDIR)) == [],
                    "check: свежее дерево совпадает с базой")

        target = fake / SESSION_SUBDIR / "unified" / FAKE_ROOT / "meta.json"
        original = target.read_text(encoding="utf-8")
        target.write_text(original.replace('"loops":[]', '"loops":[1]'), encoding="utf-8")
        changed = mk.compare_entries(entries, mk.snapshot_tree(fake / SESSION_SUBDIR))
        suite.check(
            any(change.kind == "MODIFIED" and change.path.endswith("meta.json") for change in changed),
            "check: изменение содержимого -> MODIFIED",
        )
        target.write_text(original, encoding="utf-8")
        os.utime(target, ns=(1_700_000_000_000_000_000, 1_700_000_000_000_000_000))
        touched = mk.compare_entries(entries, mk.snapshot_tree(fake / SESSION_SUBDIR))
        suite.check(any(change.kind == "TOUCHED" for change in touched),
                    "check: смена mtime при том же содержимом -> TOUCHED")
        extra = fake / SESSION_SUBDIR / "active" / "new.lock.json"
        _dump_json(extra, {"session_id": "x"})
        added = mk.compare_entries(entries, mk.snapshot_tree(fake / SESSION_SUBDIR))
        suite.check(any(change.kind == "ADDED" and change.path.endswith("new.lock.json") for change in added),
                    "check: новый файл -> ADDED")
        extra.unlink()
        (fake / SESSION_SUBDIR / "unified" / FAKE_CHILD / "listing-summary.json").unlink()
        removed = mk.compare_entries(entries, mk.snapshot_tree(fake / SESSION_SUBDIR))
        suite.check(any(change.kind == "REMOVED" for change in removed), "check: удалённый файл -> REMOVED")

        validation = validate_fixtures(
            out1, fake, {"projects": 2, "sessions": 2, "subagents": 1}, require_term=False
        )
        suite.check(not validation.problems, "validate: синтетические фикстуры валидны",
                    "; ".join(validation.problems[:3]))

        # атрибуция: журнал живой сессии объясним, всё остальное — нарушение
        tree = fake / SESSION_SUBDIR
        base = mk.snapshot_tree(tree)
        live = {FAKE_ROOT: os.getpid()}
        _dump_text(tree / "unified" / FAKE_ROOT / "journal" / "0000000000000001.jsonl", "{}\n")
        violations, explained = attribute(mk.compare_entries(base, mk.snapshot_tree(tree)), live)
        suite.check(
            bool(explained)
            and not violations
            and all(change.path.startswith(f"unified/{FAKE_ROOT}/") for change, _pid in explained),
            "атрибуция: новые файлы в unified/<id> живой сессии объяснены",
            f"объяснено {len(explained)}, нарушений {len(violations)}",
        )
        _dump_text(tree / "unified" / FAKE_CHILD / "journal" / "0000000000000001.jsonl", "{}\n")
        violations, explained = attribute(mk.compare_entries(base, mk.snapshot_tree(tree)), live)
        suite.check(
            bool(violations)
            and all(change.path.startswith(f"unified/{FAKE_CHILD}/") for change in violations)
            and all(change.path.startswith(f"unified/{FAKE_ROOT}/") for change, _pid in explained),
            "атрибуция: сессия без живого лиза — нарушение",
            f"объяснено {len(explained)}, нарушений {len(violations)}",
        )
        _dump_json(tree / "active" / f"{FAKE_ROOT}.lock.json", {"session_id": FAKE_ROOT, "process_id": 1})
        violations, _explained = attribute(mk.compare_entries(base, mk.snapshot_tree(tree)), live)
        suite.check(
            any(change.path.startswith("active/") for change in violations),
            "атрибуция: правка active/*.lock.json — нарушение, лизом не объясняется",
        )
        (tree / "plugins" / "new-plugin").mkdir(parents=True)
        violations, _explained = attribute(mk.compare_entries(base, mk.snapshot_tree(tree)), live)
        suite.check(
            any(change.path.startswith("plugins/") for change in violations),
            "атрибуция: новый каталог вне unified/ — нарушение",
        )

        # живой Vibe: лиз удерживает процесс с comm = vibe* (здесь — фиктивный
        # pid), whitelist собственных записей Vibe включается
        home = str(Path.home())
        _dump_json(
            tree / "unified" / FAKE_CHILD / "listing-summary.json",
            _fake_session(FAKE_CHILD, "subagent", FAKE_ROOT, home + "/secret-proj", {"type": "idle"}),
        )
        sid_closed = "bbbbbbbb-cccc-dddd-eeee-ffffffffffff"
        _dump_json(tree / "unified" / sid_closed / "meta.json", {"session_id": sid_closed})
        _dump_text(tree / "unified" / sid_closed / "journal" / "0000000000000001.jsonl", "{}\n")
        _dump_text(tree / "unified" / "not-a-session" / "stray.txt", "мусор\n")
        _dump_text(tree / "CURRENT", "мусор\n")
        changes = mk.compare_entries(base, mk.snapshot_tree(tree))
        violations, explained = attribute(changes, live, tree, {os.getpid()})
        expected = {
            "unified/not-a-session",
            "unified/not-a-session/stray.txt",
            "CURRENT",
        }
        suite.check(
            {change.path for change in violations} == expected,
            "атрибуция: при живом Vibe объяснены active/, plugins/ и закрытые сессии",
            f"нарушения: {sorted(change.path for change in violations)}",
        )
        suite.check(
            any(change.path.startswith(f"unified/{sid_closed}/") for change, _pid in explained)
            and any(change.path.startswith(f"unified/{FAKE_CHILD}/") for change, _pid in explained),
            "атрибуция: закрытые сессии (meta.json и listing-summary.json) объяснены",
        )
        suite.check(
            vibe_owner_pids({FAKE_ROOT: os.getpid()}) == set(),
            "атрибуция: comm != vibe* не включает whitelist живого Vibe",
        )

        live_text = mk.render_marker(base, stamp, "logs/session", live)
        live_header = mk.parse_marker(live_text)[1]
        suite.check(mk.parse_live_header(live_header) == live, "снимок: живые лизи записаны и прочитаны")
        suite.check(
            mk.parse_live_header({}) == {},
            "снимок: без строки # live: живых лизов нет",
        )

        try:
            _harvest(tmp / "нет-такого", tmp / "out3", tmp / "m3.marker", stamp)
            suite.check(False, "harvest: отсутствие ~/.vibe -> FixtureError", "ошибки не было")
        except FixtureError:
            suite.check(True, "harvest: отсутствие ~/.vibe -> FixtureError")

    if suite.failures:
        print(f"FAIL selftest: {len(suite.failures)} провал(ов): {', '.join(suite.failures)}")
        return 1
    print("OK selftest: анонимизация, детерминизм, read-only и детектор изменений работают")
    return 0


# --------------------------------------------------------------------------
# точка входа
# --------------------------------------------------------------------------


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        prog="vibe_fixtures.py",
        description="фикстуры из ~/.vibe (только чтение) и маркер «дерево не изменено»",
    )
    sub = parser.add_subparsers(dest="command", required=True)

    harvest = sub.add_parser("harvest", help="собрать фикстуры и маркер")
    harvest.add_argument("--vibe-home", required=True)
    harvest.add_argument("--out", required=True)
    harvest.add_argument("--marker", required=True)
    harvest.add_argument("--generated-at", default=None)
    harvest.add_argument("--check-source", action="store_true", default=True)
    harvest.add_argument("--no-check-source", dest="check_source", action="store_false")
    harvest.add_argument("--min-projects", type=int, default=4)
    harvest.add_argument("--min-sessions", type=int, default=10)
    harvest.add_argument("--min-subagents", type=int, default=48)
    harvest.set_defaults(func=cmd_harvest)

    validate = sub.add_parser("validate", help="проверить фикстуры")
    validate.add_argument("--fixtures", required=True)
    validate.add_argument("--vibe-home", default=None)
    validate.add_argument("--min-projects", type=int, default=4)
    validate.add_argument("--min-sessions", type=int, default=10)
    validate.add_argument("--min-subagents", type=int, default=48)
    validate.add_argument("--allow-small", action="store_true")
    validate.set_defaults(func=cmd_validate)

    snapshot = sub.add_parser("snapshot", help="снять маркер дерева")
    snapshot.add_argument("--vibe-home", required=True)
    snapshot.add_argument("--out", required=True)
    snapshot.add_argument("--generated-at", default=None)
    snapshot.set_defaults(func=cmd_snapshot)

    check = sub.add_parser("check", help="сверить дерево с маркером")
    check.add_argument("--vibe-home", required=True)
    check.add_argument("--snapshot", default=None, help="снять снимок дерева в файл")
    check.add_argument("--compare", default=None, help="сверить дерево со снимком")
    check.add_argument("--save", default=None, help="устаревший синоним --snapshot")
    check.add_argument("--baseline", default=None, help="устаревший синоним --compare")
    check.add_argument("--strict", action="store_true", help="любое изменение = провал")
    check.add_argument("--generated-at", default=None)
    check.add_argument("--ignore-mtime", action="store_true")

    check.add_argument("--max-report", type=int, default=50)
    check.set_defaults(func=cmd_check)

    selftest = sub.add_parser("selftest", help="самопроверка на синтетическом дереве")
    selftest.set_defaults(func=cmd_selftest)
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_parser()
    args = parser.parse_args(argv)
    try:
        return int(args.func(args))
    except (FixtureError, MarkerError) as exc:
        print(f"FAIL {args.command}: {exc}")
        return 2


if __name__ == "__main__":
    sys.exit(main())

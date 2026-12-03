#!/usr/bin/env python3
"""vibe-shell / T27: чтение ~/.vibe (только чтение) и анонимизация в фикстуры.

Инварианты (нарушение = баг, а не «мелочь»):

  * ни один путь под ~/.vibe не открывается на запись — только `read_text`,
    `json.loads`, `os.scandir`; каталоги не создаются;
  * в репозиторий не попадают реальные cwd, имя пользователя, id сессий,
    тексты превью/заголовков/инструкций субагентов, сообщения ошибок:
        session_id            -> "<uuid>" | "child-<24hex>" из sha256(соль:id)
        cwd и любые пути      -> /home/user/project[-N] (/tmp сохраняется)
        preview / title       -> нейтральный текст (<= 60 символов) / null
        instructions          -> null
        status.message        -> нейтральный текст
        дайджесты и sha256    -> sha256(соль:значение)
  * преобразование детерминированно: один и тот же вход даёт те же байты.
"""

from __future__ import annotations

import copy
import hashlib
import json
import re
from collections import Counter
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Iterable

SALT = "vibe-shell-anon-v1"
SESSION_SUBDIR = Path("logs") / "session"
STATE_DIR_ENV = "VIBE_SHELL_STATE"

NEUTRAL_TITLE = "Демо-проект"
NEUTRAL_FAILED_MESSAGE = "Демонстрационная ошибка: провайдер вернул ошибку"
NEUTRAL_ENDPOINT = "https://api.example.invalid/v1/models"
PREVIEW_MAX = 60
PREVIEWS = (
    "Демо-сессия: собрать дерево папок и сессий для фикстуры",
    "Демо-сессия: проверить карточку сессии и счётчики папок",
    "Демо-сессия: разобрать формат listing-summary.json",
    "Демо-сессия: прогон терминала и статуса панели",
    "Демо-сессия: короткая задача для проверки превью",
)

SECRET_KEY_RE = re.compile(
    r"^(api_?key|apikey|access_?token|refresh_?token|token|secret|password|"
    r"credential|credentials|authorization|bearer)$",
    re.IGNORECASE,
)
SECRET_VALUE_RES = (
    (re.compile(r"\bsk-[A-Za-z0-9_\-]{8,}"), "REDACTED"),
    (re.compile(r"\bghp_[A-Za-z0-9]{8,}"), "REDACTED"),
    (re.compile(r"\bAKIA[0-9A-Z]{12,}"), "REDACTED"),
    (re.compile(r"(?i)\bbearer\s+[A-Za-z0-9._\-]{8,}"), "REDACTED"),
    (re.compile(r"(?i)\b(api[_-]?key|authorization)\s*[=:]\s*\S+"), "REDACTED"),
)
# /home/<кто-то>, но не /home/user — единственный разрешённый домашний каталог.
FOREIGN_HOME_RE = re.compile(r"/home/(?!user\b)[^/\s\"'`,)\]]+")

UUID_RE = re.compile(r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$")
# id сессии внутри строки: `activeTurnId = "child-<id>:turn:2"`, `retried_turn_ids` и т.п.
SESSION_ID_IN_TEXT_RE = re.compile(
    r"child-[0-9a-f]{16,}|[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}"
)
CHILD_RE = re.compile(r"^child-[0-9a-f]{24}$")


class FixtureError(Exception):
    """Ошибка чтения/сборки фикстур: печатается как FAIL, код возврата 2."""


# --------------------------------------------------------------------------
# хеши и детерминированные id
# --------------------------------------------------------------------------


def _h(kind: str, value: str) -> str:
    return hashlib.sha256(f"{SALT}:{kind}:{value}".encode("utf-8")).hexdigest()


def _uuid_from(hex64: str) -> str:
    return f"{hex64[0:8]}-{hex64[8:12]}-{hex64[12:16]}-{hex64[16:20]}-{hex64[20:32]}"


def anon_session_id(sid: str) -> str:
    """`<uuid>` -> uuid-подобный, `child-<hex>` -> `child-<24hex>`."""
    if sid.startswith("child-"):
        return "child-" + _h("session", sid)[:24]
    return _uuid_from(_h("session", sid))


def anon_uuid(value: str, kind: str, pmap: "PathMap | None" = None) -> str:
    result = _uuid_from(_h(kind, value))
    if pmap is not None:
        pmap.anon_ids.add(result)
    return result


# --------------------------------------------------------------------------
# карта путей: реальные cwd -> /home/user/project[-N]
# --------------------------------------------------------------------------


class PathMap:
    """Детерминированная замена путей: порядок по частоте, затем по строке."""

    def __init__(self, counts: Counter, home: str, id_map: dict[str, str] | None = None) -> None:
        self.home = home.rstrip("/")
        self.id_map: dict[str, str] = dict(id_map or {})
        self.anon_ids: set[str] = set(self.id_map.values())
        self.map: dict[str, str] = {}
        ordered = sorted(counts.items(), key=lambda kv: (-kv[1], kv[0]))
        index = 0
        for path, _count in ordered:
            if self._is_tmp(path):
                self.map[path] = path
                continue
            index += 1
            self.map[path] = "/home/user/project" if index == 1 else f"/home/user/project-{index}"
        self.order = [path for path, _count in ordered]

    @staticmethod
    def _is_tmp(path: str) -> bool:
        return path == "/tmp" or path.startswith("/tmp/")

    def map_path(self, value: str) -> str:
        if value in self.map:
            return self.map[value]
        if self._is_tmp(value):
            return value
        home = self.home
        if home and value == home:
            return "/home/user"
        if home and value.startswith(home + "/"):
            return "/home/user" + value[len(home):]
        match = re.match(r"^/home/[^/]+(/.*)?$", value)
        if match:
            return "/home/user" + (match.group(1) or "")
        return value

    def project_id(self, path: str) -> str:
        return self.map.get(path) or self.map_path(path)


# --------------------------------------------------------------------------
# санитизация объектов
# --------------------------------------------------------------------------


def neutral_preview(sid: str) -> str:
    bucket = int(_h("preview", sid)[:8], 16) % len(PREVIEWS)
    text = PREVIEWS[bucket]
    assert len(text) <= PREVIEW_MAX, text
    return text


def _anon_catalogue(raw: str) -> str | None:
    try:
        obj = json.loads(raw)
    except (TypeError, ValueError):
        return None
    if isinstance(obj, dict) and "endpoint" in obj:
        obj["endpoint"] = NEUTRAL_ENDPOINT
    return json.dumps(obj, ensure_ascii=False)


def scrub_embedded_ids(text: str, pmap: PathMap) -> str:
    """Заменить id сессий, встроенные в другие строки (например turn id).

    Идемпотентно: уже анонимизированные id (pmap.anon_ids) не трогаются.
    """
    if not pmap.id_map and "child-" not in text:
        return text

    def replace(match: "re.Match[str]") -> str:
        found = match.group(0)
        if found in pmap.anon_ids:
            return found
        mapped = pmap.id_map.get(found)
        if mapped is not None:
            return mapped
        return anon_session_id(found)

    return SESSION_ID_IN_TEXT_RE.sub(replace, text)


def _deep_scrub(value: Any, pmap: PathMap) -> Any:
    """Страховочный проход: пути, секреты по имени ключа и по форме значения."""
    if isinstance(value, dict):
        out: dict[str, Any] = {}
        for key, item in value.items():
            if SECRET_KEY_RE.match(str(key)):
                out[key] = "REDACTED" if item not in (None, "") else item
            else:
                out[key] = _deep_scrub(item, pmap)
        return out
    if isinstance(value, list):
        return [_deep_scrub(item, pmap) for item in value]
    if isinstance(value, str):
        text = scrub_embedded_ids(pmap.map_path(value), pmap)
        for pattern, replacement in SECRET_VALUE_RES:
            text = pattern.sub(replacement, text)
        return text
    return value


def _anon_id_list(value: Any) -> Any:
    if isinstance(value, list):
        return [anon_session_id(item) for item in value if isinstance(item, str)]
    return value


def anon_summary(summary: dict, pmap: PathMap) -> dict:
    obj = copy.deepcopy(summary)
    entry = obj.get("entry")
    if not isinstance(entry, dict):
        raise FixtureError("listing-summary без entry")
    sid = str(entry.get("session_id") or "")
    if not sid:
        raise FixtureError("listing-summary без entry.session_id")
    entry["session_id"] = anon_session_id(sid)

    key = entry.get("key")
    if isinstance(key, dict) and key.get("current_sha256"):
        key["current_sha256"] = _h("digest", str(key["current_sha256"]))

    session = entry.get("session")
    if isinstance(session, dict):
        session["id"] = anon_session_id(str(session.get("id") or sid))
        for name in ("rootSessionId", "parentSessionId"):
            if session.get(name):
                session[name] = anon_session_id(str(session[name]))
        session["title"] = NEUTRAL_TITLE if session.get("title") else None
        session["preview"] = neutral_preview(sid)
        status = session.get("status")
        if isinstance(status, dict) and status.get("type") == "failed":
            status["message"] = NEUTRAL_FAILED_MESSAGE

    metadata = entry.get("metadata")
    if isinstance(metadata, dict):
        for name in ("cwd", "origin_cwd"):
            if metadata.get(name):
                metadata[name] = pmap.map_path(str(metadata[name]))
        for name in ("root_session_id", "parent_session_id"):
            if metadata.get(name):
                metadata[name] = anon_session_id(str(metadata[name]))
        if metadata.get("subagent_spawn_key"):
            metadata["subagent_spawn_key"] = anon_uuid(str(metadata["subagent_spawn_key"]), "spawn", pmap)
        for name in ("subagent_template_digest", "subagent_policy_ceiling_digest"):
            if metadata.get(name):
                metadata[name] = _h("digest", str(metadata[name]))
        if metadata.get("completion_catalogue"):
            metadata["completion_catalogue"] = _anon_catalogue(str(metadata["completion_catalogue"]))

    identity = entry.get("identity")
    if isinstance(identity, dict):
        for name in ("session_id", "root_session_id", "parent_session_id"):
            if identity.get(name):
                identity[name] = anon_session_id(str(identity[name]))
    return _deep_scrub(obj, pmap)


def anon_meta(meta: dict, pmap: PathMap) -> dict:
    obj = copy.deepcopy(meta)
    for name in ("session_id", "parent_session_id", "spawned_by_session_id", "awaiting_answer_from"):
        if obj.get(name):
            obj[name] = anon_session_id(str(obj[name]))
    for name in ("child_sessions", "started_session_ids", "earlier_session_ids"):
        if name in obj:
            obj[name] = _anon_id_list(obj[name])
    obj["title"] = NEUTRAL_TITLE if obj.get("title") else None
    if obj.get("username"):
        obj["username"] = "user"
    for name in ("origin_directory", "repository_root", "checkout_root"):
        if obj.get(name):
            obj[name] = pmap.map_path(str(obj[name]))
    environment = obj.get("environment")
    if isinstance(environment, dict):
        for key, value in list(environment.items()):
            if isinstance(value, str) and value.startswith("/"):
                environment[key] = pmap.map_path(value)
    return _deep_scrub(obj, pmap)


def anon_closed_record(record: dict, pmap: PathMap) -> dict:
    obj = copy.deepcopy(record)
    if obj.get("child_session_id"):
        obj["child_session_id"] = anon_session_id(str(obj["child_session_id"]))
    if "instructions" in obj:
        obj["instructions"] = None
    for name in ("policy_ceiling_digest", "spawn_request_digest", "template_digest"):
        if obj.get(name):
            obj[name] = _h("digest", str(obj[name]))
    if obj.get("spawn_action_id"):
        obj["spawn_action_id"] = anon_uuid(str(obj["spawn_action_id"]), "spawn-action", pmap)
    return _deep_scrub(obj, pmap)


# pid, которого заведомо нет на машине: фикстура не должна «дышать» от чужого
# живого процесса (иначе lease-тесты флапают на машине, где снят harvest).
FIXTURE_DEAD_PID = 999999


def anon_lock(lock: dict, pmap: PathMap) -> dict:
    obj = copy.deepcopy(lock)
    if obj.get("session_id"):
        obj["session_id"] = anon_session_id(str(obj["session_id"]))
    if "process_id" in obj:
        obj["process_id"] = FIXTURE_DEAD_PID
    return _deep_scrub(obj, pmap)


def anon_current(current: dict, pmap: PathMap) -> dict:
    obj = copy.deepcopy(current)
    if obj.get("session_id"):
        obj["session_id"] = anon_session_id(str(obj["session_id"]))
    if obj.get("manifest_sha256"):
        obj["manifest_sha256"] = _h("digest", str(obj["manifest_sha256"]))
    return _deep_scrub(obj, pmap)


# --------------------------------------------------------------------------
# чтение реального дерева (только чтение)
# --------------------------------------------------------------------------


@dataclass
class Session:
    sid: str
    kind: str
    cwd: str
    summary: dict
    directory: Path
    updated_at: int = 0
    parent_id: str | None = None
    root_id: str | None = None
    meta: dict | None = None
    closed: list[dict] = field(default_factory=list)
    lease: dict | None = None
    current: dict | None = None

    @property
    def has_closed(self) -> bool:
        return bool(self.closed)


def read_json(path: Path) -> Any:
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except OSError as exc:
        raise FixtureError(f"не читается {path.name}: {exc}") from exc
    except ValueError as exc:
        raise FixtureError(f"битый JSON {path.name}: {exc}") from exc


def scan_sessions(tree: Path) -> list[Session]:
    """Прочитать все unified/*/listing-summary.json (и то, что рядом: meta/closed/CURRENT/лизы)."""
    unified = tree / "unified"
    if not unified.is_dir():
        raise FixtureError(f"нет каталога unified в {tree}")
    leases: dict[str, dict] = {}
    active = tree / "active"
    if active.is_dir():
        for lock_path in sorted(active.glob("*.lock.json")):
            try:
                lock = json.loads(lock_path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                continue
            if isinstance(lock, dict) and lock.get("session_id"):
                leases[str(lock["session_id"])] = lock

    sessions: list[Session] = []
    for directory in sorted(unified.iterdir()):
        summary_path = directory / "listing-summary.json"
        if not summary_path.is_file():
            continue
        summary = read_json(summary_path)
        entry = summary.get("entry") if isinstance(summary, dict) else None
        if not isinstance(entry, dict):
            continue
        identity = entry.get("identity") or {}
        session = entry.get("session") or {}
        metadata = entry.get("metadata") or {}
        sid = str(entry.get("session_id") or identity.get("session_id") or directory.name)
        record = Session(
            sid=sid,
            kind=str(identity.get("kind") or "root"),
            cwd=str(metadata.get("cwd") or ""),
            summary=summary,
            directory=directory,
            updated_at=int(session.get("updatedAt") or 0),
            parent_id=identity.get("parent_session_id"),
            root_id=identity.get("root_session_id"),
        )
        meta_path = directory / "meta.json"
        if record.kind == "root" and meta_path.is_file():
            meta = read_json(meta_path)
            if isinstance(meta, dict):
                record.meta = meta
        closed_path = directory / "subagents-closed.jsonl"
        if closed_path.is_file():
            for line in closed_path.read_text(encoding="utf-8").splitlines():
                line = line.strip()
                if not line:
                    continue
                try:
                    parsed = json.loads(line)
                except ValueError as exc:
                    raise FixtureError(f"битая строка subagents-closed.jsonl: {exc}") from exc
                if isinstance(parsed, dict):
                    record.closed.append(parsed)
        current_path = directory / "CURRENT"
        if current_path.is_file() and record.kind == "root":
            try:
                current = json.loads(current_path.read_text(encoding="utf-8"))
            except (OSError, ValueError):
                current = None
            if isinstance(current, dict):
                record.current = current
        if sid in leases:
            record.lease = leases[sid]
        sessions.append(record)
    if not sessions:
        raise FixtureError(f"в {unified} нет ни одной сессии")
    return sessions


def path_counts(sessions: Iterable[Session]) -> Counter:
    counts: Counter = Counter()
    for session in sessions:
        if session.cwd:
            counts[session.cwd] += 1
        metadata = (session.summary.get("entry") or {}).get("metadata") or {}
        origin = metadata.get("origin_cwd")
        if isinstance(origin, str) and origin.startswith("/"):
            counts[origin] += 0
    return counts


def select_single_root(sessions: list[Session]) -> Session:
    roots = [s for s in sessions if s.kind == "root"]
    if not roots:
        raise FixtureError("нет корневых сессий (kind=root) — нечего брать в фикстуру")
    roots.sort(key=lambda s: (0 if s.has_closed else 1, -len(s.closed), 0 if s.meta else 1, s.sid))
    return roots[0]


def select_child(sessions: list[Session], root: Session) -> Session:
    children = [s for s in sessions if s.parent_id == root.sid]
    if not children:
        raise FixtureError(f"у корня {root.sid} нет дочерних сессий — фикстура ребёнка невозможна")
    children.sort(key=lambda s: s.sid)
    return children[0]


def select_board(roots: list[Session], project_order: list[str], limit: int) -> list[Session]:
    """Раунд-робин по проектам: минимум одна сессия на проект, всего <= limit."""
    by_project: dict[str, list[Session]] = {}
    for root in roots:
        by_project.setdefault(root.cwd, []).append(root)
    for items in by_project.values():
        items.sort(key=lambda s: (-s.updated_at, s.sid))
    picked: list[Session] = []
    index = 0
    while len(picked) < limit:
        progressed = False
        for project in project_order:
            bucket = by_project.get(project) or []
            if index < len(bucket) and len(picked) < limit:
                picked.append(bucket[index])
                progressed = True
        if not progressed:
            break
        index += 1
    return picked

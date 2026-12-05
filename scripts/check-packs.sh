#!/usr/bin/env bash
# Шаг 4 плана MVP / BUILD: гейт валидации паков профилей (packs/*/).
#
# Проверяет все toml-файлы паков:
#   0  синтаксис самого себя: bash -n;
#   1  синтаксис: каждый *.toml парсится python3 tomllib;
#   2  агенты (packs/*/agents/*.toml): обязательные поля, agent_type,
#      лимиты description 1–300 / instructions ≤ 65536 /
#      enabled_tools|disabled_tools ≤ 128, permission ∈ always|ask|never,
#      имена инструментов из списка builtin-инструментов
#      (список снят с живого дампа `vibe config schema`);
#   3  сниппеты (packs/*/config-snippet.toml): только разрешённые ключи
#      (проверены по живому дампу `vibe config schema`), явный запрет
#      experimental_target_runtime и отключения субагентов/MCP/хуков,
#      имена в disabled_tools — валидные имена инструментов;
#   4  README.md существует в каждом паке.
#
# Коды выхода: 0 — все пункты OK, 1 — есть FAIL.
#
# Использование:
#   ./scripts/check-packs.sh [--packs DIR]     # по умолчанию ./packs
set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
PYTHON=${PYTHON:-python3}

PACKS_DIR=${REPO_ROOT}/packs
if [[ ${1:-} == "--packs" && -n ${2:-} ]]; then
  PACKS_DIR=$2
fi

# Нужен python ≥ 3.11 с модулем tomllib.
if ! "$PYTHON" -c 'import tomllib' 2>/dev/null; then
  echo "FAIL [env] нужен python3 ≥ 3.11 с модулем tomllib" >&2
  exit 1
fi

# --- 0. Синтаксис этого скрипта ---------------------------------------------------
if bash -n "$0"; then
  echo "  OK   0 bash -n check-packs.sh"
else
  echo "  FAIL 0 bash -n check-packs.sh" >&2
  exit 1
fi

if [[ ! -d $PACKS_DIR ]]; then
  echo "FAIL нет каталога паков: $PACKS_DIR" >&2
  exit 1
fi

packs=()
for d in "$PACKS_DIR"/*/; do
  [[ -d $d ]] && packs+=("$(basename "$d")")
done
if (( ${#packs[@]} == 0 )); then
  echo "FAIL в $PACKS_DIR нет ни одного пака" >&2
  exit 1
fi

# --- 1..4. Валидация содержимого (один процесс python, tomllib) -------------------
# Список builtin-инструментов снят с живого дампа `vibe config schema`
# (properties.tools на машине владельца, 2026-12-05).
pyrc=0
"$PYTHON" - "$PACKS_DIR" "${packs[@]}" <<'PYEOF' || pyrc=$?
import sys
import tomllib
from pathlib import Path

packs_root = Path(sys.argv[1])
packs = sys.argv[2:]

failures = 0
def ok(msg):
    print(f"  OK   {msg}")
def fail(msg):
    global failures
    failures += 1
    print(f"  FAIL {msg}", file=sys.stderr)

# builtin-инструменты из живого дампа `vibe config schema` (properties.tools).
BUILTIN_TOOLS = {
    "ask_user_question", "bash", "bash_log_file", "bash_output",
    "bash_sessions", "bash_stdin", "edit", "git_bash", "git_bash_log_file",
    "git_bash_output", "git_bash_sessions", "git_bash_stdin", "grep",
    "powershell", "powershell_log_file", "powershell_output",
    "powershell_sessions", "powershell_stdin", "read_file", "skill", "task",
    "todo", "web_fetch", "web_search", "write_file",
}

# Разрешённые ключи config-snippet: ТОЛЬКО проверенные по живому дампу
# `vibe config schema` (docs/14-mvp-plan.md §4, решение оркестратора №5).
SNIPPET_TOP_ALLOWED = {
    "disabled_tools", "disabled_agents", "disabled_skills",
    "disabled_plugins", "compaction_model", "enable_otel", "otel_endpoint",
    "tools", "models",
}
# Явно запрещённые ключи: experimental_target_runtime и всё, что может
# отключить субагентов/MCP/хуков (даже со значением true — не наш уровень).
SNIPPET_TOP_FORBIDDEN = {
    "experimental_target_runtime", "enable_subagents", "enable_mcp",
    "enable_connectors", "mcp_servers", "experimental_enable_remote_plugins",
}

AGENT_TOP_ALLOWED = {
    "schema_version", "agent_type", "display_name", "description", "safety",
    "active_model", "instructions", "enabled_tools", "disabled_tools", "tools",
}


def check_tool_names(where, names):
    """Проверяет, что все имена — непустые строки из builtin-списка."""
    all_ok = True
    for name in names:
        if not isinstance(name, str) or not name:
            fail(f"{where}: имя инструмента должно быть непустой строкой: {name!r}")
            all_ok = False
        elif name not in BUILTIN_TOOLS:
            fail(f"{where}: неизвестный builtin-инструмент: {name!r}")
            all_ok = False
    return all_ok


for pack in packs:
    pack_dir = packs_root / pack

    # --- 4. README обязателен ----------------------------------------------------
    if (pack_dir / "README.md").is_file():
        ok(f"[{pack}] README.md существует")
    else:
        fail(f"[{pack}] нет README.md")

    # --- 1. Синтаксис: каждый toml парсится tomllib -------------------------------
    toml_files = sorted(pack_dir.rglob("*.toml"))
    if not toml_files:
        fail(f"[{pack}] в паке нет ни одного toml")
    for path in toml_files:
        try:
            data = tomllib.loads(path.read_text(encoding="utf-8"))
        except tomllib.TOMLDecodeError as e:
            fail(f"[{pack}] {path.name}: TOML не парсится: {e}")
            continue
        rel = path.relative_to(packs_root)
        # Итоговое OK печатаем только файлу без ошибок (сверяем счётчик).
        before = failures
        if path.parent.name == "agents":
            # --- 2. Агент-toml --------------------------------------------------
            if path.stat().st_size > 65536:
                fail(f"[{pack}] {rel}: файл больше 65536 байт")
            extra = set(data) - AGENT_TOP_ALLOWED
            if extra:
                fail(f"[{pack}] {rel}: неизвестные ключи агента: {sorted(extra)}")
            agent_type = data.get("agent_type")
            if agent_type not in ("agent", "subagent"):
                fail(f"[{pack}] {rel}: agent_type должен быть agent|subagent, "
                     f"получено: {agent_type!r}")
            if not isinstance(data.get("display_name"), str) or not data.get("display_name"):
                fail(f"[{pack}] {rel}: display_name должен быть непустой строкой")
            desc = data.get("description")
            if not isinstance(desc, str) or not (1 <= len(desc) <= 300):
                length = len(desc) if isinstance(desc, str) else "не строка"
                fail(f"[{pack}] {rel}: description должен быть строкой 1–300 символов, "
                     f"длина: {length}")
            instr = data.get("instructions")
            if not isinstance(instr, str) or not instr:
                fail(f"[{pack}] {rel}: instructions должен быть непустой строкой")
            elif len(instr.encode("utf-8")) > 65536:
                fail(f"[{pack}] {rel}: instructions больше 65536 байт")
            am = data.get("active_model")
            if am is not None and (not isinstance(am, str) or not am):
                fail(f"[{pack}] {rel}: active_model должен быть непустой строкой")
            for key in ("enabled_tools", "disabled_tools"):
                tools = data.get(key)
                if tools is None:
                    continue
                if not isinstance(tools, list) or len(tools) > 128:
                    fail(f"[{pack}] {rel}: {key} должен быть списком ≤ 128 имён")
                elif check_tool_names(f"[{pack}] {rel}: {key}", tools):
                    ok(f"[{pack}] {rel}: {key} ({len(tools)} шт., все builtin)")
            per_tool = data.get("tools")
            if per_tool is not None:
                if not isinstance(per_tool, dict):
                    fail(f"[{pack}] {rel}: [tools] должен быть таблицей")
                else:
                    for tname, tcfg in per_tool.items():
                        if not isinstance(tcfg, dict):
                            fail(f"[{pack}] {rel}: [tools.{tname}] должен быть таблицей")
                            continue
                        if tname not in BUILTIN_TOOLS:
                            fail(f"[{pack}] {rel}: [tools.{tname}]: не builtin-инструмент")
                        perm = tcfg.get("permission")
                        if perm not in ("always", "ask", "never"):
                            fail(f"[{pack}] {rel}: [tools.{tname}].permission должен быть "
                                 f"always|ask|never, получено: {perm!r}")
            if failures == before:
                ok(f"[{pack}] {rel}: агент валиден (agent_type={agent_type!r})")
        elif path.name == "config-snippet.toml":
            # --- 3. Сниппет конфига ----------------------------------------------
            forbidden = set(data) & SNIPPET_TOP_FORBIDDEN
            if forbidden:
                fail(f"[{pack}] {rel}: ЗАПРЕЩЁННЫЕ ключи: {sorted(forbidden)}")
            extra = set(data) - SNIPPET_TOP_ALLOWED
            if extra:
                fail(f"[{pack}] {rel}: ключи вне проверенного списка "
                     f"(живой дамп `vibe config schema`): {sorted(extra)}")
            dt = data.get("disabled_tools")
            if dt is not None:
                if not isinstance(dt, list) or len(dt) > 128:
                    fail(f"[{pack}] {rel}: disabled_tools должен быть списком ≤ 128 имён")
                elif check_tool_names(f"[{pack}] {rel}: disabled_tools", dt):
                    ok(f"[{pack}] {rel}: disabled_tools ({len(dt)} шт., все builtin)")
            for key in ("disabled_agents", "disabled_skills", "disabled_plugins"):
                lst = data.get(key)
                if lst is None:
                    continue
                if not isinstance(lst, list):
                    fail(f"[{pack}] {rel}: {key} должен быть списком")
                elif set(lst) & {"orchestrator", "scout", "coder"}:
                    fail(f"[{pack}] {rel}: {key} гасит собственных агентов пака: "
                         f"{sorted(set(lst) & {'orchestrator', 'scout', 'coder'})}")
            cm = data.get("compaction_model")
            if cm is not None and (not isinstance(cm, str) or not cm):
                fail(f"[{pack}] {rel}: compaction_model должен быть непустой строкой")
            if "enable_otel" in data and not isinstance(data["enable_otel"], bool):
                fail(f"[{pack}] {rel}: enable_otel должен быть bool")
            oe = data.get("otel_endpoint")
            if oe is not None and not isinstance(oe, str):
                fail(f"[{pack}] {rel}: otel_endpoint должен быть строкой")
            tools_cfg = data.get("tools")
            if tools_cfg is not None:
                if not isinstance(tools_cfg, dict):
                    fail(f"[{pack}] {rel}: [tools] должен быть таблицей")
                else:
                    extra_tools = set(tools_cfg) - {"bash"}
                    if extra_tools:
                        fail(f"[{pack}] {rel}: [tools.*]: разрешён только tools.bash, "
                             f"лишнее: {sorted(extra_tools)}")
                    bash_cfg = tools_cfg.get("bash")
                    if bash_cfg is not None:
                        if not isinstance(bash_cfg, dict):
                            fail(f"[{pack}] {rel}: [tools.bash] должен быть таблицей")
                        else:
                            extra_bash = set(bash_cfg) - {"max_output_bytes"}
                            if extra_bash:
                                fail(f"[{pack}] {rel}: [tools.bash]: разрешён только "
                                     f"max_output_bytes, лишнее: {sorted(extra_bash)}")
                            mob = bash_cfg.get("max_output_bytes")
                            if (not isinstance(mob, int) or isinstance(mob, bool)
                                    or mob <= 0):
                                fail(f"[{pack}] {rel}: tools.bash.max_output_bytes должен "
                                     f"быть положительным целым, получено: {mob!r}")
            models_cfg = data.get("models")
            if models_cfg is not None:
                if not isinstance(models_cfg, dict):
                    fail(f"[{pack}] {rel}: [models] должен быть таблицей")
                else:
                    for alias, mcfg in models_cfg.items():
                        if not isinstance(mcfg, dict):
                            fail(f"[{pack}] {rel}: [models.{alias}] должен быть таблицей")
                            continue
                        extra_m = set(mcfg) - {"auto_compact_threshold"}
                        if extra_m:
                            fail(f"[{pack}] {rel}: [models.{alias}]: разрешён только "
                                 f"auto_compact_threshold, лишнее: {sorted(extra_m)}")
                        act = mcfg.get("auto_compact_threshold")
                        if act is not None and (not isinstance(act, int)
                                                or isinstance(act, bool) or act <= 0):
                            fail(f"[{pack}] {rel}: models.{alias}.auto_compact_threshold "
                                 f"должен быть положительным целым, получено: {act!r}")
            if failures == before:
                ok(f"[{pack}] {rel}: сниппет использует только разрешённые ключи")
        else:
            fail(f"[{pack}] {rel}: неожиданный файл в паке "
                 f"(ждём agents/*.toml или config-snippet.toml)")

if failures:
    print(f"  python: {failures} нарушений", file=sys.stderr)
    sys.exit(1)
sys.exit(0)
PYEOF

# --- Итог ------------------------------------------------------------------------
if (( pyrc != 0 )); then
  echo
  echo "FAIL: гейт паков не прошёл (см. ошибки выше)"
  exit 1
fi

echo
echo "OK: все паки в $PACKS_DIR валидны"

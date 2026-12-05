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
#      оверрайды конфига в файле агента (system_prompt_id, enabled_skills,
#      disabled_skills, auto_compact_threshold, compaction_model — ключи
#      подтверждены исходниками Vibe 3.2.1, _AGENT_KEYS), при
#      system_prompt_id — существование prompts/<id>.md в том же паке;
#      запрет гасить агентов пака через disabled_*;
#   3  сниппеты (packs/*/config-snippet.toml): только разрешённые ключи
#      (проверены по живому дампу `vibe config schema`), явный запрет
#      experimental_target_runtime и отключения субагентов/MCP/хуков,
#      имена в disabled_tools — валидные имена инструментов,
#      запрет гасить агентов пака через disabled_*;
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
    # Оверрайды конфига в файле агента: подтверждены исходниками Vibe 3.2.1
    # (_AGENT_KEYS в vibe/core/agents/models.py) и живым дампом схемы.
    "system_prompt_id", "enabled_skills", "disabled_skills",
    "auto_compact_threshold", "compaction_model",
}

# Ключи модели (compaction_model и models.<alias>): ровно properties.ModelConfig
# из живого дампа `vibe config schema`; name/provider/alias обязательны.
MODEL_KEYS_REQUIRED = ("name", "provider", "alias")
MODEL_KEYS_ALLOWED = {
    "name", "provider", "alias", "display_name", "temperature", "top_p",
    "max_output_tokens", "input_price", "output_price", "cached_input_price",
    "thinking", "thinking_levels", "supports_images", "max_context_length",
    "auto_compact_threshold", "requires",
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


def check_skills_list(where, names):
    """Проверяет, что список скиллов/агентов — список непустых строк.

    Vibe принимает в enabled_skills/disabled_skills имена и glob-паттерны,
    так что ограничиваемся типом; имена инструментов тут неуместны.
    """
    if not isinstance(names, list) or not all(
        isinstance(name, str) and name for name in names
    ):
        fail(f"{where}: должен быть списком непустых строк")
        return False
    return True


def check_compaction_model(where, model):
    """Проверяет описание модели (compaction_model) по форме ModelConfig.

    По живому дампу `vibe config schema` это таблица с обязательными
    name/provider/alias, а не строка-алиас.
    """
    if not isinstance(model, dict):
        fail(f"{where}: должен быть таблицей (name/provider/alias обязательны), "
             f"получено: {model!r}")
        return False
    all_ok = True
    for key in MODEL_KEYS_REQUIRED:
        value = model.get(key)
        if not isinstance(value, str) or not value:
            fail(f"{where}: {key} должен быть непустой строкой")
            all_ok = False
    extra = set(model) - MODEL_KEYS_ALLOWED
    if extra:
        fail(f"{where}: ключи вне ModelConfig (живой дамп `vibe config schema`): "
             f"{sorted(extra)}")
        all_ok = False
    act = model.get("auto_compact_threshold")
    if act is not None and (not isinstance(act, int) or isinstance(act, bool)
                            or act <= 0):
        fail(f"{where}: auto_compact_threshold должен быть положительным целым "
             f"(0 запрещён самим Vibe), получено: {act!r}")
        all_ok = False
    return all_ok


def check_prompt_id(where, prompt_id, pack_dir):
    """Проверяет system_prompt_id: голое имя файла + существование промпта.

    Vibe читает ~/.vibe/prompts/<id>.md (или .vibe/prompts/ проекта);
    в паке файл-промпт обязан лежать рядом, иначе установка разведёт
    system_prompt_id с несуществующим файлом. Имя — bare filename,
    как требует _validate_prompt_id в vibe/core/prompts.
    """
    if (not isinstance(prompt_id, str) or not prompt_id
            or prompt_id in {".", ".."} or "/" in prompt_id
            or "\\" in prompt_id):
        fail(f"{where}: system_prompt_id должен быть именем файла без "
             f"разделителей путей, получено: {prompt_id!r}")
        return False
    prompt_path = pack_dir / "prompts" / f"{prompt_id}.md"
    if not prompt_path.is_file():
        fail(f"{where}: system_prompt_id={prompt_id!r} указывает на "
             f"prompts/{prompt_id}.md, которого нет в паке")
        return False
    if prompt_path.stat().st_size == 0:
        fail(f"{where}: prompts/{prompt_id}.md пуст — пустая база системного "
             f"промпта лишит оркестратора инструкций")
        return False
    ok(f"{where}: system_prompt_id={prompt_id!r} → prompts/{prompt_id}.md "
       f"существует")
    return True


def check_disabled_gagging(where, data, forbidden):
    """Запрет гасить собственных агентов пака в disabled_*.

    disabled_agents/disabled_skills/disabled_plugins, называющие агентов
    этого же пака, ломают работу профиля изнутри — оркестратор,
    выключивший собственного скаута, бессмыслен.
    """
    all_ok = True
    for key in ("disabled_agents", "disabled_skills", "disabled_plugins"):
        names = data.get(key)
        if names is None:
            continue
        if not isinstance(names, list):
            fail(f"{where}: {key} должен быть списком")
            all_ok = False
            continue
        gagged = sorted(set(names) & forbidden)
        if gagged:
            fail(f"{where}: {key} гасит собственных агентов пака: {gagged}")
            all_ok = False
    return all_ok


for pack in packs:
    pack_dir = packs_root / pack

    # Имена агентов пака: их нельзя гасить в disabled_* (ни в сниппете,
    # ни в toml агентов). Поверх явного списка из пака оставляем исторический
    # набор «default», чтобы прежние негативные кейсы продолжали валить проверку.
    pack_agent_names = {
        p.stem for p in (pack_dir / "agents").glob("*.toml")
    } if (pack_dir / "agents").is_dir() else set()
    forbidden_agent_names = pack_agent_names | {"orchestrator", "scout", "coder"}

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
            # --- 2b. Оверрайды конфига в файле агента ------------------------------
            spi = data.get("system_prompt_id")
            if spi is not None:
                check_prompt_id(f"[{pack}] {rel}", spi, pack_dir)
            for key in ("enabled_skills", "disabled_skills"):
                skills = data.get(key)
                if skills is not None:
                    if check_skills_list(f"[{pack}] {rel}: {key}", skills):
                        ok(f"[{pack}] {rel}: {key} ({len(skills)} шт.)")
            act = data.get("auto_compact_threshold")
            if act is not None:
                if not isinstance(act, int) or isinstance(act, bool) or act <= 0:
                    fail(f"[{pack}] {rel}: auto_compact_threshold должен быть "
                         f"положительным целым (0 запрещён самим Vibe), "
                         f"получено: {act!r}")
                else:
                    ok(f"[{pack}] {rel}: auto_compact_threshold = {act}")
            cm = data.get("compaction_model")
            if cm is not None:
                if check_compaction_model(f"[{pack}] {rel}: compaction_model", cm):
                    ok(f"[{pack}] {rel}: compaction_model "
                       f"({cm.get('alias')!r})")
            # Запрет гасить собственных агентов пака изнутри профиля.
            check_disabled_gagging(f"[{pack}] {rel}", data, forbidden_agent_names)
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
            # Запрет гасить собственных агентов пака (см. check_disabled_gagging).
            check_disabled_gagging(f"[{pack}] {rel}", data, forbidden_agent_names)
            for key in ("disabled_agents", "disabled_skills", "disabled_plugins"):
                lst = data.get(key)
                if lst is None:
                    continue
                if not isinstance(lst, list):
                    fail(f"[{pack}] {rel}: {key} должен быть списком")
            cm = data.get("compaction_model")
            if cm is not None:
                # По живому дампу `vibe config schema` compaction_model —
                # таблица ModelConfig (name/provider/alias), не строка-алиас.
                if check_compaction_model(f"[{pack}] {rel}: compaction_model", cm):
                    ok(f"[{pack}] {rel}: compaction_model ({cm.get('alias')!r})")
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

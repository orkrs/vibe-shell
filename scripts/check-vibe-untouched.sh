#!/usr/bin/env bash
# T27 / BUILD + DoD-8: доказать, что под ~/.vibe/logs/session не писал НАШ гейт.
#
# Чтение файлов не меняет ни mtime, ни sha256, поэтому любое расхождение со
# снимком означает запись. Нарушением считается только то, что НЕ объясняется
# живым Vibe (атрибуция — поведение по умолчанию):
#
#   * перед снимком собираются живые лизи (`active/*.lock.json` + `process_id`
#     есть в /proc и не зомби) и список их сессий;
#   * объяснены (пишет сам Vibe):
#       - `unified/<id>/…` сессии с живым лизом: журнал, chunks,
#         generations, listing-summary пишет сама сессия;
#       - `unified/<id>/…` сессии БЕЗ лиза, если это связная сессия Vibe
#         (meta.json / listing-summary.json с совпадающим session_id) и
#         живой лиз удерживает процесс Vibe (comm = vibe…): сессия успела
#         начаться и закончиться между снимками, её лиза уже нет;
#       - `active/`, `continue-pointers/`, `plugins/` и мета-лизы
#         `unified/.vibe-meta-*.lock`, если живой лиз удерживает процесс
#         Vibe: лизы дочерних сессий, continue-указатели и данные плагинов
#         пишет сам живой Vibe (см. известную проблему T27: раньше эти
#         записи валили гейт на живой машине);
#   * всё остальное — нарушение: корень дерева, файлы в `unified/` вне
#     сессий, «мусор» в каталогах сессий, любые записи без живого Vibe.
#     Записи vibe-shell в ~/.vibe допустимы ТОЛЬКО для подтверждённых
#     кликом Install/Uninstall профилей (пока не реализованы) — они
#     whitelist'ями не считаются и гейт валят.
#
# Записи vibe-shell в ~/.vibe-shell/ (бэкапы install и т.п.) — вне ~/.vibe и
# этим скриптом вообще не сканируются, нарушением быть не могут.
#
# Два вызова вокруг прогона (так гейт ставится «до/после», а не «сейчас»):
#
#   ./scripts/check-vibe-untouched.sh --snapshot /tmp/pre.marker
#   ... прогон ...
#   ./scripts/check-vibe-untouched.sh --compare  /tmp/pre.marker
#
# Без аргументов — сверка с постоянным снимком (`harvest-fixtures.sh` пишет его
# в state-каталог; если файла нет, он будет снят сейчас).
#
# Использование:
#   ./scripts/check-vibe-untouched.sh --snapshot FILE     # снять снимок дерева
#   ./scripts/check-vibe-untouched.sh --compare FILE      # сверить с снимком
#   ./scripts/check-vibe-untouched.sh                     # сверка с постоянным снимком
#   ./scripts/check-vibe-untouched.sh --strict            # любое изменение = провал
#   ./scripts/check-vibe-untouched.sh --ignore-mtime      # mtime не считать изменением
#   ./scripts/check-vibe-untouched.sh --max-report N      # сколько строк печатать (0 = все)
#   ./scripts/check-vibe-untouched.sh --self-test         # самопроверка детектора
#   --save / --baseline — устаревшие синонимы --snapshot / --compare
#
# Коды выхода: 0 — нарушений нет (или нет ~/.vibe: SKIP), 1 — есть нарушения,
#              2 — ошибка режима/снимка.
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
PYTHON=${PYTHON:-python3}
LIB="$SCRIPT_DIR/lib/vibe_fixtures.py"

VIBE_HOME=${VIBE_HOME:-$HOME/.vibe}
STATE_DIR=${VIBE_SHELL_STATE:-${XDG_STATE_HOME:-$HOME/.local/state}/vibe-shell}
MARKER=${VIBE_SHELL_UNTOUCHED_MARKER:-$STATE_DIR/untouched.marker}
SNAPSHOT=""
COMPARE=""
STRICT=0
IGNORE_MTIME=0
MAX_REPORT=50
SELF_TEST=0

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 && !/^#/ { exit }' "${BASH_SOURCE[0]}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --vibe-home) VIBE_HOME=${2:?--vibe-home требует каталог}; shift 2 ;;
    --snapshot|--save) SNAPSHOT=${2:?$1 требует файл}; shift 2 ;;
    --compare|--baseline) COMPARE=${2:?$1 требует файл}; shift 2 ;;
    --marker) MARKER=${2:?--marker требует файл}; shift 2 ;;
    --strict) STRICT=1; shift ;;
    --ignore-mtime) IGNORE_MTIME=1; shift ;;
    --max-report) MAX_REPORT=${2:?--max-report требует число}; shift 2 ;;
    --attribute-live) shift ;;  # устаревший флаг: теперь это поведение по умолчанию
    --self-test) SELF_TEST=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL check-vibe-untouched: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

if [ "$SELF_TEST" -eq 1 ]; then
  "$PYTHON" "$LIB" selftest
  exit $?
fi

ARGS=(check --vibe-home "$VIBE_HOME" --max-report "$MAX_REPORT")
if [ "$STRICT" -eq 1 ]; then
  ARGS+=(--strict)
fi
if [ "$IGNORE_MTIME" -eq 1 ]; then
  ARGS+=(--ignore-mtime)
fi

if [ -n "$SNAPSHOT" ]; then
  "$PYTHON" "$LIB" "${ARGS[@]}" --snapshot "$SNAPSHOT"
  exit $?
fi

if [ -n "$COMPARE" ]; then
  "$PYTHON" "$LIB" "${ARGS[@]}" --compare "$COMPARE"
  rc=$?
  if [ $rc -eq 1 ]; then
    echo "FAIL check-vibe-untouched: есть изменения, не объяснённые живой сессией (список выше)" >&2
  elif [ $rc -ne 0 ]; then
    echo "FAIL check-vibe-untouched: ошибка сверки (код $rc)" >&2
  fi
  exit $rc
fi

if [ ! -d "$VIBE_HOME/logs/session" ]; then
  echo "SKIP untouched: нет $VIBE_HOME/logs/session — машина без Vibe, сверять нечего"
  exit 0
fi

if [ ! -f "$MARKER" ]; then
  echo "NOTE untouched: постоянного снимка не было — снимаю сейчас ($MARKER)"
  echo "     повторный запуск докажет, что изменений нет; снимок обычно пишет ./scripts/harvest-fixtures.sh"
  "$PYTHON" "$LIB" "${ARGS[@]}" --snapshot "$MARKER"
  exit $?
fi

"$PYTHON" "$LIB" "${ARGS[@]}" --compare "$MARKER"
rc=$?
if [ $rc -eq 1 ]; then
  echo "FAIL check-vibe-untouched: есть изменения, не объяснённые живой сессией (список выше)" >&2
elif [ $rc -ne 0 ]; then
  echo "FAIL check-vibe-untouched: ошибка сверки (код $rc)" >&2
fi
exit $rc

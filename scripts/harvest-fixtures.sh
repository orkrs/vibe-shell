#!/usr/bin/env bash
# T27 / BUILD: фикстуры из ~/.vibe (ТОЛЬКО ЧТЕНИЕ) + маркер-снимок дерева.
#
# Что делает:
#   1) читает ~/.vibe/logs/session: 1 корневой и 1 дочерний listing-summary.json,
#      meta.json корня, subagents-closed.jsonl (если есть), lock.json лиза;
#   2) анонимизирует: cwd -> /home/user/project, session_id -> детерминированный
#      uuid-подобный id, preview/title/instructions -> нейтральный текст или null,
#      дайджесты -> sha256 от значения; секреты вычищаются страховочным проходом;
#   3) собирает tests/fixtures/vibe/harvested/ (vibe home: >=4 проекта, >=10 сессий)
#      и tests/fixtures/vibe/harvested-subagents/ (1 родитель + все дети);
#   4) снимает маркер дерева (путь+размер+mtime+sha256) в state-каталог, чтобы
#      check-vibe-untouched.sh мог доказать: наш гейт под ~/.vibe не писал.
#
# Запись под ~/.vibe запрещена и скрипт это проверяет до запуска. Маркер нельзя
# класть в tests/fixtures: в нём реальные id сессий, а в git они не должны попадать.
#
# Использование:
#   ./scripts/harvest-fixtures.sh [--vibe-home DIR] [--out DIR] [--marker FILE]
#                                 [--generated-at ISO8601] [--self-test]
#   VIBE_HOME=... VIBE_SHELL_FIXTURES=... VIBE_SHELL_STATE=... ./scripts/harvest-fixtures.sh
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
PYTHON=${PYTHON:-python3}
LIB="$SCRIPT_DIR/lib/vibe_fixtures.py"

VIBE_HOME=${VIBE_HOME:-$HOME/.vibe}
FIXTURES=${VIBE_SHELL_FIXTURES:-$REPO_ROOT/tests/fixtures/vibe}
STATE_DIR=${VIBE_SHELL_STATE:-${XDG_STATE_HOME:-$HOME/.local/state}/vibe-shell}
MARKER=${VIBE_SHELL_UNTOUCHED_MARKER:-$STATE_DIR/untouched.marker}
GENERATED_AT=""
SELF_TEST=0

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 && !/^#/ { exit }' "${BASH_SOURCE[0]}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --vibe-home) VIBE_HOME=${2:?--vibe-home требует каталог}; shift 2 ;;
    --out) FIXTURES=${2:?--out требует каталог}; shift 2 ;;
    --marker) MARKER=${2:?--marker требует файл}; shift 2 ;;
    --generated-at) GENERATED_AT=${2:?--generated-at требует время}; shift 2 ;;
    --self-test) SELF_TEST=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL harvest-fixtures: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

if [ ! -x "$PYTHON" ] && ! command -v "$PYTHON" >/dev/null 2>&1; then
  echo "FAIL harvest-fixtures: нет $PYTHON" >&2
  exit 2
fi

if [ "$SELF_TEST" -eq 1 ]; then
  "$PYTHON" "$LIB" selftest
  exit $?
fi

# Защита от записи в ~/.vibe: ни фикстуры, ни маркер не могут лежать внутри него.
abspath() {
  local path=$1 dir base
  if [ -d "$path" ]; then
    (cd -- "$path" && pwd -P)
    return 0
  fi
  dir=$(dirname -- "$path")
  base=$(basename -- "$path")
  if [ -d "$dir" ]; then
    (cd -- "$dir" && printf '%s/%s\n' "$(pwd -P)" "$base")
    return 0
  fi
  printf '%s\n' "$path"
}
VIBE_HOME_ABS=$(abspath "$VIBE_HOME")
case "$(abspath "$MARKER")" in
  "$REPO_ROOT"/tests/fixtures/*)
    echo "FAIL harvest-fixtures: маркер внутри tests/fixtures — в нём реальные id, в git нельзя" >&2
    exit 2
    ;;
esac
for target in "$FIXTURES" "$MARKER"; do
  target_abs=$(abspath "$target")
  case "$target_abs" in
    "$VIBE_HOME_ABS"|"$VIBE_HOME_ABS"/*)
      echo "FAIL harvest-fixtures: запись в ~/.vibe запрещена ($target_abs)" >&2
      exit 2
      ;;
  esac
done

ARGS=(harvest --vibe-home "$VIBE_HOME" --out "$FIXTURES" --marker "$MARKER")
if [ -n "$GENERATED_AT" ]; then
  ARGS+=(--generated-at "$GENERATED_AT")
fi

"$PYTHON" "$LIB" "${ARGS[@]}"
rc=$?
if [ $rc -ne 0 ]; then
  echo "FAIL harvest-fixtures: см. сообщения выше (код $rc)" >&2
  exit $rc
fi

echo "OK harvest-fixtures: фикстуры в $FIXTURES, база в $MARKER"
echo "   дальше: ./scripts/check-fixtures.sh && ./scripts/check-vibe-untouched.sh"

#!/usr/bin/env bash
# T27 / BUILD: проверка фикстур — структура, форма id, анонимность, объёмы.
#
# Что проверяется (каждый пункт печатается OK/FAIL):
#   * обязательные файлы на месте и JSON разбирается;
#   * session_id: uuid для корня, child-<24hex> для ребёнка, depth == 1;
#   * статус из файлов никогда не Blocked (инвариант §4.2 модели);
#   * harvested/: >= 4 проекта и >= 10 корневых сессий (T21/T26);
#   * harvested-subagents/: >= 48 вложений, все ссылаются на родителя (T37);
#   * анонимность: ни одного /home/<кто-то-кроме-user>, секрета или реального
#     id/cwd живого ~/.vibe; preview <= 60 символов;
#   * untouched.marker.sample разбирается и содержит только относительные пути.
#
# Использование:
#   ./scripts/check-fixtures.sh [--fixtures DIR] [--vibe-home DIR]
#                               [--min-projects N] [--min-sessions N]
#                               [--min-subagents N] [--allow-small] [--self-test]
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
PYTHON=${PYTHON:-python3}
LIB="$SCRIPT_DIR/lib/vibe_fixtures.py"

FIXTURES=${VIBE_SHELL_FIXTURES:-$REPO_ROOT/tests/fixtures/vibe}
VIBE_HOME=${VIBE_HOME:-$HOME/.vibe}
MIN_PROJECTS=4
MIN_SESSIONS=10
MIN_SUBAGENTS=48
ALLOW_SMALL=0
SELF_TEST=0

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 && !/^#/ { exit }' "${BASH_SOURCE[0]}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --fixtures|--out) FIXTURES=${2:?--fixtures требует каталог}; shift 2 ;;
    --vibe-home) VIBE_HOME=${2:?--vibe-home требует каталог}; shift 2 ;;
    --min-projects) MIN_PROJECTS=${2:?нужно число}; shift 2 ;;
    --min-sessions) MIN_SESSIONS=${2:?нужно число}; shift 2 ;;
    --min-subagents) MIN_SUBAGENTS=${2:?нужно число}; shift 2 ;;
    --allow-small) ALLOW_SMALL=1; shift ;;
    --self-test) SELF_TEST=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL check-fixtures: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

if [ "$SELF_TEST" -eq 1 ]; then
  "$PYTHON" "$LIB" selftest
  exit $?
fi

if [ ! -d "$FIXTURES" ]; then
  echo "FAIL check-fixtures: нет каталога $FIXTURES — сначала ./scripts/harvest-fixtures.sh" >&2
  exit 1
fi

ARGS=(validate --fixtures "$FIXTURES"
      --min-projects "$MIN_PROJECTS" --min-sessions "$MIN_SESSIONS" --min-subagents "$MIN_SUBAGENTS")
if [ -d "$VIBE_HOME/logs/session" ]; then
  ARGS+=(--vibe-home "$VIBE_HOME")
fi
if [ "$ALLOW_SMALL" -eq 1 ]; then
  ARGS+=(--allow-small)
fi

"$PYTHON" "$LIB" "${ARGS[@]}"
rc=$?
if [ $rc -ne 0 ]; then
  echo "FAIL check-fixtures: фикстуры не прошли проверку (код $rc)" >&2
fi
exit $rc

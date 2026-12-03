#!/usr/bin/env bash
# T27 / BUILD: гейт M0 (§8.3 плана). Печатает OK/FAIL по каждому пункту.
#
# Пункты:
#   1  скрипты: синтаксис bash -n
#   2  скрипты: python compile (синтаксис модулей)
#   3  самопроверка harvest/validate/check на синтетическом дереве в /tmp
#   4  фикстуры: структура, форма id, анонимность, объёмы
#   5  ~/.vibe: снимок снят перед гейтом (путь+размер+mtime+sha256 + живые лизи)
#   6  cargo fmt --all --check
#   7  cargo build --workspace
#   8  cargo clippy --workspace --all-targets -- -D warnings
#   9  cargo test --workspace
#  10  ~/.vibe: за время гейта не было наших записей (сверка со снимком из п.5)
#  11  ~/.vibe: наших записей нет с момента harvest (постоянный снимок)
#
# Пункты 10/11 идут в режиме атрибуции (это поведение по умолчанию): изменение
# внутри `unified/<id>/` сессии с живым лизом печатается с pid и провалом НЕ
# считается — это пишет сама живая сессия vibe. Всё остальное (active/,
# plugins/, continue-pointers/, сессии без лиза, корень) — провал. Строгая
# сверка «любое изменение = провал»: ./scripts/check-vibe-untouched.sh --strict.
#
# Живой Vibe на пунктах не нужен: без ~/.vibe пункты 5/10/11 печатают SKIP и
# гейт не падает (так же, как live-тесты без VIBE_SHELL_LIVE=1).
#
# Использование:
#   ./scripts/m0-check.sh [--fast] [--vibe-home DIR] [--fixtures DIR]
#                         [--keep-logs] [--log-dir DIR]
#   --fast — только пункты 1..5 (без cargo), для быстрой итерации по скриптам.
#
# Коды выхода: 0 — все пункты OK/SKIP, 1 — есть FAIL.
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
PYTHON=${PYTHON:-python3}

VIBE_HOME=${VIBE_HOME:-$HOME/.vibe}
FIXTURES=${VIBE_SHELL_FIXTURES:-$REPO_ROOT/tests/fixtures/vibe}
FAST=0
KEEP_LOGS=0
LOG_DIR=""

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 && !/^#/ { exit }' "${BASH_SOURCE[0]}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --fast) FAST=1; shift ;;
    --vibe-home) VIBE_HOME=${2:?--vibe-home требует каталог}; shift 2 ;;
    --fixtures) FIXTURES=${2:?--fixtures требует каталог}; shift 2 ;;
    --log-dir) LOG_DIR=${2:?--log-dir требует каталог}; shift 2 ;;
    --keep-logs) KEEP_LOGS=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL m0-check: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

if [ -z "$LOG_DIR" ]; then
  LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/vs-m0-check.XXXXXX")
  if [ "$KEEP_LOGS" -eq 0 ]; then
    trap 'rm -rf "$LOG_DIR"' EXIT
  fi
fi
mkdir -p "$LOG_DIR"

PASS=0
FAIL=0
SKIP=0
declare -a FAILED=()

report() {
  printf '%-4s %-56s %s\n' "$1" "$2" "${3:-}"
}

run_item() {
  local name=$1
  shift
  local log="$LOG_DIR/$(printf '%s' "$name" | tr -c '[:alnum:]._-' '_').log"
  if "$@" >"$log" 2>&1; then
    report OK "$name"
    PASS=$((PASS + 1))
  else
    report FAIL "$name" "лог: $log"
    tail -n 15 "$log" | sed 's/^/     | /'
    FAIL=$((FAIL + 1))
    FAILED+=("$name")
  fi
}

skip_item() {
  report SKIP "$1" "${2:-}"
  SKIP=$((SKIP + 1))
}

cd -- "$REPO_ROOT" || {
  echo "FAIL m0-check: не удалось перейти в $REPO_ROOT" >&2
  exit 2
}

echo "== m0-check: гейт M0 ====================================================="
echo "   репозиторий: $REPO_ROOT"
echo "   фикстуры:    $FIXTURES"
echo "   vibe home:   $VIBE_HOME"
echo "   логи:        $LOG_DIR"
echo

# 1..2 — синтаксис скриптов
syntax_ok=1
for script in "$SCRIPT_DIR"/*.sh; do
  if ! bash -n "$script" 2>>"$LOG_DIR/syntax.log"; then
    syntax_ok=0
  fi
done
if [ "$syntax_ok" -eq 1 ]; then
  report OK "скрипты: bash -n"
  PASS=$((PASS + 1))
else
  report FAIL "скрипты: bash -n" "см. $LOG_DIR/syntax.log"
  FAIL=$((FAIL + 1))
  FAILED+=("скрипты: bash -n")
fi

if compgen -G "$SCRIPT_DIR/lib/*.py" >/dev/null; then
  # compile() вместо py_compile: проверяет синтаксис и не пишет __pycache__ в репозиторий
  if "$PYTHON" -c 'import sys
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as handle:
        compile(handle.read(), path, "exec")' "$SCRIPT_DIR"/lib/*.py >"$LOG_DIR/pycompile.log" 2>&1; then
    report OK "скрипты: python compile"
    PASS=$((PASS + 1))
  else
    report FAIL "скрипты: python compile" "см. $LOG_DIR/pycompile.log"
    tail -n 15 "$LOG_DIR/pycompile.log" | sed 's/^/     | /'
    FAIL=$((FAIL + 1))
    FAILED+=("скрипты: python compile")
  fi
else
  skip_item "скрипты: python compile" "нет scripts/lib/*.py"
fi

# 3 — самопроверка: анонимизация, детерминизм, read-only, детектор изменений
run_item "самопроверка скриптов (selftest)" "$SCRIPT_DIR/harvest-fixtures.sh" --self-test

# 4 — фикстуры
if [ -d "$FIXTURES" ]; then
  run_item "фикстуры: структура и анонимность" "$SCRIPT_DIR/check-fixtures.sh" --fixtures "$FIXTURES"
else
  report FAIL "фикстуры: структура и анонимность" "нет $FIXTURES — запустите ./scripts/harvest-fixtures.sh"
  FAIL=$((FAIL + 1))
  FAILED+=("фикстуры: структура и анонимность")
fi

# 4b — фронт: зеркало контракта и юнит-тесты (если зависимости установлены)
WEB_DIR="$REPO_ROOT/apps/desktop/web"
if [ -f "$SCRIPT_DIR/check-contracts.mjs" ] && [ -d "$WEB_DIR/node_modules" ]; then
  run_item "web: контракт ↔ vs-model ↔ golden" node "$SCRIPT_DIR/check-contracts.mjs"
  run_item "web: типы и юнит-тесты" npm --prefix "$WEB_DIR" test --silent
else
  skip_item "web: контракт ↔ vs-model ↔ golden" "нет node_modules — npm --prefix apps/desktop/web ci"
fi

# 5 — база перед гейтом
PRE_BASELINE="$LOG_DIR/untouched.pre.marker"
if [ -d "$VIBE_HOME/logs/session" ]; then
  run_item "~/.vibe: снимок снят перед гейтом" \
    "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME" --snapshot "$PRE_BASELINE"
else
  skip_item "~/.vibe: снимок снят перед гейтом" "нет $VIBE_HOME/logs/session"
fi

# 6..9 — cargo
if [ "$FAST" -eq 1 ]; then
  skip_item "cargo fmt --all --check" "--fast"
  skip_item "cargo build --workspace" "--fast"
  skip_item "cargo clippy --workspace --all-targets -D warnings" "--fast"
  skip_item "cargo test --workspace" "--fast"
else
  run_item "cargo fmt --all --check" cargo fmt --all --check
  run_item "cargo build --workspace" cargo build --workspace
  run_item "cargo clippy --workspace --all-targets -D warnings" \
    cargo clippy --workspace --all-targets -- -D warnings
  run_item "cargo test --workspace" cargo test --workspace
fi

# 10 — сверка после гейта
if [ -f "$PRE_BASELINE" ]; then
  run_item "~/.vibe: наших записей за гейт нет" \
    "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME" --compare "$PRE_BASELINE"
else
  skip_item "~/.vibe: наших записей за гейт нет" "нет снимка (см. п.5)"
fi

# 11 — сверка с постоянной базой harvest
PERSISTENT_BASELINE=${VIBE_SHELL_UNTOUCHED_MARKER:-${VIBE_SHELL_STATE:-${XDG_STATE_HOME:-$HOME/.local/state}/vibe-shell}/untouched.marker}
if [ -f "$PERSISTENT_BASELINE" ] && [ -d "$VIBE_HOME/logs/session" ]; then
  run_item "~/.vibe: наших записей с момента harvest нет" \
    "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME" --compare "$PERSISTENT_BASELINE"
else
  skip_item "~/.vibe: наших записей с момента harvest нет" "нет снимка $PERSISTENT_BASELINE"
fi

TOTAL=$((PASS + FAIL + SKIP))
echo
if [ "$FAIL" -eq 0 ]; then
  echo "OK m0-check: $PASS из $TOTAL пунктов пройдено, $SKIP пропущено, провалов нет"
  exit 0
fi
echo "FAIL m0-check: провалено $FAIL из $TOTAL пунктов: ${FAILED[*]}"
exit 1

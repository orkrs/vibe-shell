#!/usr/bin/env bash
# Шаг 1–5 плана MVP / BUILD (§6 «Проверка»): единый гейт MVP, headless.
#
# Шаги (каждый — отдельная строка OK/FAIL со временем; быстрое вперёд,
# медленное — в конец):
#   1  ~/.vibe: снимок перед гейтом              [блок m0-check п.5]
#   2  скрипты: bash -n scripts/*.sh
#   3  скрипты: check-packs.sh (паки профилей)
#   4  скрипты: install.sh --dry-run
#   5  скрипты: check-vibe-untouched.sh (постоянный снимок)
#   6  rust: cargo fmt --all --check
#   7  web:  npm run typecheck
#   8  web:  npm run check:contracts
#   9  rust: cargo clippy --workspace --all-targets -D warnings
#  10  web:  npm test
#  11  rust: cargo test --workspace              [медленное; --fast — SKIP]
#  12  web:  npm run build                       [медленное; --fast — SKIP]
#  13  ~/.vibe: наших записей за гейт нет         [блок m0-check п.10]
#
# Это надстройка над m0-check.sh, а не его копия: блоки «снимок/сверка
# ~/.vibe вокруг гейта» переиспользуются через те же вызовы
# check-vibe-untouched.sh (пп. 5/10 m0-check), cargo/web-прогоны — напрямую.
# Фикстуры/harvest-гейт M0 остаётся у ./scripts/m0-check.sh и здесь не
# дублируется.
#
# Использование:
#   ./scripts/mvp-check.sh [--fast] [--keep-logs] [--log-dir DIR]
#                          [--vibe-home DIR]
#   --fast — без cargo test и npm run build (pre-commit-подобный прогон).
#
# Коды выхода: 0 — все шаги OK/SKIP, 1 — есть FAIL, 2 — ошибка аргументов.
set -uo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)
WEB_DIR="$REPO_ROOT/apps/desktop/web"

VIBE_HOME=${VIBE_HOME:-$HOME/.vibe}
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
    --log-dir) LOG_DIR=${2:?--log-dir требует каталог}; shift 2 ;;
    --keep-logs) KEEP_LOGS=1; shift ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL mvp-check: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

if [ -z "$LOG_DIR" ]; then
  LOG_DIR=$(mktemp -d "${TMPDIR:-/tmp}/vs-mvp-check.XXXXXX")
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
  printf '%-4s %-58s %s\n' "$1" "$2" "${3:-}"
}

# время с точностью до миллисекунд (bash >= 5 — EPOCHREALTIME, иначе date)
now() {
  printf '%s\n' "${EPOCHREALTIME:-$(date +%s.%N)}"
}

fmt_duration() {
  awk -v a="$1" -v b="$2" 'BEGIN { printf "%.1fs", b - a }'
}

run_item() {
  local name=$1
  shift
  local log="$LOG_DIR/$(printf '%s' "$name" | tr -c '[:alnum:] ._-' '_').log"
  local start end
  start=$(now)
  if "$@" >"$log" 2>&1; then
    end=$(now)
    report OK "$name" "$(fmt_duration "$start" "$end")"
    PASS=$((PASS + 1))
  else
    end=$(now)
    report FAIL "$name" "$(fmt_duration "$start" "$end")  лог: $log"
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
  echo "FAIL mvp-check: не удалось перейти в $REPO_ROOT" >&2
  exit 2
}

echo "== mvp-check: гейт MVP (шаги 1–5 плана) ================================"
echo "   репозиторий: $REPO_ROOT"
echo "   web:         $WEB_DIR"
echo "   vibe home:   $VIBE_HOME"
echo "   режим:       $( [ "$FAST" -eq 1 ] && echo '--fast (без cargo test и build)' || echo полный )"
echo "   логи:        $LOG_DIR"
echo

# 1 — база ~/.vibe перед гейтом (блок m0-check п.5)
PRE_BASELINE="$LOG_DIR/untouched.pre.marker"
if [ -d "$VIBE_HOME/logs/session" ]; then
  run_item "~/.vibe: снимок перед гейтом [m0 п.5]" \
    "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME" --snapshot "$PRE_BASELINE"
else
  skip_item "~/.vibe: снимок перед гейтом [m0 п.5]" "нет $VIBE_HOME/logs/session"
fi

# 2..5 — скрипты (быстрое)
syntax_ok=1
for script in "$SCRIPT_DIR"/*.sh; do
  if ! bash -n "$script" 2>>"$LOG_DIR/syntax.log"; then
    syntax_ok=0
  fi
done
if [ "$syntax_ok" -eq 1 ]; then
  report OK "скрипты: bash -n scripts/*.sh" "<0.1s"
  PASS=$((PASS + 1))
else
  report FAIL "скрипты: bash -n scripts/*.sh" "см. $LOG_DIR/syntax.log"
  tail -n 15 "$LOG_DIR/syntax.log" | sed 's/^/     | /'
  FAIL=$((FAIL + 1))
  FAILED+=("скрипты: bash -n scripts/*.sh")
fi

run_item "скрипты: check-packs.sh" "$SCRIPT_DIR/check-packs.sh"

run_item "скрипты: install.sh --dry-run" "$SCRIPT_DIR/install.sh" --dry-run

run_item "скрипты: check-vibe-untouched.sh (постоянный снимок)" \
  "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME"

# 6..8 — rust/web, быстрое
run_item "rust: cargo fmt --all --check" cargo fmt --all --check

if [ -d "$WEB_DIR/node_modules" ]; then
  run_item "web: npm run typecheck" npm --prefix "$WEB_DIR" run typecheck --silent
  run_item "web: npm run check:contracts" npm --prefix "$WEB_DIR" run check:contracts --silent
else
  skip_item "web: npm run typecheck" "нет node_modules — npm --prefix apps/desktop/web ci"
  skip_item "web: npm run check:contracts" "нет node_modules — npm --prefix apps/desktop/web ci"
fi

# 9..10 — rust/web, среднее
run_item "rust: cargo clippy --workspace --all-targets -D warnings" \
  cargo clippy --workspace --all-targets -- -D warnings

if [ -d "$WEB_DIR/node_modules" ]; then
  run_item "web: npm test" npm --prefix "$WEB_DIR" test --silent
else
  skip_item "web: npm test" "нет node_modules — npm --prefix apps/desktop/web ci"
fi

# 11..12 — медленное (в конец)
if [ "$FAST" -eq 1 ]; then
  skip_item "rust: cargo test --workspace" "--fast"
  skip_item "web: npm run build" "--fast"
else
  run_item "rust: cargo test --workspace" cargo test --workspace
  if [ -d "$WEB_DIR/node_modules" ]; then
    run_item "web: npm run build" npm --prefix "$WEB_DIR" run build --silent
  else
    skip_item "web: npm run build" "нет node_modules — npm --prefix apps/desktop/web ci"
  fi
fi

# 13 — сверка ~/.vibe после гейта (блок m0-check п.10)
if [ -f "$PRE_BASELINE" ]; then
  run_item "~/.vibe: наших записей за гейт нет [m0 п.10]" \
    "$SCRIPT_DIR/check-vibe-untouched.sh" --vibe-home "$VIBE_HOME" --compare "$PRE_BASELINE"
else
  skip_item "~/.vibe: наших записей за гейт нет [m0 п.10]" "нет снимка (см. шаг 1)"
fi

TOTAL=$((PASS + FAIL + SKIP))
echo
if [ "$FAIL" -eq 0 ]; then
  echo "OK mvp-check: $PASS из $TOTAL шагов OK, $SKIP пропущено, провалов нет"
  exit 0
fi
echo "FAIL mvp-check: провалено $FAIL из $TOTAL шагов: ${FAILED[*]}"
exit 1

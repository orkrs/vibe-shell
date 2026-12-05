#!/usr/bin/env bash
# Шаг 6 MVP (docs/14-mvp-plan.md §6): release-сборка и установка vibe-shell
# под Linux (CachyOS/Arch) в ~/.local — без sudo.
#
# Что делает:
#   1. проверка зависимостей: cargo, cargo-tauri, node+npm, webkit2gtk-4.1
#      (сам ничего не ставит — при нехватке печатает команды pacman);
#   2. сборка: cargo build --release -p vs-daemon; cargo tauri build --no-bundle;
#   3. установка: target/release/{vsd,vibe-shell} -> $PREFIX/bin,
#      существующие файлы бэкапятся в ~/.vibe-shell/backups/install/<ts>/
#      (паттерн бэкапов из плана §4);
#   4. $PREFIX/share/applications/vibe-shell.desktop;
#      update-desktop-database — если есть в системе;
#   5. в конце — как запустить (демон vsd поднимается сам через сокет
#      /run/user/<uid>/vibe-shell/).
#
# Использование:
#   ./scripts/install.sh [--dry-run] [--prefix DIR]
#   --dry-run  — только напечатать план действий, ничего не менять
#                (основной режим самопроверки);
#   --prefix   — префикс установки (по умолчанию ~/.local):
#                бинари -> $PREFIX/bin, .desktop -> $PREFIX/share/applications.
#
# Коды выхода: 0 — успех (для --dry-run: план напечатан), 1 — ошибка,
#              2 — ошибка аргументов.
set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd -P)
REPO_ROOT=$(cd -- "$SCRIPT_DIR/.." && pwd -P)

DRY_RUN=0
PREFIX=$HOME/.local

usage() {
  awk 'NR > 1 && /^#/ { sub(/^# ?/, ""); print; next } NR > 1 && !/^#/ { exit }' "${BASH_SOURCE[0]}"
}

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY_RUN=1; shift ;;
    --prefix)
      PREFIX=${2:?--prefix требует каталог}
      case "$PREFIX" in
        /*) ;;
        *) echo "FAIL install: --prefix требует абсолютный путь: $PREFIX" >&2; exit 2 ;;
      esac
      shift 2
      ;;
    -h|--help) usage; exit 0 ;;
    *) echo "FAIL install: неизвестный аргумент $1 (см. --help)" >&2; exit 2 ;;
  esac
done

# --- вывод в стиле остальных скриптов (OK/FAIL/PLAN, без цветов) -----------

step()  { printf '%-4s %s\n' "$1" "$2"; }
ok()    { step OK "$1"; }
fail()  { step FAIL "$1" >&2; }
warn()  { step WARN "$1" >&2; }
plan()  { step PLAN "$1"; }
have()  { command -v "$1" >/dev/null 2>&1; }

# --- каталоги --------------------------------------------------------------

BIN_DIR=$PREFIX/bin
APPS_DIR=$PREFIX/share/applications
ICONS_DIR=$PREFIX/share/icons
BACKUP_ROOT=$HOME/.vibe-shell/backups/install   # бэкапы всегда в ~/.vibe-shell (план §4)
BACKUP_DIR=$BACKUP_ROOT/$(date +%Y%m%d-%H%M%S) # создаётся только при первой перезаписи

# --- предварительные проверки -----------------------------------------------

if [ "$(id -u)" -eq 0 ]; then
  fail "запущено под root — установка только в домашний каталог, sudo не нужен"
  exit 1
fi
if [ ! -f "$REPO_ROOT/Cargo.toml" ] || [ ! -d "$REPO_ROOT/crates/vs-daemon" ]; then
  fail "не похоже на репозиторий vibe-shell: $REPO_ROOT"
  exit 1
fi

echo "== install.sh: сборка и установка vibe-shell (MVP §6) =================="
echo "   репозиторий: $REPO_ROOT"
echo "   префикс:     $PREFIX"
if [ "$DRY_RUN" -eq 1 ]; then
  echo "   режим:       dry-run (только план, ничего не меняется)"
fi
echo

# --- 1. зависимости ---------------------------------------------------------

DEP_FAIL=0

if have cargo; then
  ok "зависимости: cargo $(cargo --version 2>/dev/null | awk '{print $2}')"
else
  fail "зависимости: cargo не найден — sudo pacman -S rust"
  DEP_FAIL=1
fi

if have cargo && cargo tauri --help >/dev/null 2>&1; then
  ok "зависимости: cargo-tauri ($(cargo tauri --version 2>/dev/null | awk '{print $1" "$2}'))"
else
  fail "зависимости: cargo-tauri не найден — cargo install tauri-cli --locked"
  DEP_FAIL=1
fi

if have node && have npm; then
  ok "зависимости: node $(node --version 2>/dev/null), npm $(npm --version 2>/dev/null)"
else
  fail "зависимости: node+npm не найдены — sudo pacman -S nodejs npm"
  DEP_FAIL=1
fi

if have pacman; then
  if pacman -Q webkit2gtk-4.1 >/dev/null 2>&1; then
    ok "зависимости: webkit2gtk-4.1 ($(pacman -Q webkit2gtk-4.1 | awk '{print $2}'))"
  else
    fail "зависимости: пакет webkit2gtk-4.1 не установлен — sudo pacman -S webkit2gtk-4.1"
    DEP_FAIL=1
  fi
elif have pkg-config; then
  if pkg-config --exists webkit2gtk-4.1; then
    ok "зависимости: webkit2gtk-4.1 (pkg-config)"
  else
    fail "зависимости: webkit2gtk-4.1 не найден — sudo pacman -S webkit2gtk-4.1"
    DEP_FAIL=1
  fi
else
  warn "зависимости: webkit2gtk-4.1 не проверен (нет ни pacman, ни pkg-config)"
fi

if [ -d "$REPO_ROOT/apps/desktop/web/node_modules" ]; then
  ok "зависимости: web/node_modules (фронт собирает Tauri через beforeBuildCommand)"
else
  fail "зависимости: нет apps/desktop/web/node_modules — npm --prefix apps/desktop/web ci"
  DEP_FAIL=1
fi

if [ "$DEP_FAIL" -eq 1 ]; then
  echo
  echo "FAIL install: есть недостающие зависимости. Скрипт ничего не ставит сам —" >&2
  echo "установите их вручную (см. сообщения выше), например:" >&2
  echo "  sudo pacman -S webkit2gtk-4.1 nodejs npm rust" >&2
  exit 1
fi

# --- 2. сборка ----------------------------------------------------------------

run_build() {
  if [ "$DRY_RUN" -eq 1 ]; then
    plan "сборка: $* (в $REPO_ROOT)"
  else
    echo "==> $*"
    if ! "$@"; then
      fail "сборка не удалась: $* (подробности выше)"
      exit 1
    fi
  fi
}

cd -- "$REPO_ROOT"

run_build cargo build --release -p vs-daemon
run_build cargo tauri build --no-bundle

VSD_SRC=$REPO_ROOT/target/release/vsd
APP_SRC=$REPO_ROOT/target/release/vibe-shell
if [ "$DRY_RUN" -eq 0 ]; then
  for bin in "$VSD_SRC" "$APP_SRC"; do
    if [ ! -f "$bin" ]; then
      fail "сборка не дала бинарь: $bin (ожидался в target/release)"
      exit 1
    fi
  done
fi

# --- 3. установка с бэкапами ---------------------------------------------------

# Бэкап существующего файла (если есть) в ~/.vibe-shell/backups/install/<ts>/.
# В dry-run — только план. Возвращает 0, если бэкапить нечего.
backup_existing() {
  local dst=$1
  if [ ! -e "$dst" ] && [ ! -L "$dst" ]; then
    return 0
  fi
  if [ "$DRY_RUN" -eq 1 ]; then
    plan "бэкап:  $dst -> $BACKUP_ROOT/<ts>/$(basename -- "$dst")"
  else
    mkdir -p "$BACKUP_DIR"
    mv -f "$dst" "$BACKUP_DIR/$(basename -- "$dst")"
    ok "бэкап:  $dst -> $BACKUP_DIR"
  fi
}

# Копия с правами 0755; перед перезаписью старый файл уходит в бэкап.
install_one() {
  local src=$1 dst=$2
  backup_existing "$dst"
  if [ "$DRY_RUN" -eq 1 ]; then
    plan "установка: $src -> $dst (0755)"
  else
    mkdir -p "$(dirname -- "$dst")"
    install -m 0755 "$src" "$dst"
    ok "установлен: $dst"
  fi
}

install_one "$VSD_SRC" "$BIN_DIR/vsd"
install_one "$APP_SRC" "$BIN_DIR/vibe-shell"

# --- 4. иконка -------------------------------------------------------------------

# TODO(icon): отдельной иконки приложения в design/ пока нет (кандидат на
# будущее — design/prototype/assets/logo.svg, но это логотип прототипа, не
# системная иконка). Как только появится design/icon.svg или
# design/icons/vibe-shell.{svg,png}, скрипт подхватит её сам и поставит
# Icon=vibe-shell; до тех пор — системная utilities-terminal.
ICON_SRC=""
for cand in design/icon.svg design/icon.png design/icons/vibe-shell.svg design/icons/vibe-shell.png; do
  if [ -f "$REPO_ROOT/$cand" ]; then
    ICON_SRC=$REPO_ROOT/$cand
    break
  fi
done
if [ -n "$ICON_SRC" ]; then
  ICON_NAME=vibe-shell
else
  ICON_NAME=utilities-terminal
fi

desktop_entry() {
  cat <<EOF
[Desktop Entry]
Type=Application
Name=vibe-shell
Comment=Терминальные сессии Vibe и расход токенов
Exec=vibe-shell
Terminal=false
Categories=Utility;TerminalEmulator;
EOF
  if [ "$ICON_NAME" = "utilities-terminal" ]; then
    printf '# TODO(icon): отдельной иконки в design/ ещё нет — временный fallback.\n'
  fi
  printf 'Icon=%s\n' "$ICON_NAME"
}

if [ -n "$ICON_SRC" ]; then
  case "$ICON_SRC" in
    *.svg) icon_subdir=scalable/apps ;;
    *)     icon_subdir=512x512/apps ;;
  esac
  install_one "$ICON_SRC" "$ICONS_DIR/hicolor/$icon_subdir/vibe-shell$(basename -- "$ICON_SRC" | sed 's/^[^.]*//')"
fi

DESKTOP_DST=$APPS_DIR/vibe-shell.desktop
backup_existing "$DESKTOP_DST"
if [ "$DRY_RUN" -eq 1 ]; then
  plan "установка: генерация $DESKTOP_DST:"
  desktop_entry | sed 's/^/       | /'
else
  mkdir -p "$APPS_DIR"
  tmp_desktop=$(mktemp "$APPS_DIR/.vibe-shell.desktop.XXXXXX")
  desktop_entry >"$tmp_desktop"
  mv -f "$tmp_desktop" "$DESKTOP_DST"
  ok "установлен: $DESKTOP_DST"
fi

if have update-desktop-database; then
  if [ "$DRY_RUN" -eq 1 ]; then
    plan "обновление кэша меню: update-desktop-database $APPS_DIR"
  else
    update-desktop-database "$APPS_DIR"
    ok "кэш меню обновлён (update-desktop-database $APPS_DIR)"
  fi
fi

# --- 5. как запустить -------------------------------------------------------------

echo
if [ "$DRY_RUN" -eq 1 ]; then
  echo "OK install (dry-run): план напечатан, ничего не изменено"
else
  echo "OK install: vibe-shell и vsd установлены в $BIN_DIR"
fi
echo
echo "Как запустить:"
echo "  vibe-shell          — приложение ($BIN_DIR должно быть в PATH)"
echo "  Демон vsd поднимется сам через сокет /run/user/$(id -u)/vibe-shell/."

case ":$PATH:" in
  *":$BIN_DIR:"*) ;;
  *)
    warn "$BIN_DIR не в PATH — добавьте: export PATH=\"$BIN_DIR:\$PATH\""
    ;;
esac

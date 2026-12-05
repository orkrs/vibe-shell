# vibe-shell

Десктопная оболочка вокруг Vibe CLI для Linux: терминальные сессии `vibe` в PTY,
дерево сессий по проектам, вкладки, живые статусы и учёт токенов.

## Быстрый старт

Требуется: Linux, системные зависимости Tauri 2 (`webkit2gtk-4.1` и пр., см.
tauri.app/start prerequisites), Rust (`rust-toolchain.toml`, канал 1.100.0),
`cargo-tauri`, Node.js с npm, установленный `vibe` CLI в PATH и `~/.vibe`.

Три команды из свежего клона:

```bash
git clone https://github.com/orkrs/vibe-shell.git && cd vibe-shell
cd apps/desktop/web && npm ci && cd ../..   # зависимости фронта
cargo tauri dev                            # dev-режим: окно приложения
```

Альтернатива — установка как обычное приложение: `./scripts/install.sh`
(см. раздел «Установка»), сначала `./scripts/install.sh --help`.

## Хоткеи

Mod = Ctrl.

| Хоткей | Действие |
|---|---|
| Mod+K | Быстрый переключатель сессий |
| Mod+Tab / Mod+Shift+Tab | Следующая / предыдущая вкладка |
| Mod+W | Закрыть текущую панель — сессия продолжает жить в демоне |
| Mod+F | Поиск по сессиям (сайдбар) |
| Ctrl+Shift+C | Копировать выделение в терминале |
| Ctrl+Shift+V | Вставить в терминал |

Примечание: Ctrl+C без Shift при выделении тоже копирует, а без выделения
проходит в TUI как SIGINT — перехватывать его оболочка не имеет права.

## Профили экономии токенов

В репозитории лежит пак `packs/default/` — три профиля агентов и сниппет
конфига:

- `orchestrator` — планирует и делегирует, сам код не пишет;
- `scout` — дешёвая модель, только чтение и поиск, возвращает сжатую сводку;
- `coder` — сильная модель, правит код и гоняет тесты;
- сниппет конфига выключает ненужные инструменты через `disabled_tools`
  (на Linux — семейство `powershell*`) и снижает `tools.bash.max_output_bytes`
  до 8000 — единственный лимит вывода, который реально работает.

Идея: шумный вывод уходит в контексты субагентов, оркестратор получает
только выжимки. Целевая экономия — минус 30–50% токенов на типовых задачах.

Установка — пока руками, по инструкции в [`packs/default/README.md`](packs/default/README.md).
Важно: `active_model` в агентах пака намеренно закомментирован — перед
использованием подставь свои алиасы моделей из `~/.vibe/config.toml`.
Через UI приложения установка появится скоро.

Как замерить эффект: прогнать несколько одинаковых задач до и после
установки пака и сравнить токены и стоимость:

```bash
vibe -p --output json       # печатает usage/cost в конце хода
```

Качество результата сверяй вручную: экономия не должна ломать задачи.

## Установка как приложение

`scripts/install.sh` — release-сборка и установка под Linux без sudo
(разрабатывалось на CachyOS/Arch):

1. проверяет зависимости: cargo, cargo-tauri, node+npm, `webkit2gtk-4.1`
   (сам ничего не ставит — при нехватке печатает команды pacman);
2. собирает `vsd` и приложение (`cargo tauri build --no-bundle`);
3. ставит `vsd` и `vibe-shell` в `$PREFIX/bin` (по умолчанию `~/.local/bin`),
   существующие файлы бэкапятся в `~/.vibe-shell/backups/install/<timestamp>/`;
4. пишет `.desktop`-файл в `$PREFIX/share/applications`.

Демон `vsd` поднимается сам через сокет в `/run/user/<uid>/vibe-shell/`.
Перед запуском нужны зависимости фронта: `npm --prefix apps/desktop/web ci`.

```bash
./scripts/install.sh --help     # справка
./scripts/install.sh --dry-run  # только напечатать план, ничего не менять
./scripts/install.sh            # установка в ~/.local
```

## Разработка

Гейты перед пушем:

```bash
cargo test --workspace          # тесты Rust
cargo clippy --workspace -- -D warnings
cd apps/desktop/web && npm test # тесты фронта (vitest)
```

Полный гейт M0 со всеми проверками: `./scripts/m0-check.sh`.

Структура репозитория:

```
crates/
  vs-model      — единственный источник типов (контракт v1)
  vs-store      — чтение ~/.vibe/logs/session/** (только read-only)
  vs-termstate  — состояние терминала, кадры
  vs-pty        — владение PTY
  vs-ipc        — протокол кадров по unix-сокету
  vs-daemon     — демон vsd: единственный владелец PTY
  vs-rpc        — RPC поверх ipc
  vs-core       — AppCore: доска сессий, вкладки, state.json
apps/desktop/
  src-tauri     — vs-app: приложение Tauri 2
  web           — фронт (Vite + TypeScript, xterm.js)
docs/           — планы и проверенные факты
packs/          — паки профилей экономии (packs/default)
scripts/        — гейты и install.sh
```

## Ссылки

- [`docs/14-mvp-plan.md`](docs/14-mvp-plan.md) — план MVP
- [`docs/08-verified-facts.md`](docs/08-verified-facts.md) — проверенные факты о внутренностях Vibe
- [`LICENSE`](LICENSE) — MIT

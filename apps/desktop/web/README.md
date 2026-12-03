# `apps/desktop/web` — фронт vibe-shell v0.1

Роли: **WEB-TERM** (`src/terminal/`, `src/ipc.ts`) и **WEB-SHELL** (`src/shell/`);
`src/contracts.ts` — зеркало `crates/vs-model` (владелец ARCH).
Стек по плану §3.3: Vite + TypeScript + `@xterm/xterm` 6.0.0 + `addon-fit` 0.11.0 +
`addon-serialize` 0.14.0. **UI-фреймворка нет** — дерево на 110 строк рисуется прямым DOM.

## Команды

| Команда | Что делает |
|---|---|
| `npm install` | зависимости (lock-файл в репозитории) |
| `npm run dev` | dev-сервер; бэкенд — Tauri, если приложение открыто в webview |
| `npm run dev:mock` | **UI без Tauri и без `~/.vibe`**: транспорт на фикстуре 110 сессий (`--mode mock`, `.env.mock`) |
| `npm run build` | `check:contracts` → `tsc --noEmit` → `vite build` |
| `npm run check:contracts` | гейт «`contracts.ts` ↔ `vs-model` ↔ golden» (`scripts/check-contracts.mjs`) |
| `npm run test:shell` | дерево на 110 сессиях (счётчики, И2, рендер < 100 мс) + дымовой запуск каркаса в mock |
| `npm run test:terminal` | склейка чанков, порог ack 192 KiB, дебаунс resize, mock-IPC |
| `npm run test:contracts` | golden/фикстура против `contracts.ts` |
| `npm run fixtures:gen` | пересобрать `tests/fixtures/snapshot-110.json` (детерминированно) |

## Раскладка

```
src/contracts.ts      зеркало DTO vs-model v1 + рантайм-валидатор формы (CONTRACT_SHAPE)
src/ipc.ts            единственная точка вызова Rust: команды §4.9, Channel, mock-выбор
src/mock/ipc-mock.ts  mock-транспорт на фикстуре (dev:mock, тесты)
src/terminal/stream.ts  PaneStream + AckMeter (порядок по seq, ack каждые 192 KiB)
src/terminal/resize.ts  ResizeScheduler (ведущее ребро сразу, дальше ≤ 60 Гц)
src/terminal/view.ts    TerminalView: mount, fit, ввод → pane_write, поток → xterm, paste, focus
src/terminal/xterm.ts   единственное место импорта @xterm/*
src/shell/tree.ts       дерево «папка → сессии» (И2: дети вне дерева)
src/shell/app.ts        каркас окна: дерево + панели + строка режима
scripts/check-contracts.mjs     гейт контракта (запускается в build)
scripts/gen-snapshot-fixture.mjs генератор фикстуры 110 сессий
tests/fixtures/snapshot-110.json 110 сессий / 10 корней / 4 папки / 9 работающих
tests/app.smoke.test.ts   каркас окна без Tauri (mock)
```

## Границы задач

В этом каталоге **нет** и не должно быть до своих задач:

* `src/terminal/restore.ts` — восстановление экрана по `pane_snapshot` (**T32**);
* `src/shell/tabs.ts`, `src/shell/layout.ts` — таб-стрип, сплиты, дивайдеры (**T33**);
* `src/shell/filters.ts` — поиск/фильтры/пины (**T34**);
* `src/shell/statusbar.ts` — статусбар (**T35**); в каркасе есть только строка режима
  («tauri»/«mock»), здоровья и последней ошибки.

`shell/` не импортирует `@xterm/*` (правило §3.1): xterm поднимается только в
`terminal/xterm.ts` и передаётся в `TerminalView` как `TerminalLike`.

## Mock-режим

`npm run dev:mock` поднимает UI на `tests/fixtures/snapshot-110.json`:

* дерево — 4 папки, 10 корневых сессий, у первой папки 48 вложений;
* клик по сессии печатает баннер `vibe --resume <id>` (argv из SP-3) и эхит ввод;
* баннер предупреждает, что это не PTY: интерактивный TUI в mock недоступен.

Фикстура детерминирована (`sha256`-id, фиксированное время), форма сверяется с
golden-снимком T03 при генерации и с `contracts.ts` — в `npm run build`.

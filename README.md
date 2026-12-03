# vibe-shell

Десктопная оболочка для **Mistral Vibe CLI**: внутри окна работает настоящий TUI `vibe`
(PTY + xterm.js), а вокруг — то, чего терминалу не хватает: доска сессий по проектам,
живые статусы панелей, управление демоном. Подробнее — [`SPEC.md`](SPEC.md).

Позиционирование: **Linux-first + TUI-first + безопасность управления пакетами**
(официальный Vibe Desktop вышел на macOS/Windows; на Linux — только мы).

## Быстрый старт

Требуется: Rust (канал зафиксирован в `rust-toolchain.toml`), Node.js 26+, системные
зависимости Tauri 2 для Linux (`webkit2gtk` и пр., см. tauri.app/start prerequisites).

```bash
# 1. зависимости фронта
cd apps/desktop/web && npm ci && cd ../../..

# 2. бэкенд: демон + приложение (соберутся в /target)
cargo build --workspace

# 3. фронт в mock-режиме (без ~/.vibe, на фикстуре 110 сессий)
cd apps/desktop/web && npm run dev:mock

# 4. десктопное приложение (нужен Vibe CLI в PATH и ~/.vibe)
cargo run -p vs-app
```

## Архитектура

```
web (Vite+TS, xterm.js)  ←Tauri commands/events + Channel──►  vs-app (Tauri 2)
                                                                  │
                                                             vs-core (AppCore: доска, вкладки, state.json)
                                                                  │
                                              unix-сокет + токен  │  кадры vs-ipc
                                              ◄──────────────────►│
                                                              vs-daemon (vsd): единственный владелец PTY
                                                                  │
                                                           vs-pty → настоящий `vibe --resume <id>`
                              чтение read-only
                    vs-store ◄──────────── ~/.vibe/logs/session/**
```

Пакеты: `crates/vs-{model,store,termstate,pty,ipc,daemon,rpc,core}` + `apps/desktop/src-tauri`.
`vs-model` — единственный источник типов (контракт v1, golden-тест); `vs-store` читает
`~/.vibe` **только на чтение** (гейт `scripts/check-vibe-untouched.sh` это доказывает).

## Документация

- [`SPEC.md`](SPEC.md) — цель, объём, требования FR-1..FR-8, не-цели
- [`docs/03`](docs/03-architecture.md) — три плоскости, PTY-стек, машина состояний
- [`docs/09`](docs/09-engineering-plan.md) — инженерный план M0–M4 (T01–T56)
- [`docs/10`](docs/10-m0-status.md) — статус M0, проверенный на живой машине
- [`docs/11`](docs/11-design-plan.md) / [`docs/12`](docs/12-design-review.md) — дизайн-система и ревью макета
- [`docs/13`](docs/13-ceo-cto-total-review.md) — тотальное ревью CEO/CTO + план правок и апгрейдов
- [`design/prototype/`](design/prototype/) — эталонный макет (10 экранов)
- [`decisions/`](decisions/) — ADR

## Гейты (обязательны перед push)

```bash
./scripts/m0-check.sh                 # полный гейт M0: fmt, clippy -D warnings, test, фикстуры, contracts, ~/.vibe untouched
cd apps/desktop/web && npm test && npm run typecheck && npm run check:contracts
```

В CI (`.github/workflows/ci.yml`) прогоняются те же проверки автоматически.
Pre-commit hook (`.githooks/pre-commit`) — быстрое подмножество.

## Безопасность

Нет tauri-плагинов `shell`/`fs`/`process`/`http` (ADR-0003), CSP без внешних origin,
`#![forbid(unsafe_code)]` в моделях, сокет демона 0600 + токен, запись в `~/.vibe` запрещена
и проверяется гейтом. Подробнее — `docs/08-verified-facts.md`, `decisions/`.

## Лицензия

[MIT](LICENSE)

# Контракты: журнал изменений

Правило: любая правка публичного API крейтов из `docs/09-engineering-plan.md §4` фиксируется здесь, затем бампается `CONTRACT_VERSION` в `vs-model`.

## v1 (2026-12-02) — реализация M0

| Крейт | Дельта | Причина | Кто |
|---|---|---|---|
| `vs-model` | `+ PaneIdParseError` (тип ошибки для `FromStr` у `PaneId`) | контракт §4.1 требует `FromStr`, но не задаёт тип ошибки | MODEL |
| `vs-pty` | `portable-pty` **не используется**: спавн через `nix::pty::openpty` + `std::process::Command`; `+ PtyConfig::{for_program, from_spec}`, `+ inherited_env/inherited_ui_env`, `+ reader::{PtyReader, spawn_reader, DEFAULT_CHUNK}`, `+ DEFAULT_TERM/COLORTERM`, `+ TermSize::DEFAULT`; `Detach::SystemdScope → NotSupported` до SP-2 | `portable-pty 0.9` в `pre_exec` всегда вызывает `setsid()`, из-за чего `Detach::None` невыразим | PTY |
| `vs-ipc` | `+ vs-termstate` в зависимостях (ребро `vs-ipc → vs-termstate`); `Response::Snapshot` несёт `vs_termstate::Snapshot`; на провод — DTO в `wire` (ansi в base64); ответ на `Request::Write` = кадр `Ack`; pid-файл = `<socket>.pid`; `key 0` зарезервирован под control-кадры; `+ tokio` (только каналы) | без ребра сигнатура `Snapshot` невыразима; opcodes из §4.5 не менялись, поэтому ответ на Write зафиксирован как `Ack` | IPC |
| `vs-termstate` | `+ OscScanner/OscEvent`, `+ parse_osc7501_report/Osc7501Report` (msg как base64), `+ TITLE_GRACE_MS`, `+ ProgramStatus::session_status()`, `+ TerminalState::{status_queries, dropped_osc}`, serde на `Snapshot`; `thiserror` убран (в публичном API §4.3 ошибок нет) | `msg=<base64>` контрактом не описан; serde нужен для кадра снапшота | TERM |
| `vs-store` | `+ VibeStore::{vibe_home, session_root}`; `FileEntry` несёт `session_dir` и `closed_subagents` (serde skip) | `build_board(&RawBoard)` не может заполнить `Subagent::session_dir`/`agent_name` без них | STORE |

### Семантика, зафиксированная по фактам (не дельта API, но обязательна)

- `done` в OSC 7501 → `SessionStatus::Idle` (состояния `Done` в модели нет; сырое значение остаётся в `TermSignal::ProgramStatus`); `error` → `Failed{"state=error"}`.
- Заголовок `? Vibe` → `Blocked(Permission)` с `StatusSource::WindowTitle` (маркер «эвристика» обязателен в UI).
- `blocked` без известного `kind=` → `None` (не выдумываем).
- `SubagentState`: `tombstone` → `Closed`, `running` → `Running`, `failed` → `Failed`, `idle` без tombstone → `Unknown`.
- `LeaseConflict` определяется по `data.harnessCode == "session_busy"` и `data.details.process_id`.

### v1.1 — уточнения после реализации vs-core

| Место | Дельта | Причина |
|---|---|---|
| §3.4 (граф) | добавлены рёбра `vs-core → vs-termstate`, `vs-core → vs-pty`, `tokio (только sync)` у CORE | следуют из сигнатур §4.8: `pane_snapshot -> vs_termstate::Snapshot`, `AppEvent::PaneExit { exit: ExitInfo }`, `events() -> broadcast::Receiver` |
| §4.8 | `OpenResult::session_id` для `New`/`Continue` = пустая строка, пока не появился каталог `unified/<id>`; привязка панели — по лизу | вымышленный id ломает DoD-2 («клик открывает именно эту сессию»); фактами семантика не задана |
| §7 T38 | переформулировать: вложение открывается **только как read-only представление**; терминальная панель — только для родителя | SP-3: `A subagent Session cannot be resumed independently`; в коде `open_session(Resume{child-*})` → `Problem{SpawnFailed, detail:"subagent_resume_forbidden"}` |
| фикстуры | `process_id` в `active/*.lock.json` обезличен константой `999999` (`FIXTURE_DEAD_PID`) | в harvest попадали реальные живые pid машины, lease-тесты флапали от чужого рантайма |

### v1.2 — фронтенд и владение

| Место | Дельта |
|---|---|
| §3.3 | `@tauri-apps/api` 2.13.0, `vite` 8.4.1, `vitest` 5.1.2, `happy-dom` 21.0.4, `typescript` 5.9.3, `@xterm/addon-fit` 0.11.0, `@xterm/addon-serialize` 0.14.0 (из `apps/desktop/web/package-lock.json`); `@xterm/xterm` 6.0.0 |
| §3.1 | `apps/desktop/web/src/contracts.ts` — владелец WEB-TERM; `scripts/check-contracts.mjs` — гейт ARCH |
| §4.9 | канал терминала: `{seq, bytes}` для данных, `{exit}` для выхода, `Problem` для ошибок; команды — `rename_all = "camelCase"`; `pane_write` принимает массив чисел |
| `vs-core` | добавлены рёбра `→ vs-termstate`, `→ vs-pty`; `tokio::sync` только для каналов |

### v1.3 — живой запуск окна (найдено на проверке, не в тестах)

| Место | Дельта | Причина |
|---|---|---|
| `apps/desktop/src-tauri/tauri.conf.json` | `devUrl` = `http://127.0.0.1:5199` (было `:5173`) | Vite слушает 5199 (`vite.config.ts: server.port`) → окно в dev-режиме показывало «Could not connect to localhost» |
| `apps/desktop/src-tauri/src/config.rs` | `daemon_bin` по умолчанию: env → `vsd` рядом с бинарём оболочки → `PATH` (было `None`) | приложение стартовало с `DaemonDown: «демон vsd не сконфигурирован»`, хотя демон лежал рядом |
| `apps/desktop/src-tauri/src/commands.rs` | все 16 команд: `#[tauri::command(rename_all = "camelCase")]`; контрактные тесты ждут `camelCase` | JS шлёт `sessionId`/`tabId`; без явного `rename_all` поведение совпадало, но контракт не был зафиксирован |

# 02. Внутренности Mistral Vibe 3.2.0

Всё проверено на локальной установке `/home/besyak/.local/share/uv/tools/mistral-vibe` (3.2.0) и живом сервере. Пометки: `[п]` — проверено мной, `[с]` — из отчёта скаута по исходникам.

---

## 1. Три бинаря и кто с кем говорит

```
vibe            Rust TUI-клиент (ratatui 0.30 + crossterm 0.29); python-лаунчер делает execvpe
vibe-app-server JSON-RPC 2.0 по stdio, newline-delimited  ← документирован
vibe-acp        ACP-агент для редакторов (Zed, JetBrains, Xcode, avante.nvim)
```

`[п]` `vibe --help`, `vibe config --help` (единственная подкоманда `schema`), `vibe mcp --help` (`add`, `remove`). Команд `vibe plugin` / `vibe skill` **нет** — управление только через RPC или файлы.

`[п]` Процессная модель: `vibe --yolo` (pid 197551) → `vibe-app-server` (pid 197559), один сервер на клиента. Путь подставляется через env `VIBE_APP_SERVER_BIN` (wheel) или `VIBE_APP_SERVER_CMD` + `VIBE_APP_SERVER_CWD` (source checkout) — `vibe/cli/launcher.py:139-152`.

---

## 2. Протокол app-server

`[п]` Живой обмен:

```
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"probe","version":"0.1.0"}}}
← {"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"vibe-app-server","version":"3.2.0"},
                                    "processId":217412,"platformCredentials":false}}
→ {"method":"session/list"} (в том же потоке, сразу)
← {"error":{"code":"not_initialized","message":"initialize must be the first request"}}
```

Практические следствия:

1. Транспорт — один компактный JSON на строку (`transport.py:43` `StdioJsonRpcTransport`, outbox 256, backpressure).
2. Param-валидация — pydantic; ошибка приходит как `invalid_params` с `issues[].path` (например `["clientInfo"]`).
3. `initialize` привязан к каналу: нельзя послать пачку запросов вперёд, нужно дождаться ответа.
4. Есть `--multiplex`: несколько изолированных каналов в одном процессе, фрейм `{channelId, message}`; `null` закрывает канал.

`[с]` Документация: `docs/reference/app-server-protocol.md` — handshake `initialize → initialized → session/start`, `SERVER_METHODS` в `protocol.py:122` (~190–240 методов), монотонный `eventId` + watermark, gap-recovery через `session/read`. Клиентские capability: `session_spawn`, `session_states`, `child_session_events`, `client_tools`, `idle_session_release`. `TransportKind = Literal["in_process","stdio"]` — HTTP нет.

### 2.1. Методы по назначению `[п]`

| Назначение | Методы |
|---|---|
| Сессии | `session/list`, `session/read`, `session/view`, `session/new`, `session/start`, `session/resume`, `session/continue`, `session/fork`, `session/rename`, `session/set_title`, `session/archive`, `session/pin`, `session/move`, `session/delete`, `session/rewind`, `session/snapshot`, `session/close`, `session/spawn` |
| Состояние | `session/states/subscribe`, `session/states/changed`, `session/ready/read`, `session/ready/wait`, `session/lease/subscribe`, `session/lease/updated`, `session/lease/ended`, `session/released`, `events/read` |
| Ходы | `session/turn/enqueue`, `session/turn/queue/read`, `...queue/remove`, `...queue/replace`, `...queue/resume`, `...queue/steer`, `session/turns/list`, `session/prompt`, `session/stop`, `app_server/session/turn/interrupt`, `app_server/session/turn/start`, `session/retrying` |
| Субагенты | `session/subagents/read`, `session/subagents/wait`, `session/subagents/interrupt`, `agents/list`, `agents/list_configs`, `agents/install`, `agents/uninstall` |
| Плагины | `plugins/read`, `plugins/local/list`, `plugins/local/details`, `plugin/info`, `plugin/reload`, `plugin_catalog/read` |
| Скиллы | `skills/list`, `skills/catalog`, `skills/installed`, `skills/detail`, `skills/import`, `skills/updates`, `skills/versions`, `skills/remove`, `skills/local/list|read|write|delete` |
| MCP | `mcp/read`, `mcp/add`, `mcp/toggle`, `mcp/login`, `mcp/logout`, `mcp/refresh`, `mcp_catalog/read|add|remove|toggle|login|logout|refresh` |
| Конфиг | `config/schema`, `config/read`, `config/effective/read`, `config/fields/read`, `config/write`, `config/reload`, `config/subscribe`, `config/model/write`, `config/proxy/read|write`, `config/telemetry/read|update` |
| Хуки | `hooks/list`, `hooks/save`, `hooks/delete` |
| Проекты/ревью | `projects/list|create|link|remove|rename`, `review/state|hunks|approve|revert|baseline`, `artifacts/list|subscribe|sync`, `goal/*`, `loops/*`, `billing/budget`, `billing/subscription`, `runtime/read`, `identity/read`, `diagnostics/logs/read` |

### 2.2. Что считать стабильным

**Безопасно опираться `[с]`:** `initialize`/`initialized` + список методов; `session/list|read|history/*|turns/list`; `config/schema|read|effective/read`; `turn/interrupt`, `session/turn/enqueue`, `session/states/subscribe`; `plugins/local/*`, `skills/local/*`, `mcp/toggle`; CLI `--help`, `--output json|streaming`, `export.json`.

**Рискованно `[с]`:** `session/subagents/*` (помечены экспериментальными), `_agent_socket` (`protocol_version=2`, «может измениться»), `vibe run-server`, запись `config.toml` (теряются комментарии), правка `journal/*.jsonl` и `meta.json`, параллельное открытие чужой сессии (лиз).

---

## 3. Headless-режим — второй надёжный канал `[п]`

Из `vibe --help`:

```
-p/--prompt, --prompt-file PATH, --output text|json|streaming, --output-dir DIR,
--max-turns, --max-price, --max-tokens, --time-limit SECONDS,
--system-prompt-file PATH, --agent NAME, --approval-policy NAME, --model ALIAS,
--thinking LEVEL, --enabled-tools/--disabled-tools, --auto-approve/--yolo,
--smart-approve, --trust, --worktree [NAME], --add-dir, --workdir,
-c/--continue, --resume [ID], --setup, --check-upgrade
```

`--output-dir` пишет `export.json`: версия, эффективный конфиг, usage, cost, steps, `stop_reason`, `outcome`, warnings + копию журнала сессии. `json` — всё в конце, `streaming` — NDJSON на сообщение. `--time-limit` истекает с кодом 3.

Для оболочки это канал «фоновые задачи с бюджетом»: не нужен ни TUI, ни парсинг.

---

## 4. Хранилище сессий `[п]`

```
~/.vibe/logs/session/
  unified/<session-id>/  meta.json, listing-summary.json, CURRENT,
                         journal/NNNN.jsonl, chunks/, generations/,
                         tool-results/, history-index/, subagents-closed.jsonl,
                         context-breakdown.json, scheduled-loops.json
  active/<id>.lock.json  {acquired_at, lease_version, process_id, session_id}
  continue-pointers/     указатели для -c (по папке)
  plugins/               снапшоты плагинов на сессию
```

`listing-summary.json` — готовая карточка для доски сессий:

```json
{"summary_version":1,"entry":{
  "session":{"id":"...","rootSessionId":"...","parentSessionId":null,
             "title":null,"titleSource":"auto","preview":"...",
             "status":{"type":"failed","message":"Invalid API key"},
             "tokenUsage":{"inputTokens":9645,"outputTokens":22,"totalTokens":9667},
             "contextUsage":{...}},
  "metadata":{"cwd":"/home/besyak","active_model":"mistral-large-4-0",
              "agent_name":"accept-edits","reasoning_effort":"medium"},
  "identity":{"kind":"root","depth":0,"parent_session_id":null}}}
```

`meta.json` дополнительно: `child_sessions`, `worktrees`, `context_tokens`, `archived_at`, `pinned_at`, `seen_at/unseen_at`, `spawned_by_session_id`, `earlier_session_ids`, `store_format`-версия в `CURRENT`.

`journal/*.jsonl` — **хеш-цепочка** (`record_sha256`, `previous_record_sha256`, `sequence`), формат `mistral.vibe.unified-session-store/v1` (minor 10) `[с]`. Писать нельзя, читать — через RPC `session/history/list|get`, `session/log/read`.

---

## 5. Субагенты `[с]`

- Лимиты: `SubagentLimits(max_depth=1, max_children=32, max_concurrent_turns=32)`; конфиг `max_subagents`/`max_concurrent_subagents` (default 32, спавн сверх лимита закрывает самого долго ждущего); вложенности нет.
- Спавн — **только моделью** через `agents.spawn` + `config_name`. Пользователь выбрать субагента не может (документированное поведение, не баг).
- Наблюдаемость: `session/subagents/read|wait|interrupt` (экспериментальные) → `sessionId, parentSessionId, rootSessionId, name, agentType, spawnCallId, status, sessionDir, model, usage, costUsd, steps`.
- В файлах: дочерняя сессия — каталог `child-<hex>/` **без** `meta.json`; признак — `listing-summary.json` с `depth`/`parentSessionId`; родитель ведёт `subagents-closed.jsonl`.
- `session/spawn` — это server→client запрос (нужна capability `session_spawn`), то есть клиент сам создаёт сессию.

**Следствие для UX:** «кнопка субагента» невозможна; возможны (а) дерево как наблюдение, (б) «запустить параллельную сессию с профилем из `~/.vibe/agents/*.toml`», (в) подсказка модели через `session/turn/enqueue`.

---

## 6. Плагины, скиллы, MCP как данные

`[с]` Пути поиска: `$VIBE_HOME/plugins`, `<project>/.vibe/plugins`, `.vibe/skills`, `.agents/skills`, `~/.vibe/skills`, `~/.agents/skills`, `skill_paths`; плюс `plugin-data/`, `remote-plugins/`, `skills-registry-cache/`. Скиллы: **строго один уровень**, порядок «первый матч побеждает» (skill_paths → project → global).

`[с]` Лимиты Agent Plugins 1.0: hooks 65 536 байт / 128 штук; knowledge 100 папок (entrypoint 256 KiB); agents 128 × 64 KiB TOML; volumes ≤8; `opens` ≤16; `name` 1–64 по `^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$` без `--` и `..`; `description` скилла ≤1024; `instructions` агента ≤65 536; зарезервированы namespace'ы `file_system, process, self, skill, subagent, vibe`.

`[с]` Коллизии: приоритет project > user > builtin, но при совпадении namespace **оба** плагина получают `collides` и **ни один не грузится**. Статусы `loaded / disabled / collides`; диагностика в `plugins/local/list` (`issues[]`, `warnings[]`, `locked`, `required`, `collidesWith`).

`[п]` `config.toml` при программной записи **теряет все комментарии** (проверено на `VIBE_HOME=/tmp/vh vibe mcp add ...`): запись — ре-сериализация модели, не патч.

---

## 7. TUI: как он сообщает состояние `[с]`

- **OSC 7501 «Program Status Protocol»**: `ESC ] 7501;state=working:app=vibe:msg=<base64> ESC \`, состояния `idle | working | done | error | blocked:kind=permission | blocked:kind=question` (`vibe/cli-rust/src/program_status.rs:111-141`). Проверка поддержки — запрос `ESC ] 7501;? ESC \`, таймаут 500 мс, ответ должен прийти раньше DA1. Спека: `superlogical.com/rex/docs/build/program-status`.
- **Заголовок окна**: `SetTitle("Vibe")`, динамика `">> Vibe"` (working), `"? Vibe"` (blocked), `"Vibe - Action Required"` (`terminal_notifier.rs:213-232`), включается `experimental_enable_tab_status` — `[п]` в конфиге уже `true`.
- **Обязательно обслуживать**: alternate screen, bracketed paste, focus events, keyboard enhancement, OSC 11 (`ESC ]11;? BEL`) и OSC 4 для темы, XTVERSION `ESC [> q`, OSC 8 гиперссылки. При не-tty stdout TUI делает `exit(1)`.
- **Фолбэк** — правила из `agent-of-empires/src/tmux/detect/manifests/vibe.toml`: `↑↓ navigate` / `enter select` / `esc reject` → waiting; `"⚠"+"command"` → waiting; `"› 1."` → waiting; брайлевский спиннер `[\x{2800}-\x{28FF}]` → running.

---

## 8. Что из этого — контракт для оболочки

| Использовать | Не использовать |
|---|---|
| `session/*`, `plugins/local/*`, `skills/local/*`, `mcp/toggle`, `config/schema|read|effective/read` | правку `journal/*.jsonl`, `meta.json`, `chunks/`, `history-index/` |
| `initialize` + версия протокола из ответа | предположение о порядке методов без handshake |
| `listing-summary.json` как fallback | парсинг транскрипта `*.md` |
| `--output streaming` + `export.json` | чтение stdout TUI как данных |
| OSC 7501 → 133 → заголовок → regex | детект состояния по «похоже на промпт» |

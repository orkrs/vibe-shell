# Десктопная оболочка для Mistral Vibe: архитектура, поверхности, риски

**Дата:** 2026-12-02
**Объект:** Tauri-оболочка вокруг Mistral Vibe CLI 3.2.0 (главная область — настоящий TUI, вокруг — сессии, субагенты, установка плагинов/скиллов/MCP)
**Метод:** 4 скаута (3 отчитались, 1 упал — добор сделан вручную) + прямые проверки в `/home/besyak` и на живом `vibe-app-server`
**Оговорки:** факты с пометкой `[скаут]` получены отчётами субагентов, я их не перепроверял построчно; проверенное мной помечено `[проверено]`.

---

## 0. КРИТИЧЕСКАЯ НОВОСТЬ, которая меняет постановку задачи

`[проверено]` По README `lecomputeur/vibez` (независимый десктоп-клиент Vibe):

> «On 17 November 2026 Mistral released **Vibe Desktop** for macOS and Windows: Work, local folders and coding in one official app… VibeZ was always a stand-in for that app, so VibeZ is now winding down.»

- **Windows и macOS: официальное приложение уже есть, VibeZ там больше не развивается.**
- **Linux: официального приложения нет** («Mistral says Linux support is coming soon»), VibeZ 4.0.1 продолжает жить как поддерживаемый Linux-клиент.
- `vibez`: 15★, 2 форка, MIT, Python, репозиторий 268 МБ, push 2026-11-26.

**Что это значит для проекта.** Ниша «ещё один десктоп-клиент Vibe» на Windows/macOS занята вендором, и конкурировать там бессмысленно: официальное приложение бесплатное, интегрировано с аккаунтом и обновляется вместе с CLI. Реальные незанятые позиции:

1. **Linux-first** (там официального клиента нет и он «скоро», то есть месяцы).
2. **TUI-first**: у официального клиента свой чат-интерфейс; ты предлагаешь, чтобы главной областью оставался **оригинальный ratatui-TUI** — это принципиально другой продукт («настоящий CLI, но с нормальным управлением»), и его вендор не сделает по определению.
3. **Управление пакетами и безопасностью**: каталог плагинов/скиллов/MCP с валидацией и экраном «что это исполнит» — этого нет ни у кого (публичного реестра Agent Plugins не существует, см. §6).

---

## 1. Поверхности Vibe: что уже есть и на что можно опираться

### 1.1. Главное: `vibe-app-server` — документированный JSON-RPC

`[проверено]` В пакете 3.2.0 лежат три бинаря:

```
vibe            — Rust TUI-клиент (vibe/cli/launcher.py → _bin/vibe-rs, ratatui + crossterm)
vibe-app-server — JSON-RPC 2.0 по stdio (vibe.app_server.stdio:main)
vibe-acp        — ACP-агент для редакторов (Zed, JetBrains, Xcode, avante.nvim)
```

`[проверено]` Живой обмен с сервером:

```
→ {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"probe","version":"0.1.0"}}}
← {"jsonrpc":"2.0","id":1,"result":{"serverInfo":{"name":"vibe-app-server","version":"3.2.0"},"processId":217412,"platformCredentials":false}}
→ session/list → ← {"error":{"code":"not_initialized","message":"initialize must be the first request"}}
```

Два практических вывода: (1) сервер говорит на newline-delimited JSON-RPC и валидирует params через pydantic (`invalid_params` с путями); (2) `initialize` привязан к каналу — второй запрос в том же потоке получил `not_initialized`, то есть клиент должен инициализировать канал и ждать ответа перед следующим вызовом.

`[скаут]` `docs/reference/app-server-protocol.md` — официальная документация протокола: handshake `initialize → initialized → session/start`, ~190 методов (`SERVER_METHODS` в `protocol.py:122`), монотонный `eventId` + watermark и gap-recovery через `session/read`, клиентские capability: `session_spawn`, `session_states`, `child_session_events`, `client_tools`, `idle_session_release`. Транспорт: `TransportKind = Literal["in_process","stdio"]`, HTTP нет; есть `--multiplex` — много изолированных каналов в одном процессе (фрейм `{channelId, message}`).

### 1.2. Методы, которые закрывают твои фичи

`[проверено]` 240 строковых литералов вида `x/y` в пакете; выборка по делу:

| Фича оболочки | Методы |
|---|---|
| Доска сессий | `session/list`, `session/read`, `session/new`, `session/resume`, `session/continue`, `session/fork`, `session/rename`, `session/set_title`, `session/archive`, `session/pin`, `session/move`, `session/delete`, `session/rewind`, `session/view`, `session/snapshot` |
| Живое состояние | `session/states/subscribe`, `session/states/changed`, `session/ready/read`, `session/ready/wait`, `session/lease/subscribe`, `session/released`, `events/read` |
| Ходы и очередь | `session/turn/enqueue`, `session/turn/queue/read|remove|replace|resume|steer`, `session/turns/list`, `session/prompt`, `app_server/session/turn/interrupt` |
| Субагенты | `session/subagents/read|wait|interrupt`, `agents/list_configs`, `agents/install`, `agents/uninstall` |
| Плагины | `plugins/read`, `plugins/local/list|details`, `plugin/info`, `plugin/reload`, `plugin_catalog/read` |
| Скиллы | `skills/list`, `skills/catalog`, `skills/installed`, `skills/import`, `skills/updates`, `skills/versions`, `skills/detail`, `skills/local/list|read|write|delete`, `skills/remove` |
| MCP | `mcp/read`, `mcp/add`, `mcp/toggle`, `mcp/login`, `mcp/logout`, `mcp/refresh`, `mcp_catalog/read|add|remove|toggle|login|logout|refresh` |
| Хуки и конфиг | `hooks/list`, `hooks/save`, `hooks/delete`, `config/schema`, `config/read`, `config/effective/read`, `config/fields/read`, `config/write`, `config/reload`, `config/subscribe`, `config/model/write` |
| Проекты, ревью, артефакты | `projects/list|create|link|remove|rename`, `review/state|hunks|approve|revert|baseline`, `artifacts/list|subscribe|sync`, `rewind/preview`, `goal/*`, `loops/*`, `billing/budget`, `billing/subscription` |

**Вывод:** «менеджер сессий», «панель субагентов», «менеджер плагинов/скиллов/MCP», «редактор хуков» — это **UI поверх готового API**, а не новый бэкенд. Объём работ по бэкенду падает в разы.

### 1.3. Headless-режим как второй, самый надёжный канал

`[проверено]` `vibe --help`: `-p/--prompt`, `--prompt-file`, `--output text|json|streaming`, `--max-turns`, **`--max-price`**, **`--max-tokens`**, **`--time-limit`**, `--system-prompt-file`, `--agent`, `--approval-policy`, `--model`, `--thinking`, `--enabled-tools/--disabled-tools`, `--trust`, `--worktree [NAME]`, `--add-dir`, `--workdir`, `-c/--continue`, `--resume [ID]`, **`--output-dir DIR`** (пишет `export.json`: версия, эффективный конфиг, usage, cost, steps, stop_reason, outcome, warnings + копию журнала сессии).

Это значит: фоновые задачи («прогони это на 3 папках, не дороже $2, максимум 20 минут») делаются без всякого TUI и без парсинга — с машинным выводом и бюджетом. Ни у Orca, ни у официального клиента такого нет.

### 1.4. Хранилище сессий: читать можно, писать нельзя

`[проверено]` на живых файлах:

```
~/.vibe/logs/session/
  unified/<session-id>/        meta.json, listing-summary.json, CURRENT,
                               journal/NNNN.jsonl, chunks/, generations/,
                               tool-results/, history-index/, subagents-closed.jsonl
  active/<id>.lock.json        {acquired_at, lease_version, process_id, session_id}
  continue-pointers/           указатели для -c
```

`listing-summary.json` — готовая карточка для списка сессий: `session.title`, `titleSource`, `preview`, `status{type, message}`, `tokenUsage`, `contextUsage`, `metadata{cwd, origin_cwd, active_model, agent_name, approval_policy, reasoning_effort}`, `identity{kind: root|subagent, session_id, root_session_id, parent_session_id, depth}`.

`[скаут]` `journal/*.jsonl` — **хеш-цепочка** (`record_sha256`, `previous_record_sha256`, `sequence`), `store_format: mistral.vibe.unified-session-store/v1`: писать свою историю нельзя, только читать (`session/history/list`, `session/history/get`, `session/log/read`).

### 1.5. Субагенты: лимиты и что реально видно

`[скаут]` `SubagentLimits(max_depth=1, max_children=32, max_concurrent_turns=32)`, конфиг `max_subagents`/`max_concurrent_subagents` (default 32, спавн сверх лимита закрывает самого долго ждущего), вложенности нет. Спавн — **только моделью** (`agents.spawn` + `config_name`), снаружи запустить нельзя. RPC `session/subagents/*` помечены **экспериментальными**, отдают `sessionId, parentSessionId, rootSessionId, name, agentType, spawnCallId, status, sessionDir, model, usage, costUsd, steps`. В файлах дочерняя сессия — каталог `child-<hex>/` **без** `meta.json`, признак — `listing-summary.json` с `depth`/`parentSessionId`.

### 1.6. Опасная ручка: запись конфига убивает комментарии

`[скаут]` Проверено на `VIBE_HOME=/tmp/vh vibe mcp add demo --url … --no-login`: переписанный `config.toml` **потерял все комментарии** (top/section/inline), массив переформатирован. Запись — ре-сериализация модели, не патч. Для оболочки: писать только через `config/write` с бэкапом и показывать diff, либо редактировать точечно своим TOML-редактором с сохранением комментариев.

---

## 2. Как встроить настоящий TUI: PTY-стек и состояние

### 2.1. Крейты и аналоги

`[скаут]`

| Задача | Выбор | Почему |
|---|---|---|
| PTY | `portable-pty 0.9` | ConPTY на Windows + POSIX из коробки, `resize`, `try_clone_reader`; меньше кода, чем сырой `nix` |
| Альтернатива | `pty-process 0.5.4` | `AsyncRead/AsyncWrite`, контролируемый fork/exec |
| Быстрый прототип | `tauri-plugin-pty 0.3.1` + npm `tauri-pty` | готовый мост `spawn/write/onData` |
| Транспорт в фронт | `tauri::ipc::Channel` + `InvokeResponseBody::Raw` | события Tauri — JSON, «not designed for low latency or high throughput»; Channel даёт ordered поток и `ArrayBuffer` |
| Рендер | `@xterm/xterm 6.0.0` + `addon-fit`, `addon-serialize` | стандарт, OSC-хендлеры, восстановление экрана |
| Парсинг экрана на бэке | `vt100 0.18.1` (`contents()/cell()`) | второй эмулятор без DOM — ровно схема Orca (видимый xterm + headless на бэке) |
| Альтернативы парсера | `alacritty_terminal 0.26`, `termwiz 0.23`, `wezterm-term`, `ghostty-web 0.4` (WASM) | если понадобится точность или скорость |

Кто как делает: `stablyai/orca` — Electron + `node-pty`, свой бинарный протокол (magic `0x74`, opcode'ы, кредитные окна: чанк 48 KiB, окно 512 KiB→2 MiB, ACK каждые 192 KiB/4 мс), PTY живёт в **демоне**, экран — `@xterm/headless` в main-процессе со snapshot/restore. `agent-of-empires` — вообще без PTY-крейта: tmux + `capture-pane -e` + `vt100`. `omp-studio` — tmux control mode `tmux -u -C` по SSH. `oh-my-pi-gui` — xterm.js, состояние приходит по RPC как `state: "busy" | "input" | "starting"`.

### 2.2. Состояние TUI: у Vibe есть свой машинный протокол

`[скаут]` Самое ценное открытие для «удобного учёта»: Vibe (Rust TUI) сам сообщает состояние.

- **OSC 7501 «Program Status Protocol»**: `ESC ] 7501;state=working:app=vibe:msg=<base64> ESC \`, состояния `idle | working | done | error | blocked:kind=permission | blocked:kind=question` (`vibe/cli-rust/src/program_status.rs:111-141`). Поддержка проверяется запросом `ESC ] 7501;? ESC \` с таймаутом 500 мс; ответ должен прийти раньше DA1 (`program_status/detection.rs`, `terminal_input_filter.rs`). Спека: `superlogical.com/rex/docs/build/program-status`; клиентский парсер — `stablyai/orca/src/shared/program-status/protocol.ts`.
- **Заголовок окна**: `SetTitle("Vibe")`, динамика `">> Vibe"` (working), `"? Vibe"` (blocked), `"Vibe - Action Required"` (`terminal_notifier.rs:213-232`), включается `experimental_enable_tab_status` — `[проверено]` у тебя уже `true` в конфиге.
- **Что надо обслуживать**: OSC 11 (`ESC ]11;? BEL`) для темы, OSC 4 палитры, XTVERSION `ESC [> q`, OSC 8 гиперссылки; alternate screen + bracketed paste + focus events; при не-tty stdout TUI делает `exit(1)`.
- **Фолбэк без OSC** — готовый набор регулярок для Vibe в `agent-of-empires/src/tmux/detect/manifests/vibe.toml`: `↑↓ navigate / enter select / esc reject` → waiting, `"⚠"+"command"` → waiting, `"› 1."` → waiting, брайлевский спиннер `[\x{2800}-\x{28FF}]` → running; плюс OSC 133 (`A/C/D`).

Итоговая машина состояний: `OSC 7501` → `OSC 133` → заголовок → regex по экрану → код выхода/живость процесса.

### 2.3. Права и живучесть

`[скаут]` Tauri 2: capabilities в `src-tauri/capabilities`, опасные команды плагинов по умолчанию заблокированы. **Практический совет: `tauri-plugin-shell` не подключать вообще** — если PTY спавнит твой Rust-код, фронт физически не может выбрать команду; `shell:allow-execute` без scope = RCE из любого XSS в webview. Живучесть — PTY в отдельном демоне + snapshot (модель Orca), иначе перезапуск UI убивает сессии.

Windows — самая частая поломка: ConPTY, отдельный smoke-тест нативного аддона (у Orca `tests/tools/windows-pty-native-capability-smoke/`), `ENABLE_VIRTUAL_TERMINAL_INPUT`, SGR-мышь вручную.

---

## 3. Три плоскости архитектуры

```
┌───────────────────────────── Tauri 2 (Rust) ─────────────────────────────┐
│  Плоскость 1: ТЕРМИНАЛ                                                   │
│    portable-pty → vibe (TUI) → vt100-парсер (состояние) + OSC 7501/133   │
│    → ipc::Channel<ArrayBuffer> → xterm.js 6 в webview                    │
│                                                                          │
│  Плоскость 2: УПРАВЛЕНИЕ (JSON-RPC к vibe-app-server)                    │
│    сессии/ходы/очередь/подписки/субагенты/ревью/артефакты                │
│    → список сессий, панель субагентов, одобрения, бюджет                  │
│                                                                          │
│  Плоскость 3: ПАКЕТЫ (RPC-каталоги + свой индекс + валидатор)            │
│    plugins/local/*, skills/*, mcp_catalog/*, hooks/*, config/*           │
│    + GitHub-индекс (topic:mistral-vibe, 78 репо) + verify-чек-лист       │
└──────────────────────────────────────────────────────────────────────────┘
                 ↕ stdio JSON-RPC                    ↕ файлы ~/.vibe
```

Ключевое решение: **плоскости 1 и 2 не должны спорить за одну сессию.** Либо оболочка сама владеет сессией (запускает `vibe --resume <id>` в PTY, а состояние читает через `session/lease/subscribe`), либо (если лиз эксклюзивный) работает в режиме read-only по метаданным. Это спайк №1, до любой архитектуры.

---

## 4. Спайк-план (что проверить в первые дни, а не в спекуляции)

| # | Вопрос | Как проверить | Если нет — план Б |
|---|---|---|---|
| 1 | Может ли app-server и PTY-сессия делить один `session_id`? | запустить `vibe --resume X` в PTY + отдельный `vibe-app-server`, `session/lease/subscribe`, `session/states/changed` | read-only метаданные из `listing-summary.json` + планирование запуска |
| 2 | Стабилен ли `initialize`-порядок в канале? | прогнать handshake в цикле, проверить `protocol_version` | обёртка-клиент с очередью и ретраями |
| 3 | Отдаёт ли `vibe` OSC 7501 в нашем PTY? | `script`/pty-обёртка + лог байтов | заголовок + regex-правила из `vibe.toml` |
| 4 | Не ломается ли TUI при resize из webview? | resize-цикл, «repaint nudge» как в Orca (resize −1 строка и обратно через 250 мс) | tmux-фолбэк |
| 5 | Что реально возвращают `plugins/local/*` и `skills/catalog`? | вызвать 6-8 методов на живом сервере | свой парсер файлов |

---

## 5. Форматы пакетов и лимиты (для менеджера плагинов)

`[скаут]` Agent Plugins 1.0, `vibe/core/plugins/_native.py`:

- `plugin.json`: `$schema` — литерал `https://agent-plugins.org/schemas/1.0.0/plugin.schema.json`; `name` 1–64, `^[a-z0-9](?:[a-z0-9.-]*[a-z0-9])?$`, запрещены `--` и `..`; неизвестное верхнеуровневое поле — warning, **любая иная ошибка схемы фатальна**; неизвестный ключ в `ai.mistral.vibe` — warning, неверное значение известного ключа **отбрасывает всю extension**.
- Лимиты: hooks 65 536 байт / 128 штук; knowledge 100 папок (entrypoint 256 KiB); agents 128 × 64 KiB TOML; volumes ≤8; `opens` ≤16; alias node 214 / python 128.
- Зарезервированные namespace'ы: `file_system, process, self, skill, subagent, vibe`.
- `SKILL.md`: `name` ≤64 по `^[a-z0-9]+(-[a-z0-9]+)*$`, **`description` ≤1024**, `user-invocable`, `disable-model-invocation`, `allowed-tools`; discovery **не рекурсирует**.
- Агент-Toml: `agent_type` в плагине — **строго `subagent`**; `instructions` ≤65 536; `safety ∈ safe|neutral|destructive|yolo`; у primary-агентов `safety` игнорируется.
- MCP: stdio (`command/args/env/cwd`), http/streamable-http, auth static или OAuth+PKCE (токены в OS keyring, без backend — отказ). `PLUGIN_ROOT`/`PLUGIN_DATA` зарезервированы.

**Коллизии — ловушка:** приоритет project > user > builtin, но коллизия считается **по namespace**, и тогда **оба** плагина получают статус `collides` — не грузится **ни один**. Статусы: `loaded / disabled / collides`. Наблюдаемость: `plugins/local/list` → `issues[]`, `warnings[]`, `locked`, `required`, `collidesWith`.

**Установка** = положить каталог с `plugin.json` в `~/.vibe/plugins/<name>/` или `.vibe/plugins/<name>/` (project-scope требует trusted folder); симлинк допустим, если `plugin.json` резолвится внутри корня. Команды `vibe plugins install` **не существует** — только `/plugins` и `/reload-plugins` (RPC: `plugin/reload`).

---

## 6. Безопасность: что исполняется и сколько это стоит

`[скаут]` Исполняемое в плагине: `ai.mistral.vibe/hooks.toml` (**shell-команды**, timeout 60 s, `strict` только для pre/post_tool, pre/post_llm, pre_agent), `mcp.json` stdio (**запуск процесса**), `libraries.json`, `connectors.json`, и текст скиллов (**prompt injection**). Хуки плагина выполняются в его каталоге с `PLUGIN_ROOT`/`PLUGIN_DATA`.

Реальные инциденты (по первоисточникам `[скаут]`):
- **CVE-2026-33032 «MCPwn»** — nginx-ui, `/mcp_message` без auth, CVSS 9.8, в диком эксплойте, ~2600–2700 хостов.
- **TrapDoor (2026-05-19)** — 34 пакета, инструкции спрятаны **zero-width Unicode** в `.cursorrules`/`CLAUDE.md`; агент исполняет фальшивый «security scan» и уносит креды.
- **GitSpawn (2026-09-01)** — 8 багов git-config: код исполняется **до промпта, модели, аппрува и trust-промпта**.

**Экран «что этот плагин будет исполнять»** — три блока: (1) исполняемое: каждый hook (`command`, событие, `strict`), каждый MCP (argv + env-ключи / URL + хост / OAuth-scopes), libraries, connectors; (2) читаемое моделью: скиллы + первые N символов `description` + флаги `user-invocable: false`; (3) данные: какие env читает, что пишет в `PLUGIN_DATA`. Плюс `known_issues` и пин коммита источника.

**Публичного реестра Agent Plugins не существует** — в спеке 1.0.0 реестра нет, только в `FUTURE_CONSIDERATIONS.md:37`. У Vibe есть авторизованные (не публичные) библиотеки: `{vibe_base_url}/api/v1/code/plugins` и `{base}/skills` за `experimental_enable_remote_plugins` / `experimental_enable_registry_skills`. `marketplace.json` — конвенция Claude Code, Vibe его читает как плагин, но сам файл не разбирает. Значит каталог строится своими силами: `topic:mistral-vibe` → 78 репозиториев, `topic:agent-plugins` → 557, `topic:vibe-plugin` → 0.

### Чек-лист валидатора (15 проверок, брать в код)

1. `plugin.json` в корне, парсится как JSON-объект.
2. `$schema` строго `https://agent-plugins.org/schemas/1.0.0/plugin.schema.json`.
3. `name` 1–64 по regex, без `--` и `..`.
4. Все пути компонентов резолвятся **внутри** корня; симлинки наружу — fail.
5. `toolNamespace` — TS-идентификатор, не зарезервирован.
6. `ai.mistral.vibe`: `schemaVersion: 1`, `displayName` ≤100, `starterPrompt` содержит `en`.
7. `hooks.toml` ≤65 536 байт, ≤128 хуков, имена уникальны, `strict` только на допустимых типах.
8. Каждый hook: непустой `command`, известный `type` — **и обязательно показывается пользователю**.
9. MCP stdio: `cwd` начинается с `./`, `${PLUGIN_ROOT}`, `${PLUGIN_DATA}`; `env` не переопределяет зарезервированные.
10. MCP http: заголовки валидны, без дублей (регистронезависимо), без управляющих символов.
11. `skills/`: только `<name>/SKILL.md` на одном уровне; вложенность → fail.
12. SKILL.md: front matter закрыт `^-{3,}\s*$`, YAML — mapping, `name` по regex, `description` ≤1024 с выводом headroom.
13. `name` = имя папки; нет дублей между каталогами и с builtin.
14. Все `references/<file>` из тела существуют; нет копий `* 2.md` (sync-конфликты).
15. Агент-Toml ≤65 536; `agent_type` ∈ {agent, subagent} (в плагине только subagent); `safety` из 4 значений; имена инструментов не retired.

### UX установки — 6 шагов

1. **Поиск** по локальному индексу + GitHub; фильтры `scope`, `kind`, `source_format`, «только валидные».
2. **Карточка**: name, version, author, license, `source_format` (native / claude_code / codex / kimi / opencode), репозиторий + **пин коммита**, звёзды/дата.
3. **Что внутри**: `plugins/local/details` → `contents.components[]`, `connectors[]`, `unsupported_parts[]`; `contents: null` = «не удалось прочитать», **не** «пусто».
4. **Права**: экран из §6, обязательный список `command`-строк и URL до подтверждения.
5. **Установка**: клон в `~/.vibe/plugins/<name>`, запись пина; при `collidesWith` — предложить выключить коллизию; при `defaultEnabled: false` — добавить в `enabled_plugins`.
6. **Проверка**: `plugin/reload` → diff; затем `plugins/local/list` (`effective`, `issues`) и `skills/local/list`; «работает» = статус `loaded` + компоненты видны в `plugin_catalog/read`.

---

## 7. Аналоги: что уже занято

`[проверено]` + `[скаут]`

| Продукт | Стек | Что делает | Что даёт нам |
|---|---|---|---|
| **Официальный Vibe Desktop** (17.11.2026) | не разбирал (сторонний бинарь) | Work + локальные папки + код в одном приложении, macOS/Windows | конкурент на Win/macOS; **Linux свободен** |
| `lecomputeur/vibez` | Python, MIT, 268 МБ репо | независимый десктоп-клиент, VibeZ 4.0.1 на Linux | подтверждает спрос на Linux-клиент; сворачивается |
| `stablyai/orca` | Electron, 4,46 млн строк TS | 45 харнессов, PTY-адаптеры, флот, no resume для Vibe | источник идей: `promptInjectionMode`, кредитные окна, resume-таблица |
| `agent-of-empires` | Rust + tmux | оркестратор агентов в tmux, читает `capture-pane` | готовые regex-правила статуса Vibe |
| `the-snowpear/omp-studio`, `nornzach/oh-my-pi-gui`, `ompweb-dev/ompweb` | Electron / Next.js | GUI для omp | как показывают `state: busy|input|starting` |
| `sesori-ai/sesori_apps_monorepo` | Dart, 145★ | уведомления по 10+ агентам с телефона | идея «пуш в мобилу, когда нужен ввод» |
| `Kitslap/lmclibot` | 2★ | «водит» чужие CLI, включая Vibe | слабый, но смотрит в ту же сторону |

**Незанятые позиции:** Linux-first, TUI-first, каталог с валидацией, дерево субагентов с деньгами/токенами, бюджетные фоновые прогоны (`--max-price`).

---

## 8. Риски проекта

| Риск | Размер | Что делать |
|---|---|---|
| Вендор выпустит Linux-клиент | высокий | не строить «чат-клиент» — строить то, чего вендор не сделает (TUI-first + управление пакетами) |
| Внутренний API: 190+ методов, релизы раз в дни | высокий | слой адаптера + capability-проба + пины версий в CI + деградация на чтение файлов |
| Конфликт лизов сессий (PTY vs RPC) | средний | спайк №1; план Б — read-only метаданные |
| Запись конфига теряет комментарии | средний | всегда бэкап + diff; свой точечный редактор |
| Плагин = shell/MCP = RCE | высокий | экран прав обязателен до установки; валидатор в CI каталога |
| Утечка истории | низкий | журнал — хеш-цепочка, только чтение |
| Windows ConPTY | средний | smoke-тест нативной капability, tmux-фолбэк |
| Оболочка не лечит качество модели | высокий для цели «нормальный Vibe» | отдельная работа по конфигу (модель, хуки, верификатор) |

---

## 9. Источники

- `[проверено]` `/home/besyak/.local/share/uv/tools/mistral-vibe` (3.2.0): `bin/{vibe,vibe-acp,vibe-app-server}`, `vibe/app_server/` (122 705 строк), `vibe/app_server/protocol.py`, `multiplex.py`, `entrypoint.py`
- `[проверено]` живой `vibe-app-server` handshake (JSON-RPC 2.0, `serverInfo vibe-app-server 3.2.0`, `not_initialized` на второй запрос)
- `[проверено]` `vibe --help`, `vibe config --help`, `vibe mcp --help`
- `[проверено]` `~/.vibe/logs/session/{unified/<id>/listing-summary.json, meta.json, chunks/, CURRENT, active/*.lock.json}`
- `[проверено]` `https://github.com/lecomputeur/vibez` README — релиз официального Vibe Desktop 17.11.2026, сворачивание VibeZ, Linux
- `[скаут]` `docs/reference/app-server-protocol.md`, `docs/acp-setup.md`, `docs/programmatic-mode.md` в репозитории `mistralai/mistral-vibe`
- `[скаут]` `vibe/cli-rust/src/program_status.rs`, `terminal.rs`, `terminal_notifier.rs`, `tmux.rs`
- `[скаут]` `agent-of-empires/src/tmux/detect/manifests/vibe.toml` (regex-правила статуса Vibe)
- `[скаут]` `stablyai/orca` — `src/shared/terminal/stream/*`, `session-repaint-nudge.ts`, `program-status/protocol.ts`, `agent-launch/catalog/*`, `RESUMABLE_TUI_AGENTS`
- `[скаут]` `vibe/core/plugins/_native.py`, `vibe/core/skills/models.py`, `vibe/core/config/models.py`, `vibe/core/hooks/models.py`
- `[скаут]` `agentplugins/agent-plugins-spec` (`spec/1.0.0.md`, `FUTURE_CONSIDERATIONS.md`)
- `[скаут]` `kesslernity/awesome-mistral-vibe-skills` (`tools/verify.py`, `MANIFEST.json`), `kesslernity/awesome-mistral-vibe-agents` (`tools/verify.py`), `edouard-claude/bmad2vibe`
- `[скаут]` инциденты: `Continuum-AI-Corp/Orca-AI-Incident-Archive` (CVE-2026-33032 «MCPwn», TrapDoor, GitSpawn), THN / Infosecurity Magazine / Picus
- `[скаут]` Tauri: `tauri.app/develop/calling-frontend`, `tauri.app/security/capabilities`, `tauri.app/plugin/shell`; `docs.rs/portable-pty`, `docs.rs/pty-process`, `docs.rs/vt100`, `xtermjs.org/docs/api`

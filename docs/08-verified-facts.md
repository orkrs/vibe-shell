# 08. Проверенные факты о среде (база для плана)

**Дата:** 2026-12-02. Всё ниже — результат работы скаутов на живой системе. Метки: `Ф` — проверено командой/кодом, `Г` — гипотеза.
Файлы с пометкой «факт» — источник истины, ссылки на них в задачах обязательны.

---

## 0. Окружение разработки (Ф)

| Что | Версия / значение |
|---|---|
| Rust | `cargo 1.100.0`, `rustc 1.100.0` |
| Tauri CLI | `2.12.4`; системный webview: `webkit2gtk-4.1` = `2.54.3`, `javascriptcoregtk-4.1` = `2.54.3` |
| Node / npm / pnpm | `26.13.1` / `12.2.3` / `10.34.6` |
| crates.io | доступен (сборка с зависимостями проверена) |
| Железо | 12 ядер, 31 ГБ RAM, 370 ГБ свободно на `/home` |
| Vibe | `vibe 3.2.0`, бинари `/home/besyak/.local/bin/{vibe,vibe-app-server,vibe-acp}` |
| Orca (референс UX) | `/opt/stably-orca/resources/app.asar`, данные `~/.config/orca` |
| Версии крейтов на момент плана | `vt100 0.18.1`, `portable-pty 0.9.0`, `serde 1.0.229`, `serde_json 1.0.154`, `thiserror 2.0.21`, `base64 0.23.1`, `nix 0.32.0`, `sha2 0.11.3` |

---

## 1. Хранилище сессий Vibe (Ф, если не указано иное)

Корень: `~/.vibe/logs/session/`, подкаталоги: `active/`, `continue-pointers/`, `plugins/`, `unified/`.

Сессия = каталог `unified/<session_id>/` (у субагентов — `unified/child-<hex>/`). Внутри: `listing-summary.json`, `meta.json` (только у корней), `CURRENT`, `journal/NNNN.jsonl`, `history-index/*.json`, `chunks/*.json`, `context-breakdown.json`, `tool-calls.jsonl`, `generations/<NN…>`, `subagents-closed.jsonl`, `scheduled-loops.json`.

### `listing-summary.json` (главный источник для доски)

`{"summary_version": 1, "entry": {session_id, key, identity, metadata, session, import_provenance}}`

- `entry.identity` = `{kind:"root"|"subagent", session_id, root_session_id, parent_session_id, depth}`.
- `entry.session` = `{id, rootSessionId, parentSessionId, title, titleSource, preview, status, createdAt, updatedAt, tokenUsage, contextUsage}`.
  - `status` = `{"type":"idle"}` | `{"type":"running","activeTurnId":"turn-…"}` | `{"type":"failed","message":"…"}`. **Других типов в файлах нет** → `blocked` из файлов не выводится.
  - `tokenUsage` = `{inputTokens, outputTokens, totalTokens, cachedInputTokens}`, часто `null`. `contextUsage` — той же формы, часто `null`.
  - `title` = `null` у 95 из 99 сессий, `titleSource` = `"auto"` → имя для UI брать из `preview`.
- `entry.metadata` = `{cwd, origin_cwd, active_model, agent_name, approval_policy, reasoning_effort, completion_catalogue, root_session_id, parent_session_id, subagent_spawn_key, subagent_template_digest, subagent_policy_ceiling_digest, external_import, hook_bindings}`.
  - `active_model` / `agent_name` заполнены только у корней (8 из 99), у детей `null`.
  - `approval_policy` на практике `""`; `agent_name` иногда содержит `"accept-edits"` (Г: поля перепутаны в этом билде).

### `meta.json` (только корни)

Ключи: `session_id, parent_session_id, start_time, end_time, git_commit, git_branch, environment, origin_directory, username, child_sessions, loops, title, title_source, bumped_at, pinned_at, archived_at, unseen_at, seen_at, experiments, config, runtime_path, context_tokens, context_tokens_position, runtime, import_provenance, created_worktree, project, artifacts, worktrees, owed_replies, retried_turn_ids, awaiting_answer_from, spawned_by_session_id, earlier_session_ids, cleared_into, started_session_ids, pending_context_notes, repository_root, checkout_root, skill_pins`.

**`child_sessions` на практике всегда `[]`** даже при 45 детях → дерево строить по каталогам `unified/child-*` + `identity.parent_session_id`.

### `subagents-closed.jsonl` (только у родителя, только закрытые)

`{admission_sequence, agent_name, agent_type, child_session_id, depth, instructions, state:{type:"tombstone"}, …}`.

### Лиза сессии

`active/<id>.lock` (0 байт, flock, держится открытым FD процесса) + `active/<id>.lock.json` = `{acquired_at, lease_version, process_id, session_id}`. Живость = сверка `process_id` с `ps`. Сейчас 30 лизов, все принадлежат живым `vibe-app-server`.

### Журнал

`journal/NNNN.jsonl`: `{sequence, type, payload, previous_record_sha256, record_sha256, recovery_journal_record_version}`. Цепочка сходится (695 записей, 0 разрывов) → читать и валидировать можно офлайн. **Писать в журнал запрещено.**

### Объёмы (Ф)

99 сессий (8 корней + 91 субагент), суммарно `listing-summary.json` = 199 КБ, чтение всех = ~2 мс. `summary_version` = `1`. `CURRENT` = `{generation, store_format:"mistral.vibe.unified-session-store/v1", store_format_minor}`.

---

## 2. `vibe-app-server` / JSON-RPC (Ф)

- Бинарь — Python (uv tool), entrypoint `vibe.app_server.stdio:main`. Флаги: `--multiplex`, `--additional-builtin-plugin-root`, `--cli-plugins`. `--version` НЕ поддерживается.
- Список методов: `vibe/app_server/protocol.py:122` `SERVER_METHODS` — **210** методов (не 240). Есть Pydantic-схемы: `Model.model_json_schema()`.
- Handshake: `initialize` → ответ `{serverInfo:{name,version:"3.2.0"}, processId, platformCredentials, cliAuthMechanism}`; затем **обязательное уведомление** `initialized`, иначе любой следующий запрос → `{"error":{"code":"not_initialized"}}`. Причина в `server.py:2603-2606`, это не гонка. Пачку слать можно, но без `initialized` она не пройдёт.
- **`protocol_version` не существует** — сверять нечего, есть только `serverInfo.version`.
- Wire-формат: camelCase (`clientInfo`), `extra="forbid"`, ошибки со **строковым** `code` (`not_initialized`, `method_not_found`, `invalid_params`, `conflict`, `not_found`) — обычная Rust-библиотека JSON-RPC не подойдёт.
- Экспериментальные (не в `initialize`-списке): `session/subagents/{read,wait,interrupt}`.
- **`conflict: Start, resume, or continue a session before using this method`** — на инициализированном, но не привязанном канале отвечают `config/effective/read`, `config/fields/read`, `plugin/reload`, `session/turn/enqueue`, `session/subagents/*`. То есть FR-1/FR-4/FR-7 требуют `session/resume` → сцеплены с лизингом (Q1).
- Не существуют как RPC: `billing/budget`, `billing/subscription` (это HTTP Mistral), `session/spawn` (клиентская capability), `session/states/changed`, `session/snapshot`, `session/released`, `session/lease/updated|ended` (уведомления).
- Работает: `session/list` → `{items, nextCursor, previousCursor}`; `session/lease/subscribe` → `{"held":[]}`; `session/states/subscribe`; `plugins/local/list`; `plugins/local/details` (нужен `name`); `skills/local/list`; `session/start` → `state.format: "vibe.public-session-state/v1"`.

---

## 3. TUI / PTY (Ф)

- Не-tty stdout → `rc=1`, stderr: `Error: Interactive mode needs a terminal. Use -p/--prompt to run without one.`
- **OSC 7501 отдаётся всегда**: `ESC]7501;state=idle:app=vibe ESC\`, при работе `state=working:app=vibe:msg=<base64>` → `state=done:…`. Состояния: `idle|working|done|error|blocked:kind=permission|blocked:kind=question` (`cli-rust/src/program_status.rs:130`).
- **Отвечать на `ESC]7501;?` НЕ нужно и вредно**: ответ переключает `use_protocol_presentation`, после чего заголовок перестаёт декорироваться (`>> Vibe` пропадает). Отчёты эмитятся независимо от ответа.
- Заголовок — **OSC 0**: `ESC]0;Vibe BEL`, при работе `ESC]0;>> Vibe BEL`, при блокировке `? Vibe`. Заголовок — обязательный фолбэк (7501 не повторяется, есть дедуп `last_report`).
- `supported()` = `cfg!(unix) && stdout.is_terminal()` → **на Windows OSC 7501 не будет**.
- **OSC 133 vibe не эмитит вообще** — в цепочке фолбэков этого звена нет.
- В реальном потоке присутствуют: alt screen `?1049h`, bracketed paste `?2004h`, focus `?1004h`, keyboard enhancement `>1u`, OSC 11 `]11;?`, OSC 4, XTVERSION `[>q`, DA1 `[c`, **synchronized output `?2026h/l`**, мышь `?1000/?1002/?1003/?1015/?1006`, `[?1016$p`, `[16t`. OSC 8 в потоке не наблюдался.
- `vibe-acp`: терминальных сигналов не даёт вообще (0 байт ESC), состояние только через `session/update`; падает `ValueError: Pipe transport…` если stdout — обычный файл.
- Конфиг: `~/.vibe/config.toml` уже содержит `experimental_enable_tab_status = true`.

---

## 4. Orca как референс UX/рантайма (Ф)

- Иерархия: `repo` → `project` (группа сайдбара) → `workspace`=worktree (единица навигации) → tab groups (`leaf | split{ratio}`) → `tab` (10 типов, `agent-session` — один из них) → `pane` (`paneKey = tabId:leafId`).
- Сессия агента хранится **вне** раскладки (`record.location.workspaceId`), переживает закрытие вкладок; субагенты — строки журнала, не вкладки.
- Хранение: документный store `profile_state_documents(domain PK, payload JSON)` в `profiles/local-default/profile-state.db`, домены `repos/projects/worktreeMeta/workspaceSession/...`; `orca-profile-index.json` содержит только профили.
- Рантайм: демон `orcad` (сокет `daemon-v62.sock` + token + pid-record + lock `{pid,linuxStartTicks,bootId}`), systemd-скоуп **на панель** с `OOMPolicy=continue`, снапшот **на стороне демона** (бюджет 2 MiB, `unavailable: no-serializable-buffer | pending-output-overflowed`).
- PTY-протокол: magic `0x74`, версия 1, заголовок 16 байт, opcode 1..20; чанк 48 KiB, батч 64 KiB, окно 512 KiB→2 MiB, ACK каждые 192 KiB / 4 мс, `SetOutputPaused` + `PausedOutputDropped`.
- `RESUMABLE_TUI_AGENTS` — 26 агентов, **`mistral-vibe` отсутствует** (Orca умеет только запускать Vibe, не резюмировать) → у нас преимущество: `vibe --resume <id>`.
- UX, что стоит забрать: палитра `Mod+K`, реестр действий с флагом `allowInTerminal`, точки `working|unread|seen|idle`, бейдж «N need you», счётчик дочерних агентов, конфигурируемый статусбар.

---

## 5. Известные ограничения (учитывать в плане)

1. `blocked` определяется **только** по OSC 7501 живого PTY. Сессия без PTY не может показать «ждёт ответа».
2. У субагентов нет `model/costUsd/steps` в файлах — только RPC `session/subagents/read` (экспериментальный, требует привязки к сессии).
3. Большинство управляющих RPC отвечают `conflict` до `session/resume`; лизинг при этом может конфликтовать с PTY (Q1 не закрыт).
4. `vibe --resume <id>` — интерактивный пикер при неизвестном id; для точного id работает (Г, требует проверки в спайке).
5. Запись `config.toml` программно теряет комментарии (проверено ранее) → только бэкап + diff.
6. `docs/05-roadmap.md`, `docs/06-sources.md`, `docs/reference/app-server-protocol.md`, `decisions/`, `spikes/` — отсутствуют; ADR-0003 — висячая ссылка.

---

## 6. Результаты спайков (Ф, 2026-12-02)

### SP-1 — лизинг PTY ↔ RPC (вердикт GO)

- Лиз держит **не TUI, а его `vibe-app-server`** (дочерний процесс): `vibe --resume <id>` (pid A) → `vibe-app-server` (pid B), `.lock.json.process_id == B`, flock на `active/<id>.lock` в fd процесса B.
- Второй владелец получает **мгновенный отказ**, никто не умирает, лиз не перехватывается.
- RPC при живой панели: `session/resume` → `{"error":{"code":"conflict","message":"Session is already open: <id>","data":{"harnessCode":"session_busy","details":{"session_id":"…","process_id":<pid>}}}}`. Разбирать `harnessCode` + `data.details.process_id`, **не текст**.
- Обратный порядок: RPC занял сессию → PTY `--resume` того же id поднимается, но показывает баннер `✕ Error: This session is open in another Vibe process. Close it there to continue here.` (проверять, принимает ли TUI ввод в этом состоянии, — не проверено).
- При живой панели **разрешены**: `session/list`, `session/lease/subscribe`, `session/states/subscribe`. Запрещены: `session/resume` и всё привязанное (`session/turn/enqueue`, `config/*`, `session/subagents/*`).
- `session/lease/subscribe` → `{"held":[{"sessionId":…,"leaseHolder":{"processId":…}}]}` — единственный надёжный способ узнать владельца.
- `session/states/subscribe` за 40 с без хода модели дал **0 уведомлений** → `blocked` по-прежнему только через OSC 7501.
- Копия home теряет лизы: после `rsync -a ~/.vibe /tmp/...` в `active/` было 90 файлов, после первого старта `vibe` в копии — 0 (живость определяется flock, а не наличием файла).
- Ловушки wire: уведомление `initialized` **без `params`** роняет сервер (`ValidationError: Notification.params Field required` → `BrokenPipeError` клиенту); snake_case отвергается (`invalid_params` с `Extra inputs are not permitted`).

### SP-3 — форма `vibe --resume` (вердикт GO, DoD-2 выполним)

Дословно из `vibe --help`:

```
--workdir <CWD>          Change to this directory before running [env: VIBE_CWD=]
-c, --continue           Continue this terminal's last session in this folder, else the folder's most recent
--resume [<RESUME>]      Resume a session. Without SESSION_ID, shows an interactive picker
--worktree [<WORKTREE>]  Run inside a git worktree under $VIBE_HOME/worktrees. …
```

| Форма | Поведение |
|---|---|
| `--resume <id>` / `--resume=<id>` | ровно эта сессия, пикера нет, `✓ Resumed session <8hex>.`; готовность (первый `7501;state=idle`) ≈ 7.3 с; новых каталогов нет |
| `--resume <нет такого>` | `✕ Error: Failed to resume session: Session not found: <id>`, пустой TUI, новых сессий 0 |
| `--resume` без id | интерактивный пикер — для автоматики не годится |
| `-c` | «последняя сессия в этой папке» (`✓ No previous sessions found.`, если нет) |
| `--worktree NAME` | создаёт git-worktree+ветку, **cwd сессии = `$VIBE_HOME/worktrees/<repo-hash>/NAME`**, при выходе без хода worktree удаляется |
| `--resume child-…` | **нельзя**: `A subagent Session cannot be resumed independently` |

- Флага `--session` не существует.
- argv для панели: `["--resume", "<id>"]`, cwd = `metadata.cwd` из `listing-summary.json`; env `TERM=xterm-256color`, `COLORTERM=truecolor`, `VIBE_HOME` наследуется (не подменять).
- **Код возврата не различает успех и ошибку** (0 в обоих) → детект только по экрану: `✓ Resumed session` / `✕ Error: Failed to resume session`.
- Резюм **пишет в сессию**: в журнал добавляется checkpoint `{"kind":"resumed","message":"Resumed after a restart"}`, статус дрейфует `running`→`idle`, `updatedAt` растёт. Доска обязана это терпеть.

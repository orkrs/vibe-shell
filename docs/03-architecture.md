# 03. Архитектура

---

## 1. Три плоскости

```
┌────────────────────────── Tauri 2 (Rust core) ──────────────────────────┐
│                                                                          │
│  П1. ТЕРМИНАЛ                                                            │
│    portable-pty ──► vibe (настоящий TUI, ratatui)                        │
│         │                                                                │
│         ├─ байты ──► vt100::Parser  (второй эмулятор: экран для логики)   │
│         │        └─► OSC-сканер 7501/133/11 + заголовок                   │
│         └─ байты ──► ipc::Channel<ArrayBuffer> ──► xterm.js 6 (рендер)   │
│                                                                          │
│  П2. УПРАВЛЕНИЕ  ──► vibe-app-server (stdio JSON-RPC 2.0)                │
│    сессии · ходы · очередь · подписки · субагенты · одобрения · бюджет    │
│                                                                          │
│  П3. ПАКЕТЫ      ──► RPC-каталоги + локальный индекс + валидатор          │
│    plugins/local/* · skills/* · mcp_catalog/* · hooks/* · config/*        │
└──────────────────────────────────────────────────────────────────────────┘
```

Принцип: **П1 показывает, П2 управляет, П3 поставляет.** Никакого «угадывания» состояния из П1 там, где П2 отвечает точно.

---

## 2. Почему именно так

| Решение | Альтернатива | Почему нет |
|---|---|---|
| Настоящий TUI в PTY | свой чат как у официального Desktop | тогда мы конкурируем с вендором на его поле |
| Управление по JSON-RPC | парсинг экрана / чтение логов | состояние, статусы, токены уже есть в RPC и в `listing-summary.json` |
| Второй парсер на бэке (`vt100`) | только xterm.js | логика не должна зависеть от DOM и от того, что видит пользователь |
| Демон с PTY | PTY в UI-процессе | перезапуск окна не должен убивать сессии (модель Orca) |
| Свои команды Rust | `tauri-plugin-shell` | `shell:allow-execute` без scope = RCE из любого XSS в webview |
| SQLite для индекса каталога | плоские JSON | нужен поиск и кэш по 500+ пакетам |

---

## 3. Стек

| Слой | Выбор | Обоснование |
|---|---|---|
| Оболочка | `tauri 2.13` | 10–25 МБ против 265 МБ у Electron-аналога |
| PTY | `portable-pty 0.9` | ConPTY на Windows + POSIX, `resize`, `try_clone_reader` |
| PTY (альтернатива) | `pty-process 0.5.4` | если нужен tokio `AsyncRead/AsyncWrite` и свой fork/exec |
| Быстрый прототип | `tauri-plugin-pty 0.3.1` + npm `tauri-pty` | только для спайка, в проде — свой код |
| Парсинг экрана | `vt100 0.18.1` | `contents()`, `cell()`, без DOM; дешевле второго headless-xterm |
| Альтернативы парсера | `alacritty_terminal 0.26`, `termwiz 0.23`, `wezterm-term`, `ghostty-web 0.4` | если понадобится точность/скорость |
| Рендер | `@xterm/xterm 6.0.0` + `addon-fit`, `addon-serialize` | OSC-хендлеры, восстановление экрана |
| Транспорт в UI | `tauri::ipc::Channel<T>` + `InvokeResponseBody::Raw` | события Tauri — JSON, «not designed for low latency or high throughput» |
| RPC-клиент | свой на `serde_json` + tokio | нужен контроль handshake и `eventId` watermark |
| Хранилище оболочки | SQLite (`rusqlite`) | индекс каталога, кэш метаданных, снапшоты экрана |
| Async | `tokio` | PTY-ридер, RPC, фоновые задачи |
| Сигналы/терминал | `nix 0.32` | TIOCSWINSZ, SIGWINCH, лимиты |

Версии взяты из первичных источников (docs.rs, tauri.app, xtermjs.org), но **не запинены**; при старте фиксируем lock-файлом.

---

## 4. Поток данных

**Ввод-вывод терминала:**

```
пользователь → xterm.js onData → invoke(pty_write) → Rust → PTY master
PTY master → reader (32–48 KiB) → vt100 + OSC-скан → ipc::Channel(Raw) → xterm.js write
resize → invoke(pty_resize) → master.resize(PtySize{rows,cols}) → SIGWINCH
```

**Backpressure (как в Orca):** кредитные окна — старт 512 KiB, максимум 2 MiB на поток, ACK каждые 192 KiB / 4 мс, при переполнении `SetOutputPaused`.

**Живучесть:** PTY держит демон-процесс; UI при перезапуске запрашивает snapshot (`@xterm/addon-serialize` на стороне рендера или `vt100::contents_formatted()` на стороне бэка) и восстанавливает экран.

**RPC:**

```
старт: spawn vibe-app-server → initialize{clientInfo} → wait result → проверка protocol_version
подписки: session/states/subscribe, session/lease/subscribe, events/read(eventId watermark)
команды: session/list, session/resume, session/turn/enqueue, session/subagents/read, ...
разрыв: reconnect + догон через session/read (gap-recovery по eventId)
```

---

## 5. Спайк-план (до архитектуры, а не после)

| # | Вопрос | Метод проверки | План Б |
|---|---|---|---|
| 1 | Делят ли PTY-сессия и app-server один `session_id`? | `vibe --resume X` в PTY + отдельный `vibe-app-server`; `session/lease/subscribe`, `session/states/changed` | read-only метаданные из `listing-summary.json`; запуск сессий «своими» процессами |
| 2 | Стабилен ли `initialize`-порядок? | handshake в цикле 100×, сверка `protocol_version`, поведение при multiplex | клиент с очередью и ретраями, «один канал — один клиент» |
| 3 | Отдаёт ли `vibe` OSC 7501 в нашем PTY? | pty-обёртка + hexdump на Linux/macOS/Windows | заголовок + regex-правила из `vibe.toml` |
| 4 | Resize не ломает ratatui? | resize-цикл, «repaint nudge» (resize −1 строка и обратно через 250 мс) | tmux-фолбэк `tmux -u -C` |
| 5 | Что реально отдают `plugins/local/*`, `skills/catalog`? | 8 вызовов на живом сервере, фиксация схем в `spikes/` | свой парсер `plugin.json` / `SKILL.md` |

Каждый спайк — отдельный минимальный проект в `spikes/`, с записанным выводом и решением «go / plan B».

---

## 6. Машина состояний сессии

```
                 ┌──────────┐   session/turn/enqueue   ┌──────────┐
      launch ──► │  staring │ ───────────────────────► │ working  │
                 └──────────┘                          └────┬─────┘
                      │                                     │
       OSC 7501 state=idle          OSC 7501 state=blocked:kind=permission|question
                      ▼                                     ▼
                 ┌──────────┐                          ┌──────────┐
                 │   idle   │ ◄──── approve/reject ──── │ blocked  │
                 └──────────┘                          └──────────┘
                      │                                     │
              state=error / exit≠0                    state=error
                      ▼                                     ▼
                 ┌──────────┐                          ┌──────────┐
                 │  failed  │                          │  failed  │
                 └──────────┘                          └──────────┘
```

Приоритет источников: **OSC 7501** → `OSC 133` (`A/C/D`) → заголовок окна (`">> Vibe"` / `"? Vibe"` / `Vibe - Action Required`) → regex по экрану → живость процесса (pid) → `status` из `listing-summary.json`.

---

## 7. Ошибки и деградация

| Ситуация | Поведение |
|---|---|
| app-server не стартует / упал | баннер «управление недоступно», доска на `listing-summary.json`, ретрай с backoff |
| `not_initialized` / несовпадение версии протокола | режим «только чтение файлов», лог с версией сервера |
| OSC 7501 не приходит | переход на заголовок + regex, статус помечен «эвристика» |
| PTY умер | карточка сессии `failed` с кодом выхода; предложить `--resume` |
| Резолв пути сессии снаружи workdir | запрос подтверждения, как в самом Vibe (`outside_workdir`) |
| Webview не тянет поток | `SetOutputPaused`, увеличение окна, лог потери байт |

---

## 8. Структура репозитория (план)

```
vibe-shell/
├── Cargo.toml                 workspace
├── apps/desktop/              tauri-приложение (src-tauri + webview)
├── crates/
│   ├── pty/                   portable-pty обёртка, кредитные окна, snapshot
│   ├── termstate/             vt100 + OSC 7501/133/11 → SessionState
│   ├── appserver-client/      JSON-RPC клиент, handshake, подписки, reconnect
│   ├── session-store/         чтение listing-summary/meta.json, кэш
│   ├── catalog/               индекс пакетов, SQLite, валидатор
│   └── config-io/             чтение/запись с бэкапом и сохранением комментариев
├── web/                       xterm.js, панели (TS)
├── spikes/                    проверки из §5
└── docs/
```

---

## 9. Что считается «готово» для фазы 1

- Три реальные сессии из разных папок видны на доске с моделью, токенами и статусом.
- Клик по сессии открывает её в PTY через `--resume`; ввод идёт без задержек, resize корректный.
- Статус «ждёт одобрения» подсвечивается в течение 1 с после появления в TUI.
- Перезапуск окна не убивает процессы; экран восстанавливается.
- При убитом app-server оболочка не падает и продолжает показывать доску.

# 02. UI-инвентаризация vibe-shell

**Статус:** research (только чтение кода и доков, ничего не менялось)
**Дата:** 2026-12-02
**База:** `apps/desktop/web/src/shell/{app.ts,tree.ts,styles.css}`, `contracts.ts`, `ipc.ts`, `index.html`, `SPEC.md`, `docs/07-workspace-model.md`, `docs/09-engineering-plan.md`

Кратко: реализован **один экран** (сайдбар-дерево + терминальная панель + строка низа). Всё остальное — вкладки «Вложения/История/Пакеты», сплиты, фильтры, статусбар, палитра, настройки — заявлено в SPEC/плане, но в DOM отсутствует. Ниже — полная карта «есть / заявлено».

---

## 1. ЭКРАНЫ

Приоритет: P0 — делать в макете обязательно, P1 — следующий контур, P2 — контур M3/M4.

| # | Экран / состояние | Приоритет | Статус в коде |
|---|---|---|---|
| 1 | **Основной рабочий экран**: сайдбар-дерево + панель с живым TUI | P0 | реализован (`app.ts`) |
| 2 | **Пустой старт** (нет открытых сессий) — placeholder вместо панели | P0 | реализован (`workspace__placeholder`) |
| 3 | **Конфликт лиза** (`LeaseConflict`: сессия занята другим процессом) | P0 | частично: текст ошибки в нижней строке; отдельного экрана/состояния нет (T42) |
| 4 | **Ошибка демона / нездоровье** (`DaemonDown`, `Unresponsive`, `RpcHealth::Degraded`) | P0 | частично: текст в нижней строке; баннера нет (T48) |
| 5 | **Состояние «ждёт вас»** (blocked: permission/question) | P0 | частично: точка + бейдж на папке; нет клика-фокуса, экрана одобрений (T41, FR-5) |
| 6 | **Панель вложений (субагенты)** | P1 | не реализована (T39); данные есть в контракте |
| 7 | **Палитра команд `Mod+K`** | P1 | не реализована (T50) |
| 8 | **Фильтры/поиск/бакеты** («ждут вас / работают / готово / неактивны») | P1 | не реализовано (T34) |
| 9 | **Статусбар** (модель, токены, контекст, лиз, версии) | P1 | не реализован (T35); есть заглушка-футер |
| 10 | **Восстановление экрана** (snapshot → терминал, индикатор `truncated`) | P1 | не реализовано (T32) |
| 11 | **Вкладки сессии**: История, Одобрения, Пакеты (не-терминальные представления) | P2 | в контракте `TabKind`, в DOM не рисуются (`is_implemented_v01` = только Terminal/Subagents) |
| 12 | **Менеджер пакетов**: каталог, экран прав, валидация | P2 | только в SPEC FR-6 / docs/04 |
| 13 | **Одобрения (approval-экран)**: список waiting-запросов, ответ из оболочки | P2 | только в SPEC FR-5 |
| 14 | **Бюджет / фоновые прогоны** (`--max-price`, `--max-tokens`, `--time-limit`) | P2 | только в SPEC FR-8 |
| 15 | **Настройки / конфиг и хуки** | P2 | только в SPEC FR-7 |
| 16 | **Уведомления + бейдж в трее** при blocked | P2 | только в плане T51 |

---

## 2. АНАТОМИЯ ЭКРАНОВ

### 2.1. Основной рабочий экран (реализован, P0)

Grid: `grid-template-columns: minmax(260px, 22vw) 1fr; rows: 1fr auto`. Три зоны.

**Зона A. Сайдбар (`aside.sidebar`)**
- **A1. Шапка сайдбара** `.sidebar__head`: заголовок `vibe-shell` + бейдж режима `.sidebar__mode` (строка `ipc.mode`; mono-шрифт, пилюля). Иных действий в шапке нет: ни поиска, ни кнопки «+», ни настроек.
- **A2. Дерево** `.sidebar__tree` (скролл, `role="tree"`, `data-testid="tree"`):
  - **Папка** `section.tree__project` → кнопка `button.tree__project-head` (`role="treeitem"`, `aria-expanded`): каретка `▸` (поворот 90° при раскрытии, transition 120 мс) + имя `.tree__name` (ellipsis) + пилюля-пин `●` (если `project.pinned`) + блок бейджей `.tree__badges` справа:
    - `badge--blocked` — счётчик ждущих (оранжевая заливка), title «N ждут ответа»;
    - `badge--running` — счётчик работающих (зелёная заливка), title «N работают»;
    - `badge--subagents` — «N вложений» (акцентная полупрозрачная заливка), title с пометкой «в дерево не попадают, И2»;
    - `badge--total` — всего сессий (нейтральная пилюля), всегда.
  - title всей строки — полный `project.path`.
  - **Сессия** `div.session` (`role="treeitem"`, `data-session-id`), рисуется **лениво** при раскрытии папки:
    - точка статуса `span.dot.dot--{tone}` (8px круг; blocked — с ореолом box-shadow 3px); `aria-hidden`, расшифровка в `title`: «{статус} · {источник}[, эвристика]»;
    - имя `.session__name` = `display_name` (ellipsis) + пин `●` `.session__pin`;
    - мета-строка `.session__meta` (11px, muted): модель `.session__model` (`meta.active_model ?? '—'`), токены `.session__tokens` (`formatTokens`: «1.2M t / 345k t / N t» или «—»), «N вложений» `.session__subagents` (если есть), превью `.session__preview` (первая непустая строка, title = полный `preview`).
  - **Состояния строки:** hover (лёгкая заливка), `:focus-visible` / `session--selected` (акцентная заливка 18%), `session--open` — акцентная полоса слева (inset box-shadow 2px).
  - **Поведение:** клик по сессии → `onOpenSession` (открыть панель, `open_session` с `Resume`); Enter/Space на строке = клик; ArrowRight/ArrowLeft на папке = раскрыть/свернуть; клик по папке = toggle. `onToggleProject` объявлен, но из `app.ts` не передаётся (раскрытие не сохраняется).
- Чего нет в сайдбаре: поиска, фильтров, сортировки, действий над сессией (rename/pin/archive/delete через контекстное меню), кнопки «новая сессия», архивной секции, глобального счётчика blocked.

**Зона B. Рабочая область (`main.workspace`, фон #000)**
- **B1. Placeholder** `.workspace__placeholder` (когда панелей нет): центрированный muted-текст «Выберите сессию в дереве: откроется панель с живым TUI (vibe --resume <id>).» Это и есть «пустой старт».
- **B2. Панель** `section.pane` (`data-pane="t{tab}:{leaf}"`, `data-session-id`):
  - **Таб-стрип** `.tabstrip` (`role="tablist"`): ровно одна вкладка `button.tab` «Терминал» (`role="tab"`, `aria-selected`, `data-kind="Terminal"`, `data-testid="tab-terminal"`, title = `vibe --resume {session_id}`). Активная: чёрный фон + акцентная линия снизу. Закрыть вкладку/панель из UI **нельзя** (нет крестика).
  - **Тело** `.pane__body` → **хост терминала** `.pane__host` (`position:absolute; inset:0`, фон #000) — xterm.js c fit; паддинг 4/2/4/8.
- **B3. Сплиты** — **не реализованы в DOM**. Контракт готов (`LayoutNode`, `SplitDir`, `ratio` 0.1–0.9), DOM-дивайдеров нет (T33).
- **Поведение панели:** повторное открытие сессии — activate (без нового PTY); при activate — refit + фокус терминала + select в дереве; при смерти процесса — сообщение в нижней строке «панель завершилась: код …, сигнал …», retryable=true.

**Зона C. Нижняя строка (`footer.app__footer`, на всю ширину)**
- `.app__health` — «демон: {Down|Starting|Ready pid N|Unresponsive} · rpc: {Disabled|Connecting|Ready {version}|Degraded}»;
- `.app__generated` — «снимок: HH:MM:SS» (время `generated_at_ms`, локаль ru-RU);
- `.app__diag` — **только dev**: dpr, viewport, ws, host, box=cols×rows, term, fit-счётчик, chunks, bytes (обновление 500 мс);
- `.app__problem` — последняя ошибка: `{code}: {message}`, title = detail, цвет `--failed`. Ошибки не накапливаются, не закрываются, toast'ов нет.
- Это заглушка статусбара (T35 не сделан): модель, токены, лиза, счётчик blocked — не показываются.

### 2.2. Экраны-состояния без собственного UI (P0)

- **Конфликт лиза (T42):** сейчас просто текст `LeaseConflict: …` внизу. Нужно: бейдж «занята pid N» на карточке, экран отказа с объяснением и переиспользованием для своего pid.
- **Ошибка демона (T48):** `DaemonHealth::Down/Unresponsive`, `RpcHealth::Degraded{reason}` — сейчас одна строка текста. Нужен баннер: три состояния `Disabled / Ready / Degraded`, «не показывать готово без подтверждения RPC», деградация не должна убивать доску.
- **Blocked (T41):** точка + бейдж на папке есть; нужно: клик по бейджу → фокус в терминал, глобальный счётчик «N need you», маркер «эвристика» видим глазами (сейчас только в title), сброс бейджа при idle ≤1 кадр.

### 2.3. Заявленные экраны (макет нужен, кода нет)

- **Палитра `Mod+K` (T50):** оверлей-поиск по реестру действий, флаг `allowInTerminal` у каждого действия; из терминала `Mod+K` открывает палитру, `Ctrl+W` доходит до PTY.
- **Фильтры/бакеты (T34):** секции «ждут вас / работают / готово / неактивны», поиск по `preview`, пины/алиасы.
- **Панель вложений (T39):** заголовок «N вложений», раскрытие списка, строка = имя/тип/статус, подпись «создаются моделью, вручную не спавнятся» (И4), кнопки `interrupt` (условно, только при RPC) и `открыть`; глубина 1, без рекурсии; 48 строк без деградации.
- **Восстановление экрана (T32):** индикатор `truncated` при неполном snapshot.
- **Вкладки-представления (И1):** «История» (read-only журнал), «Одобрения», «Пакеты», «Субагенты» — представления той же сессии, не процессы; дефолт: всегда Terminal + Subagents при наличии детей (T29).
- **Менеджер пакетов (FR-6):** каталог (плагины/скиллы/MCP/агенты), карточка с составом («3 скилла, 1 hook, 0 MCP»), **экран прав** (каждый hook-command, MCP-argv, URL), результат валидатора (15 проверок), toggle без правки файлов.
- **Одобрения (FR-5):** список waiting-запросов с контекстом (инструмент + аргументы), ответ из оболочки, переключатель политики `ask / accept-edits / smart-approve / auto-approve` с логированием.
- **Бюджет (FR-8):** запуск headless-прогона как «задачи» с полями `--max-price`, `--max-tokens`, `--time-limit`, прогресс, разбор `export.json` (`stop_reason`, `outcome`, `cost`, `usage`, `warnings`).
- **Конфиг/хуки (FR-7):** просмотр эффективного конфига, запись только с бэкапом + diff, редактор хуков с dry-run.
- **Дашборд-попаут** (из Orca, docs/07): бакеты «Ждут вас / Работают / Готово / Неактивны».

---

## 3. ДАННЫЕ (точные имена из `contracts.ts`, snake_case)

### Сессия (`Session`)
`id: SessionId` (строка-uuid; дети — `"child-<hex>"`), `project_id` (=`cwd` без хвостового `/`), `identity: Identity`, `title: string|null` (у 95 из 99 null), `display_name` (вычисляется: `title || alias || первая строка preview || "сессия <8hex>"`), `preview: string`, `status: ObservedStatus`, `tokens: Tokens|null`, `context: Tokens|null`, `meta: SessionMeta`, `pinned: boolean`, `archived: boolean`, `subagent_ids: SessionId[]`, `created_at_ms`, `updated_at_ms`.

### Вложенные структуры
- `Identity`: `kind: 'Root'|'Subagent'`, `session_id`, `root_session_id`, `parent_session_id: string|null`, `depth: number` (в данных только 0 и 1).
- `SessionMeta`: `cwd`, `origin_cwd: string|null`, `active_model: string|null`, `agent_name: string|null`, `approval_policy: string|null`, `reasoning_effort: string|null`.
- `Tokens`: `input`, `output`, `total`, `cached_input: number|null` (часто null — макет обязан предусматривать «—»).
- `ObservedStatus`: `status`, `source: StatusSource`, `at_ms` (unix ms).

### Папка (`Project`)
`id`, `path`, `name`, `pinned: boolean`, `session_ids` (только корни, И2), `blocked_count: number`, `running_count: number`. В дереве дополнительно считаются `ProjectCounters`: `total, blocked, running, failed, idle, unknown, subagents`.

### Вложение-субагент (`Subagent`)
`session_id`, `parent_session_id`, `root_session_id`, `agent_name: string|null`, `agent_type: string|null`, `state: SubagentState`, `model: string|null`, `usage: Tokens|null`, `cost_usd: number|null`, `steps: number|null`, `session_dir`, `source: 'FilesOnly'|'RpcOnly'|'FilesAndRpc'`. При `FilesOnly` модель/стоимость/шаги = null — не выдумывать.

### Вкладки и раскладка
- `Tab`: `id: number` (Display `t7`), `session_id`, `kind: TabKind`, `title`, `closeable: boolean`.
- `PaneId`: `{ tab: number, leaf: number }` (Display `t7:0`).
- `LayoutNode`: `{ Leaf: { pane } } | { Split: { dir: 'Horizontal'|'Vertical', ratio, first, second } }`; `RATIO_MIN = 0.1`, `RATIO_MAX = 0.9`.
- `SessionLayout`: `session_id` + `root`.

### Здоровье и ошибки
- `Health`: `daemon: DaemonHealth`, `rpc: RpcHealth`, `warnings: string[]`.
- `DaemonHealth`: `Down | Starting | { Ready: { pid, panes } } | Unresponsive`.
- `RpcHealth`: `Disabled | Connecting | { Ready: { server_version } } | { Degraded: { reason } }`.
- `Problem`: `code: ProblemCode`, `message`, `retryable: boolean`, `detail: string|null`. Коды: `DaemonDown, DaemonProtocol, PaneNotFound, SpawnFailed, LeaseConflict, RpcUnavailable, RpcConflict, RpcExperimentalUnavailable, StoreUnavailable, NotFound, Io, Internal`.
- `WorkspaceSnapshot`: `contract_version`, `generated_at_ms`, `projects`, `sessions`, `subagents`, `tabs`, `layouts`, `health` — единственный источник дерева.

### События (`ipc.ts`, `vs://…`)
`board` (snapshot), `status` (`session_id` + `ObservedStatus`), `health`, `exit` (`pane` + `ExitInfo`), `subagents` (`session_id` + `Subagent[]`), `problem`. Терминальные данные событиями не идут — только канал `{seq, bytes}`.

### Состояние UI (`state.json`, T28)
`{schema:1, tabs, layouts, pins, aliases, archived, ui}` — пины/алиасы/архив живут здесь; в snapshot-контракте алиасов пока **нет** (только `pinned`/`archived`) — макет не должен рисовать алиасы как реализованные.

---

## 4. СОСТОЯНИЯ

### Статусы сессии (`SessionStatus`) и текущая визуализация
| Статус | Payload | Точка (сейчас) | Нужное различение |
|---|---|---|---|
| `Running` | `{ active_turn: string|null }` | зелёная `--running` #2f9e44 | пульс/спиннер; `active_turn` — «что делает сейчас» (не показывается) |
| `Blocked{Permission}` | `{ kind }` | оранжевая `--blocked` #d97706 + ореол | бейдж «нужен ответ»/иконка ключа, глобальный счётчик, клик → фокус |
| `Blocked{Question}` | `{ kind }` | та же оранжевая | иконка вопроса — сейчас неразличимо с Permission |
| `Failed` | `{ message }` | розово-красная `--failed` #d6336c | метка «упал» + message доступен (сейчас только в title) |
| `Exited` | `{ code: number|null, signal: number|null }` | серая `--exited` #868e96 | различать «завершён (код N)» и «убит сигналом N»; сейчас только title |
| `Idle` | — | светло-серая `--idle` | нейтральная |
| `Unknown` | — | самая бледная `--unknown` | нейтральная, от Idle едва отличима |

### Источник статуса (`StatusSource`) — обязательный маркер честности (R-3)
`Osc7501` (живой, доверять полностью) · `WindowTitle` и `ScreenHeuristic` (**эвристика** — сейчас помечается только текстом «, эвристика» в title точки) · `FileSummary` · `Rpc` · `PaneExit`. Правило: `Blocked` никогда не выводится из файлов; эвристический статус должен быть визуально «бледнее»/помечен, а не равен живому.

### Статусы субагента (`SubagentState`)
`Unknown, Running, Waiting, Interrupted, Failed, Done, Closed` — отдельная шкала, не совпадающая с `SessionStatus`; макету нужна своя легенда (Waiting ≈ ждёт, Interrupted ≈ прерван).

### Здоровье оболочки
`DaemonHealth`: Down / Starting / Ready(pid, panes) / Unresponsive. `RpcHealth`: Disabled / Connecting / Ready(server_version) / Degraded(reason). Три UI-состояния для баннера: `Disabled / Ready / Degraded` (T48).

### Цвета темы (styles.css)
Light/dark по `prefers-color-scheme`; токены: `--bg, --panel, --fg, --muted, --line, --accent (#2f6feb/#6ea8ff)` + статусы `--blocked, --running, --failed, --exited, --idle, --unknown`. Точек всего 6, размер 8px, единственное усиление — ореол у blocked. Для дальтоников и без hover опознавание статусов не работает — нужны форма/иконка/текст, а не только цвет.

---

## 5. КЛАВИАТУРА

**Реализовано в коде:**
- `Enter` / `Space` на строке сессии — открыть (tree.ts);
- `ArrowRight` / `ArrowLeft` на заголовке папки — раскрыть/свернуть (tree.ts);
- Tab-навигация: строки сессий `tabIndex` 0/-1 (roving), папки — обычные кнопки.

**Заявлено, не реализовано:**
- `Mod+K` — палитра команд, работает даже при фокусе в терминале (T50, M4);
- `Mod+Enter` — второй разрешённый хоткей v0.1 (план, §рисков);
- принцип: **никаких `Ctrl+…`-хоткеев, которые нужны TUI** — всё через реестр действий с флагом `allowInTerminal`; `Ctrl+W` обязан доходить до PTY (T50, запрет «нельзя ломать»);
- потенциально: навигация по дереву стрелками вверх/вниз, сплиты, закрытие вкладки — нигде не специфицированы (дыра для макета).

---

## 6. ЧЕГО НЕТ, НО ЗАЯВЛЕНО

**Из плана (docs/09, контур M1–M2):**
- **T32** — восстановление экрана: `pane_snapshot` → `xterm.write`, индикатор `truncated`, повторный fit.
- **T33** — таб-стрип + **сплиты в DOM**: дивайдеры с `ratio` (drag → `pane_resize`, debounce 16 мс), фокус панели, переключение вкладки не убивает PTY. *(Таб-стрип есть, сплитов нет.)*
- **T34** — фильтры/поиск/пины/алиасы/бакеты «ждут вас / работают / готово / неактивны», поиск по `preview`.
- **T35** — статусбар: модель, `tokenUsage`, `contextUsage`, лиза (pid), счётчик blocked, версии демона/RPC; при `Down` — «управление недоступно»; маркер «эвристика» видим.
- **T36** — `m1-check.sh` (не UI).
- **T39** — панель вложений (см. §2.3); **T41** — UX blocked (бейдж, клик → фокус, маркер эвристики, сброс ≤1 кадр); **T42** — лизы в UI («занята pid N», отказ/переиспользование).
- Сохранение раскрытия папок: `onToggleProject` объявлен, не подключён.

**M3 (RPC-контур):** T48 — health-баннер, версия сервера, индикатор RPC в статусбаре, три состояния; T46 — `interrupt/wait` субагентов (кнопки появляются только при RPC, при `Disabled` — `RpcExperimentalUnavailable`); M3 в целом: вложения получают модель/стоимость, баннер деградации, cross-check списка сессий.

**M4:** T50 палитра `Mod+K`; T51 уведомления при blocked + бейдж в трее (opt-in); T52 crash-recovery (панели `unowned`, авто-`--resume`).

**Из SPEC:** FR-5 (одобрения, эквивалентность ответа из оболочки), **FR-6** (менеджер пакетов: каталог, экран прав, валидатор, toggle), FR-7 (конфиг с diff/бэкапом, хуки с dry-run), FR-8 (бюджет и headless-прогоны); действия доски из FR-1: resume, continue, **fork, rename, pin, archive, delete, move, rewind** — из них в UI нет ни одного (поля `pinned`/`archived` в данных есть, но не управляются); поиск по названию и превью; системные уведомления при blocked (FR-3, опционально).

---

## 7. ЧЕМ ТЕКУЩИЙ UI СЛАБ (честный список)

1. **Статус — только цветная точка 8px.** Семь состояний + «эвристика» на одном кружке; Permission/Question неразличимы, Failed/Exited различаются только hover-title. Нет иконок, текста, пульса, формы — и это не работает при дальтонизме и без мыши.
2. **Сессия — мёртвая строка.** Ни одного действия: нет контекстного меню, нет pin/archive/rename/fork/delete, хотя поля `pinned`/`archived` в данных есть. Раскрытие папок не сохраняется (`onToggleProject` не подключён). Панель нельзя закрыть — у вкладки нет крестика.
3. **Всё сообщение об ошибках — одна перезаписываемая строчка внизу.** Ошибки не копятся, не закрываются, нет действия «повторить» (поле `retryable` есть в контракте — UI его игнорирует), LeaseConflict и смерть демона выглядят как любая другая ошибка.
4. **Нет «первого экрана продукта».** Placeholder — одна строка серого текста; ни поиска, ни кнопки «новая сессия», ни бакетов «ждут вас». Шапка сайдбара — только логотип-текст и бейдж режима; глобального поиска/командной строки нет.
5. **Информационная плотность и типографика «инженерные».** Системный шрифт 13px без шкалы, мета-строка слиплена в одну строку с ellipsis (модель/токены/вложения/превью конкурируют за ~200px), токены в формате «345k t», диагностическая dev-строка (dpr/chunks/bytes) живёт в футере, ru-тексты перемешаны с mono-идентификаторами (`t7:0`, pid) без иерархии. Пустые значения рисуются как «—» вперемешку с данными.

Дополнительно: нет ни одной иконки (только текст `▸` и `●`); тема только системная, переключателя нет; нет скелетонов/состояний загрузки (открытие панели может занимать время — UI просто ждёт); заблокированная сессия никак не выделяется при скролле (нет закрепления наверху/глобального счётчика «N ждут»).

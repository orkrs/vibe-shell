# 07. Модель рабочего пространства: папка → сессия → вкладки → вложения

**Статус:** предложение (design), не реализовано
**Дата:** 2026-12-02
**Основано на:** разбор установленной Orca 26.x (`/opt/stably-orca/resources/app.asar`, `~/.config/orca/**`) + первый раунд скаутов по живому `vibe 3.2.0`

Замысел: **папка (проект) → несколько сессий → у каждой сессии вкладки → субагенты как вложения сессии**. Базовый концепт берём у Orca, но перекладываем на ограничения Vibe, а не копируем.

---

## 1. Что реально у Orca (проверено по коду и данным)

| Уровень | Как названо | Факт |
|---|---|---|
| Диск | `repo` | `{id, path, displayName, kind:"folder"\|"git", gitRemoteIdentity}` — домен `repos` в `profiles/local-default/profile-state.db` |
| Группа сайдбара | `project` | `id = "repo:<repoId>" \| "github:owner/repo"`, `displayName`, `sourceRepoIds[]` — домен `projects`. **Единица навигации — не проект** |
| Единица навигации | `workspace` = worktree | `worktreeId = repoId::/path[::workspace:<uuid>]` (`out/shared/workspace/identity/workspace-scope.js:12`); у каждого своё дерево вкладок и свой статус (`todo\|in-progress\|in-review\|completed`) |
| Раскладка | tab groups | бинарное дерево `{type:'leaf',groupId} \| {type:'split',direction,first,second,ratio}` (`out/shared/workspace-layout/tab-groups/tab-group-layout-tree.js:13-19`) |
| Вкладка | `tab` | `contentType` из 10: `terminal, editor, diff, conflict-review, check-details, git-graph, agent-session, browser, simulator, room` (`tab-types.js:6`) |
| Панель | `pane`/leaf | `paneKey = "<tabId>:<leafId>"` (`out/main/chunks/stable-pane-id-BxiJjFa5.js:2`) |
| Сессия агента | отдельная запись | **не вкладка**: `record.location.workspaceId` + `workspaceKind` (`shared/agent-session/lifecycle/agent-session-record.js:129,136`), переживает закрытие вкладок (`sleepingAgentSessionsByPaneKey`, `workspace-session-schema.js:154`) |
| Субагенты | строки журнала | `journal_items.subagent_row / subagent_group_key / producer_parent_ref` — не вкладки и не узлы дерева |
| Мост к resume | `provider_links` | `agent-identities.db(execution_host, agent, provider_session_id, orca_session_id)` |
| Хранение | документный store | `profile_state_documents(domain PK, payload JSON, revision)` — 35 доменов вместо реляционной схемы |

Полезное из UX-слоя: палитра `Mod+K` по всему, реестр действий с флагом `allowInTerminal` (иначе PTY съедает хоткеи), точки статуса `working | unread | seen | idle`, бейдж «N need you», дашборд-попаут с бакетами «Ждут вас / Работают / Готово / Неактивны», счётчик «N дочерних агента» на карточке.

Рантайм (важно для FR-2): живучесть у Orca — **три** механизма, а не один: отдельный демон `orcad` (сокет `daemon-v62.sock` + token + pid + lock `{pid,linuxStartTicks,bootId}`), systemd-скоуп **на панель** с `OOMPolicy=continue` (OOM одной панели не убивает остальные), и снапшот **на стороне демона** (бюджет 2 MiB, честный `unavailable: no-serializable-buffer | pending-output-overflowed`). PTY-протокол: magic `0x74`, чанк 48 KiB, окно 512 KiB→2 MiB, ACK каждые 192 KiB / 4 мс, `SetOutputPaused` + `PausedOutputDropped` при медленном рендере.

---

## 2. Целевая модель vibe-shell

```
Папка (project)                      ← единица навигации №1, ключ = cwd сессии
└── Сессия (vibe session_id)         ← единица навигации №2 и единица сохранения
    ├── вкладка «Терминал»           ← единственная, владеющая PTY (настоящий TUI)
    ├── вкладка «История»            ← read-only: journal/chunks
    ├── вкладка «Субагенты»          ← read-only: child-* + identity.parent_session_id
    ├── вкладка «Одобрения»          ← RPC/OSC 7501 blocked
    ├── вкладка «Пакеты»             ← локальные плагины/скиллы сессии
    └── вложения (субагенты)         ← карточки-дети, раскрываются из сессии
```

**Инварианты (это и есть адаптация):**

- **И1. Одна сессия = один PTY.** Вкладки сессии, кроме терминальной, — *представления* (view), а не процессы. У Orca вкладка «Editor»/«Terminal» — отдельный PTY; нам это запрещено не-целью «не перерисовывать транскрипт».
- **И2. Субагент — вложение сессии, а не соседняя сессия в папке.** В сайдбаре папки видны только корневые сессии (`identity.depth == 0`); дети живут внутри родителя строкой-счётчиком с раскрытием. Ровно так Orca поступает с fork: «ответвление появится отдельным рабочим пространством, без вложения», а детей показывает счётчиком `card.subagents`.
- **И3. Глубина вложенности = 1.** У Vibe дети не спавнят детей (в данных — 8 корней × 91 ребёнок, `depth` только 0 и 1). Дерево строим на один уровень, без рекурсивного UI.
- **И4. Вложение не создаётся вручную.** Кнопки «заспавнить субагента» нет — только interrupt / открыть / ждать. Это model-facing, подпись в UI обязательна.
- **И5. Раскладка — дерево сплитов с `ratio`, не сетка.** Причина техническая: ratatui-TUI ломается от произвольного resize сетки; дерево даёт предсказуемый SIGWINCH.
- **И6. Состояние сессии не хранится в UI.** Источник — `~/.vibe` + OSC 7501; UI-база только кэш. У Orca наоборот: layout в `workspaceSession`.

**Раскладка окна:** слева дерево `папка → сессии` (+ Pinned, фильтр «ждут ввода», архив), центр — таб-стрип активной сессии + сплиты, справа — контекстная панель (`Субагенты`, `Одобрения`, `Пакеты`), снизу — статусбар (`tokenUsage`, `contextUsage`, модель, лиза, `--max-price`).

---

## 3. Отображение статусов

| Состояние | Источник | Отображение |
|---|---|---|
| работает | `listing-summary.status.type=running` / OSC 7501 `working` | жёлтая точка, спиннер на карточке |
| простой | `idle` | нейтральная точка |
| упал | `failed` + `status.message` | красная метка «упал» |
| **ждёт одобрения** | **только** OSC 7501 `blocked:kind=permission` | бейдж «нужен ответ» + счётчик на папке |
| ждёт ответа на вопрос | OSC 7501 `blocked:kind=question` | то же |
| без заголовка | `title == null` (95 из 99 сессий) | первая строка `preview` как имя |

Из файлов `blocked` не выводится никогда (`status.type ∈ {idle, running, failed}`) — это зафиксировано первым раундом скаутов. Поэтому бейдж «ждёт вас» работает только при живом PTY, и это надо писать в UI честно, а не подделывать.

---

## 4. Хранение в оболочке (SQLite, своя БД)

Документный store Orca (`domain → JSON payload`) не копируем: у нас 3 сущности и нужен поиск.

```sql
projects(path TEXT PK, name TEXT, sort_order INT, pinned INT, added_at TEXT);
sessions(session_id TEXT PK, project_path TEXT, alias TEXT, pinned INT, archived INT,
         last_seen_at TEXT, state_cache TEXT, tokens_cache TEXT, model TEXT,
         title_source TEXT);                       -- title часто NULL, берём из preview
session_tabs(id TEXT PK, session_id TEXT, kind TEXT, position INT, split JSON);
session_layout(session_id TEXT PK, tree JSON);       -- {type:'leaf'|'split',ratio}
subagents_cache(parent_session_id TEXT, child_session_id TEXT, agent_name TEXT,
                agent_type TEXT, state TEXT, updated_at TEXT);  -- из child-* + journal
screen_snapshots(session_id TEXT PK, rows INT, cols INT, ansi BLOB, taken_at TEXT);
```

`subagents_cache` нужен потому, что `meta.json.child_sessions` на практике пуст, а имя/тип ребёнка есть только в `subagents-closed.jsonl` (и только о закрытых). Живой ребёнок опознаётся по каталогу `unified/child-*` + `identity.parent_session_id`.

---

## 5. Что перенять у Orca

1. Папка как группа, сессия как единица навигации — но у нас **папка первична** (у Orca проект только заголовок группы).
2. Реестр действий + палитра `Mod+K` + флаг `allowInTerminal` на каждом хоткее.
3. Дерево сплитов с `ratio` и «выровнять панели».
4. Бейдж «N need you» на карточке и на свёрнутой папке; счётчики в дашборде.
5. Счётчик «N дочерних агента» с раскрытием вместо вечного дерева.
6. Конфигурируемый статусбар — дешёвый способ вынести токены/бюджет без споров о месте.
7. Из рантайма: демон + снапшот на стороне демона + кредитные окна, `SetOutputPaused` при медленном рендере; обойтись 8 opcode из 20.

## 6. Что не переносить

1. **Парковку/сон терминалов** (`pressure|liveCap|deadline|paused`, `agent_finish_dropped` ×217 в логах) — лечит проблему Electron с десятками спящих PTY, у нас её не будет.
2. **Терминологическую кашу** `worktree / workspace / space / board / activity`. Наш словарь один: папка → сессия → вкладка → панель → вложение.
3. **Пять уровней настроек карточки** (`cardLayout`, `cardProperties`, `cardDisplay`, `agentActivityLayout`, 9 фильтров) — оставить «компактно/подробно» + фильтр «только ждущие».
4. **Один демон, а не два** (`orcad` + `daemon-entry`) и без 128 потоков/8 MiB окон: это для paired-mobile.

---

## 7. Отличия от Orca и их причины

| Отличие | Почему |
|---|---|
| Сессия владеет PTY, вкладки — представления | своя не-цель: не перерисовывать транскрипт, не писать второй агентский цикл |
| Проект = единица навигации | у Vibe сессия = каталог, `metadata.cwd` уже есть; группировка бесплатна |
| Глубина вложений = 1 | в данных Vibe детей-внуков нет; рекурсивное дерево было бы враньём |
| Вложения не создаются вручную | документированное поведение Vibe: спавнит только модель |
| Состояние — снаружи UI | иначе конфликт «двух правд» с лизами `active/<id>.lock` |
| Резюмируемость Vibe лучше, чем у Orca | Orca знает 26 агентов в `RESUMABLE_TUI_AGENTS`, `mistral-vibe` там нет — у нас `vibe --resume <id>` документирован |

---

## 8. Открытые вопросы

1. **Привязка RPC к сессии.** На инициализированном, но не привязанном канале `config/*`, `session/subagents/*`, `session/turn/enqueue` отвечают `conflict`. Значит вкладка «Субагенты» и «Пакеты» требуют `session/resume` — то есть упираются в лизинг (Q1). Пока не решено: fallback на файлы (доска работает, вложения — без модели/стоимости).
2. **Две сессии в одной папке одновременно** — нужен ли свой инстанс `vibe --worktree NAME` на сессию или одна на папку.
3. **Кто владеет PTY при закрытии окна:** демон (модель Orca) или `setsid`-процесс с сохранением снапшота. Решается спайком №2.
4. **Нужен ли `Mod+K`-палитр по первой строке промпта** — это чтение `preview`, приватность решает пользователь.

## 9. Что это меняет в SPEC

- §8 «Архитектура»: добавить уровень «модель рабочего пространства» перед тремя плоскостями.
- FR-1: карточка сессии = узел дерева `папка → сессии`; добавить вложения как отдельный список внутри сессии.
- FR-4: явно «глубина 1, только чтение файлов как fallback, interrupt через RPC».
- FR-2: три механизма живучести вместо одного «демона».
- Новый риск: **OOM одной панели** (у Orca снят systemd-скоупом на панель; у нас пока не снят).

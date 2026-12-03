# Фикстуры `tests/fixtures/vibe/` (T27)

Снято **только чтением** с реального `~/.vibe/logs/session` скриптом
`scripts/harvest-fixtures.sh` и анонимизировано. Руками эти файлы не правятся:
повторная сборка — тот же скрипт, проверка — `scripts/check-fixtures.sh`.
Источник истины по форматам — `docs/08-verified-facts.md` §1.

## Что здесь лежит

| Файл / каталог | Что это | Кто использует |
|---|---|---|
| `listing-summary.root.json` | корневая сессия: `summary_version`, `entry.{session_id,key,session,metadata,identity}` | T04 (summary), T07 (board) |
| `listing-summary.child.json` | дочерняя сессия: `identity.kind=subagent`, `depth=1`, `parent_session_id` = корень выше | T04, T06, T07 |
| `meta.root.json` | `meta.json` корня (ключи по факту §1); `child_sessions` пуст намеренно — он пуст и в реальных данных | T06 |
| `subagents-closed.jsonl` | закрытые вложения корня, `instructions` = `null` | T06, T37 |
| `lock.json` | `active/<id>.lock.json`: `{acquired_at, lease_version, process_id, session_id}`; `process_id` = `FIXTURE_DEAD_PID` (999999) — живого pid машины в фикстурах нет | T05 |
| `untouched.marker.sample` | **формат** маркера дерева (см. ниже) — снимок самого `harvested/`, поэтому пути относительные | парсер маркера, T27 |
| `osc7501.bytes` | **реальный** поток `vibe 3.2.0` в PTY: OSC 11/4, XTVERSION, DA1, alt-screen, mouse, bracketed paste, `ESC]0;Vibe BEL`, `ESC]7501;? ST`, `ESC]7501;state=idle:app=vibe ST` | T08 (сканер OSC), T10 (reducer) |
| `osc7501.synthetic.bytes` | **синтетика** по формату факта §3: idle → working (`msg=<base64>`, дважды) → done → `blocked:kind=permission` → `blocked:kind=question` → error → idle, плюс заголовки OSC 0 | T08, T10 |
| `vibe-frames.bin` | **реальный** поток: первые 10 036 байт того же прогона (экран TUI) — эталон `screen_text` | T09 |
| `harvested/` | дерево-доска: `logs/session/{unified,active,CURRENT}` + `manifest.json`. 4 проекта, 10 корневых сессий | T21, T26 |
| `harvested-subagents/` | дерево одного родителя: 1 корень + 48 вложений (`meta.json` только у корня) | T37, T39 |

`harvested*` — это **vibe home**, а не каталог сессий: `VibeStore::open(<каталог>)`
ждёт внутри `logs/session/…` (контракт §4.2 `open(vibe_home)`). Внутри только те
файлы, которые крейт читает; `journal/`, `chunks/`, `history-index/` не включены
намеренно — их чтение запрещено SPEC §5.

## Анонимизация (обязательна, проверяется скриптом)

| Поле | Правило |
|---|---|
| `session_id`, `root_session_id`, `parent_session_id`, `*SessionId` | `uuid` → `sha256("vibe-shell-anon-v1:session:<id>")` в форме uuid; `child-<hex>` → `child-<24hex>` |
| `metadata.cwd`, `origin_directory`, `environment.working_directory`, `repository_root` | по частоте: `/home/user/project`, `/home/user/project-2`, … ; `/tmp` сохраняется как есть |
| `preview`, `title` | нейтральный текст (≤ 60 символов) или `null` — реальных промптов нет |
| `instructions` (субагенты) | `null` |
| `status.message` у `failed` | нейтральный текст |
| `*_digest`, `current_sha256`, `manifest_sha256` | `sha256("vibe-shell-anon-v1:digest:<значение>")` |
| id внутри других строк (`activeTurnId = "child-…:turn:2"`) | встроенный id заменяется по той же карте |
| `username` | `user` |
| `completion_catalogue.endpoint` | `https://api.example.invalid/v1/models` |

## Терминальные фикстуры (переданы крейтом TERM, T08–T10)

Сняты владельцем `crates/vs-termstate/` и **скопированы сюда без изменения содержимого**:
sha256 совпадает с копиями в `crates/vs-termstate/tests/fixtures/` (проверка — `cmp`).

| Файл | Тип | Как получен | sha256 | Размер |
|---|---|---|---|---|
| `osc7501.bytes` | **реальный** | `vibe 3.2.0` в PTY (80×24, `TERM=xterm-256color`, `COLORTERM=truecolor`, `HOME=/tmp/vh`), префикс прогона: управляющие запросы, alt-screen, `ESC]0;Vibe`, `ESC]7501;?`, `ESC]7501;state=idle:app=vibe` | `cdfcb4cb…62c0f9` | 9 478 Б |
| `osc7501.synthetic.bytes` | **синтетика** | собрано вручную по формату факта §3: переходы `idle → working(msg=<base64>) → done → blocked:permission → blocked:question → error → idle`, дедуп `working` дважды, заголовки `Vibe` / `>> Vibe` / `? Vibe` | `5f7e0c3e…a1364ceb` | 381 Б |
| `vibe-frames.bin` | **реальный** | первые 10 036 байт того же прогона: экран TUI, `Initializing…`, `accept edits` | `1435194d…3e35a1d` | 10 036 Б |

Почему часть синтетическая: переходы `working`/`done`/`blocked` в реальном потоке требуют
живого хода модели (сеть и креды) — это сценарий SP-4, а не зона TERM. Прогон шёл с
подменённым `HOME=/tmp/vh`, поэтому в `~/.vibe` не записано ни байта.

В байтах нет путей пользователя, ключей, `session_id` и содержимого сессий: только
управляющие последовательности и экран TUI. Проверка в `scripts/check-fixtures.sh`:
файлы на месте, непустые, содержат настоящий `ESC]7501;`.

Страховочный проход вычищает значения с признаками секретов (`sk-…`, `ghp_…`,
`Bearer …`, ключи и заголовки авторизации) и любой домашний каталог, кроме `/home/user`.
Всё это детерминировано: повторный harvest даёт те же байты.

## Инварианты, на которые можно опираться в тестах

* `status.type` в файлах — только `idle | running | failed`; `blocked` не бывает
  никогда (факт §1, инвариант §4.2 модели).
* `identity.kind` — только `root | subagent`, `depth` — `0 | 1`.
* `harvested/` содержит ровно 4 проекта и 10 корневых сессий; дети туда не попадают
  (И2: `subagent_ids` родителя, а не проект).
* `harvested-subagents/` — 1 родитель и 48 детей, у всех `parent_session_id`
  указывает на родителя дерева.
* `process_id` во всех `lock.json` — `FIXTURE_DEAD_PID = 999999` (`scripts/lib/vibe_anon.py`):
  живых pid машины сбора в фикстурах нет, поэтому `LeaseState` в тестах не зависит от того,
  что запущено рядом. «Живой pid» тест берёт у своего процесса, мёртвый/пустой лиз
  конструирует сам (T05); фикстуры дают только реальную форму записи.
* `metadata.active_model` / `agent_name` у детей `null`, у корней заполнены.

## Маркер дерева и `check-vibe-untouched.sh`

Маркер — `путь + тип + размер + mtime_ns + sha256` для каждого файла
`~/.vibe/logs/session/**`, строки вида `f\t<sha256>\t<size>\t<mtime_ns>\t<path>`,
каталоги — `d\t<path>`. В шапке есть строка `# live: <session_id>=<pid>,…` — живые
лизи на момент снимка: их изменения при сверке считаются объяснимыми. Пути **относительные** (`logs/session` — корень), поэтому
светить домашний каталог нечем.

Постоянная база живёт вне репозитория (`$XDG_STATE_HOME/vibe-shell/untouched.marker`,
переопределяется `VIBE_SHELL_STATE` / `VIBE_SHELL_UNTOUCHED_MARKER`): в ней реальные
id сессий, и в git они попадать не должны. `untouched.marker.sample` — только
демонстрация формата, он снят с самого `harvested/`.

Проверка: `./scripts/check-vibe-untouched.sh` — сверяет и падает, печатая
`ADDED / REMOVED / MODIFIED / TOUCHED` с путём и деталями. Чтение файлов не меняет
ни mtime, ни sha256, поэтому расхождение = кто-то писал.

## Пересборка

```bash
./scripts/harvest-fixtures.sh      # читает ~/.vibe, пишет сюда + постоянный снимок дерева
./scripts/check-fixtures.sh        # структура, форма id, анонимность, объёмы, lock-pid, OSC-байты
./scripts/check-vibe-untouched.sh  # наших записей под ~/.vibe нет (живые сессии объяснимы)
./scripts/m0-check.sh              # гейт M0 целиком
```

Гейт «до/после прогона» — двумя вызовами:

```bash
./scripts/check-vibe-untouched.sh --snapshot /tmp/pre.marker
# ... прогон ...
./scripts/check-vibe-untouched.sh --compare /tmp/pre.marker
```

Без реального `~/.vibe` harvest откажется работать (код 2), а `check-vibe-untouched.sh`
напечатает `SKIP` и выйдет с 0 — как live-тесты без `VIBE_SHELL_LIVE=1`.

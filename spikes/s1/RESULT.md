# SP-1. Лизинг `vibe --resume X` (PTY) ↔ `vibe-app-server` (Q1) — **VERDICT: GO**

Дата: 2026-12-02. Владелец: SPIKE-A. Вопрос: делят ли PTY-панель и RPC-канал один
`session_id`, и ломает ли один другого (docs/09 §5.1, docs/03 §5, спайк №1).
Окружение: `vibe 3.2.0`, `vibe-app-server` (Python, `vibe.app_server.stdio`), Linux.
Всё на **копии** home: `rsync -a ~/.vibe/ /tmp/sp1-vibe/`, `VIBE_HOME=/tmp/sp1-vibe`.
Модели промптов не отправлялось: PTY только поднимался, RPC — handshake/list/lease/states/resume.
Артефакты: `logs/` (сырые байты PTY, транскрипты JSON-RPC), `pty_probe.py`, `rpc_probe.py`, `run.sh`.

## Вердикт

**GO** по критерию §5.1 (б): сосуществование детерминировано и асимметрично.
Лиз ровно один, держит его процесс `vibe-app-server`; вторая сторона получает
**мгновенный отказ с текстом**, никто не умирает, лиз не перехватывается.
Правило для плана: **один владелец на сессию** (PTY-панель); RPC-канал в v0.1 —
только read-only методы, `session/resume` для сессии с живой панелью запрещён в `AppCore`.

## Факты (все получены запуском)

**Ф1. Копия home теряет лизы (важно для vs-store).**
`rsync -a ~/.vibe/ /tmp/sp1-vibe/ && ls /tmp/sp1-vibe/logs/session/active | wc -l` → `90` (45 пар
`.lock`+`.lock.json`); после первого же старта `vibe` в копии → `ls … | wc -l` = `0`,
остаётся только `.registry`. Живость лиза определяется **flock**, а не `process_id`
из `.lock.json`; скопированные лизы мертвы и вычищаются.

**Ф2. Лиз держит не TUI, а его дочерний app-server.**
`ps -eo pid,ppid,cmd` → `307417 vibe --resume 1b99688f-…` (TUI) и `307470 307417 vibe-app-server`;
`active/1b99688f-….lock.json` = `{"acquired_at":"2026-12-02T17:29:59.133Z","lease_version":1,"process_id":307470,…}`;
`ls -l /proc/307470/fd` → `16 -> /tmp/sp1-vibe/logs/session/active/1b99688f-….lock`.
То же на живом home: 4 × `vibe --yolo` + 4 × `vibe-app-server` (ppid = TUI), все лизы принадлежат app-server'ам.

**Ф3. PTY-панель поднимается предсказуемо, модели ничего не уходит.**
`VIBE_HOME=/tmp/sp1-vibe python3 pty_probe.py --timeout 75 --marker '\x1b]7501;state=' -- vibe --resume <id>`
→ `{'marker_seen': True, 'marker_at_s': 7.78, 'rc': 0}` (4 замера: 7.78 / 7.29 / 6.35 / 7.91 с);
в потоке `ESC]7501;state=idle:app=vibe ESC\`, `ESC]0;Vibe BEL`, alt-screen, синхро-вывод `?2026h`;
сам vibe шлёт запрос `ESC]7501;?` — мы на него **не отвечали**. `EOF` до таймаута нет (TUI живёт).
Новых каталогов `unified/*` не появилось (`119` в home / `118` в копии — до и после).

**Ф4. RPC видит чужой лиз до всякого resume.**
`session/lease/subscribe` при живой панели →
`{"held": [{"sessionId": "1b99688f-1ece-1680-c2fe-86255d989096", "leaseHolder": {"processId": 307470}}]}`;
без панелей → `{"held": []}`. Гейт можно строить **до** попытки открытия.

**Ф5. Главный факт: детерминированный отказ при живом PTY (порядок «сначала PTY»).**
`session/resume {"sessionId":"1b99688f-…","historyLimit":1}` →
```
{"code":"conflict","message":"Session is already open: 1b99688f-1ece-1680-c2fe-86255d989096",
 "data":{"harnessCode":"session_busy","details":{"session_id":"1b99688f-…","process_id":307470}}}
```
Ответ < 1 с, панель не затронута, `.lock.json` остался с `process_id 307470`.

**Ф6. Обратный порядок: RPC держит лиз, панель открывается «вхолостую».**
`session/resume 87a2b4d5` → `active/87a2b4d5-….lock.json` = `{"process_id":311425,…}` (наш app-server).
Затем `vibe --resume 87a2b4d5` в PTY: TUI поднялся (маркер 6.35 с, `rc=0`, жив), сессия загружена,
но на экране `✕ Error: This session is open in another Vibe process. Close it there to continue here.`
Лиз **не перехвачен** (`process_id` остался `311425`). Т.е. жёсткого отказа нет: панель открывается,
но работать в ней нельзя — это надо ловить в UI, а не надеяться на код возврата.

**Ф7. Уведомления о лизах доходят push-ом; статусы без turn'а — нет.**
Подписка (лиз `held: []`) → старт чужого PTY →
`session/lease/updated {"sessionId":"54af3dd3-…","leaseHolder":{"processId":314264}}`,
`session/lease/updated {"sessionId":"6581b3df-…","leaseHolder":{"processId":314264}}` (эфемерная сессия TUI, каталога `unified/` у неё нет),
затем оба `{"…","leaseHolder":null}` после выхода. `session/states/subscribe` → `{}` и **0** уведомлений
за 40 с (`session/list.status` панели = `idle`: файловый статус, turn не запускали).
Вывод: «ждёт ответа» по-прежнему только OSC 7501 живой панели (DoD-6 не меняется).

**Ф8. Выход PTY освобождает лиз — дальше RPC работает.**
После выхода панели `session/resume 54af3dd3` → `{"lastEventId":2005,"state":{"format":"vibe.public-session-state/v1",
"eventId":2005,"session":{…"status":{"type":"idle"},"model":"mistral-large-4-0","reasoningEffort":"medium"…}}}`,
`session/lease/subscribe` → `{"held":[{"sessionId":"54af3dd3-…","leaseHolder":{"processId":316166}}]}` (свой pid).
Зависших/осиротевших блокировок не остаётся; уведомление `runtime/updated` пришло после resume.

**Ф9. Две ловушки wire-протокола (для vs-rpc).**
(а) `initialized` **обязан** иметь `params`: без него сервер падает —
`pydantic_core.ValidationError: Notification.params Field required`, клиент получает `BrokenPipeError`;
работает `{"jsonrpc":"2.0","method":"initialized","params":{}}`.
(б) имена параметров **camelCase**: на `{"session_id":…,"history_limit":1}` —
`{"code":"invalid_params","message":"Invalid request parameters","data":{"errorCount":3,"issues":[{"path":["sessionId"],"message":"Field required"},{"path":["session_id"],"message":"Extra inputs are not permitted"},{"path":["history_limit"],"message":"Extra inputs are not permitted"}]}}`.
Уточнение к факту §2: `initialize` вернул `{"serverInfo":{"name":"vibe-app-server","version":"3.2.0"},"processId":…,"platformCredentials":false}` — поля `cliAuthMechanism` в ответе **не было**.

## Что это значит для задач

- **T22 (`open_session` + `LeaseConflict`).** Гейт реализуем и нужен: перед открытием панели читаем
  `session/lease/subscribe` (или `active/<id>.lock.json` + `ps`) → чужой живой pid ⇒ `ProblemCode::LeaseConflict`
  с текстом «сессия открыта в другом процессе»; свою панель на такую сессию не открываем (иначе Ф6:
  TUI поднимется и покажет баннер, а пользователь будет думать, что можно печатать).
  Гонки нет, пока лиз создаём только мы и только панелью.
- **T42/T44 (Плоскость 2).** `session/list`, `session/lease/subscribe`, `session/states/subscribe` **разрешены**
  при живой панели (Ф4, Ф7) — это честный read-only режим с реальными данными. `session/resume` — запрещён,
  ответ известен дословно (Ф5). Всё, что требует привязки (`session/turn/enqueue`, `config/*`, `session/subagents/*`),
  остаётся за `conflict: Start, resume, or continue a session before using this method` (факт §2) — FR-5 остаётся вырезанным.
- **vs-rpc.** `initialized` всегда с `params: {}`; поля camelCase; ошибка `conflict` разбирается в `LeaseConflict`
  по `data.harnessCode == "session_busy"` + `data.details.process_id` (не по тексту).
- **DoD-6** не меняется: `blocked` только из OSC 7501 панели (states-канал молчит без turn'а — Ф7).

## План Б (уточнённый, если политика окажется недостаточной)

1. **Один владелец — панель.** RPC-канал без `session/resume` вообще: только `session/list`,
   `session/lease/subscribe`, `session/states/subscribe`. Вложения/стоимость — из файлов (`FilesOnly`),
   `interrupt` скрыт. Это и есть v0.1 по плану; SP-1 подтверждает, что так и надо.
2. **`session/resume` разрешён только для сессии без панели** (M3, вложения): после resume лиз держит наш
   app-server, панель для этой сессии не открывается до `session/stop` — иначе получим Ф6 (панель-пустышка).
3. **Карта владения в `AppCore`:** `session_id → Owner::{Pane(pid)|Rpc(pid)|None}`; владелец ставится из
   `lease/subscribe`, а не из наших намерений. Панель, чей id занят `Owner::Rpc`, не открываем
   (кнопка «перехватить» = `session/stop` + `--resume`).
4. **Фолбэк без RPC:** `VIBE_SHELL_RPC=off` — дерево, панели, статусы полностью работают (Ф3, Ф7 без RPC).

ADR-0005 (черновик одной фразой): *владелец сессии — тот, кто держит `active/<id>.lock` (flock);
shell держит не более одного владельца на `session_id`; RPC-resume при живой панели запрещён,
отказ отдаётся как `ProblemCode::LeaseConflict` с `process_id` держателя.*

## Воспроизведение

```
SRC=~/.vibe COPY=/tmp/sp1-vibe ./run.sh          # A..E, ~4 мин, ничего не пишет в ~/.vibe
./run.sh A                                        # только подъём PTY (10 с)
```
Сценарии: A — PTY на свободной сессии; B — PTY держит лиз, RPC resume (Ф5); C — RPC держит лиз,
затем PTY (Ф6); D — уведомления `session/lease/updated` (Ф7); E — resume после выхода PTY (Ф8).

## Открытые вопросы (Γ, запуском не проверено — сознательно)

1. Отказывает ли TUI в **вводе** при Ф6 (баннер есть, но нажатия мы не эмулировали: любая отправка
   могла уйти в модель — запрет задания). Проверить отдельно на сессии с фейковым провайдером.
2. Форма `session/states/changed` (нужен реальный turn) — это SP-5, не SP-1.
3. `6581b3df-…`: эфемерная сессия TUI без каталога в `unified/`, но с лизом — при построении доски
   такие лизы игнорировать (нет `listing-summary.json`).

## Чистка

Все процессы с `VIBE_HOME=/tmp/sp1-vibe` завершены (`pgrep -f 'vibe --resume|vibe-app-server|pty_probe|rpc_probe'`
+ сверка `/proc/<pid>/environ`): pids, поднимавшиеся в опытах, — 305968, 307415/307417/307470, 310159,
310757, 311422/311424/311425, 312025, 313607/313610, 314206/314264, 316166, 318711, 320098/320101, 320126, 320582.
Живые `vibe --yolo`/`vibe-app-server` пользователя (192919/192927, 197551/197559, 248702/248711, 254880/254890)
и чужие спайк-процессы (`/tmp/sp3`) не трогались. `~/.vibe` только читался (`rsync`), лизов по тестовым
сессиям (`1b99688f`, `87a2b4d5`, `54af3dd3`) в нём не появилось.

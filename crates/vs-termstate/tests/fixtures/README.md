# Фикстуры vs-termstate (T08–T10)

Владелец каталога — TERM (`crates/vs-termstate/`). Каталог `tests/fixtures/vibe/` в корне
принадлежит ARCH, поэтому копии для ARCH перечислены ниже как `NEED-CHANGE` в отчёте.

## Происхождение

| Файл | Тип | Как получен |
|---|---|---|
| `vibe-frames.bin` | **реальный** поток | `vibe 3.2.0` запущен в PTY (80×24, `TERM=xterm-256color`, `COLORTERM=truecolor`) с `HOME=/tmp/vh`; первые 10 036 байт вывода, процесс остановлен по таймауту (факт §3) |
| `osc7501.bytes` | **реальный** поток | префикс того же прогона (9 478 байт): OSC 11/4, XTVERSION, DA1, alt-screen, mouse, bracketed paste, `ESC]0;Vibe BEL`, `ESC]7501;? ST`, `ESC]7501;state=idle:app=vibe ST` + начало экрана TUI |
| `osc7501.synthetic.bytes` | **синтетический** | собраны по формату факта §3: idle → working(`msg=<base64>`, дважды для дедупа) → done → `blocked:kind=permission` → `blocked:kind=question` → error → idle, плюс заголовки OSC 0 `Vibe`/`>> Vibe`/`? Vibe` |

Почему часть синтетическая: `working`/`done`/`blocked` в реальном потоке требуют живого хода
модели (сеть, креды) — это сценарий спайка SP-4 (владелец SPIKE-C), а не TERM. Ни одного
байта в `~/.vibe` при снятии не записано: прогон шёл с подменённым `HOME=/tmp/vh`.

Подтверждено снятием (дополняет факт §3):

1. `ESC]7501;?` vibe **сам** присылает при старте. Оболочка на него не отвечает — сканер
   только считает факт (`TerminalState::status_queries()`); writer'а у крейта нет вообще.
2. `ESC]0;Vibe BEL` приходит и повторяется (дедуп в reducer'е).
3. `ESC]7501;state=idle:app=vibe ST` приходит после `ESC]0;Vibe`.
4. Ни одного OSC 133 в потоке нет — подтверждает факт §3.

## Анонимизация

В фикстурах нет путей пользователя, ключей, `session_id` и содержимого сессий — только
экран TUI (`Mistral Vibe v3.2.0`, `/help`, `accept edits`, `Initializing…`) и управляющие
последовательности. Проверка: `grep -c '/home/' tests/fixtures/*` → 0.

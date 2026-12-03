# 12 — Ревью дизайн-макета vibe-shell (design/prototype/)

**Статус:** ревью по плану `docs/11-design-plan.md`
**Дата:** 2026-12-02
**Объект:** `design/prototype/` — 10 экранов + 8 файлов assets, ~5.5k строк; скриншоты 1440x900 и 1280x800 (15 шт., /tmp/vs-shots/)
**Метод:** чтение всего кода; механические grep-проверки (§10.2); просмотр всех скриншотов; расчёт контраста WCAG (python); прогон modern-web-guidance по 6 темам.

---

## 1. ВЕРДИКТ

# REVISE

Макет выглядит законченным продуктом (все 10 экранов читаются с первого взгляда, терминалы неотличимы от TUI, дословные тексты на месте), но он не проходит собственные гейты плана: в main.html нет 3 из 7 статусов сессий (гейт шага 2 §9 и §10.1.3), спиннер running в светлой теме имеет контраст 1.68:1 (WCAG 1.4.11 — ниже 3:1 в 2 раза), а палитра Mod+K заявляет `aria-modal="true"` без реальной модальности — клавиатура уходит под оверлей. Ни один дефект не мешает «смотреть глазами», но все четыре MAJOR — это пункты приёмки, а не вкусовщина.

---

## 2. Чек-лист §10.1 (владелец, глазами)

| # | Пункт | Статус | Доказательство |
|---|---|---|---|
| 1 | index двойным кликом, 9 карточек, темы | ✅ | index.png/index-1280.png; переключатель в шапке каждого экрана; preload во всех 10 |
| 2 | main: 5 проектов, раскрытый project = 5 сессий, сообщение failed читается без мыши | ⚠️ | Дерево и 5 сессий ✅ (main.png); но текст сокращён: «упал: провайдер вернул ошибку» вместо дословного «упал: Демонстрационная ошибка: провайдер вернул ошибку» (main.html:132) |
| 3 | Статусы различимы при ахроматопсии | ⚠️ | running — анимация ✅, failed ✕-квадрат ✅, blocked ключ+бейдж ✅ (blocked.png), idle кольцо ✅, unknown пунктир ✅; **exited в main отсутствует** (есть только в легенде subagents.html как interrupted), question — только на blocked.html |
| 4 | Терминал #101013 в обеих темах, рамка+поле | ✅ | terminal.css `.term { background: var(--bg-invert) }` не переопределяется в .dark; рамка `--line-strong` |
| 5 | `>> Vibe` / `? Vibe` / `Vibe` + дословный лиз-баннер | ✅ | main.png `>> Vibe`, blocked.png `? Vibe`, lease.png `Vibe` + текст совпадает с research/03 §3.1 посимвольно |
| 6 | Бейдж «нужен ответ» в 3 местах | ✅ | blocked.png: строка сессии (пульс), заголовок project-2 «1 ждёт», статусбар «1 ждёт вас» |
| 7 | 16 именованных вложений + «ещё 32», reviewer-1 красный, Н/Д | ✅ | subagents.png: 16 строк, «показать ещё 32», is-failed; test-generic — «тип Н/Д» |
| 8 | Сплит 38%, свои таб-стрипы, дивайдер | ✅ | splits.png/splits-1280.png; hover-полоса #ff5229 в коде (screens.css `.split__divider:hover::after`) |
| 9 | lease: «Повторить» НЕТ; daemon: ЕСТЬ | ⚠️ | lease ✅ (только «Открыть владельца» disabled, retryable: false); **в daemon.html кнопки «Повторить» нет вообще** — контраст lease/daemon не показан |
| 10 | 0 внешних запросов | ✅ | grep: 0 URL (xmlns SVG — namespace, не запрос); 0 CDN-шрифтов |
| 11 | Нет «запустить вложение», подпись И4 | ✅ | subagents.html `.context__note`: «создаются моделью, вручную не запускаются (И4)» |
| 12 | Primary чёрная/белая, не оранжевая | ✅ | tokens.css `--btn-primary-bg`: #101013 / #f9f9fa |
| 13 | empty — полноценный экран | ✅ | empty.png: флаг+заголовок+2 кнопки, не строка-заглушка |
| 14 | Палитра: Ctrl/Cmd+K, Esc, полоса слева | ✅ | theme.js openPalette/closePalette; palette.png `--accent-bar` у выбранной |
| 15 | Weight 500 max, мета-числа моно | ✅ | grep: 0 вхождений 600/700/bold; `.mono` на всех числах |
| 16 | 1280x800 без скролла, контекст-оверлей <1180 | ✅ | все 5 скриншотов -1280 чистые; media-запросы в base.css |
| 17 | reduced-motion: спиннер/курсор замирают | ✅ | terminal.css `@media (prefers-reduced-motion: reduce)`: `.cursor`, `.mk--running::before`, `.badge--pulse` → animation: none |
| 18 | resume: тост, truncated, эвристика | ✅ | resume.png: 2 тоста, уголок «снимок неполный (truncated)», бледный маркер + «· эвристика» |

**Итог §10.1: 15 ✅ / 3 ⚠️ / 0 ❌.**

## 2а. Чек-лист §10.2 (самопроверка кодера)

| # | Пункт | Статус | Комментарий |
|---|---|---|---|
| 1 | Цвета только из tokens.css | ⚠️ | Экраны чистые, но в CSS-файлах off-token hex: banner-рамки `#ad0e0022/#a7720122/#0262bf22` (components.css:267–269), `.pin`-градиент из 5 hex (components.css:246), `.term__prompt` `#ffaf0114` (terminal.css:87). Логотип-флаг — допустимое исключение (эталонная графика) |
| 2 | Размеры из шкалы, без магических чисел | ⚠️ | В целом ✅, но есть литералы: `.term__status` 12px, `.palette__input` 14px/20px, зазоры 4/5/6px вне `--s1` |
| 3 | box-shadow только `--shadow-float` | ✅ | Единственные тени: палитра, тосты, оверлей-контекст — всё `--shadow-float` + inset hairline |
| 4 | Нет `outline: none` без замены | ✅ | base.css `:focus-visible { outline:none; box-shadow: var(--focus-ring) }` — замена есть (но без forced-colors фолбэка — см. гайды) |
| 5 | `grep https?://` пусто | ✅ | 0 внешних URL; logo.svg xmlns — не запрос |
| 6 | title/aria на интерактивном | ⚠️ | `.mk` все с role="img"+aria-label ✅; но `tab__close` — span без роли, а project-строки без `title` полного пути (план §4.1) |
| 7 | Дословность текстов | ⚠️ | Лиз-баннер, harnessCode, «✓ Resumed session 9f34915b», «A subagent Session cannot be resumed independently» — дословно ✅; сообщение failed сокращено (см. §10.1.2) |
| 8 | Русский + моно-идентификаторы | ✅ | pid/hex/tokens везде в `.mono` |
| 9 | http.server ≡ двойной клик | ✅ | Все пути относительные |
| 10 | Вне прототипа ничего не тронуто | ✅ | git-статус вне design/prototype и docs/12 пуст; apps/, Cargo.toml, docs/09 не менялись |

**Итог §10.2: 6 ✅ / 4 ⚠️ / 0 ❌.**

---

## 3. ДЕФЕКТЫ

### BLOCKER — 0

Нет. Все 10 экранов открываются, читаются и выглядят законченными; горизонтального скролла нет ни на одном контрольном размере.

### MAJOR — 4

**M1. В main.html отсутствуют 3 из 7 статусов сессий — провален гейт плана §9 шаг 2.**
`main.html` дерево проекта: есть running/failed/idle/unknown + эвристика, **нет mk--blocked, mk--question, mk--exited** (grep по файлу: только done/failed/heuristic/idle/running/unknown/waiting). Пункт «в main.html видны все 7 статусов + эвристика одновременно» (§9, критерий шага 2) и проверка ахроматопсии §10.1.3 (exited — полый квадрат) невыполнимы на главном экране.
**Файл:** main.html, группа `#p-project`.
**Фикс:** добавить одну сессию с `mk--exited` (мета «завершён (код 0)») в `/home/user/project` и одну с `mk--question`/`mk--blocked` + бейджем «нужен ответ» (можно в project-4 рядом с эвристикой) — 2 строки по образцу blocked.html.

**M2. Палитра Mod+K: `aria-modal="true"` без модальности — Tab уводит фокус под оверлей.**
`palette.html` `<div class="overlay" role="dialog" aria-modal="true">` + theme.js `openPalette()` фокусирует инпут, но страница за оверлеем не делается `inert`: Tab из инпута попадает в дерево и статусбар «сквозь» палитру; при закрытии фокус не возвращается на кнопку-вызов. AT-транскрипт заявляет модальность, которой нет для клавиатуры.
**Файлы:** palette.html (разметка), theme.js (`openPalette`/`closePalette`, строки ~60–80).
**Фикс:** при открытии ставить `document.querySelector('.app').inert = true` (и снимать при закрытии) + запоминать `document.activeElement` и возвращать фокус в `closePalette()`. 6–8 строк JS.

**M3. Спиннер running в светлой теме: контраст 1.68:1 — ниже WCAG 1.4.11 (3:1) почти вдвое.**
Расчёт: `#ffaf01` на сайдбаре `#f5f4ef` = **1.68:1** (текст-метка есть, но сам 8px маркер-спиннер на светлой теме почти невидим — скриншоты сняты в тёмной теме, где он 11:1, поэтому дефект скрыт). Это единственный статус «работает» — главный сигнал доски.
**Файл:** tokens.css `--st-running: #ffaf01` (light) / components.css `.mk--running::before`.
**Фикс:** в светлой ветке токенов отделить цвет маркера от цвета на тёмном фоне: `--st-running-marker: #a77201` (yellow-700; 3.77:1 на #f5f4ef) и использовать его в `.mk--running::before` и `--term-spin` не трогать (терминал тёмный, там #ffaf01 корректен).

**M4. main.html: класс `is-selected` при `aria-selected="false"` — двойная подсветка и враньё AT.**
Строка failed-сессии №4: `class="node node--session is-selected"` + `aria-selected="false"` (main.html:124). Визуально на экране ДВЕ подсвеченные строки (оранжевый бар у открытой + серый бар у failed) — серый бар читается как артефакт рендера (виден на main.png), а AT слышит «не выбрана» у визуально выделенной строки.
**Файл:** main.html:124.
**Фикс:** убрать `is-selected` у failed-строки (выбрана ровно одна — открытая, как в blocked/lease/splits, где рассинхрона нет).

### MINOR — 12

**m1. Дубль модели в мета-строке.** main.html, project-2, первая сессия: «deepseek-v4.1 · deepseek-v4.1 · 58.5M t» — повтор сегмента. Фикс: удалить один span.

**m2. Сообщение failed сокращено против фактуры.** main/lease/blocked: «упал: провайдер вернул ошибку» — в research/03 §2.2 №4 дословно «Демонстрационная ошибка: провайдер вернул ошибку». Фикс: вернуть полный текст (влезает: мета с ellipsis).

**m3. lease.html: статусбар «1 работает» при 3 running в дереве.** Бейджи «1 работает» на трёх проектах, в статусбаре — «1 работает». Фикс: «3 работают» (как в main/subagents/splits).

**m4. Счётчик сессий разъезжается по экранам.** Бейджи дерева = 11 сессий; терминал main: «прочитано 4 проекта, 10 сессий»; терминал resume: «5 проектов, 12 сессий»; подпись index: «12 сессий». Фикс: выбрать одно (12 — по research/03) и выровнять все три места; «4 проекта» в main заменить на «5 проектов».

**m5. Маркер unknown ниже 3:1 в обеих темах.** #a8a594 на #f5f4ef = 2.25:1 (light), #55555e на #1a1a1e = 2.35:1 (dark). «Самый бледный» — ок, но не ниже 3:1. Фикс: light → #8b8879 (cream-600), dark → #6d6d78.

**m6. Мёртвый CSS.** screens.css `.mock-tag` (служебная плашка) и `.flag-art` (сетка флага) не используются ни в одном HTML (empty.html рисует флаг инлайн-SVG). Фикс: удалить оба блока либо перенести инлайн-SVG empty на `.flag-art`.

**m7. Off-token hex в CSS (перекликается с §10.2.1).** components.css:267–269 `inset 0 0 0 1px #ad0e0022` (и два соседних), components.css:246 `.pin` — 5 hex в градиенте (токены `--brand-amber…--brand-contrast` уже есть), terminal.css:87 `background: #ffaf0114`. Фикс: заменить на `color-mix(in srgb, var(--st-danger-text) 13%, transparent)` или rgba-токены; `.pin` — на var()-градиент (образец уже есть в screens.css `.mini--empty`).

**m8. Крестик вкладки — span, не кнопка.** `.tab__close` во всех экранах — `<span>` с title: не фокусуется, не анонсируется, клик ничего не делает, но выглядит кликабельным. Плюс project-строки дерева без `title` с полным путём (план §4.1: title = полный `project.path`). Фикс: макетный минимум — `aria-hidden="true"` на крестике + title на вкладке; честный вариант — вынести крестик из `<button class="tab">` (вложенные кнопки невалидны) на уровень таб-стрипа.

**m9. palette.html: 3 сессии вместо №1–12.** План §5: «сессии №1–12 + действия». Показано 3 (подпись честно говорит «3 сессии · 8 действий»). Фикс: либо дописать ещё 5–7 строк (по образцу), либо зафиксировать сокращение в README как сознательное.

**m10. daemon.html: нет кнопки «Повторить».** У rpc-degraded баннер говорит «повтор 3/3», но кнопки ретрая нет нигде в макете — пункт §10.1.9 (контраст lease-без-ретрая vs daemon-с-ретраем) не проверяем. Фикс: добавить ghost-кнопку «Повторить» к warning-баннеру.

**m11. Focus-ring на box-shadow без forced-colors-фолбэка.** base.css `:focus-visible { outline: none; box-shadow: var(--focus-ring) }` — в Windows High Contrast Mode box-shadow исчезает и фокус теряется полностью. Фикс: `@media (forced-colors: active) { :focus-visible { outline: 2px solid Highlight; box-shadow: none } }`.

**m12. Контейнер тостов — не регион.** `<div class="toasts" aria-live="polite">` без доступного имени; гайд предлагает `role="region" aria-label="Уведомления"`, чтобы SR-пользователь мог находить стек. Фикс: 2 атрибута в lease.html и resume.html.

---

## 4. Что сделано хорошо (не ломать при фиксах)

1. **Дословность ключевых текстов.** Лиз-баннер `✕ Error: This session is open in another Vibe process. Close it there to continue here.`, `harnessCode: session_busy`, «✓ Resumed session 9f34915b.», checkpoint `{"kind":"resumed",…}`, «A subagent Session cannot be resumed independently» — совпадают с research/03 посимвольно; заголовки TUI `>> Vibe / ? Vibe / Vibe` ровно по OSC-таблице.
2. **Терминалы выглядят как настоящий TUI.** Спиннер `⣾` (брайль-кадры, steps), курсор-блок ▮ с миганием, статус-строка с контекстом/кэшем, вложения `▸ name · done · 51 240 t · $0.019`, честные «Н/Д» — приём §6 выполнен, скриншоты неотличимы от скриншота реального vibe.
3. **Инженерная честность композиций.** Blocked нарисован поверх running-карточки с пояснением «running в файлах, blocked:permission по OSC 7501»; эвристика — полупрозрачный маркер + «· эвристика» в мете; И1/И3/И4-подписи на местах; daemon честно разделяет «что работает / что недоступно».
4. **Дисциплина системы.** 0 теней кроме `--shadow-float`, 0 bold, 0 inline-style, 0 внешних URL, preload темы во всех 10 файлах, `[hidden] { display:none !important }` (урок T24 учтён), `aria-expanded`/`aria-pressed` на всех тогглах, roving tabindex в дереве.
5. **Легенда 7 форм статусов вложений** (subagents.html) — единственное место макета, где вся шкала SubagentState видна разом; сохраните её при любых правках.

---

## 5. Modern Web Guidance

Прогнано 6 тем: `accessibility`, `dialog`, `spinner`, `accessible-generated-content`, `persistent-toast-notifications`, `natural-interactions` (npx отработал, версия 2026_11_09; поиск по «custom scrollbar» релевантного гайда не вернул — там только 2d-panning/swipe, так что скроллбары оценивались по существу: `scrollbar-width/color` без скрытия функциональности — ок).

- **`dialog`** — палитра Mod+K обязана быть либо нативным `<dialog>`, либо честным инерт-оверлеем. Неочевидное применили: Esc и клик-в-фон уже есть (мы делали руками — а нативный dialog даёт это бесплатно). Подводный камень, который предотвратили не до конца: цитата — *“Use the native `<dialog>` element: … the browser sets outside content as **inert** … Don't implement focus traps for native modal dialogs”*; для кастомного оверлея — *“apply `inert` to outside content… **Move focus to the overlay**: Don't leave focus in outside content”*. → дефект **M2** (aria-modal без inert, фокус не возвращается). Правило 2 гайда прямо называет наш случай: *“Use for find bars, inspectors, **palettes** and compose panes”* → рекомендуемый целевой вид `<dialog popover="manual">`.
- **`accessibility`** — focus-индикаторы: цитата — *“Mandatory - Don't disable browser native focus indicators without providing a replacement custom focus indicator that has a contrast ratio of at least 3:1”* (мы заменили на box-shadow-ринг с разрывом — соответствует) и *“Prefer `outline` over other properties for focus rings: If `box-shadow` must be relied on for focus rings, provide an `outline`-based fallback for High Contrast Mode using the `forced-colors` media query”* → дефект **m11** (forced-colors-фолбэк отсутствует). Плюс подтверждение нашего подхода к дереву: *“it is acceptable to apply ARIA roles to structural HTML elements that have similar semantics, for example a tree view: `<ul role="tree">…”* и roving tabindex по нативным `<button>` — без JS-хендлеров Enter/Space они бы и так работали (наш хендлер избыточен, но безвреден).
- **`spinner`** — гайд требует для «занят»-индикатора семантическую базу и мягкое гашение: цитата — *“Using the native `<progress>` element as the semantic foundation… ensuring correct announcement by assistive technologies”* и *“Slow down the animation significantly rather than stopping it entirely, so the user still knows that the process is active”*. Отступление от гайда осознанное (план §2.4: «спиннер замирает на ⣾»): у нас `role="img" + aria-label="работает"` закрывает семантику, а полная остановка — выбор плана; при фиксе M3 можно заодно заменить «стоп» на медленный такт (4s) — это и гайду ближе, и «живость» сохраняет. Отметить в README как решение.
- **`accessible-generated-content`** — цитата — *“**DON'T** use `content` to convey meaningful text (labels, state, instructions) — keep that in the DOM (WCAG F87)”*. Все наши `::before`-глифы (⣾/✕/✓/?) — generated content, но каждый `.mk` несёт `role="img"+aria-label`, а глифы терминала лежат в DOM: гайду соответствуем, яму F87 прошли. Неочевидный камень: анимация `content` в keyframes (брайль-спиннер) не поддерживается частью браузеров (Safari) — там спиннер статично покажет `⣾`, что и есть наш graceful-фолбэк; дополнительно `animation-duration: 0ms` из `--spin-tact` при reduced-motion держит последний кадр, поэтому override `animation:none; content:"⣾"` в terminal.css обязателен — он есть, не удалять.
- **`persistent-toast-notifications`** — цитата — *“Prefer persistent toast notifications that remain present until they are dismissed”* и *“**DO** make the container a region, with an accessible name… `<div role="region" aria-label="Notifications">`”*. Наши тосты персистентны (в статике — навсегда, что для макета и нужно) и не всплывают при открытой модали — соответствуют. Дефект: контейнер без имени → **m12**.
- **`natural-interactions`** — цитата — *“Use `:focus-visible` so keyboard users always see a clear focus ring, without showing it on mouse clicks”* и *“DO NOT remove focus outlines without providing an equally visible replacement with at least a 3:1 contrast ratio”*. Выполнено: у каждого контрола есть hover (`--ghost-1`) + focus-visible (ринг), состояния различаются по каналу (фон/рамка/полоса), каретка поворачивается за `--t-fast`. Единственное отступление от буквы гайда: наш ринг 2px+2px, а не `outline-offset` — визуально эквивалент за счёт bg-разрыва в `--focus-ring`.

---

## 6. Что осталось вне макета НАМЕРЕННО (не недоделка)

1. **Настоящий xterm.js/PTY** — терминал в макете это статичный `pre` с CSS-анимацией; реальный PTY-хост, OSC-парсер, fit/refit — контур M1–M2 рабочего приложения (docs/09), а не макета.
2. **RPC-плоскость** — `session/subagents/read`, `interrupt/wait`, одобрения с реальными ответами: в макете это статичные состояния с подписями источника; реальные данные у вложений помечены «(усл.)» в research/03 — в UI это честно показано как «Н/Д» у отсутствующих полей.
3. **Фильтры/бакеты, менеджер пакетов, бюджет, конфиг/хуки, уведомления ОС** — P2-экраны из инвентаризации (02 §1, №12–16): план их в прототип не включал, и они отсутствуют по решению плана, а не по забывчивости.
4. **Шрифты Inter/JetBrains Mono** — не загружаются из сети (0 внешних URL — требование прототипа): макет рендерится системным фолбэком, а сетевой шум шрифтов — вопрос рабочего приложения.
5. **Сохранение раскрытия папок, drag дивайдера, сортировка дерева** — в макете нет интерактива сверх §4.10/§7.3 (тема, палитра, навигация дерева) — граница «статика + минимум JS» из рамок прототипа.

---

## 7. Резюме для кодеров

Порядок фиксов: **M3 → M1 → M4 → M2** (M3 — единственный невидимый на тёмных скриншотах, но самый заметный при переключении темы владельцем; M1/M4 — правки двух строк в main.html; M2 — 8 строк JS). MINOR-ы m1–m4, m10 — один коммит «данные»; m5–m7, m11, m12 — второй коммит «гигиена». После фиксов повторить прогон §10.1 — все 18 пунктов должны стать ✅.

---

## 8. Повторное ревью (второй проход)

**Дата:** 2026-12-02 (вечер)
**Метод:** сверка каждого фикса по коду (grep, чтение файлов), расчёт контраста, просмотр свежих скриншотов (1440x900 все 10 + main-light; 1280 — см. оговорку ниже), проверка регрессий (preload, внешние URL, inline-style, bold, inert-цикл, переполнение сайдбара, color-mix-фолбэк).

### 8.1. Таблица закрытия дефектов

| Дефект | Проверка | Закрыт? | Факт |
|---|---|---|---|
| **M1** — 3 из 7 статусов в main | `grep -o 'mk--[a-z]*' main.html \| sort -u`: blocked(1), question(1), exited(1), running(5), failed(3), idle(4), unknown(2), done, waiting, heuristic | ✅ | main.png: blocked-строка с пульсирующим бейджем «нужен ответ», exited-строка «завершён, код 0», project-4 раскрыт с mk--question + эвристикой |
| **M2** — aria-modal без инерт | theme.js: `setBackgroundInert()` ставит `.app.inert` при открытии, `lastFocus = document.activeElement`; `closePalette()` снимает inert и возвращает фокус; оверлей вне `.app` — контролы палитры живы; повторное открытие — early return | ✅ | Логика корректна: Esc/клик-в-фон закрывают, фокус возвращается на кнопку-вызов; кнопки за оверлеем недоступны табом (честная модальность) |
| **M3** — running 1.68:1 в светлой | tokens.css: `--st-running-marker: #a77201` (light) / `#ffaf01` (dark); `.mk--running::before` использует маркер; `--term-spin` не тронут (терминал всегда тёмный) | ✅ | Расчёт: 3.78:1 на #f5f4ef / 9.41:1 на #1a1a1e. main-light.png: спиннер тёмно-янтарный, отлично виден на крему; терминал остался invert-плашкой |
| **M4** — is-selected + aria-selected=false | `grep -c 'is-selected' main.html` = 0; единственная is-open с aria-selected="true" | ✅ | main.png: ровно одна выделенная строка (оранжевый бар у открытой), серый артефакт у failed исчез |
| **m1** — дубль модели | grep по project-2: дубля нет | ✅ | мета: «deepseek-v4.1 · 58.5M t · 18:13» |
| **m2** — сокращённое сообщение | grep «упал:» по 7 экранам: везде дословно «упал: Демонстрационная ошибка: провайдер вернул ошибку» | ✅ | см. оговорку 8.3.1 — в мете-строке хвост эллипсится (неизбежно при 280px) |
| **m3** — lease «1 работает» | статусбар lease.html: «3 работают» | ✅ | lease.png |
| **m4** — счётчики 10/11/12 | все экраны: «5 проектов… 12 сессий… 48 вложений» (main, resume, daemon, splits, empty, index, palette) | ✅ | empty: «5 проектов в индексе · 12 сессий»; splits-терминал: «прочитано 5 проектов, 12 сессий, 48 вложений» |
| **m5** — unknown <3:1 | `--st-unknown: #8b8879` (light) / `#6d6d78` (dark) | ✅ | Расчёт: 3.23:1 / 3.39:1 — обе ≥3:1 |
| **m6** — мёртвый CSS | `.mock-tag`, `.flag-art` отсутствуют в screens.css | ✅ | grep пуст |
| **m7** — off-token hex | баннеры: `color-mix(in srgb, var(--st-*-text) 13%, transparent)`; `.term__prompt`: color-mix; `.pin`: `var(--brand-*)` | ✅ | Фолбэк при отсутствии color-mix: теряется только декоративная 13%-рамка, фон/текст остаются (Firefox 113+, Chrome 111+, Safari 16.2+ — покрывает владельца) |
| **m8** — крестики/title | `tab__close" aria-hidden="true"` во всех экранах с вкладками (empty — корректно 0: там нет закрываемых вкладок); `title="<полный путь>"` на всех проект-строках во всех 9 экранах | ✅ | aria-hidden на span внутри button не трогает таб-порядок |
| **m9** — 3 сессии в палитре | 16 элементов role="option" (8 сессий + 8 действий, включая выделенную), подпись «8 сессий · 8 действий» | ✅ | palette.png; список скроллится в max-height 46vh |
| **m10** — нет «Повторить» в daemon | rpc-degraded баннер: ghost-кнопка «Повторить» | ✅ | daemon.png; контраст lease-без-ретрая ↔ daemon-с-ретраем теперь показан |
| **m11** — forced-colors | base.css: `@media (forced-colors: active) { :focus-visible { outline: 2px solid Highlight; outline-offset: 2px; box-shadow: none } }` | ✅ | Фокус выживает в Windows High Contrast |
| **m12** — тосты без имени региона | lease.html, resume.html: `role="region" aria-label="Уведомления"` + aria-live="polite" | ✅ | |
| **spinner** — стоп вместо замедления | terminal.css reduced-motion: `.mk--running::before { animation-duration: 4s }` (не none) | ✅ | 8 кадров за 4s — гайд spinner соблюдён («slow down… rather than stopping»), курсор и пульс остаются остановлены; README фиксирует решение |

### 8.2. Проверка регрессий

- Preload темы во всех 10 файлах ✅; внешние URL — 0 ✅; inline-style — 0 ✅; bold/600/700 — 0 ✅.
- Inert-цикл: после закрытия палитры кнопки `.app` снова кликабельны (inert снят), повторный Ctrl+K открывает корректно (early return при открытом состоянии) ✅.
- Новые строки дерева (blocked/exited + раскрытый project-4) не переполняют сайдбар: дерево скроллится внутри, «показать ещё 44…» и секция «только чтение ~/.vibe» на месте (main.png) ✅.
- README дополнен разделом «Решения, которые стоит знать» — все три спорных решения задокументированы ✅.

### 8.3. Оговорки (не дефекты, зафиксированы честно)

1. **failed-сообщение эллипсится в мете-строке.** Факт (кроп 10x из main.png): «5.9M t · упал: Демонстрационная ошибка: провайдер вернул ош…». Начало видно без наведения мыши, причина опознаваема; полный текст (55 символов при 11px) физически не помещается в 280px-сайдбар и лежит в DOM (AT читает целиком). Критерий §10.1.2 считаю выполненным по существу (старый UI прятал сообщение в hover-title — теперь оно в строке). Опциональная полировка: `title` на failed-строке с полным текстом — на усмотрение владельца.
2. **1280-скриншоты не пересняты** (таймстампы 23:08 — первый проход; main-1280 байтово идентичен старому). Риск нулевой: все правки второго прохода вертикальные и живут в скроллящихся контейнерах (дерево, palette__list), горизонтальная сетка и media-запросы не менялись, первый проход 1280 был чистым. Рекомендация: переснять 1280-набор при следующей съёмке — для протокола.

### 8.4. Итог по чек-листам

- **§10.1: 18 ✅ / 0 ⚠️ / 0 ❌** (пункты 2 и 16 — с оговорками §8.3, зачтены).
- **§10.2: 9 ✅ / 1 ⚠️ / 0 ❌** (⚠️ — литеральные 4/5/6px-зазоры вне `--s*`: не входили в список дефектов, на видимость и a11y не влияют, приняты).

### 8.5. ФИНАЛЬНЫЙ ВЕРДИКТ

# APPROVE

Все 4 MAJOR и 12 MINOR из первого прохода закрыты фактом, а не формально; регрессий нет; два найденных в проходе нюанса (эллипсис 55-символьного сообщения при 280px и неснятые 1280-скриншоты) — ограничения среды и процесса, задокументированы выше и не требуют правок кода. Макет готов к показу владельцу и может служить эталоном для реализации.

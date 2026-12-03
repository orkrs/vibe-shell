# 01 — Визуальная идентичность Mistral AI

> **Метод.** Все значения ниже извлечены из **живого CSS/шрифтов mistral.ai** (скачаны `/_astro/astro.DRbBXbC8.css`, `_..CQqpA9ni.css`, `template-page.CLpYJQRV.css` и файлы шрифтов), а не из статей-перепечаток.
> Дата сбора: 2025-12-02. Первоисточник: **https://mistral.ai/** (HTTP 200).
> Пометка **[предположение]** = не подтверждено первоисточником.

---

## 0. Главный вывод для vibe-shell

Mistral — это **не «тёмный неоновый AI-стартап»**. Это **светлая, «бумажная», почти швейцарская** система: тёплые кремовые фоны, тонкие 1px линии, малые радиусы, единственный цветной акцент — оранжевый, и **пиксельная сетка 3×3** как единственный графический приём.

Тёмная тема у бренда **есть** (класс `.dark`, 151 правило) и она уходит не в чёрный, а в **сине-графитовый `#101013`**. Для терминального продукта это идеально: тёмная тема — рабочая, светлая — «документная».

---

## 1. Палитра (из CSS-переменных `--color-*`)

### 1.1 Основной бренд-цвет

| Токен | Hex | Роль |
|---|---|---|
| `--color-orange-500` | **#ff5229** | **`--color-surface-brand` — главный бренд-цвет** |
| `--color-orange-600` | **#fa500f** | `--color-orange-strong`-сосед; **цвет центральной полосы логотипа** |
| `--color-orange-strong` | = `--color-orange-500` → **#ff5229** | акцент текста `--color-text-brand-7` |
| `--color-orange-medium` | = `--color-tangerine-500` → **#ff8204** | средний оранжевый |
| `--color-orange-light` | = `--color-yellow-500` → **#ffaf01** | «жёлтый» бренда |

> Ключевая деталь: в бренде **нет чистого жёлтого `#ffdd00` и нет чистого красного `#ff0000`**. Жёлтый — это `#ffaf01` (янтарный), красный — `#e51300` / `#ff1a3c` (в сторону коралла/малины).

### 1.2 Акцентные рампы (полные, готовы к копипасту)

| Шаг | orange | tangerine | yellow | red | raspberry |
|---|---|---|---|---|---|
| 50 | #fff0eb | #fff7f0 | #fffaea | #fff1f0 | #fff0f2 |
| 100 | #ffdccf | #ffe9d3 | #fff4d2 | #ffe0de | #ffdee2 |
| 200 | #ffb598 | #ffcc9a | #ffe8a2 | #ffbeb9 | #ffb9c3 |
| 300 | #ff8e61 | #ffb060 | #ffdd73 | #ff9d94 | #ff94a4 |
| 400 | #ff6529 | #ff9932 | #fec63a | #ff6660 | #ff5770 |
| **500** | **#ff5229** | **#ff8204** | **#ffaf01** | **#f66c60** | **#ff1a3c** |
| 600 | #fa500f | #db6903 | #d39101 | **#e51300** | #d40c29 |
| 700 | #de4408 | #b75002 | #a77201 | #ad0e00 | **#c4001d** |
| 800 | #c23700 | #933800 | #7b5401 | #7a0a00 | #a0011d |
| 900 | #9e2d00 | #602400 | #4e3500 | #4b0600 | #520013 |
| 950 | #7a2300 | #421900 | #382600 | #330400 | #33000d |

### 1.3 Нейтрали — их **три** разных рампы (важно!)

Бренд не использует один серый. Три системы:

| Рампа | 50 | 100 | 200 | 300 | 400 | 500 | 600 | 700 | 800 | 900 | 950 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **cream** (тёплый, «бумага») | #fafaf4 | #f2f1e8 | #e4e2d6 | #e4e2d6 | #bfbcac | #a8a594 | #8b8879 | #6e6b5e | #545248 | #3b3931 | #2e2d26 |
| **steel** (холодный, UI/тёмная тема) | #f9f9fa | #f1f1f3 | #e4e4e7 | #ccccd1 | #a1a1aa | #6d6d78 | #55555e | #3d3d43 | #27272b | #1a1a1e | **#101013** |
| **navy** (сине-фиолетовый, «invert») | #f8f8fc | #f0f0f5 | #dcdcde | #b8b8cc | #a0a0b4 | #88889c | #6f6f84 | #56566c | #343446 | #242433 | **#151524** |

Плюс `--color-zinc-*` в **oklch** (технические/утилитарные): `zinc-900 = oklch(21% .006 285.885)`, `zinc-950 = oklch(14.1% .005 285.823)`.

### 1.4 Семантические фоны — светлая тема

| Токен | Значение | Комментарий |
|---|---|---|
| `--color-surface-brand-primary` | **#fbfbf8** | основной фон страницы — тёплый, НЕ `#ffffff` |
| `--color-surface-brand-secondary` | **#f5f4ef** | второй уровень (секции, сайдбар) |
| `--color-surface-brand-tertiary` | **#ebe9e0** | третий уровень (вложенные блоки) |
| `--color-surface-neutral-primary` | zinc-50 `oklch(98.5% 0 0)` | нейтральный фон |
| `--color-surface-invert` | navy-950 **#151524** | «тёмная» плашка на светлой странице |

### 1.5 Семантические фоны — тёмная тема (`.dark`)

| Токен | Значение |
|---|---|
| `--color-surface-brand-primary` | **steel-950 #101013** ← почти чёрный, но с синевой |
| `--color-surface-brand-secondary` | **steel-900 #1a1a1e** |
| `--color-surface-brand-tertiary` | **steel-800 #27272b** |
| `--color-surface-invert` | cream-50 **#fafaf4** |
| `--color-surface-brand` | **остаётся #ff5229** (акцент не меняется!) |

### 1.6 Текст, границы, иконки

| Токен | Light | Dark |
|---|---|---|
| `--color-text-primary` | zinc-900 `oklch(21%)` | **cream-50 #fafaf4** |
| `--color-text-secondary` | zinc-800 | cream-100 #f2f1e8 |
| `--color-text-tertiary` | zinc-700 | steel-500 #6d6d78 |
| `--color-text-muted` | zinc-500 | steel-400 #a1a1aa |
| `--color-border-primary` | **#e4e3de** | steel-800 #27272b |
| `--color-border-secondary` | **#c9c9c4** | **#474754** |
| `--color-border-invert` | #31313a | #e4e3de |
| `--color-icon-primary` | zinc-900 | steel-50 #f9f9fa |
| `--color-icon-muted` | **#6d6d78** | steel-300 #ccccd1 |

**Полупрозрачные «призрачные» заливки** (важно — вместо серых плашек):
`--color-action-ghost-1: #07070b0d` (5%), `--color-action-ghost-2: #07070b1a` (10%);
invert: `#f9f9fb0d` / `#f9f9fb1a`.

### 1.7 Статусы (пары bg/text)

| Статус | surface | text |
|---|---|---|
| success | green-100 #ddf8ee | green-700 **#318e68** |
| warning | yellow-100 #fff4d2 | yellow-700 **#a77201** |
| destructive | red-100 #ffe0de | red-700 **#ad0e00** |
| informative | blue-100 #e0efff | blue-700 **#0262bf** |

> Паттерн статуса: **очень бледный фон + насыщенный текст того же тона**. Не заливка, не бордер-акцент.

### 1.8 Графические акценты для чартов (`--color-chart-brand-*`)

`1: orange-strong #ff5229` · `2: tangerine-500 #ff8204` · `3: yellow-500 #ffaf01` · `4: red-contrast → raspberry-700 #c4001d` · `5: yellow-300 #ffdd73`
Нейтрали чартов: cream-400 → cream-50.

---

## 2. Типографика

### 2.1 Что реально загружается (@font-face в CSS mistral.ai)

| Семейство | Переменная | Начертания | Файлы |
|---|---|---|---|
| **ALTMistral** (собственный) | `--font-mistral` | 400, 400i, 500, 500i, 600, 600i | `/fonts/alt-mistral/ALTMistral-*.woff2|woff` |
| **Inter** (variable, самохостинг) | `--font-inter` | 100–900, `opsz` 14–32 | `/fonts/inter/Inter-VariableFont.woff2` |
| **Space Mono** | `--font-mono` | 400 | `/fonts/space-mono/SpaceMono-Regular.woff2` |
| **DM Mono** | `--font-code` | 300, 400, 500 (+italics) | `/fonts/dm-mono/DMMono-*.ttf` |

Системный запасной: `--font-sans = ui-sans-serif, system-ui, …`.

### 2.2 Критично: кириллица

> **Проверено программно** (fontTools, чтение `cmap`): `ALTMistral-Regular/Medium/Semibold.woff` — **539 глифов, 0 кириллических**. Символов `А`(U+0410), `я`(U+044F), `Ё`(U+0401) **нет**.
> **Inter-VariableFont.ttf — 2849 глифов, 248 кириллических**, `А` и `я` присутствуют. ✅

**Вывод:** фирменный ALTMistral для русского интерфейса **непригоден**. Но бренд сам использует **Inter** для UI-текста — берём его как основную гарнитуру, это не компромисс, а их собственный выбор.

### 2.3 Кириллические альтернативы ALTMistral

ALTMistral — гротеск с **крупным x-height, узкими апрошами, механистичными формами, слегка «техничный»**, один вес-акцент 500. По характеру близки:

| # | Гарнитура | Кириллица | Почему подходит | Источник |
|---|---|---|---|---|
| 1 | **Inter** | ✅ 248 глифов (проверено) | буквально их UI-шрифт; variable 100–900 + `opsz` | `/fonts/inter/Inter-VariableFont.woff2` |
| 2 | **Manrope** | ✅ | геометричный, крупный x-height, близок к 500-акценту | [предположение] |
| 3 | **Golos Text** | ✅ (рус. дизайн) | нейтральный гротеск, хорош для интерфейса | [предположение] |
| 4 | **Onest** | ✅ | современный, чуть мягче Inter | [предположение] |
| 5 | **Unbounded** | ✅ | если нужен характер «дисплей» | [предположение] |

**Рекомендация:** `Inter` для UI + опционально `Manrope`/`Onest` для крупных заголовков, если хочется уйти от «дефолтного Inter».

### 2.4 Моно для терминала

`Space Mono` и `DM Mono` **кириллицу не содержат** [предположение — не проверял программно, но это Latin-only семейства по спеке Google Fonts].
→ Для TUI нужен моно с кириллицей: **JetBrains Mono**, **IBM Plex Mono**, **Roboto Mono** [предположение].

### 2.5 Шкала (точно из `--text-*`)

| Токен | size | line-height | tracking | weight |
|---|---|---|---|---|
| `display` | 6rem / 96px | 6rem | **-0.02em** | 500 |
| `h1` | 4.5rem / 72px | 4.5rem | -0.02em | 500 |
| `h2` | 3.5rem / 56px | 3.75rem | -0.01em | 500 |
| `h3` | 2.75rem / 44px | 3.25rem | -0.01em | 500 |
| `h4` | 2rem / 32px | 2.5rem | 0 | 500 |
| `h5` | 1.5rem / 24px | 2rem | 0 | 500 |
| `h6` | 1rem / 16px | 1.5rem | 0 | 500 |
| `body-large` | 1.25rem / 20px | 1.75rem | -0.02em | 400 |
| `body-base` | 1rem / 16px | 1.5rem | -0.01em | 400 |
| `body-small` | 0.8125rem / 13px | 1.25rem | 0 | 400 |
| `text-sm` | .875rem | 1.25rem | — | — |
| `text-xs` | .75rem | 1rem | — | — |

**Ключевые правила:**
- Вес заголовков — **всегда 500 (Medium)**, никогда 700/bold. Жирный в бренде отсутствует как приём.
- Отрицательный tracking на крупном (-0.02em), нулевой на мелком.
- Межстрочный у заголовков = кеглю (1.0) — очень плотно.

---

## 3. Формы и графика

### 3.1 Логотип-«флаг» — точная геометрия

Логотип на сайте — **inline SVG, `viewBox="0 0 21 15"`**, состоит из **10 `<path>`**, каждая — прямоугольник, выровненный по сетке **3×3 px**. Итого сетка **7 колонок × 5 строк** (21/3 × 15/3).

Карта заполнения (Y=`#FFAF01`, T=`#FF8204`, O=`#FA500F`, R=`#E61300`, X=`#C4001D`):

```
row0:  .  Y  .  .  .  Y  .
row1:  .  T  T  .  T  T  .
row2:  .  O  O  O  O  O  .
row3:  .  R  .  R  .  R  .
row4:  X  X  X  .  X  X  X
```
20 заполненных ячеек из 35, колонка 0 и 6 — только в нижней строке.

**Пять цветов логотипа:** `#FFAF01` → `#FF8204` → `#FA500F` → `#E61300` → `#C4001D`
Это **вертикальный «тепловой» градиент сверху вниз: жёлтый → оранжевый → алый → малина.** Все пять присутствуют в CSS-палитре.

### 3.2 Графический язык — правила

| Аспект | Правило |
|---|---|
| **Пиксель** | модуль = квадрат; никаких скруглений на пикселях |
| **Скругления UI** | **малые**: `xs .125rem (2px)`, `sm .25rem (4px)`, `md .375rem (6px)`, `lg .5rem (8px)`, `xl .75rem (12px)`, `2xl 1rem`, `3xl 1.5rem`, `4xl 2rem` |
| **Линии** | **1px hairline**, цвет `#e4e3de` (light) / `#27272b` (dark) |
| **Тени** | почти отсутствуют. Найдено ровно два рабочих значения: карточная `0 4px 8px 0 #15151f05, 0 2px 4px 0 …` и «плавающая» `0 20px 30px #0000001a, 0 2px 4px -1px #0000000f` |
| **Разделители** | вместо border-bottom — `box-shadow: inset 0 1px 0 0 var(--color-border-primary)` (и inset 0 -1px) |
| **Акцентная полоса** | `box-shadow: inset 3px 0 0 0 var(--row-accent)` — **3px вертикальная полоса слева на строке** |
| **Градиенты** | в CSS **почти нет** `linear-gradient` с бренд-цветами; найдены только маски и `linear-gradient(var(--tw-gradient-stops))`. Цветовой градиент живёт **внутри логотипа**, а не в фонах |
| **Плоскость** | да — **плоские заливки**, цвет как акцент, не как декор |
| **Сетка** | в разметке активно: `grid-cols-*` (16), `aspect-square` (31), `grid-flow-row-dense` (8) — квадраты как базовая единица композиции |

### 3.3 Кнопки

| Тип | Light | Dark |
|---|---|---|
| primary | `--color-action-primary` = zinc-950 (**почти чёрный**) | steel-100 (**светлая кнопка на тёмном**) |
| secondary | zinc-900 | steel-50 |
| invert-primary | zinc-100 | steel-950 |
| ghost-1 / ghost-2 | 5% / 10% чёрного | 5% / 10% белого |
| brand | zinc-50 (текст на оранжевом) | steel-900 |

**Главное:** primary-кнопка — **не оранжевая**, а **чёрная** (light) / **белая** (dark). Оранжевый `#ff5229` — акцент, а не цвет кнопки.

### 3.4 Иконки

Иконки — линейные, 1–1.5px, без заливки, цвет `--color-icon-primary`; приглушённые — `#6d6d78`. Три уровня: primary / muted / tertiary. Квадратная геометрия логотипа 30×30 и 21×15 как эталон пропорций. [предположение — толщина штриха визуально, из CSS не следует]

---

## 4. Композиция

| Принцип | Значение |
|---|---|
| Базовая единица отступа | `--spacing: .25rem` (**4px**), вся сетка кратна 4 |
| Контейнеры | 3xs 16rem · sm 24rem · md 28rem · lg 32rem · xl 36rem · 2xl 42rem · 3xl 48rem · 4xl 56rem |
| Плотность | **средне-высокая**: текст body-small 13px/20px, hairline-разделители, мало воздуха внутри блоков |
| «Воздух» | концентрируется **между секциями**, не внутри. Внутри — плотная сетка |
| Колонки | `--label-col-w: 196px`, `--pinned-col-w: 64px` — фиксированные колонки-«рельсы» |
| Заголовки | weight 500, tracking -0.02em, line-height = размеру; заголовок «прижат» к тексту |
| Карточки | плоские: фон на 1 ступень отличен от страницы + 1px border; тень почти нулевая |
| «Дорогое» в их вёрстке | 1) тёплый кремовый off-white вместо белого 2) hairline-линии вместо теней 3) один акцент 4) пиксельная точность 5) Medium вместо Bold 6) огромные дисплейные заголовки при мелком body |

---

## 5. Тёмная и светлая тема

Обе есть — реализованы классом **`.dark`** (151 правило в CSS).

| | Светлая | Тёмная |
|---|---|---|
| Фон | `#fbfbf8` (кремовый) | **`#101013`** (steel-950, сине-графит) |
| Второй уровень | `#f5f4ef` | `#1a1a1e` |
| Третий уровень | `#ebe9e0` | `#27272b` |
| Текст | zinc-900 (oklch 21%) | **cream-50 #fafaf4** (тёплый белый!) |
| Границы | `#e4e3de` | `#27272b` / `#474754` |
| Акцент | #ff5229 | #ff5229 (**не меняется**) |

Контраст тёмной темы **не максимальный**: фон `#101013` против текста `#fafaf4` — да, но второй/третий уровни очень близки по светлоте (`#1a1a1e`, `#27272b`), то есть **иерархия строится на едва заметных ступенях + hairline**, а не на контрасте.

**Для агентного интерфейса:** рекомендую **тёмную как рабочую** (терминал, длинные сессии — `#101013`, текст cream `#fafaf4`, акцент #ff5229 для активной сессии/статуса «running»), **светлую — как документационную**. Это ровно та раскладка, что у бренда. [предположение — выбор режима по умолчанию]

---

## 6. Референсы-экраны (все HTTP 200, проверено)

| # | URL | Что брать |
|---|---|---|
| 1 | **https://mistral.ai/** | Hero: гигантский заголовок weight 500 + tracking -0.02em на кремовом #fbfbf8. Эталон «воздуха» между секциями |
| 2 | **https://mistral.ai/news** | Карточки-квадраты, мотив пикселя, плотная сетка ленты — база для сетки «проект → сессии» |
| 3 | **https://docs.mistral.ai/** | Трёхколоночный докс-лэйаут: **левое дерево навигации + контент + правое оглавление**. Прямой прототип vibe-shell |
| 4 | **https://docs.mistral.ai/getting-started/models/models_overview/** | Таблицы сравнения моделей: hairline-строки, компактный body-small, бледные статус-пилюли |
| 5 | **https://mistral.ai/products/studio** | Продуктовая страница консоли: как бренд показывает «рабочий интерфейс» — тёмные скриншоты на кремовом фоне |
| 6 | **https://mistral.ai/products/forge** | Блоки-возможности, сетка квадратов, нумерация |
| 7 | **https://mistral.ai/about** | Тёмные «invert»-секции на navy-950 #151524 посреди светлой страницы — приём смены полосы |
| 8 | **https://mistral.ai/careers** | Плотные списки-таблицы, hairline-разделители, фильтры — как у них устроены «деревья» |

---

## 7. Дизайн-токены (копипаст)

```css
:root {
  /* ── Бренд ─────────────────────────────── */
  --color-brand:            #ff5229; /* orange-500, = surface-brand */
  --color-brand-strong:     #fa500f; /* orange-600, полоса логотипа */
  --color-brand-medium:     #ff8204; /* tangerine-500 */
  --color-brand-light:      #ffaf01; /* yellow-500, «жёлтый» бренда */
  --color-brand-deep:       #e61300; /* red-600 */
  --color-brand-contrast:   #c4001d; /* raspberry-700, низ флага */

  /* ── Фоны, светлая ─────────────────────── */
  --color-bg:               #fbfbf8;
  --color-bg-secondary:     #f5f4ef;
  --color-bg-tertiary:      #ebe9e0;
  --color-bg-invert:        #151524; /* navy-950 */

  /* ── Текст, светлая ────────────────────── */
  --color-text:             #2b2b2b; /* ≈ zinc-900 */
  --color-text-secondary:   #3d3d3d; /* ≈ zinc-800 */
  --color-text-tertiary:    #4b4b4b; /* ≈ zinc-700 */
  --color-text-muted:       #6d6d78; /* steel-500 / icon-muted */
  --color-text-invert:      #fafaf4; /* cream-50 */
  --color-text-brand:       #ff5229;

  /* ── Границы ───────────────────────────── */
  --color-border:           #e4e3de;
  --color-border-strong:    #c9c9c4;
  --color-border-subtle:    #f5f4ef;
  --color-border-brand:     #88889c; /* navy-500 */

  /* ── Статусы ───────────────────────────── */
  --color-success-bg:       #ddf8ee;  --color-success:      #318e68;
  --color-warning-bg:       #fff4d2;  --color-warning:      #a77201;
  --color-danger-bg:        #ffe0de;  --color-danger:       #ad0e00;
  --color-info-bg:          #e0efff;  --color-info:         #0262bf;

  /* ── Призрачные заливки ────────────────── */
  --color-ghost-1:          #07070b0d; /* 5%  */
  --color-ghost-2:          #07070b1a; /* 10% */

  /* ── Шрифты ────────────────────────────── */
  --font-sans:  "Inter", ui-sans-serif, system-ui, -apple-system, sans-serif;
  --font-display: "Manrope", "Inter", sans-serif; /* [предположение] замена ALTMistral */
  --font-mono:  "JetBrains Mono", ui-monospace, "SF Mono", monospace; /* TUI, кириллица */
  --font-weight-normal: 400;
  --font-weight-medium: 500; /* единственный «жирный» в бренде */
  --font-weight-bold:   600; /* максимум, использовать редко */

  /* ── Размеры / трекинг ─────────────────── */
  --text-display: 6rem;    --leading-display: 6rem;    --tracking-display: -0.02em;
  --text-h1:      4.5rem;  --leading-h1:      4.5rem;  --tracking-h1:      -0.02em;
  --text-h2:      3.5rem;  --leading-h2:      3.75rem; --tracking-h2:      -0.01em;
  --text-h3:      2.75rem; --leading-h3:      3.25rem; --tracking-h3:      -0.01em;
  --text-h4:      2rem;    --leading-h4:      2.5rem;  --tracking-h4:      0;
  --text-h5:      1.5rem;  --leading-h5:      2rem;    --tracking-h5:      0;
  --text-h6:      1rem;    --leading-h6:      1.5rem;  --tracking-h6:      0;
  --text-body-lg: 1.25rem; --leading-body-lg: 1.75rem; --tracking-body-lg: -0.02em;
  --text-body:    1rem;    --leading-body:    1.5rem;  --tracking-body:    -0.01em;
  --text-body-sm: 0.8125rem; --leading-body-sm: 1.25rem;
  --text-xs:      0.75rem; --leading-xs:      1rem;

  /* ── Радиусы (малые!) ──────────────────── */
  --radius-xs:  0.125rem; /* 2px  */
  --radius-sm:  0.25rem;  /* 4px  */
  --radius-md:  0.375rem; /* 6px  — базовый для контролов */
  --radius-lg:  0.5rem;   /* 8px  — карточки */
  --radius-xl:  0.75rem;  /* 12px */
  --radius-2xl: 1rem;
  --radius-3xl: 1.5rem;
  --radius-4xl: 2rem;
  --radius-pixel: 0;      /* квадраты логотипа — без скруглений */

  /* ── Отступы (кратны 4) ────────────────── */
  --space-0:  0;
  --space-1:  0.25rem;  /*  4 */
  --space-2:  0.5rem;   /*  8 */
  --space-3:  0.75rem;  /* 12 */
  --space-4:  1rem;     /* 16 */
  --space-5:  1.25rem;  /* 20 */
  --space-6:  1.5rem;   /* 24 */
  --space-8:  2rem;     /* 32 */
  --space-10: 2.5rem;   /* 40 */
  --space-12: 3rem;     /* 48 */
  --space-16: 4rem;     /* 64 */
  --space-20: 5rem;     /* 80 */
  --space-24: 6rem;     /* 96 */
  --space-section: 6rem;

  /* ── Тени (почти нет) ──────────────────── */
  --shadow-card:   0 4px 8px 0 #15151f05, 0 2px 4px 0 #15151f0a;
  --shadow-float:  0 20px 30px #0000001a, 0 2px 4px -1px #0000000f;
  --shadow-none:   none;
  --hairline-top:     inset 0 -1px 0 0 var(--color-border);
  --hairline-bottom:  inset 0 -1px 0 0 var(--color-border);
  --hairline-accent:  inset 3px 0 0 0 var(--color-brand); /* активная строка дерева */

  /* ── Колонки-рельсы ────────────────────── */
  --col-label-w:  196px;
  --col-pinned-w: 64px;
  --pixel-unit:   3px;    /* модуль пиксельной сетки логотипа */
  --pixel-grid:   7 / 5;  /* 7 колонок × 5 строк */
}

/* ── Тёмная тема ─────────────────────────── */
.dark {
  --color-bg:             #101013; /* steel-950 */
  --color-bg-secondary:   #1a1a1e; /* steel-900 */
  --color-bg-tertiary:    #27272b; /* steel-800 */
  --color-bg-invert:      #fafaf4;

  --color-text:           #fafaf4; /* cream-50 — тёплый белый */
  --color-text-secondary: #f2f1e8; /* cream-100 */
  --color-text-tertiary:  #6d6d78; /* steel-500 */
  --color-text-muted:     #a1a1aa; /* steel-400 */
  --color-text-invert:    #1a1a1e;

  --color-border:         #27272b; /* steel-800 */
  --color-border-strong:  #474754;
  --color-border-subtle:  #1a1a1e;

  --color-ghost-1:        #f9f9fb0d;
  --color-ghost-2:        #f9f9fb1a;

  --color-brand:          #ff5229; /* акцент НЕ меняется */
  --shadow-card:          0 4px 8px 0 #00000033, 0 2px 4px 0 #00000026;
}
```

---

## 8. Что применить в vibe-shell (сводка)

| Элемент | Решение |
|---|---|
| Дерево «проект→сессии→вложения» | `--col-pinned-w: 64px` иконка + label-колонка; hairline-разделители; активная строка — `--hairline-accent` (3px оранжевая полоса слева) |
| Вкладки сессии | hairline-bottom, активная = accent 3px сверху, радиус `--radius-md` только на верхних углах |
| Терминал (TUI) | `--color-bg-secondary` #1a1a1e при тёмной теме; моно с кириллицей |
| Статус агента | бледный фон + насыщенный текст: running → warning-пара, done → success, error → danger |
| Кнопки | primary = `--color-bg-invert`/`--color-text` (чёрная/белая), **не** оранжевая; оранжевый = только акцент/индикатор |
| Заголовки | weight 500, tracking -0.02em — не bold |
| Иконки ветвей/субагентов | квадратные пиксельные маркеры, радиус 0, палитра флага 5 цветов |

**Анти-паттерны (бренд так не делает):**
- ❌ неоновые градиентные фоны и glow
- ❌ крупные радиусы (pill, 24px+)
- ❌ жирный 700 и тяжёлые тени
- ❌ оранжевая primary-кнопка
- ❌ чистый белый #fff как фон страницы

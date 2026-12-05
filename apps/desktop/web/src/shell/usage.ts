/**
 * Экран Usage (план MVP §3 «Видимость токенов» → «Экран Usage»): расход
 * токенов по сессиям и по дням за 14 дней, с колонкой профиля агента —
 * чтобы сравнивать экономию «с профилем» и «без» (набор профилей, §4).
 *
 * Структура модуля — как у соседей (`statusbar.ts`, `switcher.ts`):
 *  * чистые функции (`buildUsageReport`, `formatUsageTokens`,
 *    `cacheShareLabel`, `dayLabel`, `subagentsFullLabel`) не знают про DOM
 *    и тестируются в tests/usage.test.ts;
 *  * `createUsageScreen` — DOM-контроллер секции в `.workspace`.
 *
 * Правило плана §3: «отсутствующие поля не должны ломать отображение» —
 * `tokens` часто `null`, `meta.agent_name`/`meta.active_model` nullable
 * (факт docs/08 §1). Поэтому null-токены НЕ входят в суммы по дням, в
 * таблице показывается честное «—», а количество таких сессий — отдельной
 * строкой в подвале («N сессий без данных о токенах»).
 *
 * Честность оркестраторских задач (docs/14, «Разведка замера» п.2):
 * `tokenUsage` родителя НЕ включает дочерние сессии, поэтому единица
 * отчёта — КОРЕНЬ со свёрнутыми в него детьми (`identity.parent_session_id`,
 * прецедент `billable_tokens(root, children)` в самой Vibe;
 * `meta.json.child_sessions` ненадёжен и не используется):
 *  * строка таблицы = корень; дети НЕ отдельными строками;
 *  * `total` строки = токены корня + Σ токенов его детей (null-дети в
 *    сумму не входят; `null` у строки — только если и у корня, и у всех
 *    детей `null`);
 *  * колонка «Субагенты» — сумма детских total («+N t») или честный «—»;
 *  * суммы по дням и за период — только по корням (с детьми внутри);
 *  * подвал: «суммы включают токены субагентов».
 *
 * Экран — НЕ модальный `<dialog>` (это большой экран, а не оверлей):
 * секция живёт в `.workspace`, панели на время прячутся через
 * `element.hidden` тем же способом, каким `app.ts` переключает панели;
 * возврат — кнопка «Назад к сессиям» или Esc.
 */

import type { Session, Tokens, WorkspaceSnapshot } from '../contracts';

/** Окно отчёта по умолчанию (план §3: «за 14 дней»). */
export const USAGE_WINDOW_DAYS = 14;

/** Сутки в мс — шаг между группами-днями. */
const DAY_MS = 86_400_000;

// ---- чистые функции --------------------------------------------------------

/** Локальная полночь суток, в которые попадает `ms` (ключ группы-дня). */
export function startOfDayMs(ms: number): number {
  const date = new Date(ms);
  date.setHours(0, 0, 0, 0);
  return date.getTime();
}

/** Начало окна отчёта: полночь `windowDays − 1` суток назад (сегодня включена). */
export function usageWindowStartMs(nowMs: number, windowDays: number = USAGE_WINDOW_DAYS): number {
  return startOfDayMs(nowMs) - (windowDays - 1) * DAY_MS;
}

/**
 * Токены компактно: `1.5k t`, `1.2M t`. Свой чистый helper — подход
 * `formatTokens` из `tree.ts`, но приватное соседа не импортируем
 * (формат зафиксирован тестом); `null` — честный «—» (факт §1).
 */
export function formatUsageTokens(total: number | null): string {
  if (total === null) return '—';
  if (total >= 1_000_000) return `${(total / 1_000_000).toFixed(1)}M t`;
  if (total >= 1_000) return `${(total / 1_000).toFixed(1)}k t`;
  return `${total} t`;
}

/**
 * Полное число для скринридера: «1540 токенов» (как `tokensNode` в `tree.ts`),
 * `null` — «нет данных о токенах». Компактное `1.5k t` из `formatUsageTokens`
 * SR читает посимвольно — в aria-подписях всегда полный вариант.
 */
export function formatUsageTokensFull(total: number | null): string {
  return total === null ? 'нет данных о токенах' : `${total} токенов`;
}

/**
 * Доля кэшированных: `cached_input / total` в процентах. `null`-токены и
 * `null`-кэш — «—»; нулевой total не делится (риск NaN) — тоже «—».
 */
export function cacheShareLabel(tokens: Tokens | null): string {
  if (tokens === null) return '—';
  const cached = tokens.cached_input;
  const total = tokens.total;
  if (cached === null || total <= 0) return '—';
  return `${Math.round((cached / total) * 100)}%`;
}

/** Подпись дня `ДД.ММ` (чужой год — с годом); сегодня помечается словом. */
export function dayLabel(dayMs: number, nowMs: number): string {
  const date = new Date(dayMs);
  const day = String(date.getDate()).padStart(2, '0');
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const base = `${day}.${month}`;
  if (date.getFullYear() !== new Date(nowMs).getFullYear()) {
    return `${base}.${date.getFullYear()}`;
  }
  return dayMs === startOfDayMs(nowMs) ? `сегодня · ${base}` : base;
}

/** Русская плюрализация: «1 сессия», «2 сессии», «5 сессий». */
function pluralSessions(count: number): string {
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return 'сессия';
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return 'сессии';
  return 'сессий';
}

/** Русская плюрализация: «1 субагент», «2 субагента», «5 субагентов». */
function pluralSubagents(count: number): string {
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return 'субагент';
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return 'субагента';
  return 'субагентов';
}

/**
 * Подпись колонки «Субагенты»: `+1.5k t` — сумма детских total, свёрнутых
 * в строку корня (docs/14 §2). Нет детей или все дети без токенов —
 * честный «—» (подход null-стойкости из плана §3).
 */
export function subagentsTokensLabel(count: number, total: number | null): string {
  if (count === 0 || total === null) return '—';
  return `+${formatUsageTokens(total)}`;
}

/**
 * Полная подпись для скринридера (компактное «+1.5k t» SR читает
 * посимвольно — подход `formatUsageTokensFull`): сколько детей свёрнуто
 * и сколько в них токенов.
 */
export function subagentsFullLabel(count: number, total: number | null): string {
  if (count === 0) return 'субагентов нет';
  const plural = pluralSubagents(count);
  if (total === null) return `${count} ${plural} без данных о токенах`;
  return `${count} ${plural} · ${total} токенов`;
}

// ---- модель отчёта ---------------------------------------------------------

/**
 * Guard от NaN/Infinity на границе IPC (риск R-5): `tokens.total` без
 * проверки — испорченные строки; `null` проходит как «нет данных».
 */
function finiteTotal(tokens: Tokens | null): number | null {
  return tokens !== null && Number.isFinite(tokens.total) ? tokens.total : null;
}

/** День отчёта: сумма токенов и бар относительно максимального дня. */
export interface UsageDay {
  /** Локальная полночь дня (ключ группы). */
  dayMs: number;
  label: string;
  /** Сумма `total` КОРНЕЙ дня (с детьми внутри); null-корни не входят. */
  total: number;
  /** Корневых сессий в дне (дети свёрнуты в родителей — не считаются). */
  sessions: number;
  /** Ширина бара в % от максимального дня (максимальный день = 100). */
  barPercent: number;
}

/** Свёрнутые в строку корня дочерние сессии (docs/14 §2). */
export interface UsageSubagents {
  /** Сколько детей свёрнуто (`identity.parent_session_id === sessionId`). */
  count: number;
  /** Σ детских total; null-дети не входят; `null` — у всех детей нет токенов. */
  total: number | null;
  /** Компактная подпись колонки: `+1.5k t` или «—». */
  label: string;
}

/** Строка таблицы: всё готовое для отрисовки, без DOM. */
export interface UsageSessionRow {
  sessionId: string;
  /** День сессии (полночь по `updated_at_ms` КОРНЯ) — сортировка и группировка. */
  dayMs: number;
  /** `display_name` корня. */
  name: string;
  /** Папка (имя проекта). */
  project: string;
  /** Профиль агента: `meta.agent_name ?? '—'` — колонка сравнения (§3/§4). */
  agent: string;
  /** Модель: `meta.active_model ?? '—'`. */
  model: string;
  /**
   * Токены корня + Σ детских total (null-дети не входят); `null` — нет
   * данных ни у корня, ни у всех детей; в суммы не входит.
   */
  total: number | null;
  tokensLabel: string;
  /** Дети, свёрнутые в эту строку (docs/14 §2). */
  subagents: UsageSubagents;
  cacheLabel: string;
  updatedAtMs: number;
}

/** Отчёт за окно: дни для баров, строки для таблицы, суммы и счётчик «н/д». */
export interface UsageReport {
  windowDays: number;
  periodStartMs: number;
  /** Сумма токенов за период (только КОРНИ с детьми внутри). */
  periodTotal: number;
  /** Самый «дорогой» день периода (для `aria-valuemax` и баров). */
  maxDayTotal: number;
  /** Дни по убыванию даты. */
  days: UsageDay[];
  /** Дни по убыванию, внутри дня — по `total` убыв.; null-токены в конце. */
  sessions: UsageSessionRow[];
  /** Сколько сессий периода без `tokens` («N сессий без данных о токенах»). */
  missingTokens: number;
}

/**
 * Собирает отчёт за `windowDays` (по умолчанию 14). Чистая: снимок не
 * мутируется, `now` инжектится — тесты живут без часов. Единица отчёта —
 * КОРЕНЬ (docs/14 §2): дети сворачиваются в строку родителя через
 * `identity.parent_session_id` и отдельными строками не бывают; окно
 * фильтрует корни по `updated_at_ms` (ребёнок корня в окне всё равно
 * сворачивается в него; ребёнок корня ЗА окном — не попадает никуда:
 * суммы считаются только по корням). `tokens === null` не роняет суммы
 * (план §3): такой корень идёт в таблицу с «—» и в `missingTokens`.
 */
export function buildUsageReport(
  snapshot: WorkspaceSnapshot,
  nowMs: number,
  windowDays: number = USAGE_WINDOW_DAYS,
): UsageReport {
  const periodStartMs = usageWindowStartMs(nowMs, windowDays);
  const projectNames = new Map(snapshot.projects.map((project) => [project.id, project.name]));

  // Дети по `identity.parent_session_id` (docs/14 §2: `meta.json.child_sessions`
  // ненадёжен — `[]` при живых детях; здесь ему не доверяем).
  const childrenByParent = new Map<string, Session[]>();
  for (const session of snapshot.sessions) {
    const parent = session.identity.parent_session_id;
    if (parent === null) continue;
    const siblings = childrenByParent.get(parent);
    if (siblings === undefined) childrenByParent.set(parent, [session]);
    else siblings.push(session);
  }

  const rows: UsageSessionRow[] = [];
  const dayTotals = new Map<number, number>();
  const dayCounts = new Map<number, number>();
  let missingTokens = 0;

  for (const session of snapshot.sessions) {
    // Дети — не строки: их токены сворачиваются в строку родителя ниже.
    if (session.identity.parent_session_id !== null) continue;
    if (session.updated_at_ms < periodStartMs) continue;
    const dayMs = startOfDayMs(session.updated_at_ms);
    const children = childrenByParent.get(session.id) ?? [];

    // Guard от NaN/Infinity на границе IPC (риск R-5) — как tokenValue в статусбаре.
    const ownTotal = finiteTotal(session.tokens);
    let subagentsTotal: number | null = null;
    for (const child of children) {
      const childTotal = finiteTotal(child.tokens);
      if (childTotal !== null) subagentsTotal = (subagentsTotal ?? 0) + childTotal;
    }
    // null у строки — только если нет данных ни у корня, ни у всех детей.
    const total =
      ownTotal === null && subagentsTotal === null ? null : (ownTotal ?? 0) + (subagentsTotal ?? 0);

    if (total === null) {
      missingTokens += 1;
    } else {
      dayTotals.set(dayMs, (dayTotals.get(dayMs) ?? 0) + total);
    }
    dayCounts.set(dayMs, (dayCounts.get(dayMs) ?? 0) + 1);
    rows.push({
      sessionId: session.id,
      dayMs,
      name: session.display_name,
      project: projectNames.get(session.project_id) ?? session.project_id,
      agent: (session.meta.agent_name ?? '').trim() || '—',
      model: (session.meta.active_model ?? '').trim() || '—',
      total,
      tokensLabel: formatUsageTokens(total),
      subagents: {
        count: children.length,
        total: subagentsTotal,
        label: subagentsTokensLabel(children.length, subagentsTotal),
      },
      cacheLabel: cacheShareLabel(session.tokens),
      updatedAtMs: session.updated_at_ms,
    });
  }

  let maxDayTotal = 0;
  for (const total of dayTotals.values()) maxDayTotal = Math.max(maxDayTotal, total);

  const days: UsageDay[] = [...dayCounts.keys()].map((dayMs) => {
    const total = dayTotals.get(dayMs) ?? 0;
    return {
      dayMs,
      label: dayLabel(dayMs, nowMs),
      total,
      sessions: dayCounts.get(dayMs) ?? 0,
      barPercent: maxDayTotal > 0 ? Math.round((total / maxDayTotal) * 100) : 0,
    };
  });
  days.sort((a, b) => b.dayMs - a.dayMs);

  rows.sort((a, b) => {
    if (a.dayMs !== b.dayMs) return b.dayMs - a.dayMs;
    // Внутри дня — по total убыв.; у null-токенов нет места в этой шкале,
    // поэтому они в конце дня (между собой — по свежести).
    if (a.total === null || b.total === null) {
      if (a.total !== b.total) return a.total === null ? 1 : -1;
      return b.updatedAtMs - a.updatedAtMs;
    }
    if (a.total !== b.total) return b.total - a.total;
    return b.updatedAtMs - a.updatedAtMs;
  });

  let periodTotal = 0;
  for (const total of dayTotals.values()) periodTotal += total;

  return { windowDays, periodStartMs, periodTotal, maxDayTotal, days, sessions: rows, missingTokens };
}

// ---- DOM-контроллер --------------------------------------------------------

/** Обработчики экрана Usage. */
export interface UsageHandlers {
  /**
   * Экран закрыли (кнопка «Назад к сессиям» или Esc). Панели возвращает
   * `app.ts`: он владеет картой панелей и механизмом `element.hidden`.
   */
  onClose: () => void;
}

/** Управление экраном Usage: то, что нужно вызвать из `shell/app.ts`. */
export interface UsageController {
  readonly element: HTMLElement;
  /** Показать экран на снимке (панели к этому моменту прячет `app.ts`). */
  open(snapshot: WorkspaceSnapshot, nowMs?: number): void;
  /** Перерисовать по новому снимку, пока экран открыт (board-событие). */
  update(snapshot: WorkspaceSnapshot, nowMs?: number): void;
  close(): void;
  isOpen(): boolean;
  destroy(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/**
 * Рисует экран Usage; `element` добавляется в `.workspace` в `app.ts`.
 * Модуль не знает про IPC: данные приходят снимком через `open`/`update`.
 */
export function createUsageScreen(handlers: UsageHandlers): UsageController {
  const section = el('section', 'usage');
  section.hidden = true;
  section.dataset['testid'] = 'usage';
  section.setAttribute('aria-label', 'Usage: расход токенов за 14 дней');
  // Фокус на секции (а не на кнопке): Tab стартует из экрана, а Esc и так
  // слушается на window — пока экран открыт, других «владельцев» Esc нет.
  section.tabIndex = -1;

  const title = el('h1', 'usage__title');
  const subtitle = el('p', 'usage__subtitle');
  const back = el('button', 'usage__back', '← Назад к сессиям');
  back.type = 'button';
  back.dataset['testid'] = 'usage-back';
  back.title = 'Вернуться к панелям сессий (Esc)';

  const head = el('header', 'usage__head');
  head.append(title, subtitle, back);

  const daysList = el('div', 'usage__days');
  daysList.dataset['testid'] = 'usage-days';
  // role обязателен: aria-label на div без роли скринридеры игнорируют
  // (generic-роль не имеет имени), список дней иначе безымянный.
  daysList.setAttribute('role', 'list');
  daysList.setAttribute('aria-label', 'Токены по дням');

  const tableWrap = el('div', 'usage__tablewrap');
  tableWrap.dataset['testid'] = 'usage-table';

  const empty = el(
    'p',
    'usage__empty',
    'За последние 14 дней активности нет — цифры появятся после первого запуска vibe.',
  );
  empty.dataset['testid'] = 'usage-empty';

  // Подпись честности (docs/14 §2): суммы сворачивают корень+детей, без
  // неё оркестраторская задача выглядела бы дешевле, чем есть.
  const note = el('p', 'usage__note', 'суммы включают токены субагентов');
  note.dataset['testid'] = 'usage-note';

  const missing = el('p', 'usage__missing');
  missing.dataset['testid'] = 'usage-missing';

  section.append(head, daysList, tableWrap, empty, note, missing);

  /** Бары по дням: ширина в % от максимума, максимальный день = 100%. */
  const renderDays = (report: UsageReport): void => {
    const desired: HTMLElement[] = [];
    for (const day of report.days) {
      const row = el('div', 'usage__day');
      row.dataset['dayMs'] = String(day.dayMs);
      row.setAttribute('role', 'listitem');
      const label = el('span', 'usage__day-label', day.label);
      const track = el('span', 'usage__day-track');
      track.setAttribute('role', 'meter');
      track.setAttribute('aria-label', `токены за ${day.label}`);
      track.setAttribute('aria-valuemin', '0');
      track.setAttribute('aria-valuemax', String(report.maxDayTotal));
      track.setAttribute('aria-valuenow', String(day.total));
      // Полное число — SR не расшифровывает «1.5k t» сам (подход tree.ts).
      track.setAttribute(
        'aria-valuetext',
        `${formatUsageTokensFull(day.total)} · ${day.sessions} ${pluralSessions(day.sessions)}`,
      );
      const fill = el('span', 'usage__day-fill');
      fill.style.width = `${day.barPercent}%`;
      track.appendChild(fill);
      const total = el('span', 'usage__day-total', formatUsageTokens(day.total));
      // Дубликат компактного числа: полный вариант уже прозвучал в
      // aria-valuetext метра — повтор «1.5k t» скринридеру не нужен.
      total.setAttribute('aria-hidden', 'true');
      total.title = `${day.sessions} ${pluralSessions(day.sessions)} за день`;
      row.append(label, track, total);
      desired.push(row);
    }
    daysList.replaceChildren(...desired);
    daysList.hidden = desired.length === 0;
  };

  /** Таблица по сессиям: имя, папка, профиль, модель, токены, доля кэша. */
  const renderTable = (report: UsageReport): void => {
    if (report.sessions.length === 0) {
      tableWrap.replaceChildren();
      tableWrap.hidden = true;
      empty.hidden = false;
      return;
    }
    const table = el('table', 'usage__table');
    const caption = el(
      'caption',
      'usage__caption',
      'Токены по корневым сессиям за последние 14 дней (субагенты свёрнуты в строку корня)',
    );
    const thead = el('thead');
    const headRow = el('tr');
    const columns: ReadonlyArray<readonly [string, string]> = [
      ['Сессия', 'имя корневой сессии (display_name); дети — не отдельные строки'],
      ['Папка', 'проект сессии'],
      ['Профиль', 'профиль агента (meta.agent_name) — сравнение экономии «с профилем» и «без», план §3/§4'],
      ['Модель', 'активная модель (meta.active_model)'],
      ['Токены', 'корень + Σ его субагентов; «—» — данных нет (docs/08 §1)'],
      ['Субагенты', 'дети (identity.parent_session_id) свёрнуты в родителя: «+N t» — сумма их total; «—» — детей нет или без данных (docs/14 §2)'],
      ['Кэш', 'доля кэшированных: cached_input / total'],
    ];
    for (const [label, hint] of columns) {
      const th = el('th', 'usage__th', label);
      th.scope = 'col';
      th.title = hint;
      headRow.appendChild(th);
    }
    thead.appendChild(headRow);

    const tbody = el('tbody');
    for (const row of report.sessions) {
      const tr = el('tr', 'usage__row');
      tr.dataset['sessionId'] = row.sessionId;
      const name = el('th', 'usage__cell usage__cell--name', row.name);
      name.scope = 'row';
      name.title = `обновлена ${new Date(row.updatedAtMs).toLocaleString('ru-RU')}`;
      // Ячейка токенов: видно компактное «1.5k t», скринридер слышит
      // полное число (как tokensNode в tree.ts — D12, docs/13 §2.1);
      // total строки уже включает детей (docs/14 §2).
      const tokensCell = el('td', 'usage__cell usage__num', row.tokensLabel);
      tokensCell.setAttribute('aria-label', formatUsageTokensFull(row.total));
      tokensCell.title = `всего с субагентами: ${formatUsageTokensFull(row.total)}`;
      // Свёрнутые дети: компактное «+1.5k t», скринридер слышит, сколько
      // детей и сколько в них токенов (полный вариант — как в токенах).
      const subagentsCell = el('td', 'usage__cell usage__num', row.subagents.label);
      subagentsCell.setAttribute(
        'aria-label',
        subagentsFullLabel(row.subagents.count, row.subagents.total),
      );
      subagentsCell.title = subagentsFullLabel(row.subagents.count, row.subagents.total);
      tr.append(
        name,
        el('td', 'usage__cell', row.project),
        el('td', 'usage__cell usage__cell--agent', row.agent),
        el('td', 'usage__cell usage__cell--model', row.model),
        tokensCell,
        subagentsCell,
        el('td', 'usage__cell usage__num', row.cacheLabel),
      );
      tbody.appendChild(tr);
    }
    table.append(caption, thead, tbody);
    tableWrap.replaceChildren(table);
    tableWrap.hidden = false;
    empty.hidden = true;
  };

  const render = (snapshot: WorkspaceSnapshot, nowMs: number | undefined): void => {
    const report = buildUsageReport(snapshot, nowMs ?? Date.now());
    title.textContent = `Usage · ${report.windowDays} дней`;
    subtitle.textContent =
      `${formatUsageTokens(report.periodTotal)} за период · ` +
      `${report.sessions.length} ${pluralSessions(report.sessions.length)}`;
    renderDays(report);
    renderTable(report);
    // Подпись честности видна вместе с данными; пустой период её прячет.
    note.hidden = report.sessions.length === 0;
    if (report.missingTokens > 0) {
      // «н/д» — отдельной строкой в подвале: null-токены в суммы не входят.
      missing.textContent =
        `${report.missingTokens} ${pluralSessions(report.missingTokens)} без данных о токенах — в суммы не входят`;
      missing.hidden = false;
    } else {
      missing.textContent = '';
      missing.hidden = true;
    }
  };

  const onKeydown = (event: KeyboardEvent): void => {
    if (event.key !== 'Escape') return;
    // Экран не модал: Esc слушаем на window, но только пока экран открыт.
    event.preventDefault();
    controller.close();
  };

  back.addEventListener('click', () => controller.close());

  const controller: UsageController = {
    element: section,
    open: (snapshot, nowMs) => {
      if (!section.hidden) {
        render(snapshot, nowMs);
        return;
      }
      render(snapshot, nowMs);
      section.hidden = false;
      window.addEventListener('keydown', onKeydown);
      section.focus();
    },
    update: (snapshot, nowMs) => {
      if (section.hidden) return;
      render(snapshot, nowMs);
    },
    close: () => {
      if (section.hidden) return;
      section.hidden = true;
      window.removeEventListener('keydown', onKeydown);
      handlers.onClose();
    },
    isOpen: () => !section.hidden,
    destroy: () => {
      window.removeEventListener('keydown', onKeydown);
      section.hidden = true;
      section.remove();
    },
  };
  return controller;
}

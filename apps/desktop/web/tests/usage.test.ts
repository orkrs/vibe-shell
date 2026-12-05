/**
 * Экран Usage (план MVP §3 «Экран Usage»): токены по сессиям и по дням
 * за 14 дней, с колонкой профиля агента.
 *
 * Проверяется:
 *  * чистые функции: окно 14 дней, группировка по дням, суммы ТОЛЬКО по
 *    сессиям с токенами (null не ломает — docs/08 §1), доля кэша,
 *    сортировка (день убыв., внутри дня total убыв., null-токены в конце),
 *    формат чисел (свой helper — формат зафиксирован тестом);
 *  * свёртка корень+дети (docs/14 «Разведка замера» п.2): дети по
 *    `identity.parent_session_id` НЕ отдельные строки, `total` строки —
 *    корень + Σ детей, суммы по дням/периоду — только по корням;
 *  * DOM-контроллер: показ/скрытие, кнопка «Назад к сессиям», Esc,
 *    обновление на новом снимке пока экран открыт (board-событие),
 *    пустой период, строка «N сессий без данных о токенах».
 *
 * Интеграция navItems-кнопки в каркасе не тестируется (app-тесты чужие) —
 * этот путь проверяется руками через `npm run dev:mock`.
 */

import { afterEach, beforeEach, describe, expect, it } from 'vitest';

import type { Session, Tokens, WorkspaceSnapshot } from '../src/contracts';
import {
  buildUsageReport,
  cacheShareLabel,
  createUsageScreen,
  dayLabel,
  formatUsageTokens,
  startOfDayMs,
  subagentsFullLabel,
  subagentsTokensLabel,
  usageWindowStartMs,
  USAGE_WINDOW_DAYS,
  type UsageController,
} from '../src/shell/usage';

// ---- фабрики минимальных, но контракт-валидных данных -----------------------

function makeSession(partial: Partial<Session> = {}): Session {
  return {
    id: 's1',
    project_id: 'p1',
    identity: { kind: 'Root', session_id: 's1', root_session_id: 's1', parent_session_id: null, depth: 0 },
    title: null,
    display_name: 'сессия s1',
    preview: 'привет',
    status: { status: 'Idle', source: 'FileSummary', at_ms: 0 },
    tokens: null,
    context: null,
    meta: {
      cwd: '/tmp/proj',
      origin_cwd: null,
      active_model: null,
      agent_name: null,
      approval_policy: null,
      reasoning_effort: null,
    },
    pinned: false,
    archived: false,
    subagent_ids: [],
    created_at_ms: 0,
    updated_at_ms: 0,
    ...partial,
  };
}

function makeTokens(total: number, cached: number | null = null): Tokens {
  return { input: total, output: 0, total, cached_input: cached };
}

function makeSnapshot(sessions: Session[]): WorkspaceSnapshot {
  return {
    contract_version: 1,
    generated_at_ms: 0,
    projects: [
      { id: 'p1', path: '/tmp/proj', name: 'proj', pinned: true, session_ids: sessions.map((s) => s.id), blocked_count: 0, running_count: 0 },
    ],
    sessions,
    subagents: [],
    tabs: [],
    layouts: [],
    health: { daemon: { Ready: { pid: 4242, panes: 1 } }, rpc: { Ready: { server_version: '3.2.0' } }, warnings: [] },
  };
}

// ---- фиксированное «сейчас»: 5 декабря 2026, 18:00 (локальная зона) ------

const NOW = new Date(2026, 11, 5, 18, 0).getTime();
/** Сегодня, 15:00 — самая свежая сессия с токенами. */
const TODAY_15 = new Date(2026, 11, 5, 15, 0).getTime();
/** Сегодня, 10:00 — вторая сессия дня. */
const TODAY_10 = new Date(2026, 11, 5, 10, 0).getTime();
/** Вчера, 12:00. */
const YESTERDAY = new Date(2026, 11, 4, 12, 0).getTime();
/** 13 дней назад (22 ноября) — нижняя граница окна 14 дней. */
const DAYS_13 = new Date(2026, 10, 22, 9, 0).getTime();
/** 20 дней назад (15 ноября) — за окном. */
const DAYS_20 = new Date(2026, 10, 15, 9, 0).getTime();

const baseSessions = (): Session[] => [
  makeSession({
    id: 's1',
    display_name: 'правки в api',
    tokens: makeTokens(1500, 600),
    meta: { cwd: '/tmp/proj', origin_cwd: null, active_model: 'mistral-large-2411', agent_name: 'orchestrator', approval_policy: null, reasoning_effort: null },
    updated_at_ms: TODAY_15,
  }),
  makeSession({
    id: 's2',
    display_name: 'разведка формата',
    tokens: makeTokens(3600),
    meta: { cwd: '/tmp/proj', origin_cwd: null, active_model: 'mistral-medium-2507', agent_name: null, approval_policy: null, reasoning_effort: null },
    updated_at_ms: TODAY_10,
  }),
  makeSession({
    id: 's3',
    display_name: 'вчерашняя',
    tokens: makeTokens(1000, 250),
    updated_at_ms: YESTERDAY,
  }),
  makeSession({
    id: 's4',
    display_name: 'без токенов',
    tokens: null,
    updated_at_ms: TODAY_15,
  }),
  // За окном 14 дней — в отчёт попасть не должна.
  makeSession({ id: 's5', display_name: 'древняя', tokens: makeTokens(999_999), updated_at_ms: DAYS_20 }),
  makeSession({
    id: 's6',
    display_name: 'на границе окна',
    tokens: makeTokens(500),
    project_id: '/без-проекта',
    updated_at_ms: DAYS_13,
  }),
];

/**
 * Дочерняя (субагент) сессия: `identity.parent_session_id` — единственная
 * честная связь с родителем (docs/14 §2: `meta.json.child_sessions`
 * ненадёжен и здесь не используется).
 */
function makeChild(
  id: string,
  parentId: string,
  total: number | null,
  atMs: number = TODAY_15,
): Session {
  return makeSession({
    id,
    display_name: `субагент ${id}`,
    tokens: total === null ? null : makeTokens(total),
    updated_at_ms: atMs,
    identity: {
      kind: 'Subagent',
      session_id: id,
      root_session_id: parentId,
      parent_session_id: parentId,
      depth: 1,
    },
  });
}

// ---- чистые функции --------------------------------------------------------

describe('formatUsageTokens (свой helper, подход formatTokens из tree.ts)', () => {
  it('null — честный «—»; компактные суффиксы k/M', () => {
    expect(formatUsageTokens(null)).toBe('—');
    expect(formatUsageTokens(940)).toBe('940 t');
    expect(formatUsageTokens(1000)).toBe('1.0k t');
    expect(formatUsageTokens(1500)).toBe('1.5k t');
    expect(formatUsageTokens(1_500_000)).toBe('1.5M t');
  });
});

describe('cacheShareLabel (доля кэшированных)', () => {
  it('null-токены, null-кэш и нулевой total — «—», без NaN', () => {
    expect(cacheShareLabel(null)).toBe('—');
    expect(cacheShareLabel(makeTokens(1500, null))).toBe('—');
    expect(cacheShareLabel(makeTokens(0, 0))).toBe('—');
    expect(cacheShareLabel(makeTokens(1500, 600))).toBe('40%');
    expect(cacheShareLabel(makeTokens(1000, 333))).toBe('33%');
  });
});

describe('окно и подписи дней', () => {
  it('окно 14 дней: полночь 13 суток назад, сегодня включена', () => {
    expect(USAGE_WINDOW_DAYS).toBe(14);
    expect(usageWindowStartMs(NOW)).toBe(new Date(2026, 10, 22, 0, 0, 0, 0).getTime());
    expect(startOfDayMs(NOW)).toBe(new Date(2026, 11, 5, 0, 0, 0, 0).getTime());
  });

  it('подпись дня: сегодня помечается, чужой год — с годом', () => {
    expect(dayLabel(startOfDayMs(NOW), NOW)).toBe('сегодня · 05.12');
    expect(dayLabel(startOfDayMs(YESTERDAY), NOW)).toBe('04.12');
    expect(dayLabel(new Date(2025, 11, 5).getTime(), NOW)).toBe('05.12.2025');
  });
});

describe('buildUsageReport (группировка, суммы, сортировка)', () => {
  const report = buildUsageReport(makeSnapshot(baseSessions()), NOW);

  it('дни по убыванию даты, максимальный день = 100% бара', () => {
    expect(report.days.map((day) => day.label)).toEqual(['сегодня · 05.12', '04.12', '22.11']);
    const today = report.days[0]!;
    expect(today).toMatchObject({ total: 5100, sessions: 3, barPercent: 100 });
    expect(report.days[1]!).toMatchObject({ total: 1000, sessions: 1, barPercent: 20 });
    expect(report.days[2]!).toMatchObject({ total: 500, sessions: 1, barPercent: 10 });
    expect(report.maxDayTotal).toBe(5100);
  });

  it('null-токены НЕ ломают суммы: не входят ни в день, ни в период (без NaN)', () => {
    // s1 1500 + s2 3600 = 5100 сегодня; s4 (null) в сумму не входит.
    expect(report.periodTotal).toBe(6600);
    expect(report.missingTokens).toBe(1);
    const labels = [...report.days.map((day) => day.total), ...report.sessions.flatMap((row) => [row.tokensLabel, row.cacheLabel])];
    for (const label of labels.map(String)) {
      expect(label).not.toMatch(/NaN|undefined/);
    }
  });

  it('сессии: день убыв., внутри дня total убыв., null-токены в конце', () => {
    expect(report.sessions.map((row) => row.sessionId)).toEqual(['s2', 's1', 's4', 's3', 's6']);
    // s5 за окном 14 дней — в отчёт не попала.
    expect(report.sessions.some((row) => row.sessionId === 's5')).toBe(false);
  });

  it('строки: папка по имени проекта (fallback — id), профиль и модель с fallback «—»', () => {
    const [s2, s1, s4, s3, s6] = report.sessions;
    expect(s1!).toMatchObject({
      name: 'правки в api',
      project: 'proj',
      agent: 'orchestrator',
      model: 'mistral-large-2411',
      tokensLabel: '1.5k t',
      cacheLabel: '40%',
    });
    expect(s2!).toMatchObject({ agent: '—', model: 'mistral-medium-2507', tokensLabel: '3.6k t', cacheLabel: '—' });
    // Без токенов и без meta: всё честное «—», день всё равно посчитан.
    expect(s4!).toMatchObject({ tokensLabel: '—', cacheLabel: '—', agent: '—', model: '—' });
    expect(s3!.cacheLabel).toBe('25%');
    // Проекта с таким id в снимке нет — показываем id как есть.
    expect(s6!.project).toBe('/без-проекта');
  });

  it('граница окна: ровно в полночь — включена, на миллисекунду раньше — нет', () => {
    const start = usageWindowStartMs(NOW);
    const atStart = makeSession({ id: 'edge-in', tokens: makeTokens(10), updated_at_ms: start });
    const beforeStart = makeSession({ id: 'edge-out', tokens: makeTokens(10), updated_at_ms: start - 1 });
    const report = buildUsageReport(makeSnapshot([atStart, beforeStart]), NOW);
    expect(report.sessions.map((row) => row.sessionId)).toEqual(['edge-in']);
  });

  it('пустой снимок: без NaN, нули и пустые списки', () => {
    const report = buildUsageReport(makeSnapshot([]), NOW);
    expect(report).toMatchObject({ periodTotal: 0, maxDayTotal: 0, missingTokens: 0 });
    expect(report.days).toEqual([]);
    expect(report.sessions).toEqual([]);
  });
});

describe('подписи субагентов (свёртка docs/14 §2)', () => {
  it('subagentsTokensLabel: «+N t» или честный «—» без детей/данных', () => {
    expect(subagentsTokensLabel(3, 600)).toBe('+600 t');
    expect(subagentsTokensLabel(2, 1_500_000)).toBe('+1.5M t');
    // Нет детей, у всех детей null — «—» (null-стойкость, план §3).
    expect(subagentsTokensLabel(0, 600)).toBe('—');
    expect(subagentsTokensLabel(3, null)).toBe('—');
  });

  it('subagentsFullLabel: полный текст для скринридера', () => {
    expect(subagentsFullLabel(0, null)).toBe('субагентов нет');
    expect(subagentsFullLabel(3, null)).toBe('3 субагента без данных о токенах');
    expect(subagentsFullLabel(1, 600)).toBe('1 субагент · 600 токенов');
    expect(subagentsFullLabel(5, 600)).toBe('5 субагентов · 600 токенов');
  });
});

describe('buildUsageReport: свёртка корень+дети (docs/14 «Разведка замера» п.2)', () => {
  it('один родитель с 3 детьми: строка одна, total = корень + Σ детей, «+N t»', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'root', display_name: 'оркестраторская', tokens: makeTokens(1000), updated_at_ms: TODAY_15 }),
      makeChild('c1', 'root', 100),
      makeChild('c2', 'root', 200),
      makeChild('c3', 'root', 300),
    ]);
    const report = buildUsageReport(snapshot, NOW);

    // Дети — НЕ отдельные строки: в таблице только корень.
    expect(report.sessions.map((row) => row.sessionId)).toEqual(['root']);
    expect(report.missingTokens).toBe(0);

    const root = report.sessions[0]!;
    // Честная сумма: 1000 у корня + 100+200+300 у детей (без свёртки
    // задача выглядела бы на 600 токенов дешевле, чем есть).
    expect(root.total).toBe(1600);
    expect(root.tokensLabel).toBe('1.6k t');
    expect(root.subagents).toEqual({ count: 3, total: 600, label: '+600 t' });
    // Дни и период — только по корням (с детьми внутри): один день,
    // 1600 токенов, 1 сессия-корень.
    expect(report.periodTotal).toBe(1600);
    expect(report.days).toEqual([
      { dayMs: startOfDayMs(TODAY_15), label: 'сегодня · 05.12', total: 1600, sessions: 1, barPercent: 100 },
    ]);
  });

  it('ребёнок с null-токенами: в сумму не входит, но в счётчике детей виден', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'root', tokens: makeTokens(1000), updated_at_ms: TODAY_15 }),
      makeChild('c1', 'root', 100),
      makeChild('c2', 'root', null),
    ]);
    const root = buildUsageReport(snapshot, NOW).sessions[0]!;
    expect(root.total).toBe(1100);
    expect(root.subagents).toEqual({ count: 2, total: 100, label: '+100 t' });
  });

  it('null у корня и ВСЕХ детей → честный «—»: ни дня, ни периода, missingTokens', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'root', tokens: null, updated_at_ms: TODAY_15 }),
      makeChild('c1', 'root', null),
      makeChild('c2', 'root', null),
    ]);
    const report = buildUsageReport(snapshot, NOW);
    const root = report.sessions[0]!;
    expect(root.total).toBeNull();
    expect(root.tokensLabel).toBe('—');
    expect(root.subagents).toEqual({ count: 2, total: null, label: '—' });
    expect(report.periodTotal).toBe(0);
    expect(report.days[0]!).toMatchObject({ total: 0, sessions: 1 });
    expect(report.missingTokens).toBe(1);
  });

  it('null у корня, но есть токены у ребёнка → строка не «н/д»: total из детей', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'root', tokens: null, updated_at_ms: TODAY_15 }),
      makeChild('c1', 'root', 250),
    ]);
    const root = buildUsageReport(snapshot, NOW).sessions[0]!;
    expect(root.total).toBe(250);
    expect(reportMissing(buildUsageReport(snapshot, NOW))).toBe(0);
  });

  it('дни/период только по корням: дети не удваивают суммы между строками', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'r1', tokens: makeTokens(1000), updated_at_ms: TODAY_15 }),
      makeChild('c1', 'r1', 500),
      makeSession({ id: 'r2', tokens: makeTokens(400), updated_at_ms: TODAY_10 }),
    ]);
    const report = buildUsageReport(snapshot, NOW);
    expect(report.sessions.map((row) => row.sessionId)).toEqual(['r1', 'r2']);
    // Сегодня: (1000+500) + 400 — по корням, дети внутри них.
    expect(report.periodTotal).toBe(1900);
    expect(report.days[0]!).toMatchObject({ total: 1900, sessions: 2, barPercent: 100 });
  });

  it('ребёнок корня ЗА окном не попадает никуда: суммы только по корням окна', () => {
    const snapshot = makeSnapshot([
      // Корень в окне, его «древний» ребёнок всё равно сворачивается в него.
      makeSession({ id: 'in', tokens: makeTokens(100), updated_at_ms: TODAY_15 }),
      makeChild('old-child', 'in', 50, DAYS_20),
      // Корень за окном: ни строки, ни токенов его ребёнка в отчёте нет.
      makeSession({ id: 'out', tokens: makeTokens(999_999), updated_at_ms: DAYS_20 }),
      makeChild('out-child', 'out', 777, TODAY_15),
    ]);
    const report = buildUsageReport(snapshot, NOW);
    expect(report.sessions.map((row) => row.sessionId)).toEqual(['in']);
    expect(report.sessions[0]!.subagents).toEqual({ count: 1, total: 50, label: '+50 t' });
    expect(report.periodTotal).toBe(150);
  });

  it('чистые helpers свёртки не дают NaN при мусорных total (риск R-5)', () => {
    const snapshot = makeSnapshot([
      makeSession({ id: 'root', tokens: makeTokens(Number.NaN), updated_at_ms: TODAY_15 }),
      makeChild('c1', 'root', 10),
    ]);
    const root = buildUsageReport(snapshot, NOW).sessions[0]!;
    expect(root.total).toBe(10);
    expect(root.tokensLabel).toBe('10 t');
  });
});

/** missingTokens отчёта — для читаемости проверок null-стойкости. */
function reportMissing(report: ReturnType<typeof buildUsageReport>): number {
  return report.missingTokens;
}


describe('DOM-контроллер экрана Usage', () => {
  let closed = 0;
  let screen: UsageController;
  let root: HTMLElement;

  beforeEach(() => {
    document.body.replaceChildren();
    closed = 0;
    screen = createUsageScreen({ onClose: () => { closed += 1; } });
    root = document.createElement('div');
    root.appendChild(screen.element);
    document.body.appendChild(root);
  });

  const query = (selector: string): HTMLElement | null => root.querySelector(selector);

  // Слушатель Esc живёт на window, пока экран открыт: без зачистки он
  // протекал бы в следующие тесты этого блока.
  afterEach(() => {
    screen.destroy();
  });

  it('open: секция видима, заголовок «14 дней» с суммой, бары и таблица нарисованы', () => {
    expect(screen.isOpen()).toBe(false);
    screen.open(makeSnapshot(baseSessions()), NOW);

    expect(screen.isOpen()).toBe(true);
    expect(screen.element.hidden).toBe(false);
    expect(query('[data-testid="usage"]')).not.toBeNull();
    expect(query('.usage__title')?.textContent).toBe('Usage · 14 дней');
    expect(query('.usage__subtitle')?.textContent).toContain('6.6k t за период');
    expect(query('.usage__subtitle')?.textContent).toContain('5 сессий');

    // Бары: 3 дня, максимальный (сегодня) — 100%, метки скринридеру тоже.
    const days = [...root.querySelectorAll<HTMLElement>('.usage__day')];
    expect(days).toHaveLength(3);
    expect(days[0]!.querySelector<HTMLElement>('.usage__day-fill')?.style.width).toBe('100%');
    const today = days[0]!.querySelector<HTMLElement>('.usage__day-track');
    expect(today?.getAttribute('role')).toBe('meter');
    expect(today?.getAttribute('aria-valuenow')).toBe('5100');
    expect(today?.getAttribute('aria-valuemax')).toBe('5100');
    // Полное число в aria-valuetext: SR не расшифровывает «5.1k t» сам.
    // Сегодня: s1+s2 = 5100 токенов, 3 сессии (s4 без токенов — в счётчике).
    expect(today?.getAttribute('aria-valuetext')).toBe('5100 токенов · 3 сессии');

    // Дни — настоящий список: role=list/listitem, иначе aria-label контейнера
    // скринридеры игнорируют (у generic-роли нет имени).
    expect(query('[data-testid="usage-days"]')?.getAttribute('role')).toBe('list');
    expect(days[0]!.getAttribute('role')).toBe('listitem');

    // Таблица: 5 сессий окна, null-токены — «—», профиль агента — колонкой.
    const rows = [...root.querySelectorAll<HTMLElement>('.usage__row')];
    expect(rows).toHaveLength(5);
    expect(rows[0]!.dataset['sessionId']).toBe('s2');
    const s1 = query('.usage__row[data-session-id="s1"]');
    expect(s1?.textContent).toContain('orchestrator');
    expect(s1?.textContent).toContain('1.5k t');
    expect(s1?.textContent).toContain('40%');
    const s4 = query('.usage__row[data-session-id="s4"]');
    expect(s4?.textContent).toContain('—');

    // A11y: ячейка токенов видна компактно («1.5k t»), а скринридер слышит
    // полное число; null-токены — честное «нет данных» (подход tree.ts, D12).
    const s1Tokens = s1?.querySelector<HTMLElement>('td.usage__num');
    expect(s1Tokens?.getAttribute('aria-label')).toBe('1500 токенов');
    const s4Tokens = s4?.querySelector<HTMLElement>('td.usage__num');
    expect(s4Tokens?.getAttribute('aria-label')).toBe('нет данных о токенах');

    // Подвал: подпись честности (docs/14 §2) — вместе с данными.
    const note = query('[data-testid="usage-note"]');
    expect(note?.hidden).toBe(false);
    expect(note?.textContent).toContain('суммы включают токены субагентов');

    // Подвал: null-токены — отдельной строкой, в суммы не входят.
    const missing = query('[data-testid="usage-missing"]');
    expect(missing?.hidden).toBe(false);
    expect(missing?.textContent).toContain('1 сессия без данных о токенах');
    expect(missing?.textContent).not.toMatch(/NaN|undefined/);
  });

  it('свёртка в DOM: дети — колонка «субагенты +N t» в строке корня', () => {
    screen.open(
      makeSnapshot([
        makeSession({ id: 'root', display_name: 'оркестраторская', tokens: makeTokens(1000, 400), updated_at_ms: TODAY_15 }),
        makeChild('c1', 'root', 100),
        makeChild('c2', 'root', 200),
        makeChild('c3', 'root', 300),
      ]),
      NOW,
    );

    // Одна строка-корень: дети НЕ отдельными строками.
    const rows = [...root.querySelectorAll<HTMLElement>('.usage__row')];
    expect(rows).toHaveLength(1);
    expect(rows[0]!.dataset['sessionId']).toBe('root');

    // Токены строки — с детьми: «1.6k t», SR слышит полное число.
    const tokensCell = rows[0]!.querySelectorAll<HTMLElement>('td.usage__num')[0]!;
    expect(tokensCell.textContent).toBe('1.6k t');
    expect(tokensCell.getAttribute('aria-label')).toBe('1600 токенов');

    // Колонка субагентов: «+600 t», SR слышит счётчик и полную сумму.
    const subagentsCell = rows[0]!.querySelectorAll<HTMLElement>('td.usage__num')[1]!;
    expect(subagentsCell.textContent).toBe('+600 t');
    expect(subagentsCell.getAttribute('aria-label')).toBe('3 субагента · 600 токенов');

    // Заголовок таблицы знает про новую колонку.
    const heads = [...root.querySelectorAll<HTMLElement>('.usage__th')].map((th) => th.textContent);
    expect(heads).toContain('Субагенты');
  });

  it('пустой период: бары и таблица спрятаны, подсказка видна', () => {
    screen.open(makeSnapshot([makeSession({ id: 'old', tokens: makeTokens(5), updated_at_ms: DAYS_20 })]), NOW);

    expect(query('[data-testid="usage-days"]')?.hidden).toBe(true);
    expect(query('[data-testid="usage-table"]')?.hidden).toBe(true);
    expect(query('[data-testid="usage-empty"]')?.hidden).toBe(false);
    // Нет данных — подпись честности не нужна.
    expect(query('[data-testid="usage-note"]')?.hidden).toBe(true);
    expect(query('[data-testid="usage-missing"]')?.hidden).toBe(true);
  });

  it('кнопка «Назад к сессиям» закрывает экран (onClose один раз)', () => {
    screen.open(makeSnapshot(baseSessions()), NOW);
    (query('[data-testid="usage-back"]') as HTMLButtonElement).click();
    expect(screen.isOpen()).toBe(false);
    expect(screen.element.hidden).toBe(true);
    expect(closed).toBe(1);

    // Повторный close() закрытого — не дёргает onClose.
    screen.close();
    expect(closed).toBe(1);
  });

  it('Esc закрывает экран', () => {
    screen.open(makeSnapshot(baseSessions()), NOW);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));
    expect(screen.isOpen()).toBe(false);
    expect(closed).toBe(1);
  });

  it('update на открытом экране перерисовывает данные (board-событие)', () => {
    screen.open(makeSnapshot(baseSessions()), NOW);
    screen.update(
      makeSnapshot([
        makeSession({ id: 'fresh', display_name: 'новый день', tokens: makeTokens(99_000, 49_500), updated_at_ms: TODAY_15 }),
      ]),
      NOW,
    );
    const rows = [...root.querySelectorAll<HTMLElement>('.usage__row')];
    expect(rows).toHaveLength(1);
    expect(rows[0]!.textContent).toContain('новый день');
    expect(rows[0]!.textContent).toContain('99.0k t');
    expect(rows[0]!.textContent).toContain('50%');
  });

  it('update на закрытом экране — no-op: экран не всплывает без open', () => {
    screen.update(makeSnapshot(baseSessions()), NOW);
    expect(screen.isOpen()).toBe(false);
    expect(closed).toBe(0);
  });

  it('destroy снимает слушатель Esc и убирает секцию из DOM', () => {
    screen.open(makeSnapshot(baseSessions()), NOW);
    screen.destroy();
    expect(screen.element.isConnected).toBe(false);
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', cancelable: true }));
    expect(closed).toBe(0);
  });
});

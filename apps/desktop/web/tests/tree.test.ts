/**
 * T26: дерево «папка → сессии» на фикстуре 110 сессий и на golden-снимке.
 *
 * Проверяется то, что требует приёмка: счётчики папок, отсутствие детей в дереве
 * (И2), превью одной строкой, честный «—» вместо токенов, клик → `open_session`,
 * ленивое раскрытие и рендер 110 сессий быстрее 100 мс.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';

import goldenJson from '../../../../crates/vs-model/tests/golden/workspace_snapshot.json';
import fixtureJson from './fixtures/snapshot-110.json';
import type { Session, WorkspaceSnapshot } from '../src/contracts';
import {
  buildTreeModel,
  firstLine,
  formatRelativeTime,
  formatShortDate,
  formatTokens,
  isHeuristic,
  renderTree,
  sourceLabel,
  sortSessions,
  statusLabel,
  statusTone,
  sessionTone,
  type TreeController,
} from '../src/shell/tree';

const fixture = fixtureJson as unknown as WorkspaceSnapshot;
const golden = goldenJson as unknown as WorkspaceSnapshot;

/** Порог из приёмки T26: рендер 110 сессий — меньше 100 мс. */
const RENDER_BUDGET_MS = 100;

let container: HTMLElement;

beforeEach(() => {
  document.body.replaceChildren();
  container = document.createElement('div');
  document.body.appendChild(container);
});

function mount(snapshot: WorkspaceSnapshot, onOpenSession = vi.fn()): { tree: TreeController; open: typeof onOpenSession } {
  const tree = renderTree(container, snapshot, { onOpenSession });
  return { tree, open: onOpenSession };
}

describe('модель дерева', () => {
  it('110 сессий дают 4 папки и 10 корневых сессий', () => {
    const model = buildTreeModel(fixture);
    expect(model).toHaveLength(4);
    const sessions = model.flatMap((node) => node.sessions);
    expect(sessions).toHaveLength(10);
    expect(sessions.every((session) => session.identity.kind === 'Root')).toBe(true);
    expect(model.map((node) => node.project.name)).toEqual(['proj1', 'proj2', 'proj3', 'tmp']);
  });

  it('дети не попадают в дерево, хотя они есть в снимке (И2)', () => {
    const children = fixture.sessions.filter((session) => session.identity.kind === 'Subagent');
    expect(children).toHaveLength(100);
    const ids = new Set(buildTreeModel(fixture).flatMap((node) => node.sessions.map((session) => session.id)));
    for (const child of children) expect(ids.has(child.id)).toBe(false);
  });

  it('счётчики папки совпадают со снимком STORE и с содержимым дерева', () => {
    const model = buildTreeModel(fixture);
    for (const node of model) {
      expect(node.counters.total).toBe(node.sessions.length);
      expect(node.counters.total).toBe(node.project.session_ids.length);
      expect(node.counters.running).toBe(node.project.running_count);
      expect(node.counters.blocked).toBe(node.project.blocked_count);
      expect(node.counters.subagents).toBe(
        node.sessions.reduce((sum, session) => sum + session.subagent_ids.length, 0),
      );
    }
    const sum = (pick: (node: (typeof model)[number]) => number): number =>
      model.reduce((total, node) => total + pick(node), 0);
    expect(sum((node) => node.counters.running)).toBe(6);
    expect(sum((node) => node.counters.blocked)).toBe(2);
    expect(sum((node) => node.counters.subagents)).toBe(100);
    expect(sum((node) => node.counters.total)).toBe(10);
  });

  it('у первой папки видно 48 вложений (данные этой машины, DoD-7)', () => {
    const first = buildTreeModel(fixture)[0];
    expect(first?.sessions[0]?.subagent_ids).toHaveLength(48);
  });
});

describe('рендер дерева', () => {
  it('папки свёрнуты, строк сессий нет до раскрытия (ленивое раскрытие)', () => {
    const { tree } = mount(fixture);
    expect(tree.element.querySelectorAll('.tree__project')).toHaveLength(4);
    expect(tree.element.querySelectorAll('[data-session-id]')).toHaveLength(0);
    expect(tree.rowFor('child-1')).toBeNull();
  });

  it('110 сессий: раскрытие всех папок и рендер укладываются в 100 мс', () => {
    const startedAt = performance.now();
    const { tree } = mount(fixture);
    tree.expandAll();
    const elapsed = performance.now() - startedAt;

    expect(tree.element.querySelectorAll('[data-session-id]')).toHaveLength(10);
    // Число печатается, чтобы приёмка T26 была видна в логе гейта, а не только в assert.
    console.info(`[T26] дерево 110 сессий: ${elapsed.toFixed(1)} мс (бюджет ${RENDER_BUDGET_MS} мс)`);
    expect(elapsed).toBeLessThan(RENDER_BUDGET_MS);
  });

  it('в DOM нет ни одной дочерней сессии', () => {
    const { tree } = mount(fixture);
    tree.expandAll();
    const ids = [...tree.element.querySelectorAll<HTMLElement>('[data-session-id]')].map(
      (row) => row.dataset['sessionId'] ?? '',
    );
    expect(ids).toHaveLength(10);
    expect(ids.some((id) => id.startsWith('child-'))).toBe(false);
  });

  it('счётчики папки видны бейджами: ждут / работают / вложения / всего', () => {
    const { tree } = mount(fixture);
    const proj1 = tree.element.querySelector<HTMLElement>('[data-project-id="/home/u/proj1"]');
    expect(proj1).not.toBeNull();
    expect(proj1!.querySelector('.badge--blocked')?.textContent).toBe('1');
    expect(proj1!.querySelector('.badge--running')?.textContent).toBe('2');
    expect(proj1!.querySelector('.badge--subagents')?.textContent).toBe('88');
    expect(proj1!.querySelector('.badge--total')?.textContent).toBe('4');
    expect(proj1!.querySelector('.tree__project-head')?.getAttribute('aria-expanded')).toBe('false');
  });

  it('строка сессии: имя, модель, токены, «N вложений» и одна строка превью', () => {
    const { tree } = mount(fixture);
    const root = buildTreeModel(fixture)[0]!.sessions[0]!;
    tree.expand('/home/u/proj1');
    const row = tree.rowFor(root.id);
    expect(row).not.toBeNull();
    const text = row!.textContent ?? '';
    expect(text).toContain(root.display_name);
    expect(text).toContain('mistral-');
    expect(text).toContain('1.5k t');
    expect(text).toContain('48 вложений');
    expect(text).toContain(firstLine(root.preview));
    expect(text).not.toContain('второй строкой');
    expect(row!.querySelector('.dot')?.getAttribute('title')).toContain('OSC 7501');
  });

  it('нет токенов — честный прочерк, а не ноль', () => {
    const session = fixture.sessions.find((item) => item.tokens === null && item.identity.kind === 'Root');
    expect(session).toBeDefined();
    const { tree } = mount(fixture);
    tree.expand(String(session!.project_id));
    const row = tree.rowFor(session!.id);
    expect(row?.querySelector('.session__tokens')?.textContent).toBe('—');
    expect(formatTokens(null)).toBe('—');
  });

  it('клик по сессии открывает её в режиме Resume', () => {
    const { tree, open } = mount(fixture);
    const root = buildTreeModel(fixture)[0]!.sessions[1]!;
    tree.expand('/home/u/proj1');
    const row = tree.rowFor(root.id);
    row!.click();
    expect(open).toHaveBeenCalledTimes(1);
    const session = open.mock.calls[0]![0] as Session;
    expect(session.id).toBe(root.id);
    expect(row!.classList.contains('session--selected')).toBe(true);
    expect(row!.getAttribute('aria-selected')).toBe('true');
  });

  it('свёрнутая папка забывает строки: rowFor не возвращает отсоединённый узел', () => {
    const { tree } = mount(fixture);
    const root = buildTreeModel(fixture)[0]!.sessions[0]!;
    tree.expand('/home/u/proj1');
    expect(tree.rowFor(root.id)).not.toBeNull();
    tree.collapse('/home/u/proj1');
    expect(tree.rowFor(root.id)).toBeNull();
    expect(tree.isExpanded('/home/u/proj1')).toBe(false);
  });

  it('update() сохраняет раскрытые папки и пересобирает модель', () => {
    const { tree } = mount(fixture);
    tree.expand('/home/u/proj2');
    const next: WorkspaceSnapshot = structuredClone(fixture);
    next.projects[1]!.running_count = 0;
    next.sessions = next.sessions.map((session) =>
      session.project_id === '/home/u/proj2' && session.identity.kind === 'Root'
        ? { ...session, status: { status: 'Idle', source: 'FileSummary', at_ms: 1 } }
        : session,
    );
    tree.update(next);
    expect(tree.isExpanded('/home/u/proj2')).toBe(true);
    const proj2 = tree.element.querySelector<HTMLElement>('[data-project-id="/home/u/proj2"]');
    expect(proj2!.querySelector('.badge--running')).toBeNull();
  });

  it('D13: фокус на строке не падает после 10 board-апдейтов (keyed reconciliation)', () => {
    const { tree } = mount(fixture);
    tree.expand('/home/u/proj1');
    const root = buildTreeModel(fixture)[0]!.sessions[0]!;
    const row = tree.rowFor(root.id)!;
    row.focus();
    expect(document.activeElement).toBe(row);
    for (let index = 0; index < 10; index += 1) {
      const next: WorkspaceSnapshot = structuredClone(fixture);
      next.generated_at_ms = index;
      tree.update(next);
    }
    const rowAfter = tree.rowFor(root.id)!;
    expect(rowAfter).toBe(row); // тот же DOM-узел, не пересозданный
    expect(document.activeElement).toBe(rowAfter); // фокус на месте
  });

  it('D12: статус-dot доступен скринридеру (role=img + aria-label, не aria-hidden)', () => {
    const { tree } = mount(fixture);
    tree.expand('/home/u/proj1');
    const dot = tree.rowFor(buildTreeModel(fixture)[0]!.sessions[0]!.id)!.querySelector('.dot')!;
    expect(dot.getAttribute('aria-hidden')).toBeNull();
    expect(dot.getAttribute('role')).toBe('img');
    expect(dot.getAttribute('aria-label')).toContain('·');
  });

  it('golden-снимок тоже даёт ровно одну корневую строку (ребёнок скрыт)', () => {
    const { tree } = mount(golden);
    tree.expandAll();
    const rows = tree.element.querySelectorAll<HTMLElement>('[data-session-id]');
    expect(rows).toHaveLength(1);
    expect(rows[0]!.dataset['sessionId']).toBe('ad589cf8-0000-4000-8000-000000000001');
    expect(rows[0]!.textContent).toContain('Почини сборку');
  });
});

describe('подписи статусов (риск R-3: источник всегда виден)', () => {
  it('тон статуса различает все варианты', () => {
    expect(statusTone('Idle')).toBe('idle');
    expect(statusTone('Unknown')).toBe('unknown');
    expect(statusTone({ Running: { active_turn: null } })).toBe('running');
    expect(statusTone({ Blocked: { kind: 'Permission' } })).toBe('blocked');
    expect(statusTone({ Blocked: { kind: 'Question' } })).toBe('blocked');
    expect(statusTone({ Failed: { message: 'boom' } })).toBe('failed');
    expect(statusTone({ Exited: { code: 0, signal: null } })).toBe('exited');
  });

  it('blocked подписан по виду блокировки', () => {
    expect(statusLabel({ Blocked: { kind: 'Permission' } })).toBe('ждёт разрешения');
    expect(statusLabel({ Blocked: { kind: 'Question' } })).toBe('ждёт ответа');
    expect(statusLabel({ Failed: { message: 'boom' } })).toBe('ошибка: boom');
    expect(statusLabel('Idle')).toBe('простой');
  });

  it('эвристика помечается, файл и OSC — нет', () => {
    expect(isHeuristic({ status: 'Idle', source: 'WindowTitle', at_ms: 0 })).toBe(true);
    expect(isHeuristic({ status: 'Idle', source: 'ScreenHeuristic', at_ms: 0 })).toBe(true);
    expect(isHeuristic({ status: 'Idle', source: 'FileSummary', at_ms: 0 })).toBe(false);
    expect(sourceLabel('Osc7501')).toBe('OSC 7501');
    expect(sourceLabel('FileSummary')).toBe('файл сессии');
    expect(sourceLabel('WindowTitle')).toContain('эвристика');
  });

  it('превью берётся первой непустой строкой', () => {
    expect(firstLine('\n  первая \nвторая')).toBe('первая');
    expect(firstLine('')).toBe('');
    const session = fixture.sessions[0]!;
    expect(sessionTone(session)).toBe('running');
  });
});

describe('сортировка по последней активности (§2 MVP)', () => {
  it('sortSessions: свежие сверху, вход не мутируется', () => {
    const [a, b, c] = buildTreeModel(fixture)[0]!.sessions;
    const shuffled = [c!, a!, b!];
    const sorted = sortSessions(shuffled);
    expect(sorted.map((session) => session.id)).toEqual([a!.id, b!.id, c!.id]);
    // чистота: массив-вход не переставлен
    expect(shuffled.map((session) => session.id)).toEqual([c!.id, a!.id, b!.id]);
  });

  it('строки в раскрытой папке идут по убыванию updated_at_ms, даже если снимок пришёл вперемешку', () => {
    // STORE не обязан сортировать: перекладываем session_ids папки в обратном порядке.
    const scrambled: WorkspaceSnapshot = structuredClone(fixture);
    scrambled.projects[0]!.session_ids = [...scrambled.projects[0]!.session_ids].reverse();
    const { tree } = mount(scrambled);
    tree.expand('/home/u/proj1');
    const rows = [...tree.element.querySelectorAll<HTMLElement>('[data-session-id]')];
    const times = rows.map(
      (row) => scrambled.sessions.find((session) => session.id === row.dataset['sessionId'])!
        .updated_at_ms,
    );
    expect(rows).toHaveLength(4);
    const sorted = [...times].sort((a, b) => b - a);
    expect(times).toEqual(sorted);
  });
});

describe('относительное время (§2 MVP, now injected — без часов)', () => {
  const now = new Date(2026, 11, 5, 12, 0, 0).getTime();

  it('«только что» — включая будущее (перевод часов не рождает мусор)', () => {
    expect(formatRelativeTime(now, now)).toBe('только что');
    expect(formatRelativeTime(now - 59_000, now)).toBe('только что');
    expect(formatRelativeTime(now + 30_000, now)).toBe('только что');
  });

  it('минуты, часы и дни — с округлением вниз', () => {
    expect(formatRelativeTime(now - 60_000, now)).toBe('1 мин назад');
    expect(formatRelativeTime(now - 5 * 60_000, now)).toBe('5 мин назад');
    expect(formatRelativeTime(now - 59 * 60_000, now)).toBe('59 мин назад');
    expect(formatRelativeTime(now - 60 * 60_000, now)).toBe('1 ч назад');
    expect(formatRelativeTime(now - 3 * 3_600_000, now)).toBe('3 ч назад');
    expect(formatRelativeTime(now - 24 * 3_600_000, now)).toBe('1 дн назад');
    expect(formatRelativeTime(now - 2 * 86_400_000, now)).toBe('2 дн назад');
  });

  it('старше недели — дата: без года в текущем году, с годом в чужом', () => {
    const old = new Date(2026, 10, 1, 9, 30).getTime();
    expect(formatRelativeTime(old, now)).toBe('01.11');
    const ancient = new Date(2024, 0, 15, 8, 0).getTime();
    expect(formatRelativeTime(ancient, now)).toBe('15.01.2024');
  });

  it('formatShortDate: ДД.ММ / ДД.ММ.ГГГГ в локальной зоне', () => {
    expect(formatShortDate(new Date(2026, 0, 9, 3, 0).getTime(), now)).toBe('09.01');
    expect(formatShortDate(new Date(2025, 10, 30, 23, 0).getTime(), now)).toBe('30.11.2025');
  });

  it('в строке сессии время — относительное или дата, не «HH:MM»', () => {
    const { tree } = mount(fixture);
    tree.expand('/home/u/proj1');
    const time = tree.rowFor(buildTreeModel(fixture)[0]!.sessions[0]!.id)!.querySelector<HTMLElement>(
      '.session__time',
    )!;
    // Часы теста не контролируем: подпись — либо относительная, либо дата.
    expect(time.textContent).toMatch(
      /^(только что|\d+ мин назад|\d+ ч назад|\d+ дн назад|\d{2}\.\d{2}(\.\d{4})?)$/,
    );
    expect(time.textContent).not.toMatch(/^\d{2}:\d{2}$/);
    // Точное время не потерялось: «5 мин назад» не отвечает, «когда именно».
    expect(time.title).toMatch(/^\d{2}\.\d{2}(\.\d{4})? \d{2}:\d{2}$/);
  });
});

describe('счётчик токенов и бейдж профиля (§2 MVP)', () => {
  it('formatTokens: компактно, null — прочерк, не слово', () => {
    expect(formatTokens(null)).toBe('—');
    expect(formatTokens({ input: 0, output: 0, total: 0, cached_input: null })).toBe('0 t');
    expect(formatTokens({ input: 300, output: 60, total: 360, cached_input: null })).toBe('360 t');
    expect(formatTokens({ input: 1400, output: 140, total: 1540, cached_input: null })).toBe('1.5k t');
    expect(formatTokens({ input: 0, output: 0, total: 10_000, cached_input: 512 })).toBe('10.0k t');
    expect(formatTokens({ input: 0, output: 0, total: 3_400_000, cached_input: null })).toBe('3.4M t');
  });

  it('токены доступны скринридеру: полное число в aria-label', () => {
    const { tree } = mount(fixture);
    const withTokens = buildTreeModel(fixture)
      .flatMap((node) => node.sessions)
      .find((session) => session.tokens !== null)!;
    tree.expand(withTokens.project_id);
    const node = tree.rowFor(withTokens.id)!.querySelector('.session__tokens')!;
    expect(node.getAttribute('aria-label')).toBe(`${withTokens.tokens!.total} токенов`);
    expect(node.getAttribute('aria-label')).not.toBe(node.textContent);
  });

  it('null-токены: прочерк «—» и подпись «нет данных», не слово', () => {
    const { tree } = mount(fixture);
    const without = buildTreeModel(fixture)
      .flatMap((node) => node.sessions)
      .find((session) => session.tokens === null)!;
    tree.expand(without.project_id);
    const node = tree.rowFor(without.id)!.querySelector('.session__tokens')!;
    expect(node.textContent).toBe('—');
    expect(node.getAttribute('aria-label')).toBe('нет данных о токенах');
  });

  it('meta.agent_name не пустой — в строке бейдж профиля на существующем классе', () => {
    const { tree } = mount(fixture);
    const withAgent = buildTreeModel(fixture)
      .flatMap((node) => node.sessions)
      .find((session) => (session.meta.agent_name ?? '').trim().length > 0)!;
    tree.expand(withAgent.project_id);
    const row = tree.rowFor(withAgent.id)!;
    const badge = row.querySelector<HTMLElement>('.badge--subagents');
    expect(badge).not.toBeNull();
    expect(badge!.textContent).toBe(withAgent.meta.agent_name);
    expect(badge!.title).toContain('профиль агента');
  });

  it('meta.agent_name обнулён — бейджа нет (факт §1: поле обнуляемое)', () => {
    const snapshot: WorkspaceSnapshot = structuredClone(fixture);
    const target = snapshot.sessions.find((session) => session.identity.kind === 'Root')!;
    target.meta = { ...target.meta, agent_name: null };
    const { tree } = mount(snapshot);
    tree.expand(target.project_id);
    expect(tree.rowFor(target.id)!.querySelector('.badge--subagents')).toBeNull();
  });
});

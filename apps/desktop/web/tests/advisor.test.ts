/**
 * Советчик подсказок (шаг 5e MVP §5e, `shell/advisor.ts`).
 *
 * Проверяется:
 *  * чистая `pickAdvice`: правило «контекст > 60%» (прокси-порог 60k от
 *    окна 100k — размер окна Vibe в снимок не отдаёт), правило «профили
 *    не установлены» (пустой `profiles_pack` или ошибка IPC), приоритет
 *    (одна подсказка за раз), троттлинг 10 минут, подавленные id;
 *  * DOM-контроллер: показ/скрытие, «не показывать снова» пишет
 *    localStorage и убирает подсказку навсегда, кнопка действия
 *    открывает Profiles, ошибка IPC тоже считается «пак не установлен».
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { Problem, Session, Tokens, WorkspaceSnapshot } from '../src/contracts';
import type { ProfilesListing, VsIpc } from '../src/ipc';
import {
  ADVICE_THROTTLE_MS,
  CONTEXT_PROXY_LIMIT,
  createAdvisor,
  formatAdviceTokens,
  pickAdvice,
  type AdvisorController,
  type AdvisorInput,
} from '../src/shell/advisor';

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

function makeTokens(total: number): Tokens {
  return { input: total, output: 0, total, cached_input: null };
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

function makeInput(partial: Partial<AdvisorInput> = {}): AdvisorInput {
  return {
    snapshot: null,
    sessionId: null,
    packInstalled: true,
    lastShownAt: null,
    ...partial,
  };
}

const NOW = 1_000_000;

// ---- чистая pickAdvice -----------------------------------------------------

describe('pickAdvice: правило «контекст > 60% окна» (прокси 60k)', () => {
  it('контекст активной сессии > 60k — подсказка ужать с оценкой экономии', () => {
    const snapshot = makeSnapshot([makeSession({ context: makeTokens(80_000) })]);
    const advice = pickAdvice(makeInput({ snapshot, sessionId: 's1' }), NOW);
    expect(advice).not.toBeNull();
    expect(advice?.id).toBe('context-high');
    // ≈40% занятого контекста — грубая оценка урезания (шаг 5 §5).
    expect(advice?.text).toContain('60%');
    expect(advice?.text).toContain('32k');
    expect(advice?.actionLabel).toBeNull();
  });

  it('граница: 60k ровно — не срабатывает, 60 001 — срабатывает', () => {
    const snapshot = makeSnapshot([makeSession({ context: makeTokens(CONTEXT_PROXY_LIMIT) })]);
    expect(pickAdvice(makeInput({ snapshot, sessionId: 's1' }), NOW)).toBeNull();
    const hotter = makeSnapshot([makeSession({ context: makeTokens(CONTEXT_PROXY_LIMIT + 1) })]);
    expect(pickAdvice(makeInput({ snapshot: hotter, sessionId: 's1' }), NOW)?.id).toBe('context-high');
  });

  it('нет активной сессии или контекст null — правило молчит (docs/08 §1)', () => {
    const snapshot = makeSnapshot([makeSession({ context: null })]);
    expect(pickAdvice(makeInput({ snapshot, sessionId: 's1' }), NOW)).toBeNull();
    expect(pickAdvice(makeInput({ snapshot, sessionId: null }), NOW)).toBeNull();
    // Сессии нет в снимке (закрыта) — тоже молчит.
    expect(pickAdvice(makeInput({ snapshot, sessionId: 'sX' }), NOW)).toBeNull();
  });
});

describe('pickAdvice: правило «профили не установлены»', () => {
  it('packInstalled false или null (ошибка IPC) — «Поставить профили»', () => {
    const noPack = pickAdvice(makeInput({ packInstalled: false }), NOW);
    expect(noPack?.id).toBe('pack-missing');
    expect(noPack?.actionLabel).toBe('Открыть Profiles');
    // Ошибка IPC тоже считается «не установлен» (§5e).
    expect(pickAdvice(makeInput({ packInstalled: null }), NOW)?.id).toBe('pack-missing');
  });

  it('контекст важнее: обе беды — показывается только одна (контекст)', () => {
    const snapshot = makeSnapshot([makeSession({ context: makeTokens(70_000) })]);
    const advice = pickAdvice(
      makeInput({ snapshot, sessionId: 's1', packInstalled: false }),
      NOW,
    );
    expect(advice?.id).toBe('context-high');
  });
});

describe('pickAdvice: троттлинг и подавление', () => {
  it('подсказка не чаще раза в 10 минут', () => {
    expect(ADVICE_THROTTLE_MS).toBe(10 * 60_000);
    const input = makeInput({ packInstalled: false, lastShownAt: NOW - 5 * 60_000 });
    expect(pickAdvice(input, NOW)).toBeNull();
    const later = makeInput({ packInstalled: false, lastShownAt: NOW - 5 * 60_000 });
    expect(pickAdvice(later, NOW + 6 * 60_000)?.id).toBe('pack-missing');
  });

  it('подавленный id больше не возвращается; остаётся другой правило', () => {
    const snapshot = makeSnapshot([makeSession({ context: makeTokens(70_000) })]);
    const input = makeInput({ snapshot, sessionId: 's1', packInstalled: false });
    const suppressedContext = new Set(['context-high'] as const);
    expect(pickAdvice(input, NOW, suppressedContext)?.id).toBe('pack-missing');
    const suppressedBoth = new Set(['context-high', 'pack-missing'] as const);
    expect(pickAdvice(input, NOW, suppressedBoth)).toBeNull();
  });
});

describe('formatAdviceTokens', () => {
  it('компактные числа для текста подсказки', () => {
    expect(formatAdviceTokens(950)).toBe('950');
    expect(formatAdviceTokens(2_500)).toBe('2.5k');
    // Хвостовой `.0` срезается: «32k», а не «32.0k».
    expect(formatAdviceTokens(32_000)).toBe('32k');
    expect(formatAdviceTokens(1_500_000)).toBe('1.5M');
  });
});

// ---- DOM-контроллер --------------------------------------------------------

/** Порт-заглушка: profilesPack с управляемым результатом. */
function fakePort(listing: ProfilesListing | 'error'): { ipc: VsIpc; problems: Problem[] } {
  const problems: Problem[] = [];
  const ipc = {
    profilesPack: (): Promise<ProfilesListing> =>
      listing === 'error'
        ? Promise.reject({ code: 'Internal', message: 'упал', retryable: false, detail: null } satisfies Problem)
        : Promise.resolve(listing),
  } as unknown as VsIpc;
  return { ipc, problems };
}

function listing(packs: number, backups: number): ProfilesListing {
  return {
    packs: Array.from({ length: packs }, (_, index) => ({
      name: `pack-${index}`,
      about: 'тест',
      agents: [],
      prompts: [],
      snippet: '',
    })),
    backups: Array.from({ length: backups }, () => ({
      ts: '1',
      pack: 'default',
      created_at_ms: 0,
      files: [],
    })),
  };
}

describe('createAdvisor (DOM)', () => {
  let openedProfiles: number;
  let nowMs: number;

  beforeEach(() => {
    document.body.replaceChildren();
    window.localStorage.clear();
    openedProfiles = 0;
    nowMs = 1_000_000;
  });

  const mount = (packsState: ProfilesListing | 'error', state: () => { snapshot: WorkspaceSnapshot | null; sessionId: string | null }): AdvisorController =>
    createAdvisor({
      port: fakePort(packsState).ipc,
      state,
      onOpenProfiles: () => {
        openedProfiles += 1;
      },
      now: () => nowMs,
    });

  /** Дренаж микрозадач (порт и ensurePackState асинхронные). */
  async function settle(): Promise<void> {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  }

  it('пак не установлен — плашка с текстом и кнопкой «Открыть Profiles»', async () => {
    const advisor = mount(listing(1, 0), () => ({ snapshot: null, sessionId: null }));
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(false);
    expect(advisor.element.textContent).toContain('Профили экономии не установлены');
    (advisor.element.querySelector('[data-testid="advisor-action"]') as HTMLButtonElement).click();
    expect(openedProfiles).toBe(1);
    expect(advisor.element.hidden).toBe(true);
    advisor.dispose();
  });

  it('бэкапы установок есть — пак считается установленным, плашки нет', async () => {
    const advisor = mount(listing(1, 2), () => ({ snapshot: null, sessionId: null }));
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(true);
    advisor.dispose();
  });

  it('ошибка profilesPack — тоже «не установлен», причина уходит в onProblem', async () => {
    const { ipc } = fakePort('error');
    const problems: Problem[] = [];
    const advisor = createAdvisor({
      port: ipc,
      state: () => ({ snapshot: null, sessionId: null }),
      onOpenProfiles: () => {},
      onProblem: (problem) => problems.push(problem),
      now: () => nowMs,
    });
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(false);
    expect(advisor.element.textContent).toContain('Профили экономии не установлены');
    expect(problems.map((problem) => problem.code)).toEqual(['Internal']);
    advisor.dispose();
  });

  it('«Не показывать снова» пишет localStorage и прячет навсегда', async () => {
    const advisor = mount(listing(1, 0), () => ({ snapshot: null, sessionId: null }));
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(false);
    (advisor.element.querySelector('[data-testid="advisor-never"]') as HTMLButtonElement).click();
    expect(advisor.element.hidden).toBe(true);
    expect(JSON.parse(window.localStorage.getItem('vs-advisor-suppressed') ?? '[]')).toEqual([
      'pack-missing',
    ]);
    // Через 10+ минут подсказка не возвращается: id подавлен.
    nowMs += ADVICE_THROTTLE_MS + 1;
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(true);
    advisor.dispose();
  });

  it('× прячет до окна троттлинга (без подавления id)', async () => {
    const advisor = mount(listing(1, 0), () => ({ snapshot: null, sessionId: null }));
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    (advisor.element.querySelector('[data-testid="advisor-close"]') as HTMLButtonElement).click();
    expect(advisor.element.hidden).toBe(true);
    // Окно троттлинга прошло — та же беда напоминает о себе снова.
    nowMs += ADVICE_THROTTLE_MS + 1;
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(false);
    advisor.dispose();
  });

  it('контекст активной сессии > 60k — подсказка про урезание (прокси-порог)', async () => {
    const snapshot = makeSnapshot([makeSession({ context: makeTokens(90_000) })]);
    // Пак установлен — работает только контекстное правило.
    const advisor = mount(listing(1, 1), () => ({ snapshot, sessionId: 's1' }));
    document.body.appendChild(advisor.element);
    advisor.refresh();
    await settle();
    expect(advisor.element.hidden).toBe(false);
    expect(advisor.element.textContent).toContain('ужать сессию');
    advisor.dispose();
  });

  it('refresh дёшев: внутри минуты повторные вызовы не дёргают порт', async () => {
    const { ipc } = fakePort(listing(1, 0));
    let calls = 0;
    const port: VsIpc = {
      ...ipc,
      profilesPack: (): Promise<ProfilesListing> => {
        calls += 1;
        return ipc.profilesPack();
      },
    } as unknown as VsIpc;
    const advisor = createAdvisor({
      port,
      state: () => ({ snapshot: null, sessionId: null }),
      onOpenProfiles: () => {},
      now: () => nowMs,
    });
    advisor.refresh();
    advisor.refresh();
    advisor.refresh();
    await settle();
    expect(calls).toBe(1);
    nowMs += 61_000;
    advisor.refresh();
    await settle();
    expect(calls).toBe(2);
    advisor.dispose();
  });

  it('dispose убирает плашку из DOM', () => {
    const advisor = mount(listing(1, 0), () => ({ snapshot: null, sessionId: null }));
    document.body.appendChild(advisor.element);
    advisor.dispose();
    expect(document.body.contains(advisor.element)).toBe(false);
  });
});

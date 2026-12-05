/**
 * Пустые и ошибочные состояния (шаг 6 плана MVP §6).
 *
 * Проверяется:
 *  * чистая `pickEmptyState`: все пять правил плана (нет `~/.vibe`, нет
 *    бинаря, демон Down/Unresponsive, конфликт лиза, снимок без сессий),
 *    фиксированные приоритеты (а > б > в > г > д), `null` на здоровом
 *    состоянии (баннер скрыт — не мигает в обычном режиме);
 *  * баннер в каркасе: `role="alert"` с текстом (доступность — не только
 *    цвет), скрыт на здоровом mock, показывается при «сломанном» окружении
 *    (mock `capabilities` подменяется параметром), кнопка «Повторить»
 *    перепроверяет окружение, «Сессий нет» не мешает плейсхолдеру §2.
 */

import { describe, expect, it } from 'vitest';

import type { Health, Problem, Session, WorkspaceSnapshot } from '../src/contracts';
import type { Capabilities } from '../src/ipc';
import { pickEmptyState } from '../src/shell/emptystate';
import { startApp } from '../src/shell/app';
import { createMockIpc } from '../src/mock/ipc-mock';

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

const READY_HEALTH: Health = {
  daemon: { Ready: { pid: 4242, panes: 1 } },
  rpc: { Ready: { server_version: '3.2.0' } },
  warnings: [],
};

function makeSnapshot(sessions: Session[], health: Health = READY_HEALTH): WorkspaceSnapshot {
  return {
    contract_version: 1,
    generated_at_ms: 0,
    projects:
      sessions.length > 0
        ? [
            {
              id: 'p1',
              path: '/tmp/proj',
              name: 'proj',
              pinned: true,
              session_ids: sessions.map((s) => s.id),
              blocked_count: 0,
              running_count: 0,
            },
          ]
        : [],
    sessions,
    subagents: [],
    tabs: [],
    layouts: [],
    health,
  };
}

function makeCapabilities(partial: Partial<Capabilities> = {}): Capabilities {
  return {
    can_open_session: true,
    can_split: true,
    can_interrupt_subagent: false,
    can_use_rpc: false,
    reason: null,
    vibe_home_exists: true,
    vibe_bin: '/home/u/.local/bin/vibe',
    ...partial,
  };
}

function makeProblem(partial: Partial<Problem> = {}): Problem {
  return {
    code: 'LeaseConflict',
    message: 'сессия занята другим процессом',
    retryable: true,
    detail: null,
    ...partial,
  };
}

// ---- чистая функция: правила -----------------------------------------------

describe('pickEmptyState (§6)', () => {
  it('здоровое окружение → null: баннер скрыт, не мигает', () => {
    expect(
      pickEmptyState({
        snapshot: makeSnapshot([makeSession()]),
        health: READY_HEALTH,
        capabilities: makeCapabilities(),
        problem: null,
      }),
    ).toBeNull();
  });

  it('(а) нет ~/.vibe → «установи Vibe CLI» с повтором', () => {
    const state = pickEmptyState({
      snapshot: null,
      health: null,
      capabilities: makeCapabilities({ vibe_home_exists: false }),
      problem: null,
    });
    expect(state?.kind).toBe('no-vibe-home');
    expect(state?.title).toContain('~/.vibe');
    expect(state?.hint).toContain('Vibe CLI');
    expect(state?.action).toBe('retry');
  });

  it('(б) vibe_bin == null → «не найден в PATH»', () => {
    const state = pickEmptyState({
      snapshot: makeSnapshot([makeSession()]),
      health: READY_HEALTH,
      capabilities: makeCapabilities({ vibe_bin: null }),
      problem: null,
    });
    expect(state?.kind).toBe('no-vibe-bin');
    expect(state?.title).toContain('vibe не найден');
    expect(state?.action).toBe('retry');
  });

  it('(в) демон Down → причина из warnings; Unresponsive — своя причина', () => {
    const down: Health = { daemon: 'Down', rpc: 'Disabled', warnings: ['vsd.sock: нет ответа'] };
    const state = pickEmptyState({
      snapshot: makeSnapshot([makeSession()]),
      health: down,
      capabilities: makeCapabilities(),
      problem: null,
    });
    expect(state?.kind).toBe('daemon-down');
    expect(state?.title).toContain('vsd.sock: нет ответа');
    expect(state?.title).toContain('перезапусти приложение');

    const unresponsive: Health = { daemon: 'Unresponsive', rpc: 'Disabled', warnings: [] };
    const state2 = pickEmptyState({ snapshot: null, health: unresponsive, capabilities: null, problem: null });
    expect(state2?.kind).toBe('daemon-down');
    expect(state2?.title).toContain('не отвечает');
  });

  it('(в) Starting и Ready — не ошибка: баннера нет', () => {
    const starting: Health = { daemon: 'Starting', rpc: 'Disabled', warnings: [] };
    expect(
      pickEmptyState({ snapshot: null, health: starting, capabilities: null, problem: null }),
    ).toBeNull();
    expect(
      pickEmptyState({ snapshot: null, health: READY_HEALTH, capabilities: null, problem: null }),
    ).toBeNull();
  });

  it('(г) LeaseConflict/RpcConflict → «сессия занята другим процессом»', () => {
    for (const code of ['LeaseConflict', 'RpcConflict'] as const) {
      const state = pickEmptyState({
        snapshot: makeSnapshot([makeSession()]),
        health: READY_HEALTH,
        capabilities: makeCapabilities(),
        problem: makeProblem({ code }),
      });
      expect(state?.kind).toBe('lease-conflict');
      expect(state?.title).toContain('Сессия занята другим процессом');
    }
    // Чужие коды баннером лиза не становятся (панель могла просто упасть).
    const other = pickEmptyState({
      snapshot: makeSnapshot([makeSession()]),
      health: READY_HEALTH,
      capabilities: makeCapabilities(),
      problem: makeProblem({ code: 'PaneNotFound' }),
    });
    expect(other).toBeNull();
  });

  it('(д) снимок без сессий → «Mod+T новая сессия»', () => {
    const state = pickEmptyState({
      snapshot: makeSnapshot([]),
      health: READY_HEALTH,
      capabilities: makeCapabilities(),
      problem: null,
    });
    expect(state?.kind).toBe('no-sessions');
    expect(state?.title).toContain('Mod+T');
    expect(state?.action).toBe('new-session');
  });

  it('приоритеты плана §6: а > б > в > г > д', () => {
    const brokenEnv = makeCapabilities({ vibe_home_exists: false, vibe_bin: null });
    const down: Health = { daemon: 'Down', rpc: 'Disabled', warnings: [] };
    const empty = makeSnapshot([]);
    const conflict = makeProblem({ code: 'RpcConflict' });

    expect(pickEmptyState({ snapshot: empty, health: down, capabilities: brokenEnv, problem: conflict })?.kind)
      .toBe('no-vibe-home');
    expect(
      pickEmptyState({ snapshot: empty, health: down, capabilities: makeCapabilities({ vibe_bin: null }), problem: conflict })?.kind,
    ).toBe('no-vibe-bin');
    expect(
      pickEmptyState({ snapshot: empty, health: down, capabilities: makeCapabilities(), problem: conflict })?.kind,
    ).toBe('daemon-down');
    expect(
      pickEmptyState({ snapshot: empty, health: READY_HEALTH, capabilities: makeCapabilities(), problem: conflict })?.kind,
    ).toBe('lease-conflict');
    // Проблемы нет — доходим до последнего правила.
    expect(
      pickEmptyState({ snapshot: empty, health: READY_HEALTH, capabilities: makeCapabilities(), problem: null })?.kind,
    ).toBe('no-sessions');
  });

  it('без capabilities правила окружения не срабатывают (баннер не угадывает)', () => {
    const state = pickEmptyState({
      snapshot: makeSnapshot([makeSession()]),
      health: READY_HEALTH,
      capabilities: null,
      problem: null,
    });
    expect(state).toBeNull();
  });

  it('health не пришёл — демон читается из снимка', () => {
    const down: Health = { daemon: 'Down', rpc: 'Disabled', warnings: [] };
    const state = pickEmptyState({
      snapshot: makeSnapshot([makeSession()], down),
      health: null,
      capabilities: makeCapabilities(),
      problem: null,
    });
    expect(state?.kind).toBe('daemon-down');
  });
});

// ---- баннер в каркасе -------------------------------------------------------

describe('баннер пустых состояний в каркасе (mock)', () => {
  it('здоровый mock: баннер скрыт — не мигает при обычном состоянии', async () => {
    document.body.replaceChildren();
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    const app = await startApp(root, createMockIpc());
    const banner = root.querySelector('[data-testid="empty-banner"]') as HTMLElement | null;
    expect(banner).not.toBeNull();
    expect(banner?.getAttribute('role')).toBe('alert');
    expect(banner?.hidden).toBe(true);
    app.dispose();
  });

  it('нет ~/.vibe: role=alert с текстом-подсказкой и кнопкой «Повторить»', async () => {
    document.body.replaceChildren();
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    const app = await startApp(
      root,
      createMockIpc({ capabilities: makeCapabilities({ vibe_home_exists: false }) }),
    );
    const banner = root.querySelector('[data-testid="empty-banner"]') as HTMLElement | null;
    expect(banner?.hidden).toBe(false);
    expect(banner?.textContent).toContain('~/.vibe');
    expect(banner?.textContent).toContain('Vibe CLI');
    const button = banner?.querySelector('button');
    expect(button?.textContent).toBe('Повторить');
    // «Повторить» перепроверяет окружение и не роняет каркас.
    button?.dispatchEvent(new MouseEvent('click', { bubbles: true }));
    expect(banner?.hidden).toBe(false);
    app.dispose();
  });

  it('снимок без сессий: баннер «Сессий нет» не прячет плейсхолдер §2', async () => {
    document.body.replaceChildren();
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    const app = await startApp(root, createMockIpc({ snapshot: makeSnapshot([]) }));
    const banner = root.querySelector('[data-testid="empty-banner"]') as HTMLElement | null;
    expect(banner?.hidden).toBe(false);
    expect(banner?.dataset['kind']).toBe('no-sessions');
    expect(banner?.textContent).toContain('Mod+T');
    // Плейсхолдер «выберите сессию» остаётся на месте (пустое состояние §2).
    expect(root.querySelector('.workspace__placeholder')).not.toBeNull();
    app.dispose();
  });
});

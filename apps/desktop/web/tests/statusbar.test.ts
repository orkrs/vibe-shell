/**
 * Статусбар (план MVP §3, T35): сегменты активной сессии в нижней строке.
 *
 * Проверяется:
 *  * чистая сборка `buildStatusSegments`: полные данные, null-поля контракта
 *    (`tokens`/`context`/`active_model` часто null — docs/08 §1), «нет активной
 *    сессии», «нет снимка», состояния демона и лиза;
 *  * обязательное свойство плана §3: в `value` никогда нет `NaN`/`undefined`;
 *  * интеграция: футер живёт на `vs://board` — открыли сессию, пришёл
 *    обновлённый снимок с новой моделью/токенами, закрыли панель → «—».
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { Session, WorkspaceSnapshot } from '../src/contracts';
import type { VsEvent } from '../src/ipc';
import type { TerminalFactory, TerminalFactoryHandle, TerminalFactoryOptions } from '../src/shell/app';
import { startApp, type AppHandle } from '../src/shell/app';
import { createMockIpc } from '../src/mock/ipc-mock';
import { buildStatusSegments, renderStatusbar } from '../src/shell/statusbar';
import type { TerminalLike } from '../src/terminal';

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

function makeSnapshot(partial: { sessions?: Session[]; generated_at_ms?: number } = {}): WorkspaceSnapshot {
  const sessions = partial.sessions ?? [makeSession()];
  return {
    contract_version: 1,
    generated_at_ms: partial.generated_at_ms ?? 0,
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

const byKey = (segments: ReturnType<typeof buildStatusSegments>, key: string) =>
  segments.find((segment) => segment.key === key)!;

// ---- чистая функция ---------------------------------------------------------

describe('buildStatusSegments (чистая сборка)', () => {
  it('полные данные активной сессии: все пять сегментов со значениями', () => {
    const session = makeSession({
      meta: {
        cwd: '/tmp/proj',
        origin_cwd: null,
        active_model: 'mistral-large-2411',
        agent_name: null,
        approval_policy: null,
        reasoning_effort: null,
      },
      tokens: { input: 1200, output: 300, total: 1500, cached_input: null },
      context: { input: 1000, output: 0, total: 1000, cached_input: 40 },
    });
    const segments = buildStatusSegments({ snapshot: makeSnapshot({ sessions: [session] }), sessionId: 's1' });

    expect(segments.map((segment) => segment.key)).toEqual(['model', 'context', 'tokens', 'daemon', 'lease']);
    expect(byKey(segments, 'model')).toMatchObject({ value: 'mistral-large-2411', tone: 'default' });
    expect(byKey(segments, 'context')).toMatchObject({ value: '1 000', tone: 'default' });
    expect(byKey(segments, 'tokens')).toMatchObject({ value: '1 500', tone: 'default' });
    expect(byKey(segments, 'daemon')).toMatchObject({ value: 'готов · pid 4242', tone: 'ok' });
    expect(byKey(segments, 'lease')).toMatchObject({ value: 'свободен', tone: 'ok' });
  });

  it('null-поля (docs/08 §1): fallback «н/д», без NaN/undefined', () => {
    const segments = buildStatusSegments({ snapshot: makeSnapshot(), sessionId: 's1' });

    for (const key of ['model', 'context', 'tokens'] as const) {
      expect(byKey(segments, key)).toMatchObject({ value: 'н/д', tone: 'muted' });
    }
    for (const segment of segments) {
      expect(segment.value.length).toBeGreaterThan(0);
      expect(segment.value).not.toMatch(/NaN|undefined/);
    }
  });

  it('нет активной сессии: сегменты сессии — «—», демон и лиз живы', () => {
    const segments = buildStatusSegments({ snapshot: makeSnapshot(), sessionId: null });

    expect(byKey(segments, 'model').value).toBe('—');
    expect(byKey(segments, 'context').value).toBe('—');
    expect(byKey(segments, 'tokens').value).toBe('—');
    expect(byKey(segments, 'daemon')).toMatchObject({ value: 'готов · pid 4242', tone: 'ok' });
    expect(byKey(segments, 'lease').value).toBe('свободен');
  });

  it('снимка нет: все сегменты «н/д»', () => {
    const segments = buildStatusSegments({ snapshot: null, sessionId: null });

    expect(segments.map((segment) => segment.value)).toEqual(['н/д', 'н/д', 'н/д', 'н/д', 'свободен']);
    expect(byKey(segments, 'lease').tone).toBe('ok');
  });

  it('демон: Down/Unresponsive — danger, Starting — warn (текст не только цветом)', () => {
    const base = makeSnapshot();
    const down = buildStatusSegments({ snapshot: base, sessionId: null, health: { ...base.health, daemon: 'Down' } });
    const stuck = buildStatusSegments({
      snapshot: base,
      sessionId: null,
      health: { ...base.health, daemon: 'Unresponsive' },
    });
    const starting = buildStatusSegments({
      snapshot: base,
      sessionId: null,
      health: { ...base.health, daemon: 'Starting' },
    });

    expect(byKey(down, 'daemon')).toMatchObject({ value: 'не запущен', tone: 'danger' });
    expect(byKey(stuck, 'daemon')).toMatchObject({ value: 'не отвечает', tone: 'danger' });
    expect(byKey(starting, 'daemon')).toMatchObject({ value: 'запускается', tone: 'warn' });
  });

  it('конфликт лиза: сегмент лиза красный и читается текстом', () => {
    const segments = buildStatusSegments({ snapshot: makeSnapshot(), sessionId: 's1', leaseConflict: true });

    expect(byKey(segments, 'lease')).toMatchObject({ value: 'конфликт', tone: 'danger' });
  });

  it('свежее здоровье из vs://health перебивает снимок', () => {
    const snapshot = makeSnapshot();
    const segments = buildStatusSegments({
      snapshot,
      sessionId: null,
      health: { daemon: 'Down', rpc: 'Disabled', warnings: [] },
    });

    expect(byKey(segments, 'daemon')).toMatchObject({ value: 'не запущен', tone: 'danger' });
  });
});

// ---- интеграция: футер обновляется на board-событии ------------------------

/** Минимальный xterm — как в tests/app.hotkeys.test.ts (canvas не нужен). */
class FakeTerminal implements TerminalLike {
  readonly modes = { bracketedPasteMode: false };
  cols = 80;
  rows = 24;
  fits = 0;

  write(): void {
    void 0;
  }

  focus(): void {
    void 0;
  }

  dispose(): void {
    void 0;
  }

  onData(): { dispose(): void } {
    return { dispose: () => undefined };
  }

  resize(cols: number, rows: number): void {
    this.cols = cols;
    this.rows = rows;
  }
}

function fakeFactory(): TerminalFactory {
  return (_host: HTMLElement, _options: TerminalFactoryOptions): TerminalFactoryHandle => {
    const terminal = new FakeTerminal();
    return {
      terminal,
      fit: () => {
        terminal.fits += 1;
        terminal.resize(120, 40);
        return { rows: 40, cols: 120 };
      },
      size: () => ({ rows: 40, cols: 120 }),
      dispose: () => terminal.dispose(),
    };
  };
}

describe('статусбар в каркасе (board-событие)', () => {
  beforeEach(() => {
    document.body.replaceChildren();
  });

  it('обновляется на vs://board и гаснет на «—» при закрытии панели', async () => {
    const withModel = (model: string, total: number): Session =>
      makeSession({
        meta: {
          cwd: '/tmp/proj',
          origin_cwd: null,
          active_model: model,
          agent_name: null,
          approval_policy: null,
          reasoning_effort: null,
        },
        tokens: { input: total, output: 0, total, cached_input: null },
        context: { input: total, output: 0, total, cached_input: null },
      });
    const snapA = makeSnapshot({ sessions: [withModel('mistral-large-2411', 1500)], generated_at_ms: 1_000 });
    const snapB = makeSnapshot({ sessions: [withModel('mistral-medium-2507', 360)], generated_at_ms: 2_000 });

    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    // Обёртка над mock: перехватываем подписку, чтобы позже прислать свой board.
    const underlying = createMockIpc({ snapshot: snapA });
    const listeners: Array<(event: VsEvent) => void> = [];
    const ipc = {
      ...underlying,
      subscribe: async (handler: (event: VsEvent) => void): Promise<() => void> => {
        listeners.push(handler);
        return underlying.subscribe(handler);
      },
    };

    const app = await startApp(root, ipc, { createTerminal: fakeFactory() });
    const seg = (key: string): string => root.querySelector(`[data-seg="${key}"]`)?.textContent ?? '';

    // До открытия панели сегменты сессии — «—», демон уже известен.
    expect(seg('model')).toContain('—');
    expect(seg('daemon')).toContain('готов · pid 4242');

    // Открыли сессию из снимка A → сегменты показывают её данные.
    await app.openSession(snapA.sessions[0]!);
    expect(seg('model')).toContain('mistral-large-2411');
    expect(seg('context')).toContain('1 500');
    expect(seg('tokens')).toContain('1 500');
    expect(seg('lease')).toContain('свободен');

    // Пришёл board-снимок с новыми моделью/токенами → футер пересобрался.
    for (const listener of listeners) listener({ type: 'board', snapshot: snapB });
    expect(seg('model')).toContain('mistral-medium-2507');
    expect(seg('tokens')).toContain('360');

    // Ctrl+W закрыл последнюю панель → сегменты сессии «—», лиз снова свободен.
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'w', ctrlKey: true, cancelable: true }));
    expect(seg('model')).toContain('—');
    expect(seg('context')).toContain('—');
    expect(seg('tokens')).toContain('—');
    expect(seg('daemon')).toContain('готов · pid 4242');

    app.dispose();
  });

  it('конфликт лиза из vs://problem красит сегмент, открытие другой сессии снимает', async () => {
    const snap = makeSnapshot({
      sessions: [makeSession({ id: 'busy' }), makeSession({ id: 'free' })],
    });
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);

    const underlying = createMockIpc({ snapshot: snap });
    const listeners: Array<(event: VsEvent) => void> = [];
    const ipc = {
      ...underlying,
      subscribe: async (handler: (event: VsEvent) => void): Promise<() => void> => {
        listeners.push(handler);
        return underlying.subscribe(handler);
      },
    };
    const app = await startApp(root, ipc, { createTerminal: fakeFactory() });
    const lease = (): HTMLElement | null => root.querySelector('[data-seg="lease"]');

    expect(lease()?.textContent).toContain('свободен');

    // Демон отказал в лизе (реальный путь: open_session → LeaseConflict).
    for (const listener of listeners) {
      listener({
        type: 'problem',
        problem: { code: 'LeaseConflict', message: 'сессия открыта в другом процессе', retryable: true, detail: null },
      });
    }
    expect(lease()?.textContent).toContain('конфликт');
    expect(lease()?.className).toContain('statusbar__seg--danger');

    // Успешное открытие снимает флаг — сегмент снова зелёный.
    await app.openSession(snap.sessions[1]!);
    expect(lease()?.textContent).toContain('свободен');
    expect(lease()?.className).not.toContain('statusbar__seg--danger');

    app.dispose();
  });

  it('aria-live=polite только у демона и лиза (сегменты токенов молчат)', async () => {
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);
    const app: AppHandle = await startApp(root, createMockIpc({ snapshot: makeSnapshot() }));

    const live = [...root.querySelectorAll<HTMLElement>('.statusbar__seg')];
    expect(live.filter((node) => node.getAttribute('aria-live') === 'polite').map((node) => node.dataset['seg'])).toEqual(['daemon', 'lease']);
    // role=status — семантика live-сообщения о состоянии (подразумевает polite).
    expect(live.filter((node) => node.getAttribute('role') === 'status').map((node) => node.dataset['seg'])).toEqual(['daemon', 'lease']);

    app.dispose();
  });
});

describe('renderStatusbar (a11y: переиспользование узлов live-областей)', () => {
  beforeEach(() => {
    document.body.replaceChildren();
  });

  it('повторный рендер без изменений переиспользует узлы — live-области не трещат', () => {
    const container = document.createElement('span');
    const segments = buildStatusSegments({ snapshot: null, sessionId: null, health: null });
    renderStatusbar(container, segments);
    const before = [...container.children] as HTMLElement[];
    expect(before).toHaveLength(5);

    // Тот же набор ещё раз: каждый vs://board не должен пересоздавать узлы —
    // скринридеры объявляют любую мутацию внутри aria-live, даже с тем же текстом.
    renderStatusbar(container, buildStatusSegments({ snapshot: null, sessionId: null, health: null }));
    const after = [...container.children] as HTMLElement[];
    expect(after).toHaveLength(5);
    expect(after.every((node, index) => node === before[index])).toBe(true);
  });

  it('изменение значения переписывает текст в том же узле, тон меняет класс', () => {
    const container = document.createElement('span');
    renderStatusbar(
      container,
      buildStatusSegments({ snapshot: null, sessionId: null, health: { daemon: 'Down', rpc: 'Disabled', warnings: [] } }),
    );
    const daemonNode = container.querySelector<HTMLElement>('[data-seg="daemon"]');
    expect(daemonNode?.querySelector('.statusbar__value')?.textContent).toBe('не запущен');
    expect(daemonNode?.className).toContain('statusbar__seg--danger');

    // Демон поднялся: тот же узел, новый текст и тон.
    renderStatusbar(
      container,
      buildStatusSegments({
        snapshot: null,
        sessionId: null,
        health: { daemon: { Ready: { pid: 4242, panes: 1 } }, rpc: 'Disabled', warnings: [] },
      }),
    );
    const daemonAgain = container.querySelector<HTMLElement>('[data-seg="daemon"]');
    expect(daemonAgain).toBe(daemonNode);
    expect(daemonAgain?.className).not.toContain('statusbar__seg--danger');
    expect(daemonAgain?.className).toContain('statusbar__seg--ok');
    expect(daemonAgain?.querySelector('.statusbar__value')?.textContent).toBe('готов · pid 4242');
  });
});

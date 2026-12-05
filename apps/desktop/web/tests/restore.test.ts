/**
 * Шаг 2 MVP, docs/14 §2 «Восстановление»: открытые вкладки монтируются заново
 * после перезапуска приложения.
 *
 * Два уровня:
 *  * чистый `planRestore` (restore.ts): пустой снимок → [], порядок как в
 *    `tabs`, дубли сессии не дают вторую панель, субагенты и не-`Terminal`
 *    виды не монтируются, без `tabs` — пустой план (фолбэк autoOpen);
 *  * интеграция `startApp` на mock-IPC с фейковым терминалом (как
 *    tests/pane.test.ts): снимок с вкладками монтирует панели в порядке
 *    вкладок, последняя становится активной; фикстура 110 сессий — тот же
 *    путь, что у `npm run dev:mock`.
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type {
  IdentityKind,
  Session,
  Tab,
  TabKind,
  WorkspaceSnapshot,
} from '../src/contracts';
import { planRestore } from '../src/shell/restore';
import { startApp, type AppHandle, type TerminalFactoryHandle } from '../src/shell/app';
import { createMockIpc, type MockIpc } from '../src/mock/ipc-mock';
import type { TerminalLike } from '../src/terminal';
import fixtureJson from './fixtures/snapshot-110.json';

// ---- сборка минимальных снимков -------------------------------------------

/** Сессия-карточка: только поля, от которых зависит план восстановления. */
function makeSession(id: string, kind: IdentityKind): Session {
  const root = kind === 'Root' ? id : 'root-1';
  return {
    id,
    project_id: '/home/u/proj',
    identity: {
      kind,
      session_id: id,
      root_session_id: root,
      parent_session_id: kind === 'Root' ? null : root,
      depth: kind === 'Root' ? 0 : 1,
    },
    title: null,
    display_name: id,
    preview: '',
    status: { status: 'Idle', source: 'FileSummary', at_ms: 0 },
    tokens: null,
    context: null,
    meta: {
      cwd: '/home/u/proj',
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
  };
}

/** Вкладка с дефолтами теста (терминал, неклозейбл). */
function makeTab(id: number, sessionId: string, kind: TabKind = 'Terminal'): Tab {
  return { id, session_id: sessionId, kind, title: 'Терминал', closeable: false };
}

/** Снимок только с сессиями и вкладками (остальное плану не нужно). */
function makeSnapshot(sessions: Session[], tabs: Tab[]): WorkspaceSnapshot {
  return {
    contract_version: 1,
    generated_at_ms: 0,
    projects: [
      {
        id: '/home/u/proj',
        path: '/home/u/proj',
        name: 'proj',
        pinned: false,
        session_ids: sessions.filter((session) => session.identity.kind === 'Root').map((s) => s.id),
        blocked_count: 0,
        running_count: 0,
      },
    ],
    sessions,
    subagents: [],
    tabs,
    layouts: [],
    health: { daemon: 'Down', rpc: 'Disabled', warnings: [] },
  };
}

// ---- planRestore: чистая функция ------------------------------------------

describe('planRestore (план восстановления вкладок)', () => {
  it('пустой снимок → пустой план', () => {
    expect(planRestore(makeSnapshot([], []))).toEqual([]);
  });

  it('без tabs → пустой план (фолбэк autoOpen у вызывающего)', () => {
    const snapshot = makeSnapshot([makeSession('root-1', 'Root')], []);
    expect(planRestore(snapshot)).toEqual([]);
  });

  it('порядок как в tabs; активна последняя панель; order сквозной', () => {
    const snapshot = makeSnapshot(
      [makeSession('root-1', 'Root'), makeSession('root-2', 'Root')],
      [makeTab(0, 'root-2'), makeTab(1, 'root-1')],
    );
    expect(planRestore(snapshot)).toEqual([
      { sessionId: 'root-2', order: 0, active: false },
      { sessionId: 'root-1', order: 1, active: true },
    ]);
  });

  it('дубли сессии (Terminal + Subagents одной сессии) дают одну панель', () => {
    const snapshot = makeSnapshot(
      [makeSession('root-1', 'Root')],
      [makeTab(0, 'root-1', 'Subagents'), makeTab(1, 'root-1')],
    );
    expect(planRestore(snapshot)).toEqual([{ sessionId: 'root-1', order: 0, active: true }]);
  });

  it('субагенты не монтируются (SP-3: их резюмировать нельзя)', () => {
    const snapshot = makeSnapshot(
      [makeSession('root-1', 'Root'), makeSession('child-1', 'Subagent')],
      [makeTab(0, 'root-1'), makeTab(1, 'child-1')],
    );
    expect(planRestore(snapshot)).toEqual([{ sessionId: 'root-1', order: 0, active: true }]);
  });

  it('вкладка неизвестной сессии пропускается, порядок сохраняется', () => {
    const snapshot = makeSnapshot(
      [makeSession('root-1', 'Root'), makeSession('root-2', 'Root')],
      [makeTab(0, 'gone-session'), makeTab(1, 'root-1'), makeTab(2, 'root-2')],
    );
    const plan = planRestore(snapshot);
    expect(plan).toEqual([
      { sessionId: 'root-1', order: 0, active: false },
      { sessionId: 'root-2', order: 1, active: true },
    ]);
  });

  it('не-Terminal виды вкладок панелью не становятся (v0.1)', () => {
    const kinds: TabKind[] = ['Subagents', 'Approvals', 'History', 'Packages'];
    const tabs = kinds.map((kind, index) => makeTab(index, 'root-1', kind));
    const snapshot = makeSnapshot([makeSession('root-1', 'Root')], tabs);
    expect(planRestore(snapshot)).toEqual([]);
  });
});

// ---- интеграция: startApp монтирует панели по вкладкам ---------------------

const decoder = new TextDecoder();
const FONT_ROWS = 40;
const FONT_COLS = 120;

/** Минимальный xterm: пишет всё, что получил, и запоминает размеры. */
class FakeTerminal implements TerminalLike {
  readonly written: string[] = [];
  readonly modes = { bracketedPasteMode: false };
  cols = 80;
  rows = 24;
  focusCount = 0;
  disposed = false;
  fits = 0;

  write(data: string | Uint8Array): void {
    this.written.push(typeof data === 'string' ? data : decoder.decode(data));
  }

  focus(): void {
    this.focusCount += 1;
  }

  dispose(): void {
    this.disposed = true;
  }

  onData(listener: (data: string) => void): { dispose(): void } {
    void listener;
    return { dispose: () => undefined };
  }

  resize(cols: number, rows: number): void {
    this.cols = cols;
    this.rows = rows;
  }

  get text(): string {
    return this.written.join('');
  }
}

function fakeFactory(): { factory: (host: HTMLElement) => TerminalFactoryHandle; terminals: FakeTerminal[] } {
  const terminals: FakeTerminal[] = [];
  return {
    terminals,
    factory: () => {
      const terminal = new FakeTerminal();
      terminals.push(terminal);
      return {
        terminal,
        fit: () => {
          terminal.fits += 1;
          terminal.resize(FONT_COLS, FONT_ROWS);
          return { rows: FONT_ROWS, cols: FONT_COLS };
        },
        size: () => ({ rows: FONT_ROWS, cols: FONT_COLS }),
        dispose: () => terminal.dispose(),
      };
    },
  };
}

async function flush(times = 60): Promise<void> {
  for (let index = 0; index < times; index += 1) await Promise.resolve();
}

interface Mounted {
  app: AppHandle;
  ipc: MockIpc;
  root: HTMLElement;
  terminals: FakeTerminal[];
}

/** Стартует каркас на своём снимке (mock валидирует форму контракта). */
async function bootOn(snapshot: WorkspaceSnapshot, restoreTabs: boolean): Promise<Mounted> {
  document.body.replaceChildren();
  const root = document.createElement('div');
  root.id = 'app';
  document.body.appendChild(root);
  const ipc = createMockIpc({ snapshot });
  const { factory, terminals } = fakeFactory();
  const app = await startApp(root, ipc, { createTerminal: factory, restoreTabs });
  return { app, ipc, root, terminals };
}

/** Снимок «после перезапуска»: две живые вкладки + шум (Subagents-вид, субагент). */
function restartedSnapshot(): WorkspaceSnapshot {
  return makeSnapshot(
    [makeSession('root-1', 'Root'), makeSession('root-2', 'Root'), makeSession('child-1', 'Subagent')],
    [
      makeTab(0, 'root-1'),
      makeTab(1, 'root-1', 'Subagents'),
      makeTab(2, 'child-1'),
      makeTab(3, 'root-2'),
    ],
  );
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('startApp: восстановление вкладок (шаг 2 MVP §2)', () => {
  it('монтирует панели по вкладкам снимка в порядке tabs; активна последняя', async () => {
    const mounted = await bootOn(restartedSnapshot(), true);
    await flush();

    const panes = [...mounted.root.querySelectorAll<HTMLElement>('.workspace .pane')];
    expect(panes).toHaveLength(2);
    expect(panes.map((pane) => pane.dataset['sessionId'])).toEqual(['root-1', 'root-2']);
    // Скрыта неактивная, активна последняя вкладка снимка.
    expect(panes[0]!.hidden).toBe(true);
    expect(panes[1]!.hidden).toBe(false);
    expect(mounted.app.activeSessionId()).toBe('root-2');
    // Поток каждой панели живой: баннер mock с argv резюма её сессии.
    expect(mounted.terminals[0]!.text).toContain('vibe --resume root-1');
    expect(mounted.terminals[1]!.text).toContain('vibe --resume root-2');
    mounted.app.dispose();
  });

  it('без restoreTabs панели не восстанавливаются (тесты каркаса стартуют с чистой доски)', async () => {
    const mounted = await bootOn(restartedSnapshot(), false);
    await flush();

    expect(mounted.root.querySelectorAll('.workspace .pane')).toHaveLength(0);
    expect(mounted.app.activeSessionId()).toBeNull();
    expect(mounted.root.querySelector('.workspace__placeholder')).not.toBeNull();
    mounted.app.dispose();
  });

  it('фикстура 110 сессий (путь npm run dev:mock): 10 терминальных вкладок → 10 панелей', async () => {
    const snapshot = JSON.parse(JSON.stringify(fixtureJson)) as WorkspaceSnapshot;
    const mounted = await bootOn(snapshot, true);
    await flush(400);

    const panes = [...mounted.root.querySelectorAll<HTMLElement>('.workspace .pane')];
    expect(panes).toHaveLength(10);
    // Последняя Terminal-вкладка фикстуры (id 10) — активная панель.
    expect(mounted.app.activeSessionId()).toBe('8bf3338a-0000-4000-8000-000000000010');
    // Порядок панелей = порядок вкладок фикстуры (первая — сессия …0001).
    expect(panes[0]!.dataset['sessionId']).toBe('73b1ba0d-0000-4000-8000-000000000001');
    // Дубли сессии свернулись: у …0001 есть и Terminal, и Subagents — одна панель.
    expect(panes.filter((pane) => pane.dataset['sessionId'] === '73b1ba0d-0000-4000-8000-000000000001')).toHaveLength(1);
    mounted.app.dispose();
  });

  it('план пуст — работает прежний фолбэк autoOpen (VITE_VS_AUTOOPEN)', async () => {
    const snapshot = makeSnapshot([makeSession('root-1', 'Root'), makeSession('root-2', 'Root')], []);
    document.body.replaceChildren();
    const root = document.createElement('div');
    document.body.appendChild(root);
    const ipc = createMockIpc({ snapshot });
    const { factory, terminals } = fakeFactory();
    const app = await startApp(root, ipc, {
      createTerminal: factory,
      restoreTabs: true,
      autoOpenFirstSession: true,
    });
    await flush();

    expect(root.querySelectorAll('.workspace .pane')).toHaveLength(1);
    expect(app.activeSessionId()).toBe('root-1');
    expect(terminals[0]!.text).toContain('vibe --resume root-1');
    app.dispose();
  });
});

/**
 * Mock-транспорт (`npm run dev:mock`): поднимает UI без Tauri и без `~/.vibe`.
 *
 * Источник доски — фикстура `tests/fixtures/snapshot-110.json` (110 сессий,
 * сгенерирована из формы golden-снимка T03). Терминал — не PTY: печатает
 * баннер и локально эхит ввод, чтобы проверить раскладку и поток байт.
 *
 * Правило: mock не придумывает контракт. Все ответы — те же DTO, что у Rust
 * (§4.8/§4.9), поэтому UI-код не знает, mock это или Tauri.
 */

import {
  isWorkspaceSnapshot,
  validateWorkspaceSnapshot,
  type OpenMode,
  type PaneId,
  type SessionId,
  type Problem,
  type TabId,
} from '../contracts';
import type {
  Capabilities,
  ExitInfo,
  OpenResult,
  PaneChunk,
  PaneSnapshot,
  VsEvent,
  VsIpc,
} from '../ipc';
import fixture from '../../tests/fixtures/snapshot-110.json';

/** `pane` как ключ карты: `"t7:0"` (тот же формат, что `Display` в Rust). */
export function paneKey(pane: PaneId): string {
  return `t${pane.tab}:${pane.leaf}`;
}

interface MockSubscriber {
  onChunk: (chunk: PaneChunk) => void;
  onExit: (exit: ExitInfo) => void;
}

/** Mock с отладочными счётчиками (нужны тестам и dev-режиму). */
export interface MockIpc extends VsIpc {
  readonly mode: 'mock';
  debugState(): { ackedBytes: number; resizes: number; writes: number; panes: number; seq: number };
}

export interface MockOptions {
  /** Свой снимок вместо фикстуры (тесты передают golden). */
  snapshot?: unknown;
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

const encoder = new TextEncoder();

function bannerFor(
  pane: PaneId,
  sessionId: SessionId,
  argv: string,
  rows: number,
  cols: number,
): Uint8Array {
  const text = [
    '\u001b[2J\u001b[H',
    '\u001b[1mvibe-shell · mock-режим\u001b[0m',
    `панель ${paneKey(pane)} · сессия ${sessionId}`,
    `бэкенд запустил бы: \u001b[36m${argv}\u001b[0m  (SP-3: argv строго из OpenMode)`,
    `размер: ${cols}x${rows}`,
    '',
    'это не PTY: интерактивный TUI vibe в mock недоступен,',
    'ввод эхится локально — так проверяется склейка чанков и ack.',
    '',
  ].join('\r\n');
  return encoder.encode(text);
}

/** argv по режиму открытия — тот же, что собрал бы `PtySpec::for_mode` (SP-3). */
function argvFor(mode: OpenMode): string {
  if ('Resume' in mode) return `vibe --resume ${mode.Resume.session_id}`;
  if ('Continue' in mode) return 'vibe -c';
  const agent = mode.New.agent;
  return agent === null ? 'vibe' : `vibe --agent ${agent}`;
}

/** Создаёт mock-бэкенд. Ошибка контракта в фикстуре — исключение, а не тихий UI. */
export function createMockIpc(options: MockOptions = {}): MockIpc {
  const source = options.snapshot ?? fixture;
  if (!isWorkspaceSnapshot(source)) {
    const errors = validateWorkspaceSnapshot(source);
    throw {
      code: 'Internal',
      message: `mock: фикстура не соответствует контракту v1: ${errors.slice(0, 3).join('; ')}`,
      retryable: false,
      detail: errors.slice(0, 20).join('\n'),
    };
  }
  const snapshot = source;

  const subscribers = new Map<string, MockSubscriber>();
  const sizes = new Map<string, { rows: number; cols: number }>();
  const paneSessions = new Map<string, SessionId>();
  // argv, с которым панель открывалась (для баннера; New/Continue несут свой).
  const paneArgv = new Map<string, string>();
  const panes = new Map<string, PaneId>();
  const counters = { ackedBytes: 0, resizes: 0, writes: 0, seq: 0 };
  let nextTab = snapshot.tabs.reduce((max, tab) => Math.max(max, tab.id + 1), 0);
  // Счётчик New-панелей: у каждой свой `mock-new-<n>` (см. openSession).
  let nextNew = 0;

  const emit = (pane: PaneId, bytes: Uint8Array): void => {
    const subscriber = subscribers.get(paneKey(pane));
    if (!subscriber) return;
    counters.seq += 1;
    subscriber.onChunk({ seq: counters.seq, bytes });
  };

  const ipc: MockIpc = {
    mode: 'mock',
    debugState: () => ({
      ackedBytes: counters.ackedBytes,
      resizes: counters.resizes,
      writes: counters.writes,
      panes: panes.size,
      seq: counters.seq,
    }),

    coreSnapshot: () => Promise.resolve(clone(snapshot)),

    capabilities: (): Promise<Capabilities> =>
      Promise.resolve({
        can_open_session: true,
        can_split: true,
        can_interrupt_subagent: false,
        can_use_rpc: false,
        reason: null,
      }),

    openSession: (mode: OpenMode): Promise<OpenResult> => {
      // Каждая New — своя панель (реальный демон спавнит отдельный PTY);
      // Resume/Continue переиспользуются по ключу сессии, как в CORE (§4.5).
      const sessionId =
        'Resume' in mode
          ? mode.Resume.session_id
          : 'Continue' in mode
            ? 'mock-continue'
            : `mock-new-${(nextNew += 1)}`;
      for (const [key, existing] of paneSessions) {
        if (existing === sessionId) {
          const pane = panes.get(key);
          if (pane) return Promise.resolve({ pane, session_id: sessionId });
        }
      }
      const pane: PaneId = { tab: nextTab, leaf: 0 };
      nextTab += 1;
      paneSessions.set(paneKey(pane), sessionId);
      paneArgv.set(paneKey(pane), argvFor(mode));
      panes.set(paneKey(pane), pane);
      sizes.set(paneKey(pane), { rows: 24, cols: 80 });
      return Promise.resolve({ pane, session_id: sessionId });
    },

    closePane: (pane: PaneId): Promise<void> => {
      const key = paneKey(pane);
      subscribers.delete(key);
      paneSessions.delete(key);
      paneArgv.delete(key);
      panes.delete(key);
      sizes.delete(key);
      return Promise.resolve();
    },

    paneWrite: (pane: PaneId, data: Uint8Array): Promise<void> => {
      counters.writes += 1;
      const text = new TextDecoder().decode(data).replace(/\r(?!\n)/g, '\r\n');
      // Локальная эхо-печать: единственный способ увидеть ввод без PTY.
      queueMicrotask(() => emit(pane, encoder.encode(text)));
      return Promise.resolve();
    },

    paneResize: (pane: PaneId, rows: number, cols: number): Promise<void> => {
      counters.resizes += 1;
      sizes.set(paneKey(pane), { rows, cols });
      return Promise.resolve();
    },

    paneAck: (_pane: PaneId, bytes: number): Promise<void> => {
      counters.ackedBytes += bytes;
      return Promise.resolve();
    },

    paneSnapshot: (pane: PaneId): Promise<PaneSnapshot> => {
      const size = sizes.get(paneKey(pane)) ?? { rows: 24, cols: 80 };
      const sessionId = paneSessions.get(paneKey(pane)) ?? 'mock-session';
      const argv = paneArgv.get(paneKey(pane)) ?? `vibe --resume ${sessionId}`;
      const ansiBytes = bannerFor(pane, sessionId, argv, size.rows, size.cols);
      const ansi_b64 = btoa(String.fromCharCode(...ansiBytes));
      return Promise.resolve({ ansi_b64, rows: size.rows, cols: size.cols, truncated: false, reason: null });
    },

    splitPane: (at, _dir, _ratio) => {
      const leaf = at.leaf + 1;
      const pane: PaneId = { tab: at.tab, leaf };
      panes.set(paneKey(pane), pane);
      return Promise.resolve(pane);
    },

    setRatio: () => Promise.resolve(),
    tabAdd: (): Promise<TabId> => {
      const id = nextTab;
      nextTab += 1;
      return Promise.resolve(id);
    },
    tabClose: () => Promise.resolve(),
    setPin: () => Promise.resolve(),
    setAlias: () => Promise.resolve(),
    // FR-5 вырезан из v0.1: mock честно отвечает тем же кодом, что Rust при выключенном RPC.
    subagentInterrupt: () =>
      Promise.reject({
        code: 'RpcUnavailable',
        message: 'mock: RPC выключен, interrupt недоступен',
        retryable: false,
        detail: null,
      } satisfies Problem),

    terminalStream: (pane, onChunk, onExit) => {
      const key = paneKey(pane);
      subscribers.set(key, { onChunk, onExit });
      const size = sizes.get(key) ?? { rows: 24, cols: 80 };
      const sessionId = paneSessions.get(key) ?? 'mock-session';
      const argv = paneArgv.get(paneKey(pane)) ?? `vibe --resume ${sessionId}`;
      queueMicrotask(() => emit(pane, bannerFor(pane, sessionId, argv, size.rows, size.cols)));
      return Promise.resolve(() => {
        subscribers.delete(key);
      });
    },

    subscribe: (handler: (event: VsEvent) => void): Promise<() => void> => {
      let active = true;
      queueMicrotask(() => {
        if (!active) return;
        handler({ type: 'health', health: clone(snapshot.health) });
        handler({ type: 'board', snapshot: clone(snapshot) });
      });
      return Promise.resolve(() => {
        active = false;
      });
    },
  };

  return ipc;
}

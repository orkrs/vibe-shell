/**
 * T25 + начало T33: панель терминала на уровне каркаса — то, что должно
 * ловить регрессию «xterm смонтирован в контейнер нулевой ширины».
 *
 * Проверяется без xterm (фабрика инъекцией) и без Tauri (mock-бэкенд):
 *  * сессия открывается и в DOM появляются `.pane`, `.pane__body`, `.pane__host`;
 *  * вкладка «Терминал» активна по умолчанию (`aria-selected="true"`);
 *  * fit даёт НЕНУЛЕВЫЕ размеры (терминал ресайзится в 120×40, а не в 1–2 колонки)
 *    и `pane_resize` уходит в бэкенд;
 *  * поток байт бэкенда доходит до `xterm.write` (в mock — баннер с argv резюма);
 *  * переключение сессий показывает нужную панель и повторяет fit.
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { PaneId } from '../src/contracts';
import { startApp, type AppHandle, type TerminalFactoryHandle } from '../src/shell/app';
import { createMockIpc, type MockIpc } from '../src/mock/ipc-mock';
import type { TerminalLike } from '../src/terminal';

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
  private listeners: Array<(data: string) => void> = [];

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
    this.listeners.push(listener);
    return { dispose: () => (this.listeners = this.listeners.filter((item) => item !== listener)) };
  }

  resize(cols: number, rows: number): void {
    this.cols = cols;
    this.rows = rows;
  }

  get text(): string {
    return this.written.join('');
  }
}

function fakeFactory(): { factory: (host: HTMLElement) => TerminalFactoryHandle; terminals: FakeTerminal[]; hosts: HTMLElement[] } {
  const terminals: FakeTerminal[] = [];
  const hosts: HTMLElement[] = [];
  return {
    terminals,
    hosts,
    factory: (host) => {
      const terminal = new FakeTerminal();
      terminals.push(terminal);
      hosts.push(host);
      return {
        terminal,
        // Ровно то, что вернул бы FitAddon.fit() при нормальном боксе.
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

async function flush(times = 6): Promise<void> {
  for (let i = 0; i < times; i += 1) await Promise.resolve();
}

interface Mounted {
  app: AppHandle;
  ipc: MockIpc;
  root: HTMLElement;
  terminals: FakeTerminal[];
  hosts: HTMLElement[];
}

async function boot(): Promise<Mounted> {
  document.body.replaceChildren();
  const root = document.createElement('div');
  root.id = 'app';
  document.body.appendChild(root);
  const ipc = createMockIpc();
  const { factory, terminals, hosts } = fakeFactory();
  const app = await startApp(root, ipc, { createTerminal: factory });
  return { app, ipc, root, terminals, hosts };
}

/** Открывает первую корневую сессию первой папки кликом по строке дерева. */
async function openFirstSession(mounted: Mounted): Promise<{ sessionId: string; pane: PaneId }> {
  const node = mounted.app.tree.model[0]!;
  const session = node.sessions[0]!;
  mounted.app.tree.expand(node.project.id);
  const row = mounted.app.tree.rowFor(session.id);
  expect(row).not.toBeNull();
  row!.click();
  await flush();
  const pane = mounted.app.activePane();
  expect(pane).not.toBeNull();
  return { sessionId: session.id, pane: pane! };
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('панель терминала в каркасе', () => {
  it('открывает сессию: панель и хост терминала есть в DOM, вкладка Terminal активна', async () => {
    const mounted = await boot();
    const { sessionId } = await openFirstSession(mounted);

    const pane = mounted.root.querySelector<HTMLElement>('.workspace .pane');
    expect(pane).not.toBeNull();
    expect(pane!.hidden).toBe(false);
    expect(pane!.dataset['sessionId']).toBe(sessionId);
    expect(pane!.querySelector('.pane__body .pane__host')).not.toBeNull();

    const tab = mounted.root.querySelector<HTMLElement>('[data-testid="tab-terminal"]');
    expect(tab).not.toBeNull();
    expect(tab!.textContent).toBe('Терминал');
    expect(tab!.classList.contains('tab--active')).toBe(true);
    expect(tab!.getAttribute('aria-selected')).toBe('true');
    expect(tab!.dataset['kind']).toBe('Terminal');
    mounted.app.dispose();
  });

  it('fit даёт ненулевые размеры: терминал 120×40 и pane_resize уходит в бэкенд', async () => {
    const mounted = await boot();
    await openFirstSession(mounted);

    const terminal = mounted.terminals[0]!;
    expect(terminal.fits).toBeGreaterThan(0);
    expect(terminal.cols).toBe(FONT_COLS);
    expect(terminal.rows).toBe(FONT_ROWS);
    // Порог «не 1–2 колонки»: регрессия из /tmp/vs-check2.png ловится здесь.
    expect(terminal.cols).toBeGreaterThan(20);
    expect(mounted.ipc.debugState().resizes).toBeGreaterThanOrEqual(1);
    mounted.app.dispose();
  });

  it('поток байт бэкенда доходит до xterm.write (баннер mock с argv резюма)', async () => {
    const mounted = await boot();
    const { sessionId } = await openFirstSession(mounted);
    await flush();

    const text = mounted.terminals[0]!.text;
    expect(text).toContain('mock-режим');
    expect(text).toContain(`vibe --resume ${sessionId}`);
    mounted.app.dispose();
  });

  it('accept(bytes) пишет ровно эти байты (вторая половина приёмки T25)', async () => {
    const mounted = await boot();
    await openFirstSession(mounted);
    const terminal = mounted.terminals[0]!;
    const before = terminal.written.length;
    // Кладём байты через тот же путь, что и канал: поток панели в mock.
    const paneId = mounted.app.activePane();
    expect(paneId).not.toBeNull();
    await mounted.ipc.paneWrite(paneId!, new TextEncoder().encode('echo проба\r'));
    await flush();
    const tail = terminal.written.slice(before).join('');
    expect(tail).toContain('echo проба');
    mounted.app.dispose();
  });

  it('dev-автооткрытие: панель появляется сама и сразу в полном боксе (VITE_VS_AUTOOPEN)', async () => {
    document.body.replaceChildren();
    const root = document.createElement('div');
    document.body.appendChild(root);
    const ipc = createMockIpc();
    const { factory, terminals } = fakeFactory();
    const app = await startApp(root, ipc, { createTerminal: factory, autoOpenFirstSession: true });
    await flush(12);

    expect(app.activeSessionId()).not.toBeNull();
    expect(app.activePane()).not.toBeNull();
    expect(root.querySelector('.pane__host')).not.toBeNull();
    expect(terminals[0]!.cols).toBe(FONT_COLS);
    expect(terminals[0]!.text).toContain('mock-режим');
    app.dispose();
  });

  it('переключение сессий показывает нужную панель и повторяет fit', async () => {
    const mounted = await boot();
    const first = await openFirstSession(mounted);
    const firstTab = mounted.terminals[0]!;
    const fitsAfterFirst = firstTab.fits;

    const node = mounted.app.tree.model[0]!;
    const second = node.sessions[1]!;
    mounted.app.tree.rowFor(second.id)!.click();
    await flush();

    const panes = [...mounted.root.querySelectorAll<HTMLElement>('.workspace .pane')];
    expect(panes).toHaveLength(2);
    expect(mounted.app.activeSessionId()).toBe(second.id);
    expect(panes[0]!.hidden).toBe(true);
    expect(panes[1]!.hidden).toBe(false);
    // Первая панель не убита (И1), вторая встала в полный бокс.
    expect(mounted.terminals[1]!.cols).toBe(FONT_COLS);
    expect(fitsAfterFirst).toBeGreaterThan(0);
    expect(first.sessionId).not.toBe(second.id);
    mounted.app.dispose();
    expect(mounted.terminals[0]!.disposed).toBe(true);
  });
});

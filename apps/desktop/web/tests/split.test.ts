/**
 * Один сплит активной панели (шаг 2 MVP §2 «Вкладки и сплит»).
 *
 * Чистая логика (`src/shell/split.ts`): план раскладки 1 → 2 → 1 колонка,
 * порядок leaf, параметры единственного сплита.
 *
 * DOM-интеграция (по образцу tests/pane.test.ts, mock-IPC + фейковый
 * терминал): кнопка в табстрипе и Mod+\ делят активную панель на 2 колонки,
 * оба вида пишут в ОДИН PTY-канал (И1: port-вызовы второго вида адресуются
 * панели-владелице), toggle обратно удаляет только второй вид — сессия и
 * первый вид живы. Статусбар и активная панель сплит переживают.
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { PaneId } from '../src/contracts';
import { hotkeyAction, type HotkeyEvent } from '../src/shell/hotkeys';
import { startApp, type AppHandle, type TerminalFactoryHandle } from '../src/shell/app';
import { SPLIT_DIR, SPLIT_RATIO, nextSplitToggle, splitColumns, splitLeafOrder } from '../src/shell/split';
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

  /** Ввод «пользователя» в этот терминал (как keystroke в xterm). */
  type(text: string): void {
    for (const listener of this.listeners) listener(text);
  }

  get text(): string {
    return this.written.join('');
  }
}

/** Тот же фейк, что в pane.test.ts: fit всегда даёт полный бокс. */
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

async function flush(times = 12): Promise<void> {
  for (let i = 0; i < times; i += 1) await Promise.resolve();
}

interface Mounted {
  app: AppHandle;
  ipc: MockIpc;
  root: HTMLElement;
  terminals: FakeTerminal[];
}

async function boot(): Promise<Mounted> {
  document.body.replaceChildren();
  const root = document.createElement('div');
  root.id = 'app';
  document.body.appendChild(root);
  const ipc = createMockIpc();
  const { factory, terminals } = fakeFactory();
  const app = await startApp(root, ipc, { createTerminal: factory });
  return { app, ipc, root, terminals };
}

/** Открывает первую корневую сессию первой папки кликом по строке дерева. */
async function openFirstSession(mounted: Mounted): Promise<{ sessionId: string; pane: PaneId }> {
  const node = mounted.app.tree.model[0]!;
  const session = node.sessions[0]!;
  mounted.app.tree.expand(node.project.id);
  mounted.app.tree.rowFor(session.id)!.click();
  await flush();
  const pane = mounted.app.activePane();
  expect(pane).not.toBeNull();
  return { sessionId: session.id, pane: pane! };
}

/** Кнопка сплита в табстрипе активной панели. */
function splitButton(root: HTMLElement): HTMLButtonElement {
  const button = root.querySelector<HTMLButtonElement>('[data-testid="split-toggle"]');
  expect(button).not.toBeNull();
  return button!;
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('split.ts: чистая логика одного сплита', () => {
  it('план раскладки: 1 → 2 → 1 колонка (toggle туда и обратно)', () => {
    expect(splitColumns(false)).toBe(1);
    expect(nextSplitToggle(false)).toEqual({ type: 'split', dir: SPLIT_DIR, ratio: SPLIT_RATIO });
    expect(splitColumns(true)).toBe(2);
    expect(nextSplitToggle(true)).toEqual({ type: 'unsplit' });
    // Полный цикл: после расхлопа следующий toggle снова делит панель.
    const afterUnsplit = nextSplitToggle(true);
    expect(afterUnsplit).toEqual({ type: 'unsplit' });
    expect(nextSplitToggle(false).type).toBe('split');
  });

  it('параметры единственного сплита: панели рядом, поровну (§4.1 ratio в допуске)', () => {
    expect(SPLIT_DIR).toBe('Horizontal');
    expect(SPLIT_RATIO).toBe(0.5);
    expect(SPLIT_RATIO).toBeGreaterThanOrEqual(0.1);
    expect(SPLIT_RATIO).toBeLessThanOrEqual(0.9);
  });

  it('порядок leaf: панель-владелица PTY всегда первая колонка, сплит — вторая', () => {
    const owner: PaneId = { tab: 7, leaf: 0 };
    const splitLeaf: PaneId = { tab: 7, leaf: 1 };
    expect(splitLeafOrder(owner, splitLeaf)).toEqual([owner, splitLeaf]);
    // Порядок аргументов не меняет порядок колонок: t7:0 не бывает правым.
    expect(splitLeafOrder(splitLeaf, owner)).toEqual([owner, splitLeaf]);
  });

  it('Mod+\\ — действие split-toggle (раскладка хоткеев)', () => {
    const key = (init: Partial<HotkeyEvent> & { key: string }): HotkeyEvent => ({
      ctrlKey: false,
      metaKey: false,
      shiftKey: false,
      altKey: false,
      ...init,
    });
    expect(hotkeyAction(key({ key: '\\', ctrlKey: true }))).toBe('split-toggle');
    expect(hotkeyAction(key({ key: '\\', metaKey: true }))).toBe('split-toggle');
    expect(hotkeyAction(key({ key: '\\' }))).toBeNull();
    expect(hotkeyAction(key({ key: '|', ctrlKey: true, shiftKey: true }))).toBeNull();
  });
});

describe('сплит активной панели в каркасе', () => {
  it('кнопка делит панель на 2 колонки: второй хост, оба вида показывают поток', async () => {
    const mounted = await boot();
    const { pane } = await openFirstSession(mounted);

    splitButton(mounted.root).click();
    await flush();

    const body = mounted.root.querySelector<HTMLElement>('.pane__body')!;
    expect(body.classList.contains('pane__body--split')).toBe(true);
    // Два хоста в определённых боксах колонок (T25), второй помечен листом.
    const hosts = [...mounted.root.querySelectorAll<HTMLElement>('.pane__body .pane__host')];
    expect(hosts).toHaveLength(2);
    expect(hosts[1]!.dataset['splitLeaf']).toBe(`t${pane.tab}:1`);
    // Оба вида получили поток (баннер mock) и встали в полный бокс.
    expect(mounted.terminals).toHaveLength(2);
    for (const terminal of mounted.terminals) {
      expect(terminal.text).toContain('mock-режим');
      expect(terminal.cols).toBe(FONT_COLS);
      expect(terminal.rows).toBe(FONT_ROWS);
    }
    expect(splitButton(mounted.root).getAttribute('aria-pressed')).toBe('true');
    mounted.app.dispose();
  });

  it('И1: оба вида пишут в один PTY-канал — ввод виден в обоих терминалах', async () => {
    const mounted = await boot();
    await openFirstSession(mounted);
    splitButton(mounted.root).click();
    await flush();

    // Пользователь печатает во ВТОРОМ виде: ввод уходит в общий PTY
    // (t:0 — панель-владелица), эхо приходит обоим видам. Один канал.
    mounted.terminals[1]!.type('echo сплит\r');
    await flush();
    expect(mounted.terminals[0]!.text).toContain('echo сплит');
    expect(mounted.terminals[1]!.text).toContain('echo сплит');
    mounted.app.dispose();
  });

  it('toggle обратно убирает только второй вид: сессия и первый терминал живы', async () => {
    const mounted = await boot();
    const { sessionId, pane } = await openFirstSession(mounted);
    splitButton(mounted.root).click();
    await flush();
    const second = mounted.terminals[1]!;

    splitButton(mounted.root).click();
    await flush();

    const body = mounted.root.querySelector<HTMLElement>('.pane__body')!;
    expect(body.classList.contains('pane__body--split')).toBe(false);
    expect(mounted.root.querySelectorAll('.pane__body .pane__host')).toHaveLength(1);
    // Убит именно второй вид; первый не тронут и продолжает принимать поток.
    expect(second.disposed).toBe(true);
    expect(mounted.terminals[0]!.disposed).toBe(false);
    expect(mounted.app.activeSessionId()).toBe(sessionId);
    const before = mounted.terminals[0]!.written.length;
    await mounted.ipc.paneWrite(pane, new TextEncoder().encode('echo жива\r'));
    await flush();
    expect(mounted.terminals[0]!.written.length).toBeGreaterThan(before);
    expect(mounted.terminals[0]!.text).toContain('echo жива');
    expect(splitButton(mounted.root).getAttribute('aria-pressed')).toBe('false');
    mounted.app.dispose();
  });

  it('Mod+\\ тоже делит панель и убирает сплит обратно (хоткей каркаса)', async () => {
    const mounted = await boot();
    await openFirstSession(mounted);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '\\', ctrlKey: true }));
    await flush();
    expect(mounted.root.querySelectorAll('.pane__body .pane__host')).toHaveLength(2);

    window.dispatchEvent(new KeyboardEvent('keydown', { key: '\\', ctrlKey: true }));
    await flush();
    expect(mounted.root.querySelectorAll('.pane__body .pane__host')).toHaveLength(1);
    mounted.app.dispose();
  });

  it('статусбар и активная панель переживают сплит', async () => {
    const mounted = await boot();
    const { sessionId } = await openFirstSession(mounted);
    const statusbarBefore = mounted.root.querySelector<HTMLElement>('[data-testid="statusbar"]')!.textContent;

    splitButton(mounted.root).click();
    await flush();
    expect(mounted.app.activeSessionId()).toBe(sessionId);
    const statusbarAfter = mounted.root.querySelector<HTMLElement>('[data-testid="statusbar"]')!.textContent;
    expect(statusbarAfter).toBe(statusbarBefore);
    expect(statusbarAfter?.length ?? 0).toBeGreaterThan(0);
    // Ошибок сплита нет: строка проблемы пуста.
    expect(mounted.root.querySelector<HTMLElement>('.app__problem')!.textContent).toBe('');
    mounted.app.dispose();
  });
});

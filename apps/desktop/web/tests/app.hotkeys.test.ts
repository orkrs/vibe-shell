/**
 * План §2 «Хоткеи» на уровне каркаса: настоящие keydown-события в `window`
 * через mock-бэкенд и инъекцию терминала (как tests/pane.test.ts).
 *
 * Проверяется:
 *  * Ctrl+Tab/Ctrl+Shift+Tab — цикл по открытым панелям в порядке открытия;
 *  * Ctrl+W — панель разбирается на фронте (dispose xterm/view, DOM), но
 *    сессия в демоне живёт (mock не получает ни одной close/exit-команды);
 *  * последняя закрытая панель показывает пустое состояние с подсказкой;
 *  * Ctrl+K — свитчер: фильтр, стрелки, Enter открывает/фокусирует сессию,
 *    Esc закрывает; пока свитчер открыт, глобальные хоткеи молчат;
 *  * Ctrl+F — поиск по сессиям жив (регрессия T26 не допускается).
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { Session } from '../src/contracts';
import { startApp, type AppHandle, type TerminalFactoryHandle } from '../src/shell/app';
import { createMockIpc, type MockIpc } from '../src/mock/ipc-mock';
import type { TerminalLike } from '../src/terminal';

const decoder = new TextDecoder();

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
}

interface FakeTerminals {
  factory: (host: HTMLElement) => TerminalFactoryHandle;
  terminals: FakeTerminal[];
}

function fakeFactory(): FakeTerminals {
  const terminals: FakeTerminal[] = [];
  return {
    terminals,
    factory: (_host: HTMLElement) => {
      const terminal = new FakeTerminal();
      terminals.push(terminal);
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
    },
  };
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

async function flush(times = 8): Promise<void> {
  for (let index = 0; index < times; index += 1) await Promise.resolve();
}

/** Клавиша в window — тот же путь, что и у живого пользователя. */
function press(init: KeyboardEventInit): void {
  window.dispatchEvent(new KeyboardEvent('keydown', { cancelable: true, bubbles: true, ...init }));
}

/** Открывает первые две корневые сессии первой папки (порядок открытия фиксирован). */
async function openTwoSessions(
  mounted: Mounted,
): Promise<{ first: Session; second: Session }> {
  const node = mounted.app.tree.model[0]!;
  const [firstSession, secondSession] = node.sessions;
  expect(firstSession).toBeDefined();
  expect(secondSession).toBeDefined();
  for (const session of [firstSession!, secondSession!]) {
    mounted.app.tree.expand(node.project.id);
    mounted.app.tree.rowFor(session.id)!.click();
    await flush();
  }
  expect(mounted.app.activeSessionId()).toBe(secondSession!.id);
  return { first: firstSession!, second: secondSession! };
}

beforeEach(() => {
  document.body.replaceChildren();
});

describe('хоткеи вкладок (план §2)', () => {
  it('Ctrl+Tab/Ctrl+Shift+Tab циклически переключают панели в порядке открытия', async () => {
    const mounted = await boot();
    const { first, second } = await openTwoSessions(mounted);

    press({ key: 'Tab', ctrlKey: true });
    expect(mounted.app.activeSessionId()).toBe(first.id);
    press({ key: 'Tab', ctrlKey: true });
    expect(mounted.app.activeSessionId()).toBe(second.id);

    press({ key: 'Tab', ctrlKey: true, shiftKey: true });
    expect(mounted.app.activeSessionId()).toBe(first.id);
    press({ key: 'Tab', ctrlKey: true, shiftKey: true });
    expect(mounted.app.activeSessionId()).toBe(second.id);
    mounted.app.dispose();
  });

  it('Ctrl+W закрывает панель на фронте, но сессия продолжает жить в демоне', async () => {
    const mounted = await boot();
    const { first, second } = await openTwoSessions(mounted);
    const panesBefore = mounted.ipc.debugState().panes;

    press({ key: 'w', ctrlKey: true });
    await flush();

    // Активная (вторая) панель разобрана: xterm и view умерли, узел ушёл из DOM
    // (`[data-session-id]` без `.pane` ловил бы строку дерева в сайдбаре).
    expect(mounted.app.activeSessionId()).toBe(first.id);
    expect(mounted.terminals[1]!.disposed).toBe(true);
    expect(mounted.terminals[0]!.disposed).toBe(false);
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(1);
    expect(mounted.root.querySelector(`.pane[data-session-id="${second.id}"]`)).toBeNull();
    // Демон не получил ни exit, ни close: сессия продолжает жить (§2).
    expect(mounted.ipc.debugState().panes).toBe(panesBefore);

    // Повторное открытие той же сессии через дерево снова поднимает панель.
    mounted.app.tree.expand(mounted.app.tree.model[0]!.project.id);
    mounted.app.tree.rowFor(second.id)!.click();
    await flush();
    expect(mounted.app.activeSessionId()).toBe(second.id);
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(2);
    mounted.app.dispose();
  });

  it('Ctrl+W на последней панели показывает пустое состояние с подсказкой хоткеев', async () => {
    const mounted = await boot();
    const node = mounted.app.tree.model[0]!;
    const session = node.sessions[0]!;
    mounted.app.tree.expand(node.project.id);
    mounted.app.tree.rowFor(session.id)!.click();
    await flush();
    expect(mounted.root.querySelector<HTMLElement>('.workspace__placeholder')!.hidden).toBe(true);

    press({ key: 'w', ctrlKey: true });
    await flush();

    expect(mounted.app.activeSessionId()).toBeNull();
    expect(mounted.app.activePane()).toBeNull();
    const placeholder = mounted.root.querySelector<HTMLElement>('.workspace__placeholder')!;
    expect(placeholder.hidden).toBe(false);
    const hint = placeholder.querySelector<HTMLElement>('[data-testid="placeholder-hint"]')!;
    expect(hint.textContent).toContain('Mod+K');
    // Ctrl+Tab без панелей — ничего не падает.
    press({ key: 'Tab', ctrlKey: true });
    expect(mounted.app.activeSessionId()).toBeNull();
    mounted.app.dispose();
  });
});

describe('Ctrl+K: быстрый переключатель в каркасе', () => {
  it('открывает свитчер, Enter активирует уже открытую сессию, Esc закрывает', async () => {
    const mounted = await boot();
    const { first } = await openTwoSessions(mounted);

    press({ key: 'k', ctrlKey: true });
    const dialog = mounted.root.querySelector<HTMLDialogElement>('[data-testid="switcher"]')!;
    expect(dialog).not.toBeNull();
    expect(dialog.open).toBe(true);
    // 10 корневых сессий фикстуры, открытые помечены.
    const options = dialog.querySelectorAll<HTMLElement>('.switcher__option');
    expect(options).toHaveLength(10);
    expect(dialog.querySelector('.switcher__option-open')?.textContent).toContain('открыта');

    // Фильтр сужает список до одной сессии — по имени первой открытой.
    const input = dialog.querySelector<HTMLInputElement>('.switcher__input')!;
    input.value = first.display_name;
    input.dispatchEvent(new Event('input', { bubbles: true }));
    const visible = dialog.querySelectorAll<HTMLElement>('.switcher__option');
    expect(visible).toHaveLength(1);
    expect(visible[0]!.dataset['sessionId']).toBe(first.id);

    // Enter на уже открытой сессии активирует её, не открывая новую панель.
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await flush();
    expect(dialog.open).toBe(false);
    expect(mounted.app.activeSessionId()).toBe(first.id);
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(2);
    expect(mounted.terminals).toHaveLength(2);

    // Esc без выбора: панель за спиной не меняется.
    press({ key: 'k', ctrlKey: true });
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(dialog.open).toBe(false);
    expect(mounted.app.activeSessionId()).toBe(first.id);
    mounted.app.dispose();
  });

  it('пока свитчер открыт, глобальные хоткеи молчат (Ctrl+W не закрывает панель)', async () => {
    const mounted = await boot();
    const { second } = await openTwoSessions(mounted);
    const panesBefore = mounted.root.querySelectorAll('.pane').length;

    press({ key: 'k', ctrlKey: true });
    press({ key: 'w', ctrlKey: true });
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(panesBefore);
    expect(mounted.terminals.every((terminal) => !terminal.disposed)).toBe(true);
    // Активной остаётся последняя открытая панель — Ctrl+W за спиной не сработал.
    expect(mounted.app.activeSessionId()).toBe(second.id);
    mounted.app.dispose();
  });

  it('стрелки выбирают, Enter открывает закрытую сессию', async () => {
    const mounted = await boot();
    // Свежая сессия фикстуры («Почини сборку») уже первая в списке —
    // фикстура сортируется по updated_at, значит после двух ArrowDown
    // курсор стоит на третьей сверху: «Обнови зависимости».
    const expected = 'Обнови зависимости';
    const target = mounted.app.tree.model[0]!.sessions.find(
      (session) => session.display_name === expected,
    );
    expect(target).toBeDefined();

    press({ key: 'k', ctrlKey: true });
    const dialog = mounted.root.querySelector<HTMLDialogElement>('[data-testid="switcher"]')!;
    const input = dialog.querySelector<HTMLInputElement>('.switcher__input')!;

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'ArrowDown', bubbles: true, cancelable: true }));
    const selected = dialog.querySelector<HTMLElement>('.switcher__option--selected')!;
    expect(selected.dataset['sessionId']).toBe(target!.id);

    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true }));
    await flush();
    expect(mounted.app.activeSessionId()).toBe(target!.id);
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(1);
    mounted.app.dispose();
  });
});

describe('Ctrl+F: поиск по сессиям (регрессия T26)', () => {
  it('жив и работает через ту же таблицу хоткеев', async () => {
    const mounted = await boot();
    const row = mounted.root.querySelector<HTMLElement>('.sidebar__search')!;
    expect(row.hidden).toBe(true);

    press({ key: 'f', ctrlKey: true });
    expect(row.hidden).toBe(false);
    expect(document.activeElement?.className).toContain('search__input');

    // Esc в поле поиска сворачивает его (поведение T26 не тронуто).
    const input = row.querySelector<HTMLInputElement>('.search__input')!;
    input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }));
    expect(row.hidden).toBe(true);
    mounted.app.dispose();
  });
});

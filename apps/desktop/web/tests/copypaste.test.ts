/**
 * Шаг 1 MVP (docs/14 §1): логика хоткеев копирования/вставки в терминале.
 *
 * Решение — чистая функция {@link resolveCopyPasteAction}
 * (`src/terminal/copypaste.ts`), поэтому тест пишется без DOM, xterm и
 * clipboard API (правило §8.2). Прод-обвязка (`navigator.clipboard`,
 * `getSelection`, bracketed paste) тонкая и проверяется ручным smoke
 * (`npm run dev:mock`).
 *
 * Имя файла — `terminal-copypaste`, чтобы не путаться с хоткеями каркаса
 * (`src/shell/hotkeys.ts`, план §2 — Ctrl+Tab/W/K).
 */

import { describe, expect, it } from 'vitest';

import { resolveCopyPasteAction, type CopyPasteKeyEvent } from '../src/terminal/copypaste';

/** Клавиатурное событие одним конструктором — читаем кейсы глазами. */
function key(partial: Partial<CopyPasteKeyEvent>): CopyPasteKeyEvent {
  return {
    key: 'c',
    ctrlKey: false,
    metaKey: false,
    altKey: false,
    shiftKey: false,
    ...partial,
  };
}

describe('хоткеи копирования/вставки в терминале (Ctrl+Shift+C/V)', () => {
  it('Ctrl+Shift+C при выделении — копировать', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true, shiftKey: true, key: 'C' }), true)).toBe('copy');
  });

  it('Ctrl+Shift+C без выделения — пропустить (не мешаем TUI)', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true, shiftKey: true, key: 'C' }), false)).toBe('passthrough');
  });

  it('Ctrl+C без Shift при выделении — тоже копировать (стандарт терминалов)', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true }), true)).toBe('copy');
  });

  it('Ctrl+C без выделения — пропустить: SIGINT обязан дойти до TUI', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true }), false)).toBe('passthrough');
  });

  it('Ctrl+Shift+V — вставить, независимо от выделения', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true, shiftKey: true, key: 'V' }), false)).toBe('paste');
    expect(resolveCopyPasteAction(key({ ctrlKey: true, shiftKey: true, key: 'v' }), true)).toBe('paste');
  });

  it('Ctrl+V без Shift — пропустить: ввод обрабатывает сам TUI', () => {
    expect(resolveCopyPasteAction(key({ ctrlKey: true, key: 'v' }), false)).toBe('passthrough');
  });

  it('Cmd/Alt-комбинации и прочие клавиши не перехватываются', () => {
    expect(resolveCopyPasteAction(key({ metaKey: true, shiftKey: true, key: 'C' }), true)).toBe('passthrough');
    expect(resolveCopyPasteAction(key({ ctrlKey: true, altKey: true }), true)).toBe('passthrough');
    expect(resolveCopyPasteAction(key({ ctrlKey: true, shiftKey: true, key: 'X' }), true)).toBe('passthrough');
    expect(resolveCopyPasteAction(key({}), true)).toBe('passthrough');
  });
});

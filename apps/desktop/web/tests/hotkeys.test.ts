/**
 * План §2 «Хоткеи»: чистая функция `hotkeyAction` — событие → действие.
 *
 * Проверяется вся раскладка (Mod+F/Tab/Shift+Tab/W/K/T), исключения (Alt,
 * Shift-буквы, обычные клавиши) и оба модификатора (Ctrl на Linux/Windows,
 * Meta на macOS).
 */

import { describe, expect, it } from 'vitest';

import { hotkeyAction, type HotkeyEvent } from '../src/shell/hotkeys';

/** Событие с заданными полями; всё остальное — «отпущено». */
function key(init: Partial<HotkeyEvent> & { key: string }): HotkeyEvent {
  return { ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, ...init };
}

describe('hotkeyAction: раскладка (Mod = Ctrl|Meta)', () => {
  it('Mod+F — поиск, Mod+W — закрыть вкладку, Mod+K — переключатель', () => {
    expect(hotkeyAction(key({ key: 'f', ctrlKey: true }))).toBe('search');
    expect(hotkeyAction(key({ key: 'w', ctrlKey: true }))).toBe('close-tab');
    expect(hotkeyAction(key({ key: 'k', ctrlKey: true }))).toBe('switcher');
  });

  it('Mod+T — новая сессия (план §2)', () => {
    expect(hotkeyAction(key({ key: 't', ctrlKey: true }))).toBe('new-session');
    expect(hotkeyAction(key({ key: 't', metaKey: true }))).toBe('new-session');
    expect(hotkeyAction(key({ key: 't' }))).toBeNull();
    expect(hotkeyAction(key({ key: 't', ctrlKey: true, shiftKey: true }))).toBeNull();
  });

  it('Meta на macOS делает то же самое', () => {
    expect(hotkeyAction(key({ key: 'f', metaKey: true }))).toBe('search');
    expect(hotkeyAction(key({ key: 'Tab', metaKey: true }))).toBe('next-tab');
  });

  it('Mod+Tab — следующая вкладка, Mod+Shift+Tab — предыдущая', () => {
    expect(hotkeyAction(key({ key: 'Tab', ctrlKey: true }))).toBe('next-tab');
    expect(hotkeyAction(key({ key: 'Tab', ctrlKey: true, shiftKey: true }))).toBe('prev-tab');
  });

  it('регистр не важен: Shift+F даёт верхний "F" и не является хоткеем', () => {
    expect(hotkeyAction(key({ key: 'F', ctrlKey: true, shiftKey: true }))).toBeNull();
    expect(hotkeyAction(key({ key: 'W', ctrlKey: true }))).toBe('close-tab');
  });

  it('Alt-сочетания не перехватываются (Alt+Tab принадлежит ОС)', () => {
    expect(hotkeyAction(key({ key: 'Tab', ctrlKey: true, altKey: true }))).toBeNull();
    expect(hotkeyAction(key({ key: 'w', ctrlKey: true, altKey: true }))).toBeNull();
  });

  it('без модификатора — не наше событие', () => {
    expect(hotkeyAction(key({ key: 'f' }))).toBeNull();
    expect(hotkeyAction(key({ key: 'Tab' }))).toBeNull();
    expect(hotkeyAction(key({ key: 'w', shiftKey: true }))).toBeNull();
    expect(hotkeyAction(key({ key: 'a', ctrlKey: true }))).toBeNull();
    expect(hotkeyAction(key({ key: 'Control' }))).toBeNull();
  });
});

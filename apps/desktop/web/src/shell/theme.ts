/**
 * Тема: тёмная по умолчанию, светлая — по выбору пользователя.
 *
 * Правила из макета (design/prototype/assets/theme.js):
 *  * выбор хранится в `localStorage` (`vs-theme`), а не только в памяти;
 *  * тема ставится атрибутом `data-theme` на `<html>` ДО первой отрисовки дерева —
 *    иначе переходы 120 ms успевают показать смешанные цвета;
 *  * системная настройка учитывается только когда пользователь ничего не выбрал.
 */

export type Theme = 'dark' | 'light';

const STORE = 'vs-theme';

function readStored(): Theme | null {
  try {
    const value = window.localStorage.getItem(STORE);
    return value === 'dark' || value === 'light' ? value : null;
  } catch {
    // localStorage недоступен (жёсткая политика приватности) — не падаем.
    return null;
  }
}

function systemTheme(): Theme {
  try {
    return window.matchMedia('(prefers-color-scheme: light)').matches ? 'light' : 'dark';
  } catch {
    return 'dark';
  }
}

/** Текущая тема (из атрибута, иначе — из системы). */
export function currentTheme(): Theme {
  const attr = document.documentElement.dataset['theme'];
  if (attr === 'dark' || attr === 'light') return attr;
  return systemTheme();
}

/** Применяет тему к документу и запоминает выбор (если `persist`). */
export function applyTheme(theme: Theme, persist = false): Theme {
  document.documentElement.dataset['theme'] = theme;
  if (persist) {
    try {
      window.localStorage.setItem(STORE, theme);
    } catch {
      // запомнить не смогли — тема всё равно применена
    }
  }
  return theme;
}

/** Ставит тему при старте: сохранённый выбор важнее системного. */
export function initTheme(): Theme {
  return applyTheme(readStored() ?? systemTheme());
}

/** Переключает тему и запоминает выбор. */
export function toggleTheme(): Theme {
  return applyTheme(currentTheme() === 'dark' ? 'light' : 'dark', true);
}

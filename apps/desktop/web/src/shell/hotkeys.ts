/**
 * Хоткеи каркаса (план §2, «Хоткеи»): чистая функция «событие → действие».
 *
 * Модуль не знает ни про DOM, ни про `app.ts` — он только сопоставляет поля
 * `KeyboardEvent` с действием. Это позволяет тестировать раскладку хоткеев
 * без браузера (tests/hotkeys.test.ts), а сам обработчик в `app.ts`
 * превращает действие в вызов.
 *
 * Раскладка (Mod = Ctrl или ⌘):
 *  * Mod+F      — поиск по сессиям (сайдбар);
 *  * Mod+Tab    — следующая вкладка;
 *  * Mod+Shift+Tab — предыдущая вкладка;
 *  * Mod+T      — новая сессия (диалог: папка + профиль агента, §2);
 *  * Mod+W      — закрыть текущую панель (сессия живёт в демоне, §2);
 *  * Mod+K      — быстрый переключатель сессий;
 *  * Mod+\      — сплит активной панели и обратно (шаг 2 MVP §2, «один сплит»);
 *  * Mod+P      — панель плана `plan.md` (шаг 5e MVP §5e).
 *
 * Alt-сочетания не перехватываются: Alt+Tab принадлежит ОС, а Alt-буквы
 * зарезервированы под меню/спецсимволы. `event.key` приходит в разном
 * регистре (с Shift — верхний), поэтому сравнение идёт по `toLowerCase`.
 */

/** Действие по хоткею; `null` — событие не наше, пусть живёт дальше. */
export type HotkeyAction =
  | 'search'
  | 'next-tab'
  | 'prev-tab'
  | 'close-tab'
  | 'switcher'
  | 'new-session'
  | 'split-toggle'
  | 'plan-panel';

/** Минимальная форма `KeyboardEvent`, которой достаточно для сопоставления. */
export interface HotkeyEvent {
  ctrlKey: boolean;
  metaKey: boolean;
  shiftKey: boolean;
  altKey: boolean;
  key: string;
}

/**
 * Сопоставляет событие с действием. Чистая: без DOM, без состояния.
 *
 * Порядок проверок не важен — сочетания не пересекаются, но Shift+Tab
 * разбирается раньше одиночных букв, чтобы `Shift` не «съел» ни одно
 * буквенное сочетание (Mod+Shift+F — не наш хоткей).
 */
export function hotkeyAction(event: HotkeyEvent): HotkeyAction | null {
  const mod = event.ctrlKey || event.metaKey;
  if (!mod) return null;
  if (event.altKey) return null;
  const key = event.key.toLowerCase();
  if (event.shiftKey) {
    return key === 'tab' ? 'prev-tab' : null;
  }
  switch (key) {
    case 'f':
      return 'search';
    case 'w':
      return 'close-tab';
    case 'k':
      return 'switcher';
    case 't':
      return 'new-session';
    case 'tab':
      return 'next-tab';
    case '\\':
      return 'split-toggle';
    case 'p':
      return 'plan-panel';
    default:
      return null;
  }
}

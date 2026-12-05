/**
 * Быстрый переключатель сессий (план §2, «Хоткеи», Mod+K).
 *
 * Оверлей — нативный `<dialog>` + `showModal()`: браузер сам даёт семантику
 * `role=dialog`/`aria-modal`, фокус-трап, top-layer, закрытие по Esc и возврат
 * фокуса на прежний элемент (терминал активной панели). Ручной фокус-трап и
 * свои `role`/`aria-modal` не пишутся — нативный модал уже всё это делает
 * (гайд modern-web-guidance/dialog: «DON'T add role=dialog, aria-modal, a
 * manual focus trap … to a native modal»).
 *
 * Чистые функции (`toSwitcherItems`, `filterSwitcherItems`, `cycleIndex`)
 * не знают про DOM и тестируются отдельно (tests/switcher.test.ts);
 * `createSwitcher` — DOM-контроллер в стиле `tree.ts`: принимает только
 * колбэки, вставляет текст через `textContent`.
 */

import type { Session, SessionId, WorkspaceSnapshot } from '../contracts';
import { firstLine, formatTime, sessionTone, statusLabel, type StatusTone } from './tree';

/** Строка свитчера: всё, что нужно нарисовать, без знания про DOM/IPC. */
export interface SwitcherItem {
  sessionId: SessionId;
  name: string;
  preview: string;
  project: string;
  time: string;
  tone: StatusTone;
  /** Текстовая метка статуса («работает»/«простой»…) — a11y: не только цветом. */
  status: string;
  /** Панель этой сессии уже открыта (маркер «открыта»). */
  open: boolean;
  updatedAtMs: number;
}

/**
 * Плоский список корневых сессий снимка (дети не попадают, И2), свежие сверху.
 * Папка берётся по имени проекта; `isOpen` подсвечивает уже открытые панели.
 */
export function toSwitcherItems(
  snapshot: WorkspaceSnapshot,
  isOpen: (sessionId: SessionId) => boolean = () => false,
): SwitcherItem[] {
  const projectNames = new Map(snapshot.projects.map((project) => [project.id, project.name]));
  const items: SwitcherItem[] = [];
  for (const session of snapshot.sessions) {
    if (session.identity.kind !== 'Root') continue;
    items.push({
      sessionId: session.id,
      name: session.display_name,
      preview: firstLine(session.preview),
      project: projectNames.get(session.project_id) ?? session.project_id,
      time: formatTime(session.updated_at_ms),
      tone: sessionTone(session),
      status: statusLabel(session.status.status),
      open: isOpen(session.id),
      updatedAtMs: session.updated_at_ms,
    });
  }
  items.sort((a, b) => b.updatedAtMs - a.updatedAtMs);
  return items;
}

/** Фильтр по подстроке имени/превью/папки; порядок входа (свежие сверху) сохраняется. */
export function filterSwitcherItems(items: SwitcherItem[], term: string): SwitcherItem[] {
  const needle = term.trim().toLowerCase();
  if (needle === '') return items;
  return items.filter((item) =>
    `${item.name}\n${item.preview}\n${item.project}`.toLowerCase().includes(needle),
  );
}

/**
 * Индекс с заворотом по кругу (используется и стрелками свитчера, и
 * Ctrl+Tab во вкладках). Пустой список — `-1`; если активного нет
 * (`index < 0` или за границей), шаг считается от начала: `0 + delta`.
 */
export function cycleIndex(index: number, count: number, delta: number): number {
  if (count === 0) return -1;
  const base = index < 0 || index >= count ? 0 : index;
  return (((base + delta) % count) + count) % count;
}

/** Обработчики свитчера. */
export interface SwitcherHandlers {
  /** Выбор сессии (Enter/клик): открыть или сфокусировать существующую панель. */
  onPick: (sessionId: SessionId) => void;
  /** Закрыт (Esc/клик по строке/`close()`); фокус уже вернул нативный диалог. */
  onClose?: () => void;
}

/** Управление свитчером: то, что нужно вызвать из `shell/app.ts`. */
export interface SwitcherController {
  readonly element: HTMLDialogElement;
  /** Открыть на списке сессий (фильтр сбрасывается, курсор — на первую). */
  open(items: SwitcherItem[]): void;
  /** Заменить список, пока свитчер открыт (пришёл board-снапшот). */
  update(items: SwitcherItem[]): void;
  close(): void;
  isOpen(): boolean;
  destroy(): void;
}

/** Счётчик инстансов: id внутри диалога обязаны быть уникальны на документ. */
let nextInstanceId = 0;

/** Рисует свитчер; `element` нужно добавить в DOM (делает `app.ts`). */
export function createSwitcher(handlers: SwitcherHandlers): SwitcherController {
  const instanceId = (nextInstanceId += 1);
  const titleId = `switcher-title-${instanceId}`;
  const listId = `switcher-list-${instanceId}`;

  const dialog = document.createElement('dialog');
  dialog.className = 'switcher';
  dialog.dataset['testid'] = 'switcher';
  dialog.setAttribute('aria-labelledby', titleId);

  const title = document.createElement('h1');
  title.id = titleId;
  title.className = 'switcher__title';
  title.textContent = 'Переключить сессию';

  const input = document.createElement('input');
  input.type = 'search';
  input.className = 'switcher__input';
  input.placeholder = 'Фильтр по имени, превью или папке…';
  input.setAttribute('aria-label', 'Фильтр по имени, превью или папке');
  input.setAttribute('aria-controls', listId);

  const list = document.createElement('div');
  list.className = 'switcher__list';
  list.id = listId;
  list.setAttribute('role', 'listbox');
  list.setAttribute('aria-label', 'Сессии');

  const empty = document.createElement('p');
  empty.className = 'switcher__empty';
  empty.textContent = 'Ничего не найдено — уточните фильтр или Esc, чтобы закрыть.';

  dialog.append(title, input, list, empty);
  dialog.addEventListener('keydown', (event) => {
    const key = event.key;
    if (key === 'Escape') {
      // Esc в реальном браузере нативно закрывает модал; здесь — то же самое
      // детерминированно (happy-dom не эмитит `cancel` сам).
      event.preventDefault();
      controller.close();
      return;
    }
    if (key === 'ArrowDown' || key === 'ArrowUp') {
      event.preventDefault();
      move(key === 'ArrowDown' ? 1 : -1);
      return;
    }
    if (key === 'Enter') {
      event.preventDefault();
      pick();
    }
  });
  input.addEventListener('input', () => {
    applyFilter(input.value);
  });
  list.addEventListener('click', (event) => {
    const target = event.target instanceof Element ? event.target : null;
    const option = target?.closest<HTMLElement>('.switcher__option');
    if (option === null || option === undefined) return;
    selected = visible.findIndex((item) => item.sessionId === option.dataset['sessionId']);
    pick();
  });

  let items: SwitcherItem[] = [];
  let visible: SwitcherItem[] = [];
  let selected = 0;

  const instance = instanceId;
  const optionId = (index: number): string => `switcher-option-${instance}-${index}`;

  const span = (className: string, text: string): HTMLSpanElement => {
    const node = document.createElement('span');
    node.className = className;
    node.textContent = text;
    return node;
  };

  const renderList = (): void => {
    const desired: HTMLElement[] = [];
    visible.forEach((item, index) => {
      const option = document.createElement('div');
      option.className = 'switcher__option';
      option.id = optionId(index);
      option.dataset['sessionId'] = item.sessionId;
      option.setAttribute('role', 'option');
      const isSelected = index === selected;
      option.classList.toggle('switcher__option--selected', isSelected);
      option.setAttribute('aria-selected', isSelected ? 'true' : 'false');

      const dot = document.createElement('span');
      dot.className = `dot dot--${item.tone}`;
      // Тон — это цвет; статус обязан звучать и текстом (a11y: не только
      // цветом). Приём тот же, что в `tree.ts`: точка — `role=img` с подписью.
      dot.setAttribute('role', 'img');
      dot.setAttribute('aria-label', item.status);

      const body = document.createElement('div');
      body.className = 'switcher__option-body';
      const top = document.createElement('div');
      top.className = 'switcher__option-top';
      top.appendChild(span('switcher__option-name', item.name));
      if (item.open) top.appendChild(span('switcher__option-open', 'открыта'));
      const meta = document.createElement('div');
      meta.className = 'switcher__meta';
      meta.appendChild(span('switcher__meta-project', item.project));
      meta.appendChild(span('switcher__meta-time', item.time));
      top.appendChild(meta);
      body.appendChild(top);
      if (item.preview.length > 0) {
        body.appendChild(span('switcher__option-preview', item.preview));
      }
      option.append(dot, body);
      desired.push(option);
    });
    list.replaceChildren(...desired);
    empty.hidden = visible.length > 0;
    const current = visible[selected] ?? null;
    input.setAttribute('aria-activedescendant', current === null ? '' : optionId(selected));
    list.querySelector('.switcher__option--selected')?.scrollIntoView({ block: 'nearest' });
  };

  const applyFilter = (term: string): void => {
    visible = filterSwitcherItems(items, term);
    selected = 0;
    renderList();
  };

  const move = (delta: number): void => {
    if (visible.length === 0) return;
    selected = cycleIndex(selected, visible.length, delta);
    renderList();
  };

  const pick = (): void => {
    const item = visible[selected];
    if (item === undefined) return;
    // Сначала close(): нативный модал вернёт фокус на терминал, и только потом
    // `openSession` переактивирует панель — иначе фокус остался бы в диалоге.
    controller.close();
    handlers.onPick(item.sessionId);
  };

  const controller: SwitcherController = {
    element: dialog,
    open: (next) => {
      items = next;
      visible = next;
      selected = 0;
      input.value = '';
      renderList();
      dialog.showModal();
      input.focus();
    },
    update: (next) => {
      if (!dialog.open) return;
      items = next;
      applyFilter(input.value);
    },
    close: () => {
      if (!dialog.open) return;
      dialog.close();
      handlers.onClose?.();
    },
    isOpen: () => dialog.open,
    destroy: () => {
      if (dialog.open) dialog.close();
      dialog.remove();
    },
  };
  return controller;
}

/** Сессия по id из снимка (для `onPick` в `app.ts`); `null`, если её уже нет. */
export function findSession(snapshot: WorkspaceSnapshot, sessionId: SessionId): Session | null {
  return snapshot.sessions.find((session) => session.id === sessionId) ?? null;
}

/**
 * Новая сессия (план §2, MVP): диалог «папка + профиль агента» и сборка
 * `OpenMode::New` с полем `agent` (профили экономии, §4).
 *
 * Как и `switcher.ts`, модуль разделён на две части:
 *  * чистые функции (`buildOpenModeNew`, `recentFolders`, `filterFolders`,
 *    `profileOptions`, `packAgentNames`, `AGENT_PROFILES`) — без DOM,
 *    тестируются в tests/newsession.test.ts;
 *  * `createNewSessionDialog` — DOM-контроллер нативного `<dialog>`
 *    (фокус-трап, Esc и возврат фокуса даёт сам браузер; никаких ручных
 *    `role=dialog`/`aria-modal` — гайд modern-web-guidance/dialog).
 *
 * Диалог ничего не знает про IPC: Enter с валидными полями зовёт
 * `onStart(cwd, agent)`, а ошибка запуска (Problem из `openSession`)
 * возвращается в него через `showError` — диалог не закрывается.
 */

import type { OpenMode, Problem, WorkspaceSnapshot } from '../contracts';
import type { ProfilesListing } from '../ipc';

/**
 * Дефолтные профили экономии из `packs/default/agents/` (MVP §4):
 * orchestrator — планирует и делегирует, scout — дешёвое чтение, coder —
 * сильная модель и правки кода. Это FALLBACK: живой список приходит
 * параметром в {@link createNewSessionDialog} (`app.ts` тянет его из
 * `ipc.profilesPack()` — mock вернёт fake-пак, прод — `~/.vibe/agents`).
 */
export const AGENT_PROFILES: readonly string[] = ['orchestrator', 'scout', 'coder'];

/**
 * Чистит список профилей для селекта диалога: тримит, выкидывает пустые и
 * дубликаты. Пустой/мусорный список (и ошибка IPC в `app.ts` — тоже пустой)
 * откатывается на дефолтные {@link AGENT_PROFILES}: диалог не блокируется.
 */
export function profileOptions(profiles?: readonly string[]): readonly string[] {
  const seen = new Set<string>();
  const clean: string[] = [];
  for (const profile of profiles ?? []) {
    const name = profile.trim();
    if (name === '' || seen.has(name)) continue;
    seen.add(name);
    clean.push(name);
  }
  return clean.length > 0 ? clean : AGENT_PROFILES;
}

/**
 * Имена агентов из паков (files/agents каждого пака, шаг 4 MVP §4): в
 * порядке листинга, дубликаты между паками и пустые имена отброшены.
 * Чистая: только перелопачивает `ProfilesListing` для селекта диалога.
 */
export function packAgentNames(listing: ProfilesListing): string[] {
  const seen = new Set<string>();
  const names: string[] = [];
  for (const pack of listing.packs) {
    for (const agent of pack.agents) {
      const name = agent.name.trim();
      if (name === '' || seen.has(name)) continue;
      seen.add(name);
      names.push(name);
    }
  }
  return names;
}

/** Данные режима `New`: папка и профиль (`null` — «по умолчанию»). */
export type NewSessionMode = Extract<OpenMode, { New: unknown }>;

/**
 * Собирает `OpenMode::New` из полей диалога. Чистая: тримит ввод, пустая
 * папка — невалидна (`null`), «по умолчанию» → `agent: null`, иначе имя
 * профиля строкой (SP-3: `vibe [--agent NAME]`).
 */
export function buildOpenModeNew(cwd: string, agent: string): NewSessionMode | null {
  const folder = cwd.trim();
  if (folder === '') return null;
  const profile = agent.trim();
  return { New: { cwd: folder, agent: profile === '' ? null : profile } };
}

/**
 * Недавние папки из снимка (`projects.path`): уникальные, в порядке снимка.
 * Пустые пути не попадают — datalist без мусора.
 */
export function recentFolders(snapshot: WorkspaceSnapshot): string[] {
  const seen = new Set<string>();
  const folders: string[] = [];
  for (const project of snapshot.projects) {
    const path = project.path.trim();
    if (path === '' || seen.has(path)) continue;
    seen.add(path);
    folders.push(path);
  }
  return folders;
}

/** Фильтр подсказок папок по подстроке; пустой фильтр — весь список. */
export function filterFolders(folders: readonly string[], term: string): string[] {
  const needle = term.trim().toLowerCase();
  if (needle === '') return [...folders];
  return folders.filter((folder) => folder.toLowerCase().includes(needle));
}

/** Обработчики диалога. */
export interface NewSessionHandlers {
  /**
   * Enter/submit с валидными полями. Ошибку запуска (`Problem` из
   * `openSession`) каркас вернёт в диалог через `showError`.
   */
  onStart: (cwd: string, agent: string | null) => void;
}

/** Управление диалогом новой сессии: то, что нужно `shell/app.ts`. */
export interface NewSessionController {
  readonly element: HTMLDialogElement;
  /** Открыть: подсказки папок, поля и ошибка сбрасываются. */
  open(folders: readonly string[]): void;
  /** Показать ошибку запуска — диалог остаётся открытым. */
  showError(problem: Problem): void;
  close(): void;
  isOpen(): boolean;
  destroy(): void;
}

/** Счётчик инстансов: id внутри диалога обязаны быть уникальны на документ. */
let nextInstanceId = 0;

/**
 * Рисует диалог новой сессии; `element` добавляется в DOM в `app.ts`.
 *
 * @param handlers  — колбэк запуска;
 * @param profiles  — живой список профилей (из `ipc.profilesPack()` в
 *   `app.ts`); пустой/мусорный список — fallback на {@link AGENT_PROFILES}
 *   через {@link profileOptions}, чтобы ошибка IPC не блокировала диалог.
 */
export function createNewSessionDialog(
  handlers: NewSessionHandlers,
  profiles?: readonly string[],
): NewSessionController {
  const instanceId = (nextInstanceId += 1);
  const titleId = `newsession-title-${instanceId}`;
  const foldersId = `newsession-folders-${instanceId}`;
  const folderErrorId = `newsession-folder-error-${instanceId}`;

  const dialog = document.createElement('dialog');
  dialog.className = 'newsession';
  dialog.dataset['testid'] = 'newsession';
  dialog.setAttribute('aria-labelledby', titleId);

  const title = document.createElement('h1');
  title.id = titleId;
  title.className = 'newsession__title';
  title.textContent = 'Новая сессия';

  // Обычная форма: Enter в любом поле — submit; за закрытие отвечает контроллер,
  // а не `method="dialog"` (нужно показать ошибку, не закрываясь).
  const form = document.createElement('form');
  form.className = 'newsession__form';
  form.noValidate = true;

  const folderLabel = el('label', 'newsession__label');
  const folderLabelText = el('span', 'newsession__label-text', 'Папка');
  const folderInput = el('input', 'newsession__input');
  folderInput.type = 'text';
  folderInput.name = 'cwd';
  folderInput.setAttribute('list', foldersId);
  folderInput.setAttribute('aria-label', 'Папка новой сессии');
  folderInput.setAttribute('aria-describedby', folderErrorId);
  folderInput.placeholder = '/home/u/project';
  folderInput.autocomplete = 'off';
  folderInput.spellcheck = false;
  folderLabel.append(folderLabelText, folderInput);

  // Datalist недавних папок: и подсказка, и ручной ввод пути (план §2).
  const datalist = document.createElement('datalist');
  datalist.id = foldersId;

  const agentLabel = el('label', 'newsession__label');
  const agentLabelText = el('span', 'newsession__label-text', 'Профиль агента');
  const agentSelect = el('select', 'newsession__select');
  agentSelect.name = 'agent';
  agentSelect.setAttribute('aria-label', 'Профиль агента');
  agentSelect.append(option('', 'по умолчанию'));
  for (const profile of profileOptions(profiles)) {
    agentSelect.append(option(profile, profile));
  }
  agentLabel.append(agentLabelText, agentSelect);

  const error = el('p', 'newsession__error');
  error.id = folderErrorId;
  error.dataset['testid'] = 'newsession-error';
  // aria-live: ошибка появляется после асинхронного openSession — скринридер
  // обязан услышать её и без повторного фокуса.
  error.setAttribute('aria-live', 'polite');
  error.hidden = true;

  const hint = el('p', 'newsession__hint', 'Enter — запустить, Esc — закрыть');

  form.append(folderLabel, datalist, agentLabel, error, hint, submitButton());
  dialog.append(title, form);

  dialog.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      // Esc в реальном браузере нативно закрывает модал; здесь — то же самое
      // детерминированно (happy-dom не эмитит `cancel` сам).
      event.preventDefault();
      controller.close();
    }
  });
  form.addEventListener('submit', (event) => {
    event.preventDefault();
    const mode = buildOpenModeNew(folderInput.value, agentSelect.value);
    if (mode === null) {
      folderInput.setAttribute('aria-invalid', 'true');
      showError({ code: 'SpawnFailed', message: 'укажите папку, в которой запускать vibe', retryable: false, detail: null });
      folderInput.focus();
      return;
    }
    folderInput.setAttribute('aria-invalid', 'false');
    error.hidden = true;
    handlers.onStart(mode.New.cwd, mode.New.agent);
  });

  const showError = (problem: Problem): void => {
    error.textContent = `${problem.code}: ${problem.message}`;
    error.title = problem.detail ?? problem.message;
    error.hidden = false;
  };

  const controller: NewSessionController = {
    element: dialog,
    open: (folders) => {
      folderInput.value = '';
      agentSelect.value = '';
      folderInput.setAttribute('aria-invalid', 'false');
      error.hidden = true;
      datalist.replaceChildren(...folders.map((folder) => option(folder, folder)));
      dialog.showModal();
      folderInput.focus();
    },
    showError,
    close: () => {
      if (!dialog.open) return;
      dialog.close();
    },
    isOpen: () => dialog.open,
    destroy: () => {
      if (dialog.open) dialog.close();
      dialog.remove();
    },
  };
  return controller;
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

function option(value: string, text: string): HTMLOptionElement {
  const node = el('option');
  node.value = value;
  node.textContent = text;
  return node;
}

function submitButton(): HTMLButtonElement {
  const button = el('button', 'newsession__submit', 'Запустить');
  button.type = 'submit';
  return button;
}

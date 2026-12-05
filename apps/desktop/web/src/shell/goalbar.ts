/**
 * Плашка цели и панель плана (шаг 5e плана MVP, `docs/14-mvp-plan.md` §5e).
 *
 * Промпт профиля `orchestrator` велит агенту писать в `<cwd>/.vibe-shell/`:
 * `goal.md` (одна строка цели + критерий готовности + бюджет токенов) и
 * `plan.md` (этапы с чекбоксами). Оболочка следит за ними через
 * `ipc.workspaceFiles` (троттлинг — не чаще раза в 30 с) и:
 *
 *  * **плашка цели** — когда `goal.md` изменился (mtime), над футером
 *    появляется «Оркестратор предлагает цель: … · бюджет 300k ·
 *    [Запустить как /goal] [Изменить] [×]». Кнопка отправляет в PTY
 *    активной панели `/goal <текст>` — запускает цель сам Vibe, оболочка
 *    ничего не решает; [×] прячет до следующего изменения файла;
 *    [Изменить] — inline-редактор текста цели.
 *  * **панель плана** — узкая секция справа `.workspace`: `plan.md`
 *    с чекбоксами и прогрессом, «Обновить» + автообновление вместе с плашкой.
 *
 * Структура модуля — как у соседей (`statusbar.ts`, `usage.ts`): чистые
 * функции (`parseGoal`/`parsePlan`/`goalCommandText`) не знают про DOM и
 * тестируются отдельно; DOM-контроллеры — `createGoalbar`/`createPlanPanel`;
 * `createGoalZone` — клей для `app.ts` (троттлинг IPC, блокировка плашки
 * при открытом свитчере/диалоге/экране).
 *
 * Файлы пишет сам агент — оболочка их только читает (`workspace_files`,
 * Rust `src/workspace_files.rs`).
 */

import type { Problem, SessionId } from '../contracts';
import { asProblem, type VsIpc, type WorkspaceFiles } from '../ipc';

// ---- чистые функции --------------------------------------------------------

/** Что удалось понять из `goal.md`. */
export interface GoalParse {
  /** Первая непустая строка — сама цель (критерий готовности идёт следом). */
  line: string;
  /** Предложенный бюджет, токенов; `null` — в тексте не найден. */
  budget: number | null;
}

/**
 * Бюджет в тексте: «бюджет 300k» / «Budget: 300K» / «300к». Границу задаёт
 * негативный lookahead «не буква/цифра», а не `\b`: `\b` определён только
 * для `\w` (латиница/цифры), поэтому «150К» (кириллическая K) он не
 * признал бы концом слова. Регулярка — параметр по умолчанию: тесты
 * подставляют свою, не трогая прод-паттерн (подход `hotkeys.ts`).
 */
export const DEFAULT_BUDGET_RE = /(\d+(?:[.,]\d+)?)\s*[kк](?![\p{L}\d])/iu;

/** Первая непустая строка файла — цель; остальное (критерий, бюджет) — рядом. */
export function parseGoal(md: string, budgetRe: RegExp = DEFAULT_BUDGET_RE): GoalParse {
  const line = md
    .split('\n')
    .map((raw) => raw.trim())
    .find((trimmed) => trimmed.length > 0) ?? '';
  const match = md.match(budgetRe);
  const budget =
    match === null ? null : Math.round(parseFloat((match[1] ?? '').replace(',', '.')) * 1000);
  return { line, budget: Number.isFinite(budget) ? budget : null };
}

/** Одна строка плана: текст этапа и признак готовности. */
export interface PlanItem {
  text: string;
  done: boolean;
}

/** Разобранный `plan.md`. */
export interface PlanParse {
  items: PlanItem[];
  /** Доля готовых этапов `done / items` (`0`, если этапов нет). */
  progress: number;
}

/** Строка-этап `- [ ]` / `- [x]` (заголовки-секции в прогресс не входят). */
const CHECKBOX_RE = /^[-*]\s+\[([ xX])]\s*(.*)$/;

/**
 * Чекбоксы `plan.md`: строки `- [ ]`/`- [x]`. Заголовки и обычные строки
 * игнорируются — прогресс считается только по этапам. Чистая функция.
 */
export function parsePlan(md: string): PlanParse {
  const items: PlanItem[] = [];
  for (const raw of md.split('\n')) {
    const match = raw.match(CHECKBOX_RE);
    if (match === null) continue;
    items.push({ text: (match[2] ?? '').trim(), done: (match[1] ?? ' ') !== ' ' });
  }
  const done = items.filter((item) => item.done).length;
  return { items, progress: items.length === 0 ? 0 : done / items.length };
}

/**
 * Текст команды `/goal` для PTY. Флага бюджета у `/goal` нет (бюджет
 * меняется через `/goal edit` — проверено по скиллу vibe-cli), поэтому
 * бюджет дописывается в текст цели: Vibe хранит objective как есть,
 * пользователь поправит цифру через `/goal edit`, если что.
 */
export function goalCommandText(line: string, budget: number | null): string {
  const trimmed = line.trim();
  return budget === null ? `/goal ${trimmed}` : `/goal ${trimmed} (бюджет ${budget} токенов)`;
}

/** Бюджет для подписи в плашке: `300000` → `300k`. */
export function formatBudget(budget: number): string {
  return `${Math.round(budget / 1000)}k`;
}

/** Прогресс для подписи/aria: `0.4` → `40%`. */
export function formatProgress(progress: number): string {
  return `${Math.round(progress * 100)}%`;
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

// ---- плашка цели -----------------------------------------------------------

/** Обработчики плашки цели. */
export interface GoalbarHandlers {
  /** Отправить готовую команду (с `\n`) в PTY активной панели. */
  onSend: (command: string) => void;
  /** Открыть панель плана (кнопка «План» видна при живом goal.md). */
  onOpenPlan?: () => void;
}

/** Управление плашкой: что нужно вызвать из зоны (`createGoalZone`). */
export interface GoalbarController {
  readonly element: HTMLElement;
  /**
   * Свежие файлы сессии: показать предложение цели, если `goal.md`
   * изменился (mtime отличается от скрытого/отправленного).
   */
  offer(sessionId: SessionId, files: WorkspaceFiles): void;
  /** Спрятать плашку без запоминания (смена сессии, блокировка UI). */
  clear(): void;
  dispose(): void;
}

/**
 * Плашка предложения цели над футером. Появляется только при смене mtime
 * `goal.md`; [×] и отправка запоминают текущий mtime как «обработанный» —
 * до следующего изменения файла плашка не возвращается.
 */
export function createGoalbar(handlers: GoalbarHandlers): GoalbarController {
  const bar = el('div', 'goalbar');
  bar.dataset['testid'] = 'goalbar';
  // live-область: предложение появляется редко, молчать скринридеру незачем.
  bar.setAttribute('role', 'status');
  bar.setAttribute('aria-label', 'Предложение цели от оркестратора');
  bar.hidden = true;

  const view = el('p', 'goalbar__text');
  const runButton = el('button', 'goalbar__btn goalbar__btn--run', 'Запустить как /goal');
  runButton.type = 'button';
  runButton.dataset['testid'] = 'goal-run';
  runButton.title = 'Отправить /goal <текст> в активную панель — цель запустит сам Vibe';
  const editButton = el('button', 'goalbar__btn', 'Изменить');
  editButton.type = 'button';
  editButton.dataset['testid'] = 'goal-edit';
  const planButton = el('button', 'goalbar__btn goalbar__btn--plan', 'План');
  planButton.type = 'button';
  planButton.dataset['testid'] = 'goal-plan';
  planButton.title = 'Показать plan.md (Mod+P)';
  const closeButton = el('button', 'goalbar__close', '×');
  closeButton.type = 'button';
  closeButton.dataset['testid'] = 'goal-close';
  closeButton.setAttribute('aria-label', 'Скрыть до следующего изменения goal.md');
  closeButton.title = 'Скрыть до следующего изменения goal.md';

  const actions = el('div', 'goalbar__actions');
  actions.append(runButton, editButton, planButton, closeButton);
  bar.append(view, actions);

  // Inline-редактор [Изменить]: поле с текстом цели + отправка/отмена.
  const editor = el('form', 'goalbar__editor');
  editor.hidden = true;
  const editorInput = el('input', 'goalbar__input');
  editorInput.name = 'goal';
  editorInput.type = 'text';
  editorInput.setAttribute('aria-label', 'Текст цели (команда /goal)');
  const editorSubmit = el('button', 'goalbar__btn goalbar__btn--run', 'Отправить /goal');
  editorSubmit.type = 'submit';
  const editorCancel = el('button', 'goalbar__btn', 'Отмена');
  editorCancel.type = 'button';
  editor.append(editorInput, editorSubmit, editorCancel);
  bar.appendChild(editor);

  /** mtime, который пользователь уже видел/обработал — по сессиям. */
  const handledMtime = new Map<SessionId, number>();
  /** Текущее предложение (для кнопок и редактора). */
  let current: { sessionId: SessionId; line: string; budget: number | null; mtimeMs: number } | null =
    null;

  const hide = (): void => {
    bar.hidden = true;
    editor.hidden = true;
    view.hidden = false;
    actions.hidden = false;
  };

  const send = (line: string): void => {
    if (current === null) return;
    // Команда уходит целиком, с переводом строки — как будто её ввели.
    handlers.onSend(`${goalCommandText(line, current.budget)}\n`);
    // Отправили — этот mtime больше не «новый».
    handledMtime.set(current.sessionId, current.mtimeMs);
    hide();
  };

  runButton.addEventListener('click', () => {
    if (current !== null) send(current.line);
  });
  closeButton.addEventListener('click', () => {
    if (current !== null) handledMtime.set(current.sessionId, current.mtimeMs);
    hide();
  });
  planButton.addEventListener('click', () => handlers.onOpenPlan?.());
  editButton.addEventListener('click', () => {
    if (current === null) return;
    editorInput.value = current.line;
    view.hidden = true;
    actions.hidden = true;
    editor.hidden = false;
    editorInput.focus();
  });
  editorCancel.addEventListener('click', () => {
    editor.hidden = true;
    view.hidden = false;
    actions.hidden = false;
  });
  editor.addEventListener('submit', (event) => {
    event.preventDefault();
    const line = editorInput.value.trim();
    if (line.length === 0 || current === null) return;
    send(line);
  });

  const controller: GoalbarController = {
    element: bar,
    offer: (sessionId, files) => {
      // Файла нет (или ещё не писался) — предложить нечего.
      if (files.goal_md === null || files.goal_mtime_ms === 0) {
        current = null;
        hide();
        return;
      }
      const parsed = parseGoal(files.goal_md);
      if (parsed.line.length === 0) {
        current = null;
        hide();
        return;
      }
      // Тот же mtime, что уже закрыли/отправили, — молчим до изменения.
      if (handledMtime.get(sessionId) === files.goal_mtime_ms) {
        current = null;
        hide();
        return;
      }
      current = { sessionId, line: parsed.line, budget: parsed.budget, mtimeMs: files.goal_mtime_ms };
      view.replaceChildren();
      view.append(
        document.createTextNode('Оркестратор предлагает цель: '),
        el('strong', 'goalbar__line', parsed.line),
      );
      if (parsed.budget !== null) {
        view.append(document.createTextNode(' · бюджет '), el('span', 'goalbar__budget', formatBudget(parsed.budget)));
      }
      editor.hidden = true;
      view.hidden = false;
      actions.hidden = false;
      bar.hidden = false;
    },
    clear: hide,
    dispose: () => {
      bar.remove();
    },
  };
  return controller;
}

// ---- панель плана ----------------------------------------------------------

/** Управление панелью плана: что нужно вызвать из зоны/`app.ts`. */
export interface PlanPanelController {
  readonly element: HTMLElement;
  /** Открыть (и нарисовать, если файлы уже известны). */
  open(files: WorkspaceFiles | null): void;
  /** Перерисовать по свежим файлам, пока панель открыта. */
  update(files: WorkspaceFiles | null): void;
  close(): void;
  toggle(files: WorkspaceFiles | null): void;
  isOpen(): boolean;
  destroy(): void;
}

/** Обработчики панели плана. */
export interface PlanPanelHandlers {
  /** Кнопка «Обновить»: зона форсирует чтение файлов мимо троттлинга. */
  onRefresh?: () => void;
}

/**
 * Панель плана: узкая секция справа `.workspace` (как Usage, но не занимает
 * всю область — план живёт рядом с терминалом). Чекбоксы только показывают
 * состояние (их переключает сам агент в `plan.md`), прогресс — `role=meter`.
 */
export function createPlanPanel(handlers: PlanPanelHandlers = {}): PlanPanelController {
  const panel = el('aside', 'plan');
  panel.dataset['testid'] = 'plan-panel';
  panel.setAttribute('aria-label', 'План оркестратора (plan.md)');
  panel.hidden = true;

  const head = el('header', 'plan__head');
  const title = el('h2', 'plan__title', 'План');
  title.title = 'Этапы из <cwd>/.vibe-shell/plan.md — их пишет оркестратор';
  const refreshButton = el('button', 'plan__refresh', 'Обновить');
  refreshButton.type = 'button';
  refreshButton.dataset['testid'] = 'plan-refresh';
  refreshButton.title = 'Перечитать plan.md сейчас';
  const closeButton = el('button', 'plan__close', '×');
  closeButton.type = 'button';
  closeButton.dataset['testid'] = 'plan-close';
  closeButton.setAttribute('aria-label', 'Закрыть панель плана');
  head.append(title, refreshButton, closeButton);

  const meter = el('div', 'plan__progress');
  meter.dataset['testid'] = 'plan-progress';
  meter.setAttribute('role', 'meter');
  meter.setAttribute('aria-label', 'Прогресс плана');
  meter.setAttribute('aria-valuemin', '0');
  meter.setAttribute('aria-valuemax', '100');
  const meterFill = el('span', 'plan__progress-fill');
  const meterText = el('span', 'plan__progress-text');
  meter.append(meterFill, meterText);

  const list = el('ul', 'plan__items');
  list.dataset['testid'] = 'plan-items';
  list.setAttribute('role', 'list');
  list.setAttribute('aria-label', 'Этапы плана');

  const empty = el('p', 'plan__empty', 'Оркестратор ещё не написал plan.md — этапы появятся после первого чекпойнта.');

  panel.append(head, meter, list, empty);

  const render = (files: WorkspaceFiles | null): void => {
    const md = files?.plan_md ?? null;
    const parsed = md === null ? null : parsePlan(md);
    if (parsed === null) {
      list.replaceChildren();
      list.hidden = true;
      meter.hidden = true;
      empty.hidden = false;
      return;
    }
    empty.hidden = true;
    meter.hidden = false;
    const percent = Math.round(parsed.progress * 100);
    const doneCount = parsed.items.filter((item) => item.done).length;
    meter.setAttribute('aria-valuenow', String(percent));
    meter.setAttribute(
      'aria-valuetext',
      `${doneCount} из ${parsed.items.length} этапов готово (${formatProgress(parsed.progress)})`,
    );
    meterFill.style.width = `${percent}%`;
    meterText.textContent = `${doneCount}/${parsed.items.length} · ${formatProgress(parsed.progress)}`;

    list.replaceChildren(
      ...parsed.items.map((item) => {
        const row = el('li', `plan__item${item.done ? ' plan__item--done' : ''}`);
        row.setAttribute('role', 'listitem');
        // Состояние — в тексте и в классе: цвет не единственный носитель (a11y).
        const box = el('span', 'plan__checkbox', item.done ? '☑' : '☐');
        box.setAttribute('aria-hidden', 'true');
        const text = el('span', 'plan__item-text', item.text);
        row.setAttribute('aria-label', `${item.done ? 'готово' : 'не готово'}: ${item.text}`);
        row.append(box, text);
        return row;
      }),
    );
    list.hidden = false;
  };

  refreshButton.addEventListener('click', () => handlers.onRefresh?.());
  closeButton.addEventListener('click', () => controller.close());

  const controller: PlanPanelController = {
    element: panel,
    open: (files) => {
      render(files);
      panel.hidden = false;
    },
    update: (files) => {
      if (panel.hidden) return;
      render(files);
    },
    close: () => {
      panel.hidden = true;
    },
    toggle: (files) => {
      if (panel.hidden) {
        render(files);
        panel.hidden = false;
      } else {
        panel.hidden = true;
      }
    },
    isOpen: () => !panel.hidden,
    destroy: () => {
      panel.remove();
    },
  };
  return controller;
}

// ---- зона цели/плана: клей для app.ts --------------------------------------

/** Настройки зоны (всё, что app.ts знает про окружение). */
export interface GoalZoneOptions {
  port: VsIpc;
  /** Отправка команды `/goal …\n` в PTY активной панели. */
  onGoalCommand: (command: string) => void;
  /**
   * Пока `true` (открыт свитчер/диалог/экран Usage/Profiles), плашка цели
   * молчит — общие оверлеи важнее; предложение вернётся на следующем board.
   */
  isUiBlocked: () => boolean;
  onProblem?: (problem: Problem) => void;
  /** Инжектируемые часы (тесты); по умолчанию — `Date.now()`. */
  now?: () => number;
  /** Троттлинг `workspaceFiles`, мс (по умолчанию 30 с — §5e). */
  fetchIntervalMs?: number;
}

/** Зона цели/плана: монтируется в `app.ts`, живёт на `vs://board`. */
export interface GoalZone {
  /** Плашка цели (над футером; `position: fixed` — секция 11 стилей). */
  readonly goalbarElement: HTMLElement;
  /** Панель плана (боковая секция `.workspace`, справа). */
  readonly planElement: HTMLElement;
  /** На `vs://board`: активная сессия панелей (владелец — `app.ts`). */
  refresh(sessionId: SessionId | null): void;
  /** Mod+P и кнопка «План»: открыть/закрыть панель плана. */
  togglePlan(): void;
  dispose(): void;
}

/**
 * Склейка: троттлинг `ipc.workspaceFiles` (не чаще раза в
 * `fetchIntervalMs` на сессию; смена сессии читается сразу), сравнение
 * mtime, раздача файлов плашке и панели плана. Ошибки `NotFound` —
 * нормальная гонка жизни доски (панель `New` под синтетическим ключом,
 * сессию закрыл другой процесс): они молча прячут плашку.
 */
export function createGoalZone(options: GoalZoneOptions): GoalZone {
  const { port } = options;
  const now = options.now ?? ((): number => Date.now());
  const fetchIntervalMs = options.fetchIntervalMs ?? 30_000;

  const goalbar = createGoalbar({
    onSend: options.onGoalCommand,
    onOpenPlan: () => zone.togglePlan(),
  });
  const planPanel = createPlanPanel({
    onRefresh: () => {
      // «Обновить» в панели плана: читаем мимо троттлинга, но только когда
      // есть чья рабочая область (панель можно открыть и без сессии).
      if (currentSessionId !== null) void fetch(currentSessionId, true);
    },
  });

  /** Последнее чтение по сессии (для троттлинга) и кэш файлов. */
  const fetchedAt = new Map<SessionId, number>();
  const cache = new Map<SessionId, WorkspaceFiles>();
  let currentSessionId: SessionId | null = null;

  const applyFiles = (sessionId: SessionId, files: WorkspaceFiles): void => {
    cache.set(sessionId, files);
    // Медленный ответ старой сессии не должен всплывать поверх новой:
    // предлагаем цель и перерисовываем план только активной сессии.
    if (sessionId !== currentSessionId) return;
    if (options.isUiBlocked()) {
      goalbar.clear();
    } else {
      goalbar.offer(sessionId, files);
    }
    planPanel.update(files);
  };

  const fetch = async (sessionId: SessionId, force: boolean): Promise<void> => {
    const last = fetchedAt.get(sessionId) ?? Number.NEGATIVE_INFINITY;
    if (!force && now() - last < fetchIntervalMs) return;
    // Отметка ставится ДО await: пока чтение в полёте, повторные board-тики
    // по той же сессии не должны запускать второе (троттлинг по старту).
    fetchedAt.set(sessionId, now());
    try {
      const files = await port.workspaceFiles(sessionId);
      applyFiles(sessionId, files);
    } catch (error) {
      const problem = asProblem(error);
      // NotFound — сессии нет в снимке (New-панель, чужой процесс закрыл):
      // не ошибка, просто предложения цели быть не может. Остальное — в статусбар.
      if (problem.code !== 'NotFound') options.onProblem?.(problem);
      if (sessionId === currentSessionId) goalbar.clear();
    }
  };

  const zone: GoalZone = {
    goalbarElement: goalbar.element,
    planElement: planPanel.element,
    refresh: (sessionId) => {
      if (sessionId === null) {
        currentSessionId = null;
        goalbar.clear();
        return;
      }
      const changed = currentSessionId !== sessionId;
      currentSessionId = sessionId;
      // Внутри троттлинга: файлы те же, но блокировка могла смениться —
      // переигрываем видимость плашки из кэша.
      if (!changed && now() - (fetchedAt.get(sessionId) ?? Number.NEGATIVE_INFINITY) < fetchIntervalMs) {
        const cached = cache.get(sessionId) ?? null;
        if (cached === null) return;
        if (options.isUiBlocked()) goalbar.clear();
        else goalbar.offer(sessionId, cached);
        return;
      }
      void fetch(sessionId, false);
    },
    togglePlan: () => {
      if (planPanel.isOpen()) {
        planPanel.close();
        return;
      }
      const files = currentSessionId === null ? null : cache.get(currentSessionId) ?? null;
      planPanel.open(files);
      // Панель открыли до первого чтения — читаем сейчас (мимо троттлинга),
      // иначе она висела бы пустой до ближайшего обновления кэша.
      if (currentSessionId !== null && !cache.has(currentSessionId)) {
        void fetch(currentSessionId, true);
      }
    },
    dispose: () => {
      goalbar.dispose();
      planPanel.destroy();
      fetchedAt.clear();
      cache.clear();
    },
  };
  return zone;
}

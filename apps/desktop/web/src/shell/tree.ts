/**
 * Дерево «папка → сессии» (T26, роль WEB-SHELL).
 *
 * Правила из плана:
 *  * **И2**: в дереве папок только корневые сессии. Дети живут в
 *    `subagent_ids` родителя и показываются панелью вложений (T39), а не здесь.
 *    Дети есть в `snapshot.sessions` — значит фильтр обязателен, а не «STORE не
 *    пришлёт».
 *  * **Риск R-3**: `blocked` не выводится из файлов никогда; точка «ждёт
 *    ответа» рисуется только по статусу с живым источником, а если источник
 *    эвристический — в подписи видно «эвристика».
 *  * Ленивое раскрытие: строки сессий создаются в момент раскрытия папки, а не
 *    при первичной отрисовке (110 сессий на этой машине должны открываться
 *    мгновенно).
 *  * §2 плана MVP: внутри папки сессии отсортированы по последней активности
 *    (свежие сверху), время — относительное («5 мин назад», меняется не чаще
 *    раза в 30 с, без таймера), токены — компактный счётчик, `null` — прочерк,
 *    плюс бейдж профиля агента из `meta.agent_name`.
 *  * Клик по сессии — `onOpenSession`; сама вкладка/панель — дело T33.
 *
 * Модуль не импортирует `@xterm/*` и не знает про `ipc.ts`: он получает
 * `WorkspaceSnapshot` и колбэки. Текст вставляется только через `textContent`
 * (никакого `innerHTML` с данными из `~/.vibe`).
 */

import type {
  ObservedStatus,
  Project,
  Session,
  SessionStatus,
  StatusSource,
  Tokens,
  WorkspaceSnapshot,
} from '../contracts';

/** Тон статуса для точки/счётчика. */
export type StatusTone = 'blocked' | 'running' | 'failed' | 'exited' | 'idle' | 'unknown';

/** Тон по статусу сессии. */
export function statusTone(status: SessionStatus): StatusTone {
  if (typeof status === 'string') {
    switch (status) {
      case 'Idle':
        return 'idle';
      case 'Unknown':
        return 'unknown';
      default:
        return 'unknown';
    }
  }
  if ('Running' in status) return 'running';
  if ('Blocked' in status) return 'blocked';
  if ('Failed' in status) return 'failed';
  if ('Exited' in status) return 'exited';
  return 'unknown';
}

/** Короткая подпись статуса для `title`. */
export function statusLabel(status: SessionStatus): string {
  if (typeof status === 'string') return status === 'Idle' ? 'простой' : 'нет данных';
  if ('Running' in status) return 'работает';
  if ('Blocked' in status) return status.Blocked.kind === 'Permission' ? 'ждёт разрешения' : 'ждёт ответа';
  if ('Failed' in status) return `ошибка: ${status.Failed.message}`;
  const exit = 'Exited' in status ? status.Exited : { code: null, signal: null };
  return exit.signal !== null
    ? `убит сигналом ${exit.signal}`
    : `завершён (код ${exit.code ?? '—'})`;
}

/** Подпись источника статуса: человек должен видеть, откуда данные (риск R-3). */
export function sourceLabel(source: StatusSource): string {
  switch (source) {
    case 'Osc7501':
      return 'OSC 7501';
    case 'WindowTitle':
      return 'заголовок окна (эвристика)';
    case 'ScreenHeuristic':
      return 'экран (эвристика)';
    case 'FileSummary':
      return 'файл сессии';
    case 'Rpc':
      return 'RPC';
    case 'PaneExit':
      return 'выход панели';
    default:
      return 'источник неизвестен';
  }
}

/** Первая непустая строка (превью в дереве — одна строка). */
export function firstLine(text: string): string {
  for (const line of text.split('\n')) {
    const trimmed = line.trim();
    if (trimmed.length > 0) return trimmed;
  }
  return '';
}

/** Токены компактно; `null` (частое дело, факт §1) — честный «—». */
export function formatTokens(tokens: Tokens | null): string {
  if (tokens === null) return '—';
  const total = tokens.total;
  if (total >= 1_000_000) return `${(total / 1_000_000).toFixed(1)}M t`;
  if (total >= 1_000) return `${(total / 1_000).toFixed(1)}k t`;
  return `${total} t`;
}

/** Тон сессии с учётом источника (эвристика помечается отдельно). */
export function sessionTone(session: Session): StatusTone {
  return statusTone(session.status.status);
}

/** `true`, если статус получен догадкой (заголовок/экран). */
export function isHeuristic(status: ObservedStatus): boolean {
  return status.source === 'WindowTitle' || status.source === 'ScreenHeuristic';
}

/** Счётчики папки: считаются по тем сессиям, которые реально в дереве. */
export interface ProjectCounters {
  total: number;
  blocked: number;
  running: number;
  failed: number;
  idle: number;
  unknown: number;
  /** Сумма `subagent_ids` — «N вложений» у папки (дети в дерево не попадают, И2). */
  subagents: number;
}

/** Узел дерева: папка и её корневые сессии. */
export interface TreeProjectNode {
  project: Project;
  sessions: Session[];
  counters: ProjectCounters;
}

const emptyCounters = (): ProjectCounters => ({
  total: 0,
  blocked: 0,
  running: 0,
  failed: 0,
  idle: 0,
  unknown: 0,
  subagents: 0,
});

function countInto(counters: ProjectCounters, session: Session): void {
  counters.total += 1;
  counters.subagents += session.subagent_ids.length;
  const tone = sessionTone(session);
  switch (tone) {
    case 'blocked':
      counters.blocked += 1;
      return;
    case 'running':
      counters.running += 1;
      return;
    case 'failed':
    case 'exited':
      counters.failed += 1;
      return;
    case 'idle':
      counters.idle += 1;
      return;
    default:
      counters.unknown += 1;
      return;
  }
}

/**
 * Модель дерева: папки в порядке снимка (сортировку делает STORE, T07), сессии —
 * в порядке `project.session_ids`; порядок показа (по активности, §2 MVP)
 * наводит `sortSessions` при отрисовке, модель остаётся зеркалом снимка.
 * Дети (`identity.kind === 'Subagent'`) отбрасываются, даже если ошибочно
 * попали в `session_ids` (И2).
 */
export function buildTreeModel(snapshot: WorkspaceSnapshot): TreeProjectNode[] {
  const byId = new Map<string, Session>();
  for (const session of snapshot.sessions) byId.set(session.id, session);

  return snapshot.projects.map((project) => {
    const sessions: Session[] = [];
    const counters = emptyCounters();
    for (const id of project.session_ids) {
      const session = byId.get(id);
      if (session === undefined) continue;
      if (session.identity.kind !== 'Root') continue;
      sessions.push(session);
      countInto(counters, session);
    }
    return { project, sessions, counters };
  });
}

/** Обработчики дерева. */
export interface TreeHandlers {
  /** Клик/Enter по сессии: открыть панель (`open_session` в `Resume`). */
  onOpenSession: (session: Session) => void;
  /** Раскрытие/сворачивание папки (для запоминания состояния в CORE/state.json). */
  onToggleProject?: (projectId: string, expanded: boolean) => void;
  /** Открыта ли сессия (подсветка строки); вызывается при отрисовке и клике. */
  isOpen?: (sessionId: string) => boolean;
}

/** Настройки отрисовки. */
export interface TreeOptions {
  /** Раскрыть эти папки сразу (`ProjectId[]`). */
  expanded?: string[];
}

/** Управление деревом: то, что нужно вызвать из `shell/app.ts`. */
export interface TreeController {
  readonly element: HTMLElement;
  readonly model: TreeProjectNode[];
  expand(projectId: string): void;
  collapse(projectId: string): void;
  toggle(projectId: string): void;
  expandAll(): void;
  collapseAll(): void;
  isExpanded(projectId: string): boolean;
  select(sessionId: string | null): void;
  /** Перерисовать по новому снимку, сохранив раскрытие и выделение. */
  update(snapshot: WorkspaceSnapshot): void;
  /** DOM-строка сессии (после раскрытия папки), иначе `null`. */
  rowFor(sessionId: string): HTMLElement | null;
  /** Фильтр по подстроке имени/превью; пустая строка снимает фильтр. */
  setFilter(term: string): void;
  destroy(): void;
}

/** Порог, с которого папка получает подзаголовки времени (иначе это шум). */
const GROUP_THRESHOLD = 4;

/** `HH:MM` в локальной зоне — как в макете (строка сессии, вторая линия). */
export function formatTime(ms: number): string {
  const date = new Date(ms);
  const hh = String(date.getHours()).padStart(2, '0');
  const mm = String(date.getMinutes()).padStart(2, '0');
  return `${hh}:${mm}`;
}

/** Группа свежести сессии по `updated_at_ms` (правило: сегодня / вчера / старше). */
export function freshnessGroup(updatedAtMs: number, nowMs: number = Date.now()): string {
  const startOfToday = new Date(nowMs);
  startOfToday.setHours(0, 0, 0, 0);
  const today = startOfToday.getTime();
  if (updatedAtMs >= today) return 'сегодня';
  if (updatedAtMs >= today - 86_400_000) return 'вчера';
  return 'старше';
}

/**
 * Сортировка сессий внутри папки по последней активности: свежие сверху
 * (`updated_at_ms` по убыванию, §2 плана MVP). Чистая: вход не мутируется,
 * порядок равных оставляет стабильным (снимок STORE не переназначает строки).
 */
export function sortSessions(sessions: Session[]): Session[] {
  return [...sessions].sort((a, b) => b.updated_at_ms - a.updated_at_ms);
}

/**
 * Шаг порога повторного рендера относительного времени: подпись «5 мин назад»
 * в строке меняется не чаще раза в 30 с, сколько бы board-событий ни пришло.
 * Квантование `now` этим шагом даёт это без таймера и без состояния на строку.
 */
export const RELATIVE_TIME_STEP_MS = 30_000;

/** Порог «N дн назад»: старше недели время уже не «относительное», а дата. */
const RELATIVE_DAYS_LIMIT = 7;

/** «Сейчас», квантованный шагом {@link RELATIVE_TIME_STEP_MS} (см. комментарий выше). */
function nowStep(): number {
  return Math.floor(Date.now() / RELATIVE_TIME_STEP_MS) * RELATIVE_TIME_STEP_MS;
}

/** Дата `ДД.ММ` в локальной зоне; для чужих годов — `ДД.ММ.ГГГГ`. */
export function formatShortDate(ms: number, nowMs: number): string {
  const date = new Date(ms);
  const day = String(date.getDate()).padStart(2, '0');
  const month = String(date.getMonth() + 1).padStart(2, '0');
  const year = String(date.getFullYear());
  if (year === String(new Date(nowMs).getFullYear())) return `${day}.${month}`;
  return `${day}.${month}.${year}`;
}

/**
 * Относительное время последней активности (§2 плана MVP): «только что»,
 * «5 мин назад», «3 ч назад», «2 дн назад», для старых — дата. `now` injected,
 * чтобы тесты жили без часов; рендер передаёт квантованный `nowStep()`.
 */
export function formatRelativeTime(updatedAtMs: number, nowMs: number): string {
  const deltaMs = nowMs - updatedAtMs;
  // Будущее (перевод часов, дрейф) читается как «только что», а не как мусор.
  if (deltaMs < 60_000) return 'только что';
  const minutes = Math.floor(deltaMs / 60_000);
  if (minutes < 60) return `${minutes} мин назад`;
  const hours = Math.floor(deltaMs / 3_600_000);
  if (hours < 24) return `${hours} ч назад`;
  const days = Math.floor(deltaMs / 86_400_000);
  if (days < RELATIVE_DAYS_LIMIT) return `${days} дн назад`;
  return formatShortDate(updatedAtMs, nowMs);
}

function groupHead(label: string, count: number): HTMLElement {
  const head = document.createElement('div');
  head.className = 'tree__grouphead';
  const text = span('tree__grouphead-label', label);
  const num = span('tree__grouphead-n', String(count));
  head.append(text, num);
  return head;
}

function span(className: string, text: string): HTMLSpanElement {
  const element = document.createElement('span');
  element.className = className;
  element.textContent = text;
  return element;
}

/**
 * Рисует дерево в `container` (содержимое контейнера заменяется).
 * Папки свёрнуты по умолчанию: сессии создаются при раскрытии (лениво).
 */
export function renderTree(
  container: HTMLElement,
  snapshot: WorkspaceSnapshot,
  handlers: TreeHandlers,
  options: TreeOptions = {},
): TreeController {
  const root = document.createElement('div');
  root.className = 'tree';
  root.setAttribute('role', 'tree');
  root.dataset['testid'] = 'tree';

  const expanded = new Set<string>(options.expanded ?? []);
  const sections = new Map<string, HTMLElement>();
  const rows = new Map<string, HTMLElement>();
  const rowData = new Map<string, Session>();
  const renderedFor = new Map<string, TreeProjectNode>();
  let model: TreeProjectNode[] = [];
  let selected: string | null = null;
  let filter = '';
  let current: WorkspaceSnapshot = snapshot;
  let destroyed = false;

  const markSelection = (): void => {
    for (const [id, row] of rows) {
      const isSelected = id === selected;
      row.classList.toggle('session--selected', isSelected);
      row.setAttribute('aria-selected', isSelected ? 'true' : 'false');
      row.tabIndex = isSelected ? 0 : -1;
    }
  };

  // D13 (docs/13 §2.1): строка = shell (слушатели, фокус) + fill (дети). Shell
  // переиспользуется между снимками, поэтому фокус не падает при board-апдейте.
  const buildRowShell = (session: Session): HTMLElement => {
    const row = document.createElement('div');
    row.className = 'session';
    row.setAttribute('role', 'treeitem');
    row.dataset['sessionId'] = session.id;
    row.tabIndex = -1;
    row.addEventListener('click', () => {
      const current = rowData.get(session.id) ?? session;
      selected = current.id;
      markSelection();
      handlers.onOpenSession(current);
    });
    row.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'Enter' || event.key === ' ') {
        event.preventDefault();
        row.click();
      }
    });
    return row;
  };

  const fillRow = (row: HTMLElement, session: Session): void => {
    const tone = sessionTone(session);
    const dot = document.createElement('span');
    dot.className = `dot dot--${tone}`;
    const heuristic = isHeuristic(session.status) ? ', эвристика' : '';
    const label = `${statusLabel(session.status.status)} · ${sourceLabel(session.status.source)}${heuristic}`;
    dot.title = label;
    // D12 (docs/13 §2.1): статус доступен скринридеру, не только цветом/мышью.
    dot.setAttribute('role', 'img');
    dot.setAttribute('aria-label', label);

    const body = document.createElement('div');
    body.className = 'session__body';

    const top = document.createElement('div');
    top.className = 'session__top';
    top.appendChild(span('session__name', session.display_name));
    if (session.pinned) top.appendChild(span('session__pin', '●'));
    const meta = document.createElement('div');
    meta.className = 'session__meta';
    // Бейдж профиля агента (§2 MVP): существующий класс `badge`, новых стилей нет;
    // `agent_name` обнуляемый (факт §1) — пустая строка бейдж не рисует.
    const agent = (session.meta.agent_name ?? '').trim();
    if (agent.length > 0) {
      const agentBadge = span('badge badge--subagents', agent);
      agentBadge.title = `профиль агента: ${agent}`;
      meta.appendChild(agentBadge);
    }
    meta.appendChild(span('session__model', session.meta.active_model ?? '—'));
    // Факт §1: tokens часто null — в строке честный прочерк «—», а скринридер
    // слышит полное число («1540 токенов»), не расшифровывая «1.5k t» сам.
    const tokensLabel =
      session.tokens === null ? 'нет данных о токенах' : `${session.tokens.total} токенов`;
    const tokensNode = span('session__tokens', formatTokens(session.tokens));
    tokensNode.title = tokensLabel;
    tokensNode.setAttribute('aria-label', tokensLabel);
    meta.appendChild(tokensNode);
    if (session.subagent_ids.length > 0) {
      meta.appendChild(span('session__subagents', `${session.subagent_ids.length} вложений`));
    }
    // Относительное время от квантованного «сейчас»: подпись не мигает на каждом
    // board-событии, а сменяется не чаще раза в 30 с. Точное время — в `title`.
    const nowMs = nowStep();
    const timeNode = span('session__time', formatRelativeTime(session.updated_at_ms, nowMs));
    timeNode.title = `${formatShortDate(session.updated_at_ms, nowMs)} ${formatTime(session.updated_at_ms)}`;
    meta.appendChild(timeNode);
    const preview = firstLine(session.preview);
    if (preview.length > 0) {
      const previewNode = span('session__preview', preview);
      previewNode.title = session.preview;
      meta.appendChild(previewNode);
    }
    top.appendChild(meta);

    body.appendChild(top);
    row.replaceChildren(dot, body);
    row.classList.toggle('session--open', handlers.isOpen?.(session.id) === true);
  };

  const buildRow = (session: Session): HTMLElement => {
    const row = buildRowShell(session);
    fillRow(row, session);
    rowData.set(session.id, session);
    return row;
  };

  const forgetRows = (node: TreeProjectNode): void => {
    for (const session of node.sessions) {
      rows.delete(session.id);
      rowData.delete(session.id);
    }
  };

  const matches = (session: Session): boolean => {
    if (filter === '') return true;
    const haystack = `${session.display_name}\n${session.title ?? ''}\n${session.preview}`.toLowerCase();
    return haystack.includes(filter);
  };

  const renderSessions = (node: TreeProjectNode, list: HTMLElement): void => {
    if (renderedFor.get(node.project.id) === node && list.childElementCount > 0) return;
    const visible = node.sessions.filter(matches);
    // D13: строки, выпавшие из модели, убираем; остальные переиспользуем (fillRow),
    // поэтому сфокусированная строка не покидает DOM и не теряет фокус.
    const previous = renderedFor.get(node.project.id);
    if (previous !== undefined) {
      for (const session of previous.sessions) {
        if (!node.sessions.some((candidate) => candidate.id === session.id)) {
          rows.get(session.id)?.remove();
          rows.delete(session.id);
          rowData.delete(session.id);
        }
      }
    }
    const grouped = visible.length >= GROUP_THRESHOLD;
    // §2 MVP: внутри папки — по последней активности, свежие сверху, независимо
    // от порядка `session_ids` в снимке. Чистая `sortSessions` модель не мутирует;
    // подзаголовки «сегодня/вчера/старше» опираются на тот же порядок.
    const ordered = sortSessions(visible);
    const counts = new Map<string, number>();
    if (grouped) {
      for (const session of ordered) {
        const label = freshnessGroup(session.updated_at_ms);
        counts.set(label, (counts.get(label) ?? 0) + 1);
      }
    }
    const desired: Node[] = [];
    let lastGroup: string | null = null;
    for (const session of ordered) {
      if (grouped) {
        const label = freshnessGroup(session.updated_at_ms);
        if (label !== lastGroup) {
          desired.push(groupHead(label, counts.get(label) ?? 0));
          lastGroup = label;
        }
      }
      let row = rows.get(session.id) ?? null;
      if (row === null || row.parentElement !== list) {
        row = buildRow(session);
        rows.set(session.id, row);
      } else {
        fillRow(row, session);
        rowData.set(session.id, session);
      }
      desired.push(row);
    }
    // Reconcile: удаляем то, чего нет в desired; остальное двигаем insertBefore,
    // не вынимая из DOM — так фокус не слетает (синхронный move фокус сохраняет).
    const desiredSet = new Set(desired);
    for (const child of [...list.childNodes]) {
      if (!desiredSet.has(child)) child.remove();
    }
    let ref: ChildNode | null = null;
    for (let index = desired.length - 1; index >= 0; index -= 1) {
      const node = desired[index] as ChildNode;
      const before: ChildNode | null = ref === null ? list.lastChild : ref.previousSibling;
      if (before !== node) list.insertBefore(node, ref);
      ref = node;
    }
    renderedFor.set(node.project.id, node);
    markSelection();
  };

  const setExpanded = (projectId: string, value: boolean, notify: boolean): void => {
    const section = sections.get(projectId);
    if (section === undefined) return;
    const node = model.find((candidate) => candidate.project.id === projectId);
    const head = section.querySelector<HTMLButtonElement>('.tree__project-head');
    const list = section.querySelector<HTMLElement>('.tree__sessions');
    if (list === null || head === null) return;
    if (value) {
      expanded.add(projectId);
      section.dataset['expanded'] = 'true';
      head.setAttribute('aria-expanded', 'true');
      list.hidden = false;
      if (node !== undefined) renderSessions(node, list);
    } else {
      expanded.delete(projectId);
      section.dataset['expanded'] = 'false';
      head.setAttribute('aria-expanded', 'false');
      list.hidden = true;
      // Свёрнутая папка не держит строк в карте: `rowFor` не вернёт отсоединённый узел.
      if (node !== undefined) forgetRows(node);
      list.replaceChildren();
      if (node !== undefined) renderedFor.delete(node.project.id);
    }
    if (notify) handlers.onToggleProject?.(projectId, value);
  };

  // D13: секция = shell (слушатели на head) + fill (содержимое head). Shell живёт
  // между снимками, поэтому фокус на папке не падает при каждом board-событии.
  const buildSectionShell = (projectId: string): HTMLElement => {
    const section = document.createElement('section');
    section.className = 'tree__project';
    section.dataset['projectId'] = projectId;

    const head = document.createElement('button');
    head.type = 'button';
    head.className = 'tree__project-head';
    head.setAttribute('role', 'treeitem');
    head.setAttribute('aria-expanded', 'false');
    head.addEventListener('click', () => {
      setExpanded(projectId, !expanded.has(projectId), true);
    });
    head.addEventListener('keydown', (event: KeyboardEvent) => {
      if (event.key === 'ArrowRight') setExpanded(projectId, true, true);
      if (event.key === 'ArrowLeft') setExpanded(projectId, false, true);
    });

    const list = document.createElement('div');
    list.className = 'tree__sessions';
    list.setAttribute('role', 'group');
    list.hidden = true;

    section.append(head, list);
    return section;
  };

  const fillHead = (section: HTMLElement, node: TreeProjectNode): void => {
    const head = section.querySelector<HTMLButtonElement>('.tree__project-head');
    if (head === null) return;
    head.replaceChildren(span('tree__caret', '▸'), span('tree__name', node.project.name));
    if (node.project.pinned) head.appendChild(span('tree__pin', '●'));

    const badges = document.createElement('span');
    badges.className = 'tree__badges';
    if (node.counters.blocked > 0) {
      const badge = span('badge badge--blocked', String(node.counters.blocked));
      badge.title = `${node.counters.blocked} ждут ответа`;
      badges.appendChild(badge);
    }
    if (node.counters.running > 0) {
      const badge = span('badge badge--running', String(node.counters.running));
      badge.title = `${node.counters.running} работают`;
      badges.appendChild(badge);
    }
    if (node.counters.subagents > 0) {
      const badge = span('badge badge--subagents', String(node.counters.subagents));
      badge.title = `${node.counters.subagents} вложений (в дерево не попадают, И2)`;
      badges.appendChild(badge);
    }
    const total = span('badge badge--total', String(node.counters.total));
    total.title = `${node.counters.total} сессий в папке`;
    badges.appendChild(total);
    head.appendChild(badges);
    head.title = node.project.path;
  };

  const buildSection = (node: TreeProjectNode): HTMLElement => {
    const section = buildSectionShell(node.project.id);
    fillHead(section, node);
    return section;
  };

  const buildAll = (): void => {
    model = buildTreeModel(current);
    // D13: секции переиспользуются по project.id (keyed reconciliation), а не
    // пересоздаются — иначе фокус улетал каждое board-событие (раз в секунду).
    const alive = new Set(model.map((node) => node.project.id));
    for (const [projectId, section] of [...sections]) {
      if (!alive.has(projectId)) {
        const rendered = renderedFor.get(projectId);
        if (rendered !== undefined) forgetRows(rendered);
        section.remove();
        sections.delete(projectId);
        renderedFor.delete(projectId);
      }
    }
    const desired: HTMLElement[] = [];
    for (const node of model) {
      let section = sections.get(node.project.id) ?? null;
      if (section === null) {
        section = buildSection(node);
        sections.set(node.project.id, section);
      } else {
        fillHead(section, node);
      }
      desired.push(section);
    }
    const desiredSet = new Set(desired);
    for (const child of [...root.childNodes]) {
      if (!desiredSet.has(child as HTMLElement)) child.remove();
    }
    let ref: ChildNode | null = null;
    for (let index = desired.length - 1; index >= 0; index -= 1) {
      const section = desired[index] as ChildNode;
      const before: ChildNode | null = ref === null ? root.lastChild : ref.previousSibling;
      if (before !== section) root.insertBefore(section, ref);
      ref = section;
    }
    for (const projectId of [...expanded]) setExpanded(projectId, true, false);
    markSelection();
  };

  buildAll();
  container.replaceChildren(root);

  const controller: TreeController = {
    element: root,
    get model() {
      return model;
    },
    expand: (projectId) => setExpanded(projectId, true, true),
    collapse: (projectId) => setExpanded(projectId, false, true),
    toggle: (projectId) => setExpanded(projectId, !expanded.has(projectId), true),
    expandAll: () => {
      for (const node of model) setExpanded(node.project.id, true, false);
    },
    collapseAll: () => {
      for (const node of model) setExpanded(node.project.id, false, false);
    },
    isExpanded: (projectId) => expanded.has(projectId),
    select: (sessionId) => {
      selected = sessionId;
      markSelection();
    },
    update: (next) => {
      if (destroyed) return;
      current = next;
      buildAll();
    },
    rowFor: (sessionId) => rows.get(sessionId) ?? null,
    setFilter: (term) => {
      if (destroyed) return;
      filter = term.trim().toLowerCase();
      // Перерисовать раскрытые папки: строки создаются лениво, поэтому фильтр
      // применяется к тому, что уже есть в DOM, а не ко всей модели.
      for (const projectId of [...expanded]) {
        const section = sections.get(projectId);
        const list = section?.querySelector<HTMLElement>('.tree__sessions') ?? null;
        if (list === null) continue;
        list.replaceChildren();
        renderedFor.delete(projectId);
      }
      for (const projectId of [...expanded]) setExpanded(projectId, true, false);
    },
    destroy: () => {
      destroyed = true;
      rows.clear();
      rowData.clear();
      sections.clear();
      renderedFor.clear();
      root.remove();
    },
  };
  return controller;
}

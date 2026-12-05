/**
 * Каркас окна (T24/T26 + начало T33): сайдбар с деревом, область панелей с
 * таб-стрипом, строка режима.
 *
 * Здесь же — обязательства T25 по layout:
 *  * панель занимает всю правую часть (`flex: 1`, `min-height: 0`);
 *  * хост терминала получает **определённый** бокс (`position: absolute; inset: 0`),
 *    иначе `FitAddon` читает у родителя `auto`/`0` и молча ничего не делает;
 *  * fit выполняется после layout (`afterLayout`), при показе вкладки/сессии,
 *    по `ResizeObserver` на хосте (в `TerminalView`) и по `resize` окна;
 *  * вкладка «Терминал» активна по умолчанию при открытии сессии —
 *    `TabKind::Terminal.is_implemented_v01()` (план §4.1(4)); «Вложения»,
 *    «История», «Пакеты» — не v0.1 и здесь не рисуются.
 *
 * Фильтры (T34) не реализуются: в подписи только режим, здоровье и последняя
 * ошибка. Статусбар (T35, план §3) — реализован: сегменты активной сессии
 * собирает чистая функция `statusbar.ts` (модель/контекст/токены/демон/лиз).
 *
 * Хоткеи (план §2, шаг 2 MVP): Ctrl+Tab/Ctrl+Shift+Tab — цикл по открытым
 * панелям, Ctrl+W — закрыть панель (сессия продолжает жить в демоне),
 * Ctrl+K — быстрый переключатель сессий (`switcher.ts`), Ctrl+T — новая
 * сессия (`newsession.ts`: папка + профиль агента), Ctrl+F — поиск
 * в дереве. Сопоставление клавиш — чистая функция `hotkeys.ts`.
 *
 * Сплит (шаг 2 MVP §2, «один сплит»): Mod+\ или кнопка в табстрипе активной
 * панели делят её область на 2 колонки; во второй — вид ТОЙ ЖЕ сессии (И1:
 * PTY один, оба вида адресуют port-вызовы панели-владелице). Чистая логика
 * переключателя — `split.ts`; расхлопа на бэке нет — повтор убирает вид,
 * лист раскладки живёт в state.json до следующего split_pane.
 */

import type { Health, PaneId, Problem, Session, WorkspaceSnapshot } from '../contracts';
import type { Capabilities, OpenResult, VsIpc } from '../ipc';
import { asProblem } from '../ipc';
import {
  TerminalView,
  afterLayout,
  createXterm,
  restoreSnapshot,
  type TerminalFit,
  type TerminalLike,
} from '../terminal';
import {
  brandLogo,
  clockIcon,
  contextIcon,
  moonIcon,
  searchIcon,
  sunIcon,
} from './icons';
import { hotkeyAction } from './hotkeys';
import { createNewSessionDialog, packAgentNames, recentFolders } from './newsession';
import { renderTree, type TreeController } from './tree';
import { initTheme, currentTheme, toggleTheme } from './theme';
import { createSwitcher, cycleIndex, findSession, toSwitcherItems } from './switcher';
import { buildStatusSegments, renderStatusbar } from './statusbar';
import { createUsageScreen } from './usage';
import { createProfilesScreen } from './profiles';
import { nextSplitToggle } from './split';
import { createGoalZone } from './goalbar';
import { createAdvisor } from './advisor';
import { pickEmptyState, type EmptyState } from './emptystate';
import { planRestore, type RestoreItem } from './restore';

/** Что даёт фабрика терминала: xterm + fit (+ размер бокса для диагностики). */
export interface TerminalFactoryHandle {
  terminal: TerminalLike;
  fit: TerminalFit;
  dispose(): void;
  size?: () => { rows: number; cols: number };
}

/** Настройки фабрики: куда xterm должен отдать текст из буфера обмена. */
export interface TerminalFactoryOptions {
  /**
   * Вставка из буфера (Ctrl+Shift+V). Текст обязан пройти через
   * `TerminalView.paste()` — только он заворачивает в bracketed paste,
   * если TUI включил `?2004`.
   */
  onPasteText?: (text: string) => void;
}

/** Фабрика терминала; в тестах подменяется, в проде — {@link createXterm}. */
export type TerminalFactory = (host: HTMLElement, options: TerminalFactoryOptions) => TerminalFactoryHandle;

/** Настройки каркаса. */
export interface AppOptions {
  createTerminal?: TerminalFactory;
  /**
   * Dev-удобство: сразу открыть первую «спокойную» сессию (`VITE_VS_AUTOOPEN=1`).
   *
   * Нужно для `npm run dev:mock` и для скриншотов без мыши. Берутся только
   * сессии, у которых статус НЕ с живого PTY (`StatusSource !== 'Osc7501'`):
   * сессию с живой панелью `open_session` отвергнет `LeaseConflict` (SP-1/ADR-0005).
   * В продакшене выключено (`import.meta.env.DEV`).
   */
  autoOpenFirstSession?: boolean;
  /**
   * Восстанавливать открытые вкладки из снимка при старте (шаг 2 MVP, §2
   * «Восстановление»). План считает `planRestore` (restore.ts): корневые
   * сессии вкладок-терминалов в порядке `snapshot.tabs`. Точку входа `main.ts`
   * опция включена всегда; тесты каркаса её не передают и стартуют с чистой
   * доски, чтобы сценарии хоткеев/вкладок не зависели от фикстуры.
   */
  restoreTabs?: boolean;
}

/**
 * Второй вид сплита (И1): лист из `split_pane` нужен только буккипингу
 * раскладки бэка — PTY у сессии один, поток/ввод/resize идут через
 * панель-владелицу.
 */
interface SplitView {
  /** Leaf второй колонки (`t7:1`); в port-вызовы не подставляется. */
  leaf: PaneId;
  /** Колонка-обёртка (даёт хосту определённый бокс). */
  column: HTMLElement;
  host: HTMLElement;
  xterm: TerminalFactoryHandle;
  view: TerminalView;
}

/** Открытая панель: таб-стрип + терминал. Живёт до закрытия сессии (И1). */
interface OpenPane {
  sessionId: string;
  pane: PaneId;
  element: HTMLElement;
  body: HTMLElement;
  host: HTMLElement;
  tab: HTMLElement;
  /** Кнопка сплита в табстрипе (aria-pressed = «есть второй вид»). */
  splitToggle: HTMLButtonElement;
  xterm: TerminalFactoryHandle;
  view: TerminalView;
  /** Второй вид той же сессии; `null` — панель в одну колонку. */
  split: SplitView | null;
}

/** Ручка приложения (нужна `main.ts` и тестам). */
export interface AppHandle {
  readonly ipc: VsIpc;
  readonly tree: TreeController;
  snapshot(): WorkspaceSnapshot | null;
  openSession(session: Session): Promise<void>;
  /** Активная сессия панели (для тестов и будущего таб-стрипа). */
  activeSessionId(): string | null;
  /** Ключ активной панели (`t7:0`) — для `pane_*`-команд и тестов. */
  activePane(): PaneId | null;
  dispose(): void;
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

/**
 * Иконка сплита — две колонки, 12×12, штрих 1.4 (стиль `icons.ts`).
 * `createElementNS`, без `innerHTML` — CSP APP-слоя (T23).
 */
function splitIcon(): SVGSVGElement {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg');
  svg.setAttribute('width', '12');
  svg.setAttribute('height', '12');
  svg.setAttribute('viewBox', '0 0 12 12');
  svg.setAttribute('aria-hidden', 'true');
  svg.setAttribute('focusable', 'false');
  for (const x of [1.5, 7]) {
    const rect = document.createElementNS('http://www.w3.org/2000/svg', 'rect');
    rect.setAttribute('x', String(x));
    rect.setAttribute('y', '1.5');
    rect.setAttribute('width', '3.5');
    rect.setAttribute('height', '9');
    rect.setAttribute('rx', '1');
    svg.appendChild(rect);
  }
  return svg;
}

/** Запускает каркас в `root`. Ошибки бэкенда показываются в нижней строке. */
export async function startApp(root: HTMLElement, ipc: VsIpc, options: AppOptions = {}): Promise<AppHandle> {
  const createTerminal: TerminalFactory =
    options.createTerminal ?? ((host, factoryOptions) => createXterm(host, { onPasteText: factoryOptions.onPasteText }));

  // Корень — сам `.app`: вложенный `.app` внутри `.app` давал внутренней grid-сетке
  // ширину первой колонки (22vw), и `.workspace` оставался нулевой ширины —
  // отсюда «терминал в один столбец» на /tmp/vs-check2.png.
  root.classList.add('app');
  // Тема до первой отрисовки: иначе переходы 120 мс показывают смешанные цвета.
  initTheme();

  const sidebar = el('aside', 'sidebar');

  const head = el('div', 'sidebar__head');
  const brand = el('div', 'brand');
  const brandName = el('span', 'brand__name', 'vibe-shell');
  brand.append(brandLogo(), brandName);

  // `.sidebar__mode` — контракт тестов и подпись режима (`mock`/`accept edits`).
  const modeBadge = el('span', 'sidebar__mode', ipc.mode);
  modeBadge.title = `режим панели: ${ipc.mode}`;

  const searchToggle = el('button', 'iconbtn');
  searchToggle.type = 'button';
  searchToggle.dataset['searchToggle'] = '1';
  searchToggle.setAttribute('aria-expanded', 'false');
  searchToggle.setAttribute('aria-label', 'Поиск по сессиям');
  searchToggle.title = 'Поиск по сессиям — Mod+F';
  searchToggle.appendChild(searchIcon());

  const themeToggle = el('button', 'iconbtn');
  themeToggle.type = 'button';
  themeToggle.dataset['themeToggle'] = '1';
  const paintTheme = (): void => {
    const dark = currentTheme() === 'dark';
    themeToggle.replaceChildren(dark ? sunIcon() : moonIcon());
    themeToggle.setAttribute('aria-pressed', String(dark));
    themeToggle.setAttribute('aria-label', dark ? 'Светлая тема' : 'Тёмная тема');
    themeToggle.title = dark ? 'Светлая тема' : 'Тёмная тема';
  };

  head.append(brand, modeBadge, el('span', 'sidebar__spacer'), searchToggle, themeToggle);

  const searchRow = el('div', 'sidebar__search');
  searchRow.hidden = true;
  const searchLabel = el('label', 'search');
  const searchIconWrap = el('span', 'search__icon');
  searchIconWrap.appendChild(searchIcon());
  const searchInput = el('input', 'search__input');
  searchInput.type = 'search';
  searchInput.placeholder = 'Поиск по сессиям…';
  searchInput.setAttribute('aria-label', 'Поиск по сессиям');
  searchLabel.append(searchIconWrap, searchInput, el('kbd', 'kbd search__kbd', 'Mod+F'));
  searchRow.appendChild(searchLabel);

  // Разделы приложения (шапка): Usage (план §3 «Экран Usage») и Profiles
  // (шаг 4 MVP §4 — экран установки паков) уже живые — клик переключает
  // основную область; `soon` остаётся для будущих честных заглушек
  // (aria-disabled + бейдж «скоро», без клика-обманки).
  const navItems: Array<{
    label: string;
    icon: () => SVGElement;
    soon?: boolean;
    screen?: 'profiles';
  }> = [
    { label: 'Usage', icon: clockIcon },
    { label: 'Profiles', icon: contextIcon, screen: 'profiles' },
  ];
  const nav = el('nav', 'nav');
  nav.setAttribute('aria-label', 'Разделы');
  const navButtons = new Map<string, HTMLButtonElement>();
  for (const item of navItems) {
    const button = el('button', 'nav__item');
    button.type = 'button';
    if (item.soon === true) button.setAttribute('aria-disabled', 'true');
    if (item.screen !== undefined) {
      button.dataset['screen'] = item.screen;
      button.setAttribute('aria-pressed', 'false');
    }
    const iconWrap = el('span', 'nav__icon');
    iconWrap.setAttribute('aria-hidden', 'true');
    iconWrap.appendChild(item.icon());
    button.append(iconWrap, el('span', 'nav__label', item.label));
    if (item.soon === true) button.appendChild(el('span', 'nav__soon', 'скоро'));
    navButtons.set(item.label, button);
    nav.appendChild(button);
  }

  const treeHost = el('div', 'sidebar__tree');
  sidebar.append(head, searchRow, nav, treeHost);

  const workspace = el('main', 'workspace');
  const placeholder = el('div', 'workspace__placeholder');
  const placeholderFlag = brandLogo();
  placeholderFlag.setAttribute('aria-hidden', 'true');
  const placeholderText = el(
    'p',
    'workspace__placeholder-text',
    'Выберите сессию в дереве — откроется панель с живым TUI (vibe --resume <id>).',
  );
  // Пустое состояние после Ctrl+W: подсказка, куда идти дальше (план §2).
  const placeholderHint = el('p', 'workspace__placeholder-hint');
  const hintKbd = (keys: string, label: string): HTMLSpanElement => {
    const chip = el('span', 'workspace__placeholder-keys');
    chip.append(el('kbd', 'kbd', keys), el('span', '', label));
    return chip;
  };
  placeholderHint.append(
    hintKbd('Mod+T', 'новая сессия'),
    hintKbd('Mod+K', 'быстрый переключатель сессий'),
    hintKbd('Mod+F', 'поиск по сессиям'),
    hintKbd('Mod+Tab', 'следующая вкладка'),
  );
  placeholderHint.dataset['testid'] = 'placeholder-hint';
  placeholder.append(placeholderFlag, placeholderText, placeholderHint);

  // ── Баннер пустых/ошибочных состояний (шаг 6 MVP §6) ────────────────────
  // Верх рабочей области: «нет ~/.vibe», «vibe не найден», «демон упал»,
  // «сессия занята», «сессий нет». `role="alert"` — текст читается
  // скринридером (доступность: не только цвет); правила — `emptystate.ts`.
  const emptyBanner = el('div', 'empty-banner');
  emptyBanner.setAttribute('role', 'alert');
  emptyBanner.dataset['testid'] = 'empty-banner';
  emptyBanner.hidden = true;
  workspace.append(emptyBanner, placeholder);

  // Статусбар (план §3): сегменты активной сессии слева, проблема — рядом
  // (как раньше), часы снимка и dev-диагностика — справа.
  const footer = el('footer', 'app__footer');
  footer.setAttribute('aria-label', 'Статусбар');
  const statusBar = el('span', 'statusbar');
  statusBar.dataset['testid'] = 'statusbar';
  const problemText = el('span', 'app__problem', '');
  const footerRight = el('span', 'app__footer-right');
  const clockText = el('span', 'app__generated', '');
  const diagText = el('span', 'app__diag', '');
  footerRight.append(clockText, diagText);
  footer.append(statusBar, problemText, footerRight);

  root.replaceChildren(sidebar, workspace, footer);

  const panes = new Map<string, OpenPane>();
  let current: WorkspaceSnapshot | null = null;
  let tree: TreeController | null = null;
  let unsubscribe: (() => void) | null = null;
  let disposed = false;
  let diagTimer: ReturnType<typeof setInterval> | null = null;
  // Статусбар: свежее здоровье (vs://health приходит чаще снапшота) и флаг
  // конфликта лиза по последней проблеме.
  let lastHealth: Health | null = null;
  let leaseConflict = false;
  // §6: факты окружения из `capabilities` и последняя проблема — вход
  // `pickEmptyState`; снимок при этом может быть вообще недоступен.
  let lastCapabilities: Capabilities | null = null;
  let lastProblem: Problem | null = null;

  const showProblem = (problem: Problem): void => {
    problemText.textContent = `${problem.code}: ${problem.message}`;
    problemText.title = problem.detail ?? problem.message;
    lastProblem = problem;
    // Конфликт лиза (LeaseConflict/RpcConflict из open_session, ADR-0005)
    // подсвечивает сегмент лиза красным (план §3 «состояние лиза»).
    if (problem.code === 'LeaseConflict' || problem.code === 'RpcConflict') {
      leaseConflict = true;
      refreshStatusbar();
    }
    refreshEmptyState();
  };

  /**
   * Пересборка статусбара: сегменты активной сессии + свежее здоровье +
   * состояние лиза. Вызывается на `vs://board`, `vs://health`, конфликте
   * лиза, смене активной панели и закрытии последней (сегменты «—»).
   */
  const refreshStatusbar = (): void => {
    const activeId = [...panes.values()].find((pane) => !pane.element.hidden)?.sessionId ?? null;
    renderStatusbar(
      statusBar,
      buildStatusSegments({ snapshot: current, sessionId: activeId, health: lastHealth, leaseConflict }),
    );
  };

  // ── баннер пустых/ошибочных состояний (шаг 6 MVP §6) ─────────────────────
  // Правила — чистая `pickEmptyState` (`emptystate.ts`); здесь только DOM:
  // текст состояния, подсказка и кнопка. Перерисовка только при смене
  // состояния — `vs://board` приходит каждую секунду, а rebuild DOM рвал бы
  // hover/focus кнопки и спамил бы `role="alert"` в скринридере.
  let emptyBannerKey = '';
  const refreshEmptyState = (): void => {
    if (disposed) return;
    const state = pickEmptyState({
      snapshot: current,
      health: lastHealth,
      capabilities: lastCapabilities,
      problem: lastProblem,
    });
    if (state === null) {
      if (!emptyBanner.hidden) {
        emptyBanner.hidden = true;
        emptyBanner.replaceChildren();
        emptyBannerKey = '';
      }
      return;
    }
    const key = `${state.kind}:${state.title}`;
    if (emptyBanner.hidden || key !== emptyBannerKey) {
      renderEmptyState(state);
    }
  };

  /** Рисует один баннер: заголовок + подсказка + кнопка действия. */
  const renderEmptyState = (state: EmptyState): void => {
    emptyBannerKey = `${state.kind}:${state.title}`;
    emptyBanner.dataset['kind'] = state.kind;
    emptyBanner.replaceChildren(
      el('p', 'empty-banner__title', state.title),
      el('p', 'empty-banner__hint', state.hint),
    );
    if (state.action !== undefined) {
      const button = el('button', 'empty-banner__action');
      button.type = 'button';
      button.textContent = state.action === 'retry' ? 'Повторить' : 'Новая сессия';
      button.addEventListener('click', () => {
        if (state.action === 'new-session') {
          openNewSessionDialog();
          return;
        }
        // «Повторить»: перепроверить окружение; если старт вообще не удался —
        // попробовать ещё раз получить снимок (например, ~/.vibe уже создали).
        void refreshEnvironment();
      });
      emptyBanner.appendChild(button);
    }
    emptyBanner.hidden = false;
  };

  /** «Повторить»: свежие capabilities (+ снимок, если доска так и не пришла). */
  const refreshEnvironment = async (): Promise<void> => {
    try {
      lastCapabilities = await ipc.capabilities();
    } catch (error) {
      // capabilities обязана отвечать даже без ядра (core_link.rs), но если
      // IPC сам недоступен — честная проблема в футере, баннер не угадывает.
      showProblem(asProblem(error));
    }
    if (current === null) {
      try {
        apply(await ipc.coreSnapshot());
      } catch (error) {
        showProblem(asProblem(error));
      }
    }
    refreshEmptyState();
  };

  // ── шапка: тема, поиск, разделы ───────────────────────────
  paintTheme();
  themeToggle.addEventListener('click', () => {
    toggleTheme();
    paintTheme();
  });

  const setSearchOpen = (open: boolean): void => {
    searchRow.hidden = !open;
    searchToggle.setAttribute('aria-expanded', String(open));
    if (open) searchInput.focus();
    else searchToggle.focus();
  };
  searchToggle.addEventListener('click', () => setSearchOpen(searchRow.hidden));
  searchInput.addEventListener('input', () => {
    tree?.setFilter(searchInput.value);
  });
  searchInput.addEventListener('keydown', (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      searchInput.value = '';
      tree?.setFilter('');
      setSearchOpen(false);
    }
  });
  // ── экран Usage (план §3): секция в .workspace, панели прячем hidden-ом ──
  // Экран Usage — не модал: большая секция в `.workspace`. Пока она открыта,
  // панели и плейсхолдер спрятаны через `element.hidden` — тот же механизм,
  // которым `activate()` меняет вид. Возврат — кнопка «Назад к сессиям» в
  // самом экране или Esc (слушает контроллер); панели восстанавливает каркас.
  let usagePrevSessionId: string | null = null;
  const usageScreen = createUsageScreen({
    onClose: () => {
      // Панели возвращает каркас, а не контроллер: только он владеет
      // картой панелей и `activate()`. Панелей нет — пустое состояние,
      // как после Ctrl+W на последней вкладке.
      const restore = usagePrevSessionId !== null ? panes.get(usagePrevSessionId) ?? null : null;
      const target = restore ?? [...panes.values()][0] ?? null;
      if (target !== null) {
        activate(target);
      } else {
        placeholder.hidden = false;
        tree?.select(null);
        refreshStatusbar();
        scheduleDiag();
      }
      usagePrevSessionId = null;
    },
  });
  workspace.appendChild(usageScreen.element);

  /** Usage: спрятать панели/плейсхолдер и показать экран токенов. */
  const openUsageView = (): void => {
    if (current === null || usageScreen.isOpen()) return;
    usagePrevSessionId = [...panes.values()].find((pane) => !pane.element.hidden)?.sessionId ?? null;
    for (const pane of panes.values()) pane.element.hidden = true;
    placeholder.hidden = true;
    usageScreen.open(current);
  };

  navButtons.get('Usage')?.addEventListener('click', openUsageView);

  // ── экран Profiles (шаг 4 MVP §4): секция в .workspace, как Usage ────────
  // Экран установки паков: превью diff, Install/Uninstall с бэкапом
  // (`shell/profiles.ts`). Панели прячем тем же `element.hidden`, возврат —
  // кнопка в nav (повторный клик) или открытие сессии из дерева.
  let profilesPrevSessionId: string | null = null;
  const profilesNavButton = navButtons.get('Profiles') ?? null;
  const paintProfilesNav = (open: boolean): void => {
    profilesNavButton?.classList.toggle('is-active', open);
    profilesNavButton?.setAttribute('aria-pressed', String(open));
  };
  const profilesScreen = createProfilesScreen({
    port: ipc,
    onProblem: showProblem,
    onClose: () => {
      // Панели возвращает каркас (владелец карты панелей и `activate()`):
      // панель до экрана → activate, панелей нет → пустое состояние.
      const restore =
        profilesPrevSessionId !== null ? panes.get(profilesPrevSessionId) ?? null : null;
      const target = restore ?? [...panes.values()][0] ?? null;
      if (target !== null) {
        activate(target);
      } else {
        placeholder.hidden = false;
        tree?.select(null);
        refreshStatusbar();
        scheduleDiag();
      }
      profilesPrevSessionId = null;
      paintProfilesNav(false);
    },
  });
  workspace.appendChild(profilesScreen.element);

  /** Profiles: спрятать панели/плейсхолдер/Usage и показать экран паков. */
  const openProfilesView = (): void => {
    // Повторный клик по разделу — возврат к панелям (как Esc у Usage).
    if (profilesScreen.isOpen()) {
      profilesScreen.close();
      return;
    }
    if (usageScreen.isOpen()) usageScreen.close();
    profilesPrevSessionId =
      [...panes.values()].find((pane) => !pane.element.hidden)?.sessionId ?? null;
    for (const pane of panes.values()) pane.element.hidden = true;
    placeholder.hidden = true;
    profilesScreen.open();
    paintProfilesNav(true);
  };

  navButtons.get('Profiles')?.addEventListener('click', openProfilesView);

  // Демон/rpc уехали в сегменты статусбара (refreshStatusbar); здесь остаются
  // только часы снимка — подпись «когда доска обновлялась последний раз».
  const showClock = (snapshot: WorkspaceSnapshot): void => {
    clockText.textContent = `снимок: ${new Date(snapshot.generated_at_ms).toLocaleTimeString('ru-RU')}`;
  };

  /** Показывает одну панель, остальные прячет; активная получает повторный fit. */
  const activate = (pane: OpenPane): void => {
    for (const candidate of panes.values()) {
      const active = candidate === pane;
      candidate.element.hidden = !active;
      candidate.tab.classList.toggle('tab--active', active);
      candidate.tab.setAttribute('aria-selected', active ? 'true' : 'false');
    }
    placeholder.hidden = true;
    pane.view.refitAfterLayout(1);
    // Сплит-вид той же панели тоже встаёт в готовый бокс (T25).
    pane.split?.view.refitAfterLayout(1);
    pane.view.focus();
    tree?.select(pane.sessionId);
    // Сменилась активная панель — сегменты модель/контекст/токены теперь её.
    refreshStatusbar();
    scheduleDiag();
  };

  /**
   * Монтирует уже открытую панель: DOM, xterm, поток, восстановление экрана.
   * Общий код `Resume` и `New` (план §2): `sessionKey` — ключ карты панелей
   * (у `New` синтетический, пока снапшот не пришлёт реальный id), `argvTitle` —
   * подпись вкладки (SP-3: argv строго из OpenMode).
   */
  const mountOpenedPane = async (
    opened: OpenResult,
    sessionKey: string,
    argvTitle: string,
  ): Promise<OpenPane> => {
    if (disposed) {
      throw { code: 'Internal', message: 'каркас закрыт', retryable: false, detail: null } satisfies Problem;
    }

    const element = el('section', 'pane');
    try {
      element.dataset['pane'] = `t${opened.pane.tab}:${opened.pane.leaf}`;
      element.dataset['sessionId'] = sessionKey;

      const tabstrip = el('div', 'tabstrip');
      tabstrip.setAttribute('role', 'tablist');
      const tab = el('button', 'tab tab--active', 'Терминал');
      tab.type = 'button';
      tab.setAttribute('role', 'tab');
      tab.setAttribute('aria-selected', 'true');
      tab.dataset['kind'] = 'Terminal';
      tab.dataset['testid'] = 'tab-terminal';
      tab.title = argvTitle;
      tabstrip.append(tab);

      // Сплит (шаг 2 MVP §2): кнопка в табстрипе; состояние — aria-pressed,
      // как у темы (доступность §6: не только hover-действия).
      const splitToggle = el('button', 'tabstrip__split');
      splitToggle.type = 'button';
      splitToggle.dataset['testid'] = 'split-toggle';
      splitToggle.setAttribute('aria-pressed', 'false');
      splitToggle.setAttribute('aria-label', 'Разделить панель: второй вид сессии');
      splitToggle.title = 'Сплит: второй вид сессии — Mod+\\';
      splitToggle.appendChild(splitIcon());
      tabstrip.append(splitToggle);

      const body = el('div', 'pane__body');
      // Колонка-обёртка: в сплите `.pane__body` становится grid'ом, а хост
      // обязан лежать в определённом боксе (`absolute; inset: 0`) — иначе
      // `FitAddon` молчит и размер терминала не меняется (T25).
      const column = el('div', 'pane__col');
      const host = el('div', 'pane__host');
      host.dataset['testid'] = 'pane-host';
      column.appendChild(host);
      body.appendChild(column);
      element.append(tabstrip, body);
      workspace.appendChild(element);

      // Вставка из буфера (Ctrl+Shift+V) обязана идти через `TerminalView.paste()`
      // (bracketed paste по режиму TUI). View монтируется позже xterm, поэтому
      // колбэк смотрит на переназначаемую цель, а не замыкается на «до view».
      let pasteInto: ((text: string) => void) | null = null;
      const xterm = createTerminal(host, { onPasteText: (text) => pasteInto?.(text) });
      const view = await TerminalView.mount({
        pane: opened.pane,
        host,
        port: ipc,
        terminal: xterm.terminal,
        fit: xterm.fit,
        onProblem: showProblem,
        onExit: (exit) =>
          showProblem({
            code: 'PaneNotFound',
            message: `панель завершилась: код ${exit.code ?? '—'}, сигнал ${exit.signal ?? '—'}`,
            retryable: true,
            detail: null,
          }),
        onSize: () => scheduleDiag(),
      });
      pasteInto = (text) => view.paste(text);
      const pane: OpenPane = {
        sessionId: sessionKey,
        pane: opened.pane,
        element,
        body,
        host,
        tab,
        splitToggle,
        xterm,
        view,
        split: null,
      };
      panes.set(sessionKey, pane);
      tab.addEventListener('click', () => activate(pane));
      splitToggle.addEventListener('click', () => void toggleSplit());
      activate(pane);
      // T32 (F1, docs/13 §2.2): восстанавливаем экран из снапшота демона —
      // рестарт окна больше не обнуляет живую панель. Пишем после mount,
      // чтобы живой поток уже шёл и ничего не потерялось.
      try {
        const snapshot = await ipc.paneSnapshot(opened.pane);
        const restored = restoreSnapshot(xterm.terminal, snapshot);
        host.dataset['restored'] = restored.truncated ? 'truncated' : restored.restored ? 'full' : 'empty';
        if (restored.truncated) {
          host.title = 'экран восстановлен не полностью (снапшот обрезан бюджетом демона)';
        }
      } catch {
        // снапшот недоступен (панель умерла между open и snapshot) — поток и так идёт
        host.dataset['restored'] = 'live-only';
      }
      // Fit после layout: бокс панели мог быть нулевым в момент монтирования.
      view.refitAfterLayout();
      return pane;
    } catch (error) {
      element.remove();
      throw error;
    }
  };

  /** Открывает панель; бросает `Problem`, если бэкенд отказал (без гонки за lease). */
  const openPane = async (session: Session): Promise<OpenPane> => {
    const existing = panes.get(session.id);
    if (existing !== undefined) {
      activate(existing);
      return existing;
    }
    const opened = await ipc.openSession({ Resume: { session_id: session.id } });
    // Открытие удалось — прошлый конфликт лиза снят (сегмент снова «свободен»);
    // баннер §6 «Сессия занята другим процессом» уходит вместе с ним.
    leaseConflict = false;
    lastProblem = null;
    refreshEmptyState();
    return mountOpenedPane(opened, session.id, `vibe --resume ${session.id}`);
  };

  /**
   * Новая сессия (план §2): `vibe [--agent NAME]` в выбранной папке. Реального
   * `session_id` у панели ещё нет — панель живёт под синтетическим ключом
   * `new:<pane>` до прихода снапшота; перепривязка к настоящему id — после
   * MVP (разведка волны 2, terminal.rs §7).
   */
  const openNewPane = async (cwd: string, agent: string | null): Promise<OpenPane> => {
    const opened = await ipc.openSession({ New: { cwd, agent } });
    leaseConflict = false;
    lastProblem = null;
    refreshEmptyState();
    const sessionKey = `new:t${opened.pane.tab}:${opened.pane.leaf}`;
    const argvTitle = agent === null ? 'vibe' : `vibe --agent ${agent}`;
    return mountOpenedPane(opened, sessionKey, argvTitle);
  };

  // ── сплит (шаг 2 MVP §2, «один сплит»; чистая логика — split.ts) ────────
  // И1: панели сессии делят один PTY. `split_pane` заводит в раскладке бэка
  // второй leaf (t7:1), но демон про него не знает — вывод приходит только
  // панели-владелице. Поэтому второй вид адресует ВСЕ port-вызовы (поток,
  // ввод, resize, ack, снапшот) исходной панели; leaf — буккипинг раскладки.

  /** Убирает второй вид: DOM, xterm, подписка на поток. Сессия живёт (И1). */
  const disposeSplitView = (pane: OpenPane): void => {
    const split = pane.split;
    if (split === null) return;
    pane.split = null;
    split.view.dispose();
    split.xterm.dispose();
    split.column.remove();
    pane.body.classList.remove('pane__body--split');
    pane.splitToggle.setAttribute('aria-pressed', 'false');
  };

  /**
   * Монтирует второй вид в правой колонке. Снапшот — тот же T32-путь, что у
   * первой панели: экран приходит из демона, поток уже идёт обоим видам.
   * Отказ (`terminalStream` недоступен) обязан оставить панель рабочей.
   */
  const mountSplitView = async (pane: OpenPane, leaf: PaneId): Promise<void> => {
    const column = el('div', 'pane__col');
    const host = el('div', 'pane__host');
    host.dataset['testid'] = 'pane-host';
    host.dataset['splitLeaf'] = `t${leaf.tab}:${leaf.leaf}`;
    column.appendChild(host);
    pane.body.classList.add('pane__body--split');
    pane.body.appendChild(column);
    try {
      let pasteInto: ((text: string) => void) | null = null;
      const xterm = createTerminal(host, { onPasteText: (text) => pasteInto?.(text) });
      const view = await TerminalView.mount({
        // PTY один (И1): вид подписан на панель-владелицу, не на лист сплита.
        pane: pane.pane,
        host,
        port: ipc,
        terminal: xterm.terminal,
        fit: xterm.fit,
        onProblem: showProblem,
        onExit: (exit) =>
          showProblem({
            code: 'PaneNotFound',
            message: `панель завершилась: код ${exit.code ?? '—'}, сигнал ${exit.signal ?? '—'}`,
            retryable: true,
            detail: null,
          }),
        onSize: () => scheduleDiag(),
      });
      pasteInto = (text) => view.paste(text);
      pane.split = { leaf, column, host, xterm, view };
      pane.splitToggle.setAttribute('aria-pressed', 'true');
      try {
        const snapshot = await ipc.paneSnapshot(pane.pane);
        restoreSnapshot(xterm.terminal, snapshot);
      } catch {
        // снапшота нет — живой поток уже показывает экран
      }
    } catch (error) {
      // вид не встал: колонку убираем, панель остаётся в одну колонку
      column.remove();
      pane.body.classList.remove('pane__body--split');
      throw error;
    }
  };

  /**
   * Mod+\ / кнопка: сплит активной панели и обратно. План — `split.ts`
   * (`1 → 2 → 1` колонки). Расхлопа на бэке нет: лист остаётся в state.json,
   * повторный сплит возьмёт следующий свободный leaf (v0.1, «один сплит»).
   */
  const toggleSplit = async (): Promise<void> => {
    const pane = [...panes.values()].find((candidate) => !candidate.element.hidden);
    if (pane === undefined || disposed) return;
    const action = nextSplitToggle(pane.split !== null);
    if (action.type === 'unsplit') {
      disposeSplitView(pane);
      // Первая колонка стала шире: её бокс изменился — повторный fit.
      pane.view.refitAfterLayout(1);
      pane.view.focus();
      scheduleDiag();
      return;
    }
    try {
      const leaf = await ipc.splitPane(pane.pane, action.dir, action.ratio);
      await mountSplitView(pane, leaf);
      // Обе колонки уже в DOM: layout считаем на готовом боксе.
      pane.view.refitAfterLayout(1);
      pane.split?.view.refitAfterLayout(1);
      pane.split?.view.focus();
      scheduleDiag();
    } catch (error) {
      showProblem(asProblem(error));
    }
  };

  const openSession = async (session: Session): Promise<void> => {
    if (disposed) return;
    // Клик по сессии дерева «за спиной» Usage возвращает вид панелей (план §3):
    // иначе панель открылась бы поверх открытого экрана токенов. Экран
    // Profiles (§4) закрывается по той же причине.
    if (usageScreen.isOpen()) usageScreen.close();
    if (profilesScreen.isOpen()) profilesScreen.close();
    try {
      await openPane(session);
    } catch (error) {
      showProblem(asProblem(error));
    }
  };

  /**
   * Dev-автооткрытие: первая сессия без живого PTY, до первого успеха.
   * `LeaseConflict` на живой сессии — нормальный ответ, идём дальше (риск R-2).
   */
  const autoOpen = async (): Promise<void> => {
    for (const node of tree?.model ?? []) {
      for (const session of node.sessions) {
        if (disposed) return;
        if (session.status.source === 'Osc7501') continue;
        try {
          await openPane(session);
          return;
        } catch {
          // пробуем следующую: сессию мог занять другой процесс
        }
      }
    }
  };

  /**
   * Восстановление вкладок (шаг 2 MVP §2): панели, открытые до перезапуска,
   * монтируются обычным `openPane` — бэкенд переиспользует отреспавненную
   * панель демона (crash-recovery S4, инвариант 2), второго процесса не
   * появляется. Порядок — из плана (Ctrl+Tab циклит панели в нём); отказ
   * одной панели (лиз занял чужой процесс, сессия исчезла) не мешает
   * остальным — как в `autoOpen`, молча (риск R-2).
   */
  const restorePanes = async (plan: readonly RestoreItem[]): Promise<void> => {
    for (const item of plan) {
      if (disposed || current === null) return;
      const session = current.sessions.find((candidate) => candidate.id === item.sessionId);
      if (session === undefined) continue;
      try {
        await openPane(session);
      } catch {
        // панель не восстановилась — восстанавливаем остальные вкладки
      }
    }
  };

  // ── хоткеи вкладок (план §2, «Хоткеи») ─────────────────────
  // Ctrl+K — быстрый переключатель: нативный модальный `<dialog>` даёт
  // фокус-трап, закрытие по Esc и возврат фокуса на терминал.
  const switcher = createSwitcher({
    onPick: (sessionId) => {
      if (disposed || current === null) return;
      const session = findSession(current, sessionId);
      if (session !== null) void openSession(session);
    },
  });
  workspace.appendChild(switcher.element);

  // ── новая сессия (план §2): Ctrl+T — диалог «папка + профиль агента» ──
  // Профили — живой список из пака (ipc.profilesPack → files/agents): mock
  // вернёт fake-пак, прод — `~/.vibe/agents`. Ошибка IPC не блокирует
  // диалог: пустой список уходит в fallback-тройку внутри newsession.ts.
  const packProfiles = await ipc
    .profilesPack()
    .then(packAgentNames)
    .catch(() => []);
  const newSessionDialog = createNewSessionDialog(
    {
      onStart: (cwd, agent) => {
        void startNewSession(cwd, agent);
      },
    },
    packProfiles,
  );
  workspace.appendChild(newSessionDialog.element);

  /**
   * Запуск из диалога (Enter): панель монтируется как обычно; `Problem` из
   * `openSession` показывается текстом В диалоге — он не закрывается, чтобы
   * пользователь поправил папку/профиль и повторил.
   */
  const startNewSession = async (cwd: string, agent: string | null): Promise<void> => {
    if (disposed) return;
    try {
      await openNewPane(cwd, agent);
      newSessionDialog.close();
    } catch (error) {
      newSessionDialog.showError(asProblem(error));
    }
  };

  /** Ctrl+T: открыть диалог на недавних папках текущего снимка. */
  const openNewSessionDialog = (): void => {
    newSessionDialog.open(current === null ? [] : recentFolders(current));
  };

  /** Ctrl+Tab/Ctrl+Shift+Tab: цикл по открытым панелям в порядке открытия. */
  const switchTab = (delta: number): void => {
    const order = [...panes.values()];
    if (order.length === 0) return;
    const activeIndex = order.findIndex((candidate) => !candidate.element.hidden);
    const next = order[cycleIndex(activeIndex, order.length, delta)];
    if (next !== undefined) activate(next);
  };

  /**
   * Ctrl+W: закрыть активную панель. Сессия в демоне ПРОДОЛЖАЕТ ЖИТЬ —
   * убираем только фронт (отписка от потока + xterm + DOM); никаких
   * exit/close-команд бэкенду не уходит (план §2).
   */
  const closeActivePane = (): void => {
    const order = [...panes.values()];
    const index = order.findIndex((candidate) => !candidate.element.hidden);
    if (index === -1) return;
    const pane = order[index]!;
    // Второй вид уходит вместе с панелью (сессия живёт в демоне, §2).
    disposeSplitView(pane);
    pane.view.dispose();
    pane.xterm.dispose();
    pane.element.remove();
    panes.delete(pane.sessionId);
    order.splice(index, 1);
    if (order.length === 0) {
      // Пустое состояние: вкладок нет, подсказка в плейсхолдере ведёт к Ctrl+K.
      placeholder.hidden = false;
      tree?.select(null);
      // Активной панели больше нет — сегменты сессии показывают «—» (план §2).
      refreshStatusbar();
      scheduleDiag();
      return;
    }
    // Соседка справа от закрытой; если закрыли последнюю — хвост списка.
    activate(order[Math.min(index, order.length - 1)]!);
  };

  /** Ctrl+K: открыть свитчер на корневых сессиях текущего снимка. */
  const openSwitcher = (): void => {
    if (current === null) return;
    switcher.open(toSwitcherItems(current, (sessionId) => panes.has(sessionId)));
  };

  /** Подпись диагностики (только dev): размеры, модель терминала, поток байт. */
  const refreshDiag = (): void => {
    if (!import.meta.env.DEV) return;
    const active = [...panes.values()].find((pane) => !pane.element.hidden);
    if (active === undefined) {
      diagText.textContent = '';
      return;
    }
    const rect = active.host.getBoundingClientRect();
    const state = active.xterm.size?.() ?? { rows: Math.round(rect.height), cols: Math.round(rect.width) };
    const stats = active.view.streamStats;
    diagText.textContent =
      `dpr=${window.devicePixelRatio} vp=${window.innerWidth}x${window.innerHeight} ` +
      `ws=${workspace.clientWidth}x${workspace.clientHeight} ` +
      `host=${Math.round(rect.width)}x${Math.round(rect.height)} ` +
      `box=${state.cols}x${state.rows} ` +
      `term=${active.xterm.terminal.cols}x${active.xterm.terminal.rows} ` +
      `fit=${active.view.resizeCount} chunks=${stats.chunks} bytes=${stats.bytes}`;
    diagText.title = 'диагностика layout/потока (только dev)';
  };
  const scheduleDiag = (): void => {
    if (import.meta.env.DEV) refreshDiag();
  };

  // ── плашка цели, панель плана и советчик (шаг 5e MVP §5e) ──────────────
  // `goal.md`/`plan.md` в `<cwd>/.vibe-shell/` пишет сам оркестратор по
  // промпту профиля; оболочка только читает (ipc.workspaceFiles, троттлинг
  // 30 с — внутри зоны). [Запустить как /goal] отправляет команду в PTY
  // активной панели — цель запускает сам Vibe, оболочка ничего не решает.
  // Пока открыт свитчер/диалог/экран (общий guard), плашка молчит.
  const activeOpenPane = (): OpenPane | null =>
    [...panes.values()].find((candidate) => !candidate.element.hidden) ?? null;
  const goalZone = createGoalZone({
    port: ipc,
    onGoalCommand: (command) => activeOpenPane()?.view.sendInput(command),
    isUiBlocked: () =>
      switcher.isOpen() || newSessionDialog.isOpen() || usageScreen.isOpen() || profilesScreen.isOpen(),
    onProblem: showProblem,
  });
  root.append(goalZone.goalbarElement);
  workspace.appendChild(goalZone.planElement);

  // Советчик (§5e «Подсказки»): простые правила без LLM, одна подсказка
  // за раз, не чаще раза в 10 минут, «не показывать снова» — localStorage.
  const advisor = createAdvisor({
    port: ipc,
    state: () => ({ snapshot: current, sessionId: activeOpenPane()?.sessionId ?? null }),
    onOpenProfiles: openProfilesView,
    onProblem: showProblem,
  });
  root.append(advisor.element);

  const apply = (snapshot: WorkspaceSnapshot): void => {
    current = snapshot;
    lastHealth = snapshot.health;
    showClock(snapshot);
    refreshStatusbar();
    // §6: баннер живёт на том же board-событии (сессии могли появиться/исчезнуть).
    refreshEmptyState();
    // §5e: зона цели и советчик живут на том же board-событии (троттлинг
    // чтений/оценок — внутри контроллеров).
    goalZone.refresh(activeOpenPane()?.sessionId ?? null);
    advisor.refresh();
    if (tree === null) {
      tree = renderTree(
        treeHost,
        snapshot,
        {
          onOpenSession: (session) => {
            void openSession(session);
          },
          isOpen: (sessionId) => panes.has(sessionId),
        },
        { expanded: snapshot.projects.filter((project) => project.pinned).map((project) => project.id) },
      );
      return;
    }
    tree.update(snapshot);
    // Свитчер открыт — его список обязан жить вместе со снимком (board-событие).
    if (switcher.isOpen()) {
      switcher.update(toSwitcherItems(snapshot, (sessionId) => panes.has(sessionId)));
    }
    // Экран Usage открыт — его таблица/бары тоже живут на board-событии
    // (план §3: токены по сессиям и дням обновляются, пока экран открыт).
    if (usageScreen.isOpen()) {
      usageScreen.update(snapshot);
    }
  };

  // Шаг 6 MVP §6: старт обязан переживать «плохое» окружение. Без `~/.vibe`
  // `core_snapshot` отвечает `Problem` — каркас не падает, а показывает баннер
  // «Нет ~/.vibe» (факты возьмёт `capabilities`, она отвечает даже без ядра).
  try {
    apply(await ipc.coreSnapshot());
  } catch (error) {
    showProblem(asProblem(error));
  }
  await refreshEnvironment();
  unsubscribe = await ipc.subscribe((event) => {
    switch (event.type) {
      case 'board':
        apply(event.snapshot);
        return;
      case 'health':
        // vs://health приходит чаще снапшота: демона обновляем сразу,
        // остальные сегменты пересобираются из уже известного `current`.
        lastHealth = event.health;
        refreshStatusbar();
        // §6: «демон упал/поднялся» виден сразу, не дожидаясь снапшота.
        refreshEmptyState();
        return;
      case 'problem':
        showProblem(event.problem);
        return;
      default:
        return;
    }
  });

  const onWindowResize = (): void => {
    const active = [...panes.values()].find((pane) => !pane.element.hidden);
    active?.view.refitAfterLayout(1);
    active?.split?.view.refitAfterLayout(1);
  };
  window.addEventListener('resize', onWindowResize);

  const onKeydown = (event: KeyboardEvent): void => {
    // Свитчер, диалог новой сессии и экран Usage модальны для хоткеев:
    // пока они открыты, глобальные хоткеи молчат, иначе Ctrl+W закрыл бы
    // панель за спиной оверлея/экрана.
    if (switcher.isOpen() || newSessionDialog.isOpen() || usageScreen.isOpen() || profilesScreen.isOpen()) return;
    const action = hotkeyAction(event);
    if (action === null) return;
    event.preventDefault();
    switch (action) {
      case 'search':
        setSearchOpen(true);
        return;
      case 'next-tab':
        switchTab(1);
        return;
      case 'prev-tab':
        switchTab(-1);
        return;
      case 'close-tab':
        closeActivePane();
        return;
      case 'switcher':
        openSwitcher();
        return;
      case 'new-session':
        openNewSessionDialog();
        return;
      case 'split-toggle':
        void toggleSplit();
        return;
      case 'plan-panel':
        // Mod+P: панель плана plan.md активной сессии (§5e).
        goalZone.togglePlan();
        return;
    }
  };
  window.addEventListener('keydown', onKeydown);
  // Поздняя загрузка моноширинного шрифта меняет ширину клетки — нужен ещё один fit.
  void document.fonts?.ready.then(() => {
    if (disposed) return;
    for (const pane of panes.values()) {
      pane.view.refitAfterLayout(1);
      pane.split?.view.refitAfterLayout(1);
    }
  });
  if (import.meta.env.DEV) diagTimer = setInterval(refreshDiag, 500);
  // Открытие не зависит от layout (fit всё равно повторяется после него), поэтому
  // запускаем сразу: так поведение детерминировано и не требует кадров.
  // Шаг 2 MVP §2 «Восстановление»: сначала план вкладок из снимка (core их уже
  // пережил рестарт), пусто — прежний dev-фолбэк autoOpen (`VITE_VS_AUTOOPEN`).
  const restorePlan = current !== null ? planRestore(current) : [];
  if (restorePlan.length > 0 && options.restoreTabs === true) {
    void restorePanes(restorePlan);
  } else if (options.autoOpenFirstSession === true && import.meta.env.DEV) {
    void autoOpen();
  }

  const handle: AppHandle = {
    ipc,
    get tree() {
      if (tree === null) throw new Error('дерево не инициализировано');
      return tree;
    },
    snapshot: () => current,
    openSession,
    activeSessionId: () => [...panes.values()].find((pane) => !pane.element.hidden)?.sessionId ?? null,
    activePane: () => [...panes.values()].find((pane) => !pane.element.hidden)?.pane ?? null,
    dispose: () => {
      disposed = true;
      scheduleDiag();
      window.removeEventListener('resize', onWindowResize);
      window.removeEventListener('keydown', onKeydown);
      if (diagTimer !== null) clearInterval(diagTimer);
      diagTimer = null;
      unsubscribe?.();
      unsubscribe = null;
      for (const pane of panes.values()) {
        disposeSplitView(pane);
        pane.view.dispose();
        pane.xterm.dispose();
      }
      panes.clear();
      switcher.destroy();
      newSessionDialog.destroy();
      usageScreen.destroy();
      profilesScreen.destroy();
      // §5e: плашка цели/панель плана и советчик уходят вместе с каркасом.
      goalZone.dispose();
      advisor.dispose();
      tree?.destroy();
      tree = null;
      root.replaceChildren();
      root.classList.remove('app');
    },
  };
  // Первый fit уже после того, как окно/layout готовы: панелей может не быть.
  afterLayout(scheduleDiag, 1);
  return handle;
}

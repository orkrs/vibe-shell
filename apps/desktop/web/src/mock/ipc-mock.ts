/**
 * Mock-транспорт (`npm run dev:mock`): поднимает UI без Tauri и без `~/.vibe`.
 *
 * Источник доски — фикстура `tests/fixtures/snapshot-110.json` (110 сессий,
 * сгенерирована из формы golden-снимка T03). Терминал — не PTY: печатает
 * баннер и локально эхит ввод, чтобы проверить раскладку и поток байт.
 *
 * Правило: mock не придумывает контракт. Все ответы — те же DTO, что у Rust
 * (§4.8/§4.9), поэтому UI-код не знает, mock это или Tauri.
 */

import {
  isWorkspaceSnapshot,
  validateWorkspaceSnapshot,
  type OpenMode,
  type PaneId,
  type SessionId,
  type Problem,
  type TabId,
  type WorkspaceSnapshot,
} from '../contracts';
import type {
  Capabilities,
  ExitInfo,
  OpenResult,
  Pack,
  PackBackup,
  PaneChunk,
  PaneSnapshot,
  ProfilesListing,
  VsEvent,
  VsIpc,
  WorkspaceFiles,
} from '../ipc';
import fixture from '../../tests/fixtures/snapshot-110.json';

/** `pane` как ключ карты: `"t7:0"` (тот же формат, что `Display` в Rust). */
export function paneKey(pane: PaneId): string {
  return `t${pane.tab}:${pane.leaf}`;
}

interface MockSubscriber {
  onChunk: (chunk: PaneChunk) => void;
  onExit: (exit: ExitInfo) => void;
}

/** Mock с отладочными счётчиками (нужны тестам и dev-режиму). */
export interface MockIpc extends VsIpc {
  readonly mode: 'mock';
  debugState(): { ackedBytes: number; resizes: number; writes: number; panes: number; seq: number };
}

export interface MockOptions {
  /** Свой снимок вместо фикстуры (тесты передают golden). */
  snapshot?: unknown;
  /**
   * Свои capabilities вместо «здорового» дефолта (шаг 6 MVP §6: тесты
   * баннера передают `vibe_home_exists: false` / `vibe_bin: null`).
   */
  capabilities?: Capabilities;
}

function clone<T>(value: T): T {
  return JSON.parse(JSON.stringify(value)) as T;
}

const encoder = new TextEncoder();

/** Пак «default» для mock-экрана Profiles (форма — та же, что отдаёт Rust). */
function mockPack(): Pack {
  return {
    name: 'default',
    about: 'Набор профилей экономии токенов: оркестратор, скаут и кодер.',
    agents: [
      {
        name: 'orchestrator',
        display_name: 'Оркестратор (экономия)',
        description:
          'Планирует и делегирует субагентам; сам код не пишет. Запускать как основной профиль.',
      },
      {
        name: 'scout',
        display_name: 'Скаут (экономия)',
        description: 'Дешёвая модель, только чтение и поиск; наверх — сжатая сводка.',
      },
      {
        name: 'coder',
        display_name: 'Кодер (экономия)',
        description: 'Сильная модель: правит код и гоняет тесты.',
      },
    ],
    prompts: [{ id: 'orchestrator' }],
    snippet: 'disabled_tools = ["powershell"]\n\n[tools.bash]\nmax_output_bytes = 8000\n',
  };
}

/** Бэкапы mock-установок (новые сверху отдаёт `profilesPack`). */
const backups: PackBackup[] = [];

// ── Рабочая область оркестратора (шаг 5e MVP §5e) ───────────────────────────
//
// Mock не имеет доступа к файловой системе (нет `<cwd>/.vibe-shell/`), поэтому
// goal.md/plan.md выдаются из фикстуры: у трёх самых свежих корневых сессий
// с непустым `cwd`. Так в `npm run dev:mock` видно и плашку цели, и панель
// плана. Форма — та же, что отдаёт Rust `workspace_files`.

/** Пустой ответ «файлов нет» — как Rust для сессии без .vibe-shell/. */
const EMPTY_WORKSPACE: WorkspaceFiles = {
  goal_md: null,
  plan_md: null,
  goal_mtime_ms: 0,
  plan_mtime_ms: 0,
};

/** Фейковые файлы для сессии `n` (разные mtime — видно само изменение). */
function mockWorkspaceFilesFor(generatedAtMs: number, n: number): WorkspaceFiles {
  const goal = [
    `Сделать шаг ${n} плана MVP: плашка цели и панель плана`,
    'Критерий: тесты зелёные, плашка появляется при смене goal.md.',
    'Бюджет: 300k токенов.',
    '',
  ].join('\n');
  const plan = [
    '# План (оркестратор)',
    '',
    '## Этап 1 — разведка',
    '- [x] Изучить формат goal.md/plan.md',
    '- [x] Rust-команда чтения',
    '',
    '## Этап 2 — фронт',
    '- [ ] Плашка цели',
    '- [ ] Панель плана',
    `- [ ] Советчик подсказок (${n}/3)`,
    '',
  ].join('\n');
  return {
    goal_md: goal,
    plan_md: plan,
    goal_mtime_ms: generatedAtMs - 60_000 - n * 1_000,
    plan_mtime_ms: generatedAtMs - 90_000 - n * 1_000,
  };
}

/**
 * Три самые свежие корневые сессии с непустым `cwd` получают фейковые
 * goal.md/plan.md (в реальном приложении их пишет оркестратор).
 */
function mockWorkspaceFiles(snapshot: WorkspaceSnapshot): Map<SessionId, WorkspaceFiles> {
  const roots = snapshot.sessions
    .filter((session) => session.meta.cwd !== '' && session.identity.kind === 'Root')
    .sort((a, b) => b.updated_at_ms - a.updated_at_ms)
    .slice(0, 3);
  const map = new Map<SessionId, WorkspaceFiles>();
  roots.forEach((session, index) => {
    map.set(session.id, mockWorkspaceFilesFor(snapshot.generated_at_ms, index + 1));
  });
  return map;
}

function bannerFor(
  pane: PaneId,
  sessionId: SessionId,
  argv: string,
  rows: number,
  cols: number,
): Uint8Array {
  const text = [
    '\u001b[2J\u001b[H',
    '\u001b[1mvibe-shell · mock-режим\u001b[0m',
    `панель ${paneKey(pane)} · сессия ${sessionId}`,
    `бэкенд запустил бы: \u001b[36m${argv}\u001b[0m  (SP-3: argv строго из OpenMode)`,
    `размер: ${cols}x${rows}`,
    '',
    'это не PTY: интерактивный TUI vibe в mock недоступен,',
    'ввод эхится локально — так проверяется склейка чанков и ack.',
    '',
  ].join('\r\n');
  return encoder.encode(text);
}

/** argv по режиму открытия — тот же, что собрал бы `PtySpec::for_mode` (SP-3). */
function argvFor(mode: OpenMode): string {
  if ('Resume' in mode) return `vibe --resume ${mode.Resume.session_id}`;
  if ('Continue' in mode) return 'vibe -c';
  const agent = mode.New.agent;
  return agent === null ? 'vibe' : `vibe --agent ${agent}`;
}

/**
 * Переносит времена фикстуры к «сейчас» (экран Usage, план §3: окно
 * «последних 14 дней»). Фикстура сгенерирована в конце 2025-го и без
 * сдвига даёт пустое окно в `npm run dev:mock`; все 110 сессий лежат
 * в ней к тому же в диапазоне ~10 минут, поэтому времена ещё и линейно
 * растягиваются на 14 дней — свежие сессии остаются свежими (порядок
 * сохраняется, отображение реалистичное). Контракт при этом не меняется:
 * это дев-фикстура, а не данные `~/.vibe`. Свои снимки (тесты) не
 * переносятся.
 */
function rebaseFixtureTimes(snapshot: WorkspaceSnapshot): WorkspaceSnapshot {
  const now = Date.now();
  let newest = snapshot.generated_at_ms;
  let oldest = snapshot.generated_at_ms;
  for (const session of snapshot.sessions) {
    newest = Math.max(newest, session.updated_at_ms);
    oldest = Math.min(oldest, session.updated_at_ms);
  }
  // Растягиваем диапазон фикстуры на ~12,5 суток: самая свежая сессия —
  // «час назад», самая старая — с запасом внутри окна 14 дней (граница
  // окна — полночь 13 суток назад, в любой момент дня остаётся зазор).
  const ageSpan = 12.5 * 86_400_000;
  const delta = newest - oldest;
  const scale = delta > 0 ? ageSpan / delta : 1;
  const shift = (ms: number): number => now - 3_600_000 - (newest - ms) * scale;
  if (now - newest <= 0) return snapshot;
  return {
    ...snapshot,
    generated_at_ms: now,
    sessions: snapshot.sessions.map((session) => ({
      ...session,
      created_at_ms: shift(session.created_at_ms),
      updated_at_ms: shift(session.updated_at_ms),
    })),
  };
}

/** Создаёт mock-бэкенд. Ошибка контракта в фикстуре — исключение, а не тихий UI. */
export function createMockIpc(options: MockOptions = {}): MockIpc {
  const source = options.snapshot ?? fixture;
  if (!isWorkspaceSnapshot(source)) {
    const errors = validateWorkspaceSnapshot(source);
    throw {
      code: 'Internal',
      message: `mock: фикстура не соответствует контракту v1: ${errors.slice(0, 3).join('; ')}`,
      retryable: false,
      detail: errors.slice(0, 20).join('\n'),
    };
  }
  const snapshot = options.snapshot === undefined ? rebaseFixtureTimes(source) : source;
  // Фейковые goal.md/plan.md (§5e): у трёх свежих сессий — чтобы плашка цели
  // и панель плана были видны в dev:mock без реального PTY.
  const workspaceBySession = mockWorkspaceFiles(snapshot);

  // Список на ключ: сплит добавляет второй вид той же панели (см. `emit`).
  const subscribers = new Map<string, MockSubscriber[]>();
  const sizes = new Map<string, { rows: number; cols: number }>();
  const paneSessions = new Map<string, SessionId>();
  // argv, с которым панель открывалась (для баннера; New/Continue несут свой).
  const paneArgv = new Map<string, string>();
  const panes = new Map<string, PaneId>();
  const counters = { ackedBytes: 0, resizes: 0, writes: 0, seq: 0 };
  let nextTab = snapshot.tabs.reduce((max, tab) => Math.max(max, tab.id + 1), 0);
  // Счётчик New-панелей: у каждой свой `mock-new-<n>` (см. openSession).
  let nextNew = 0;

  // Подписчиков на одну панель может быть несколько: сплит-вид подписывается
  // на ту же панель-владелицу PTY (И1), как второй `terminal_stream` в Rust
  // (там у каждого вызова свой broadcast-ресивер).
  const emit = (pane: PaneId, bytes: Uint8Array): void => {
    const list = subscribers.get(paneKey(pane));
    if (list === undefined) return;
    counters.seq += 1;
    for (const subscriber of list) subscriber.onChunk({ seq: counters.seq, bytes });
  };

  const ipc: MockIpc = {
    mode: 'mock',
    debugState: () => ({
      ackedBytes: counters.ackedBytes,
      resizes: counters.resizes,
      writes: counters.writes,
      panes: panes.size,
      seq: counters.seq,
    }),

    coreSnapshot: () => Promise.resolve(clone(snapshot)),

    // Дефолт — «здоровое» окружение (баннер §6 скрыт); тесты подменяют
    // через `MockOptions.capabilities`, чтобы не собирать объект целиком.
    capabilities: (): Promise<Capabilities> =>
      Promise.resolve(
        options.capabilities ?? {
          can_open_session: true,
          can_split: true,
          can_interrupt_subagent: false,
          can_use_rpc: false,
          reason: null,
          vibe_home_exists: true,
          vibe_bin: '/home/u/.local/bin/vibe',
        },
      ),

    openSession: (mode: OpenMode): Promise<OpenResult> => {
      // Каждая New — своя панель (реальный демон спавнит отдельный PTY);
      // Resume/Continue переиспользуются по ключу сессии, как в CORE (§4.5).
      const sessionId =
        'Resume' in mode
          ? mode.Resume.session_id
          : 'Continue' in mode
            ? 'mock-continue'
            : `mock-new-${(nextNew += 1)}`;
      for (const [key, existing] of paneSessions) {
        if (existing === sessionId) {
          const pane = panes.get(key);
          if (pane) return Promise.resolve({ pane, session_id: sessionId });
        }
      }
      const pane: PaneId = { tab: nextTab, leaf: 0 };
      nextTab += 1;
      paneSessions.set(paneKey(pane), sessionId);
      paneArgv.set(paneKey(pane), argvFor(mode));
      panes.set(paneKey(pane), pane);
      sizes.set(paneKey(pane), { rows: 24, cols: 80 });
      return Promise.resolve({ pane, session_id: sessionId });
    },

    closePane: (pane: PaneId): Promise<void> => {
      const key = paneKey(pane);
      subscribers.delete(key);
      paneSessions.delete(key);
      paneArgv.delete(key);
      panes.delete(key);
      sizes.delete(key);
      return Promise.resolve();
    },

    paneWrite: (pane: PaneId, data: Uint8Array): Promise<void> => {
      counters.writes += 1;
      const text = new TextDecoder().decode(data).replace(/\r(?!\n)/g, '\r\n');
      // Локальная эхо-печать: единственный способ увидеть ввод без PTY.
      queueMicrotask(() => emit(pane, encoder.encode(text)));
      return Promise.resolve();
    },

    paneResize: (pane: PaneId, rows: number, cols: number): Promise<void> => {
      counters.resizes += 1;
      sizes.set(paneKey(pane), { rows, cols });
      return Promise.resolve();
    },

    paneAck: (_pane: PaneId, bytes: number): Promise<void> => {
      counters.ackedBytes += bytes;
      return Promise.resolve();
    },

    paneSnapshot: (pane: PaneId): Promise<PaneSnapshot> => {
      const size = sizes.get(paneKey(pane)) ?? { rows: 24, cols: 80 };
      const sessionId = paneSessions.get(paneKey(pane)) ?? 'mock-session';
      const argv = paneArgv.get(paneKey(pane)) ?? `vibe --resume ${sessionId}`;
      const ansiBytes = bannerFor(pane, sessionId, argv, size.rows, size.cols);
      const ansi_b64 = btoa(String.fromCharCode(...ansiBytes));
      return Promise.resolve({ ansi_b64, rows: size.rows, cols: size.cols, truncated: false, reason: null });
    },

    splitPane: (at, _dir, _ratio) => {
      const leaf = at.leaf + 1;
      const pane: PaneId = { tab: at.tab, leaf };
      panes.set(paneKey(pane), pane);
      return Promise.resolve(pane);
    },

    setRatio: () => Promise.resolve(),
    tabAdd: (): Promise<TabId> => {
      const id = nextTab;
      nextTab += 1;
      return Promise.resolve(id);
    },
    tabClose: () => Promise.resolve(),
    setPin: () => Promise.resolve(),
    setAlias: () => Promise.resolve(),
    // FR-5 вырезан из v0.1: mock честно отвечает тем же кодом, что Rust при выключенном RPC.
    subagentInterrupt: () =>
      Promise.reject({
        code: 'RpcUnavailable',
        message: 'mock: RPC выключен, interrupt недоступен',
        retryable: false,
        detail: null,
      } satisfies Problem),

    // ── Profiles (шаг 4 MVP §4): установка «в памяти» — реальный ~/.vibe
    // в mock-режиме не трогается, но контракт тот же, что у Rust. ──
    profilesPack: (): Promise<ProfilesListing> =>
      Promise.resolve({
        packs: clone([mockPack()]),
        backups: clone([...backups].reverse()),
      }),

    profilesPreview: (pack: string): Promise<string> =>
      Promise.resolve(
        [
          `Пак ${pack} — что изменится в ~/.vibe (mock, запись в память):`,
          '  [+] NEW       agents/orchestrator.toml',
          '  [+] NEW       agents/scout.toml',
          '  [+] NEW       agents/coder.toml',
          '  [~] MODIFIED  prompts/orchestrator.md',
          '  config.toml — merge с config-snippet.toml:',
          '  [+] NEW       disabled_tools',
          '  [~] MODIFIED  tools.bash.max_output_bytes: 65536 → 8000',
          '  Внимание: config.toml переписывается целиком — комментарии в нём теряются.',
        ].join('\n'),
      ),

    profilesInstall: (pack: string): Promise<string> => {
      const ts = `${Date.now()}`;
      backups.push({ ts, pack, created_at_ms: Date.now(), files: ['agents/scout.toml', 'config.toml'] });
      return Promise.resolve(ts);
    },

    profilesUninstall: (ts: string): Promise<void> => {
      const index = backups.findIndex((backup) => backup.ts === ts);
      if (index === -1) {
        return Promise.reject({
          code: 'NotFound',
          message: `mock: бэкап ${ts} не найден`,
          retryable: false,
          detail: null,
        } satisfies Problem);
      }
      backups.splice(index, 1);
      return Promise.resolve();
    },

    // ── Рабочая область (§5e): фикстура вместо `<cwd>/.vibe-shell/`. ──
    workspaceFiles: (sessionId: SessionId): Promise<WorkspaceFiles> => {
      const entry = workspaceBySession.get(sessionId);
      return Promise.resolve(clone(entry ?? EMPTY_WORKSPACE));
    },

    terminalStream: (pane, onChunk, onExit) => {
      const key = paneKey(pane);
      const subscriber: MockSubscriber = { onChunk, onExit };
      const list = subscribers.get(key) ?? [];
      list.push(subscriber);
      subscribers.set(key, list);
      const size = sizes.get(key) ?? { rows: 24, cols: 80 };
      const sessionId = paneSessions.get(key) ?? 'mock-session';
      const argv = paneArgv.get(paneKey(pane)) ?? `vibe --resume ${sessionId}`;
      queueMicrotask(() => emit(pane, bannerFor(pane, sessionId, argv, size.rows, size.cols)));
      return Promise.resolve(() => {
        // Уходит один вид (расхлоп сплита) — соседи по панели остаются в эфире.
        const current = subscribers.get(key) ?? [];
        subscribers.set(
          key,
          current.filter((item) => item !== subscriber),
        );
      });
    },

    subscribe: (handler: (event: VsEvent) => void): Promise<() => void> => {
      let active = true;
      queueMicrotask(() => {
        if (!active) return;
        handler({ type: 'health', health: clone(snapshot.health) });
        handler({ type: 'board', snapshot: clone(snapshot) });
      });
      return Promise.resolve(() => {
        active = false;
      });
    },
  };

  return ipc;
}

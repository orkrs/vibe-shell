/**
 * `ipc.ts` — единственная точка вызова Rust из JS (план §3.1, §4.9).
 *
 * Имена команд — ровно из §4.9 (`core_snapshot`, `open_session`, `pane_write`, …).
 * Менять их без APP и ARCH запрещено. Аргументы с составными именами уходят в
 * camelCase (`sessionId`, `child`): так по умолчанию ждёт `#[tauri::command]`
 * в Tauri 2 (`rename_all = "camelCase"`).
 *
 * Rust-команд пока нет (их делает APP параллельно, T23). Поэтому:
 *   * весь мост изолирован в этом файле;
 *   * есть mock-режим (`npm run dev:mock`) на фикстуре из 110 сессий —
 *     UI поднимается без Tauri и без `~/.vibe`;
 *   * байты терминала идут через `Channel` (ArrayBuffer в xterm.js, без base64),
 *     ввод — числовым массивом (`Vec<u8>` в serde), см. `paneWrite`.
 *
 * Ошибки Rust (`Result<_, Problem>`) приходят как JSON `Problem`; всё остальное
 * заворачивается в `Problem{code:"Internal"}` функцией {@link asProblem}.
 */

import {
  isProblem,
  isWorkspaceSnapshot,
  validateWorkspaceSnapshot,
  type Health,
  type ObservedStatus,
  type OpenMode,
  type PaneId,
  type Problem,
  type SessionId,
  type SplitDir,
  type Subagent,
  type TabId,
  type TabKind,
  type WorkspaceSnapshot,
} from './contracts';

// ---- DTO вне `vs-model` (контракты §4.8/§4.9) ----------------------------

/** `AppCore::open_session` → §4.8 `OpenResult`. */
export interface OpenResult {
  pane: PaneId;
  session_id: SessionId;
}

/** §4.8 `Capabilities` — единственный источник правды о доступности кнопок (риск R-4). */
export interface Capabilities {
  can_open_session: boolean;
  can_split: boolean;
  can_interrupt_subagent: boolean;
  can_use_rpc: boolean;
  reason: Problem | null;
  /**
   * Существует ли каталог `~/.vibe` (шаг 6 плана MVP §6): без него нет ни
   * сессий, ни конфига — UI показывает баннер «Нет ~/.vibe». Отдаётся даже
   * когда ядро не поднялось (APP-фолбэк в `core_link.rs`).
   */
  vibe_home_exists: boolean;
  /**
   * Путь к найденному бинарю `vibe`; `null` — не найден по настроенному пути
   * (`VIBE_SHELL_VIBE_BIN` или `~/.local/bin/vibe`) — UI показывает баннер
   * «vibe не найден». Бинарь не запускается: только существование пути.
   */
  vibe_bin: string | null;
}

/** Причина неполного снапшота экрана (`vs_termstate::SnapshotGap`). */
export type SnapshotGap = 'BudgetExceeded' | 'NoParser';

/** `pane_snapshot` → §4.8 `vs_termstate::Snapshot` (ANSI-байты в base64, P2 docs/13 §2.4). */
export interface PaneSnapshot {
  ansi_b64: string;
  rows: number;
  cols: number;
  truncated: boolean;
  reason: SnapshotGap | null;
}

/** Итог PTY-процесса панели. */
export interface ExitInfo {
  code: number | null;
  signal: number | null;
}

// ---- DTO экрана Profiles (шаг 4 MVP §4; DTO живут в Rust `src/dto.rs`,
// в контракт vs-model не входят — поэтому и здесь, а не в contracts.ts) ----

/** Агент пака: имя профиля (`vibe --agent <name>`) и карточка для списка. */
export interface PackAgent {
  name: string;
  display_name: string;
  description: string;
}

/** Промпт пака: `system_prompt_id` → `~/.vibe/prompts/<id>.md`. */
export interface PackPrompt {
  id: string;
}

/** Один пак профилей из каталога `packs/`. */
export interface Pack {
  name: string;
  /** Первый абзац README пака. */
  about: string;
  agents: PackAgent[];
  prompts: PackPrompt[];
  /** Сырой текст `config-snippet.toml`. */
  snippet: string;
}

/** Бэкап одной установки (для Uninstall): каталог `~/.vibe-shell/backups/<ts>/`. */
export interface PackBackup {
  /** Имя каталога; его же принимает `profilesUninstall`. */
  ts: string;
  pack: string;
  created_at_ms: number;
  /** Затронутые файлы (пути относительно `~/.vibe`). */
  files: string[];
}

/** Ответ `profiles_pack`: паки + бэкапы. */
export interface ProfilesListing {
  packs: Pack[];
  backups: PackBackup[];
}

// ---- DTO файлов рабочей области (шаг 5e MVP §5e; живёт в Rust `src/dto.rs`,
// в контракт vs-model не входит — как ProfilesListing) ---------------------

/**
 * `goal.md`/`plan.md` из `<cwd сессии>/.vibe-shell/` (их пишет сам
 * оркестратор по промпту профиля; оболочка только читает). Отсутствие
 * файла — `null` + `0`, не ошибка.
 */
export interface WorkspaceFiles {
  goal_md: string | null;
  plan_md: string | null;
  /** mtime `goal.md`, unix-мс; фронт ловит изменения цели по нему. */
  goal_mtime_ms: number;
  /** mtime `plan.md`, unix-мс. */
  plan_mtime_ms: number;
}

/** Кусок вывода панели: `seq` — монотонный номер от демона, если APP его отдаёт. */
export interface PaneChunk {
  seq: number | null;
  bytes: Uint8Array;
}

/** События `vs://…` (§4.9). Данные терминала сюда не идут — только каналом. */
export type VsEvent =
  | { type: 'board'; snapshot: WorkspaceSnapshot }
  | { type: 'status'; session_id: SessionId; status: ObservedStatus }
  | { type: 'health'; health: Health }
  | { type: 'exit'; pane: PaneId; exit: ExitInfo }
  | { type: 'subagents'; session_id: SessionId; items: Subagent[] }
  | { type: 'problem'; problem: Problem };

/** Порт бэкенда для `terminal/` (реализуется здесь, а не в xterm-коде). */
export interface TerminalPort {
  paneWrite(pane: PaneId, data: Uint8Array): Promise<void>;
  paneResize(pane: PaneId, rows: number, cols: number): Promise<void>;
  paneAck(pane: PaneId, bytes: number): Promise<void>;
  terminalStream(
    pane: PaneId,
    onChunk: (chunk: PaneChunk) => void,
    onExit: (exit: ExitInfo) => void,
  ): Promise<() => void>;
}

/** Полный набор обёрток над §4.9. */
export interface VsIpc extends TerminalPort {
  readonly mode: 'tauri' | 'mock';
  coreSnapshot(): Promise<WorkspaceSnapshot>;
  capabilities(): Promise<Capabilities>;
  openSession(mode: OpenMode): Promise<OpenResult>;
  closePane(pane: PaneId): Promise<void>;
  paneSnapshot(pane: PaneId): Promise<PaneSnapshot>;
  splitPane(at: PaneId, dir: SplitDir, ratio: number): Promise<PaneId>;
  setRatio(at: PaneId, ratio: number): Promise<void>;
  tabAdd(sessionId: SessionId, kind: TabKind): Promise<TabId>;
  tabClose(tab: TabId): Promise<void>;
  setPin(sessionId: SessionId, pinned: boolean): Promise<void>;
  setAlias(sessionId: SessionId, alias: string | null): Promise<void>;
  subagentInterrupt(child: SessionId): Promise<void>;
  /**
   * Экран Profiles (шаг 4 MVP §4). `profilesInstall` — единственный путь
   * записи в `~/.vibe` (по явному клику, с бэкапом на стороне Rust).
   */
  profilesPack(): Promise<ProfilesListing>;
  /** Diff-подобное превью установки пака (маркеры `[+]`/`[~]`/`[=]`). */
  profilesPreview(pack: string): Promise<string>;
  /** Установка пака; возвращает имя созданного бэкапа (ts). */
  profilesInstall(pack: string): Promise<string>;
  /** Восстановление из бэкапа `<ts>`. */
  profilesUninstall(ts: string): Promise<void>;
  /**
   * `goal.md`/`plan.md` рабочей области активной сессии (§5e). Только
   * чтение: файлы пишет сам оркестратор.
   */
  workspaceFiles(sessionId: SessionId): Promise<WorkspaceFiles>;
  /** Подписка на `vs://*`; возвращает функцию отписки. */
  subscribe(handler: (event: VsEvent) => void): Promise<() => void>;
}

// ---- нормализация ошибок и байт ------------------------------------------

/** Ошибка из `invoke` → `Problem` (§4.1). Никогда не теряет текст. */
export function asProblem(error: unknown): Problem {
  if (isProblem(error)) return error;
  if (error instanceof Error) {
    return { code: 'Internal', message: error.message, retryable: false, detail: error.stack ?? null };
  }
  if (typeof error === 'string') {
    const [code, ...rest] = error.split(':');
    const known = rest.length > 0 && CODE_SET.has((code ?? '').trim());
    return known
      ? {
          code: (code ?? '').trim() as Problem['code'],
          message: rest.join(':').trim(),
          retryable: false,
          detail: null,
        }
      : { code: 'Internal', message: error, retryable: false, detail: null };
  }
  return { code: 'Internal', message: JSON.stringify(error) ?? 'неизвестная ошибка', retryable: false, detail: null };
}

const CODE_SET = new Set<string>([
  'DaemonDown',
  'DaemonProtocol',
  'PaneNotFound',
  'SpawnFailed',
  'LeaseConflict',
  'RpcUnavailable',
  'RpcConflict',
  'RpcExperimentalUnavailable',
  'StoreUnavailable',
  'NotFound',
  'Io',
  'Internal',
]);

function toBytes(value: unknown): Uint8Array | null {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  if (Array.isArray(value)) {
    const numbers = value.filter((item): item is number => typeof item === 'number');
    return Uint8Array.from(numbers);
  }
  return null;
}

/**
 * Разбор сообщения канала `terminal_stream`.
 *
 * APP (T23) кладёт в `Channel<InvokeResponseBody>` либо сырой буфер (так отдаёт
 * `InvokeResponseBody::Raw`), либо объект `{seq, bytes}` / `{exit}`. Обе формы
 * приняты, чтобы контракт канала не был выдуман за APP.
 */
export function decodeStreamMessage(
  message: unknown,
): { chunk: PaneChunk } | { exit: ExitInfo } | null {
  if (message !== null && typeof message === 'object' && !ArrayBuffer.isView(message) && !(message instanceof ArrayBuffer) && !Array.isArray(message)) {
    const record = message as Record<string, unknown>;
    if ('exit' in record) {
      const exit = record['exit'];
      if (exit !== null && typeof exit === 'object') {
        const raw = exit as Record<string, unknown>;
        return {
          exit: {
            code: typeof raw['code'] === 'number' ? raw['code'] : null,
            signal: typeof raw['signal'] === 'number' ? raw['signal'] : null,
          },
        };
      }
      return { exit: { code: null, signal: null } };
    }
    if ('bytes' in record) {
      const bytes = toBytes(record['bytes']);
      if (bytes === null) return null;
      const seq = typeof record['seq'] === 'number' ? record['seq'] : null;
      return { chunk: { seq, bytes } };
    }
    return null;
  }
  const bytes = toBytes(message);
  return bytes === null ? null : { chunk: { seq: null, bytes } };
}

// ---- транспорт Tauri -----------------------------------------------------

// S7/D4 (docs/13 §1.3, §2.1): бэкенд шлёт 6 событий — `vs://problem` раньше молча
// выбрасывался фронтом. Теперь слушаем все.
const EVENT_NAMES = ['vs://board', 'vs://status', 'vs://health', 'vs://exit', 'vs://subagents', 'vs://problem'] as const;

function isTauriRuntime(): boolean {
  return typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window;
}

async function createTauriIpc(): Promise<VsIpc> {
  // Динамический импорт: mock-режим и vitest не тянут Tauri-клиент.
  const { invoke, Channel } = await import('@tauri-apps/api/core');
  const { listen } = await import('@tauri-apps/api/event');

  const call = async <T>(command: string, args?: Record<string, unknown>): Promise<T> => {
    try {
      return await invoke<T>(command, args);
    } catch (error) {
      throw asProblem(error);
    }
  };

  const ipc: VsIpc = {
    mode: 'tauri',
    coreSnapshot: async () => {
      const snapshot = await call<unknown>('core_snapshot');
      if (!isWorkspaceSnapshot(snapshot)) {
        const errors = validateWorkspaceSnapshot(snapshot);
        throw {
          code: 'Internal',
          message: `снимок доски не соответствует контракту v1: ${errors.slice(0, 3).join('; ')}`,
          retryable: false,
          detail: errors.slice(0, 20).join('\n'),
        } satisfies Problem;
      }
      return snapshot;
    },
    capabilities: () => call<Capabilities>('capabilities'),
    openSession: (mode) => call<OpenResult>('open_session', { mode }),
    closePane: (pane) => call<void>('close_pane', { pane }),
    paneWrite: (pane, data) =>
      // `Vec<u8>` в serde принимает массив чисел; вложенные типизированные массивы
      // Tauri в JSON-аргументах не передаёт. Для ввода (клавиши/паста) это дёшево;
      // см. KNOWN GAPS отчёта про большой paste.
      call<void>('pane_write', { pane, data: Array.from(data) }),
    paneResize: (pane, rows, cols) => call<void>('pane_resize', { pane, rows, cols }),
    paneAck: (pane, bytes) => call<void>('pane_ack', { pane, bytes }),
    paneSnapshot: (pane) => call<PaneSnapshot>('pane_snapshot', { pane }),
    splitPane: (at, dir, ratio) => call<PaneId>('split_pane', { at, dir, ratio }),
    setRatio: (at, ratio) => call<void>('set_ratio', { at, ratio }),
    tabAdd: (sessionId, kind) => call<TabId>('tab_add', { sessionId, kind }),
    tabClose: (tab) => call<void>('tab_close', { tab }),
    setPin: (sessionId, pinned) => call<void>('set_pin', { sessionId, pinned }),
    setAlias: (sessionId, alias) => call<void>('set_alias', { sessionId, alias }),
    subagentInterrupt: (child) => call<void>('subagent_interrupt', { child }),
    profilesPack: () => call<ProfilesListing>('profiles_pack'),
    profilesPreview: (pack) => call<string>('profiles_preview', { pack }),
    profilesInstall: (pack) => call<string>('profiles_install', { pack }),
    profilesUninstall: (ts) => call<void>('profiles_uninstall', { ts }),
    workspaceFiles: (sessionId) => call<WorkspaceFiles>('workspace_files', { sessionId }),
    terminalStream: async (pane, onChunk, onExit) => {
      const channel = new Channel<unknown>();
      let closed = false;
      channel.onmessage = (message: unknown) => {
        if (closed) return;
        const decoded = decodeStreamMessage(message);
        if (decoded === null) return;
        if ('exit' in decoded) onExit(decoded.exit);
        else onChunk(decoded.chunk);
      };
      await call<void>('terminal_stream', { pane, channel });
      // У Tauri `Channel` нет отписки: закрытие делает APP при `close_pane`
      // (T23). До этого просто перестаём доставлять байты в xterm.
      return () => {
        closed = true;
      };
    },
    subscribe: async (handler) => {
      const unlisteners: Array<() => void> = [];
      for (const name of EVENT_NAMES) {
        unlisteners.push(await listen<unknown>(name, (event) => dispatchEvent(name, event.payload, handler)));
      }
      return () => {
        for (const off of unlisteners) off();
      };
    },
  };
  return ipc;
}

function dispatchEvent(name: string, payload: unknown, handler: (event: VsEvent) => void): void {
  switch (name) {
    case 'vs://board':
      if (isWorkspaceSnapshot(payload)) handler({ type: 'board', snapshot: payload });
      else handler({ type: 'problem', problem: asProblem('Internal: событие vs://board не прошло валидацию контракта') });
      return;
    case 'vs://status': {
      const record = payload as { session_id?: unknown; status?: unknown } | null;
      if (record && typeof record.session_id === 'string' && record.status) {
        handler({ type: 'status', session_id: record.session_id, status: record.status as ObservedStatus });
      }
      return;
    }
    case 'vs://health': {
      const health = payload as Health | null;
      if (health && typeof health === 'object') handler({ type: 'health', health });
      return;
    }
    case 'vs://exit': {
      const record = payload as { pane?: unknown; exit?: unknown } | null;
      const pane = record?.pane as PaneId | undefined;
      const exit = record?.exit as ExitInfo | undefined;
      if (pane && exit) handler({ type: 'exit', pane, exit });
      return;
    }
    case 'vs://subagents': {
      const record = payload as { session_id?: unknown; items?: unknown } | null;
      if (record && typeof record.session_id === 'string' && Array.isArray(record.items)) {
        handler({ type: 'subagents', session_id: record.session_id, items: record.items as Subagent[] });
      }
      return;
    }
    case 'vs://problem': {
      if (payload !== null && typeof payload === 'object') {
        handler({ type: 'problem', problem: asProblem(payload) });
      }
      return;
    }
    default:
      return;
  }
}

// ---- точка входа ---------------------------------------------------------

/** Опции подключения; `mock` форсирует mock-транспорт (так делает `npm run dev:mock`). */
export interface ConnectOptions {
  mock?: boolean;
}

/**
 * Подключается к бэкенду: Tauri, если приложение запущено в webview, иначе mock.
 * `npm run dev:mock` включает mock принудительно (`VITE_VS_MOCK=1`).
 */
export async function connect(options: ConnectOptions = {}): Promise<VsIpc> {
  const envMock = import.meta.env.VITE_VS_MOCK === '1';
  const useMock = options.mock ?? (envMock || !isTauriRuntime());
  if (useMock) {
    const { createMockIpc } = await import('./mock/ipc-mock');
    return createMockIpc();
  }
  return createTauriIpc();
}

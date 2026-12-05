/**
 * `contracts.ts` — зеркало DTO `crates/vs-model` (контракт §4.10 плана).
 *
 * Владелец файла — ARCH; правки — только вместе с `vs-model`. Расхождение
 * ловится трижды:
 *   1. `node scripts/check-contracts.mjs` — сверка `contracts.ts` ↔ Rust-исходники
 *      `crates/vs-model/src/*.rs` ↔ golden-JSON (запускается в `npm run build`);
 *   2. `npm run test:contracts` — golden-JSON обязан проходить рантайм-валидатор;
 *   3. golden-тест T03 на стороне Rust (`cargo test -p vs-model golden`).
 *
 * Форма JSON зафиксирована файлом `crates/vs-model/tests/golden/workspace_snapshot.json`,
 * а не этим комментарием: ключи `snake_case`, enum'ы тегированы снаружи
 * (`"Idle"`, `{"Running":{"active_turn":null}}`), newtype-id — обычные строки/числа.
 */

/** Версия контракта между крейтами и фронтом (bump — только с `docs/contracts-changelog.md`). */
export const CONTRACT_VERSION = 1;

/** Идентификатор сессии: `"<uuid>"` у корней, `"child-<hex>"` у субагентов (факт §1). */
export type SessionId = string;
/** Нормализованный абсолютный `cwd` проекта без хвостового `/` (newtype `ProjectId` → строка). */
export type ProjectId = string;
/** Идентификатор вкладки (newtype `TabId` → число); `Display` в Rust — `"t7"`. */
export type TabId = number;

/** Ключ панели: вкладка + номер листа. `Display` в Rust — `"t7:0"`. */
export interface PaneId {
  tab: TabId;
  leaf: number;
}

// ---- состояние сессии ----------------------------------------------------

/** Что именно нужно от человека (`blocked:kind=permission|question`). */
export type BlockKind = 'Permission' | 'Question';

/**
 * Состояние сессии.
 *
 * Инвариант §4.1(1): `Blocked` приходит ТОЛЬКО из живого PTY/заголовка/эвристики
 * (`Osc7501|WindowTitle|ScreenHeuristic`), из файлов — никогда (факт §1, §5.1).
 */
export type SessionStatus =
  | 'Unknown'
  | 'Idle'
  | { Running: { active_turn: string | null } }
  | { Blocked: { kind: BlockKind } }
  | { Failed: { message: string } }
  | { Exited: { code: number | null; signal: number | null } };

/** Откуда взят статус; при `WindowTitle`/`ScreenHeuristic` UI показывает «эвристика». */
export type StatusSource =
  | 'Osc7501'
  | 'WindowTitle'
  | 'ScreenHeuristic'
  | 'FileSummary'
  | 'Rpc'
  | 'PaneExit';

/** Статус вместе с источником и временем наблюдения (unix ms). */
export interface ObservedStatus {
  status: SessionStatus;
  source: StatusSource;
  at_ms: number;
}

// ---- карточки ------------------------------------------------------------

/** Расход токенов; в файлах Vibe часто `null` (факт §1). */
export interface Tokens {
  input: number;
  output: number;
  total: number;
  cached_input: number | null;
}

/** Роль сессии в дереве (`identity.kind`). */
export type IdentityKind = 'Root' | 'Subagent';

/** Идентичность сессии из `entry.identity`; `depth` в данных Vibe только 0 и 1. */
export interface Identity {
  kind: IdentityKind;
  session_id: SessionId;
  root_session_id: SessionId;
  parent_session_id: SessionId | null;
  depth: number;
}

/** Поля `entry.metadata` из `listing-summary.json` (факт §1). */
export interface SessionMeta {
  cwd: string;
  origin_cwd: string | null;
  active_model: string | null;
  agent_name: string | null;
  approval_policy: string | null;
  reasoning_effort: string | null;
}

/** Папка в дереве (нормализованный `metadata.cwd`). */
export interface Project {
  id: ProjectId;
  path: string;
  name: string;
  pinned: boolean;
  /** Корневые сессии проекта: дети сюда не попадают (И2). */
  session_ids: SessionId[];
  blocked_count: number;
  running_count: number;
}

/** Карточка сессии для дерева и снимка. */
export interface Session {
  id: SessionId;
  project_id: ProjectId;
  identity: Identity;
  /** `title` из файла; `null` у 95 из 99 сессий (факт §1). */
  title: string | null;
  /** `title || alias || первая строка preview || "сессия <8 hex>"` (считает STORE). */
  display_name: string;
  /** Превью последнего сообщения; в дереве показывается первая строка. */
  preview: string;
  status: ObservedStatus;
  tokens: Tokens | null;
  context: Tokens | null;
  meta: SessionMeta;
  pinned: boolean;
  archived: boolean;
  /** Дети этой сессии (только у корней). */
  subagent_ids: SessionId[];
  created_at_ms: number;
  updated_at_ms: number;
}

// ---- вложения ------------------------------------------------------------

/** Состояние вложения-субагента. */
export type SubagentState =
  | 'Unknown'
  | 'Running'
  | 'Waiting'
  | 'Interrupted'
  | 'Failed'
  | 'Done'
  | 'Closed';

/** Источник данных о вложении; `FilesOnly` ⇒ `model/usage/cost_usd/steps` = `null` (факт §5.2). */
export type SubagentSource = 'FilesOnly' | 'RpcOnly' | 'FilesAndRpc';

/** Вложение — субагент сессии. */
export interface Subagent {
  session_id: SessionId;
  parent_session_id: SessionId;
  root_session_id: SessionId;
  agent_name: string | null;
  agent_type: string | null;
  state: SubagentState;
  model: string | null;
  usage: Tokens | null;
  cost_usd: number | null;
  steps: number | null;
  session_dir: string;
  source: SubagentSource;
}

// ---- вкладки и раскладка -------------------------------------------------

/** Вид вкладки. Реальны в v0.1 только `Terminal|Subagents` (§4.1(4)). */
export type TabKind = 'Terminal' | 'Subagents' | 'Approvals' | 'History' | 'Packages';

/** Вкладка сессии. */
export interface Tab {
  id: TabId;
  session_id: SessionId;
  kind: TabKind;
  title: string;
  closeable: boolean;
}

/** Направление сплита: `Horizontal` — панели слева-справа. */
export type SplitDir = 'Horizontal' | 'Vertical';

/** Нижняя граница доли `first` в сплите. */
export const RATIO_MIN = 0.1;
/** Верхняя граница доли `first` в сплите. */
export const RATIO_MAX = 0.9;

/** Узел раскладки: лист-панель или сплит с `ratio` (доля `first`). */
export type LayoutNode =
  | { Leaf: { pane: PaneId } }
  | { Split: { dir: SplitDir; ratio: number; first: LayoutNode; second: LayoutNode } };

/** Раскладка одной сессии. */
export interface SessionLayout {
  session_id: SessionId;
  root: LayoutNode;
}

// ---- здоровье ------------------------------------------------------------

/** Здоровье демона PTY. */
export type DaemonHealth =
  | 'Down'
  | 'Starting'
  | { Ready: { pid: number; panes: number } }
  | 'Unresponsive';

/** Здоровье плоскости RPC; `server_version` — из `serverInfo.version` (факт §2). */
export type RpcHealth =
  | 'Disabled'
  | 'Connecting'
  | { Ready: { server_version: string } }
  | { Degraded: { reason: string } };

/** Общее здоровье оболочки; UI строит индикаторы только отсюда. */
export interface Health {
  daemon: DaemonHealth;
  rpc: RpcHealth;
  warnings: string[];
}

// ---- снимок для фронта ---------------------------------------------------

/** Полный снимок доски — единственный источник данных дерева (T26). */
export interface WorkspaceSnapshot {
  contract_version: number;
  generated_at_ms: number;
  projects: Project[];
  sessions: Session[];
  subagents: Subagent[];
  tabs: Tab[];
  layouts: SessionLayout[];
  health: Health;
}

// ---- ошибки на границе UI ------------------------------------------------

/** Машиночитаемый код проблемы (`Display` в Rust — `snake_case`). */
export type ProblemCode =
  | 'DaemonDown'
  | 'DaemonProtocol'
  | 'PaneNotFound'
  | 'SpawnFailed'
  | 'LeaseConflict'
  | 'RpcUnavailable'
  | 'RpcConflict'
  | 'RpcExperimentalUnavailable'
  | 'StoreUnavailable'
  | 'NotFound'
  | 'Io'
  | 'Internal'
  | 'TooManyPanes';

/** Проблема для человека; «повторить» — только при `retryable`. */
export interface Problem {
  code: ProblemCode;
  message: string;
  retryable: boolean;
  detail: string | null;
}

// ---- запуск сессии -------------------------------------------------------

/**
 * Режим открытия. Форма argv — по SP-3 (GO): `Resume` ⇒ `["--resume", id]`,
 * `Continue` ⇒ `["-c"]`, `New` ⇒ `[]` либо `["--agent", name]` при выбранном
 * профиле (MVP §2; `agent: null` — профиль по умолчанию).
 */
export type OpenMode =
  | { Resume: { session_id: SessionId } }
  | { Continue: { cwd: string } }
  | { New: { cwd: string; agent: string | null } };

/** Полное описание PTY-процесса (исполняет `vs-pty`, не фронт). */
export interface PtySpec {
  program: string;
  args: string[];
  cwd: string;
  env: [string, string][];
  rows: number;
  cols: number;
  detach: boolean;
}

// ---- машиночитаемая форма (рантайм-валидатор + гейт check-contracts) -----

/**
 * Спецификация значения: `'string' | 'number' | 'boolean' | 'null'`,
 * `<Имя>` — запись [`CONTRACT_SHAPE`], `X[]` — массив, `A|B` — один из вариантов.
 */
type Spec = string;

/** Таблица форм: структуры (ключ → спека поля) и тегированные enum'ы. */
export interface ContractShape {
  readonly structs: Readonly<Record<string, Readonly<Record<string, Spec>>>>;
  readonly enums: Readonly<
    Record<string, Readonly<Record<string, Readonly<Record<string, Spec>> | null>>>
  >;
}

const STRUCTS: Record<string, Record<string, Spec>> = {
  PaneId: { tab: 'number', leaf: 'number' },
  Tokens: {
    input: 'number',
    output: 'number',
    total: 'number',
    cached_input: 'number|null',
  },
  Identity: {
    kind: 'IdentityKind',
    session_id: 'SessionId',
    root_session_id: 'SessionId',
    parent_session_id: 'SessionId|null',
    depth: 'number',
  },
  SessionMeta: {
    cwd: 'string',
    origin_cwd: 'string|null',
    active_model: 'string|null',
    agent_name: 'string|null',
    approval_policy: 'string|null',
    reasoning_effort: 'string|null',
  },
  ObservedStatus: { status: 'SessionStatus', source: 'StatusSource', at_ms: 'number' },
  Project: {
    id: 'ProjectId',
    path: 'string',
    name: 'string',
    pinned: 'boolean',
    session_ids: 'SessionId[]',
    blocked_count: 'number',
    running_count: 'number',
  },
  Session: {
    id: 'SessionId',
    project_id: 'ProjectId',
    identity: 'Identity',
    title: 'string|null',
    display_name: 'string',
    preview: 'string',
    status: 'ObservedStatus',
    tokens: 'Tokens|null',
    context: 'Tokens|null',
    meta: 'SessionMeta',
    pinned: 'boolean',
    archived: 'boolean',
    subagent_ids: 'SessionId[]',
    created_at_ms: 'number',
    updated_at_ms: 'number',
  },
  Subagent: {
    session_id: 'SessionId',
    parent_session_id: 'SessionId',
    root_session_id: 'SessionId',
    agent_name: 'string|null',
    agent_type: 'string|null',
    state: 'SubagentState',
    model: 'string|null',
    usage: 'Tokens|null',
    cost_usd: 'number|null',
    steps: 'number|null',
    session_dir: 'string',
    source: 'SubagentSource',
  },
  Tab: {
    id: 'TabId',
    session_id: 'SessionId',
    kind: 'TabKind',
    title: 'string',
    closeable: 'boolean',
  },
  SessionLayout: { session_id: 'SessionId', root: 'LayoutNode' },
  Health: { daemon: 'DaemonHealth', rpc: 'RpcHealth', warnings: 'string[]' },
  WorkspaceSnapshot: {
    contract_version: 'number',
    generated_at_ms: 'number',
    projects: 'Project[]',
    sessions: 'Session[]',
    subagents: 'Subagent[]',
    tabs: 'Tab[]',
    layouts: 'SessionLayout[]',
    health: 'Health',
  },
  Problem: {
    code: 'ProblemCode',
    message: 'string',
    retryable: 'boolean',
    detail: 'string|null',
  },
  PtySpec: {
    program: 'string',
    args: 'string[]',
    cwd: 'string',
    env: 'string[][]',
    rows: 'number',
    cols: 'number',
    detach: 'boolean',
  },
};

const ENUMS: Record<string, Record<string, Record<string, Spec> | null>> = {
  BlockKind: { Permission: null, Question: null },
  SessionStatus: {
    Unknown: null,
    Idle: null,
    Running: { active_turn: 'string|null' },
    Blocked: { kind: 'BlockKind' },
    Failed: { message: 'string' },
    Exited: { code: 'number|null', signal: 'number|null' },
  },
  StatusSource: {
    Osc7501: null,
    WindowTitle: null,
    ScreenHeuristic: null,
    FileSummary: null,
    Rpc: null,
    PaneExit: null,
  },
  IdentityKind: { Root: null, Subagent: null },
  SubagentState: {
    Unknown: null,
    Running: null,
    Waiting: null,
    Interrupted: null,
    Failed: null,
    Done: null,
    Closed: null,
  },
  SubagentSource: { FilesOnly: null, RpcOnly: null, FilesAndRpc: null },
  TabKind: {
    Terminal: null,
    Subagents: null,
    Approvals: null,
    History: null,
    Packages: null,
  },
  SplitDir: { Horizontal: null, Vertical: null },
  LayoutNode: {
    Leaf: { pane: 'PaneId' },
    Split: { dir: 'SplitDir', ratio: 'number', first: 'LayoutNode', second: 'LayoutNode' },
  },
  DaemonHealth: {
    Down: null,
    Starting: null,
    Ready: { pid: 'number', panes: 'number' },
    Unresponsive: null,
  },
  RpcHealth: {
    Disabled: null,
    Connecting: null,
    Ready: { server_version: 'string' },
    Degraded: { reason: 'string' },
  },
  ProblemCode: {
    DaemonDown: null,
    DaemonProtocol: null,
    PaneNotFound: null,
    SpawnFailed: null,
    LeaseConflict: null,
    RpcUnavailable: null,
    RpcConflict: null,
    RpcExperimentalUnavailable: null,
    StoreUnavailable: null,
    NotFound: null,
    Io: null,
    Internal: null,
    TooManyPanes: null,
  },
  OpenMode: {
    Resume: { session_id: 'string' },
    Continue: { cwd: 'string' },
    New: { cwd: 'string', agent: 'string|null' },
  },
};

/** Псевдонимы примитивов: newtype'ы `vs-model`, которые в JSON — строка/число. */
const ALIASES: Record<string, Spec> = {
  SessionId: 'string',
  ProjectId: 'string',
  TabId: 'number',
};

/** Машиночитаемая форма контракта: сверяется с Rust и golden в `scripts/check-contracts.mjs`. */
export const CONTRACT_SHAPE: ContractShape = { structs: STRUCTS, enums: ENUMS };

function isRecord(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value);
}

function describe(value: unknown): string {
  if (value === null) return 'null';
  if (Array.isArray(value)) return 'array';
  return typeof value;
}

function validateValue(spec: Spec, value: unknown, path: string, errors: string[]): void {
  const parts = spec.split('|');
  if (parts.length > 1) {
    const matched = parts.some((part) => {
      const probe: string[] = [];
      validateValue(part, value, path, probe);
      return probe.length === 0;
    });
    if (!matched) {
      errors.push(`${path}: ожидалось ${spec}, получено ${describe(value)}`);
    }
    return;
  }

  const prim = parts[0] ?? '';
  if (prim === 'string' || prim === 'number' || prim === 'boolean' || prim === 'null') {
    const ok =
      prim === 'null'
        ? value === null
        : prim === 'number'
          ? typeof value === 'number' && Number.isFinite(value)
          : typeof value === prim;
    if (!ok) {
      errors.push(`${path}: ожидалось ${prim}, получено ${describe(value)}`);
    }
    return;
  }

  if (spec.endsWith('[]')) {
    const inner = spec.slice(0, -2);
    if (!Array.isArray(value)) {
      errors.push(`${path}: ожидался массив ${inner}[]`);
      return;
    }
    for (let i = 0; i < value.length; i += 1) {
      validateValue(inner, value[i], `${path}[${i}]`, errors);
    }
    return;
  }

  const alias = ALIASES[spec];
  if (alias !== undefined) {
    validateValue(alias, value, path, errors);
    return;
  }

  const struct = STRUCTS[spec];
  if (struct !== undefined) {
    if (!isRecord(value)) {
      errors.push(`${path}: ожидался объект ${spec}`);
      return;
    }
    for (const [key, fieldSpec] of Object.entries(struct)) {
      if (!Object.prototype.hasOwnProperty.call(value, key)) {
        errors.push(`${path}.${key}: обязательное поле ${spec} отсутствует`);
        continue;
      }
      validateValue(fieldSpec, value[key], `${path}.${key}`, errors);
    }
    for (const key of Object.keys(value)) {
      if (!Object.prototype.hasOwnProperty.call(struct, key)) {
        errors.push(`${path}.${key}: лишнее поле (в ${spec} такого нет)`);
      }
    }
    return;
  }

  const variants = ENUMS[spec];
  if (variants !== undefined) {
    if (typeof value === 'string') {
      if (!Object.prototype.hasOwnProperty.call(variants, value)) {
        errors.push(`${path}: неизвестный вариант ${spec}: ${JSON.stringify(value)}`);
        return;
      }
      const payload = variants[value];
      if (payload !== null && payload !== undefined) {
        errors.push(`${path}: вариант ${spec}::${value} должен быть объектом`);
      }
      return;
    }
    if (!isRecord(value)) {
      errors.push(`${path}: ожидался вариант ${spec} (строка или объект)`);
      return;
    }
    const keys = Object.keys(value);
    if (keys.length !== 1) {
      errors.push(`${path}: тег enum ${spec} должен иметь ровно один ключ, получено ${keys.length}`);
      return;
    }
    const [tag] = keys;
    if (tag === undefined || !Object.prototype.hasOwnProperty.call(variants, tag)) {
      errors.push(`${path}: неизвестный вариант ${spec}: ${JSON.stringify(tag)}`);
      return;
    }
    const payload = variants[tag];
    const payloadValue = value[tag];
    if (payload === null || payload === undefined) {
      errors.push(`${path}: вариант ${spec}::${tag} не имеет данных`);
      return;
    }
    if (!isRecord(payloadValue)) {
      errors.push(`${path}.${tag}: ожидался объект`);
      return;
    }
    for (const [key, fieldSpec] of Object.entries(payload)) {
      if (!Object.prototype.hasOwnProperty.call(payloadValue, key)) {
        errors.push(`${path}.${tag}.${key}: обязательное поле отсутствует`);
        continue;
      }
      validateValue(fieldSpec, payloadValue[key], `${path}.${tag}.${key}`, errors);
    }
    for (const key of Object.keys(payloadValue)) {
      if (!Object.prototype.hasOwnProperty.call(payload, key)) {
        errors.push(`${path}.${tag}.${key}: лишнее поле в варианте ${spec}::${tag}`);
      }
    }
    return;
  }

  errors.push(`${path}: спека ${spec} не описана в CONTRACT_SHAPE`);
}

/**
 * Проверяет произвольное значение как `WorkspaceSnapshot`.
 * Возвращает список расхождений (пустой — значение валидно).
 *
 * Зачем: снимок приходит из Rust по IPC как `unknown`; валидатор ловит и
 * дрейф контракта, и терпимость к неизвестным полям (риск R-5).
 */
export function validateWorkspaceSnapshot(value: unknown): string[] {
  const errors: string[] = [];
  validateValue('WorkspaceSnapshot', value, 'snapshot', errors);
  if (errors.length === 0) {
    const snapshot = value as WorkspaceSnapshot;
    if (snapshot.contract_version !== CONTRACT_VERSION) {
      errors.push(
        `snapshot.contract_version: ожидалось ${CONTRACT_VERSION}, получено ${snapshot.contract_version}`,
      );
    }
  }
  return errors;
}

/** Тайп-гард поверх {@link validateWorkspaceSnapshot}. */
export function isWorkspaceSnapshot(value: unknown): value is WorkspaceSnapshot {
  return validateWorkspaceSnapshot(value).length === 0;
}

/** Валидирует произвольное значение как `Problem` (ошибка из `invoke`). */
export function isProblem(value: unknown): value is Problem {
  const errors: string[] = [];
  validateValue('Problem', value, 'problem', errors);
  return errors.length === 0;
}

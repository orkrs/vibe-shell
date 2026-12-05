/**
 * Статусбар (план MVP §3, «Видимость токенов», T35): сегменты нижней строки.
 *
 * Слева направо: модель активной сессии, занятый контекст, токены сессии,
 * состояние демона (`vs://health`), лиз. Часы снимка и dev-диагностика
 * живут справа и собираются в `app.ts`.
 *
 * Правило плана §3: «отсутствующие поля не должны ломать отображение» —
 * `tokens`/`context`/`active_model` часто `null` (факт docs/08 §1), поэтому
 * каждый сегмент имеет fallback: «н/д» (данных нет) или «—» (нет активной
 * панели). В `value` никогда не бывает `NaN`/`undefined` — только готовые
 * строки; это проверяется тестами.
 *
 * Сборка (`buildStatusSegments`) — чистая функция без DOM: тестируется на
 * null-полях и «нет активной сессии». Отрисовка (`renderStatusbar`) —
 * единственное место, знающее про DOM.
 */

import type { DaemonHealth, Health, SessionId, Tokens, WorkspaceSnapshot } from '../contracts';

/** Тональность сегмента: меняет и цвет, и текст значения (a11y — не только цвет). */
export type SegmentTone = 'default' | 'ok' | 'warn' | 'danger' | 'muted';

/** Ключ сегмента — стабильные имена для тестов и `data-seg`. */
export type SegmentKey = 'model' | 'context' | 'tokens' | 'daemon' | 'lease';

/** Один сегмент статусбара. */
export interface StatusSegment {
  key: SegmentKey;
  /** Подпись («модель»); скринридер читает её вместе со значением. */
  label: string;
  /** Готовое значение: число отформатировано, null-поля уже заменены на fallback. */
  value: string;
  tone: SegmentTone;
  /** Подсказка-тултип: откуда данные и почему может быть «н/д». */
  title: string;
}

/** Вход сборки. `snapshot`/`sessionId` — главные входы; остальное — опции. */
export interface StatusbarInput {
  /** Снимок доски (`vs://board`); `null` до первого снапшота. */
  snapshot: WorkspaceSnapshot | null;
  /** Активная панель; `null` — все панельные сегменты показывают «—». */
  sessionId: SessionId | null;
  /** Свежее здоровье из `vs://health` (приходит чаще снапшота); `null` → из снимка. */
  health?: Health | null;
  /** `true` — последняя проблема была конфликтом лиза (LeaseConflict/RpcConflict). */
  leaseConflict?: boolean;
}

/** «Данных нет» — поле отсутствует в контракте/файлах Vibe. */
const NO_DATA = 'н/д';
/** «Активной панели нет» — например, после Ctrl+W на последней вкладке. */
const NO_SESSION = '—';

/** Токены — с разделителями ru-RU (`1500` → `1 500`), без суффиксов. */
function formatTokens(value: number): string {
  // Intl ставит неразрывный пробел; заменяем на обычный — футер и так nowrap,
  // а textContent сегментов остаётся предсказуемым для тестов.
  return new Intl.NumberFormat('ru-RU').format(value).replace(/\u00A0/g, ' ');
}

/** Число из контракта: guard от `NaN`/`Infinity` (риск R-5 на границе IPC). */
function tokenValue(tokens: Tokens | null): number | null {
  if (tokens === null) return null;
  return Number.isFinite(tokens.total) ? tokens.total : null;
}

/** Сегмент сессии: значение есть → default; нет → «—»/«н/д» с тоном muted. */
function sessionSegment(
  key: SegmentKey,
  label: string,
  title: string,
  value: string | null,
  input: StatusbarInput,
): StatusSegment {
  if (value !== null) return { key, label, value, tone: 'default', title };
  // Панель открыта, но поля нет (docs/08 §1) или снимок запаздывает → «н/д»;
  // панелей нет вовсе (снимок уже пришёл) → «—». Снимка ещё нет → «н/д»:
  // «—» обещало бы пустую панель, о которой мы ничего не знаем.
  const missing = input.snapshot !== null && input.sessionId === null ? NO_SESSION : NO_DATA;
  return { key, label, value: missing, tone: 'muted', title };
}

/** Сегмент демона из `vs://health`: текст различается вместе с тоном. */
function daemonSegment(daemon: DaemonHealth | null): StatusSegment {
  const title = 'демон PTY (vs://health)';
  if (daemon === null) {
    return { key: 'daemon', label: 'демон', value: NO_DATA, tone: 'muted', title: 'vs://health ещё не приходил' };
  }
  if (typeof daemon === 'object' && 'Ready' in daemon) {
    return {
      key: 'daemon',
      label: 'демон',
      value: `готов · pid ${daemon.Ready.pid}`,
      tone: 'ok',
      title,
    };
  }
  if (daemon === 'Starting') {
    return { key: 'daemon', label: 'демон', value: 'запускается', tone: 'warn', title };
  }
  // `Down` и `Unresponsive` — оба «демона нет», различие только в подсказке.
  return {
    key: 'daemon',
    label: 'демон',
    value: daemon === 'Unresponsive' ? 'не отвечает' : 'не запущен',
    tone: 'danger',
    title,
  };
}

/**
 * Собирает сегменты статусбара. Чистая функция: одинаковый вход → одинаковый
 * массив из пяти сегментов (порядок фиксирован — слева направо по плану §3).
 */
export function buildStatusSegments(input: StatusbarInput): StatusSegment[] {
  const { snapshot, sessionId } = input;
  const session =
    snapshot !== null && sessionId !== null
      ? (snapshot.sessions.find((candidate) => candidate.id === sessionId) ?? null)
      : null;

  const model = session?.meta.active_model ?? null;
  const context = tokenValue(session?.context ?? null);
  const tokens = tokenValue(session?.tokens ?? null);

  const leaseConflict = input.leaseConflict === true;
  // Свежее `vs://health` перебивает здоровье из снимка; нет ни того, ни
  // другого (до первого снапшота) — демону тоже «н/д».
  const health = input.health ?? snapshot?.health ?? null;

  return [
    sessionSegment(
      'model',
      'модель',
      'модель активной сессии (meta.json: active_model; у субагентов и старых сессий поле null — docs/08 §1)',
      model,
      input,
    ),
    sessionSegment(
      'context',
      'контекст',
      'занятый контекст, токены; размер окна Vibe в снимок не отдаёт — доля не считается',
      context === null ? null : formatTokens(context),
      input,
    ),
    sessionSegment(
      'tokens',
      'токены',
      'всего токенов за сессию (listing-summary.json: tokenUsage; часто null — docs/08 §1)',
      tokens === null ? null : formatTokens(tokens),
      input,
    ),
    daemonSegment(health?.daemon ?? null),
    {
      key: 'lease',
      label: 'лиз',
      value: leaseConflict ? 'конфликт' : 'свободен',
      tone: leaseConflict ? 'danger' : 'ok',
      title: leaseConflict
        ? 'сессия уже открыта в другом процессе (LeaseConflict/RpcConflict) — деталь в строке проблемы'
        : 'лиз открытой панели свободен (ADR-0005: без гонки за lease)',
    },
  ];
}

/** Тон → модификатор класса; `default` не даёт класса (наследует цвет футера). */
function toneClass(tone: SegmentTone): string {
  return tone === 'default' ? '' : ` statusbar__seg--${tone}`;
}

/**
 * Применяет сегмент к готовому узлу: классы, `title` и атрибуты — всегда,
 * а текст значения — только если он реально изменился.
 */
function applySegment(node: HTMLElement, segment: StatusSegment): void {
  node.className = `statusbar__seg${toneClass(segment.tone)}`;
  // Сегмент демона сохраняет класс `app__health` — исторический селектор
  // смоук-теста и прежних правок читает здоровье именно из него.
  if (segment.key === 'daemon') node.classList.add('app__health');
  node.dataset['seg'] = segment.key;
  node.title = segment.title;
  if (segment.key === 'daemon' || segment.key === 'lease') {
    // role=status — семантика «сообщение о состоянии» (подразумевает
    // polite); aria-live оставлен явно — его проверяет тест.
    node.setAttribute('role', 'status');
    node.setAttribute('aria-live', 'polite');
  }
  const value = node.querySelector<HTMLElement>('.statusbar__value');
  if (value !== null && value.textContent !== segment.value) {
    value.textContent = segment.value;
  }
}

/** Новый узел сегмента: подпись + значение (порядок сегментов фиксирован). */
function buildSegment(segment: StatusSegment): HTMLElement {
  const node = document.createElement('span');
  const label = document.createElement('span');
  label.className = 'statusbar__label';
  label.textContent = `${segment.label}:`;
  const value = document.createElement('span');
  value.className = 'statusbar__value';
  value.textContent = segment.value;
  node.append(label, value);
  applySegment(node, segment);
  return node;
}

/**
 * Рисует сегменты в контейнер.
 *
 * A11y-стратегия: `role=status`/`aria-live=polite` только на демоне и лизе —
 * они меняются редко и важны; сегменты токенов молчат, чтобы скринридер не
 * трещал на каждом `vs://board`.
 *
 * Вторая половина стратегии — переиспользование узлов: `vs://board` приходит
 * часто, и полная пересборка пересоздавала бы live-область демона даже при
 * неизменном «готов · pid N» — скринридеры объявляют любую мутацию внутри
 * live-области. Поэтому узлы переиспользуются по `data-seg`, а текст
 * значения переписывается только при реальном изменении (`applySegment`).
 * Полная пересборка — только если структура контейнера не совпадает.
 */
export function renderStatusbar(container: HTMLElement, segments: readonly StatusSegment[]): void {
  const existing = [...container.children] as HTMLElement[];
  const reusable =
    existing.length === segments.length &&
    segments.every((segment, index) => existing[index]?.dataset['seg'] === segment.key);
  if (reusable) {
    segments.forEach((segment, index) => {
      applySegment(existing[index]!, segment);
    });
    return;
  }
  container.replaceChildren(...segments.map(buildSegment));
}

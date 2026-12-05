/**
 * Советчик подсказок (шаг 5e плана MVP, `docs/14-mvp-plan.md` §5e «Подсказки»).
 *
 * Простые правила без LLM — бесплатно. Одна подсказка за раз, не чаще раза
 * в {@link ADVICE_THROTTLE_MS}, у каждой — «не показывать снова» (набор
 * подавленных id в `localStorage`, как тема в `theme.ts`). Показ — маленькая
 * плашка над статусбаром, не блокирующая терминал.
 *
 * Правила (MVP-набор, все — в одном файле, добавлять просто):
 *  * **контекст > 60% окна** — «Ужать сессию». Размер окна Vibe в снимок
 *    не отдаёт (docs/08 §1), поэтому прокси-порог: занятый контекст
 *    `Session.context.total > 60 000` ≈ 60% окна 100k; комментарий — в
 *    {@link CONTEXT_PROXY_LIMIT}. Оценка экономии — грубая: ~40% занятого
 *    контекста это старые выводы инструментов (шаг 5 MVP §5 — «до N ходов»);
 *    точную цифру даст оценка урезания, когда шаг 5 будет готов.
 *  * **профили экономии не установлены** — «Поставить профили»
 *    (`ipc.profilesPack` пуст или ошибка IPC — тоже «не установлен»).
 *
 * Структура — как у соседей: чистая `pickAdvice` (без DOM и localStorage)
 * тестируется напрямую; DOM-контроллер `createAdvisor` — тонкий.
 */

import type { Problem, SessionId, WorkspaceSnapshot } from '../contracts';
import { asProblem, type VsIpc } from '../ipc';

/** Пауза между подсказками: одна за 10 минут (§5e «не чаще раза в N минут»). */
export const ADVICE_THROTTLE_MS = 10 * 60_000;

/**
 * Прокси «контекст > 60% окна»: Vibe не отдаёт размер окна в снимок, поэтому
 * берём 60% от условных 100k токенов. Как только `context` появится в
 * контракте с окном — порог заменяется честной долей.
 */
export const CONTEXT_PROXY_LIMIT = 60_000;

/**
 * Грубая доля экономии урезания: старые выводы инструментов ≈ 40% занятого
 * контекста (шаг 5 MVP §5: «выводы инструментов старше N ходов»). Подсказка
 * честно помечена «≈» — точная оценка появится вместе с шагом 5.
 */
const PRUNE_SAVED_SHARE = 0.4;

/** Идентификаторы правил — по ним работает «не показывать снова». */
export type AdviceId = 'context-high' | 'pack-missing';

/** Одна подсказка: текст и опциональная кнопка действия. */
export interface Advice {
  id: AdviceId;
  /** Готовый текст (с оценкой экономии, если правило её даёт). */
  text: string;
  /** Кнопка действия; `null` — действия в MVP ещё нет, только скрыть. */
  actionLabel: string | null;
}

/** Вход `pickAdvice`: состояние, которое уже знает оболочка. */
export interface AdvisorInput {
  snapshot: WorkspaceSnapshot | null;
  /** Активная панель; `null` — контекстные правила не срабатывают. */
  sessionId: SessionId | null;
  /**
   * Установлены ли профили экономии: `false` — `profiles_pack` ответил
   * «пусто» (нет ни одной установки), `null` — команда упала (тоже считаем
   * «не установлен», но честно показываем текст без уверенности).
   */
  packInstalled: boolean | null;
  /** Когда показывали последнюю подсказку, unix-мс; `null` — ещё не было. */
  lastShownAt: number | null;
}

/** `2.5k`-подпись: один знак, хвостовой `.0` срезается (`32.0k` → `32k`). */
function compact(value: number): string {
  const text = value.toFixed(1);
  return text.endsWith('.0') ? text.slice(0, -2) : text;
}

/** Компактные токены для текста подсказки: `1 500` → `1,5k`. */
export function formatAdviceTokens(value: number): string {
  if (value >= 1_000_000) return `${compact(value / 1_000_000)}M`;
  if (value >= 1_000) return `${compact(value / 1_000)}k`;
  return String(value);
}

/**
 * Выбор подсказки. Чистая: без DOM, без localStorage, часы — параметром.
 * Одна за раз: сначала контекст (важнее денег), потом профили. Неактивные
 * правила и подавленные id не возвращаются вовсе — «одна подсказка».
 */
export function pickAdvice(input: AdvisorInput, now: number, suppressed: ReadonlySet<AdviceId> = new Set()): Advice | null {
  if (input.lastShownAt !== null && now - input.lastShownAt < ADVICE_THROTTLE_MS) {
    return null;
  }
  const session =
    input.snapshot !== null && input.sessionId !== null
      ? (input.snapshot.sessions.find((candidate) => candidate.id === input.sessionId) ?? null)
      : null;
  // Guard от NaN/Infinity на границе IPC (риск R-5) — как tokenValue в статусбаре.
  const context = session?.context ?? null;
  const contextTotal = context !== null && Number.isFinite(context.total) ? context.total : null;
  if (contextTotal !== null && contextTotal > CONTEXT_PROXY_LIMIT && !suppressed.has('context-high')) {
    const saved = Math.round(contextTotal * PRUNE_SAVED_SHARE);
    return {
      id: 'context-high',
      text: `Контекст сессии занят больше 60% окна — пора ужать сессию (≈−${formatAdviceTokens(saved)} токенов)`,
      actionLabel: null,
    };
  }
  if (input.packInstalled !== true && !suppressed.has('pack-missing')) {
    return {
      id: 'pack-missing',
      text: 'Профили экономии не установлены — оркестратор и scout экономят 30–50% токенов на каждой задаче',
      actionLabel: 'Открыть Profiles',
    };
  }
  return null;
}

// ---- DOM-контроллер --------------------------------------------------------

/** Ключ подавленных подсказок в localStorage (набор id, подход `theme.ts`). */
const SUPPRESSED_KEY = 'vs-advisor-suppressed';

/** Состояние, которое советчик собирает сам (снимок/активная сессия — у app). */
export interface AdvisorStateSource {
  snapshot: WorkspaceSnapshot | null;
  sessionId: SessionId | null;
}

/** Настройки советчика. */
export interface AdvisorOptions {
  port: VsIpc;
  /** Текущее состояние доски (вызывается на каждом `vs://board`). */
  state: () => AdvisorStateSource;
  /** Кнопка «Открыть Profiles» (экран уже живёт в `app.ts`, шаг 4 §4). */
  onOpenProfiles: () => void;
  onProblem?: (problem: Problem) => void;
  /** Инжектируемые часы (тесты); по умолчанию — `Date.now()`. */
  now?: () => number;
}

/** Управление советчиком: монтируется в `app.ts`, живёт на `vs://board`. */
export interface AdvisorController {
  /** Плашка над статусбаром (`position: fixed` — секция 11 стилей). */
  readonly element: HTMLElement;
  /** На `vs://board` (внутренний троттлинг оценки — раз в минуту). */
  refresh(): void;
  dispose(): void;
}

/** localStorage без падений: жёсткая политика приватности — не беда (theme.ts). */
function readSuppressed(): Set<AdviceId> {
  try {
    const raw = window.localStorage.getItem(SUPPRESSED_KEY);
    if (raw === null) return new Set();
    const parsed: unknown = JSON.parse(raw);
    if (!Array.isArray(parsed)) return new Set();
    const known: AdviceId[] = ['context-high', 'pack-missing'];
    return new Set(parsed.filter((id): id is AdviceId => typeof id === 'string' && (known as string[]).includes(id)));
  } catch {
    return new Set();
  }
}

function writeSuppressed(ids: ReadonlySet<AdviceId>): void {
  try {
    window.localStorage.setItem(SUPPRESSED_KEY, JSON.stringify([...ids]));
  } catch {
    // localStorage недоступен — подавление живёт до перезапуска
  }
}

/**
 * Плашка советчика. `refresh` дёшевый: оценка — не чаще раза в минуту,
 * `profilesPack` кэшируется на то же окно; board приходит каждую секунду.
 */
export function createAdvisor(options: AdvisorOptions): AdvisorController {
  const now = options.now ?? ((): number => Date.now());
  const bar = document.createElement('div');
  bar.className = 'advisor';
  bar.dataset['testid'] = 'advisor';
  bar.setAttribute('role', 'status');
  bar.setAttribute('aria-label', 'Подсказка по экономии токенов');
  bar.hidden = true;

  const text = document.createElement('p');
  text.className = 'advisor__text';
  const actionButton = document.createElement('button');
  actionButton.type = 'button';
  actionButton.className = 'advisor__btn advisor__btn--action';
  actionButton.dataset['testid'] = 'advisor-action';
  const neverButton = document.createElement('button');
  neverButton.type = 'button';
  neverButton.className = 'advisor__btn';
  neverButton.dataset['testid'] = 'advisor-never';
  neverButton.textContent = 'Не показывать снова';
  neverButton.title = 'Больше не показывать эту подсказку';
  const closeButton = document.createElement('button');
  closeButton.type = 'button';
  closeButton.className = 'advisor__close';
  closeButton.dataset['testid'] = 'advisor-close';
  closeButton.textContent = '×';
  closeButton.setAttribute('aria-label', 'Скрыть подсказку');
  bar.append(text, actionButton, neverButton, closeButton);

  let suppressed = readSuppressed();
  let lastShownAt: number | null = null;
  let lastEvalAt = Number.NEGATIVE_INFINITY;
  let packInstalled: boolean | null = null;
  let packCheckedAt = Number.NEGATIVE_INFINITY;
  let current: Advice | null = null;

  const hide = (): void => {
    current = null;
    bar.hidden = true;
  };

  const show = (advice: Advice): void => {
    current = advice;
    text.textContent = advice.text;
    actionButton.hidden = advice.actionLabel === null;
    if (advice.actionLabel !== null) actionButton.textContent = advice.actionLabel;
    bar.hidden = false;
  };

  actionButton.addEventListener('click', () => {
    if (current === null) return;
    if (current.id === 'pack-missing') {
      options.onOpenProfiles();
      lastShownAt = now();
      hide();
    }
  });
  neverButton.addEventListener('click', () => {
    if (current !== null) {
      suppressed = new Set([...suppressed, current.id]);
      writeSuppressed(suppressed);
    }
    lastShownAt = now();
    hide();
  });
  closeButton.addEventListener('click', () => {
    lastShownAt = now();
    hide();
  });

  /** profilesPack не чаще раза в минуту: board идёт каждую секунду. */
  const ensurePackState = async (): Promise<void> => {
    if (now() - packCheckedAt < 60_000) return;
    packCheckedAt = now();
    try {
      const listing = await options.port.profilesPack();
      // «Пустой» ответ — ни паков, ни бэкапов установок: ставить нечего,
      // но и «не установлен» тут честнее показать только без бэкапов.
      packInstalled = listing.packs.length > 0 && listing.backups.length > 0;
    } catch (error) {
      options.onProblem?.(asProblem(error));
      // Ошибка IPC ≠ «не установлен» наверняка, но правило §5e считает
      // ошибку признаком «не установлен» — подсказка скажет про профили,
      // а причина будет в статусбаре.
      packInstalled = null;
    }
  };

  const refresh = (): void => {
    if (now() - lastEvalAt < 60_000) return;
    lastEvalAt = now();
    void ensurePackState().then(() => {
      const source = options.state();
      const advice = pickAdvice(
        {
          snapshot: source.snapshot,
          sessionId: source.sessionId,
          packInstalled,
          lastShownAt,
        },
        now(),
        suppressed,
      );
      if (advice === null) {
        // Условие перестало выполняться (пак поставили, контекст ужали) —
        // висящую подсказку убираем.
        if (current !== null && bar.hidden === false) hide();
        return;
      }
      if (current !== null && current.id === advice.id) return; // уже показана
      lastShownAt = now();
      show(advice);
    });
  };

  const controller: AdvisorController = {
    element: bar,
    refresh,
    dispose: () => {
      bar.remove();
    },
  };
  return controller;
}

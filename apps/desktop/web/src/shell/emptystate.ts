/**
 * Пустые и ошибочные состояния (шаг 6 плана MVP §6): «понятное состояние с
 * подсказкой, как починить» — нет `~/.vibe`, нет сессий, демон упал, `vibe`
 * не найден, конфликт лиза.
 *
 * `pickEmptyState` — чистая функция без DOM (тестируется как statusbar/usage):
 * на вход факты, которые уже есть у каркаса (снимок, здоровье, capabilities,
 * последняя проблема), на выходе — состояние баннера или `null` (баннер
 * скрыт). Приоритеты правил фиксированы планом §6 и проверяются тестами:
 * чинить окружение важнее, чем показывать «сессий нет» — иначе пользователь
 * без `~/.vibe` видел бы бессмысленную подсказку про Mod+T.
 *
 * DOM-часть (`renderEmptyState`) минимальна: баннер собирает `app.ts`
 * (`role="alert"` — текст, не только цвет, доступность §6 плана).
 */

import type { Health, Problem, WorkspaceSnapshot } from '../contracts';
import type { Capabilities } from '../ipc';

/** Вид состояния — стабильные имена для тестов и `data-kind` баннера. */
export type EmptyStateKind =
  | 'no-vibe-home'
  | 'no-vibe-bin'
  | 'daemon-down'
  | 'lease-conflict'
  | 'no-sessions';

/** Кнопка баннера: «Повторить» (перепроверить окружение) или «Новая сессия». */
export type EmptyStateAction = 'retry' | 'new-session';

/** Одно состояние: заголовок, подсказка «как починить» и опциональная кнопка. */
export interface EmptyState {
  kind: EmptyStateKind;
  title: string;
  hint: string;
  action?: EmptyStateAction;
}

/** Вход `pickEmptyState`: всё, что каркас уже знает; `null` = данных нет. */
export interface EmptyStateInput {
  /** Снимок доски (`vs://board`); `null` — старт не удался или ещё не пришёл. */
  snapshot: WorkspaceSnapshot | null;
  /** Свежее здоровье (`vs://health`); `null` → берётся из снимка. */
  health?: Health | null;
  /** Факты окружения из `capabilities`; `null` — команда ещё не отвечала. */
  capabilities?: Capabilities | null;
  /** Последняя проблема (`vs://problem` / ошибки IPC); `null` — проблем нет. */
  problem?: Problem | null;
}

/** Правило (а): нет `~/.vibe` — ставить нечего показывать, чинить окружение. */
function noVibeHome(): EmptyState {
  return {
    kind: 'no-vibe-home',
    title: 'Нет ~/.vibe — установи Vibe CLI',
    hint:
      'Каталог ~/.vibe не найден: в нём Vibe хранит сессии и конфиг. ' +
      'Установи Vibe CLI (или задай путь переменной VIBE_HOME) и нажми «Повторить».',
    action: 'retry',
  };
}

/** Правило (б): бинарь `vibe` не найден по настроенному пути. */
function noVibeBin(): EmptyState {
  return {
    kind: 'no-vibe-bin',
    title: 'vibe не найден в PATH',
    hint:
      'Бинарь vibe не найден там, где оболочка его ждёт (~/.local/bin/vibe ' +
      'или переменная VIBE_SHELL_VIBE_BIN). Установи Vibe CLI или укажи путь, ' +
      'затем нажми «Повторить».',
    action: 'retry',
  };
}

/** Правило (в): демон PTY не поднимается — причина из предупреждений здоровья. */
function daemonDown(daemon: 'Down' | 'Unresponsive', health: Health): EmptyState {
  const reason =
    health.warnings.length > 0
      ? health.warnings[0]
      : daemon === 'Unresponsive'
        ? 'демон не отвечает'
        : 'демон не запущен';
  return {
    kind: 'daemon-down',
    title: `Демон не поднимается: ${reason} — перезапусти приложение`,
    hint:
      'Демон PTY (vsd) не отвечает на запросы. Перезапусти приложение — демон ' +
      'поднимется заново; открытые панели и сессии при этом не теряются.',
    action: 'retry',
  };
}

/** Правило (г): сессию уже открыл другой клиент (ADR-0005, SP-1). */
function leaseConflict(): EmptyState {
  return {
    kind: 'lease-conflict',
    title: 'Сессия занята другим процессом',
    hint:
      'Эту сессию уже открыл другой клиент (терминал или другое окно vibe-shell). ' +
      'Закрой её там — или открой другую сессию из дерева.',
  };
}

/** Правило (д): в `~/.vibe` нет ни одной сессии. */
function noSessions(): EmptyState {
  return {
    kind: 'no-sessions',
    title: 'Сессий нет — Mod+T новая сессия',
    hint:
      'В ~/.vibe пока нет сессий. Открой первую: Mod+T (или кнопка ниже) — ' +
      'выбери папку и профиль агента.',
    action: 'new-session',
  };
}

/**
 * Выбирает состояние баннера по фиксированным приоритетам плана §6:
 * (а) нет `~/.vibe` → (б) нет бинаря `vibe` → (в) демон Down/Unresponsive →
 * (г) конфликт лиза → (д) снимок без сессий → `null` (баннер скрыт).
 *
 * `Starting` — не ошибка (демон поднимается), баннера нет: иначе баннер
 * мигал бы при каждом старте. Правила (а)/(б) без `capabilities` не
 * срабатывают — до ответа команды баннер не угадывает окружение.
 */
export function pickEmptyState(input: EmptyStateInput): EmptyState | null {
  const capabilities = input.capabilities ?? null;
  if (capabilities !== null && !capabilities.vibe_home_exists) {
    return noVibeHome();
  }
  if (capabilities !== null && capabilities.vibe_bin === null) {
    return noVibeBin();
  }
  const health = input.health ?? input.snapshot?.health ?? null;
  const daemon = health?.daemon ?? null;
  // `daemon !== null` гарантирует `health !== null`, но TS не сужает через
  // `?.` — проверка явная, сигнатура `daemonDown` не меняется.
  if ((daemon === 'Down' || daemon === 'Unresponsive') && health !== null) {
    return daemonDown(daemon, health);
  }
  const problem = input.problem ?? null;
  if (problem !== null && (problem.code === 'LeaseConflict' || problem.code === 'RpcConflict')) {
    return leaseConflict();
  }
  const snapshot = input.snapshot;
  if (snapshot !== null && snapshot.sessions.length === 0) {
    return noSessions();
  }
  return null;
}

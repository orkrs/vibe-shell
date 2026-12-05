/**
 * `restore.ts` — план восстановления вкладок при старте приложения
 * (шаг 2 MVP, docs/14 §2 «Восстановление»: открытые вкладки переживают
 * перезапуск приложения).
 *
 * Источник правды — `snapshot.tabs` (контракт §4.1): после рестарта core вкладки
 * уже живут в снимке, а демон (crash-recovery, S4) отреспавнил те же PaneId —
 * фронту остаётся смонтировать представления по `session_id` обычным
 * `open_session(Resume)`. CORE при этом переиспользует свою живую панель
 * вместо второго процесса (инвариант 2/R-2, тесты `own_live_lease_is_reused`
 * и `panes_are_recovered_from_daemon_registry`).
 *
 * Контракт v1 НЕ несёт признака «активная вкладка» — план помечает активной
 * последнюю панель: у пользователя текущей остаётся вкладка, открытая последней.
 * Pane-ссылок во `Tab` тоже нет, и они не нужны: `OpenResult.pane` возвращает
 * бэкенд (раскладка `layouts` остаётся его заботей).
 *
 * Функция чистая и без побочных эффектов: `app.ts` и тесты прогоняют снимок
 * через [`planRestore`] одинаково.
 */

import type { SessionId, TabKind, WorkspaceSnapshot } from '../contracts';

/** Панель, которую нужно смонтировать на старте. */
export interface RestoreItem {
  /** Корневая сессия вкладки — `open_session` с `Resume` по этому id. */
  sessionId: SessionId;
  /**
   * Порядок монтирования: как вкладки идут в `snapshot.tabs`. Совпадает с
   * индексом в плане (дубли и чужие виды вкладок отброшены до нумерации).
   */
  order: number;
  /**
   * Панель становится активной после восстановления. Признака активной
   * вкладки в контракте нет, поэтому активна последняя панель плана.
   */
  active: boolean;
}

/** Виды вкладок, которые превращаются в панель терминала (v0.1, §4.1(4)). */
const RESTORE_KINDS: ReadonlySet<TabKind> = new Set(['Terminal']);

/**
 * Составляет план восстановления: по одной панели на корневую сессию с
 * вкладкой-терминалом, в порядке `snapshot.tabs`.
 *
 * Отбрасывается всё, что панелью не становится: не-`Terminal` виды («Вложения»
 * — бейдж сессии, не отдельная панель), дубли одной сессии (Terminal и
 * Subagents одной сессии дают одну панель), субагенты (их резюмировать
 * нельзя, SP-3) и вкладки сессий, которых в снимке уже нет (устаревший id).
 *
 * Пустой план = восстанавливать нечего: вызывающий включает fallback
 * (`autoOpen` в app.ts).
 */
export function planRestore(snapshot: WorkspaceSnapshot): RestoreItem[] {
  const roots = new Set(
    snapshot.sessions
      .filter((session) => session.identity.kind === 'Root')
      .map((session) => session.id),
  );
  const seen = new Set<SessionId>();
  const plan: RestoreItem[] = [];
  for (const tab of snapshot.tabs) {
    if (!RESTORE_KINDS.has(tab.kind)) continue;
    if (!roots.has(tab.session_id) || seen.has(tab.session_id)) continue;
    seen.add(tab.session_id);
    plan.push({ sessionId: tab.session_id, order: plan.length, active: false });
  }
  if (plan.length > 0) {
    const last = plan[plan.length - 1]!;
    last.active = true;
  }
  return plan;
}

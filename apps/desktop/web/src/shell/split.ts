/**
 * Один сплит активной панели (план §2 «Вкладки и сплит», шаг 2 MVP).
 *
 * Чистая логика без DOM: сколько колонок рисует панель, что делает
 * переключатель и в каком порядке идут leaf. Точки layout-инвариантов:
 *
 *  * MVP — ровно один сплит: раскладка живёт в состоянии «1 колонка» /
 *    «2 колонки», третий вид не создаётся (план: «вкладки плюс один сплит»);
 *  * порядок листьев фиксирован: существующая панель (владелица PTY) —
 *    первая колонка, сплит-вид — вторая (слева-направо, как
 *    `SessionLayout::panes()` в `vs-model`);
 *  * второй вид — представление **той же** сессии (И1): PTY один,
 *    все port-вызовы второго вида адресуются исходной панели.
 */

import type { PaneId, SplitDir } from '../contracts';

/** Направление единственного сплита MVP: панели рядом (слева-справа). */
export const SPLIT_DIR: SplitDir = 'Horizontal';

/** Доля первой колонки (`RATIO_MIN..=RATIO_MAX`, §4.1): поровну. */
export const SPLIT_RATIO = 0.5;

/** Что делает переключатель сплита для панели с `active` видами (1 или 2). */
export type SplitToggle =
  | { type: 'split'; dir: SplitDir; ratio: number }
  | { type: 'unsplit' };

/** Следующее состояние переключателя: 1 → 2 → 1 колонка (цикл). */
export function nextSplitToggle(hasSplitView: boolean): SplitToggle {
  return hasSplitView ? { type: 'unsplit' } : { type: 'split', dir: SPLIT_DIR, ratio: SPLIT_RATIO };
}

/** Сколько колонок рисует `.pane__body` после переключателя. */
export function splitColumns(hasSplitView: boolean): 1 | 2 {
  return hasSplitView ? 2 : 1;
}

/**
 * Порядок leaf раскладки: панель-владелица PTY всегда первая, сплит-вид —
 * второй. Одна и та же пара в любом порядке аргументов даёт один результат:
 * `t7:0` (созданная `open_session`) не может оказаться правой колонкой.
 */
export function splitLeafOrder(a: PaneId, b: PaneId): PaneId[] {
  return a.leaf <= b.leaf ? [a, b] : [b, a];
}

/**
 * T32 / F1 (docs/13 §2.2): восстановление экрана панели из снапшота демона.
 *
 * После перезапуска UI процесс `vibe` живёт в демоне (DoD-5), но xterm в новом окне
 * пустой. Демон отдаёт `pane_snapshot` — ANSI-хвост вывода панели (с бюджетом),
 * мы пишем его в терминал сразу после подписки на живой поток: панель «оживает»
 * мгновенно, а дальше поток дописывает новое. `truncated`/`reason` честно
 * показываем в данных хоста — пользователь видит, что снапшот неполный.
 */

import type { PaneSnapshot } from '../ipc';
import type { TerminalLike } from './view';

/** Результат восстановления. */
export interface RestoreResult {
  /** Были ли байты снапшота записаны в терминал. */
  restored: boolean;
  /** Сколько байт записано. */
  bytes: number;
  /** Снапшот обрезан бюджетом демона. */
  truncated: boolean;
  /** Причина неполноты (`BudgetExceeded`/`NoParser`), если есть. */
  reason: string | null;
}

/**
 * Пишет ANSI-снапшот в терминал. Вызывать **после** `TerminalView.mount`
 * (подписка на поток уже оформлена): тогда байты между снапшотом и подпиской
 * не теряются, а дубли гасит дедуп потока по `seq` на живых чанках.
 */
export function restoreSnapshot(terminal: TerminalLike, snapshot: PaneSnapshot): RestoreResult {
  const bytes = Uint8Array.from(snapshot.ansi);
  if (bytes.byteLength > 0) {
    terminal.write(bytes);
  }
  return {
    restored: bytes.byteLength > 0,
    bytes: bytes.byteLength,
    truncated: snapshot.truncated,
    reason: snapshot.reason,
  };
}

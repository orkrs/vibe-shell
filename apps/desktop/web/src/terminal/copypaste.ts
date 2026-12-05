/**
 * Решение терминальных хоткеев копирования/вставки (шаг 1 MVP, docs/14 §1:
 * «копирование и вставка через Ctrl+Shift+C/V»).
 *
 * Логика вынесена в чистую функцию, чтобы тестировать без DOM и xterm.js
 * (правило §8.2 — «вся логика проверяется без окна»): событие клавиатуры +
 * факт выделения → действие. Прод-обвязка (clipboard API, `getSelection`,
 * bracketed paste) живёт в `xterm.ts` и `view.ts`.
 *
 * Правила — стандарт терминальных эмуляторов:
 *  - Ctrl+Shift+C при выделении — копировать;
 *  - Ctrl+C (без Shift) при выделении — тоже копировать; без выделения —
 *    пропустить: это SIGINT, он обязан дойти до TUI;
 *  - Ctrl+Shift+V — вставить;
 *  - Ctrl+V без Shift — пропустить: TUI vibe сам обрабатывает ввод;
 *  - Cmd (meta) и Alt-комбинации не перехватываются: Ctrl-раскладка —
 *    единый кроссплатформенный контракт MVP, остальное оставляем xterm.
 */

/** Что сделать с нажатием: копировать, вставить или отдать xterm как есть. */
export type CopyPasteAction = 'copy' | 'paste' | 'passthrough';

/** Минимум `KeyboardEvent`, нужный решению; в тестах подставляется фейк. */
export interface CopyPasteKeyEvent {
  readonly key: string;
  readonly ctrlKey: boolean;
  readonly metaKey: boolean;
  readonly altKey: boolean;
  readonly shiftKey: boolean;
}

/**
 * Чистое решение хоткея: событие + есть ли выделение → действие.
 *
 * Выделение важно только для копирования: без него Ctrl+C/Ctrl+Shift+C —
 * обычный ввод, и перехватывать его нельзя (kill TUI-процесса не наша забота).
 */
export function resolveCopyPasteAction(event: CopyPasteKeyEvent, hasSelection: boolean): CopyPasteAction {
  if (!event.ctrlKey || event.metaKey || event.altKey) return 'passthrough';
  const key = event.key.toLowerCase();
  if (key === 'c') {
    return hasSelection ? 'copy' : 'passthrough';
  }
  if (key === 'v' && event.shiftKey) {
    return 'paste';
  }
  return 'passthrough';
}

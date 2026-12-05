/**
 * Публичная поверхность `terminal/` (WEB-TERM, T25): панель терминала и
 * склейка потока. Настоящий xterm — только в `xterm.ts`, чтобы `shell/` не
 * импортировал `@xterm/*` (правило §3.1).
 */

export { ACK_EVERY_BYTES, AckMeter, PaneStream } from './stream';
export type { PushResult, StreamStats } from './stream';
export { ResizeScheduler } from './resize';
export type { CancelScheduler, Scheduler, TerminalSize } from './resize';
export { TerminalView, afterLayout } from './view';
export type { HostObserver, TerminalFit, TerminalLike, TerminalViewOptions } from './view';
export { restoreSnapshot } from './restore';
export type { RestoreResult } from './restore';
export { resolveCopyPasteAction } from './copypaste';
export type { CopyPasteAction, CopyPasteKeyEvent } from './copypaste';
export { createXterm } from './xterm';
export type { XtermHandle, XtermOptions } from './xterm';

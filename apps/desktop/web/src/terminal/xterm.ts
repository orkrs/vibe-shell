/**
 * Единственное место фронта, где поднимается настоящий xterm.js (T25).
 *
 * Стек по плану §3.3: `@xterm/xterm` 6.0.0 + `@xterm/addon-fit` 0.11.0 +
 * `@xterm/addon-serialize` 0.14.0. Аддон serialize нужен T32 (восстановление
 * экрана), поэтому грузится здесь же — но не используется до T32.
 *
 * Опции намеренно минимальны: TUI vibe сам управляет alt-screen, bracketed
 * paste и мышью (факт §3), поэтому `macOptionIsMeta`/кастомные наборы клавиш не
 * переопределяются.
 *
 * **Про fit.** `FitAddon.proposeDimensions()` читает `getComputedStyle()`
 * родителя терминала: если у родителя нет *определённой* CSS-высоты (например
 * `height: 100%` в контейнере без высоты), `parseInt('auto')` даёт `NaN`, и
 * `fit()` молча ничего не делает — терминал остаётся 80×24 или, если ширина
 * посчиталась нулевой, превращается в 2 колонки. Поэтому хост терминала обязан
 * иметь определённый бокс (`.pane__host { position: absolute; inset: 0 }`), а
 * `fit()` вызывается после layout — см. `TerminalView.requestFit()` и
 * `shell/app.ts` (`afterLayout`).
 */

import { SerializeAddon } from '@xterm/addon-serialize';
import { FitAddon } from '@xterm/addon-fit';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';

import type { TerminalSize } from './resize';
import type { TerminalFit, TerminalLike } from './view';

/** Собранный xterm: терминал, fit и serialize. */
export interface XtermHandle {
  terminal: TerminalLike;
  fit: TerminalFit;
  /** Размер бокса хоста в px (диагностика; не путать с `cols/rows` модели). */
  size: () => TerminalSize;
  /** ANSI-сериализация буфера (T32); сейчас только проба API. */
  serialize: () => string;
  /** Освобождает DOM-узел терминала. */
  dispose(): void;
}

export interface XtermOptions {
  fontSize?: number;
  fontFamily?: string;
  scrollback?: number;
}

/** Размер бокса хоста без обращения к xterm (для диагностики и fallback-fit). */
export function hostSize(host: HTMLElement): TerminalSize {
  const rect = host.getBoundingClientRect();
  return { rows: Math.floor(rect.height), cols: Math.floor(rect.width) };
}

/** Создаёт xterm в `host` и возвращает ручки для {@link TerminalView}. */
export function createXterm(host: HTMLElement, options: XtermOptions = {}): XtermHandle {
  const terminal = new Terminal({
    convertEol: false,
    cursorBlink: true,
    fontSize: options.fontSize ?? 13,
    fontFamily: options.fontFamily ?? 'ui-monospace, "JetBrains Mono", Menlo, Consolas, monospace',
    scrollback: options.scrollback ?? 5_000,
    allowProposedApi: false,
  });
  const fitAddon = new FitAddon();
  const serializeAddon = new SerializeAddon();
  terminal.loadAddon(fitAddon);
  terminal.loadAddon(serializeAddon);
  terminal.open(host);
  // Первый fit — только если браузер уже посчитал бокс; иначе он no-op, и это
  // нормально: `TerminalView` повторит fit после layout (`afterLayout`).
  const fit = (): TerminalSize => {
    const proposed = fitAddon.proposeDimensions();
    if (proposed !== undefined && Number.isFinite(proposed.cols) && Number.isFinite(proposed.rows)) {
      fitAddon.fit();
    }
    return { rows: terminal.rows, cols: terminal.cols };
  };
  fit();

  return {
    terminal: terminal as unknown as TerminalLike,
    fit,
    /** Для диагностики: размер бокса хоста, а не модели терминала. */
    size: () => hostSize(host),
    serialize: () => serializeAddon.serialize(),
    dispose: () => {
      try {
        serializeAddon.dispose();
      } finally {
        fitAddon.dispose();
        terminal.dispose();
      }
    },
  };
}

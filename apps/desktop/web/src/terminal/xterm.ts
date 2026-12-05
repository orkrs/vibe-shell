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
 * **Про WebGL и копипаст (шаг 1 MVP, docs/14 §1).** После `open()` сюда
 * поднимается `@xterm/addon-webgl` 0.19.0 (единственная версия, собранная без
 * peer-зависимостей и совместимая с xterm 6.0.0: 0.18.0 требует ^5.0.0,
 * 0.20.0-beta — ^6.1.0-beta). Откат — DOM-рендер core, а не canvas-аддон:
 * `@xterm/addon-canvas@0.7.1` объявляет peer `^5.0.0` и с xterm 6 рискован
 * (лезет в те же внутренние сервисы, что и webgl), поэтому второй уровень
 * отката MVP — DOM-рендер; задачу «canvas как промежуточный откат» оставляем
 * аддону, когда он догонит 6.x. Копирование/вставка — Ctrl+Shift+C/V (и
 * Ctrl+C при выделении), решение принимает чистая {@link resolveCopyPasteAction}
 * из `copypaste.ts`; вставка идёт через `onPasteText` → `TerminalView.paste()`
 * (bracketed paste по режиму TUI — см. `shell/app.ts`).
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
import { WebglAddon } from '@xterm/addon-webgl';
import { Terminal } from '@xterm/xterm';
import '@xterm/xterm/css/xterm.css';

import { resolveCopyPasteAction } from './copypaste';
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
  /**
   * Куда отдать текст из буфера обмена (Ctrl+Shift+V). Вставка обязана идти
   * через `TerminalView.paste()` — только он знает про bracketed paste
   * (`?2004`), поэтому xterm сам в PTY ничего не пишет, а зовёт колбэк.
   */
  onPasteText?: (text: string) => void;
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

  // ── WebGL-рендер с откатом (шаг 1 MVP, docs/14 §1) ────────────────────────
  // Поднимаем аддон в try/catch: без WebGL2 (headless/софтверный стек) его
  // конструктор/activate бросает ошибку — тихо остаёмся на DOM-рендере core.
  let webgl: WebglAddon | null = null;
  try {
    webgl = new WebglAddon();
    webgl.onContextLoss(() => {
      // Потеря контекста (драйвер сбросил GPU): dispose аддона — xterm сам
      // возвращается на DOM-рендер, экран продолжает рисоваться.
      try {
        webgl?.dispose();
      } finally {
        webgl = null;
      }
    });
    terminal.loadAddon(webgl);
  } catch {
    // Аддон мог успеть частично активироваться до броска — dispose безопасен.
    try {
      webgl?.dispose();
    } catch {
      // не активировался вовсе — выбрасывать нечего
    }
    webgl = null;
  }

  // ── Копирование/вставка: Ctrl+Shift+C/V, Ctrl+C при выделении ─────────────
  // `clipboard` может отсутствовать (не secure context) — тогда тихо
  // пропускаем нажатие в xterm, не роняя панель.
  const onPasteText = options.onPasteText;
  terminal.attachCustomKeyEventHandler((event) => {
    if (event.type !== 'keydown') return true;
    const action = resolveCopyPasteAction(event, terminal.hasSelection());
    if (action === 'passthrough') return true;
    const clipboard = typeof navigator !== 'undefined' ? navigator.clipboard : undefined;
    if (clipboard === undefined) return true;
    if (action === 'copy') {
      const text = terminal.getSelection();
      if (text.length === 0) return true;
      void clipboard.writeText(text).catch(() => {});
      terminal.clearSelection();
      return false;
    }
    void clipboard
      .readText()
      .then((text) => {
        if (text.length > 0) onPasteText?.(text);
      })
      .catch(() => {});
    return false;
  });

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
        // WebGL-аддон обязан умирать ДО терминала: он держит canvas-контекст
        // и слушатели внутренних сервисов xterm (иначе dispose терминала
        // сыплет ошибками в консоль).
        try {
          webgl?.dispose();
        } finally {
          serializeAddon.dispose();
        }
      } finally {
        fitAddon.dispose();
        terminal.dispose();
      }
    },
  };
}

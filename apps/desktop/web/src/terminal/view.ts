/**
 * `TerminalView` — панель терминала (T25): mount, fit, ввод, поток байт, ack.
 *
 * Модуль **не** импортирует `@xterm/*`: конкретный терминал и его fit-аддон
 * приходят через {@link TerminalLike}/{@link TerminalFit}. Так тесты проверяют
 * склейку чанков, порог ack и дебаунс resize без canvas/DOM-рендера xterm
 * (план §8.2 — «вся логика проверяется без окна»), а прод собирает xterm в
 * `terminal/xterm.ts`.
 *
 * Границы с бэкендом — только через {@link TerminalPort} (`ipc.ts`): байты не
 * интерпретируются (vt100 на бэке), дерево не трогается.
 */

import type { PaneId, Problem } from '../contracts';
import { asProblem, type ExitInfo, type PaneChunk, type TerminalPort } from '../ipc';
import { ResizeScheduler, type CancelScheduler, type ResizeSchedulerOptions, type Scheduler, type TerminalSize } from './resize';
import { ACK_EVERY_BYTES, PaneStream, type StreamStats } from './stream';

/** Минимум xterm.js, нужный панели. */
export interface TerminalLike {
  write(data: string | Uint8Array): void;
  focus(): void;
  dispose(): void;
  onData(listener: (data: string) => void): { dispose(): void };
  readonly cols: number;
  readonly rows: number;
  /** Режимы xterm; `bracketedPasteMode` включает TUI через `?2004h`. */
  readonly modes?: { bracketedPasteMode?: boolean };
  /** Перерисовка после resize (в xterm — внутрений механизм; здесь — для фейков). */
  resize?(cols: number, rows: number): void;
}

/** `FitAddon.fit()` в проде; в тестах — управляемая заглушка. */
export type TerminalFit = () => TerminalSize;

/** Наблюдатель размера хоста; в проде — `ResizeObserver`. */
export type HostObserver = (host: HTMLElement, onResize: () => void) => () => void;

export interface TerminalViewOptions {
  pane: PaneId;
  host: HTMLElement;
  port: TerminalPort;
  terminal: TerminalLike;
  fit: TerminalFit;
  onExit?: (exit: ExitInfo) => void;
  onProblem?: (problem: Problem) => void;
  /** Порог ack; по умолчанию {@link ACK_EVERY_BYTES}. */
  ackEvery?: number;
  /** Дебаунс resize, мс (по умолчанию 16 — 60 Гц). */
  resizeDebounceMs?: number;
  now?: () => number;
  schedule?: Scheduler;
  cancel?: CancelScheduler;
  observe?: HostObserver;
  /** Кодировщик ввода (по умолчанию UTF-8). */
  encode?: (text: string) => Uint8Array;
  onSize?: (size: TerminalSize) => void;
}

const bracketPasteStart = '\u001b[200~';
const bracketPasteEnd = '\u001b[201~';

function defaultObserve(host: HTMLElement, onResize: () => void): () => void {
  if (typeof ResizeObserver === 'undefined') return () => {};
  const observer = new ResizeObserver(() => onResize());
  observer.observe(host);
  return () => observer.disconnect();
}

function defaultEncode(text: string): Uint8Array {
  return new TextEncoder().encode(text);
}

/**
 * Выполняет `callback` после того, как браузер посчитал layout.
 *
 * Нужно потому, что `FitAddon` читает `getComputedStyle()` родителя: до первого
 * layout там `auto`/`0`, и `fit()` молча no-op. Два кадра — первый layout,
 * второй после применения всех стилей (шрифт, скроллбар).
 */
export function afterLayout(callback: () => void, frames = 2): void {
  if (typeof requestAnimationFrame === 'function') {
    const step = (left: number): void => {
      if (left <= 0) {
        callback();
        return;
      }
      requestAnimationFrame(() => step(left - 1));
    };
    step(frames);
    return;
  }
  callback();
}

/** Панель терминала одной сессии (панели сессии делят один PTY — И1). */
export class TerminalView {
  private readonly options: TerminalViewOptions;
  private readonly stream: PaneStream;
  private readonly resize: ResizeScheduler;
  private readonly input: { dispose(): void };
  private readonly unobserve: () => void;
  private unsubscribeStream: (() => void) | null = null;
  private disposed = false;
  private writtenBytes = 0;

  private constructor(options: TerminalViewOptions) {
    this.options = options;
    const { port, pane } = options;
    this.stream = new PaneStream(
      (bytes) => this.writeBytes(bytes),
      (bytes) => {
        void this.report(port.paneAck(pane, bytes));
      },
      options.ackEvery ?? ACK_EVERY_BYTES,
    );
    this.resize = new ResizeScheduler({
      fire: (size) => {
        this.options.onSize?.(size);
        void this.report(port.paneResize(pane, size.rows, size.cols));
      },
      debounceMs: options.resizeDebounceMs,
      now: options.now,
      schedule: options.schedule,
      cancel: options.cancel,
    } as ResizeSchedulerOptions);
    this.input = options.terminal.onData((data) => this.sendInput(data));
    this.unobserve = (options.observe ?? defaultObserve)(options.host, () => this.requestFit());
  }

  /** Монтирует панель и подписывается на поток вывода. */
  static async mount(options: TerminalViewOptions): Promise<TerminalView> {
    const view = new TerminalView(options);
    try {
      view.unsubscribeStream = await options.port.terminalStream(
        options.pane,
        (chunk: PaneChunk) => view.accept(chunk),
        (exit: ExitInfo) => {
          if (view.disposed) return;
          options.onExit?.(exit);
        },
      );
    } catch (error) {
      view.dispose();
      throw asProblem(error);
    }
    view.requestFit();
    view.focus();
    return view;
  }

  /** Принят чанк вывода (вызывается каналом; тесты дергают напрямую). */
  accept(chunk: PaneChunk): void {
    if (this.disposed) return;
    this.stream.push(chunk);
  }

  /** Программная вставка: оборачивает в bracketed paste, если TUI его включил. */
  paste(text: string): void {
    if (this.disposed || text.length === 0) return;
    const bracketed = this.options.terminal.modes?.bracketedPasteMode === true;
    this.sendInput(bracketed ? `${bracketPasteStart}${text}${bracketPasteEnd}` : text);
  }

  /** Нажатие клавиши/ввод как текст (тот же путь, что `onData`). */
  sendInput(text: string): void {
    if (this.disposed || text.length === 0) return;
    const encode = this.options.encode ?? defaultEncode;
    void this.report(this.options.port.paneWrite(this.options.pane, encode(text)));
  }

  /** Подгоняет терминал под хост и (по дебаунсу) шлёт `pane_resize`. */
  requestFit(): void {
    if (this.disposed) return;
    const size = this.options.fit();
    this.options.terminal.resize?.(size.cols, size.rows);
    this.resize.request(size);
  }

  /** Повторный fit после layout (после показа вкладки, ресайза окна, раскрытия). */
  refitAfterLayout(frames = 2): void {
    afterLayout(() => this.requestFit(), frames);
  }

  /** Дописывает байты в терминал (снапшот при восстановлении — T32). */
  writeBytes(bytes: Uint8Array): void {
    if (this.disposed) return;
    this.writtenBytes += bytes.byteLength;
    this.options.terminal.write(bytes);
  }

  focus(): void {
    this.options.terminal.focus();
  }

  /** Сколько байт уже ушло в терминал (для отладки/статуса). */
  get bytesWritten(): number {
    return this.writtenBytes;
  }

  /** Статистика потока: дубликаты и пропуски нумерации. */
  get streamStats(): Readonly<StreamStats> {
    return this.stream.stats;
  }

  /** Сколько раз отправляли `pane_resize`. */
  get resizeCount(): number {
    return this.resize.firedCount;
  }

  dispose(): void {
    if (this.disposed) return;
    this.disposed = true;
    this.input.dispose();
    this.unobserve();
    this.resize.dispose();
    this.unsubscribeStream?.();
    this.unsubscribeStream = null;
    this.options.terminal.dispose();
  }

  private async report(promise: Promise<void>): Promise<void> {
    try {
      await promise;
    } catch (error) {
      if (this.disposed) return;
      this.options.onProblem?.(asProblem(error));
    }
  }
}

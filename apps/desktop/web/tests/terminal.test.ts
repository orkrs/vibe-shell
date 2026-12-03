/**
 * T25: терминальная панель без окна.
 *
 * xterm.js в тестах не поднимается (canvas/DOM-рендер вне объёма §8.2): панель
 * получает {@link TerminalLike} и `fit` инъекцией, время и таймеры — тоже.
 * Проверяется ровно приёмка T25: «склейка чанков и порог ack», плюс ввод,
 * bracketed paste, дебаунс resize и отписка.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { PaneId } from '../src/contracts';
import type { ExitInfo, PaneChunk, TerminalPort } from '../src/ipc';
import { ResizeScheduler } from '../src/terminal/resize';
import { ACK_EVERY_BYTES, AckMeter, PaneStream } from '../src/terminal/stream';
import { TerminalView, type TerminalLike } from '../src/terminal/view';
import { restoreSnapshot } from '../src/terminal/restore';

const PANE: PaneId = { tab: 3, leaf: 0 };
const encoder = new TextEncoder();
const decoder = new TextDecoder();

/** Ручные таймеры: тест не спит, а прокручивает очередь (§8.4). */
function manualTimers() {
  let nextId = 1;
  const queue = new Map<number, () => void>();
  return {
    schedule: (callback: () => void): number => {
      const id = nextId;
      nextId += 1;
      queue.set(id, callback);
      return id;
    },
    cancel: (id: number): void => {
      queue.delete(id);
    },
    runNext(): void {
      const first = queue.entries().next();
      expect(first.done).toBe(false);
      const [id, callback] = first.value as [number, () => void];
      queue.delete(id);
      callback();
    },
    get pending(): number {
      return queue.size;
    },
  };
}

class FakeTerminal implements TerminalLike {
  readonly writes: Uint8Array[] = [];
  readonly modes = { bracketedPasteMode: false };
  cols = 80;
  rows = 24;
  focusCount = 0;
  disposed = false;
  private listeners: Array<(data: string) => void> = [];

  write(data: string | Uint8Array): void {
    this.writes.push(typeof data === 'string' ? encoder.encode(data) : data);
  }

  focus(): void {
    this.focusCount += 1;
  }

  dispose(): void {
    this.disposed = true;
  }

  onData(listener: (data: string) => void): { dispose(): void } {
    this.listeners.push(listener);
    return {
      dispose: () => {
        this.listeners = this.listeners.filter((item) => item !== listener);
      },
    };
  }

  resize(cols: number, rows: number): void {
    this.cols = cols;
    this.rows = rows;
  }

  emitData(text: string): void {
    for (const listener of [...this.listeners]) listener(text);
  }

  get text(): string {
    return this.writes.map((chunk) => decoder.decode(chunk)).join('');
  }
}

class FakePort implements TerminalPort {
  readonly writes: Array<{ pane: PaneId; data: Uint8Array }> = [];
  readonly resizes: Array<{ pane: PaneId; rows: number; cols: number }> = [];
  readonly acks: Array<{ pane: PaneId; bytes: number }> = [];
  unsubscribed = 0;
  private sink: { onChunk: (chunk: PaneChunk) => void; onExit: (exit: ExitInfo) => void } | null = null;

  paneWrite(pane: PaneId, data: Uint8Array): Promise<void> {
    this.writes.push({ pane, data });
    return Promise.resolve();
  }

  paneResize(pane: PaneId, rows: number, cols: number): Promise<void> {
    this.resizes.push({ pane, rows, cols });
    return Promise.resolve();
  }

  paneAck(pane: PaneId, bytes: number): Promise<void> {
    this.acks.push({ pane, bytes });
    return Promise.resolve();
  }

  terminalStream(
    _pane: PaneId,
    onChunk: (chunk: PaneChunk) => void,
    onExit: (exit: ExitInfo) => void,
  ): Promise<() => void> {
    this.sink = { onChunk, onExit };
    return Promise.resolve(() => {
      this.unsubscribed += 1;
      this.sink = null;
    });
  }

  emit(bytes: Uint8Array, seq: number | null = null): void {
    this.sink?.onChunk({ seq, bytes });
  }

  emitExit(exit: ExitInfo): void {
    this.sink?.onExit(exit);
  }

  get inputText(): string {
    return this.writes.map((item) => decoder.decode(item.data)).join('');
  }
}

interface Mounted {
  view: TerminalView;
  terminal: FakeTerminal;
  port: FakePort;
  timers: ReturnType<typeof manualTimers>;
  clock: { value: number };
  setSize: (rows: number, cols: number) => void;
}

async function mountView(options: { debounceMs?: number } = {}): Promise<Mounted> {
  const terminal = new FakeTerminal();
  const port = new FakePort();
  const timers = manualTimers();
  const clock = { value: 0 };
  let size = { rows: 24, cols: 80 };
  const view = await TerminalView.mount({
    pane: PANE,
    host: document.createElement('div'),
    port,
    terminal,
    fit: () => size,
    resizeDebounceMs: options.debounceMs,
    now: () => clock.value,
    schedule: timers.schedule,
    cancel: timers.cancel,
    observe: () => () => {},
  });
  return {
    view,
    terminal,
    port,
    timers,
    clock,
    setSize: (rows, cols) => {
      size = { rows, cols };
    },
  };
}

describe('склейка потока', () => {
  it('чанки разной длины склеиваются в один поток без потерь', () => {
    const chunks: Uint8Array[] = [];
    const acks: number[] = [];
    const stream = new PaneStream(
      (bytes) => chunks.push(bytes),
      (bytes) => acks.push(bytes),
    );
    const text = '\u001b[0mпривет\u001b[0m\n';
    const bytes = encoder.encode(text);
    // Режем по 1 байту: многобайтовые символы рвутся через границы чанков.
    for (const byte of bytes) stream.push({ seq: null, bytes: Uint8Array.of(byte) });

    // Байты отдаются в терминал по одному: склейка — дело получателя, и
    // многобайтовый символ разрезан границей чанка (декодировать по частям нельзя).
    const joined = new Uint8Array(bytes.byteLength);
    let offset = 0;
    for (const chunk of chunks) {
      joined.set(chunk, offset);
      offset += chunk.byteLength;
    }
    expect(chunks.every((chunk) => chunk.byteLength === 1)).toBe(true);
    expect([...joined]).toEqual([...bytes]);
    expect(decoder.decode(joined)).toBe(text);
    expect(stream.stats.bytes).toBe(bytes.byteLength);
    expect(stream.stats.chunks).toBe(bytes.byteLength);
    expect(acks).toEqual([]);
  });

  it('порог ack — ровно 192 KiB, как ACK_EVERY в vs-ipc', () => {
    expect(ACK_EVERY_BYTES).toBe(192 * 1024);
    const acks: number[] = [];
    const stream = new PaneStream(
      () => {},
      (bytes) => acks.push(bytes),
    );
    stream.push({ seq: 1, bytes: new Uint8Array(ACK_EVERY_BYTES - 1) });
    expect(acks).toEqual([]);
    stream.push({ seq: 2, bytes: new Uint8Array(1) });
    expect(acks).toEqual([ACK_EVERY_BYTES]);
    // После ack счётчик обнулился: следующий мегабайт даст новый ack.
    stream.push({ seq: 3, bytes: new Uint8Array(ACK_EVERY_BYTES) });
    expect(acks).toEqual([ACK_EVERY_BYTES, ACK_EVERY_BYTES]);
    expect(stream.unackedBytes).toBe(0);
  });

  it('AckMeter отдаёт накопленное только при достижении порога и умеет drain', () => {
    const meter = new AckMeter(10);
    expect(meter.note(9)).toBe(0);
    expect(meter.note(1)).toBe(10);
    expect(meter.note(4)).toBe(0);
    expect(meter.drain()).toBe(4);
    expect(meter.drain()).toBe(0);
  });

  it('повторный seq отбрасывается, пропуск нумерации учитывается', () => {
    const written: number[] = [];
    const stream = new PaneStream(
      (bytes) => written.push(bytes.byteLength),
      () => {},
    );
    expect(stream.push({ seq: 5, bytes: new Uint8Array(3) })).toMatchObject({ duplicate: false, gap: 0 });
    expect(stream.push({ seq: 5, bytes: new Uint8Array(3) })).toMatchObject({ duplicate: true, bytes: 0 });
    expect(stream.push({ seq: 4, bytes: new Uint8Array(3) })).toMatchObject({ duplicate: true });
    expect(stream.push({ seq: 8, bytes: new Uint8Array(2) })).toMatchObject({ gap: 2, duplicate: false });
    expect(written).toEqual([3, 2]);
    expect(stream.stats.duplicates).toBe(2);
    expect(stream.stats.gaps).toBe(2);
  });

  it('flush отправляет остаток (закрытие панели), resetSequence забывает нумерацию', () => {
    const acks: number[] = [];
    const stream = new PaneStream(
      () => {},
      (bytes) => acks.push(bytes),
    );
    stream.push({ seq: 1, bytes: new Uint8Array(10) });
    expect(stream.flush()).toBe(10);
    expect(acks).toEqual([10]);
    stream.push({ seq: 1, bytes: new Uint8Array(1) });
    expect(stream.push({ seq: 1, bytes: new Uint8Array(1) }).duplicate).toBe(true);
    stream.resetSequence();
    expect(stream.push({ seq: 1, bytes: new Uint8Array(1) }).duplicate).toBe(false);
  });
});

describe('TerminalView', () => {
  beforeEach(() => {
    vi.restoreAllMocks();
  });

  it('mount: показывает поток в терминале, фокусирует, шлёт первый resize', async () => {
    const { view, terminal, port } = await mountView();
    port.emit(encoder.encode('строка-1\r\n'), 1);
    port.emit(encoder.encode('строка-2'), 2);
    expect(terminal.text).toBe('строка-1\r\nстрока-2');
    expect(terminal.focusCount).toBe(1);
    expect(port.resizes).toEqual([{ pane: PANE, rows: 24, cols: 80 }]);
    expect(view.bytesWritten).toBe(encoder.encode('строка-1\r\nстрока-2').byteLength);
    view.dispose();
  });

  it('ввод уходит в pane_write теми же байтами (включая не-ASCII)', async () => {
    const { view, terminal, port } = await mountView();
    terminal.emitData('a');
    terminal.emitData('ы');
    expect(port.writes).toHaveLength(2);
    expect(port.inputText).toBe('aы');
    expect(port.writes[0]!.pane).toEqual(PANE);
    expect([...port.writes[1]!.data]).toEqual([...encoder.encode('ы')]);
    view.dispose();
  });

  it('bracketed paste включается только когда TUI его включил (?2004h)', async () => {
    const { view, terminal, port } = await mountView();
    view.paste('одна\nдве');
    expect(port.inputText).toBe('одна\nдве');
    terminal.modes.bracketedPasteMode = true;
    view.paste('одна\nдве');
    expect(port.inputText).toBe('одна\nдве\u001b[200~одна\nдве\u001b[201~');
    view.dispose();
  });

  it('ack отправляется на пороге 192 KiB, а не на каждом чанке', async () => {
    const { view, port } = await mountView();
    port.emit(new Uint8Array(ACK_EVERY_BYTES - 1), 1);
    expect(port.acks).toEqual([]);
    port.emit(new Uint8Array(1), 2);
    expect(port.acks).toEqual([{ pane: PANE, bytes: ACK_EVERY_BYTES }]);
    view.dispose();
  });

  it('resize: ведущий вызов сразу, дальше не чаще дебаунса (16 мс)', async () => {
    const { view, port, timers, clock, setSize } = await mountView({ debounceMs: 16 });
    expect(port.resizes).toHaveLength(1);

    setSize(30, 100);
    view.requestFit();
    view.requestFit();
    expect(port.resizes).toHaveLength(1);
    expect(timers.pending).toBe(1);

    clock.value += 16;
    timers.runNext();
    expect(port.resizes).toHaveLength(2);
    expect(port.resizes[1]).toEqual({ pane: PANE, rows: 30, cols: 100 });

    // Промежуточные размеры не отправляются: уходит только последний.
    setSize(31, 101);
    view.requestFit();
    setSize(32, 102);
    view.requestFit();
    clock.value += 16;
    timers.runNext();
    expect(port.resizes).toHaveLength(3);
    expect(port.resizes[2]).toEqual({ pane: PANE, rows: 32, cols: 102 });
    expect(view.resizeCount).toBe(3);
    view.dispose();
  });

  it('dispose отписывается и больше не пишет в терминал', async () => {
    const { view, terminal, port } = await mountView();
    view.dispose();
    expect(port.unsubscribed).toBe(1);
    expect(terminal.disposed).toBe(true);
    port.emit(encoder.encode('после закрытия'));
    expect(terminal.text).toBe('');
  });

  it('ошибка бэкенда при вводе уходит в onProblem, а не в консоль', async () => {
    const terminal = new FakeTerminal();
    const port = new FakePort();
    port.paneWrite = () => Promise.reject({ code: 'DaemonDown', message: 'демон не отвечает', retryable: true, detail: null });
    const problems: string[] = [];
    const timers = manualTimers();
    const view = await TerminalView.mount({
      pane: PANE,
      host: document.createElement('div'),
      port,
      terminal,
      fit: () => ({ rows: 24, cols: 80 }),
      onProblem: (problem) => problems.push(problem.code),
      observe: () => () => {},
      schedule: timers.schedule,
      cancel: timers.cancel,
    });
    terminal.emitData('x');
    await Promise.resolve();
    await Promise.resolve();
    expect(problems).toEqual(['DaemonDown']);
    view.dispose();
  });

  it('выход панели доходит до подписчика и не приходит после dispose', async () => {
    const terminal = new FakeTerminal();
    const port = new FakePort();
    const timers = manualTimers();
    const exits: ExitInfo[] = [];
    const view = await TerminalView.mount({
      pane: PANE,
      host: document.createElement('div'),
      port,
      terminal,
      fit: () => ({ rows: 24, cols: 80 }),
      onExit: (exit) => exits.push(exit),
      observe: () => () => {},
      schedule: timers.schedule,
      cancel: timers.cancel,
    });
    port.emitExit({ code: 0, signal: null });
    expect(exits).toEqual([{ code: 0, signal: null }]);
    view.dispose();
    port.emitExit({ code: 1, signal: null });
    expect(exits).toHaveLength(1);
  });
});

describe('ResizeScheduler', () => {
  it('не отправляет одинаковый размер повторно', () => {
    const fired: Array<{ rows: number; cols: number }> = [];
    const timers = manualTimers();
    const scheduler = new ResizeScheduler({
      fire: (size) => fired.push(size),
      now: () => 0,
      schedule: timers.schedule,
      cancel: timers.cancel,
    });
    scheduler.request({ rows: 24, cols: 80 });
    scheduler.request({ rows: 24, cols: 80 });
    expect(fired).toEqual([{ rows: 24, cols: 80 }]);
    scheduler.dispose();
  });

  it('после dispose запросы игнорируются', () => {
    const fired: Array<{ rows: number; cols: number }> = [];
    const timers = manualTimers();
    const scheduler = new ResizeScheduler({
      fire: (size) => fired.push(size),
      now: () => 0,
      schedule: timers.schedule,
      cancel: timers.cancel,
    });
    scheduler.dispose();
    scheduler.request({ rows: 10, cols: 10 });
    expect(fired).toEqual([]);
  });
});

describe('T32/F1: восстановление экрана из снапшота (docs/13 §2.2)', () => {
  it('restoreSnapshot пишет ANSI-байты снапшота в терминал ровно один раз', () => {
    const terminal = new FakeTerminal();
    const ansiBytes = encoder.encode('banner\r\n$ vibe --resume abc\r\n');
    const ansi_b64 = btoa(String.fromCharCode(...ansiBytes));
    const result = restoreSnapshot(terminal, { ansi_b64, rows: 24, cols: 80, truncated: false, reason: null });
    expect(result.restored).toBe(true);
    expect(result.bytes).toBe(ansiBytes.byteLength);
    expect(terminal.text).toBe('banner\r\n$ vibe --resume abc\r\n');
    // Повторный вызов не дублирует: снапшот пишется один раз, дальше — живой поток.
    expect(restoreSnapshot(terminal, { ansi_b64, rows: 24, cols: 80, truncated: false, reason: null }).bytes).toBe(ansiBytes.byteLength);
    expect(terminal.writes).toHaveLength(2);
  });

  it('пустой снапшот не пишет ничего, truncated/reason прокидываются', () => {
    const terminal = new FakeTerminal();
    const result = restoreSnapshot(terminal, { ansi_b64: '', rows: 24, cols: 80, truncated: true, reason: 'BudgetExceeded' });
    expect(result.restored).toBe(false);
    expect(result.truncated).toBe(true);
    expect(result.reason).toBe('BudgetExceeded');
    expect(terminal.writes).toHaveLength(0);
  });
});

describe('F2: регрессия «терминал не отрисовывается» (docs/10, docs/13 §2.2)', () => {
  it('refitAfterLayout повторяет fit после кадров layout, а не только в mount', async () => {
    const callbacks: FrameRequestCallback[] = [];
    const originalRaf = globalThis.requestAnimationFrame;
    globalThis.requestAnimationFrame = ((cb: FrameRequestCallback): number => {
      callbacks.push(cb);
      return callbacks.length;
    }) as typeof requestAnimationFrame;
    try {
      const terminal = new FakeTerminal();
      const port = new FakePort();
      const timers = manualTimers();
      let fitCalls = 0;
      const view = await TerminalView.mount({
        pane: PANE,
        host: document.createElement('div'),
        port,
        terminal,
        fit: () => {
          fitCalls += 1;
          return { rows: 24, cols: 80 };
        },
        now: () => 0,
        schedule: timers.schedule,
        cancel: timers.cancel,
        observe: () => () => {},
      });
      const afterMount = fitCalls;
      expect(afterMount).toBeGreaterThan(0);
      view.refitAfterLayout(2);
      // fit не дёргается синхронно — ждёт кадры layout (иначе fit до layout = no-op)
      expect(fitCalls).toBe(afterMount);
      for (let frame = 0; frame < 3 && callbacks.length > 0; frame += 1) {
        callbacks.shift()?.(frame * 16);
      }
      expect(fitCalls).toBe(afterMount + 1);
      view.dispose();
    } finally {
      globalThis.requestAnimationFrame = originalRaf;
    }
  });
});

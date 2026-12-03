/**
 * Дебаунс resize панели (T25, риск R-7).
 *
 * Правило: ведущее ребро — сразу (реакция на первое движение дивайдера), дальше
 * не чаще `debounceMs` (по умолчанию 16 мс ≈ 60 Гц, план §8/R-7). Таймер и время
 * инъектируются — тест не спит, а «прокручивает» время вручную (§8.4: `sleep`
 * вместо ожидания события запрещён).
 */

/** Размер терминала в клетках. */
export interface TerminalSize {
  rows: number;
  cols: number;
}

/** Функция планирования: `setTimeout` в проде, ручная очередь в тестах. */
export type Scheduler = (callback: () => void, delayMs: number) => number;
/** Отмена запланированного вызова. */
export type CancelScheduler = (handle: number) => void;

export interface ResizeSchedulerOptions {
  fire: (size: TerminalSize) => void;
  debounceMs?: number;
  now?: () => number;
  schedule?: Scheduler;
  cancel?: CancelScheduler;
  /** Сравнение размеров (тесты могут подменить). */
  isEqual?: (a: TerminalSize, b: TerminalSize) => boolean;
}

function sameSize(a: TerminalSize, b: TerminalSize): boolean {
  return a.rows === b.rows && a.cols === b.cols;
}

/** Планировщик отправки `pane_resize` с ведущим и хвостовым ребром. */
export class ResizeScheduler {
  private readonly debounceMs: number;
  private readonly now: () => number;
  private readonly schedule: Scheduler;
  private readonly cancelTimer: CancelScheduler;
  private readonly isEqual: (a: TerminalSize, b: TerminalSize) => boolean;
  private readonly fire: (size: TerminalSize) => void;

  private pending: TerminalSize | null = null;
  private lastFired: TerminalSize | null = null;
  private lastFireAt = 0;
  private timer: number | null = null;
  private disposed = false;
  private fired = 0;

  constructor(options: ResizeSchedulerOptions) {
    this.fire = options.fire;
    this.debounceMs = options.debounceMs ?? 16;
    this.now = options.now ?? (() => Date.now());
    this.schedule =
      options.schedule ??
      ((callback, delay) => {
        return setTimeout(callback, delay) as unknown as number;
      });
    this.cancelTimer =
      options.cancel ??
      ((handle) => {
        clearTimeout(handle as unknown as ReturnType<typeof setTimeout>);
      });
    this.isEqual = options.isEqual ?? sameSize;
  }

  /** Сколько раз реально отправляли `pane_resize`. */
  get firedCount(): number {
    return this.fired;
  }

  /** Просит отправить новый размер панели. */
  request(size: TerminalSize): void {
    if (this.disposed) return;
    if (this.lastFired !== null && this.isEqual(size, this.lastFired) && this.pending === null) return;
    this.pending = size;
    if (this.timer === null) this.flushNow();
  }

  /** Завершает планировщик: следующий `request` игнорируется. */
  dispose(): void {
    this.disposed = true;
    if (this.timer !== null) {
      this.cancelTimer(this.timer);
      this.timer = null;
    }
    this.pending = null;
  }

  private flushNow(): void {
    const size = this.pending;
    this.pending = null;
    if (size !== null) {
      this.lastFired = size;
      this.lastFireAt = this.now();
      this.fired += 1;
      this.fire(size);
    }
    this.arm(this.debounceMs);
  }

  private arm(delayMs: number): void {
    if (this.timer !== null) this.cancelTimer(this.timer);
    this.timer = this.schedule(() => this.tick(), Math.max(0, delayMs));
  }

  private tick(): void {
    this.timer = null;
    if (this.disposed) return;
    if (this.pending === null) return;
    const elapsed = this.now() - this.lastFireAt;
    if (elapsed >= this.debounceMs) {
      this.flushNow();
      return;
    }
    this.arm(this.debounceMs - elapsed);
  }
}

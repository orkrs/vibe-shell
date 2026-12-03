/**
 * Поток байт панели: порядок по `seq`, дедуп, учёт `ack` (T25).
 *
 * Никакой интерпретации байт здесь нет: vt100 живёт на бэке (план §3.1,
 * «WEB-TERM: байты не интерпретировать»). Модуль только склеивает чанки и
 * решает, когда отправить `pane_ack`.
 *
 * Порог ack — 192 KiB, как `ACK_EVERY` в `vs-ipc/src/credit.rs` (риск R-8):
 * окно 512 KiB стартует, ACK каждые 192 KiB. Пока ack не отправлен, демон
 * считает эти байты «в полёте» и остановит отправку на границе окна.
 */

import type { PaneChunk } from '../ipc';

/** Порог подтверждения: столько байт накопили — отправляем `pane_ack`. */
export const ACK_EVERY_BYTES = 192 * 1024;

/** Счётчик неподтверждённых байт. */
export class AckMeter {
  private unacked = 0;

  constructor(private readonly ackEvery: number = ACK_EVERY_BYTES) {}

  get unackedBytes(): number {
    return this.unacked;
  }

  get threshold(): number {
    return this.ackEvery;
  }

  /**
   * Учитывает отправленные в терминал байты и возвращает размер ack, если порог
   * достигнут (иначе `0`). Возврат вместо побочного эффекта — чтобы вызывающий
   * сам решал, как отправлять `pane_ack`.
   */
  note(bytes: number): number {
    if (bytes > 0) this.unacked += bytes;
    return this.take();
  }

  /** Забирает накопленное, если порог достигнут. */
  take(): number {
    if (this.unacked < this.ackEvery) return 0;
    const taken = this.unacked;
    this.unacked = 0;
    return taken;
  }

  /** Забирает всё накопленное (принудительный ack: закрытие панели). */
  drain(): number {
    const taken = this.unacked;
    this.unacked = 0;
    return taken;
  }
}

/** Результат приёма одного чанка. */
export interface PushResult {
  /** Сколько байт реально ушло в терминал (0 у дубликата). */
  bytes: number;
  /** Размер ack к отправке (`0` — не пора). */
  ack: number;
  /** Чанк повторный (`seq` не больше последнего) и был отброшен. */
  duplicate: boolean;
  /** Пропуск в нумерации: сколько номеров не пришло. */
  gap: number;
}

/** Статистика потока — для маркера «поток урезан»/отладки. */
export interface StreamStats {
  chunks: number;
  bytes: number;
  duplicates: number;
  gaps: number;
}

/**
 * Склейка потока панели.
 *
 * `seq === null` (сырой `InvokeResponseBody` без номера) считается порядком
 * доставки: такие чанки не дедуплицируются.
 */
export class PaneStream {
  private lastSeq: number | null = null;
  private readonly meter: AckMeter;
  private readonly counters: StreamStats = { chunks: 0, bytes: 0, duplicates: 0, gaps: 0 };

  constructor(
    private readonly onBytes: (bytes: Uint8Array) => void,
    private readonly onAck: (bytes: number) => void,
    ackEvery: number = ACK_EVERY_BYTES,
  ) {
    this.meter = new AckMeter(ackEvery);
  }

  get stats(): Readonly<StreamStats> {
    return this.counters;
  }

  get unackedBytes(): number {
    return this.meter.unackedBytes;
  }

  push(chunk: PaneChunk): PushResult {
    this.counters.chunks += 1;
    let gap = 0;
    if (chunk.seq !== null) {
      if (this.lastSeq !== null && chunk.seq <= this.lastSeq) {
        this.counters.duplicates += 1;
        return { bytes: 0, ack: 0, duplicate: true, gap: 0 };
      }
      if (this.lastSeq !== null && chunk.seq > this.lastSeq + 1) {
        gap = chunk.seq - this.lastSeq - 1;
        this.counters.gaps += gap;
      }
      this.lastSeq = chunk.seq;
    }

    const bytes = chunk.bytes.byteLength;
    if (bytes > 0) {
      this.onBytes(chunk.bytes);
      this.counters.bytes += bytes;
    }
    const ack = this.meter.note(bytes);
    if (ack > 0) this.onAck(ack);
    return { bytes, ack, duplicate: false, gap };
  }

  /** Принудительный ack (например, перед закрытием панели). */
  flush(): number {
    const drained = this.meter.drain();
    if (drained > 0) this.onAck(drained);
    return drained;
  }

  /** Сброс нумерации после реконнекта: дальше идёт снапшот (T32). */
  resetSequence(): void {
    this.lastSeq = null;
  }
}

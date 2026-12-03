/**
 * T24: `ipc.ts` — обёртки §4.9 и mock-режим.
 *
 * Настоящий Tauri здесь не поднимается (команд APP ещё нет, T23): проверяется
 * mock-транспорт, разбор канала `terminal_stream` и нормализация ошибок —
 * то есть всё, что фронт делает до появления Rust.
 */

import { describe, expect, it } from 'vitest';

import goldenJson from '../../../../crates/vs-model/tests/golden/workspace_snapshot.json';
import fixtureJson from './fixtures/snapshot-110.json';
import { isWorkspaceSnapshot, validateWorkspaceSnapshot } from '../src/contracts';
import { decodeBase64 } from '../src/terminal/restore';
import {
  asProblem,
  connect,
  decodeStreamMessage,
  type PaneChunk,
  type VsEvent,
} from '../src/ipc';
import { createMockIpc, paneKey } from '../src/mock/ipc-mock';

const decoder = new TextDecoder();

/** Дренаж очереди микрозадач (mock намеренно не использует таймеры). */
async function settle(): Promise<void> {
  await Promise.resolve();
  await Promise.resolve();
  await Promise.resolve();
}

describe('decodeStreamMessage (канал terminal_stream)', () => {
  it('принимает ArrayBuffer, Uint8Array и массив чисел', () => {
    const bytes = Uint8Array.of(1, 2, 3);
    expect(decodeStreamMessage(bytes.buffer.slice(0))).toEqual({ chunk: { seq: null, bytes: Uint8Array.of(1, 2, 3) } });
    expect(decodeStreamMessage(bytes)).toEqual({ chunk: { seq: null, bytes: Uint8Array.of(1, 2, 3) } });
    expect(decodeStreamMessage([1, 2, 3])).toEqual({ chunk: { seq: null, bytes: Uint8Array.of(1, 2, 3) } });
  });

  it('принимает объект {seq, bytes}, который может прислать APP (T23)', () => {
    const decoded = decodeStreamMessage({ seq: 7, bytes: Uint8Array.of(65, 66) });
    expect(decoded).toEqual({ chunk: { seq: 7, bytes: Uint8Array.of(65, 66) } });
  });

  it('принимает выход панели', () => {
    expect(decodeStreamMessage({ exit: { code: 0, signal: null } })).toEqual({ exit: { code: 0, signal: null } });
    expect(decodeStreamMessage({ exit: { signal: 9 } })).toEqual({ exit: { code: null, signal: 9 } });
  });

  it('неизвестное сообщение не роняет поток', () => {
    expect(decodeStreamMessage({ nonsense: true })).toBeNull();
    expect(decodeStreamMessage(null)).toBeNull();
  });
});

describe('asProblem', () => {
  it('Problem из Rust проходит без изменений', () => {
    const problem = { code: 'LeaseConflict', message: 'занята pid 42', retryable: false, detail: null };
    expect(asProblem(problem)).toBe(problem);
  });

  it('Error превращается в Internal с текстом', () => {
    const problem = asProblem(new Error('сокет закрыт'));
    expect(problem.code).toBe('Internal');
    expect(problem.message).toBe('сокет закрыт');
    expect(problem.retryable).toBe(false);
  });

  it('строка вида "DaemonDown: текст" маппится в код', () => {
    expect(asProblem('DaemonDown: vsd не отвечает')).toEqual({
      code: 'DaemonDown',
      message: 'vsd не отвечает',
      retryable: false,
      detail: null,
    });
    expect(asProblem('совсем не проблема').code).toBe('Internal');
  });
});

describe('mock-транспорт', () => {
  it('connect({mock:true}) отдаёт mock-режим без Tauri', async () => {
    const ipc = await connect({ mock: true });
    expect(ipc.mode).toBe('mock');
  });

  it('снимок валиден по контракту и содержит 110 сессий', async () => {
    const ipc = createMockIpc();
    const snapshot = await ipc.coreSnapshot();
    expect(validateWorkspaceSnapshot(snapshot)).toEqual([]);
    expect(isWorkspaceSnapshot(snapshot)).toBe(true);
    expect(snapshot.sessions).toHaveLength(110);
    expect(snapshot.projects).toHaveLength(4);
  });

  it('снимок не разделяется между вызовами (UI не портит фикстуру)', async () => {
    const ipc = createMockIpc();
    const first = await ipc.coreSnapshot();
    first.sessions[0]!.display_name = 'испорчено';
    const second = await ipc.coreSnapshot();
    expect(second.sessions[0]!.display_name).not.toBe('испорчено');
  });

  it('mock принимает внешний снимок (golden) и отвергает битый', async () => {
    const ipc = createMockIpc({ snapshot: goldenJson });
    const snapshot = await ipc.coreSnapshot();
    expect(snapshot.sessions).toHaveLength(2);
    expect(() => createMockIpc({ snapshot: { contract_version: 1 } })).toThrowError();
  });

  it('open_session переиспользует панель для той же сессии', async () => {
    const ipc = createMockIpc();
    const sessionId = 'ad589cf8-0000-4000-8000-000000000001';
    const first = await ipc.openSession({ Resume: { session_id: sessionId } });
    const second = await ipc.openSession({ Resume: { session_id: sessionId } });
    const other = await ipc.openSession({ Resume: { session_id: 'child-1' } });
    expect(second.pane).toEqual(first.pane);
    expect(second.session_id).toBe(sessionId);
    expect(paneKey(other.pane)).not.toBe(paneKey(first.pane));
  });

  it('поток панели: баннер с argv резюма из SP-3, затем локальное эхо', async () => {
    const ipc = createMockIpc();
    const sessionId = 'ad589cf8-0000-4000-8000-000000000001';
    const opened = await ipc.openSession({ Resume: { session_id: sessionId } });
    const chunks: PaneChunk[] = [];
    await ipc.terminalStream(
      opened.pane,
      (chunk) => chunks.push(chunk),
      () => {},
    );
    await settle();
    const banner = decoder.decode(chunks[0]!.bytes);
    expect(banner).toContain(`vibe --resume ${sessionId}`);
    expect(chunks[0]!.seq).not.toBeNull();

    await ipc.paneWrite(opened.pane, new TextEncoder().encode('ls\r'));
    await settle();
    expect(decoder.decode(chunks[chunks.length - 1]!.bytes)).toBe('ls\r\n');
    expect(ipc.debugState().writes).toBe(1);
  });

  it('pane_resize и pane_ack доходят до счётчиков, pane_snapshot отдаёт ANSI', async () => {
    const ipc = createMockIpc();
    const opened = await ipc.openSession({ Resume: { session_id: 's-1' } });
    await ipc.paneResize(opened.pane, 40, 120);
    await ipc.paneAck(opened.pane, 1024);
    expect(ipc.debugState()).toMatchObject({ resizes: 1, ackedBytes: 1024 });
    const snapshot = await ipc.paneSnapshot(opened.pane);
    expect(snapshot.rows).toBe(40);
    expect(snapshot.cols).toBe(120);
    expect(snapshot.truncated).toBe(false);
    expect(decoder.decode(decodeBase64(snapshot.ansi_b64))).toContain('mock-режим');
  });

  it('подписка отдаёт health и board, отписка прекращает доставку', async () => {
    const ipc = createMockIpc();
    const events: VsEvent['type'][] = [];
    const off = await ipc.subscribe((event) => events.push(event.type));
    await settle();
    expect(events).toEqual(['health', 'board']);
    off();
    await settle();
    expect(events).toEqual(['health', 'board']);
  });

  it('subagent_interrupt честно отвечает RpcUnavailable (FR-5 вырезан)', async () => {
    const ipc = createMockIpc();
    await expect(ipc.subagentInterrupt('child-1')).rejects.toMatchObject({ code: 'RpcUnavailable' });
  });

  it('capabilities: mock разрешает открытие, но не RPC', async () => {
    const ipc = createMockIpc();
    const capabilities = await ipc.capabilities();
    expect(capabilities.can_open_session).toBe(true);
    expect(capabilities.can_use_rpc).toBe(false);
    expect(capabilities.reason).toBeNull();
  });

  it('фикстура 110 сессий сама по себе валидна (гейт формы)', () => {
    expect(validateWorkspaceSnapshot(fixtureJson)).toEqual([]);
  });
});

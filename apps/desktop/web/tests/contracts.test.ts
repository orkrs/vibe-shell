/**
 * T24: контракт `contracts.ts` против golden-снимка и фикстуры 110 сессий.
 *
 * Тест ловит дрейф формы: goldens приходят из Rust, поэтому любое новое поле
 * или вариант enum'а в `vs-model` обязано появиться и здесь.
 */

import { describe, expect, it } from 'vitest';

import goldenJson from '../../../../crates/vs-model/tests/golden/workspace_snapshot.json';
import fixtureJson from './fixtures/snapshot-110.json';
import {
  CONTRACT_SHAPE,
  CONTRACT_VERSION,
  isProblem,
  isWorkspaceSnapshot,
  validateWorkspaceSnapshot,
} from '../src/contracts';

const golden: unknown = goldenJson;
const fixture: unknown = fixtureJson;

describe('contracts v1', () => {
  it('CONTRACT_VERSION == 1 и совпадает с golden', () => {
    expect(CONTRACT_VERSION).toBe(1);
    expect((goldenJson as { contract_version: number }).contract_version).toBe(CONTRACT_VERSION);
  });

  it('golden-снимок проходит валидатор без расхождений', () => {
    expect(validateWorkspaceSnapshot(golden)).toEqual([]);
    expect(isWorkspaceSnapshot(golden)).toBe(true);
  });

  it('фикстура 110 сессий проходит валидатор', () => {
    expect(validateWorkspaceSnapshot(fixture)).toEqual([]);
  });

  it('лишнее поле ловится с путём', () => {
    const broken = structuredClone(goldenJson) as Record<string, unknown>;
    const sessions = broken['sessions'] as Record<string, unknown>[];
    sessions[0]!['new_field'] = 1;
    const errors = validateWorkspaceSnapshot(broken);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toContain('sessions[0].new_field');
    expect(errors[0]).toContain('лишнее поле');
  });

  it('пропавшее поле ловится с путём', () => {
    const broken = structuredClone(goldenJson) as Record<string, unknown>;
    const projects = broken['projects'] as Record<string, unknown>[];
    delete projects[0]!['blocked_count'];
    const errors = validateWorkspaceSnapshot(broken);
    expect(errors.some((error) => error.includes('projects[0].blocked_count'))).toBe(true);
  });

  it('неизвестный вариант enum ловится', () => {
    const broken = structuredClone(goldenJson) as Record<string, unknown>;
    const sessions = broken['sessions'] as Record<string, unknown>[];
    const status = sessions[0]!['status'] as Record<string, unknown>;
    status['source'] = 'Telepathy';
    const errors = validateWorkspaceSnapshot(broken);
    expect(errors.some((error) => error.includes('status.source') && error.includes('Telepathy'))).toBe(true);
  });

  it('чужая версия контракта отвергается', () => {
    const broken = structuredClone(goldenJson) as Record<string, unknown>;
    broken['contract_version'] = 2;
    const errors = validateWorkspaceSnapshot(broken);
    expect(errors.some((error) => error.includes('contract_version'))).toBe(true);
  });

  it('все варианты SessionStatus описаны в CONTRACT_SHAPE', () => {
    const variants = CONTRACT_SHAPE.enums['SessionStatus'];
    expect(variants).toBeDefined();
    expect(Object.keys(variants ?? {})).toEqual([
      'Unknown',
      'Idle',
      'Running',
      'Blocked',
      'Failed',
      'Exited',
    ]);
    expect(CONTRACT_SHAPE.enums['SessionStatus']?.['Blocked']).toEqual({ kind: 'BlockKind' });
  });

  it('Problem из Rust принимается как ошибка границы', () => {
    const problem = { code: 'LeaseConflict', message: 'занята pid 42', retryable: false, detail: 'pid=42' };
    expect(isProblem(problem)).toBe(true);
    expect(isProblem({ code: 'LeaseConflict' })).toBe(false);
  });
});

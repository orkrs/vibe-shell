#!/usr/bin/env node
// T26: генератор фикстуры «110 сессий» для тестов web и `npm run dev:mock`.
//
// Форма объектов берётся из golden-файла T03 (ключи сверяются с ним), значения —
// синтетические и анонимизированные. Состав повторяет данные этой машины по
// порядку величин (факт §1): 110 сессий, 10 корней, 4 папки (`metadata.cwd`),
// 9 работающих сессий, один родитель с 48 вложениями.
//
// Детерминизм: id — из sha256("vibe-shell-fixture-v1:<seed>"), никакого времени
// и случайности. Повторный запуск даёт те же байты.
//
//   node scripts/gen-snapshot-fixture.mjs [--check]
//
// `--check` не пишет файл, а сравнивает его с тем, что было бы записано (гейт
// «фикстура не разъехалась»).

import { createHash } from 'node:crypto';
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB_ROOT = resolve(HERE, '..');
const REPO_ROOT = resolve(WEB_ROOT, '../../..');
const GOLDEN = resolve(REPO_ROOT, 'crates/vs-model/tests/golden/workspace_snapshot.json');
const OUT = resolve(WEB_ROOT, 'tests/fixtures/snapshot-110.json');

const GENERATED_AT_MS = 1767225600000;
const SEEDS = 'vibe-shell-fixture-v1';

/** @param {string} value @returns {string} 8 hex — «первые 8 символов» для display_name */
function hex8(value) {
  return createHash('sha256').update(`${SEEDS}:${value}`).digest('hex').slice(0, 8);
}

/** uuid-подобный детерминированный id корня. */
function rootId(index) {
  const digest = createHash('sha256').update(`${SEEDS}:root:${index}`).digest('hex');
  return `${digest.slice(0, 8)}-0000-4000-8000-${String(index).padStart(12, '0')}`;
}

/** `child-<24hex>` — форма id субагента из факта §1. */
function childId(index) {
  const digest = createHash('sha256').update(`${SEEDS}:child:${index}`).digest('hex');
  return `child-${digest.slice(0, 24)}`;
}

const PROJECTS = [
  { path: '/home/u/proj1', name: 'proj1', roots: 4, pinned: false },
  { path: '/home/u/proj2', name: 'proj2', roots: 3, pinned: true },
  { path: '/home/u/proj3', name: 'proj3', roots: 2, pinned: false },
  { path: '/tmp', name: 'tmp', roots: 1, pinned: false },
];

// Корни 1..10. Статусы: Running 1,3,5,7,8,10 (6), Blocked 2,9 (2), Failed 6 (1), Idle 4 (1).
const ROOT_PLAN = [
  { children: 48, status: 'running', pinned: true, tokens: { input: 1200, output: 340, total: 1540, cached_input: 1000 } },
  { children: 20, status: 'blocked', pinned: false, tokens: { input: 800, output: 120, total: 920, cached_input: null } },
  { children: 12, status: 'running', pinned: true, tokens: null },
  { children: 8, status: 'idle', pinned: false, tokens: { input: 40, output: 10, total: 50, cached_input: 0 } },
  { children: 6, status: 'running', pinned: false, tokens: { input: 2100, output: 640, total: 2740, cached_input: 1800 } },
  { children: 3, status: 'failed', pinned: false, tokens: null },
  { children: 2, status: 'running', pinned: false, tokens: { input: 15, output: 5, total: 20, cached_input: null } },
  { children: 1, status: 'running', pinned: false, tokens: { input: 9000, output: 1000, total: 10000, cached_input: 8000 } },
  { children: 0, status: 'blocked', pinned: false, tokens: null },
  { children: 0, status: 'running', pinned: false, tokens: { input: 300, output: 60, total: 360, cached_input: null } },
];

// Дети 1..100: Running 1,50,70 (3), Blocked 2 (1), Failed 3 (1), остальные Idle.
const CHILD_STATUS = new Map([
  [1, 'running'],
  [50, 'running'],
  [70, 'running'],
  [2, 'blocked'],
  [3, 'failed'],
]);

const ROOT_TITLES = [
  'Почини сборку',
  'Разбери падение теста',
  'Обнови зависимости',
  'Проверь миграции',
  'Добавь логирование',
  'Останови флаки',
  'Собери релиз',
  'Разметь узкие места',
  'Сверь схему конфига',
  'Проверь бэкапы',
];

const MODELS = ['mistral-large-2411', 'mistral-medium-2507', 'mistral-small-2411'];
const AGENTS = ['vibe', 'accept-edits'];
const CHILD_AGENTS = ['explorer', 'planner', 'reviewer'];

const PREVIEW_TAIL = 'второй строкой — в дереве не показывается';

/** @param {string} text */
function preview(text) {
  return `${text}\n${PREVIEW_TAIL}`;
}

/** @param {'running'|'blocked'|'failed'|'idle'} kind @param {number} atMs */
function observedStatus(kind, atMs) {
  switch (kind) {
    case 'running':
      return { status: { Running: { active_turn: `turn-${hex8(`turn:${atMs}`).slice(0, 6)}` } }, source: 'Osc7501', at_ms: atMs };
    case 'blocked':
      // Только живой источник (§4.1(1)): из файлов blocked не приходит никогда.
      return { status: { Blocked: { kind: 'Permission' } }, source: 'Osc7501', at_ms: atMs };
    case 'failed':
      return { status: { Failed: { message: 'прогон прерван: нет сети' } }, source: 'FileSummary', at_ms: atMs };
    default:
      return { status: 'Idle', source: 'FileSummary', at_ms: atMs };
  }
}

function meta(cwd, model, agent) {
  return {
    cwd,
    origin_cwd: null,
    active_model: model,
    agent_name: agent,
    approval_policy: model === null ? null : '',
    reasoning_effort: null,
  };
}

function buildSnapshot() {
  const projects = [];
  const sessions = [];
  const subagents = [];
  const tabs = [];
  const layouts = [];

  let rootIndex = 0;
  let childIndex = 0;
  let tabId = 0;

  for (const project of PROJECTS) {
    const rootsOfProject = [];
    for (let i = 0; i < project.roots; i += 1) {
      rootIndex += 1;
      const plan = ROOT_PLAN[rootIndex - 1];
      const id = rootId(rootIndex);
      const updatedAt = GENERATED_AT_MS - rootIndex * 60_000;
      const createdAt = updatedAt - 3_600_000;
      const childIds = [];

      for (let j = 0; j < plan.children; j += 1) {
        childIndex += 1;
        const cid = childId(childIndex);
        childIds.push(cid);
        const kind = CHILD_STATUS.get(childIndex) ?? 'idle';
        const childUpdatedAt = updatedAt - childIndex * 1_000;
        sessions.push({
          id: cid,
          project_id: project.path,
          identity: {
            kind: 'Subagent',
            session_id: cid,
            root_session_id: id,
            parent_session_id: id,
            depth: 1,
          },
          title: null,
          display_name: `сессия ${cid.slice(-8)}`,
          preview: preview(`субагент ${CHILD_AGENTS[childIndex % CHILD_AGENTS.length]}: читаю файлы`),
          status: observedStatus(kind, childUpdatedAt),
          tokens: null,
          context: null,
          meta: meta(project.path, null, CHILD_AGENTS[childIndex % CHILD_AGENTS.length]),
          pinned: false,
          archived: false,
          subagent_ids: [],
          created_at_ms: childUpdatedAt - 600_000,
          updated_at_ms: childUpdatedAt,
        });
        subagents.push({
          session_id: cid,
          parent_session_id: id,
          root_session_id: id,
          agent_name: CHILD_AGENTS[childIndex % CHILD_AGENTS.length],
          agent_type: 'subagent',
          state: kind === 'running' ? 'Running' : kind === 'blocked' ? 'Waiting' : kind === 'failed' ? 'Failed' : 'Closed',
          model: null,
          usage: null,
          cost_usd: null,
          steps: null,
          session_dir: `/home/u/.vibe/logs/session/unified/${cid}`,
          source: 'FilesOnly',
        });
      }

      rootsOfProject.push(id);
      sessions.unshift({
        id,
        project_id: project.path,
        identity: {
          kind: 'Root',
          session_id: id,
          root_session_id: id,
          parent_session_id: null,
          depth: 0,
        },
        title: null,
        display_name: ROOT_TITLES[rootIndex - 1],
        preview: preview(ROOT_TITLES[rootIndex - 1]),
        status: observedStatus(plan.status, updatedAt),
        tokens: plan.tokens,
        context: plan.tokens === null ? null : { ...plan.tokens, total: Math.round(plan.tokens.total / 4), cached_input: null },
        meta: meta(project.path, MODELS[rootIndex % MODELS.length], AGENTS[rootIndex % AGENTS.length]),
        pinned: plan.pinned,
        archived: false,
        subagent_ids: childIds,
        created_at_ms: createdAt,
        updated_at_ms: updatedAt,
      });

      // Табы: у каждого корня — терминал; у первого — ещё и вложения.
      const sessionTab = tabId;
      tabs.push({
        id: sessionTab,
        session_id: id,
        kind: 'Terminal',
        title: 'Терминал',
        closeable: false,
      });
      tabId += 1;
      layouts.push({
        session_id: id,
        root: { Leaf: { pane: { tab: sessionTab, leaf: 0 } } },
      });
      if (rootIndex === 1) {
        tabs.push({
          id: tabId,
          session_id: id,
          kind: 'Subagents',
          title: 'Вложения',
          closeable: true,
        });
        tabId += 1;
        layouts.pop();
        layouts.push({
          session_id: id,
          root: {
            Split: {
              dir: 'Horizontal',
              ratio: 0.5,
              first: { Leaf: { pane: { tab: sessionTab, leaf: 0 } } },
              second: { Leaf: { pane: { tab: sessionTab, leaf: 1 } } },
            },
          },
        });
      }
    }

    const roots = sessions.filter((s) => s.identity.kind === 'Root' && s.project_id === project.path);
    const tone = (s) => (typeof s.status.status === 'string' ? s.status.status.toLowerCase() : Object.keys(s.status.status)[0].toLowerCase());
    projects.push({
      id: project.path,
      path: project.path,
      name: project.name,
      pinned: project.pinned,
      session_ids: rootsOfProject,
      blocked_count: roots.filter((s) => tone(s) === 'blocked').length,
      running_count: roots.filter((s) => tone(s) === 'running').length,
    });
  }

  // Порядок как у STORE: корни по проектам, затем дети (дети в `sessions`, но не в проектах).
  const roots = sessions.filter((s) => s.identity.kind === 'Root');
  const children = sessions.filter((s) => s.identity.kind === 'Subagent');
  const orderedSessions = [...roots, ...children];

  return {
    contract_version: 1,
    generated_at_ms: GENERATED_AT_MS,
    projects,
    sessions: orderedSessions,
    subagents,
    tabs,
    layouts,
    health: {
      daemon: { Ready: { pid: 4242, panes: 2 } },
      rpc: { Ready: { server_version: '3.2.0' } },
      warnings: [],
    },
  };
}

/**
 * Сверяет наборы ключей с golden: фикстура не имеет права выдумать поле.
 *
 * Послабления (осознанные): `null` вместо объекта — легальное значение `Option`;
 * одно-ключевые объекты с разными тегами — это разные варианты тегированного
 * enum'а (`{"Leaf":…}` vs `{"Split":…}`), а не расхождение формы. Строгая
 * проверка формы — в `scripts/check-contracts.mjs` (по `contracts.ts`).
 */
function assertSameKeys(value, template, path, problems) {
  if (value === null || template === null || template === undefined) return;
  if (Array.isArray(template)) {
    if (!Array.isArray(value)) {
      problems.push(`${path}: ожидался массив`);
      return;
    }
    for (let i = 0; i < value.length; i += 1) assertSameKeys(value[i], template[0], `${path}[${i}]`, problems);
    return;
  }
  if (typeof template === 'object') {
    if (typeof value !== 'object' || Array.isArray(value)) return; // скалярный вариант enum'а (`"Idle"`)
    const want = Object.keys(template);
    const got = Object.keys(value);
    if (want.length === 1 && got.length === 1 && want[0] !== got[0]) return; // другой вариант enum'а
    if ([...want].sort().join(',') !== [...got].sort().join(',')) {
      problems.push(`${path}: ключи ${got.join(',')} != ${want.join(',')}`);
      return;
    }
    for (const key of want) assertSameKeys(value[key], template[key], `${path}.${key}`, problems);
  }
}

const golden = JSON.parse(readFileSync(GOLDEN, 'utf8'));
const snapshot = buildSnapshot();
const problems = [];
assertSameKeys(snapshot, golden, 'snapshot', problems);
if (problems.length > 0) {
  console.error('FAIL gen-snapshot-fixture: форма фикстуры разошлась с golden');
  for (const problem of problems.slice(0, 20)) console.error(`  - ${problem}`);
  process.exit(1);
}

const json = `${JSON.stringify(snapshot, null, 2)}\n`;
if (process.argv.includes('--check')) {
  let current = '';
  try {
    current = readFileSync(OUT, 'utf8');
  } catch {
    console.error(`FAIL gen-snapshot-fixture --check: нет ${OUT}; запустите npm run fixtures:gen`);
    process.exit(1);
  }
  if (current !== json) {
    console.error('FAIL gen-snapshot-fixture --check: фикстура разъехалась с генератором');
    process.exit(1);
  }
  console.log(`OK gen-snapshot-fixture --check: ${OUT} совпадает с генератором`);
  process.exit(0);
}

writeFileSync(OUT, json, 'utf8');
const rootsCount = snapshot.sessions.filter((s) => s.identity.kind === 'Root').length;
const childrenCount = snapshot.sessions.length - rootsCount;
console.log(
  `OK gen-snapshot-fixture: ${OUT} — ${snapshot.sessions.length} сессий ` +
    `(${rootsCount} корней, ${childrenCount} вложений), ${snapshot.projects.length} папок, ` +
    `${snapshot.subagents.length} записей вложений`,
);

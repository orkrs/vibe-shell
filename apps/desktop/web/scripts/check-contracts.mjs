#!/usr/bin/env node
// T24: гейт контракта «фронт ↔ Rust». Запускается в `npm run build`.
//
// Сверяет ЧЕТЫРЕ источника и падает при любом расхождении:
//   1. `src/contracts.ts` — TS-зеркало (интерфейсы и тегированные union'ы);
//   2. `CONTRACT_SHAPE` из того же файла — форма для рантайм-валидатора;
//   3. `crates/vs-model/src/*.rs` — исходники MODEL (все `Serialize`-типы);
//   4. `crates/vs-model/tests/golden/workspace_snapshot.json` — golden T03,
//      плюс фикстура web `tests/fixtures/snapshot-110.json` (T26).
//
// Проверки:
//   * `CONTRACT_VERSION` (TS) == const в Rust == `golden.contract_version`;
//   * golden и фикстура проходят рантайм-валидатор `contracts.ts` (0 расхождений);
//   * каждый `Serialize`-тип `vs-model` описан в TS и в `CONTRACT_SHAPE` с теми же
//     полями/вариантами (нет ни лишних, ни забытых);
//   * наборы полей/вариантов TS == Rust (имена `snake_case`/PascalCase совпадают).
//
// Запуск: `node scripts/check-contracts.mjs` (из каталога web) или
// `node apps/desktop/web/scripts/check-contracts.mjs` из корня репозитория.

import { readFileSync, readdirSync, unlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const WEB_ROOT = resolve(HERE, '..');
const REPO_ROOT = resolve(WEB_ROOT, '../../..');
const CONTRACTS_TS = join(WEB_ROOT, 'src/contracts.ts');
const MODEL_SRC = join(REPO_ROOT, 'crates/vs-model/src');
const GOLDEN = join(REPO_ROOT, 'crates/vs-model/tests/golden/workspace_snapshot.json');
const FIXTURE_110 = join(WEB_ROOT, 'tests/fixtures/snapshot-110.json');

const problems = [];
const lines = [];
const fail = (message) => problems.push(message);
const ok = (message) => lines.push(`OK   ${message}`);
const sameSet = (a, b) => a.length === b.length && [...a].sort().join(',') === [...b].sort().join(',');

let ts;
try {
  ts = (await import('typescript')).default;
} catch {
  console.error('FAIL check-contracts: нет пакета typescript (npm install в apps/desktop/web)');
  process.exit(2);
}

// ---- 1. TS-декларации из contracts.ts ------------------------------------

const contractsText = readFileSync(CONTRACTS_TS, 'utf8');
const sourceFile = ts.createSourceFile('contracts.ts', contractsText, ts.ScriptTarget.ES2022, true);

/** @type {Map<string, string[]>} */
const tsInterfaces = new Map();
/** @type {Map<string, Map<string, string[] | null>>} */
const tsEnums = new Map();

ts.forEachChild(sourceFile, (node) => {
  if (ts.isInterfaceDeclaration(node)) {
    tsInterfaces.set(
      node.name.text,
      node.members.map((member) => member.name.getText(sourceFile)),
    );
    return;
  }
  if (ts.isTypeAliasDeclaration(node) && ts.isUnionTypeNode(node.type)) {
    const variants = new Map();
    for (const typeNode of node.type.types) {
      if (ts.isLiteralTypeNode(typeNode) && ts.isStringLiteral(typeNode.literal)) {
        variants.set(typeNode.literal.text, null);
      } else if (ts.isTypeLiteralNode(typeNode) && typeNode.members.length === 1) {
        const member = typeNode.members[0];
        if (!ts.isPropertySignature(member)) continue;
        const name = member.name.getText(sourceFile);
        const payload =
          member.type !== undefined && ts.isTypeLiteralNode(member.type)
            ? member.type.members.map((inner) => inner.name.getText(sourceFile))
            : null;
        variants.set(name, payload);
      }
    }
    tsEnums.set(node.name.text, variants);
  }
});

// ---- 2. Рантайм-форма из transpiled contracts.ts -------------------------

const transpiled = ts.transpileModule(contractsText, {
  compilerOptions: { module: ts.ModuleKind.ESNext, target: ts.ScriptTarget.ES2022 },
}).outputText;
const tmpFile = join(tmpdir(), `vs-contracts-${process.pid}.mjs`);
writeFileSync(tmpFile, transpiled, 'utf8');
let runtime;
try {
  runtime = await import(pathToFileURL(tmpFile).href);
} finally {
  unlinkSync(tmpFile);
}
const shape = runtime.CONTRACT_SHAPE;
const contractVersion = runtime.CONTRACT_VERSION;
if (shape === undefined || contractVersion === undefined) {
  console.error('FAIL check-contracts: contracts.ts не экспортирует CONTRACT_SHAPE/CONTRACT_VERSION');
  process.exit(2);
}

// ---- 3. Rust-декларации из vs-model -------------------------------------

const count = (text, char) => text.split(char).length - 1;

/** @returns {{structs: Map, enums: Map, version: number|null}} */
function parseRust(files) {
  const structs = new Map();
  const enums = new Map();
  let version = null;

  for (const [name, text] of Object.entries(files)) {
    const linesRust = text.split('\n');
    for (let i = 0; i < linesRust.length; i += 1) {
      const line = linesRust[i];
      if (line.trim().startsWith('#[cfg(test)]')) break; // тесты не контракт
      const versionMatch = /^pub const CONTRACT_VERSION: u16 = (\d+);/.exec(line.trim());
      if (versionMatch) {
        version = Number(versionMatch[1]);
        continue;
      }
      const structMatch = /^pub struct (\w+)(\(| \{|;)/.exec(line);
      if (structMatch) {
        const structName = structMatch[1];
        const serialize = derivesSerialize(linesRust, i);
        const tuple = structMatch[2] === '(';
        if (tuple) {
          structs.set(structName, { tuple: true, serialize, fields: [] });
          continue;
        }
        const fields = [];
        let depth = 0;
        for (let j = i; j < linesRust.length; j += 1) {
          const inner = linesRust[j].trim();
          if (inner === '' || inner.startsWith('//') || inner.startsWith('#')) continue;
          if (depth === 1) {
            const fieldMatch = /^pub (\w+):/.exec(inner);
            if (fieldMatch) fields.push(fieldMatch[1]);
          }
          depth += count(inner, '{') - count(inner, '}');
          if (depth <= 0 && j > i) break;
        }
        structs.set(structName, { tuple: false, serialize, fields });
        continue;
      }
      const enumMatch = /^pub enum (\w+)/.exec(line);
      if (enumMatch) {
        const enumName = enumMatch[1];
        const variants = new Map();
        let depth = 0;
        let currentVariant = null;
        for (let j = i; j < linesRust.length; j += 1) {
          const inner = linesRust[j].trim();
          if (inner === '' || inner.startsWith('//') || inner.startsWith('#')) continue;
          if (depth === 1) {
            const variantMatch = /^([A-Z]\w*)\s*(.*)$/.exec(inner);
            if (variantMatch) {
              currentVariant = variantMatch[1];
              variants.set(currentVariant, variantMatch[2].startsWith('{') ? [] : null);
            }
          } else if (depth === 2 && currentVariant !== null) {
            const fieldMatch = /^(\w+):/.exec(inner);
            const payload = variants.get(currentVariant);
            if (fieldMatch && payload !== null) payload.push(fieldMatch[1]);
          }
          depth += count(inner, '{') - count(inner, '}');
          if (depth <= 0 && j > i) break;
        }
        enums.set(enumName, { serialize: derivesSerialize(linesRust, i), variants });
      }
    }
  }
  return { structs, enums, version };
}

function derivesSerialize(linesRust, index) {
  for (let i = index - 1; i >= 0 && i >= index - 6; i -= 1) {
    const line = linesRust[i].trim();
    if (line.startsWith('#[')) {
      if (line.includes('Serialize')) return true;
      continue;
    }
    if (line.startsWith('///') || line.startsWith('//!') || line === '') continue;
    break;
  }
  return false;
}

const rustFiles = {};
for (const file of readdirSync(MODEL_SRC)) {
  if (file.endsWith('.rs')) rustFiles[file] = readFileSync(join(MODEL_SRC, file), 'utf8');
}
const rust = parseRust(rustFiles);

// ---- 4. Проверки ---------------------------------------------------------

const golden = JSON.parse(readFileSync(GOLDEN, 'utf8'));

if (contractVersion !== 1) fail(`CONTRACT_VERSION в contracts.ts = ${contractVersion}, ожидалось 1`);
if (rust.version !== contractVersion) {
  fail(`CONTRACT_VERSION: Rust ${rust.version} != TS ${contractVersion}`);
}
if (golden.contract_version !== contractVersion) {
  fail(`golden.contract_version ${golden.contract_version} != CONTRACT_VERSION ${contractVersion}`);
}

const goldenErrors = runtime.validateWorkspaceSnapshot(golden);
if (goldenErrors.length > 0) {
  for (const error of goldenErrors.slice(0, 10)) fail(`golden: ${error}`);
} else {
  ok(`golden == contracts.ts (${golden.sessions.length} сессий, ${golden.projects.length} папок)`);
}

try {
  const fixture = JSON.parse(readFileSync(FIXTURE_110, 'utf8'));
  const fixtureErrors = runtime.validateWorkspaceSnapshot(fixture);
  if (fixtureErrors.length > 0) {
    for (const error of fixtureErrors.slice(0, 10)) fail(`snapshot-110: ${error}`);
  } else {
    ok(`snapshot-110 == contracts.ts (${fixture.sessions.length} сессий)`);
  }
} catch (error) {
  fail(`нет фикстуры ${FIXTURE_110}: ${error.message}`);
}

// 4a. структуры: TS-интерфейс == CONTRACT_SHAPE == Rust-структура
let structCount = 0;
for (const [name, fields] of Object.entries(shape.structs)) {
  structCount += 1;
  const tsFields = tsInterfaces.get(name);
  if (tsFields === undefined) {
    fail(`${name}: нет интерфейса в contracts.ts`);
    continue;
  }
  if (!sameSet(Object.keys(fields), tsFields)) {
    fail(
      `${name}: CONTRACT_SHAPE[${Object.keys(fields).join(',')}] != интерфейс[${tsFields.join(',')}]`,
    );
  }
  const rustStruct = rust.structs.get(name);
  if (rustStruct !== undefined && !rustStruct.tuple) {
    if (!sameSet(Object.keys(fields), rustStruct.fields)) {
      fail(`${name}: Rust[${rustStruct.fields.join(',')}] != TS[${Object.keys(fields).join(',')}]`);
    }
  }
}
ok(`структур сверено: ${structCount}`);

// 4b. enum'ы: TS-union == CONTRACT_SHAPE == Rust-enum (варианты и поля данных)
let enumCount = 0;
for (const [name, variants] of Object.entries(shape.enums)) {
  enumCount += 1;
  const tsVariants = tsEnums.get(name);
  if (tsVariants === undefined) {
    fail(`${name}: нет тегированного union'а в contracts.ts`);
    continue;
  }
  if (!sameSet(Object.keys(variants), [...tsVariants.keys()])) {
    fail(`${name}: CONTRACT_SHAPE[${Object.keys(variants).join(',')}] != TS[${[...tsVariants.keys()].join(',')}]`);
    continue;
  }
  for (const [variant, payload] of Object.entries(variants)) {
    const tsPayload = tsVariants.get(variant);
    const shapePayload = payload === null ? null : Object.keys(payload);
    if ((tsPayload ?? null) === null && shapePayload === null) continue;
    if (tsPayload === null || shapePayload === null || !sameSet(tsPayload, shapePayload)) {
      fail(
        `${name}::${variant}: данные CONTRACT_SHAPE[${shapePayload?.join(',') ?? '—'}] != TS[${tsPayload?.join(',') ?? '—'}]`,
      );
    }
  }
  const rustEnum = rust.enums.get(name);
  if (rustEnum !== undefined) {
    if (!sameSet(Object.keys(variants), [...rustEnum.variants.keys()])) {
      fail(`${name}: Rust[${[...rustEnum.variants.keys()].join(',')}] != TS[${Object.keys(variants).join(',')}]`);
      continue;
    }
    for (const [variant, payload] of Object.entries(variants)) {
      const rustPayload = rustEnum.variants.get(variant);
      const shapePayload = payload === null ? null : Object.keys(payload);
      if (rustPayload === null && shapePayload === null) continue;
      if (rustPayload === null || shapePayload === null || !sameSet(rustPayload, shapePayload)) {
        fail(
          `${name}::${variant}: Rust[${rustPayload?.join(',') ?? '—'}] != TS[${shapePayload?.join(',') ?? '—'}]`,
        );
      }
    }
  }
}
ok(`enum'ов сверено: ${enumCount}`);

// 4c. полнота: каждый Serialize-тип vs-model обязан быть в контракте
let mirrored = 0;
for (const [name, info] of rust.structs) {
  if (!info.serialize || info.tuple) continue;
  mirrored += 1;
  if (shape.structs[name] === undefined) fail(`${name}: Serialize-структура Rust отсутствует в CONTRACT_SHAPE`);
}
for (const [name, info] of rust.enums) {
  if (!info.serialize) continue;
  mirrored += 1;
  if (shape.enums[name] === undefined) fail(`${name}: Serialize-enum Rust отсутствует в CONTRACT_SHAPE`);
}
ok(`Serialize-типов vs-model покрыто: ${mirrored}`);

// 4d. псевдонимы: TS `SessionId = string` и Rust `pub type SessionId = String`
for (const [name, text] of Object.entries(rustFiles)) {
  const aliasMatch = /^pub type (\w+) = String;/m.exec(text);
  if (aliasMatch === null) continue;
  const aliasName = aliasMatch[1];
  const tsFields = tsInterfaces.get(aliasName);
  if (tsFields !== undefined) fail(`${name}: ${aliasName} объявлен и типом-строкой, и интерфейсом`);
}

// ---- вывод ---------------------------------------------------------------

for (const line of lines) console.log(line);
if (problems.length > 0) {
  console.error(`\nFAIL check-contracts: ${problems.length} расхождений`);
  for (const problem of problems) console.error(`  - ${problem}`);
  process.exit(1);
}
console.log(
  `\nOK check-contracts: contracts.ts v${contractVersion} сходится с vs-model и golden ` +
    `(${structCount} структур, ${enumCount} enum'ов, ${mirrored} Serialize-типов)`,
);

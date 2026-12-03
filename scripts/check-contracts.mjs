#!/usr/bin/env node
// Гейт контракта: единственный путь вызова из корня.
// Настоящая проверка живёт рядом с фронтом (apps/desktop/web/scripts/check-contracts.mjs),
// потому что читает contracts.ts, vs-model и golden-JSON одновременно.
import('../apps/desktop/web/scripts/check-contracts.mjs');

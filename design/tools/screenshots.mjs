/**
 * Снимки и проверки макета (design/prototype) одним проходом.
 *
 * Запуск (playwright живёт вне репозитория, поэтому NODE_PATH):
 *   NODE_PATH=/tmp/node_modules CHROME_PATH=$HOME/.cache/ms-playwright/chromium-1255/chrome-linux64/chrome \
 *     node design/tools/screenshots.mjs
 *
 * Что делает:
 *  1) рендерит каждый экран в 1440x900 (эталон) и 1280x800 (контроль) → design/screenshots/;
 *  2) снимает светлую тему главного экрана (main-light.png);
 *  3) печатает отчёт: ошибки страницы, внешние URL, инлайновые <style>, жирность >=600,
 *     переполнение по горизонтали, наличие навигации/поиска/групп.
 */

import { readdir, mkdir } from 'node:fs/promises';
import { fileURLToPath } from 'node:url';
import path from 'node:path';
// ESM не читает NODE_PATH: playwright берём по явному пути (вне репозитория).
const pw = await import(process.env.PLAYWRIGHT_MODULE || '/tmp/node_modules/playwright/index.js');
const { chromium } = pw.default ?? pw;

const here = path.dirname(fileURLToPath(import.meta.url));
const proto = path.resolve(here, '..', 'prototype');
const shots = path.resolve(here, '..', 'screenshots');

const PAGES = [
  'index', 'main', 'blocked', 'subagents', 'splits',
  'lease', 'daemon', 'resume', 'empty', 'palette', 'scheduled',
];

await mkdir(shots, { recursive: true });

const browser = await chromium.launch({
  executablePath: process.env.CHROME_PATH,
  args: ['--no-sandbox', '--disable-gpu-sandbox', '--force-color-profile=srgb'],
});

const report = [];

async function audit(page) {
  return page.evaluate(() => {
    const ext = [...document.querySelectorAll('[src],[href]')]
      .map((n) => n.getAttribute('src') || n.getAttribute('href'))
      .filter((v) => v && /^(https?:)?\/\//i.test(v) && !/w3\.org/.test(v));
    const inline = document.querySelectorAll('style').length;
    const bold = [...document.querySelectorAll('body *')].filter((n) => {
      const w = getComputedStyle(n).fontWeight;
      return Number(w) >= 600 && n.textContent.trim().length > 0 && !n.closest('svg');
    }).length;
    return {
      title: document.title,
      ext: ext.length,
      inline,
      bold,
      nav: document.querySelectorAll('.nav__item').length,
      searchIcon: document.querySelectorAll('[data-search-toggle]').length,
      groupheads: document.querySelectorAll('.tree__grouphead').length,
      schedRows: document.querySelectorAll('.sched__row').length,
      overflowX: document.documentElement.scrollWidth > window.innerWidth,
      theme: document.documentElement.classList.contains('dark') ? 'dark' : 'light',
    };
  });
}

for (const name of PAGES) {
  const file = path.join(proto, `${name}.html`);

  for (const [w, h, suffix] of [[1440, 900, ''], [1280, 800, '-1280']]) {
    const page = await browser.newPage({ viewport: { width: w, height: h }, deviceScaleFactor: 2 });
    const errors = [];
    page.on('pageerror', (e) => errors.push(String(e)));
    page.on('console', (m) => { if (m.type() === 'error') errors.push(m.text()); });
    await page.goto(`file://${file}`, { waitUntil: 'load' });
    await page.waitForTimeout(250);
    const info = await audit(page);
    await page.screenshot({ path: path.join(shots, `${name}${suffix}.png`) });
    report.push({ name, viewport: `${w}x${h}`, ...info, errors: errors.length });
    if (errors.length) report[report.length - 1].errText = errors;
    await page.close();
  }
}

// светлая тема главного экрана
{
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 }, deviceScaleFactor: 2 });
  await page.addInitScript(() => window.localStorage.setItem('vs-mock-theme', 'light'));
  await page.goto(`file://${path.join(proto, 'main.html')}`, { waitUntil: 'load' });
  await page.waitForTimeout(250);
  const info = await audit(page);
  await page.screenshot({ path: path.join(shots, 'main-light.png') });
  report.push({ name: 'main-light', viewport: '1440x900', ...info, errors: 0 });
  await page.close();
}

// Поиск: свёрнут → раскрыт (проверка Mod+F и сброса фокуса)
{
  const page = await browser.newPage({ viewport: { width: 1440, height: 900 } });
  await page.goto(`file://${path.join(proto, 'main.html')}`, { waitUntil: 'load' });
  const before = await page.evaluate(() => document.querySelector('.sidebar__search').hidden);
  await page.keyboard.press('Control+f');
  await page.waitForTimeout(120);
  const after = await page.evaluate(() => ({
    hidden: document.querySelector('.sidebar__search').hidden,
    focused: document.activeElement?.className,
    expanded: document.querySelector('[data-search-toggle]').getAttribute('aria-expanded'),
  }));
  await page.screenshot({ path: path.join(shots, 'main-search.png'), clip: { x: 0, y: 0, width: 300, height: 320 } });
  await page.keyboard.press('Escape');
  const closed = await page.evaluate(() => document.querySelector('.sidebar__search').hidden);
  console.log(JSON.stringify({ search: { hiddenBefore: before, after, hiddenAfterEscape: closed } }, null, 1));
  await page.close();
}

await browser.close();

const bad = report.filter((r) => r.errors || r.ext || r.inline || r.bold || r.overflowX);
console.log(JSON.stringify({ pages: report, problems: bad }, null, 1));
console.log(`\nснимков: ${(await readdir(shots)).length}`);

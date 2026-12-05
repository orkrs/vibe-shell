/**
 * Плашка цели и панель плана (шаг 5e MVP §5e, `shell/goalbar.ts`).
 *
 * Проверяется:
 *  * чистые функции: первая строка цели, бюджет «300k» (регулярка
 *    инжектируется), чекбоксы `plan.md` и прогресс (заголовки не в счёт),
 *    текст команды `/goal`;
 *  * DOM плашки: появление при смене mtime `goal.md`, кнопка отправляет
 *    `/goal …\n` в порт, [×] прячет до следующего изменения файла,
 *    [Изменить] — inline-редактор;
 *  * DOM панели плана: чекбоксы/прогресс с aria, пустой план.
 *
 * Зона (`createGoalZone`) с троттлингом не тестируется на скрытых часах —
 * её поведение покрыто косвенно: тесты плашки работают напрямую с
 * `offer()`, как это делает зона.
 */

import { beforeEach, describe, expect, it } from 'vitest';

import type { VsIpc, WorkspaceFiles } from '../src/ipc';
import {
  createGoalbar,
  createPlanPanel,
  formatBudget,
  goalCommandText,
  parseGoal,
  parsePlan,
  type GoalbarController,
  type PlanPanelController,
} from '../src/shell/goalbar';

// ---- чистые функции --------------------------------------------------------

describe('parseGoal', () => {
  it('первая непустая строка — цель; бюджет «300k» → 300 000', () => {
    const md = 'Сделать MVP-шаг 5e\nКритерий: тесты зелёные.\nБюджет: 300k токенов.\n';
    expect(parseGoal(md)).toEqual({ line: 'Сделать MVP-шаг 5e', budget: 300_000 });
  });

  it('пустые строки в начале не становятся целью', () => {
    expect(parseGoal('\n\n   Цель одна\nостальное — детали\n')).toEqual({
      line: 'Цель одна',
      budget: null,
    });
  });

  it('бюджет ищется во всём тексте, не только в строке цели', () => {
    expect(parseGoal('цель\nкритерий: готово\nбюджет 150К токенов').budget).toBe(150_000);
    expect(parseGoal('goal: ship it\nBudget: 2.5k').budget).toBe(2_500);
    // Просто число без k — не бюджет (в цели могут быть обычные числа).
    expect(parseGoal('поправить 3 модуля').budget).toBeNull();
  });

  it('регулярка бюджета инжектируется (свои форматы в тестах)', () => {
    const custom = /(\d+)\s*тыс/i;
    expect(parseGoal('цель\nбюджет 300 тыс', custom).budget).toBe(300_000);
  });

  it('пустой файл — пустая строка, без падения', () => {
    expect(parseGoal('')).toEqual({ line: '', budget: null });
    expect(parseGoal('\n \n')).toEqual({ line: '', budget: null });
  });
});

describe('parsePlan', () => {
  it('чекбоксы `- [ ]`/`- [x]`; заголовки-секции в прогресс не входят', () => {
    const plan = parsePlan(
      ['# План', '', '## Этап 1', '- [x] Разведка', '- [x] Rust-команда', '', '## Этап 2', '- [ ] Фронт', '- [ ] Тесты', '', 'Обычная строка без чекбокса'].join('\n'),
    );
    expect(plan.items.map((item) => item.text)).toEqual([
      'Разведка',
      'Rust-команда',
      'Фронт',
      'Тесты',
    ]);
    expect(plan.items.map((item) => item.done)).toEqual([true, true, false, false]);
    expect(plan.progress).toBe(0.5);
  });

  it('большой X и звёздочный маркер тоже чекбоксы; текст после галки сохраняется', () => {
    const plan = parsePlan('- [X] готово\n* [ ] второй');
    expect(plan.items).toEqual([
      { text: 'готово', done: true },
      { text: 'второй', done: false },
    ]);
    expect(plan.progress).toBe(0.5);
  });

  it('без этапов прогресс 0 (деления на ноль нет)', () => {
    expect(parsePlan('# Только заголовки\n\n- пункт без чекбокса')).toEqual({
      items: [],
      progress: 0,
    });
    expect(parsePlan('')).toEqual({ items: [], progress: 0 });
  });
});

describe('goalCommandText', () => {
  it('с бюджетом и без: /goal <текст> (бюджет — в тексте, флага у /goal нет)', () => {
    expect(goalCommandText('Сделать MVP', null)).toBe('/goal Сделать MVP');
    expect(goalCommandText('Сделать MVP', 300_000)).toBe(
      '/goal Сделать MVP (бюджет 300000 токенов)',
    );
    // Пробелы по краям не уезжают в PTY.
    expect(goalCommandText('  цель  ', null)).toBe('/goal цель');
  });

  it('formatBudget: 300000 → 300k', () => {
    expect(formatBudget(300_000)).toBe('300k');
    expect(formatBudget(2_500)).toBe('3k');
  });
});

// ---- DOM-плашка цели -------------------------------------------------------

function makeFiles(partial: Partial<WorkspaceFiles> = {}): WorkspaceFiles {
  return {
    goal_md: 'Сделать MVP-шаг 5e\nКритерий: тесты зелёные\nБюджет: 300k\n',
    plan_md: '# План\n- [x] Разведка\n- [ ] Фронт\n',
    goal_mtime_ms: 1_000,
    plan_mtime_ms: 1_000,
    ...partial,
  };
}

describe('createGoalbar (DOM)', () => {
  let sent: string[];
  let openedPlan: number;
  let goalbar: GoalbarController;

  beforeEach(() => {
    document.body.replaceChildren();
    sent = [];
    openedPlan = 0;
    goalbar = createGoalbar({
      onSend: (command) => sent.push(command),
      onOpenPlan: () => {
        openedPlan += 1;
      },
    });
    document.body.appendChild(goalbar.element);
  });

  it('появляется при новом mtime: текст цели и бюджет в подписи', () => {
    expect(goalbar.element.hidden).toBe(true);
    goalbar.offer('s1', makeFiles());
    expect(goalbar.element.hidden).toBe(false);
    expect(goalbar.element.textContent).toContain('Оркестратор предлагает цель:');
    expect(goalbar.element.textContent).toContain('Сделать MVP-шаг 5e');
    expect(goalbar.element.textContent).toContain('300k');
  });

  it('без goal.md и с пустой целью не показывается', () => {
    goalbar.offer('s1', makeFiles({ goal_md: null, goal_mtime_ms: 0 }));
    expect(goalbar.element.hidden).toBe(true);
    goalbar.offer('s1', makeFiles({ goal_md: '   \n' }));
    expect(goalbar.element.hidden).toBe(true);
  });

  it('«Запустить как /goal» отправляет команду с \\n и прячет плашку', () => {
    goalbar.offer('s1', makeFiles());
    (goalbar.element.querySelector('[data-testid="goal-run"]') as HTMLButtonElement).click();
    expect(sent).toEqual(['/goal Сделать MVP-шаг 5e (бюджет 300000 токенов)\n']);
    expect(goalbar.element.hidden).toBe(true);
    // Отправленный mtime больше не «новый»: повторная offer молчит.
    goalbar.offer('s1', makeFiles());
    expect(goalbar.element.hidden).toBe(true);
    expect(sent).toHaveLength(1);
  });

  it('× прячет до следующего изменения файла (mtime)', () => {
    goalbar.offer('s1', makeFiles());
    (goalbar.element.querySelector('[data-testid="goal-close"]') as HTMLButtonElement).click();
    expect(goalbar.element.hidden).toBe(true);
    // Тот же mtime — по-прежнему молчим.
    goalbar.offer('s1', makeFiles());
    expect(goalbar.element.hidden).toBe(true);
    // Файл переписан — предложение вернулось.
    goalbar.offer('s1', makeFiles({ goal_mtime_ms: 2_000, goal_md: 'Новая цель\nбюджет 100k\n' }));
    expect(goalbar.element.hidden).toBe(false);
    expect(goalbar.element.textContent).toContain('Новая цель');
  });

  it('подавление mtime — по сессии: другая сессия показывает свою цель', () => {
    goalbar.offer('s1', makeFiles());
    (goalbar.element.querySelector('[data-testid="goal-close"]') as HTMLButtonElement).click();
    goalbar.offer('s2', makeFiles());
    expect(goalbar.element.hidden).toBe(false);
  });

  it('[Изменить] — inline-редактор: отправляет отредактированный текст', () => {
    goalbar.offer('s1', makeFiles());
    const edit = goalbar.element.querySelector('[data-testid="goal-edit"]') as HTMLButtonElement;
    edit.click();
    const form = goalbar.element.querySelector('.goalbar__editor') as HTMLFormElement;
    expect(form.hidden).toBe(false);
    const input = form.querySelector('input') as HTMLInputElement;
    expect(input.value).toBe('Сделать MVP-шаг 5e');
    input.value = 'Отредактированная цель';
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(sent).toEqual(['/goal Отредактированная цель (бюджет 300000 токенов)\n']);
    expect(goalbar.element.hidden).toBe(true);
  });

  it('кнопка «План» открывает панель плана (делегирует обработчику)', () => {
    goalbar.offer('s1', makeFiles());
    (goalbar.element.querySelector('[data-testid="goal-plan"]') as HTMLButtonElement).click();
    expect(openedPlan).toBe(1);
  });

  it('clear прячет плашку, не запоминая mtime (блокировка UI)', () => {
    goalbar.offer('s1', makeFiles());
    goalbar.clear();
    expect(goalbar.element.hidden).toBe(true);
    // Блокировка кончилась — предложение вернулось на том же mtime.
    goalbar.offer('s1', makeFiles());
    expect(goalbar.element.hidden).toBe(false);
  });
});

// ---- DOM-панель плана ------------------------------------------------------

describe('createPlanPanel (DOM)', () => {
  let panel: PlanPanelController;
  let refreshes: number;

  beforeEach(() => {
    document.body.replaceChildren();
    refreshes = 0;
    panel = createPlanPanel({ onRefresh: () => {
      refreshes += 1;
    } });
    document.body.appendChild(panel.element);
  });

  it('открытие с планом: чекбоксы, role=list, роль пунктов', () => {
    panel.open(makeFiles());
    expect(panel.isOpen()).toBe(true);
    const list = panel.element.querySelector('[data-testid="plan-items"]') as HTMLElement;
    expect(list.getAttribute('role')).toBe('list');
    const items = [...list.querySelectorAll('.plan__item')];
    expect(items).toHaveLength(2);
    expect(items[0]?.classList.contains('plan__item--done')).toBe(true);
    expect(items[0]?.getAttribute('aria-label')).toContain('готово');
    expect(items[1]?.getAttribute('aria-label')).toContain('не готово');
    expect(items[1]?.textContent).toContain('Фронт');
  });

  it('прогресс: role=meter, значения и подпись «1/2 · 50%»', () => {
    panel.open(makeFiles());
    const meter = panel.element.querySelector('[data-testid="plan-progress"]') as HTMLElement;
    expect(meter.getAttribute('role')).toBe('meter');
    expect(meter.getAttribute('aria-valuenow')).toBe('50');
    expect(meter.getAttribute('aria-valuemin')).toBe('0');
    expect(meter.getAttribute('aria-valuemax')).toBe('100');
    expect(meter.getAttribute('aria-valuetext')).toContain('1 из 2');
    expect(meter.textContent).toContain('1/2 · 50%');
    const fill = meter.querySelector('.plan__progress-fill') as HTMLElement;
    expect(fill.style.width).toBe('50%');
  });

  it('обновление на новом снимке файлов, пока панель открыта', () => {
    panel.open(makeFiles());
    panel.update(makeFiles({ plan_md: '- [x] один\n' }));
    const items = [...panel.element.querySelectorAll('.plan__item')];
    expect(items).toHaveLength(1);
    // Закрытая панель не перерисовывается.
    panel.close();
    panel.update(makeFiles({ plan_md: '- [ ] другой\n' }));
    expect(panel.element.querySelectorAll('.plan__item')).toHaveLength(1);
  });

  it('toggle открывает/закрывает; без plan.md — честное пустое состояние', () => {
    expect(panel.isOpen()).toBe(false);
    panel.toggle(null);
    expect(panel.isOpen()).toBe(true);
    expect(panel.element.textContent).toContain('plan.md');
    panel.toggle(makeFiles());
    expect(panel.isOpen()).toBe(false);
  });

  it('кнопка «Обновить» зовёт обработчик; × закрывает панель', () => {
    panel.open(makeFiles());
    (panel.element.querySelector('[data-testid="plan-refresh"]') as HTMLButtonElement).click();
    expect(refreshes).toBe(1);
    (panel.element.querySelector('[data-testid="plan-close"]') as HTMLButtonElement).click();
    expect(panel.isOpen()).toBe(false);
  });
});

// ---- зона: троттлинг workspaceFiles ---------------------------------------

describe('createGoalZone (троттлинг и ошибки IPC)', () => {
  beforeEach(() => {
    document.body.replaceChildren();
  });

  /** Дренаж микрозадач: порт и fetch зоны — асинхронные цепочки. */
  async function settle(): Promise<void> {
    await Promise.resolve();
    await Promise.resolve();
    await Promise.resolve();
  }

  /** Фейковый порт: считает вызовы и отдаёт управляемые файлы. */
  function fakePort(files: WorkspaceFiles): { ipc: VsIpc; calls: string[] } {
    const calls: string[] = [];
    const ipc = {
      workspaceFiles: (sessionId: string): Promise<WorkspaceFiles> => {
        calls.push(sessionId);
        return Promise.resolve(files);
      },
    } as unknown as VsIpc;
    return { ipc, calls };
  }

  it('читает файлы не чаще раза в 30 с на сессию; смена сессии — сразу', async () => {
    let nowMs = 0;
    const { ipc, calls } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: () => {},
      isUiBlocked: () => false,
      now: () => nowMs,
    });
    document.body.appendChild(zone.goalbarElement);

    zone.refresh('s1');
    expect(calls).toEqual(['s1']);
    // Тот же тик/секунды внутри окна — IPC молчит.
    nowMs = 5_000;
    zone.refresh('s1');
    expect(calls).toEqual(['s1']);
    // Другая сессия — читается сразу.
    zone.refresh('s2');
    expect(calls).toEqual(['s1', 's2']);
    // Окно истекло — снова читается.
    nowMs = 31_000;
    zone.refresh('s1');
    expect(calls).toEqual(['s1', 's2', 's1']);
    zone.dispose();
  });

  it('блокировка UI прячет плашку, разблокировка — возвращает её', async () => {
    let nowMs = 0;
    let blocked = false;
    const { ipc } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: () => {},
      isUiBlocked: () => blocked,
      now: () => nowMs,
    });
    document.body.appendChild(zone.goalbarElement);

    zone.refresh('s1');
    await settle();
    expect(zone.goalbarElement.hidden).toBe(false);
    // Открылся свитчер — плашка молчит.
    blocked = true;
    nowMs = 45_000;
    zone.refresh('s1');
    await settle();
    expect(zone.goalbarElement.hidden).toBe(true);
    // Свитчер закрылся — предложение цели вернулось (без нового чтения).
    blocked = false;
    zone.refresh('s1');
    expect(zone.goalbarElement.hidden).toBe(false);
    zone.dispose();
  });

  it('NotFound (New-панель под синтетическим ключом) молча прячет плашку', async () => {
    const ipc = {
      workspaceFiles: (): Promise<WorkspaceFiles> =>
        Promise.reject({
          code: 'NotFound',
          message: 'сессии нет',
          retryable: true,
          detail: null,
        }),
    } as unknown as VsIpc;
    const { createGoalZone } = await import('../src/shell/goalbar');
    const problems: string[] = [];
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: () => {},
      isUiBlocked: () => false,
      onProblem: (problem) => problems.push(problem.code),
    });
    document.body.appendChild(zone.goalbarElement);
    zone.refresh('new:t7:0');
    await settle();
    expect(zone.goalbarElement.hidden).toBe(true);
    expect(problems).toEqual([]);
    zone.dispose();
  });

  it('togglePlan открывает панель и форсирует первое чтение', async () => {
    let nowMs = 0;
    const { ipc, calls } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: () => {},
      isUiBlocked: () => false,
      now: () => nowMs,
    });
    document.body.appendChild(zone.planElement);
    zone.refresh('s1');
    await settle();
    zone.togglePlan();
    expect(zone.planElement.hidden).toBe(false);
    expect(zone.planElement.textContent).toContain('Разведка');
    // Панель уже открыта с кэшем: повторное чтение не форсируется.
    zone.togglePlan();
    expect(zone.planElement.hidden).toBe(true);
    expect(calls).toEqual(['s1']);
    zone.dispose();
  });

  it('dispose убирает элементы из DOM', async () => {
    const { ipc } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: () => {},
      isUiBlocked: () => false,
    });
    document.body.append(zone.goalbarElement, zone.planElement);
    zone.dispose();
    expect(document.body.contains(zone.goalbarElement)).toBe(false);
    expect(document.body.contains(zone.planElement)).toBe(false);
  });

  it('кнопка «Запустить как /goal» в зоне отправляет команду через onGoalCommand', async () => {
    const { ipc } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const commands: string[] = [];
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: (command) => commands.push(command),
      isUiBlocked: () => false,
    });
    document.body.appendChild(zone.goalbarElement);
    zone.refresh('s1');
    await settle();
    expect(zone.goalbarElement.hidden).toBe(false);
    (zone.goalbarElement.querySelector('[data-testid="goal-run"]') as HTMLButtonElement).click();
    expect(commands).toEqual(['/goal Сделать MVP-шаг 5e (бюджет 300000 токенов)\n']);
    zone.dispose();
  });

  // «не показывать снова» советчика — в advisor.test.ts; здесь только цель.
  it('goalCommandText от зоны доходит до порта как есть (без модификаций)', async () => {
    const { ipc } = fakePort(makeFiles());
    const { createGoalZone } = await import('../src/shell/goalbar');
    const seen: string[] = [];
    const zone = createGoalZone({
      port: ipc,
      onGoalCommand: (command) => seen.push(command),
      isUiBlocked: () => false,
    });
    document.body.appendChild(zone.goalbarElement);
    zone.refresh('s1');
    await settle();
    const edit = zone.goalbarElement.querySelector('[data-testid="goal-edit"]') as HTMLButtonElement;
    edit.click();
    const form = zone.goalbarElement.querySelector('.goalbar__editor') as HTMLFormElement;
    const input = form.querySelector('input') as HTMLInputElement;
    input.value = 'Своя формулировка';
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(seen).toEqual(['/goal Своя формулировка (бюджет 300000 токенов)\n']);
    zone.dispose();
  });
});

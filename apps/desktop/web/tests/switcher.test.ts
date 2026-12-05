/**
 * План §2 «Хоткеи»: быстрый переключатель сессий (Mod+K).
 *
 * Проверяется чистая логика (список из снимка, фильтр, циклическая навигация)
 * и DOM-контроллер: нативный модальный диалог, aria-разметка listbox,
 * стрелки/Enter/Esc, клик по строке, живое обновление списка.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { WorkspaceSnapshot } from '../src/contracts';
import {
  cycleIndex,
  createSwitcher,
  filterSwitcherItems,
  toSwitcherItems,
  type SwitcherController,
  type SwitcherItem,
} from '../src/shell/switcher';
import fixtureJson from './fixtures/snapshot-110.json';

const fixture = fixtureJson as unknown as WorkspaceSnapshot;

beforeEach(() => {
  document.body.replaceChildren();
});

/** Два предмета и один «старый», чтобы проверить сортировку по свежести. */
function sample(): SwitcherItem[] {
  return [
    {
      sessionId: 'old',
      name: 'Старая сессия',
      preview: 'давно',
      project: 'proj1',
      time: '10:00',
      tone: 'idle',
      status: 'простой',
      open: false,
      updatedAtMs: 1_000,
    },
    {
      sessionId: 'fresh',
      name: 'Свежая сессия',
      preview: 'только что',
      project: 'proj2',
      time: '12:30',
      tone: 'running',
      status: 'работает',
      open: true,
      updatedAtMs: 9_000,
    },
    {
      sessionId: 'middle',
      name: 'Средняя сессия',
      preview: 'вчера',
      project: 'proj2',
      time: '11:00',
      tone: 'blocked',
      status: 'ждёт ответа',
      open: false,
      updatedAtMs: 5_000,
    },
  ];
}

describe('toSwitcherItems: список из снимка', () => {
  it('только корневые сессии (И2), свежие сверху', () => {
    const items = toSwitcherItems(fixture);
    expect(items).toHaveLength(10);
    expect(items.every((item) => !item.sessionId.startsWith('child-'))).toBe(true);
    const sorted = [...items].map((item) => item.updatedAtMs);
    expect(sorted).toEqual([...sorted].sort((a, b) => b - a));
  });

  it('папка — имя проекта, открытые панели помечены', () => {
    const openIds = new Set([fixture.projects[0]!.session_ids[0]!]);
    const items = toSwitcherItems(fixture, (id) => openIds.has(id));
    const openItem = items.find((item) => openIds.has(item.sessionId));
    const closedItem = items.find((item) => !openIds.has(item.sessionId));
    expect(openItem?.open).toBe(true);
    expect(closedItem?.open).toBe(false);
    expect(items.every((item) => item.project.length > 0)).toBe(true);
    expect(items.every((item) => /^\d{2}:\d{2}$/.test(item.time))).toBe(true);
  });

  it('статус — текстовая метка, не только тон-цвет (a11y)', () => {
    const items = toSwitcherItems(fixture);
    // statusLabel из tree.ts: каждая строка несёт произносимый статус.
    expect(items.every((item) => item.status.length > 0)).toBe(true);
    const running = items.find((item) => item.tone === 'running');
    expect(running?.status).toBe('работает');
    const idle = items.find((item) => item.tone === 'idle');
    expect(idle?.status).toBe('простой');
  });
});

describe('filterSwitcherItems: фильтр по имени/превью/папке', () => {
  it('пустая строка — весь список', () => {
    const items = sample();
    expect(filterSwitcherItems(items, '')).toHaveLength(3);
    expect(filterSwitcherItems(items, '   ')).toHaveLength(3);
  });

  it('ищет по имени, превью и папке, без учёта регистра', () => {
    expect(filterSwitcherItems(sample(), 'свеж')).toHaveLength(1);
    expect(filterSwitcherItems(sample(), 'ТОЛЬКО ЧТО')).toHaveLength(1);
    expect(filterSwitcherItems(sample(), 'proj2')).toHaveLength(2);
  });

  it('ничего не нашлось — пустой список', () => {
    expect(filterSwitcherItems(sample(), 'нет такого')).toHaveLength(0);
  });
});

/**
 * Тот же список, который отдаёт `toSwitcherItems`: свежие сверху.
 * `createSwitcher` не сортирует сам — порядок даёт снимок.
 */
function sortedSample(): SwitcherItem[] {
  return [...sample()].sort((a, b) => b.updatedAtMs - a.updatedAtMs);
}

describe('cycleIndex: навигация с заворотом', () => {
  it('идёт вперёд и заворачивается', () => {
    expect(cycleIndex(0, 3, 1)).toBe(1);
    expect(cycleIndex(2, 3, 1)).toBe(0);
  });

  it('идёт назад и заворачивается', () => {
    expect(cycleIndex(1, 3, -1)).toBe(0);
    expect(cycleIndex(0, 3, -1)).toBe(2);
  });

  it('нет активной (-1) — шаг от начала с заворотом; пустой список — -1', () => {
    expect(cycleIndex(-1, 3, 1)).toBe(1);
    expect(cycleIndex(-1, 3, -1)).toBe(2);
    expect(cycleIndex(0, 0, 1)).toBe(-1);
    expect(cycleIndex(-1, 1, 1)).toBe(0);
  });
});

describe('createSwitcher: DOM-контроллер', () => {
  function press(target: HTMLElement, key: string, init: KeyboardEventInit = {}): void {
    target.dispatchEvent(new KeyboardEvent('keydown', { key, bubbles: true, cancelable: true, ...init }));
  }

  function inputOf(controller: SwitcherController): HTMLInputElement {
    const input = controller.element.querySelector<HTMLInputElement>('.switcher__input');
    expect(input).not.toBeNull();
    return input!;
  }

  it('open(): модальный диалог открыт, фокус в поле, список нарисован', () => {
    const onPick = vi.fn();
    const controller = createSwitcher({ onPick });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());

    expect(controller.isOpen()).toBe(true);
    expect(controller.element.getAttribute('open')).not.toBeNull();
    // Нативный модал: имя диалога связано с заголовком (a11y).
    expect(controller.element.getAttribute('aria-labelledby')).toBe(
      controller.element.querySelector('.switcher__title')?.id,
    );
    expect(document.activeElement).toBe(inputOf(controller));
    const options = controller.element.querySelectorAll<HTMLElement>('.switcher__option');
    expect(options).toHaveLength(3);
    // Свежие сверху: первая строка — самая свежая сессия.
    expect(options[0]!.dataset['sessionId']).toBe('fresh');
    expect(options[0]!.getAttribute('aria-selected')).toBe('true');
    expect(controller.element.getAttribute('open')).not.toBeNull();
  });

  it('строки: статус произносится текстом, не только цветом точки (a11y)', () => {
    const controller = createSwitcher({ onPick: vi.fn() });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());

    // Точка статуса — role=img с текстовой подписью (приём tree.ts, D12):
    // тон-цвет сам по себе скринридеру недоступен.
    const options = controller.element.querySelectorAll<HTMLElement>('.switcher__option');
    for (const option of options) {
      const dot = option.querySelector<HTMLElement>('.dot');
      expect(dot?.getAttribute('role')).toBe('img');
      expect(dot?.getAttribute('aria-label')?.length ?? 0).toBeGreaterThan(0);
    }
    const fresh = [...options].find((option) => option.dataset['sessionId'] === 'fresh');
    expect(fresh?.querySelector<HTMLElement>('.dot')?.getAttribute('aria-label')).toBe('работает');
  });

  it('фильтр по вводу сужает список; выделение сбрасывается на первую', () => {
    const controller = createSwitcher({ onPick: vi.fn() });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    const input = inputOf(controller);
    input.value = 'proj2';
    input.dispatchEvent(new Event('input', { bubbles: true }));

    const options = controller.element.querySelectorAll<HTMLElement>('.switcher__option');
    expect(options).toHaveLength(2);
    expect(options[0]!.dataset['sessionId']).toBe('fresh');
    expect(controller.element.querySelector<HTMLElement>('.switcher__empty')!.hidden).toBe(true);
  });

  it('пустой результат: подсказка видима, Enter ничего не выбирает', () => {
    const onPick = vi.fn();
    const controller = createSwitcher({ onPick });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    const input = inputOf(controller);
    input.value = 'нет такого';
    input.dispatchEvent(new Event('input', { bubbles: true }));
    expect(controller.element.querySelector<HTMLElement>('.switcher__empty')!.hidden).toBe(false);
    press(input, 'Enter');
    expect(onPick).not.toHaveBeenCalled();
    expect(controller.isOpen()).toBe(true);
  });

  it('стрелки ходят с заворотом, Enter выбирает и закрывает', () => {
    const onPick = vi.fn();
    const controller = createSwitcher({ onPick });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    const input = inputOf(controller);

    press(input, 'ArrowDown');
    press(input, 'ArrowUp'); // вернулись к первой
    press(input, 'ArrowUp'); // заворот на последнюю
    const selected = controller.element.querySelector<HTMLElement>('.switcher__option--selected');
    expect(selected?.dataset['sessionId']).toBe('old');

    press(input, 'Enter');
    expect(onPick).toHaveBeenCalledWith('old');
    expect(controller.isOpen()).toBe(false);
  });

  it('Esc закрывает без выбора; aria-activedescendant указывает на строку', () => {
    const onPick = vi.fn();
    const onClose = vi.fn();
    const controller = createSwitcher({ onPick, onClose });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    const input = inputOf(controller);
    const listId = input.getAttribute('aria-controls')!;
    expect(controller.element.querySelector(`#${listId}`)).not.toBeNull();
    const activeId = input.getAttribute('aria-activedescendant');
    expect(controller.element.querySelector<HTMLElement>(`#${activeId}`)?.getAttribute('role')).toBe('option');

    press(input, 'Escape');
    expect(onPick).not.toHaveBeenCalled();
    expect(controller.isOpen()).toBe(false);
    expect(onClose).toHaveBeenCalledTimes(1);
    // Повторное закрытие — no-op, onClose не дублируется.
    controller.close();
    expect(onClose).toHaveBeenCalledTimes(1);
  });

  it('клик по строке выбирает её', () => {
    const onPick = vi.fn();
    const controller = createSwitcher({ onPick });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    const options = controller.element.querySelectorAll<HTMLElement>('.switcher__option');
    options[1]!.click();
    expect(onPick).toHaveBeenCalledWith('middle');
    expect(controller.isOpen()).toBe(false);
  });

  it('update() живьём меняет список, пока диалог открыт; закрыт — no-op', () => {
    const controller = createSwitcher({ onPick: vi.fn() });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    controller.update(sortedSample().slice(0, 1));
    expect(controller.element.querySelectorAll('.switcher__option')).toHaveLength(1);
    controller.close();
    controller.update(sample());
    expect(controller.element.querySelectorAll('.switcher__option')).toHaveLength(1);
  });

  it('destroy(): закрыт и убран из DOM', () => {
    const controller = createSwitcher({ onPick: vi.fn() });
    document.body.appendChild(controller.element);
    controller.open(sortedSample());
    controller.destroy();
    expect(controller.isOpen()).toBe(false);
    expect(controller.element.isConnected).toBe(false);
  });
});

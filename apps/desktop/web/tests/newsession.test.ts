/**
 * План §2 «Новая сессия»: чистая сборка `OpenMode::New` из полей диалога
 * (папка + профиль агента, `agent: null` — «по умолчанию»), недавние папки
 * из снимка и DOM-контроллер: нативный модал, Enter/submit, Esc, ошибка
 * запуска (Problem) текстом в диалоге без закрытия.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { Session, WorkspaceSnapshot } from '../src/contracts';
import type { ProfilesListing } from '../src/ipc';
import { createMockIpc, type MockIpc } from '../src/mock/ipc-mock';
import { startApp, type AppHandle } from '../src/shell/app';
import type { TerminalLike } from '../src/terminal';
import {
  AGENT_PROFILES,
  buildOpenModeNew,
  createNewSessionDialog,
  filterFolders,
  packAgentNames,
  profileOptions,
  recentFolders,
  type NewSessionController,
} from '../src/shell/newsession';
import fixtureJson from './fixtures/snapshot-110.json';

const fixture = fixtureJson as unknown as WorkspaceSnapshot;

beforeEach(() => {
  document.body.replaceChildren();
});

describe('buildOpenModeNew: сборка OpenMode из полей диалога', () => {
  it('обычная папка без профиля → agent: null (argv пуст, SP-3)', () => {
    expect(buildOpenModeNew('/home/u/proj', '')).toEqual({
      New: { cwd: '/home/u/proj', agent: null },
    });
  });

  it('с профилем → agent строкой (argv = ["--agent", name])', () => {
    expect(buildOpenModeNew('/home/u/proj', 'orchestrator')).toEqual({
      New: { cwd: '/home/u/proj', agent: 'orchestrator' },
    });
  });

  it('тримит ввод: пробелы вокруг папки и профиля', () => {
    expect(buildOpenModeNew('  /home/u/proj  ', '  scout  ')).toEqual({
      New: { cwd: '/home/u/proj', agent: 'scout' },
    });
    // профиль из одних пробелов = «по умолчанию»
    expect(buildOpenModeNew('/home/u/proj', '   ')).toEqual({
      New: { cwd: '/home/u/proj', agent: null },
    });
  });

  it('пустая папка — невалидный черновик (null)', () => {
    expect(buildOpenModeNew('', 'scout')).toBeNull();
    expect(buildOpenModeNew('   ', '')).toBeNull();
  });

  it('AGENT_PROFILES — дефолтная тройка экономии (fallback живого списка)', () => {
    expect(AGENT_PROFILES).toEqual(['orchestrator', 'scout', 'coder']);
  });
});

describe('profileOptions: чистка списка профилей для селекта', () => {
  it('валидный список проходит: трим, пустые и дубликаты отброшены', () => {
    expect(profileOptions(['reviewer', 'coder'])).toEqual(['reviewer', 'coder']);
    expect(profileOptions(['  scout  ', 'scout', '', '   '])).toEqual(['scout']);
  });

  it('пустой/мусорный/отсутствующий список → fallback на дефолтные три', () => {
    // Сюда же попадает ошибка IPC в app.ts: диалог не блокируется.
    expect(profileOptions()).toEqual([...AGENT_PROFILES]);
    expect(profileOptions([])).toEqual([...AGENT_PROFILES]);
    expect(profileOptions(['  ', ''])).toEqual([...AGENT_PROFILES]);
  });
});

describe('packAgentNames: имена агентов из паков (files/agents)', () => {
  const listing: ProfilesListing = {
    packs: [
      {
        name: 'default',
        about: 'тестовый пак',
        agents: [
          { name: 'orchestrator', display_name: 'Оркестратор', description: '' },
          { name: 'scout', display_name: 'Скаут', description: '' },
        ],
        prompts: [],
        snippet: '',
      },
      {
        name: 'extra',
        about: 'второй пак',
        agents: [
          { name: 'scout', display_name: 'дубль из другого пака', description: '' },
          { name: 'reviewer', display_name: 'Ревьюер', description: '' },
          { name: '   ', display_name: 'мусорное имя', description: '' },
        ],
        prompts: [],
        snippet: '',
      },
    ],
    backups: [],
  };

  it('имена в порядке листинга, дубликаты между паками и пустые отброшены', () => {
    expect(packAgentNames(listing)).toEqual(['orchestrator', 'scout', 'reviewer']);
  });

  it('паки без агентов → пустой список (в app.ts уйдёт в fallback)', () => {
    expect(packAgentNames({ packs: [], backups: [] })).toEqual([]);
  });
});

describe('recentFolders: недавние папки из снимка', () => {
  it('уникальные paths проектов в порядке снимка', () => {
    const folders = recentFolders(fixture);
    expect(folders.length).toBeGreaterThan(0);
    expect(new Set(folders).size).toBe(folders.length);
    expect(folders.every((folder) => folder.trim().length > 0)).toBe(true);
  });

  it('пустые и повторяющиеся пути не попадают в datalist', () => {
    const snapshot = {
      ...fixture,
      projects: [
        { ...fixture.projects[0]!, path: '  ' },
        { ...fixture.projects[0]!, path: '/home/u/dup' },
        { ...fixture.projects[1]!, path: '/home/u/dup' },
        { ...fixture.projects[1]!, path: '/home/u/other' },
      ],
    } as WorkspaceSnapshot;
    expect(recentFolders(snapshot)).toEqual(['/home/u/dup', '/home/u/other']);
  });
});

describe('filterFolders: подсказки по подстроке', () => {
  const folders = ['/home/u/vibe-shell', '/home/u/other', '/tmp/scratch'];

  it('пустой фильтр — весь список (копия, не ссылка)', () => {
    expect(filterFolders(folders, '')).toEqual(folders);
    expect(filterFolders(folders, '  ')).toEqual(folders);
    const copy = filterFolders(folders, '');
    copy.push('/x');
    expect(folders).toHaveLength(3);
  });

  it('подстрока без учёта регистра, порядок сохраняется', () => {
    expect(filterFolders(folders, 'VIBE')).toEqual(['/home/u/vibe-shell']);
    expect(filterFolders(folders, 'home')).toEqual(['/home/u/vibe-shell', '/home/u/other']);
    expect(filterFolders(folders, 'нет-такой')).toEqual([]);
  });
});

describe('createNewSessionDialog: DOM-контроллер', () => {
  function mount(
    onStart: (cwd: string, agent: string | null) => void = vi.fn<(cwd: string, agent: string | null) => void>(),
    profiles?: readonly string[],
  ): NewSessionController {
    const dialog = createNewSessionDialog({ onStart }, profiles);
    document.body.append(dialog.element);
    return dialog;
  }

  function field(controller: NewSessionController, selector: string): HTMLElement {
    const node = controller.element.querySelector<HTMLElement>(selector);
    expect(node, selector).not.toBeNull();
    return node!;
  }

  it('open(): нативный модал, datalist из недавних папок, фокус на папке', () => {
    const controller = mount();
    controller.open(['/home/u/proj1', '/home/u/proj2']);
    expect(controller.isOpen()).toBe(true);
    expect(controller.element.open).toBe(true);
    const datalist = field(controller, 'datalist');
    expect([...datalist.querySelectorAll('option')].map((option) => option.value)).toEqual([
      '/home/u/proj1',
      '/home/u/proj2',
    ]);
    expect(document.activeElement).toBe(field(controller, 'input[name="cwd"]'));
  });

  it('select профиля: «по умолчанию» + AGENT_PROFILES', () => {
    const controller = mount();
    controller.open([]);
    const select = field(controller, 'select[name="agent"]') as HTMLSelectElement;
    expect([...select.options].map((option) => option.value)).toEqual(['', ...AGENT_PROFILES]);
    expect([...select.options].map((option) => option.textContent)).toContain('по умолчанию');
  });

  it('живой список параметром: «по умолчанию» + профили из пака', () => {
    const controller = mount(undefined, ['reviewer', 'coder']);
    controller.open([]);
    const select = field(controller, 'select[name="agent"]') as HTMLSelectElement;
    expect([...select.options].map((option) => option.value)).toEqual(['', 'reviewer', 'coder']);
    // «по умолчанию» — всегда первый пункт (agent: null, SP-3).
    expect(select.options[0]!.textContent).toBe('по умолчанию');
    expect(select.value).toBe('');
  });

  it('пустой/мусорный параметр → fallback на дефолтную тройку', () => {
    const controller = mount(undefined, ['  ', '']);
    controller.open([]);
    const select = field(controller, 'select[name="agent"]') as HTMLSelectElement;
    expect([...select.options].map((option) => option.value)).toEqual(['', ...AGENT_PROFILES]);
  });

  it('Enter без папки — локальная ошибка «укажите папку», onStart не звался', () => {
    const onStart = vi.fn();
    const controller = mount(onStart);
    controller.open([]);
    const input = field(controller, 'input[name="cwd"]') as HTMLInputElement;
    const form = controller.element.querySelector('form')!;
    input.value = '   ';
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(onStart).not.toHaveBeenCalled();
    expect(controller.isOpen()).toBe(true);
    const error = field(controller, '[data-testid="newsession-error"]');
    expect(error.hidden).toBe(false);
    expect(error.textContent).toContain('укажите папку');
    expect(input.getAttribute('aria-invalid')).toBe('true');
  });

  it('Enter с папкой и профилем → onStart(cwd, agent); с «по умолчанию» → null', () => {
    const onStart = vi.fn();
    const controller = mount(onStart);
    controller.open(['/home/u/proj1']);
    const input = field(controller, 'input[name="cwd"]') as HTMLInputElement;
    const select = field(controller, 'select[name="agent"]') as HTMLSelectElement;
    const form = controller.element.querySelector('form')!;

    input.value = '/home/u/proj1';
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(onStart).toHaveBeenCalledWith('/home/u/proj1', null);

    select.value = 'scout';
    form.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    expect(onStart).toHaveBeenLastCalledWith('/home/u/proj1', 'scout');
    // валидный submit очищает ошибку предыдущей попытки
    expect(field(controller, '[data-testid="newsession-error"]').hidden).toBe(true);
  });

  it('showError(): Problem из openSession — текст в диалоге, он не закрывается', () => {
    const controller = mount();
    controller.open([]);
    controller.showError({
      code: 'SpawnFailed',
      message: 'vibe binary path is empty',
      retryable: false,
      detail: 'no-bin',
    });
    const error = field(controller, '[data-testid="newsession-error"]');
    expect(controller.isOpen()).toBe(true);
    expect(error.textContent).toContain('SpawnFailed');
    expect(error.textContent).toContain('vibe binary path is empty');
  });

  it('Esc закрывает диалог (детерминированно и для happy-dom)', () => {
    const controller = mount();
    controller.open([]);
    controller.element.dispatchEvent(
      new KeyboardEvent('keydown', { key: 'Escape', bubbles: true, cancelable: true }),
    );
    expect(controller.isOpen()).toBe(false);
  });

  it('close() и повторный open() сбрасывают поля и ошибку', () => {
    const controller = mount();
    controller.open([]);
    controller.showError({ code: 'NotFound', message: 'нет', retryable: false, detail: null });
    controller.close();
    expect(controller.isOpen()).toBe(false);
    controller.open(['/a']);
    const input = field(controller, 'input[name="cwd"]') as HTMLInputElement;
    const select = field(controller, 'select[name="agent"]') as HTMLSelectElement;
    expect(input.value).toBe('');
    expect(select.value).toBe('');
    expect(field(controller, '[data-testid="newsession-error"]').hidden).toBe(true);
  });

  it('destroy() снимает диалог с документа', () => {
    const controller = mount();
    controller.open([]);
    controller.destroy();
    expect(controller.element.isConnected).toBe(false);
  });
});

/** Smoke Ctrl+T на уровне каркаса (mock-бэкенд + фейковый терминал, как app.hotkeys). */
describe('Ctrl+T в каркасе: диалог → новая панель', () => {
  const decoder = new TextDecoder();

  class FakeTerminal implements TerminalLike {
    readonly written: string[] = [];
    readonly modes = { bracketedPasteMode: false };
    cols = 80;
    rows = 24;
    focusCount = 0;
    disposed = false;
    fits = 0;

    write(data: string | Uint8Array): void {
      this.written.push(typeof data === 'string' ? data : decoder.decode(data));
    }

    focus(): void {
      this.focusCount += 1;
    }

    dispose(): void {
      this.disposed = true;
    }

    onData(listener: (data: string) => void): { dispose(): void } {
      void listener;
      return { dispose: () => undefined };
    }

    resize(cols: number, rows: number): void {
      this.cols = cols;
      this.rows = rows;
    }
  }

  interface Mounted {
    app: AppHandle;
    ipc: MockIpc;
    root: HTMLElement;
    terminals: FakeTerminal[];
  }

  async function boot(): Promise<Mounted> {
    document.body.replaceChildren();
    const root = document.createElement('div');
    root.id = 'app';
    document.body.appendChild(root);
    const ipc = createMockIpc();
    const terminals: FakeTerminal[] = [];
    const app = await startApp(root, ipc, {
      createTerminal: (_host) => {
        const terminal = new FakeTerminal();
        terminals.push(terminal);
        return {
          terminal,
          fit: () => {
            terminal.fits += 1;
            terminal.resize(120, 40);
            return { rows: 40, cols: 120 };
          },
          size: () => ({ rows: 40, cols: 120 }),
          dispose: () => terminal.dispose(),
        };
      },
    });
    return { app, ipc, root, terminals };
  }

  async function flush(times = 12): Promise<void> {
    for (let index = 0; index < times; index += 1) await Promise.resolve();
  }

  function press(init: KeyboardEventInit): void {
    window.dispatchEvent(new KeyboardEvent('keydown', { cancelable: true, bubbles: true, ...init }));
  }

  it('Ctrl+T открывает диалог; Enter с папкой и профилем монтирует панель New', async () => {
    const mounted = await boot();
    await flush();
    const before = mounted.root.querySelectorAll('.pane').length;

    press({ key: 't', ctrlKey: true });
    const dialog = mounted.root.querySelector<HTMLDialogElement>('[data-testid="newsession"]');
    expect(dialog?.open).toBe(true);
    // datalist подсказывает недавние папки снимка
    const options = [...(dialog?.querySelectorAll<HTMLOptionElement>('datalist option') ?? [])].map(
      (option) => option.value,
    );
    expect(options).toEqual(recentFolders(fixture));

    const input = dialog!.querySelector<HTMLInputElement>('input[name="cwd"]')!;
    const select = dialog!.querySelector<HTMLSelectElement>('select[name="agent"]')!;
    // Живой список из mock-пака (ipc.profilesPack → files/agents): «по
    // умолчанию» + три профиля экономии, захардкоженной тройки больше нет.
    expect([...select.options].map((option) => option.value)).toEqual([
      '',
      'orchestrator',
      'scout',
      'coder',
    ]);
    input.value = options[0] ?? '/home/u/proj';
    select.value = 'orchestrator';
    dialog!.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await flush();

    // Диалог закрыт, панель смонтирована, mock запустил «vibe --agent orchestrator».
    expect(dialog?.open).toBe(false);
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(before + 1);
    const lastTerminal = mounted.terminals[mounted.terminals.length - 1]!;
    const screen = lastTerminal.written.join('');
    expect(screen).toContain('vibe --agent orchestrator');
    expect(mounted.ipc.debugState().panes).toBe(before + 1);
    mounted.app.dispose();
  });

  it('ошибка остаётся в диалоге: пустая папка — панель не монтируется, повтор проходит', async () => {
    const mounted = await boot();
    await flush();
    press({ key: 't', ctrlKey: true });
    const dialog = mounted.root.querySelector<HTMLDialogElement>('[data-testid="newsession"]')!;
    const input = dialog.querySelector<HTMLInputElement>('input[name="cwd"]')!;
    input.value = '   ';
    dialog.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await flush();

    expect(dialog.open).toBe(true);
    const error = dialog.querySelector<HTMLElement>('[data-testid="newsession-error"]')!;
    expect(error.hidden).toBe(false);
    // повторная попытка с папкой проходит
    input.value = '/home/u/proj';
    dialog.querySelector('form')!.dispatchEvent(new Event('submit', { bubbles: true, cancelable: true }));
    await flush();
    expect(dialog.open).toBe(false);
    mounted.app.dispose();
  });

  it('пока диалог открыт, глобальные хоткеи молчат (Ctrl+W не закрывает панель)', async () => {
    const mounted = await boot();
    await flush();
    const session = mounted.app.tree.model[0]!.sessions[0] as Session | undefined;
    if (session !== undefined) {
      mounted.app.tree.expand(mounted.app.tree.model[0]!.project.id);
      mounted.app.tree.rowFor(session.id)!.click();
      await flush();
    }
    const panesBefore = mounted.root.querySelectorAll('.pane').length;
    expect(panesBefore).toBeGreaterThan(0);

    press({ key: 't', ctrlKey: true });
    press({ key: 'w', ctrlKey: true });
    expect(mounted.root.querySelectorAll('.pane')).toHaveLength(panesBefore);
    mounted.app.dispose();
  });
});

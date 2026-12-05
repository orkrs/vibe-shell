/**
 * Экран Profiles (шаг 4 плана MVP §4, `shell/profiles.ts`).
 *
 * Проверяется:
 *  * чистые функции: разбор превью в маркеры `+`/`~`/`=` (статус виден и без
 *    цвета — a11y), классы строк, плюрализация, пункты select бэкапов;
 *  * контроллер DOM на фейковом порте: карточка пака (агенты/сниппет),
 *    рендер превью, Install/Uninstall со статусом и ошибкой, пустой список
 *    паков (нет каталога packs/), повторный вызов close без побочных эффектов.
 */

import { beforeEach, describe, expect, it, vi } from 'vitest';

import type { Problem } from '../src/contracts';
import type { PackBackup, ProfilesListing } from '../src/ipc';
import type { ProfilesPort } from '../src/shell/profiles';
import {
  createProfilesScreen,
  fileCount,
  formatBackupTime,
  parsePreview,
  previewLineClass,
  toBackupOptions,
  type ProfilesController,
} from '../src/shell/profiles';

// ---- чистые функции --------------------------------------------------------

describe('parsePreview', () => {
  it('разбирает маркеры NEW/MODIFIED/UNCHANGED и оставляет маркер в тексте', () => {
    const lines = parsePreview(
      [
        'Пак demo — что изменится в ~/.vibe:',
        '  [+] NEW       agents/scout.toml',
        '  [~] MODIFIED  agents/orchestrator.toml',
        '  [=] UNCHANGED prompts/scout.md',
        '  Внимание: комментарии теряются.',
      ].join('\n'),
    );
    expect(lines.map((line) => line.marker)).toEqual([null, '+', '~', '=', null]);
    // Маркер остаётся в тексте: строка читается и без цвета (a11y).
    expect(lines[1]!.text).toContain('[+] NEW');
    expect(lines[3]!.text).toContain('[=] UNCHANGED');
  });

  it('пустой текст — одна пустая строка без маркера (рендер безопасен)', () => {
    expect(parsePreview('')).toEqual([{ marker: null, text: '' }]);
  });
});

describe('previewLineClass', () => {
  it('каждому маркеру — свой класс, без маркера — plain', () => {
    expect(previewLineClass('+')).toBe('profiles__line--new');
    expect(previewLineClass('~')).toBe('profiles__line--modified');
    expect(previewLineClass('=')).toBe('profiles__line--unchanged');
    expect(previewLineClass(null)).toBe('profiles__line--plain');
  });
});

describe('fileCount', () => {
  it('русская плюрализация: файл/файла/файлов', () => {
    expect(fileCount(1)).toBe('1 файл');
    expect(fileCount(2)).toBe('2 файла');
    expect(fileCount(5)).toBe('5 файлов');
    expect(fileCount(11)).toBe('11 файлов');
    expect(fileCount(21)).toBe('21 файл');
  });
});

describe('toBackupOptions', () => {
  it('пункты select: value = ts, label = время · пак · число файлов', () => {
    const backups: PackBackup[] = [
      { ts: 'b', pack: 'default', created_at_ms: 1_796_472_000_123, files: ['config.toml'] },
      { ts: 'a', pack: 'demo', created_at_ms: 1_796_472_001_000, files: ['x', 'y', 'z'] },
    ];
    const options = toBackupOptions(backups);
    expect(options.map((option) => option.value)).toEqual(['b', 'a']);
    expect(options[0]!.label).toContain('default');
    expect(options[0]!.label).toContain('1 файл');
    expect(options[1]!.label).toContain('3 файла');
  });

  it('пустой список — пустой список пунктов', () => {
    expect(toBackupOptions([])).toEqual([]);
  });

  it('некорректное время не ломает label (правило §3: поля нет — честное «—»)', () => {
    expect(formatBackupTime(0)).toBe('—');
    expect(formatBackupTime(Number.NaN)).toBe('—');
  });
});

// ---- контроллер DOM на фейковом порте --------------------------------------

/** Порт с памятью: тот же контракт, что у Rust-команд (§4.9). */
function fakePort(overrides: Partial<ProfilesPort> = {}): ProfilesPort & {
  installed: string[];
  uninstalled: string[];
} {
  const state = { installed: [] as string[], uninstalled: [] as string[] };
  let backups: PackBackup[] = [];
  const port: ProfilesPort & { installed: string[]; uninstalled: string[] } = {
    installed: state.installed,
    uninstalled: state.uninstalled,
    profilesPack: () =>
      Promise.resolve<ProfilesListing>({
        packs: [
          {
            name: 'default',
            about: 'Профили экономии.',
            agents: [
              {
                name: 'scout',
                display_name: 'Скаут (экономия)',
                description: 'Только чтение, дешёвая модель.',
              },
            ],
            prompts: [{ id: 'orchestrator' }],
            snippet: 'disabled_tools = ["powershell"]\n',
          },
        ],
        backups,
      }),
    profilesPreview: (pack) =>
      Promise.resolve(
        [
          `Пак ${pack} — что изменится:`,
          '  [+] NEW       agents/scout.toml',
          '  [~] MODIFIED  config.toml: merge',
        ].join('\n'),
      ),
    profilesInstall: (pack) => {
      state.installed.push(pack);
      backups = [
        { ts: '20261205T120000Z-123', pack, created_at_ms: 1, files: ['config.toml'] },
        ...backups,
      ];
      return Promise.resolve('20261205T120000Z-123');
    },
    profilesUninstall: (ts) => {
      if (!backups.some((backup) => backup.ts === ts)) {
        return Promise.reject({
          code: 'NotFound',
          message: `бэкап ${ts} не найден`,
          retryable: false,
          detail: null,
        } satisfies Problem);
      }
      state.uninstalled.push(ts);
      backups = backups.filter((backup) => backup.ts !== ts);
      return Promise.resolve();
    },
    ...overrides,
  };
  return port;
}

describe('mock-транспорт (dev:mock)', () => {
  it('profilesPack/Preview/Install/Uninstall: тот же контракт, установка в памяти', async () => {
    const { createMockIpc } = await import('../src/mock/ipc-mock');
    const ipc = createMockIpc();
    const listing = await ipc.profilesPack();
    expect(listing.packs[0]?.name).toBe('default');
    expect(listing.backups).toEqual([]);

    const preview = await ipc.profilesPreview('default');
    expect(preview).toContain('[+] NEW');

    // Install — «в память»: бэкап появился и стал выбранным по умолчанию.
    const ts = await ipc.profilesInstall('default');
    expect(ts).not.toBe('');
    const after = await ipc.profilesPack();
    expect(after.backups[0]?.ts).toBe(ts);
    expect(after.backups[0]?.pack).toBe('default');

    await ipc.profilesUninstall(ts);
    expect((await ipc.profilesPack()).backups).toEqual([]);

    // Честный отказ на неизвестный бэкап — тем же Problem, что Rust.
    await expect(ipc.profilesUninstall('nope')).rejects.toMatchObject({ code: 'NotFound' });
  });
});

describe('createProfilesScreen', () => {
  let root: HTMLElement;

  beforeEach(() => {
    root = document.createElement('div');
    document.body.append(root);
    return () => {
      root.remove();
    };
  });

  const screen = (): HTMLElement => root.querySelector('[data-testid="profiles-screen"]')!;

  it('open: карточка пака, сниппет, превью с маркерами и предупреждение', async () => {
    const controller: ProfilesController = createProfilesScreen({ port: fakePort() });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect(screen().querySelector('.profiles__agent')).not.toBe(null);
    });
    // Агент с описанием и алиасом.
    expect(screen().querySelector('.profiles__agent-name')?.textContent).toBe('Скаут (экономия)');
    expect(screen().querySelector('.profiles__agent-alias')?.textContent).toBe('scout');
    expect(screen().querySelector('.profiles__snippet')?.textContent).toContain('disabled_tools');
    // Превью: маркеры различимы и текстом, и классом.
    const newLine = screen().querySelector('.profiles__line--new');
    expect(newLine?.textContent).toContain('[+] NEW');
    expect(screen().querySelector('.profiles__line--modified')?.textContent).toContain('MODIFIED');
    // Предупреждение про потерю комментариев обязано быть (план §4).
    expect(screen().querySelector('.profiles__warning')?.textContent).toContain('комментарии');
    expect(controller.isOpen()).toBe(true);
    controller.destroy();
  });

  it('Install: кнопка пишет через порт, статус «Установлено» с именем бэкапа', async () => {
    const port = fakePort();
    const controller = createProfilesScreen({ port });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect(screen().querySelector('.profiles__pack-name')?.textContent).toBe('default');
    });
    (screen().querySelector('[data-testid="profiles-install"]') as HTMLButtonElement).click();
    await vi.waitFor(() => {
      expect(screen().querySelector('[data-testid="profiles-status"]')?.textContent).toContain(
        'Установлено',
      );
    });
    expect(port.installed).toEqual(['default']);
    // Бэкап установки появился в списке Uninstall.
    const select = screen().querySelector(
      '[data-testid="profiles-backup-select"]',
    ) as HTMLSelectElement;
    expect(select.value).toBe('20261205T120000Z-123');
    controller.destroy();
  });

  it('Uninstall: восстановление из выбранного бэкапа', async () => {
    const port = fakePort();
    const controller = createProfilesScreen({ port });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect((screen().querySelector('.profiles__packs') as HTMLElement).children.length).toBe(1);
    });
    // Сначала ставим — появляется бэкап; ждём конца операции по статусу
    // (клик «восстановить» во время refresh глушится флагом busy).
    (screen().querySelector('[data-testid="profiles-install"]') as HTMLButtonElement).click();
    await vi.waitFor(() => {
      expect(screen().querySelector('[data-testid="profiles-status"]')?.textContent).toContain(
        'Установлено',
      );
    });
    expect(port.installed).toEqual(['default']);
    (screen().querySelector('[data-testid="profiles-uninstall"]') as HTMLButtonElement).click();
    await vi.waitFor(() => {
      expect(screen().querySelector('[data-testid="profiles-status"]')?.textContent).toContain(
        'Восстановлено',
      );
    });
    expect(port.uninstalled).toEqual(['20261205T120000Z-123']);
    controller.destroy();
  });

  it('ошибка порта показывается статусом и уходит в onProblem', async () => {
    const problems: Problem[] = [];
    const port = fakePort({
      profilesPack: () => Promise.reject({ code: 'Io', message: 'нет каталога', retryable: true, detail: null } satisfies Problem),
    });
    const controller = createProfilesScreen({ port, onProblem: (p) => problems.push(p) });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect(screen().querySelector('[data-testid="profiles-status"]')?.textContent).toContain('Io');
    });
    expect(problems[0]?.code).toBe('Io');
    controller.destroy();
  });

  it('нет паков: честное пустое состояние, Install запрещён', async () => {
    const port = fakePort({
      profilesPack: () => Promise.resolve<ProfilesListing>({ packs: [], backups: [] }),
    });
    const controller = createProfilesScreen({ port });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect(screen().querySelector('.profiles__empty')).not.toBe(null);
    });
    const install = screen().querySelector('[data-testid="profiles-install"]') as HTMLButtonElement;
    expect(install.disabled).toBe(true);
    controller.destroy();
  });

  it('close прячет экран и зовёт onClose; повторный close — без повторного вызова', async () => {
    const port = fakePort();
    const onClose = vi.fn();
    const controller = createProfilesScreen({ port, onClose });
    root.append(controller.element);
    controller.open();
    await vi.waitFor(() => {
      expect(screen().querySelector('.profiles__pack-name')).not.toBe(null);
    });
    controller.close();
    controller.close();
    expect((screen() as HTMLElement).hidden).toBe(true);
    expect(onClose).toHaveBeenCalledTimes(1);
    controller.destroy();
  });
});

/**
 * Экран Profiles (шаг 4 плана MVP, docs/14-mvp-plan.md §4): установка пака
 * профилей экономии — превью diff, Install/Uninstall, бэкапы.
 *
 * Как `switcher.ts`/`statusbar.ts`, модуль разделён на две части:
 *  * чистые функции (`parsePreview`, `previewLineClass`, `toBackupOptions`,
 *    `fileCount`) — без DOM и IPC, тестируются в tests/profiles.test.ts;
 *  * `createProfilesScreen` — DOM-контроллер: вызывает команды `profiles_*`
 *    (Rust), рисует текст через `textContent` и показывает статус операции.
 *
 * Правила плана §4, отражённые в UI:
 *  * запись в `~/.vibe` — только по явному клику Install/Uninstall (кнопки
 *    запрещены, пока идёт операция: `disabled`, а не `aria-disabled`);
 *  * превью — моноширинно, статусы различаются маркером `+`/`~`/`=` и словом
 *    NEW/MODIFIED/UNCHANGED, не только цветом (a11y);
 *  * merge `config.toml` теряет комментарии — предупреждение показывается
 *    всегда, независимо от содержимого превью;
 *  * Uninstall восстанавливает из бэкапа: список с выбором, по умолчанию
 *    последний (наверху).
 */

import type { Problem } from '../contracts';
import { asProblem } from '../ipc';
import type { Pack, PackBackup, ProfilesListing, VsIpc } from '../ipc';

/** Маркер строки превью: `+` новый, `~` замена, `=` без изменений. */
export type PreviewMarker = '+' | '~' | '=';

/** Строка превью после разбора: маркер остаётся и в тексте (не только цвет). */
export interface PreviewLine {
  marker: PreviewMarker | null;
  /** Полный текст строки, включая маркер (моноширинный рендер). */
  text: string;
}

/** Разметка текста превью от Rust в строки с маркерами. Чистая функция. */
export function parsePreview(text: string): PreviewLine[] {
  return text.split('\n').map((line) => {
    for (const [marker, token] of [
      ['+', '[+]'],
      ['~', '[~]'],
      ['=', '[=]'],
    ] as const) {
      if (line.includes(token)) {
        return { marker, text: line };
      }
    }
    return { marker: null, text: line };
  });
}

/** Класс раскраски строки превью по маркеру (цвет — дополнение к маркеру). */
export function previewLineClass(marker: PreviewMarker | null): string {
  if (marker === '+') return 'profiles__line--new';
  if (marker === '~') return 'profiles__line--modified';
  if (marker === '=') return 'profiles__line--unchanged';
  return 'profiles__line--plain';
}

/** Русская плюрализация для счётчика файлов бэкапа. */
export function fileCount(count: number): string {
  const mod10 = count % 10;
  const mod100 = count % 100;
  if (mod10 === 1 && mod100 !== 11) return `${count} файл`;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 12 || mod100 > 14)) return `${count} файла`;
  return `${count} файлов`;
}

/** Время бэкапа по-человечески (локальная зона, как у часов снапшота). */
export function formatBackupTime(createdMs: number): string {
  if (!Number.isFinite(createdMs) || createdMs <= 0) return '—';
  return new Date(createdMs).toLocaleString('ru-RU', {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit',
  });
}

/** Вариант выбора бэкапа для `<select>` на экране. */
export interface BackupOption {
  value: string;
  label: string;
}

/** Список бэкапов → пункты select (новые сверху — как отдаёт Rust). */
export function toBackupOptions(backups: readonly PackBackup[]): BackupOption[] {
  return backups.map((backup) => ({
    value: backup.ts,
    label: `${formatBackupTime(backup.created_at_ms)} · ${backup.pack} · ${fileCount(backup.files.length)}`,
  }));
}

/** Порт экрана: только команды профилей (тестам проще подменить). */
export type ProfilesPort = Pick<
  VsIpc,
  'profilesPack' | 'profilesPreview' | 'profilesInstall' | 'profilesUninstall'
>;

/** Настройки контроллера экрана. */
export interface ProfilesHandlers {
  /** Транспорт команд `profiles_*` (Tauri или mock). */
  port: ProfilesPort;
  /** Проблемы дублируются в строку режима каркаса (`app.ts`). */
  onProblem?: (problem: Problem) => void;
  /** Экран закрылся (каркер снимает `is-active` с кнопки nav). */
  onClose?: () => void;
}

/** Управление экраном: то, что нужно `shell/app.ts`. */
export interface ProfilesController {
  readonly element: HTMLElement;
  /** Показать экран и обновить данные (паки, бэкапы, превью). */
  open(): void;
  /** Скрыть экран (пустой вызов, если уже скрыт). */
  close(): void;
  isOpen(): boolean;
  /** Перечитать данные (например, после Install). */
  refresh(): Promise<void>;
  destroy(): void;
}

function el<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  className?: string,
  text?: string,
): HTMLElementTagNameMap[K] {
  const node = document.createElement(tag);
  if (className !== undefined) node.className = className;
  if (text !== undefined) node.textContent = text;
  return node;
}

/** Тон статуса операции: текст различается вместе с цветом (a11y). */
type StatusTone = 'plain' | 'ok' | 'danger';

const NO_PACKS_HINT =
  'Паки не найдены: каталог packs/ недоступен (в установленном приложении задайте VIBE_SHELL_PACKS_DIR).';

/** Рисует экран Profiles. `element` добавляется в DOM каркасом (`app.ts`). */
export function createProfilesScreen(handlers: ProfilesHandlers): ProfilesController {
  const section = el('section', 'profiles');
  section.dataset['testid'] = 'profiles-screen';
  section.hidden = true;
  section.setAttribute('aria-label', 'Профили экономии');

  // ── каркас ────────────────────────────────────────────────────
  const head = el('header', 'profiles__head');
  const title = el('h1', 'profiles__title', 'Профили экономии');
  const subtitle = el(
    'p',
    'profiles__subtitle',
    'Пак ставит агентов и промпты в ~/.vibe и вливает сниппет в config.toml. Запись — только по кнопке, всегда с бэкапом в ~/.vibe-shell/backups/.',
  );
  head.append(title, subtitle);

  const packsNav = el('div', 'profiles__packs');
  packsNav.setAttribute('role', 'tablist');
  packsNav.setAttribute('aria-label', 'Паки');

  const card = el('article', 'profiles__card');

  const previewBox = el('section', 'profiles__previewbox');
  const previewTitle = el('h2', 'profiles__section-title', 'Превью установки');
  const preview = el('pre', 'profiles__preview');
  preview.setAttribute('aria-label', 'Diff установки');
  previewBox.append(previewTitle, preview);

  // Предупреждение про потерю комментариев — обязано быть на экране всегда
  // (план §4): merge config.toml переписывает файл целиком.
  const warning = el(
    'p',
    'profiles__warning',
    'Внимание: слияние config.toml переписывает файл — все комментарии в нём теряются. Остальные ключи сохраняются.',
  );
  warning.setAttribute('role', 'note');

  const actions = el('div', 'profiles__actions');
  const installButton = el('button', 'profiles__button profiles__button--primary', 'Install');
  installButton.type = 'button';
  installButton.dataset['testid'] = 'profiles-install';
  const status = el('p', 'profiles__status');
  status.dataset['testid'] = 'profiles-status';
  status.setAttribute('role', 'status');
  status.setAttribute('aria-live', 'polite');
  actions.append(installButton, status);

  const uninstallBox = el('section', 'profiles__uninstall');
  const uninstallTitle = el('h2', 'profiles__section-title', 'Uninstall — восстановить из бэкапа');
  const backupLabel = el('label', 'profiles__backup-label', 'Бэкап');
  const backupSelect = el('select', 'profiles__backup-select');
  backupSelect.dataset['testid'] = 'profiles-backup-select';
  backupLabel.setAttribute('for', '');
  const uninstallButton = el('button', 'profiles__button', 'Восстановить');
  uninstallButton.type = 'button';
  uninstallButton.dataset['testid'] = 'profiles-uninstall';
  uninstallBox.append(uninstallTitle, backupLabel, backupSelect, uninstallButton);

  const body = el('div', 'profiles__body');
  body.append(card, previewBox, warning, actions, uninstallBox);
  section.append(head, packsNav, body);

  // ── состояние ─────────────────────────────────────────────────
  let listing: ProfilesListing | null = null;
  let selectedPack: string | null = null;
  let busy = false;
  let opened = false;
  let backupSelectId = 0;

  const showStatus = (text: string, tone: StatusTone): void => {
    status.textContent = text;
    status.classList.toggle('profiles__status--ok', tone === 'ok');
    status.classList.toggle('profiles__status--danger', tone === 'danger');
  };

  const fail = (error: unknown): void => {
    const problem = asProblem(error);
    showStatus(`${problem.code}: ${problem.message}`, 'danger');
    handlers.onProblem?.(problem);
  };

  const setBusy = (value: boolean): void => {
    busy = value;
    // При снятии busy учитываем пустые состояния: без паков/бэкапов кнопки
    // остаются запрещёнными (не клик-обманка).
    installButton.disabled = value || (listing?.packs.length ?? 0) === 0;
    uninstallButton.disabled = value || (listing?.backups.length ?? 0) === 0;
  };

  /** Карточка пака: агенты с описаниями, промпты, сниппет. */
  const renderCard = (pack: Pack): void => {
    const name = el('h2', 'profiles__pack-name', pack.name);
    const about = el('p', 'profiles__pack-about', pack.about);
    card.replaceChildren(name, about);

    if (pack.agents.length > 0) {
      const agentsTitle = el('h3', 'profiles__subsection-title', 'Агенты');
      const agents = el('ul', 'profiles__agents');
      for (const agent of pack.agents) {
        const item = el('li', 'profiles__agent');
        const head2 = el('div', 'profiles__agent-head');
        const displayName = el('span', 'profiles__agent-name', agent.display_name);
        const alias = el('code', 'profiles__agent-alias', agent.name);
        head2.append(displayName, alias);
        item.append(head2);
        if (agent.description !== '') {
          item.appendChild(el('p', 'profiles__agent-description', agent.description));
        }
        agents.appendChild(item);
      }
      card.append(agentsTitle, agents);
    }
    if (pack.prompts.length > 0) {
      card.append(
        el(
          'p',
          'profiles__prompts',
          `Промпты: ${pack.prompts.map((prompt) => `${prompt.id}.md`).join(', ')}`,
        ),
      );
    }
    card.append(
      el('h3', 'profiles__subsection-title', 'config-snippet.toml'),
      (() => {
        const snippet = el('pre', 'profiles__snippet');
        snippet.textContent = pack.snippet;
        return snippet;
      })(),
    );
  };

  /** Превью: строка = span с классом по маркеру; маркер виден и без цвета. */
  const renderPreview = (text: string): void => {
    preview.replaceChildren(
      ...parsePreview(text).map((line) => {
        const node = el('span', previewLineClass(line.marker), line.text);
        node.append(document.createTextNode('\n'));
        return node;
      }),
    );
  };

  const renderPacksNav = (): void => {
    const packs = listing?.packs ?? [];
    packsNav.replaceChildren(
      ...packs.map((pack) => {
        const tab = el('button', 'profiles__pack-tab', pack.name);
        tab.type = 'button';
        tab.setAttribute('role', 'tab');
        const active = pack.name === selectedPack;
        tab.classList.toggle('profiles__pack-tab--active', active);
        tab.setAttribute('aria-selected', active ? 'true' : 'false');
        tab.addEventListener('click', () => {
          void selectPack(pack.name);
        });
        return tab;
      }),
    );
  };

  const renderBackups = (): void => {
    // id должны быть уникальны на документ (как в switcher.ts).
    backupSelectId += 1;
    const selectId = `profiles-backup-select-${backupSelectId}`;
    backupSelect.id = selectId;
    backupLabel.setAttribute('for', selectId);
    const options = toBackupOptions(listing?.backups ?? []);
    backupSelect.replaceChildren(
      ...options.map((option) => {
        const node = el('option', undefined, option.label);
        node.value = option.value;
        return node;
      }),
    );
    const empty = options.length === 0;
    backupSelect.disabled = empty;
    if (empty) {
      const node = el('option', undefined, 'бэкапов нет');
      node.value = '';
      backupSelect.replaceChildren(node);
    }
    uninstallButton.disabled = busy || empty;
    installButton.disabled = busy;
  };

  /** Выбор пака: карточка + превью. */
  const selectPack = async (packName: string): Promise<void> => {
    selectedPack = packName;
    const pack = listing?.packs.find((candidate) => candidate.name === packName) ?? null;
    if (pack === null) return;
    renderPacksNav();
    renderCard(pack);
    showStatus('загружаем превью…', 'plain');
    try {
      renderPreview(await handlers.port.profilesPreview(packName));
      showStatus('', 'plain');
    } catch (error) {
      fail(error);
    }
  };

  // ── данные ────────────────────────────────────────────────────
  const refresh = async (): Promise<void> => {
    if (busy) return;
    setBusy(true);
    showStatus('загружаем паки…', 'plain');
    try {
      listing = await handlers.port.profilesPack();
      renderBackups();
      renderPacksNav();
      if (listing.packs.length === 0) {
        card.replaceChildren(el('p', 'profiles__empty', NO_PACKS_HINT));
        preview.replaceChildren();
        selectedPack = null;
        installButton.disabled = true;
        showStatus(NO_PACKS_HINT, 'danger');
        return;
      }
      installButton.disabled = false;
      const next =
        listing.packs.find((pack) => pack.name === selectedPack)?.name ?? listing.packs[0]!.name;
      await selectPack(next);
    } catch (error) {
      fail(error);
    } finally {
      setBusy(false);
    }
  };

  installButton.addEventListener('click', () => {
    if (busy || selectedPack === null) return;
    const packName = selectedPack;
    setBusy(true);
    showStatus(`устанавливаем пак ${packName}…`, 'plain');
    void (async () => {
      try {
        const ts = await handlers.port.profilesInstall(packName);
        // Сначала перезагружаем данные (бэкап в списке Uninstall, свежее
        // превью), затем возвращаем итоговый статус: refresh пишет свои
        // промежуточные сообщения.
        setBusy(false);
        await refresh();
        showStatus(`Установлено. Бэкап: ${ts} (Uninstall вернёт всё как было).`, 'ok');
      } catch (error) {
        fail(error);
        setBusy(false);
      }
    })();
  });

  uninstallButton.addEventListener('click', () => {
    if (busy) return;
    const ts = backupSelect.value;
    if (ts === '') return;
    setBusy(true);
    showStatus(`восстанавливаемся из ${ts}…`, 'plain');
    void (async () => {
      try {
        await handlers.port.profilesUninstall(ts);
        setBusy(false);
        await refresh();
        showStatus(`Восстановлено из бэкапа ${ts}.`, 'ok');
      } catch (error) {
        fail(error);
        setBusy(false);
      }
    })();
  });

  const controller: ProfilesController = {
    element: section,
    open: () => {
      if (opened) return;
      opened = true;
      section.hidden = false;
      void refresh();
      // Фокус — на первый контрол экрана: пользователь пришёл с клавиатуры.
      (packsNav.querySelector('button') ?? installButton).focus();
    },
    close: () => {
      if (!opened) return;
      opened = false;
      section.hidden = true;
      handlers.onClose?.();
    },
    isOpen: () => opened,
    refresh: () => refresh(),
    destroy: () => {
      section.remove();
    },
  };
  // Esc закрывает экран (фокус после `open()` внутри секции, событие всплывает).
  section.addEventListener('keydown', (event) => {
    if (event.key === 'Escape') {
      event.preventDefault();
      controller.close();
    }
  });
  return controller;
}

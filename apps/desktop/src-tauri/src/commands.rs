//! Тонкие `#[tauri::command]` — ровно по контракту §4.9.
//!
//! Правило APP (§4.9, инвариант): **одна команда = один вызов** — `AppCore`
//! для доски/панелей или `profiles` для экрана Profiles (шаг 4 MVP §4).
//! Здесь нет ветвлений, кэша, парсинга и ретраев. Единственная работа команды —
//! распаковать аргументы, собрать пути из конфига и вернуть `Problem` как есть.
//!
//! Профили — единственные команды, которые пишут в `~/.vibe`, и только по
//! явному клику пользователя (Install/Uninstall на экране Profiles), всегда
//! с бэкапом; подробности и инварианты — `src/profiles.rs`.
//!
//! Имена аргументов — правило Tauri 2 по умолчанию: составные имена уходят в
//! `camelCase`. Так уже написан `apps/desktop/web/src/ipc.ts` (WEB-TERM), и
//! переучивать его нельзя без APP и ARCH.
//!
//! ```js
//! await invoke('pane_write', { pane: { tab: 7, leaf: 0 }, data: [108, 115, 10] });
//! await invoke('set_pin',    { sessionId: 'ad589cf8', pinned: true });
//! await invoke('terminal_stream', { pane: { tab: 7, leaf: 0 }, channel });
//! await invoke('profiles_install', { pack: 'default' });
//! ```
//!
//! Запрещено (§4.9, ADR-0003): `tauri-plugin-shell`, `fs`, `process`, `http`,
//! `shell:allow-execute`. Запуск `vibe` — только через PTY демона (`vs-pty`).

use crate::ctx::AppCtx;
use crate::dto::{ProfilesDto, SnapshotDto, WorkspaceFilesDto};
use crate::profiles::{self, ProfilePaths, ProfilesError};
use crate::workspace_files;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::State;
use vs_core::{Capabilities, OpenResult};
use vs_model::{
    OpenMode, PaneId, Problem, ProblemCode, SessionId, SplitDir, TabId, TabKind, WorkspaceSnapshot,
};

/// Полный снимок доски (§4.8 `AppCore::snapshot`) — для первого рендера.
#[tauri::command(rename_all = "camelCase")]
pub async fn core_snapshot(ctx: State<'_, AppCtx>) -> Result<WorkspaceSnapshot, Problem> {
    ctx.core().snapshot().await
}

/// Доступность операций (§4.8 `AppCore::capabilities`) — источник правды для кнопок (R-4).
#[tauri::command(rename_all = "camelCase")]
pub async fn capabilities(ctx: State<'_, AppCtx>) -> Result<Capabilities, Problem> {
    ctx.core().capabilities().await
}

/// Открывает сессию в панели: `Resume`/`Continue`/`New` (§4.1, SP-3).
#[tauri::command(rename_all = "camelCase")]
pub async fn open_session(ctx: State<'_, AppCtx>, mode: OpenMode) -> Result<OpenResult, Problem> {
    ctx.core().open_session(mode).await
}

/// Закрывает панель и освобождает процесс демона.
#[tauri::command(rename_all = "camelCase")]
pub async fn close_pane(ctx: State<'_, AppCtx>, pane: PaneId) -> Result<(), Problem> {
    ctx.core().close_pane(pane).await
}

/// Ввод с клавиатуры и вставка: сырые байты, без интерпретации.
#[tauri::command(rename_all = "camelCase")]
pub async fn pane_write(
    ctx: State<'_, AppCtx>,
    pane: PaneId,
    data: Vec<u8>,
) -> Result<(), Problem> {
    ctx.core().pane_write(pane, &data).await
}

/// Размер панели после `FitAddon`/`ResizeObserver` (debounce — на фронте, T33).
#[tauri::command(rename_all = "camelCase")]
pub async fn pane_resize(
    ctx: State<'_, AppCtx>,
    pane: PaneId,
    rows: u16,
    cols: u16,
) -> Result<(), Problem> {
    ctx.core().pane_resize(pane, rows, cols).await
}

/// Кредит за прочитанные байты (окно 512 KiB → 2 MiB, ACK 192 KiB, §4.5).
#[tauri::command(rename_all = "camelCase")]
pub async fn pane_ack(ctx: State<'_, AppCtx>, pane: PaneId, bytes: u32) -> Result<(), Problem> {
    ctx.core().pane_ack(pane, bytes).await
}

/// Снапшот экрана панели для восстановления после перезапуска (DoD-5).
#[tauri::command(rename_all = "camelCase")]
pub async fn pane_snapshot(ctx: State<'_, AppCtx>, pane: PaneId) -> Result<SnapshotDto, Problem> {
    ctx.core().pane_snapshot(pane).await
}

/// Поток терминала: байты идут `InvokeResponseBody::Raw` (без base64), §4.9.
///
/// Канал живёт, пока фронт держит `Channel`; закрытие окна/вкладки снимает
/// подписку и НЕ убивает панель (DoD-5).
#[tauri::command(rename_all = "camelCase")]
pub async fn terminal_stream(
    ctx: State<'_, AppCtx>,
    pane: PaneId,
    channel: Channel<InvokeResponseBody>,
) -> Result<(), Problem> {
    ctx.core().terminal_stream(pane, channel).await
}

/// Делит панель: новая панель — представление **той же** сессии (И1).
#[tauri::command(rename_all = "camelCase")]
pub async fn split_pane(
    ctx: State<'_, AppCtx>,
    at: PaneId,
    dir: SplitDir,
    ratio: f32,
) -> Result<PaneId, Problem> {
    ctx.core().split_pane(at, dir, ratio).await
}

/// Меняет `ratio` сплита (дивайдер, T33).
#[tauri::command(rename_all = "camelCase")]
pub async fn set_ratio(ctx: State<'_, AppCtx>, at: PaneId, ratio: f32) -> Result<(), Problem> {
    ctx.core().set_ratio(at, ratio).await
}

/// Добавляет вкладку сессии (`TabKind::is_implemented_v01` решает, что реально).
#[tauri::command(rename_all = "camelCase")]
pub async fn tab_add(
    ctx: State<'_, AppCtx>,
    session_id: SessionId,
    kind: TabKind,
) -> Result<TabId, Problem> {
    ctx.core().tab_add(&session_id, kind).await
}

/// Закрывает вкладку; последнюю терминальную закрыть нельзя (T29).
#[tauri::command(rename_all = "camelCase")]
pub async fn tab_close(ctx: State<'_, AppCtx>, tab: TabId) -> Result<(), Problem> {
    ctx.core().tab_close(tab).await
}

/// Пин сессии — локальный флаг в `state.json`, файлы Vibe не трогаются (§2.2).
#[tauri::command(rename_all = "camelCase")]
pub async fn set_pin(
    ctx: State<'_, AppCtx>,
    session_id: SessionId,
    pinned: bool,
) -> Result<(), Problem> {
    ctx.core().set_pin(&session_id, pinned).await
}

/// Алиас сессии (`null` — снять). Тоже только `state.json`.
#[tauri::command(rename_all = "camelCase")]
pub async fn set_alias(
    ctx: State<'_, AppCtx>,
    session_id: SessionId,
    alias: Option<String>,
) -> Result<(), Problem> {
    ctx.core().set_alias(&session_id, alias).await
}

/// Прерывает вложение. При `RpcHealth != Ready` или без SP-1/SP-5 — `Problem`
/// `RpcExperimentalUnavailable`, а кнопка в UI скрыта через `capabilities` (R-4).
#[tauri::command(rename_all = "camelCase")]
pub async fn subagent_interrupt(ctx: State<'_, AppCtx>, child: SessionId) -> Result<(), Problem> {
    ctx.core().subagent_interrupt(&child).await
}

// ── Профили экономии (шаг 4 плана MVP, docs/14-mvp-plan.md §4) ──────────────
//
// Единственные команды APP с записью в `~/.vibe` — и только по явному клику
// пользователя с экрана Profiles. Логика и инварианты (бэкап до записи,
// merge, восстановление) — в `src/profiles.rs`; здесь только сборка путей
// из конфига и перевод ошибки в `Problem`.

/// Пути для `profiles::*` из конфигурации приложения.
fn profile_paths(ctx: &AppCtx) -> ProfilePaths {
    let config = ctx.config();
    ProfilePaths {
        vibe_home: config.vibe_home.clone(),
        packs_root: config.packs_dir.clone(),
        backup_root: config.backup_root.clone(),
    }
}

/// `ProfilesError` → `Problem` (§4.1): не найдено — `NotFound`, окружение/файлы —
/// `Io` (можно повторить), битое содержимое — `Internal`.
fn profiles_problem(error: ProfilesError) -> Problem {
    let code = match &error {
        ProfilesError::PacksRootMissing(_)
        | ProfilesError::PackNotFound { .. }
        | ProfilesError::BadBackup { .. } => ProblemCode::NotFound,
        ProfilesError::BadPack { .. } | ProfilesError::BadConfig { .. } => ProblemCode::Internal,
        ProfilesError::Read { .. } | ProfilesError::Write { .. } => ProblemCode::Io,
    };
    Problem {
        code,
        message: error.to_string(),
        retryable: matches!(
            error,
            ProfilesError::Read { .. } | ProfilesError::Write { .. }
        ),
        detail: None,
    }
}

/// Паки профилей + бэкапы установок (экран Profiles, §4).
#[tauri::command(rename_all = "camelCase")]
pub async fn profiles_pack(ctx: State<'_, AppCtx>) -> Result<ProfilesDto, Problem> {
    profiles::listing(&profile_paths(&ctx)).map_err(profiles_problem)
}

/// Diff-подобное превью установки пака: маркеры `[+]`/`[~]`/`[=]` (NEW/MODIFIED/
/// UNCHANGED), для config.toml — какие ключи изменятся. Ничего не пишет.
#[tauri::command(rename_all = "camelCase")]
pub async fn profiles_preview(ctx: State<'_, AppCtx>, pack: String) -> Result<String, Problem> {
    profiles::preview(&profile_paths(&ctx), &pack).map_err(profiles_problem)
}

/// Установка пака: сначала бэкап в `~/.vibe-shell/backups/<ts>/` (manifest.json
/// с sha256 до/после), затем запись. Отказ бэкапа — полный отказ. Возвращает
/// имя созданного бэкапа (ts) для Uninstall.
#[tauri::command(rename_all = "camelCase")]
pub async fn profiles_install(ctx: State<'_, AppCtx>, pack: String) -> Result<String, Problem> {
    profiles::install(&profile_paths(&ctx), &pack).map_err(profiles_problem)
}

/// Восстановление из бэкапа `<ts>`: существовавшие файлы возвращаются,
/// созданные установкой — удаляются. Только файлы из manifest.json.
#[tauri::command(rename_all = "camelCase")]
pub async fn profiles_uninstall(ctx: State<'_, AppCtx>, ts: String) -> Result<(), Problem> {
    profiles::uninstall(&profile_paths(&ctx), &ts).map_err(profiles_problem)
}

// ── Файлы рабочей области (шаг 5e плана MVP, docs/14-mvp-plan.md §5e) ──────
//
// `goal.md`/`plan.md` в `<cwd>/.vibe-shell/` пишет сам оркестратор по промпту
// профиля; оболочка только читает (модуль `src/workspace_files.rs`). Команда
// тонкая: один снапшот `vs-core` (cwd сессии) + один вызов модуля.

/// `goal.md`/`plan.md` из `<cwd сессии>/.vibe-shell/` (§5e). Отсутствующие
/// файлы — `null`/`0`, не ошибка; сессии без `cwd` — `Problem::NotFound`.
#[tauri::command(rename_all = "camelCase")]
pub async fn workspace_files(
    ctx: State<'_, AppCtx>,
    session_id: SessionId,
) -> Result<WorkspaceFilesDto, Problem> {
    let snapshot = ctx.core().snapshot().await?;
    workspace_files::files_for(&snapshot, &session_id)
}

/// Имена всех команд в порядке объявления. Единственный источник правды
/// для проверок: `tests/contracts.rs` сверяет его с `#[tauri::command]`
/// в исходнике и с `invoke_handler` в `lib.rs`.
pub const COMMAND_NAMES: [&str; 21] = [
    "core_snapshot",
    "capabilities",
    "open_session",
    "close_pane",
    "pane_write",
    "pane_resize",
    "pane_ack",
    "pane_snapshot",
    "terminal_stream",
    "split_pane",
    "set_ratio",
    "tab_add",
    "tab_close",
    "set_pin",
    "set_alias",
    "subagent_interrupt",
    "profiles_pack",
    "profiles_preview",
    "profiles_install",
    "profiles_uninstall",
    "workspace_files",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_command_is_declared_in_source() {
        let source = include_str!("commands.rs");
        for name in COMMAND_NAMES {
            let marker = format!("pub async fn {name}(");
            assert!(
                source.contains(&marker),
                "в commands.rs нет команды {name} (искали {marker})"
            );
        }
        // Считаем именно атрибуты в коде: строки doc-комментариев не в счёт.
        // Иглы собираются из частей, чтобы тест не находил сам себя.
        let attr = ["#[tauri", "::command(rename_all"].concat();
        let annotated = source
            .lines()
            .filter(|line| line.trim_start().starts_with(&attr))
            .count();
        assert_eq!(
            annotated,
            COMMAND_NAMES.len(),
            "число атрибутов команд ({annotated}) не совпадает со списком §4.9 ({})",
            COMMAND_NAMES.len()
        );
    }

    #[test]
    fn no_command_writes_config() {
        // §2.2: в v0.1 конфиг Vibe только на чтение; вызова config/write нет (R-6).
        // Иглы собираются из частей, чтобы тест не находил сам себя.
        let slash = ["config", "/write"].concat();
        let dotted = ["config", ".write"].concat();
        for line in include_str!("commands.rs").lines() {
            let code = line.trim_start();
            if code.starts_with("//") {
                continue; // пояснения и doc-комментарии кодом не являются
            }
            assert!(
                !line.contains(&slash) || code.contains("let slash"),
                "в коде есть {slash}: {line}"
            );
            assert!(
                !line.contains(&dotted) || code.contains("let dotted"),
                "в коде есть {dotted}: {line}"
            );
        }
    }
}

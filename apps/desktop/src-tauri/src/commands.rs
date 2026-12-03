//! Тонкие `#[tauri::command]` — ровно по контракту §4.9.
//!
//! Правило APP (§4.9, инвариант): **одна команда = один вызов `AppCore`**.
//! Здесь нет ветвлений, кэша, парсинга и ретраев — всё это в `vs-core` (CORE)
//! или в WEB. Единственная работа команды — распаковать аргументы и вернуть
//! `Problem` как есть.
//!
//! Имена аргументов — правило Tauri 2 по умолчанию: составные имена уходят в
//! `camelCase`. Так уже написан `apps/desktop/web/src/ipc.ts` (WEB-TERM), и
//! переучивать его нельзя без APP и ARCH. Имена **команд** — ровно из §4.9.
//!
//! ```js
//! await invoke('pane_write', { pane: { tab: 7, leaf: 0 }, data: [108, 115, 10] });
//! await invoke('set_pin',    { sessionId: 'ad589cf8', pinned: true });
//! await invoke('terminal_stream', { pane: { tab: 7, leaf: 0 }, channel });
//! ```
//!
//! Запрещено (§4.9, ADR-0003): `tauri-plugin-shell`, `fs`, `process`, `http`,
//! `shell:allow-execute`. Запуск `vibe` — только через PTY демона (`vs-pty`).

use crate::ctx::AppCtx;
use crate::dto::SnapshotDto;
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::State;
use vs_core::{Capabilities, OpenResult};
use vs_model::{OpenMode, PaneId, Problem, SessionId, SplitDir, TabId, TabKind, WorkspaceSnapshot};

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

/// Имена всех команд §4.9 в порядке объявления. Единственный источник правды
/// для проверок: `tests/contracts.rs` сверяет его с `#[tauri::command]`
/// в исходнике и с `invoke_handler` в `lib.rs`.
pub const COMMAND_NAMES: [&str; 16] = [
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

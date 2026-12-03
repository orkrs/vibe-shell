# 09. Инженерный план v0.1 (vibe-shell)

**Дата:** 2026-12-02. **Основание:** `SPEC.md` (FR-1..FR-8), `docs/08-verified-facts.md` (источник истины), `docs/07-workspace-model.md` (И1–И6), `docs/03-architecture.md`, `docs/04-package-manager.md`.
**Словарь один:** папка → сессия → вкладка → панель → вложение.
**Правило плана:** каждый факт в тексте имеет якорь вида `(факт §N)`. Всё, что не подтверждено фактом, помечено `NEEDS-SPIKE SP-x` — такой код нельзя писать «по догадке», только после закрытия спайка.

---

## 1. Definition of Done продукта v0.1

Восемь пунктов. Проверяются заказчиком руками, без чтения кода. Числа — по данным этой машины (110 сессий, 10 корней, 4 папки в `metadata.cwd`, 37 живых лизов).

| # | Действие / команда | Ожидаемый результат |
|---|---|---|
| DoD-1 | `cd ~/vibe-shell && ./scripts/dev.sh` | Окно открывается. Слева дерево: **≥4 папки** и **≥10 корневых сессий**; у карточки видны превью первой строкой, модель и токены (или честный «—»), у папок — счётчики. |
| DoD-2 | Двойной клик по корневой сессии | Открывается вкладка «Терминал» с **настоящим TUI vibe** (`vibe --resume <id>`), в заголовке панели — `session_id`, совпадающий с каталогом `~/.vibe/logs/session/unified/<id>`. |
| DoD-3 | Набрать `/` в терминале | Появляется слэш-меню TUI vibe (доказательство живого PTY, а не имитации). `Esc`. |
| DoD-4 | Разделить панель (кнопка «сплит») и потянуть дивайдер | Обе панели — представления одной сессии (И1), перерисовка без артефактов; в статусбаре счётчик `resize` растёт (SIGWINCH дошёл). |
| DoD-5 | Закрыть окно (крестик), затем запустить `./scripts/dev.sh` снова | `pgrep -af "vibe --resume"` показывает **тот же PID**; в терминале восстановлены последние 20 строк. |
| DoD-6 | В сессии попросить vibe выполнить действие с одобрением (промпт: `создай файл ./tmp.txt`) | В дереве появляется бейдж «ждёт ответа» и счётчик на папке **≤2 с**; после ответа в терминале бейдж исчезает. |
| DoD-7 | Открыть сессию с детьми (на этой машине: родитель `ad589cf8-…`, 48 закрытых детей) | Видно «N вложений», раскрытие даёт имена/типы из файлов; кнопка `interrupt` активна только при зелёном RPC-индикаторе; при `VIBE_SHELL_RPC=off` она скрыта и есть подпись «нет данных RPC». |
| DoD-8 | `cargo test --workspace`, затем `cargo clippy --workspace -- -D warnings`, затем `./scripts/mem-check.sh` (10 открытых панелей), затем `./scripts/check-vibe-untouched.sh` | Тесты и clippy зелёные; RSS ≤150 МБ (NFR); ни один файл под `~/.vibe` не изменён (сверка mtime+sha256 снимка до/после). |

DoD-8 — единственный «инженерный» пункт, остальные семь — продуктовые.

---

## 2. Границы v0.1 и что вырезано

### 2.1. Внутри v0.1

Дерево папок и сессий (файлы), живой терминал на сессию, вкладки-представления, сплиты с `ratio`, вложения-субагенты (файлы + опционально RPC), индикация `blocked` по OSC 7501, статусбар, персистентность PTY на демоне, восстановление экрана, деградация без RPC, Linux.

### 2.2. Вырезано (с причиной и с тем, чем закрывается)

| Вырезано | Причина | Где вернётся |
|---|---|---|
| **FR-6: менеджер пакетов, каталог, валидатор, экран прав** | FR-6 — `should`; экран прав и 15 проверок — самостоятельный продукт с security-последствиями (hooks = RCE до всякого аппрува, docs/04 §4). Наполовину сделанный экран прав хуже отсутствующего. | v0.2, отдельный крейт `vs-catalog` |
| **FR-7: запись `config.toml`, редактор хуков** | Факт §5.5: программная запись теряет все комментарии. Нужен бэкап + diff + подтверждение — отдельный поток работ. В v0.1 конфиг **только чтение** (ни одного вызова `config/write` в коде). | v0.2 |
| **FR-8: headless-прогоны с бюджетом (`--max-price`, `export.json`)** | Другой канал (файлы `export.json`), другой UX (задачи, прогресс); на S1/S2 не влияет. | v0.2 |
| **FR-5: ответ на approval из оболочки** | `session/turn/enqueue` и `config/*` отвечают `conflict` до `session/resume` (факт §2), а сосуществование лиза PTY и RPC не подтверждено (Q1 → SP-1). Ответ живёт в TUI; оболочка показывает бейдж и переводит фокус в терминал. | после SP-1 |
| **Деструктивные действия FR-1: fork, rewind, move, delete, archive через RPC** | Все требуют привязки канала к сессии (`conflict`, факт §2) и трогают журнал/`meta.json`, писать в которые запрещено (SPEC §5). В v0.1 `pin`/`archive`/`rename` — **локальные** (алиас и флаги в своём `state.json`), файлы Vibe не трогаем. | v0.2 |
| **Вкладки «История» и «Пакеты»** | `journal/*.jsonl` — только чтение и только через RPC `session/history/*`, то есть опять привязка канала; пакеты = FR-6. `TabKind::History\|Packages` объявлены в модели, но рендерятся заглушкой «не в v0.1» (чтобы модель и фронт не разошлись). | v0.2 |
| **SQLite / `rusqlite`** | Три сущности (вкладки, раскладка, пины) + поиск по `preview` в памяти на 110 сессиях. JSON-файл с атомарной записью дешевле по зависимостям и по размеру дистрибутива. ADR-0002. | при >2 000 сессий или нужде в полнотексте |
| **Свой чат, свой транскрипт, свой агентский цикл** | Не-цель SPEC §5. | никогда |
| **Windows / macOS сборки** | Факт §3: `supported() = cfg!(unix) && stdout.is_terminal()` → OSC 7501 на Windows не будет; статус `blocked` там нечем определять. Best-effort — после v0.1. | v0.2+ |
| **Парковка/сон панелей, мобильный paired-режим, 8 MiB окна** | Лечит проблемы Electron-аналога, которых у нас нет (docs/07 §6). | никогда |
| **Чтение `journal/*.jsonl`, правка `meta.json`, `chunks/`** | Запрещено SPEC §5 и не нужно: доска строится на `listing-summary.json`. | никогда |
| **Ответ на `ESC]7501;?`** | Факт §3: ответ переключает `use_protocol_presentation`, заголовок перестаёт декорироваться. Оболочка **никогда** его не отправляет. ADR-0004. | никогда |
| **Автообновление индекса пакетов, телеметрия** | Вне объёма; телеметрия выключена по NFR. | v0.2 |
| **Хоткеи, съедаемые PTY (`Ctrl+W` и пр.)** | В v0.1 — только `Mod+K` и `Mod+Enter`; флаг `allowInTerminal` в реестре действий с первого дня. | — |

---

## 3. Структура репозитория и владение файлами

Правило владения: **у каждого файла ровно один владелец**. Кодер не редактирует чужие каталоги, включая `Cargo.toml` чужого крейта. Корневой `Cargo.toml` — только ARCH.

```
vibe-shell/
├── Cargo.toml                  # ARCH (workspace, [workspace.dependencies], пины)
├── Cargo.lock                  # ARCH
├── rust-toolchain.toml         # ARCH (1.100.0)
├── crates/
│   ├── vs-model/               # MODEL   — общий крейт моделей (единственный источник типов)
│   ├── vs-store/               # STORE   — чтение ~/.vibe (read-only)
│   ├── vs-termstate/           # TERM    — vt100 + OSC-сканер + reducer статуса
│   ├── vs-pty/                 # PTY     — portable-pty, sync API, detach
│   ├── vs-ipc/                 # IPC     — кадры демон↔UI, кредиты, клиент, лончер
│   ├── vs-daemon/              # DAEMON  — bin `vsd`
│   ├── vs-rpc/                 # RPC     — клиент vibe-app-server (JSON-RPC stdio)
│   └── vs-core/                # CORE    — AppCore: склейка плоскостей + state.json
├── apps/desktop/
│   ├── src-tauri/              # APP     — Tauri-крейт `vs-app` (команды, каналы)
│   └── web/                    # WEB-TERM / WEB-SHELL (+ contracts.ts — ARCH)
├── tests/fixtures/vibe/        # ARCH    — анонимизированные фикстуры из ~/.vibe
├── spikes/s1..s6/              # SPIKE   — отдельные мини-проекты, вне workspace
├── scripts/                    # BUILD   — гейты, замеры, упаковка
└── docs/                       # ARCH
```

### 3.1. Что чем занято (назначение, владелец, что трогать нельзя)

| Путь | Назначение | Владелец | Нельзя |
|---|---|---|---|
| `crates/vs-model/` | Типы: `Project`, `Session`, `SessionStatus`, `Subagent`, `TabKind`, `Layout`, `WorkspaceSnapshot`, `Problem`, `OpenMode`, `PtySpec`. Никакого I/O, зависимости только `serde`/`thiserror`. | MODEL | Добавлять `tokio`, `std::fs`, процессные/сетевые типы |
| `crates/vs-store/` | Чтение `~/.vibe/logs/session/**`: `listing-summary.json`, `meta.json`, `subagents-closed.jsonl`, `active/*.lock.json`; лизы и их живость; сборка `BoardParts`. Файлы открываются **только на чтение**. | STORE | Писать/создавать что-либо в `~/.vibe`; читать `journal/*.jsonl` |
| `crates/vs-termstate/` | `vt100::Parser` + OSC-сканер (7501, OSC 0, игнор 11/4) + `StatusReducer` + снапшот ANSI с бюджетом. Без процессов и сети. | TERM | Отвечать на `ESC]7501;?`; эмитить байты в PTY (это делает daemon) |
| `crates/vs-pty/` | Спавн процесса в PTY, sync reader/writer, resize, exit-code, `Detach::{None,Setsid,SystemdScope}`. | PTY | Знать про `vs-model::Session`; `tokio` в публичном API |
| `crates/vs-ipc/` | Формат кадров (magic/op/len), `CreditWindow`, `DaemonClient`, `DaemonLauncher`, `PidRecord`. | IPC | Менять opcodes без записи в `docs/contracts-changelog.md` |
| `crates/vs-daemon/` | bin `vsd`: сокет, токен, реестр панелей, потоки читателей, fanout, снапшоты, lifecycle. | DAEMON | Ходить в RPC; парсить `~/.vibe` |
| `crates/vs-rpc/` | JSON-RPC клиент app-server: транспорт, handshake, строковые коды ошибок, подписки, reconnect. Только методы из факта §2. | RPC | Вызывать методы вне факта §2; включать RPC по умолчанию, если SP-1 не закрыт |
| `crates/vs-core/` | `AppCore` — единственное место склейки: файлы + демон + RPC + `state.json`. Сюда смотрят команды Tauri. | CORE | Дублировать парсинг файлов (это STORE) или кадры (это IPC) |
| `apps/desktop/src-tauri/` | Тонкие `#[tauri::command]`, raw-канал терминала, мост событий, разрешения Tauri. Логики нет. | APP | Добавлять `tauri-plugin-shell` / `shell:allow-execute` (ADR-0003) |
| `apps/desktop/web/src/terminal/` | xterm.js: mount, fit, keys, приём байт, `ack`. | WEB-TERM | Трогать дерево/табы |
| `apps/desktop/web/src/shell/` | Дерево папки→сессии, таб-стрип, сплиты, статусбар, панель вложений, палитра, CSS. | WEB-SHELL | Импортировать `@xterm/*` |
| `apps/desktop/web/src/ipc.ts` | Обёртки `invoke` + `Channel`. Единственная точка вызова Rust из JS. | WEB-TERM | Менять имена команд без APP и ARCH |
| `apps/desktop/web/src/contracts.ts` | Зеркало DTO из `vs-model` для TS + `scripts/check-contracts.mjs`. | ARCH | Расходиться с `vs-model` (ловится golden-тестом T03) |
| `scripts/` | `dev.sh`, `m0..m3-check.sh`, `dod.sh`, `mem-check.sh`, `stream-check.sh`, `check-vibe-untouched.sh`, `pack-deb.sh`. | BUILD | Молча менять критерии гейтов (только через ревью ARCH) |
| `tests/fixtures/vibe/` | `listing-summary.root.json`, `listing-summary.child.json`, `meta.root.json`, `subagents-closed.jsonl`, `lock.json`, `osc7501.bytes`, `vibe-frames.bin`, `harvested/`, `handshake/` | ARCH | Хранить реальные пути/ключи пользователя |

### 3.2. Workspace `Cargo.toml` (версии — из факта §0; иначе `NEEDS-PIN`)

```toml
[workspace]
resolver = "2"
members = ["crates/*", "apps/desktop/src-tauri"]
exclude = ["spikes"]

[workspace.dependencies]
vs-model = { path = "crates/vs-model" }
vs-store = { path = "crates/vs-store" }
vs-termstate = { path = "crates/vs-termstate" }
vs-pty = { path = "crates/vs-pty" }
vs-ipc = { path = "crates/vs-ipc" }
vs-daemon = { path = "crates/vs-daemon" }
vs-rpc = { path = "crates/vs-rpc" }
vs-core = { path = "crates/vs-core" }

serde = { version = "1.0.229", features = ["derive"] }
serde_json = "1.0.154"
thiserror = "2.0.21"
base64 = "0.23.1"
vt100 = "0.18.1"
portable-pty = "0.9.0"
nix = { version = "0.32.0", features = ["term", "signal", "process"] }
sha2 = "0.11.3"
# NEEDS-PIN (нет в факте §0, фиксируется в Cargo.lock на T01): tokio 1, tauri 2 (CLI 2.12.4 по факту §0),
# tracing/tracing-subscriber, time/chrono
```

### 3.3. Фронтенд: минимум зависимостей

`apps/desktop/web/package.json`: `vite`, `typescript`, `@xterm/xterm` (6.0.0 по docs/03), `@xterm/addon-fit`, `@xterm/addon-serialize` (`NEEDS-PIN`: версии аддонов в факте §0 отсутствуют, фиксируются lock-файлом), dev: `vitest`, `happy-dom`.

**Тяжёлого UI-фреймворка нет.** Обоснование: состояние — один `WorkspaceSnapshot` + поток событий, рендер дерева на 110 строк и 48 вложений — прямой DOM; фреймворк добавил бы 40–60 КБ рантайма и слой реактивности при нулевой выгоде (NFR: дистрибутив ≤25 МБ, RSS ≤150 МБ). Если появится нужда в сложных формах (v0.2, установка пакетов) — пересмотр отдельным ADR.

### 3.4. Dependency-граф (кто кого импортирует)

```
vs-model ◄── vs-store, vs-termstate, vs-pty, vs-ipc, vs-rpc, vs-core, vs-daemon
vs-pty, vs-model ◄── vs-ipc
vs-ipc, vs-pty, vs-termstate ◄── vs-daemon
vs-model, vs-store, vs-ipc, vs-rpc ◄── vs-core
vs-core, vs-model ◄── vs-app (tauri)
```
Запрещённые рёбра: `vs-store → vs-pty`; `vs-rpc → vs-ipc`; `vs-termstate → vs-store`; `vs-app → vs-store` (только через `vs-core`).

---

## 4. Контракты между крейтами

Ниже — публичные сигнатуры. Это граница: два кодера, не общаясь, обязаны сойтись ровно на этих именах. Любое изменение — запись в `docs/contracts-changelog.md` (ARCH) и bump `CONTRACT_VERSION` в `vs-model`.

### 4.1. `crates/vs-model` (владелец MODEL) — общий крейт моделей

Импортирует: `serde`, `thiserror`. Больше ничего. Экспортирует всё перечисленное.

```rust
pub const CONTRACT_VERSION: u16 = 1;

pub type SessionId = String;                 // формат как в ~/.vibe: "<uuid>" | "child-<hex>"

#[derive(Clone, Debug, PartialEq, Eq, Hash, Ord, PartialOrd, Serialize, Deserialize)]
pub struct ProjectId(pub String);            // нормализованный абсолютный cwd, без хвостового '/'
impl ProjectId { pub fn from_cwd(cwd: &str) -> Self; pub fn as_str(&self) -> &str; }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TabId(pub u32);                   // Display => "t7"
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PaneId { pub tab: TabId, pub leaf: u16 }   // Display/FromStr: "t7:0"

// ---- состояние сессии --------------------------------------------------
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionStatus {
    Unknown,
    Idle,
    Running { active_turn: Option<String> },
    Blocked { kind: BlockKind },             // ТОЛЬКО из живого PTY/заголовка/эвристики
    Failed { message: String },
    Exited { code: Option<i32>, signal: Option<i32> },
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum BlockKind { Permission, Question }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum StatusSource { Osc7501, WindowTitle, ScreenHeuristic, FileSummary, Rpc, PaneExit }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ObservedStatus { pub status: SessionStatus, pub source: StatusSource, pub at_ms: i64 }
impl ObservedStatus {
    pub fn heuristic(&self) -> bool;   // source ∈ {WindowTitle, ScreenHeuristic}
    pub fn is_blocked(&self) -> bool;
}

// ---- карточки ----------------------------------------------------------
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tokens { pub input: u64, pub output: u64, pub total: u64, pub cached_input: Option<u64> }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum IdentityKind { Root, Subagent }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Identity { pub kind: IdentityKind, pub session_id: SessionId,
                      pub root_session_id: SessionId, pub parent_session_id: Option<SessionId>,
                      pub depth: u8 }                     // в данных Vibe только 0 и 1

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SessionMeta { pub cwd: String, pub origin_cwd: Option<String>,
                         pub active_model: Option<String>, pub agent_name: Option<String>,
                         pub approval_policy: Option<String>, pub reasoning_effort: Option<String> }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Project { pub id: ProjectId, pub path: String, pub name: String, pub pinned: bool,
                     pub session_ids: Vec<SessionId>, pub blocked_count: u32, pub running_count: u32 }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Session {
    pub id: SessionId,
    pub project_id: ProjectId,
    pub identity: Identity,
    pub title: Option<String>,        // факт §1: null у 95 из 99 → UI берёт display_name
    pub display_name: String,         // title || alias || первая строка preview || "сессия <8 hex>"
    pub preview: String,
    pub status: ObservedStatus,
    pub tokens: Option<Tokens>,       // факт §1: часто null
    pub context: Option<Tokens>,
    pub meta: SessionMeta,
    pub pinned: bool, pub archived: bool,
    pub subagent_ids: Vec<SessionId>,
    pub created_at_ms: i64, pub updated_at_ms: i64,
}

// ---- вложения ----------------------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubagentState { Unknown, Running, Waiting, Interrupted, Failed, Done, Closed }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SubagentSource { FilesOnly, RpcOnly, FilesAndRpc }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Subagent { pub session_id: SessionId, pub parent_session_id: SessionId,
                      pub root_session_id: SessionId, pub agent_name: Option<String>,
                      pub agent_type: Option<String>, pub state: SubagentState,
                      pub model: Option<String>, pub usage: Option<Tokens>,
                      pub cost_usd: Option<f64>, pub steps: Option<u32>,
                      pub session_dir: String, pub source: SubagentSource }
// model/cost_usd/steps в файлах НЕ существуют (факт §5.2): FilesOnly => None,
// приходят только из session/subagents/read (экспериментальный, закрывается SP-5).

// ---- вкладки и раскладка ----------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TabKind { Terminal, Subagents, Approvals, History, Packages }
impl TabKind {
    pub fn is_implemented_v01(self) -> bool;     // Terminal | Subagents; Approvals = бейдж+переход
    pub fn default_title(self) -> &'static str;
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Tab { pub id: TabId, pub session_id: SessionId, pub kind: TabKind,
                 pub title: String, pub closeable: bool }

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SplitDir { Horizontal, Vertical }
pub const RATIO_MIN: f32 = 0.1;
pub const RATIO_MAX: f32 = 0.9;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum LayoutNode {
    Leaf { pane: PaneId },
    Split { dir: SplitDir, ratio: f32, first: Box<LayoutNode>, second: Box<LayoutNode> },
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SessionLayout { pub session_id: SessionId, pub root: LayoutNode }

#[derive(Debug, thiserror::Error)]
pub enum LayoutError {
    #[error("pane {0} not found")] PaneNotFound(PaneId),
    #[error("pane {0} is not a leaf")] NotALeaf(PaneId),
    #[error("ratio {0} out of range")] RatioOutOfRange(f32),
    #[error("cannot close last pane")] LastPane,
}
impl SessionLayout {
    pub fn single(session_id: SessionId, pane: PaneId) -> Self;
    pub fn split(&mut self, at: PaneId, dir: SplitDir, new_pane: PaneId, ratio: f32) -> Result<(), LayoutError>;
    pub fn close(&mut self, pane: PaneId) -> Result<(), LayoutError>;   // LastPane вместо пустого дерева
    pub fn set_ratio(&mut self, at: PaneId, ratio: f32) -> Result<(), LayoutError>;
    pub fn panes(&self) -> Vec<PaneId>;          // порядок: слева-направо / сверху-вниз
    pub fn contains(&self, pane: PaneId) -> bool;
}

// ---- снимок для фронта -------------------------------------------------
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WorkspaceSnapshot { pub contract_version: u16, pub generated_at_ms: i64,
                               pub projects: Vec<Project>, pub sessions: Vec<Session>,
                               pub subagents: Vec<Subagent>, pub tabs: Vec<Tab>,
                               pub layouts: Vec<SessionLayout>, pub health: Health }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum DaemonHealth { Down, Starting, Ready { pid: u32, panes: u32 }, Unresponsive }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum RpcHealth { Disabled, Connecting, Ready { server_version: String }, Degraded { reason: String } }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Health { pub daemon: DaemonHealth, pub rpc: RpcHealth, pub warnings: Vec<String> }

// ---- ошибки на границе UI ---------------------------------------------
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProblemCode { DaemonDown, DaemonProtocol, PaneNotFound, SpawnFailed, LeaseConflict,
                       RpcUnavailable, RpcConflict, RpcExperimentalUnavailable, StoreUnavailable,
                       NotFound, Io, Internal }
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Problem { pub code: ProblemCode, pub message: String, pub retryable: bool,
                     pub detail: Option<String> }
impl std::fmt::Display for Problem;
impl std::error::Error for Problem {}

// ---- запуск сессии -----------------------------------------------------
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum OpenMode { Resume { session_id: SessionId }, Continue { cwd: String }, New { cwd: String } }

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PtySpec { pub program: String, pub args: Vec<String>, pub cwd: String,
                     pub env: Vec<(String, String)>, pub rows: u16, pub cols: u16,
                     pub detach: bool }

#[derive(Clone, Debug, Default)]
pub struct PtyExtra { pub vibe_bin: std::path::PathBuf, pub trust: bool,
                      pub worktree: Option<String>, pub add_dirs: Vec<String>,
                      pub approval_policy: Option<String>, pub model: Option<String> }

impl PtySpec {
    /// NEEDS-SPIKE SP-3: форма resume. До закрытия спайка разрешена единственная реализация:
    /// Resume => args == ["--resume", id]; Continue => ["-c"]; New => [].
    pub fn for_mode(mode: &OpenMode, size: (u16, u16), extra: &PtyExtra) -> Result<PtySpec, Problem>;
}
```

**Инварианты модели.** (1) `SessionStatus::Blocked` не может прийти из файлов — только `Osc7501|WindowTitle|ScreenHeuristic` (факт §1, §5.1). (2) `PaneId` — ключ панели, а не процесса: панели одной сессии делят один PTY (И1). (3) `Layout` — только дерево сплитов с `ratio` (И5). (4) `TabKind::is_implemented_v01()` — единственный источник правды для UI о том, что вкладка реальна.

### 4.2. `crates/vs-store` (владелец STORE)

Импортирует: `vs-model`, `serde`, `serde_json`, `thiserror`. Пишет — **никогда**.

```rust
pub struct VibeStore { /* root: PathBuf (…/logs/session), home: PathBuf */ }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LeaseState { Alive, Dead, Unknown }   // Alive = pid есть в /proc и это тот же процесс
#[derive(Clone, Debug)]
pub struct Lease { pub session_id: SessionId, pub process_id: u32,
                   pub acquired_at: String, pub state: LeaseState }

#[derive(Clone, Debug, Default)]
pub struct RawBoard { pub entries: Vec<FileEntry>, pub leases: Vec<Lease>,
                      pub scanned_at_ms: i64, pub warnings: Vec<String> }

#[derive(Clone, Debug)]
pub struct BoardParts { pub projects: Vec<Project>, pub sessions: Vec<Session>,
                        pub subagents: Vec<Subagent>, pub warnings: Vec<String> }

impl VibeStore {
    /// Каталогов не создаёт. Ошибка, если нет ~/.vibe/logs/session.
    pub fn open(vibe_home: &std::path::Path) -> Result<Self, StoreError>;
    pub fn scan(&self) -> Result<RawBoard, StoreError>;               // все unified/*/listing-summary.json
    pub fn read_summary(&self, id: &SessionId) -> Result<Option<FileEntry>, StoreError>;
    pub fn read_meta(&self, id: &SessionId) -> Result<Option<MetaFile>, StoreError>;   // только корни
    pub fn read_subagents_closed(&self, id: &SessionId) -> Result<Vec<SubagentClosed>, StoreError>;
    pub fn leases(&self) -> Result<Vec<Lease>, StoreError>;
    pub fn lease_for(&self, id: &SessionId) -> Option<Lease>;
}

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("vibe home not found: {0}")] HomeNotFound(std::path::PathBuf),
    #[error("io {path}: {source}")] Io { path: std::path::PathBuf, source: std::io::Error },
    #[error("json {path}: {source}")] Json { path: std::path::PathBuf, source: serde_json::Error },
    #[error("unsupported summary_version {found}")] UnsupportedSummaryVersion { found: u32 },
}

/// Чистое преобразование файлов в модель. Про вкладки/раскладку/Health не знает — это CORE.
pub fn build_board(board: &RawBoard, now_ms: i64) -> BoardParts;
```

**Инварианты STORE.** (1) `build_board` никогда не порождает `Blocked` — только `Idle | Running | Failed` (факт §1). (2) Проект = `metadata.cwd`; дети (`depth == 1`) не попадают в `Project::session_ids`, только в `Session::subagent_ids` родителя (И2). (3) `meta.json::child_sessions` **не** источник детей — в факте он пуст; дети = каталоги с `depth==1` + `identity.parent_session_id`. (4) `title == null` → `display_name` из `preview`. (5) `summary_version != 1` — типизированная ошибка, не паника и не «пустая доска».

### 4.3. `crates/vs-termstate` (владелец TERM)

Импортирует: `vs-model`, `vt100`. Наружу байты не эмитит.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProgramStatus { Idle, Working, Done, Error, Blocked(BlockKind) }   // факт §3

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermSignal { ProgramStatus(ProgramStatus), Title(String), Bell }

pub struct TerminalState { /* vt100::Parser + scanner + reducer */ }

impl TerminalState {
    pub fn new(rows: u16, cols: u16) -> Self;
    /// Единственный вход байтов: сканирует OSC и кормит vt100, возвращает сигналы.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<TermSignal>;
    pub fn resize(&mut self, rows: u16, cols: u16);
    pub fn screen_text(&self) -> String;
    pub fn snapshot(&self, budget_bytes: usize) -> Snapshot;
    pub fn observed(&self) -> Option<ObservedStatus>;
    pub fn title(&self) -> Option<&str>;
}

#[derive(Clone, Debug)]
pub struct Snapshot { pub ansi: Vec<u8>, pub rows: u16, pub cols: u16,
                      pub truncated: bool, pub reason: Option<SnapshotGap> }
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SnapshotGap { BudgetExceeded, NoParser }

pub fn parse_osc7501(payload: &[u8]) -> Option<ProgramStatus>;    // "state=working:app=vibe:msg=<base64>"
pub fn parse_osc0_title(payload: &str) -> Option<ProgramStatus>;  // "Vibe" | ">> Vibe" | "? Vibe"
```

**Инварианты TERM.** (1) `feed` **никогда** не пишет в PTY: на `ESC]7501;?` — только запись факта в лог (факт §3, ADR-0004). (2) Приоритет: `Osc7501` > `WindowTitle` (применяется только если 7501 не приходил ≥5 с) > `ScreenHeuristic`; `OSC 133` в цепочке **нет** — vibe его не эмитит (факт §3). (3) `ObservedStatus::source` обязателен: UI показывает маркер «эвристика» при `heuristic() == true`. (4) `msg` из 7501 — base64; битая строка не роняет пайплайн. (5) `snapshot` уважает бюджет и честно ставит `truncated`.

### 4.4. `crates/vs-pty` (владелец PTY)

Импортирует: `vs-model` (для совместимости полей `PtySpec`), `portable-pty`, `nix`. API намеренно синхронный — демон оборачивает его в потоки, тесты проще.

```rust
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TermSize { pub rows: u16, pub cols: u16 }

#[derive(Clone, Debug)]
pub enum Detach { None, Setsid, SystemdScope { unit: String } }   // SystemdScope: NEEDS-SPIKE SP-2

#[derive(Clone, Debug)]
pub struct PtyConfig { pub program: String, pub args: Vec<String>, pub cwd: std::path::PathBuf,
                       pub env: Vec<(String, String)>, pub size: TermSize, pub detach: Detach }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExitInfo { pub code: Option<i32>, pub signal: Option<i32> }

pub struct PtyProcess { /* … */ }
impl PtyProcess {
    pub fn spawn(cfg: PtyConfig) -> Result<Self, PtyError>;
    pub fn pid(&self) -> u32;                                       // pid непосредственного ребёнка
    pub fn take_reader(&mut self) -> Result<Box<dyn std::io::Read + Send>, PtyError>;
    pub fn writer(&self) -> Result<Box<dyn std::io::Write + Send>, PtyError>;
    pub fn resize(&self, size: TermSize) -> Result<(), PtyError>;    // TIOCSWINSZ => SIGWINCH
    pub fn kill(&mut self) -> Result<(), PtyError>;
    pub fn try_wait(&mut self) -> Result<Option<ExitInfo>, PtyError>;
    pub fn wait_blocking(self) -> ExitInfo;
}

#[derive(Debug, thiserror::Error)]
pub enum PtyError {
    #[error("spawn {program}: {source}")] Spawn { program: String, source: std::io::Error },
    #[error(transparent)] Io(#[from] std::io::Error),
    #[error("not supported: {0}")] NotSupported(&'static str),
    #[error("already closed")] AlreadyClosed,
}
```

**Инварианты PTY.** Читатель отдаёт **сырые байты**, ничего не фильтруя (OSC режет TERM). `PtyConfig.env` — полный набор (`TERM=xterm-256color`, `COLORTERM=truecolor`), из окружения UI наследуются только `HOME`, `PATH`, `XDG_*`, `VIBE_*`. По умолчанию `Detach::Setsid` (SP-2: демон важнее, но setsid бесплатен).

### 4.5. `crates/vs-ipc` (владелец IPC) — единственная точка формата кадров

Импортирует: `vs-model`, `vs-pty` (`PtySpec`), `serde_json`, `tokio`.

```rust
pub const MAGIC: u8 = 0x76;                 // 'v'
pub const PROTOCOL_VERSION: u8 = 1;
pub const MAX_FRAME: u32 = 8 * 1024 * 1024;
pub const CHUNK: usize = 48 * 1024;         // размер чанка как у референса (факт §4), формат — свой

#[repr(u8)]
pub enum Op {
    Hello = 0x01, HelloOk = 0x02,
    CreatePane = 0x10, CreatePaneOk = 0x11, Write = 0x12, Resize = 0x13, Close = 0x14,
    Ack = 0x15, Snapshot = 0x16, ListPanes = 0x17,
    PaneData = 0x20, PaneExited = 0x21, PaneStatus = 0x22, SnapshotOk = 0x23,
    PanesList = 0x24, Paused = 0x25,
    Ping = 0x30, Pong = 0x31, Error = 0x7f,
}

pub struct Frame<'a> { pub op: Op, pub key: u32, pub payload: std::borrow::Cow<'a, [u8]> }
pub struct FrameOwned { pub op: Op, pub key: u32, pub payload: Vec<u8> }

pub fn encode(f: &Frame<'_>, out: &mut Vec<u8>);
/// None = кадр неполный, нужен ещё байт. Ошибки: magic, version, oversize.
pub fn decode(buf: &mut &[u8]) -> Result<Option<FrameOwned>, IpcError>;

pub struct CreditWindow { /* start 512 KiB, max 2 MiB, ack_every 192 KiB */ }
impl CreditWindow {
    pub fn new() -> Self;
    pub fn on_sent(&mut self, n: usize) -> SendDecision;
    pub fn on_ack(&mut self, n: usize);
    pub fn on_paused(&mut self, dropped_bytes: u64);
}
pub enum SendDecision { Continue, Pause, DropOldest }

pub enum Request { CreatePane { session_id: SessionId, spec: PtySpec },
                   Write { pane: PaneId, bytes: Vec<u8> },
                   Resize { pane: PaneId, rows: u16, cols: u16 },
                   Close { pane: PaneId },
                   Snapshot { pane: PaneId },
                   ListPanes,
                   Ack { pane: PaneId, bytes: u32 } }

pub enum Response { PaneCreated { pane: PaneId },
                    Snapshot { snapshot: vs_termstate::Snapshot },
                    Panes(Vec<PaneInfo>), Ok }

pub enum Event { PaneData { pane: PaneId, seq: u32, bytes: Vec<u8> },
                 PaneStatus { pane: PaneId, session_id: SessionId, status: ObservedStatus },
                 PaneExited { pane: PaneId, exit: ExitInfo },
                 Paused { pane: PaneId, dropped_bytes: u64 },
                 Problem(Problem) }

pub struct PaneInfo { pub pane: PaneId, pub session_id: SessionId, pub pid: u32,
                      pub rows: u16, pub cols: u16, pub alive: bool }
pub struct PidRecord { pub pid: u32, pub linux_start_ticks: u64, pub boot_id: String, pub protocol: u8 }

pub struct DaemonClient;
impl DaemonClient {
    pub fn connect(socket: &std::path::Path, token: &str) -> Result<Self, IpcError>;
    pub fn call(&mut self, req: Request, timeout: std::time::Duration) -> Result<Response, IpcError>;
    pub fn events(&self) -> tokio::sync::broadcast::Receiver<Event>;
    pub fn close(self);
}

pub struct DaemonLauncher { pub socket_path: std::path::PathBuf, pub token_path: std::path::PathBuf,
                            pub bin_path: std::path::PathBuf, pub log_path: std::path::PathBuf }
impl DaemonLauncher {
    pub fn ensure_running(&self, timeout: std::time::Duration) -> Result<DaemonClient, IpcError>;
    pub fn pid_record(&self) -> Option<PidRecord>;
    pub fn shutdown(&self) -> Result<(), IpcError>;
}

#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    #[error(transparent)] Io(#[from] std::io::Error),
    #[error("protocol: {0}")] Protocol(String),
    #[error("frame oversize {0}")] Oversize(u32),
    #[error("timeout")] Timeout,
    #[error("daemon down")] DaemonDown,
    #[error("unauthorized")] Unauthorized,
    #[error("remote {code}: {message}")] Remote { code: String, message: String },
}
```

**Формат кадра (обязателен к соблюдению буквально):** `magic u8, version u8, op u8, flags u8, key u32 LE, len u32 LE, payload[len]`. Контрольные кадры (`key`) — JSON UTF-8; `PaneData`/`Write` — сырые байты. `key` панели = `(tab << 16) | leaf`. Сокет и токен — в `$XDG_RUNTIME_DIR/vibe-shell/` с правами `0600`; токен обязателен в `Hello`, иначе `Error{code:"unauthorized"}` и закрытие. Изменение чисел/opcodes — только с bump `PROTOCOL_VERSION` и записью в changelog.

### 4.6. `crates/vs-daemon` (владелец DAEMON) — bin `vsd`

Импортирует: `vs-ipc`, `vs-pty`, `vs-termstate`, `vs-model`.

```rust
pub struct DaemonConfig {
    pub socket_path: std::path::PathBuf, pub token_path: std::path::PathBuf,
    pub vibe_bin: std::path::PathBuf, pub log_path: std::path::PathBuf,
    pub snapshot_budget_bytes: usize,      // default 2 MiB
    pub systemd_scope: bool,               // NEEDS-SPIKE SP-2
    pub idle_exit_secs: u64,               // default 1800: выход, если нет клиентов и живых панелей
}
pub fn run(cfg: DaemonConfig) -> Result<(), DaemonError>;
```

**Инварианты DAEMON.** (1) PTY живёт вне UI-процесса: отключение клиента **не** убивает панель (DoD-5). (2) Один поток-читатель на панель; запись — под мьютексом. (3) Панель без клиента продолжает наполнять `TerminalState`; `Snapshot` доступен в любой момент, бюджет 2 MiB с честным `truncated`. (4) `PaneStatus` дедуплицируется по `(status, source)`. (5) При `systemd_scope=true` — попытка транзиентного юнита на панель с `OOMPolicy=continue`; при недоступности — `Detach::Setsid` + строка в `warnings` (риск R-1).

### 4.7. `crates/vs-rpc` (владелец RPC)

Импортирует: `vs-model`, `serde_json`, `tokio`. Только методы из факта §2.

```rust
pub struct AppServerConfig { pub bin: std::path::PathBuf, pub args: Vec<String>,
                             pub env: Vec<(String, String)> }
pub struct ClientInfo { pub name: String, pub version: String }
pub struct ServerInfo { pub name: String, pub version: String, pub process_id: u32,
                        pub platform_credentials: bool }
pub struct ParamIssue { pub path: Vec<String>, pub message: String }

pub struct AppServerClient;
impl AppServerClient {
    pub async fn spawn(cfg: AppServerConfig) -> Result<Self, RpcError>;
    /// initialize → дождаться результата → уведомление "initialized".
    /// Без "initialized" любой следующий запрос вернёт not_initialized (факт §2) — это не гонка.
    pub async fn handshake(&mut self, client: ClientInfo) -> Result<ServerInfo, RpcError>;
    pub async fn call(&mut self, method: &str, params: Option<serde_json::Value>)
        -> Result<serde_json::Value, RpcError>;
    pub fn server_info(&self) -> Option<&ServerInfo>;
    pub fn notifications(&self) -> tokio::sync::broadcast::Receiver<serde_json::Value>;

    // Типизированные обёртки — строго по факту §2 «Работает»:
    pub async fn session_list(&mut self, cursor: Option<String>) -> Result<SessionListPage, RpcError>;
    pub async fn lease_subscribe(&mut self) -> Result<Vec<LeaseEntry>, RpcError>;     // {"held":[…]}
    pub async fn states_subscribe(&mut self) -> Result<(), RpcError>;
    pub async fn session_resume(&mut self, id: &SessionId) -> Result<serde_json::Value, RpcError>; // SP-1/SP-5
    pub async fn subagents_read(&mut self, id: &SessionId) -> Result<Vec<Subagent>, RpcError>;      // SP-5
    pub async fn subagents_interrupt(&mut self, parent: &SessionId, child: &SessionId)
        -> Result<(), RpcError>;                                                                    // SP-5
}

pub struct SessionListPage { pub items: Vec<serde_json::Value>, pub next_cursor: Option<String>,
                             pub previous_cursor: Option<String> }
pub struct LeaseEntry { pub session_id: Option<SessionId>, pub raw: serde_json::Value }

#[derive(Debug, thiserror::Error)]
pub enum RpcError {
    #[error(transparent)] Spawn(#[from] std::io::Error),
    #[error("transport: {0}")] Transport(String),
    #[error("server not initialized")] NotInitialized,
    #[error("method not found")] MethodNotFound,
    #[error("invalid params")] InvalidParams { issues: Vec<ParamIssue> },
    #[error("conflict: {message}")] Conflict { message: String },      // код приходит строкой
    #[error("not found: {message}")] NotFound { message: String },
    #[error("server {code}: {message}")] Server { code: String, message: String },
    #[error("decode {method}")] Decode { method: String, #[source] source: serde_json::Error },
    #[error("timeout")] Timeout,
}
```

**Инварианты RPC.** (1) Ошибки приходят со **строковым** `code` → стандартная Rust JSON-RPC библиотека не подходит; `code` парсится как `String` (факт §2). (2) Параметры — camelCase, `extra="forbid"`: лишнее поле = `invalid_params`, поэтому параметры собираются из типизированных структур. (3) `protocol_version` **не существует** — сверяется только `serverInfo.version` (факт §2). (4) `Conflict` — штатное состояние до `session/resume`, маппится в `ProblemCode::RpcConflict`, не в `Internal`. (5) При `RpcMode::Disabled` не делается ни одного вызова.

### 4.8. `crates/vs-core` (владелец CORE) — единственное место склейки

Импортирует: `vs-model`, `vs-store`, `vs-ipc`, `vs-rpc`.

```rust
pub struct CoreConfig { pub vibe_home: std::path::PathBuf, pub state_path: std::path::PathBuf,
                        pub vibe_bin: std::path::PathBuf, pub daemon_socket: std::path::PathBuf,
                        pub daemon_token: std::path::PathBuf,
                        pub daemon_bin: Option<std::path::PathBuf>,
                        pub rpc: RpcMode, pub snapshot_budget_bytes: usize,
                        pub board_refresh_ms: u64, pub now_ms: fn() -> i64 }
pub enum RpcMode { Disabled, Managed { bin: std::path::PathBuf } }   // env VIBE_SHELL_RPC=off -> Disabled

pub struct AppCore;
impl AppCore {
    pub async fn start(cfg: CoreConfig) -> Result<Self, Problem>;
    pub async fn snapshot(&self) -> WorkspaceSnapshot;
    pub fn events(&self) -> tokio::sync::broadcast::Receiver<AppEvent>;

    pub async fn open_session(&self, mode: OpenMode) -> Result<OpenResult, Problem>;
    pub async fn close_pane(&self, pane: PaneId) -> Result<(), Problem>;
    pub async fn pane_write(&self, pane: PaneId, bytes: &[u8]) -> Result<(), Problem>;
    pub async fn pane_resize(&self, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem>;
    pub async fn pane_snapshot(&self, pane: PaneId) -> Result<vs_termstate::Snapshot, Problem>;
    pub async fn pane_ack(&self, pane: PaneId, bytes: u32) -> Result<(), Problem>;

    pub async fn split_pane(&self, at: PaneId, dir: SplitDir, ratio: f32) -> Result<PaneId, Problem>;
    pub async fn set_ratio(&self, at: PaneId, ratio: f32) -> Result<(), Problem>;
    pub async fn tab_add(&self, session_id: &SessionId, kind: TabKind) -> Result<TabId, Problem>;
    pub async fn tab_close(&self, tab: TabId) -> Result<(), Problem>;

    pub async fn set_pin(&self, session_id: &SessionId, pinned: bool) -> Result<(), Problem>;
    pub async fn set_alias(&self, session_id: &SessionId, alias: Option<String>) -> Result<(), Problem>;
    pub async fn set_archived(&self, session_id: &SessionId, archived: bool) -> Result<(), Problem>;

    pub async fn subagent_interrupt(&self, child: &SessionId) -> Result<(), Problem>;
    pub async fn refresh_board(&self) -> Result<(), Problem>;
    pub fn capabilities(&self) -> Capabilities;
    pub async fn shutdown(self);
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OpenResult { pub pane: PaneId, pub session_id: SessionId }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Capabilities { pub can_open_session: bool, pub can_split: bool,
                          pub can_interrupt_subagent: bool, pub can_use_rpc: bool,
                          pub reason: Option<Problem> }

#[derive(Clone, Debug)]
pub enum AppEvent {
    Board(WorkspaceSnapshot),
    Status { session_id: SessionId, status: ObservedStatus },
    PaneData { pane: PaneId, seq: u32, bytes: Vec<u8> },     // APP пересылает как raw в Channel
    PaneExit { pane: PaneId, exit: ExitInfo },
    Subagents { session_id: SessionId, items: Vec<Subagent> },
    Health(Health),
    Problem(Problem),
}
```

**Инварианты CORE.** (1) Единственный владелец `state.json` (вкладки/раскладка/пины/алиасы/архив) — атомарная запись `tmp → rename`, схема `{"schema":1,…}`. (2) `open_session` при `LeaseState::Alive` **чужого** pid отказывает `ProblemCode::LeaseConflict` («сессия занята pid N»); при своём pid — переиспользует панель (риск R-2). (3) `Session.status` = `PaneStatus` демона > файловый > `Unknown`, источник всегда виден. (4) При `DaemonHealth::Down` доска работает из файлов, `open_session` отдаёт `DaemonDown{retryable:true}`. (5) `capabilities()` — единственный источник правды для доступности кнопок в UI (риск R-4).

### 4.9. `apps/desktop/src-tauri` (владелец APP) — пакет `vs-app`

Импортирует: `vs-core`, `vs-model`, `tauri`.

```rust
#[tauri::command] async fn core_snapshot(ctx: State<'_, AppCtx>) -> Result<WorkspaceSnapshot, Problem>;
#[tauri::command] async fn capabilities(ctx: State<'_, AppCtx>) -> Result<Capabilities, Problem>;
#[tauri::command] async fn open_session(ctx: State<'_, AppCtx>, mode: OpenMode) -> Result<OpenResult, Problem>;
#[tauri::command] async fn close_pane(ctx: State<'_, AppCtx>, pane: PaneId) -> Result<(), Problem>;
#[tauri::command] async fn pane_write(ctx: State<'_, AppCtx>, pane: PaneId, data: Vec<u8>) -> Result<(), Problem>;
#[tauri::command] async fn pane_resize(ctx: State<'_, AppCtx>, pane: PaneId, rows: u16, cols: u16) -> Result<(), Problem>;
#[tauri::command] async fn pane_ack(ctx: State<'_, AppCtx>, pane: PaneId, bytes: u32) -> Result<(), Problem>;
#[tauri::command] async fn pane_snapshot(ctx: State<'_, AppCtx>, pane: PaneId) -> Result<SnapshotDto, Problem>;
/// Байты идут не через JSON: Channel<InvokeResponseBody> даёт ArrayBuffer в xterm.js без base64.
#[tauri::command] async fn terminal_stream(ctx: State<'_, AppCtx>, pane: PaneId,
                                          channel: Channel<InvokeResponseBody>) -> Result<(), Problem>;
#[tauri::command] async fn split_pane(ctx: State<'_, AppCtx>, at: PaneId, dir: SplitDir, ratio: f32)
    -> Result<PaneId, Problem>;
#[tauri::command] async fn set_ratio(ctx: State<'_, AppCtx>, at: PaneId, ratio: f32) -> Result<(), Problem>;
#[tauri::command] async fn tab_add(ctx: State<'_, AppCtx>, session_id: SessionId, kind: TabKind)
    -> Result<TabId, Problem>;
#[tauri::command] async fn tab_close(ctx: State<'_, AppCtx>, tab: TabId) -> Result<(), Problem>;
#[tauri::command] async fn set_pin(ctx: State<'_, AppCtx>, session_id: SessionId, pinned: bool) -> Result<(), Problem>;
#[tauri::command] async fn set_alias(ctx: State<'_, AppCtx>, session_id: SessionId, alias: Option<String>)
    -> Result<(), Problem>;
#[tauri::command] async fn subagent_interrupt(ctx: State<'_, AppCtx>, child: SessionId) -> Result<(), Problem>;
/// События только для контроля (данные терминала — каналом):
/// "vs://board", "vs://status", "vs://health", "vs://exit", "vs://subagents"
```

**Инварианты APP.** Одна команда = один вызов `AppCore`, без логики. Разрешённые плагины: `notification`, `single-instance`, `window-state`. Запрещены: `shell`, `fs`, `process`, `http` (ADR-0003). CSP закрывает внешние origin'ы; `devUrl` только в dev.

### 4.10. Фронтенд `apps/desktop/web` (WEB-TERM + WEB-SHELL, `contracts.ts` — ARCH)

```ts
// contracts.ts — зеркало vs-model v1
export const CONTRACT_VERSION = 1;
export interface Identity { kind: 'Root' | 'Subagent'; session_id: string; root_session_id: string;
  parent_session_id: string | null; depth: number }
export interface ObservedStatus { status: SessionStatus; source: StatusSource; at_ms: number }
// serde по умолчанию: externally tagged. Форма фиксируется golden-файлом T03, а не этим комментарием.
export type SessionStatus =
  | 'Unknown' | 'Idle'
  | { Running: { active_turn: string | null } }
  | { Blocked: { kind: 'Permission' | 'Question' } }
  | { Failed: { message: string } }
  | { Exited: { code: number | null; signal: number | null } };
export interface Session { id: string; project_id: string; identity: Identity; title: string | null;
  display_name: string; preview: string; status: ObservedStatus; tokens: Tokens | null;
  context: Tokens | null; meta: SessionMeta; pinned: boolean; archived: boolean;
  subagent_ids: string[]; created_at_ms: number; updated_at_ms: number }
// … Project, Subagent, Tab, TabKind, LayoutNode, SessionLayout, WorkspaceSnapshot, Health, Problem
```

Расхождение ловится дважды: golden-тест T03 (Rust) и `scripts/check-contracts.mjs` в `npm run build` (обязательные ключи `WorkspaceSnapshot`). **Важно:** в JSON ключи `snake_case` (как в примерах фактов §1), enum'ы сериализуются тегированно — форма фиксируется golden-файлом, а не пересказом.

---

## 5. Спайки-предусловия (до зависимого кода)

Каждый спайк — отдельный мини-проект в `spikes/sN/` со своим `main.rs`/скриптом, **записанным выводом** в `spikes/sN/RESULT.md` и вердиктом `GO | PLAN-B`. Спайки не входят в workspace.

| # | Вопрос | Разблокирует | Владелец |
|---|---|---|---|
| SP-1 | Лизинг: `vibe --resume X` в PTY против живого `vibe-app-server`, держащего лиз X (Q1) | T22, T42, T44–T47 (вся Плоскость 2) | SPIKE-A |
| SP-2 | Живучесть PTY при закрытии окна: демон vs `setsid`; доступность `systemd-run --scope` на панель | T11 (`Detach`), T16–T20, T31, DoD-5, R-1 | SPIKE-B |
| SP-3 | Точная форма `vibe --resume <id>` при известном id (и с `--workdir`) | T22, `PtySpec::for_mode`, DoD-2 | SPIKE-C |
| SP-4 | Отдаёт ли `vibe` OSC 7501 в **нашем** PTY; заголовок OSC 0; отсутствие реакции на `]7501;?` | T08–T10, T18, T40, DoD-6 | SPIKE-C |
| SP-5 | JSON-схемы: `session/list` item, `session/lease/subscribe`, `session/states/subscribe`, `session/resume`, `session/subagents/read\|interrupt` | T44–T46 | SPIKE-A |
| SP-6 | Поток 2 МБ/с через PTY→xterm.js: потери байт и fps | T25, T54, R-8 | SPIKE-B |

### 5.1. SP-1. Лизинг PTY ↔ RPC (Q1)

**Как проверить** (`spikes/s1/run.sh`):
1. Найти сессию с живым лизом: `jq -r '.session_id+" "+.process_id' ~/.vibe/logs/session/active/*.lock.json`, сверить с `ps -p <pid>`.
2. Поднять свой `vibe-app-server`: `initialize` → `initialized` → `session/lease/subscribe` (записать `{"held":[…]}`, по факту §2 сейчас `[]`) → `session/resume <id>` (записать ответ или ошибку целиком).
3. В PTY (обёртка из `spikes/s3` или `script -qec`) выполнить `vibe --resume <id>` **той же** сессии: зафиксировать код возврата, первые 4 КБ вывода, изменение `active/<id>.lock.json` (`process_id`, `acquired_at`), реакцию `session/lease/subscribe` и `session/states/subscribe`.
4. Повторить в обратном порядке (сначала PTY, затем RPC-канал).

**Успех (GO).** Поведение задокументировано и одно из двух: (а) обе стороны работают одновременно, лиз не перехватывается, `held` не меняется; (б) вторая сторона получает детерминированный отказ с текстом (`conflict` / `lease held by pid N`) — тогда фиксируем правило «один владелец на сессию» и точный текст ошибки для UI.

**Провал.** Неопределённость (зависания, два лиза, молчаливая перезапись `lock.json`) → **PLAN-B: PTY-only.** Плоскость 2 работает только для сессий **без** живой панели; для сессий с панелью RPC-вызовы запрещены в `AppCore` (`ProblemCode::RpcConflict`); доска и вложения — из файлов. Это уже заложено: FR-5 вырезан (§2).

### 5.2. SP-2. Живучесть PTY при закрытии окна

**Как проверить.** Две конфигурации на `bash -ic 'echo hi; sleep 600'`, затем повтор на `vibe --resume`:
- (A) клиент спавнит PTY, печатает pid ребёнка, получает SIGKILL по себе; далее — `ps` на ребёнка и попытка **второго** клиента прочитать вывод;
- (B) заглушка `vsd` (100 строк) держит master FD, клиент подключается к сокету, отключается, подключается снова и запрашивает снапшот.
Дополнительно: `systemd-run --user --scope -p OOMPolicy=continue --unit vs-pane-test true` — доступно ли (код возврата, наличие `systemd --user`).

**Успех (GO).** (B): после `kill -9` клиента ребёнок жив, второй клиент получает `Snapshot` ≥ последних 20 строк, `PaneExited` не приходит. (A) документирует, что `setsid` спасает **процесс**, но не поток (master FD умирает вместе с клиентом) — это и есть обоснование демона (ADR-0001). Отдельным пунктом фиксируется доступность `systemd-run --scope` для R-1.

**Провал.** Демон нестабилен (рвётся сокет, теряются панели) → **PLAN-B:** PTY в процессе Tauri + `Detach::Setsid`; при закрытии окна процесс жив (`pgrep`), но экран теряется; в UI вместо восстановления — кнопка «переподключиться через `--resume`». DoD-5 переформулируется на «процесс жив и резюмируется» — согласовать с заказчиком **до** начала M1.

### 5.3. SP-3. Точная форма `vibe --resume <id>`

**Как проверить.** В PTY с известным `id` из `unified/`: (1) `vibe --resume <id>`; (2) `vibe --resume=<id>`; (3) `vibe --resume` без id (по `--help`: пикер); (4) `vibe --resume <id> --workdir <cwd>` при несовпадении `cwd`; (5) `vibe -c` в каталоге с `continue-pointers/`. Для каждого: код возврата, наличие пикера в первых строках, обновился ли `updatedAt`/mtime `listing-summary.json` **той** сессии (доказывает, что резюмирована именно она), не появился ли новый каталог `unified/*`.

**Успех (GO).** Форма `["--resume", "<id>"]` резюмирует ровно указанную сессию без пикера, новый каталог не создаётся, `updatedAt` растёт. `PtySpec::for_mode` фиксируется юнит-тестом на argv.

**Провал.** Нужна другая форма (например обязателен `--workdir` или id с префиксом) → правится **только** `PtySpec::for_mode` + тест; остальной код не меняется. Если программно резюмировать нельзя вовсе → **PLAN-B:** открывать `vibe` в `cwd` папки и показывать пользователю штатный пикер (честная деградация), сессия помечается «требует ручного выбора», DoD-2 переформулируется.

### 5.4. SP-4. OSC 7501 в нашем PTY

**Как проверить** (`spikes/s4`): спавн `vibe --resume <id>` в PTY, лог всех байт в файл + hexdump; ждать `state=idle`, отправить `/help`, ждать `working`→`done`; вызвать approval-сценарий и искать `blocked:kind=permission|question`; проверить, что мы **не** отправляем `ESC]7501;?` и заголовок остаётся `Vibe`/`>> Vibe` (факт §3: после ответа декорация пропадает); замерить, как долго живёт последний статус (дедуп `last_report`).

**Успех (GO).** В нашем PTY есть `ESC]7501;state=idle:app=vibe ESC\`, переходы working/done, `blocked:kind=permission` при реальном аппруве; `ESC]0;…` меняется на `>> Vibe`; ни одного байта-ответа на `]7501;?` в лог не уходит.

**Провал.** 7501 не приходит или фрагментируется так, что режется → **PLAN-B:** статус из OSC 0 + regex-правила (`↑↓ navigate`, `› 1.`, брайлевский спиннер — факт §3); все такие статусы несут `StatusSource::WindowTitle|ScreenHeuristic` и маркер «эвристика» в UI; DoD-6 проверяется по заголовку.

### 5.5. SP-5. Схемы RPC

**Как проверить** (`spikes/s5`): для `initialize`/`initialized` + пяти методов сохранить пары «запрос → ответ» в `spikes/s5/schemas/*.json`: `session/list` (item целиком, курсоры), `session/lease/subscribe`, `session/states/subscribe` (форма уведомлений), `session/resume` (params + результат + ошибки `conflict`/`not_found`), `session/subagents/read|wait|interrupt` (на сессии с детьми, например `ad589cf8-…`). Если удастся — выгрузить `Model.model_json_schema()` из `vibe/app_server/protocol.py` для этих методов.

**Успех (GO).** Схемы зафиксированы; `Subagent` собирается из `subagents/read` (`model`, `costUsd`, `steps`, `status`, `sessionDir`); типизированные обёртки компилируются и проходят тест на записанных ответах.

**Провал.** Экспериментальные методы меняются/отсутствуют → **PLAN-B:** вложения только из файлов (`FilesOnly`), `cost_usd/model/steps = None`, `interrupt` скрыт (`ProblemCode::RpcExperimentalUnavailable`).

### 5.6. SP-6. Поток 2 МБ/с в webview

**Как проверить** (`spikes/s6`): панель с `bash -c 'yes | head -c 50000000'`; считать байты, отправленные демоном, байты в колбэке `xterm.write`, длительность, число `Paused`; прогнать в `--release`.

**Успех (GO).** ≥99% байт, UI не «залипает», `Paused` ≤1 на прогон.

**Провал.** Потери/лаг → **PLAN-B:** `CHUNK` 16 KiB, `SendDecision::Pause` + `DropOldest` и явный индикатор «поток урезан»; логика не страдает — она на бэкенд-`vt100`, теряется только визуальная точность.

---

## 6. Майлстоуны

Обозначения: ⚑ — задача параллелизуема в момент старта майлстоуна. Сроков нет, есть порядок и зависимости.

### M0 — вертикальный срез на реальных данных (файлы + PTY)

**Цель.** Из `~/.vibe` строится дерево папок/сессий; по клику открывается **живой** TUI vibe в PTY; статус обновляется по OSC 7501. RPC не используется вообще: он недоступен до `session/resume` (факт §2), а сосуществование с PTY не подтверждено (SP-1). M0 обязан работать на файлах и PTY.

**Задачи:** T01–T27. Предусловия: SP-3, SP-4 (старт SP-1/SP-2 параллельно).
**Gate M0:** `cargo test --workspace` + `./scripts/m0-check.sh` + `./scripts/check-vibe-untouched.sh`; вручную DoD-1..DoD-4.
**Что блокирует:** ничего не блокирует старт M1, но DoD-5 требует SP-2.

### M1 — «окно с деревом и живым терминалом», переживающее перезапуск

**Цель.** Заказчик уже работает: дерево, вкладки, сплиты, восстановление экрана, пины/алиасы/фильтры, появляется `state.json`.
**Задачи:** T28–T36.
**Gate M1:** `cargo test --workspace` + `./scripts/m1-check.sh` (включая `kill -9 vsd` и перезапуск UI) + DoD-1..DoD-5.
**Что блокирует M2:** T33 (таб-стрип и сплиты) — основа для «открыть вложение в соседней панели».

### M2 — вложения, лизы, `blocked`

**Цель.** Субагенты как вложения сессии (И2/И3), честная индикация «ждёт ответа», видимый конфликт лизов.
**Задачи:** T37–T43.
**Gate M2:** `cargo test --workspace` + `./scripts/m2-check.sh` + DoD-6, DoD-7 (файловый режим). Тест на 48 детях родителя `ad589cf8-…`: панель не деградирует.
**Что блокирует M3:** стабильные DTO `Session`/`Subagent`, на которые накладываются RPC-данные.

### M3 — плоскость управления (RPC) за флагом

**Цель.** Клиент app-server с честным handshake; `session/list` сверяется с файлами; при `Disabled`/`conflict` — баннер и деградация; вложения получают модель/стоимость и `interrupt` — только если SP-1 и SP-5 дали GO.
**Задачи:** T44–T49.
**Gate M3:** `cargo test --workspace` + `./scripts/m3-check.sh` + `VIBE_SHELL_LIVE_RPC=1 cargo test -p vs-rpc -p vs-core` + DoD-7 (полный).
**Что блокирует M4:** `Health`/`Capabilities` — их используют палитра и уведомления.

### M4 — полировка и поставка

**Цель.** Палитра `Mod+K` с `allowInTerminal`, уведомления, упаковка `.deb`/AppImage, perf-гейты, документация, crash-recovery демона.
**Задачи:** T50–T56.
**Gate M4 (релизный):** `./scripts/dod.sh` (все 8 пунктов §1) + `cargo test --workspace --release` + `clippy -D warnings` + `.deb` ≤25 МБ + RSS ≤150 МБ.

---

## 7. Доска задач

Формат: `ID | задача | крейт/каталог | владелец | зависит | приёмка (команда) | нельзя ломать`. «Приёмка» — команда, которую владелец копирует в отчёт; тесты лежат в самом крейте.

### M0

| ID | Задача | Крейт/каталог | Владелец | Зависит | Приёмка | Нельзя ломать |
|---|---|---|---|---|---|---|
| T01 ⚑ | Скелет `vs-model`: `CONTRACT_VERSION`, `SessionId`, `ProjectId`, `TabId`, `PaneId`, `Identity`, `IdentityKind`, `Tokens`, `SessionMeta`, `SessionStatus`, `BlockKind`, `StatusSource`, `ObservedStatus`, `Problem`, `ProblemCode`, `OpenMode`, `PtySpec`, `PtyExtra`. Только типы + serde | `crates/vs-model/` | MODEL | — | `cargo test -p vs-model` — `PaneId` roundtrip `Display/FromStr`; `PtySpec::for_mode(Resume)` даёт `argv == ["--resume", id]`; `ObservedStatus::is_blocked` | Имена и поля — из §4.1; никакого I/O |
| T02 ⚑ | `LayoutNode`/`SessionLayout`: `single/split/close/set_ratio/panes/contains` + `LayoutError` (И5) | `crates/vs-model/src/layout.rs` | MODEL | T01 | `cargo test -p vs-model layout::` — 8 кейсов: сплит корня, вложенный сплит, схлопывание родителя при закрытии leaf, `LastPane`, ratio out of range | Сигнатуры §4.1; типы T01 не менять |
| T03 ⚑ | DTO-снимок: `WorkspaceSnapshot`, `Project`, `Session`, `Subagent`, `SubagentState`, `SubagentSource`, `Tab`, `TabKind`, `Health`, `DaemonHealth`, `RpcHealth` + golden-JSON `tests/golden/workspace_snapshot.json` | `crates/vs-model/` | MODEL | T01 | `cargo test -p vs-model golden` — сериализация совпадает с golden; `TabKind::is_implemented_v01()` истинно только для Terminal/Subagents | Ключи и форма enum'ов фиксируются golden-файлом |
| T04 | `VibeStore::open/scan/read_summary` + `FileEntry` + `UnsupportedSummaryVersion`; файлы открываются read-only | `crates/vs-store/src/summary.rs` | STORE | T01, T03 | `cargo test -p vs-store summary::` на `tests/fixtures/vibe/listing-summary.*.json`; `VIBE_SHELL_LIVE=1 cargo test -p vs-store live_scan` читает реальный `~/.vibe` | Ни записи, ни создания каталогов, ни чтения `journal/` |
| T05 | Лизы: `active/*.lock.json` → `LeaseState::{Alive,Dead,Unknown}` по `/proc/<pid>` и `cmdline` | `crates/vs-store/src/lease.rs` | STORE | T04 | `cargo test -p vs-store lease::` — фикстуры: живой pid, мёртвый pid, пустой `lock.json` | `lock.json` не менять; неизвестность = `Unknown`, не `Dead` |
| T06 | `meta.json` (корни) + `subagents-closed.jsonl` + обнаружение детей по `depth==1`; `child_sessions` не используется | `crates/vs-store/src/meta.rs` | STORE | T04 | `cargo test -p vs-store meta:: subagents_closed::` | И2/И3: дети не попадают в проекты |
| T07 | `build_board(&RawBoard, now_ms) -> BoardParts`: проекты по `metadata.cwd`, сортировки, счётчики, `display_name` из `preview`, статусы только Idle/Running/Failed | `crates/vs-store/src/board.rs` | STORE | T03, T04, T06 | `cargo test -p vs-store board::` — тест `never_blocked` на всех фикстурах; проект `/home/besyak` содержит 5 корней (реальные данные) | Инварианты §4.2 (1)–(4) |
| T08 ⚑ | OSC-сканер: `parse_osc7501`, `parse_osc0_title`, инкрементальный поиск `ESC]…` через границы чанков, игнор OSC 11/4; `OSC 133` отсутствует | `crates/vs-termstate/src/osc.rs` | TERM | T01 | `cargo test -p vs-termstate osc::` — фикстура `osc7501.bytes`, разрез на 1-байтовые чанки даёт те же сигналы | Не отдавать байты наружу; не отвечать на `]7501;?` |
| T09 | `TerminalState`: feed/resize/`screen_text`/`snapshot(budget)` + `SnapshotGap` | `crates/vs-termstate/src/screen.rs` | TERM | T08 | `cargo test -p vs-termstate screen::` — `vibe-frames.bin` даёт эталонный текст; `snapshot(1024)` → `truncated=true` | Бюджет не превышать; alt-screen не терять |
| T10 | `StatusReducer`: приоритет 7501 > title (если 7501 не было ≥5 с) > regex; дедуп; `Blocked` | `crates/vs-termstate/src/reducer.rs` | TERM | T08 | `cargo test -p vs-termstate reducer::` — прогон `vibe-frames.bin`: idle→working→blocked→idle | Приоритеты по факту §3; источник всегда выставляется |
| T11 ⚑ | `PtyProcess::spawn/writer/kill/try_wait/wait_blocking`, `Detach::{None,Setsid}`, env `TERM=xterm-256color` | `crates/vs-pty/src/lib.rs` | PTY | T01 | `cargo test -p vs-pty spawn::` — `bash -c 'echo ok; exit 7'` даёт `exit.code==Some(7)` и вывод `ok` | Байты не фильтровать; публичный API без tokio |
| T12 | Reader-поток, `take_reader`, `resize` (TIOCSWINSZ→SIGWINCH), поведение на закрытии master | `crates/vs-pty/src/reader.rs` | PTY | T11 | `cargo test -p vs-pty reader::` — после `resize` `bash -c 'trap "echo W" WINCH; sleep 0.3'` печатает `W` | `resize` не блокировать читателем; без busy-wait |
| T13 ⚑ | `Frame`/`encode`/`decode`/`Op`/`MAX_FRAME`/`IpcError` | `crates/vs-ipc/src/frame.rs` | IPC | T01 | `cargo test -p vs-ipc frame::` — roundtrip всех opcodes; неполный кадр → `Ok(None)`; битый magic/oversize → ошибка | Формат §4.5 буквально |
| T14 | `CreditWindow` + `SendDecision` (512 KiB→2 MiB, ack 192 KiB) | `crates/vs-ipc/src/credit.rs` | IPC | T13 | `cargo test -p vs-ipc credit::` — границы: ровно на ack, превышение max → `Pause`, затем `DropOldest` | Параметры окон из docs/03 §4 |
| T15 | `DaemonClient`/`DaemonLauncher`/`PidRecord`/`Hello` с токеном; реконнект 3×500 мс | `crates/vs-ipc/src/client.rs` | IPC | T13, T14 | `cargo test -p vs-ipc client::` против заглушки-сервера: Hello, `Unauthorized` без токена, `Timeout` при молчании | Токен обязателен; `key` панели по §4.5 |
| T16 | `vsd`: CLI (`--socket --token-file --vibe-bin --log --foreground`), Unix-socket `0600`, auth, `PidRecord` (`pid`, `linux_start_ticks`, `boot_id`), лог | `crates/vs-daemon/src/main.rs` | DAEMON | T15 | `cargo run -p vs-daemon -- --self-check` печатает pid/protocol и выходит 0; `cargo test -p vs-daemon socket::` | Второй экземпляр на тот же сокет не стартует |
| T17 | Реестр панелей: `CreatePane/Write/Resize/Close`, поток-читатель на панель, `PaneData`/`PaneExited` | `crates/vs-daemon/src/panes.rs` | DAEMON | T12, T16 | `cargo test -p vs-daemon panes::` — панель `bash`, `echo hi\n` → в `PaneData` есть `hi`; `Close` → `PaneExited` | Паники при закрытии нет: всё через `Problem` |
| T18 | Интеграция `TerminalState`: `PaneStatus` из reducer, дедуп, `session_id` в событии | `crates/vs-daemon/src/status.rs` | DAEMON | T10, T17 | `cargo test -p vs-daemon status::` — байты `ESC]7501;state=blocked:kind=permission` дают ровно один `PaneStatus{Blocked}` | `feed` вызывается до fanout (байты не теряются) |
| T19 | Батчинг вывода ≤48 KiB + кредиты/`Paused`/`DropOldest` с `dropped_bytes` | `crates/vs-daemon/src/pump.rs` | DAEMON | T14, T17 | `cargo test -p vs-daemon pump::` — медленный клиент не растопыривает память (проверка роста внутреннего буфера) | Порядок байт; `seq` монотонен |
| T20 | `Snapshot`/`SnapshotOk`: снапшот панели в любой момент, бюджет 2 MiB, `truncated` | `crates/vs-daemon/src/snapshot.rs` | DAEMON | T09, T17 | `cargo test -p vs-daemon snapshot::` — `printf 'line%s\n' {1..500}` даёт снапшот с последними строками и верными `rows/cols` | Писателя не блокировать |
| T21 | `AppCore::start/snapshot/events` + склейка `BoardParts` + `Health{DaemonHealth, RpcHealth::Disabled}` | `crates/vs-core/src/lib.rs` | CORE | T07, T18, T19 | `cargo test -p vs-core snapshot::` на фикстурах: снимок содержит 4 папки и 10 сессий из `tests/fixtures/vibe/harvested/` | Единственный владелец склейки; файлы сам не парсит |
| T22 | `open_session/close_pane/pane_write/pane_resize` + `LeaseConflict`-гейт + маппинг в `Problem` | `crates/vs-core/src/terminal.rs` | CORE | T21, SP-1, SP-3 | `VIBE_SHELL_LIVE=1 cargo test -p vs-core open_session_live` — реальный `vibe --resume`, `updatedAt` сессии растёт | argv только из `PtySpec::for_mode` (SP-3) |
| T23 | Tauri-крейт `vs-app`: команды §4.9, `terminal_stream` через `Channel<InvokeResponseBody>`, мост `vs://*`, `tauri.conf.json`, CSP | `apps/desktop/src-tauri/` | APP | T22 | `cargo build -p vs-app`; `npm run dev` — xterm получает первые байты (скриншот в отчёте) | Ни `shell`, ни `fs`; в командах нет логики |
| T24 ⚑ | Фронт-скелет: Vite + TS, `web/src/ipc.ts` (invoke+Channel), `web/src/contracts.ts` (зеркало §4.10), `scripts/check-contracts.mjs` | `apps/desktop/web/` | WEB-TERM; `contracts.ts` — ARCH | T03 | `npm run build` + `node scripts/check-contracts.mjs` на golden-JSON — расхождений нет | Имена команд не менять; UI-фреймворк не добавлять |
| T25 | xterm: mount, `FitAddon`, `onData→pane_write`, приём сырых байт, `pane_ack`, `ResizeObserver`, bracketed paste, фокус | `apps/desktop/web/src/terminal/` | WEB-TERM | T23, T24 | `npm run test:terminal` — склейка чанков и порог ack; ручной ввод в живом TUI | Байты не интерпретировать (vt100 на бэке); дерево не трогать |
| T26 | Дерево `папка → сессии`: `display_name`, превью, статус-точки, счётчики папки, клик → `open_session`, ленивое раскрытие | `apps/desktop/web/src/shell/tree.ts` | WEB-SHELL | T21, T24 | `npm run test:shell` на golden-снимке (110 сессий): рендер <100 мс, счётчики верны | И2: детей в дереве папок нет; xterm не импортировать |
| T27 | Фикстуры + гейт: `scripts/harvest-fixtures.sh` (чтение `~/.vibe`, анонимизация cwd/токенов), `scripts/m0-check.sh`, `scripts/check-vibe-untouched.sh` | `tests/fixtures/vibe/`, `scripts/` | ARCH/BUILD | T04, T07 | `./scripts/m0-check.sh` и `./scripts/check-vibe-untouched.sh` печатают OK | В фикстурах нет реальных путей и ключей |

### M1

| ID | Задача | Крейт/каталог | Владелец | Зависит | Приёмка | Нельзя ломать |
|---|---|---|---|---|---|---|
| T28 | `state.json`: `{schema:1, tabs, layouts, pins, aliases, archived, ui}`; атомарная запись tmp+rename; чтение с игнором неизвестных полей | `crates/vs-core/src/state.rs` | CORE | T03 | `cargo test -p vs-core state::` — битый файл и неизвестная схема дают `Problem`, не панику | И6: состояние сессии не храним, только UI-мета |
| T29 | `tab_add/tab_close` + дефолты: всегда `Terminal`, `Subagents` при `subagent_ids.len()>0`; `TabKind` вне v0.1 → заглушка | `crates/vs-core/src/tabs.rs` | CORE | T28, T07 | `cargo test -p vs-core tabs::` — сессия с детьми получает 2 вкладки; закрыть последнюю нельзя | И1: ровно одна `Terminal` на сессию |
| T30 | `split_pane/set_ratio/close_pane` поверх `SessionLayout`; новая панель — представление **той же** сессии | `crates/vs-core/src/layout.rs` | CORE | T02, T28 | `cargo test -p vs-core layout::` — сплит даёт 2 панели с общим `session_id`, новых процессов нет | И1: панель ≠ процесс |
| T31 | Демон: `ListPanes`, `HelloOk{panes}`, реконнект без потери панелей, `close_all` при `idle_exit_secs` | `crates/vs-daemon/src/session_registry.rs` | DAEMON | T20 | `cargo test -p vs-daemon reconnect::` — клиент отключается, панель жива, новый клиент видит её в `PanesList` | DoD-5: клиент не влияет на жизнь панели |
| T32 | Восстановление экрана: `pane_snapshot` → `xterm.write`, индикатор `truncated`, повторный `fit` | `apps/desktop/web/src/terminal/restore.ts` | WEB-TERM | T25, T31 | `npm run test:terminal` — snapshot→restore roundtrip сохраняет буфер | Вывод не дублировать при подписке на живой поток |
| T33 | Таб-стрип + сплиты в DOM: дивайдеры с `ratio`, фокус панели, переключение вкладки не убивает PTY | `apps/desktop/web/src/shell/tabs.ts`, `layout.ts` | WEB-SHELL | T29, T30, T25 | `npm run test:shell` — закрытие вкладки сохраняет панель; drag дивайдера шлёт `pane_resize` с debounce 16 мс | И1/И5; ресайз не чаще 60 Гц |
| T34 | Фильтры/поиск/пины/алиасы/бакеты («ждут вас / работают / готово / неактивны»), поиск по `preview` | `apps/desktop/web/src/shell/filters.ts` | WEB-SHELL | T26, T28 | `npm run test:shell` — на 110 сессиях фильтр «работают» даёт 9 | Не скрывать факты: `blocked` только при живом источнике |
| T35 | Статусбар: модель, `tokenUsage`, `contextUsage`, лиза (`pid`), счётчик `blocked`, версия демона/RPC | `apps/desktop/web/src/shell/statusbar.ts` | WEB-SHELL | T26 | `npm run test:shell` — при `Health::Down` строка «управление недоступно» | Источник статуса виден (маркер «эвристика») |
| T36 | `scripts/m1-check.sh`: сценарий DoD-1..5 (окно, клик, ввод, resize, close/open, `pgrep`, snapshot) | `scripts/` | BUILD | T32–T35 | `./scripts/m1-check.sh` → OK/FAIL по пунктам | Критерии не ослаблять без ревью ARCH |

### M2

| ID | Задача | Крейт/каталог | Владелец | Зависит | Приёмка | Нельзя ломать |
|---|---|---|---|---|---|---|
| T37 | `subagents`: сборка вложений из каталогов детей + `subagents-closed.jsonl` + счётчики; `SubagentSource::FilesOnly` | `crates/vs-store/src/subagents.rs` | STORE | T06, T07 | `cargo test -p vs-store subagents::` — 48 детей из фикстуры; живые `Running`, закрытые `Closed` | `model/costUsd/steps` не выдумывать (в файлах их нет) |
| T38 | `AppCore`: `subagent_ids` в сессии, «открыть вложение в соседней панели», `subagent_interrupt` → `RpcExperimentalUnavailable` при `Disabled` | `crates/vs-core/src/subagents.rs` | CORE | T37, T30 | `cargo test -p vs-core subagents::` — открытие ребёнка создаёт панель с его `session_id` | И4: нет «создать субагента», только открыть/interrupt/wait |
| T39 | Панель вложений: «N вложений», раскрытие, имя/тип/статус, подпись «создаются моделью», кнопки `interrupt`(условно)/`открыть` | `apps/desktop/web/src/shell/subagents.ts` | WEB-SHELL | T38, T33 | `npm run test:shell` — 48 строк рендерятся, узлов DOM <600 | И3: глубина 1, без рекурсии |
| T40 | Регрессия статуса: наборы `blocked:permission`, `blocked:question`, `idle`, `error` из реальных прогонов; 100% распознавание, 0 ложных `working` на простое | `crates/vs-termstate/tests/` | TERM | T10, SP-4 | `cargo test -p vs-termstate regression` | Эвристику не «улучшать» без замера на наборе |
| T41 | UX `blocked`: бейдж, счётчик на папке, клик → фокус в терминал, маркер «эвристика», сброс при `idle` | `apps/desktop/web/src/shell/blocked.ts` | WEB-SHELL | T40, T35 | `npm run test:shell` — переход blocked→idle снимает бейдж за ≤1 кадр | И6: состояние не в UI |
| T42 | Лизы в UI: бейдж «занята pid N», отказ второго PTY с текстом, переиспользование для своего pid | `crates/vs-core/src/lease.rs` | CORE | T05, T22 | `cargo test -p vs-core lease::` — чужой живой pid → `LeaseConflict`, свой → переиспользование панели | Чужой процесс не убивать, лиз не перехватывать |
| T43 | `scripts/m2-check.sh` + харвест живых фикстур (сессия с детьми, blocked-байты) | `scripts/`, `tests/fixtures/vibe/` | BUILD | T37–T42 | `./scripts/m2-check.sh` → OK по DoD-6/7 (файловый режим) | Фикстуры анонимны |

### M3

| ID | Задача | Крейт/каталог | Владелец | Зависит | Приёмка | Нельзя ломать |
|---|---|---|---|---|---|---|
| T44 | Транспорт + handshake: newline-JSON, `initialize`→`initialized`, строковые `code`, `invalid_params.issues`, `serverInfo.version` | `crates/vs-rpc/src/client.rs` | RPC | T01, SP-5 | `cargo test -p vs-rpc handshake` — фейковый сервер воспроизводит `not_initialized`, затем успех; `VIBE_SHELL_LIVE_RPC=1 cargo test -p vs-rpc live_handshake` | Пачку до ответа `initialize` не слать; `protocol_version` не ждать |
| T45 | `session_list`, `lease_subscribe`, `states_subscribe` + маппинг в модель, пагинация курсором | `crates/vs-rpc/src/sessions.rs` | RPC | T44 | `cargo test -p vs-rpc sessions` на ответах SP-5; live-тест сверяет число сессий с файлами | Только методы факта §2 |
| T46 | `subagents_read/wait/interrupt` за флагом `experimental`; слияние `FilesAndRpc`, при ошибке — `FilesOnly` без падения | `crates/vs-rpc/src/subagents.rs` | RPC | T44, SP-5 | `cargo test -p vs-rpc subagents` (записанные ответы) + live на сессии с детьми | Экспериментальные методы никогда не блокируют UI |
| T47 | RPC-надзор: `RpcHealth`, деградация при `not_initialized`/`conflict`, reconnect с backoff, cross-check списка сессий (приоритет файлов) | `crates/vs-core/src/rpc_supervisor.rs` | CORE | T45 | `cargo test -p vs-core rpc_supervisor::` — при `Conflict` доска жива, `Health::Degraded` содержит причину | Файлы — источник истины для карточки |
| T48 | Health-баннер и версия сервера в UI, маркер «эвристика», индикатор RPC в статусбаре | `apps/desktop/web/src/shell/health.ts` | WEB-SHELL | T47 | `npm run test:shell` — три состояния: `Disabled`, `Ready`, `Degraded` | Не показывать «готово» без подтверждения RPC |
| T49 | `scripts/m3-check.sh` (с `VIBE_SHELL_LIVE_RPC=1`) и живой прогон против `vibe-app-server` | `scripts/` | BUILD | T44–T48 | `./scripts/m3-check.sh` → OK; без `vibe` — SKIP с кодом 0 | Гейт не требует сети |

### M4

| ID | Задача | Крейт/каталог | Владелец | Зависит | Приёмка | Нельзя ломать |
|---|---|---|---|---|---|---|
| T50 | Палитра `Mod+K` + реестр действий с `allowInTerminal`; без `Ctrl`-конфликтов с TUI | `apps/desktop/web/src/shell/palette.ts` | WEB-SHELL | T33, T41 | `npm run test:shell` — при фокусе в терминале `Mod+K` открывает палитру, `Ctrl+W` доходит до PTY | Ни один хоткей не перехватывается при `allowInTerminal:false` |
| T51 | Уведомления при `blocked` (`tauri-plugin-notification`) + бейдж в трее; opt-in, без внешних endpoint'ов | `apps/desktop/src-tauri/` | APP | T41 | `cargo run -p vs-app` + approval-промпт → уведомление; повтор ≤1 на сессию | Телеметрия выключена; уведомления опциональны |
| T52 | Crash-recovery: `kill -9 vsd` → UI переподключается, осиротевшие панели помечаются `unowned`, `open_session` даёт `--resume` | `crates/vs-daemon/src/recovery.rs` | DAEMON | T31 | `cargo test -p vs-daemon recovery::`; `./scripts/m1-check.sh --crash` | Осиротевший процесс не остаётся без записи в логе |
| T53 | Упаковка `.deb`/AppImage + иконки + проверка размера ≤25 МБ | `scripts/pack-deb.sh`, `apps/desktop/src-tauri/` | BUILD | T23 | `./scripts/pack-deb.sh` → артефакт, `du -h` ≤25 МБ | Webview-зависимости в дистрибутив не тянуть |
| T54 | Perf-скрипты: `mem-check.sh` (10 панелей, RSS), `input-latency.sh` (p95 ≤30 мс), `stream-check.sh` (50 МБ, потери ≤1%) | `scripts/` | BUILD | T25, SP-6 | `./scripts/mem-check.sh && ./scripts/stream-check.sh` → OK | Пороги не ослаблять |
| T55 | Документация: README, `docs/decisions/ADR-0001..0005`, `docs/contracts-changelog.md`, `docs/run.md` | `docs/` | ARCH | все | `ls docs/decisions` — 5 ADR; README проходится с нуля | ADR ссылаются на факты, не на догадки |
| T56 | `scripts/dod.sh` — автоматизация DoD-1..8 (где возможно) + чек-лист ручных пунктов | `scripts/` | ARCH/BUILD | T36, T43, T49, T53, T54 | `./scripts/dod.sh` → отчёт по 8 пунктам | Пункты DoD не переписывать под реализацию |

**Итого 56 задач (T01–T56), 6 спайков (SP-1..SP-6).**
Параллельный старт M0: T01–T03 (MODEL), T08 (TERM), T11 + T13 (PTY/IPC), T24 (WEB) — пять исполнителей без пересечений файлов.
Критический путь M0: T01 → T03 → T04 → T07 → T21 → T22 → T23 → T25.

---

## 8. Стратегия тестирования (без GUI)

Принцип: **вся логика проверяется без окна**; GUI проверяется только гейтами `scripts/mN-check.sh` и руками по §1.

### 8.1. Фикстуры

`tests/fixtures/vibe/` — снято чтением из `~/.vibe`, анонимизировано (пути → `/home/u/projN`, base64-сообщения вырезаны):
`listing-summary.root.json`, `listing-summary.child.json`, `meta.root.json`, `subagents-closed.jsonl`, `lock.json` (живой и мёртвый pid), `osc7501.bytes`, `vibe-frames.bin`, `harvested/` (снимок 110 сессий), `handshake/*.json` (SP-5).

### 8.2. Слои и команды

| Слой | Что проверяется | Обычная команда | Живой режим (env) |
|---|---|---|---|
| `vs-model` | serde-контракт, `Layout`, `PtySpec::for_mode` argv | `cargo test -p vs-model` | — |
| `vs-store` | реальные формы JSON, дети по `depth`, отсутствие `Blocked`, лизы | `cargo test -p vs-store` | `VIBE_SHELL_LIVE=1` — читает настоящий `~/.vibe` (только чтение; нет каталога → SKIP) |
| `vs-termstate` | OSC 7501/OSC 0 через границы чанков, vt100-экран, reducer, снапшот/бюджет, «не отвечаем на `]7501;?`» | `cargo test -p vs-termstate` | фикстуры из SP-4 |
| `vs-pty` | `bash -c` roundtrip, exit-код, resize→SIGWINCH, `setsid` | `cargo test -p vs-pty` | `cargo test -p vs-pty -- --ignored live_vibe` |
| `vs-ipc` | кадры, частичные чтения, кредиты, клиент против заглушки, unauthorized | `cargo test -p vs-ipc` | — |
| `vs-daemon` | сокет, реестр панелей, батчинг, `PaneStatus`, снапшот, реконнект, `kill -9` | `cargo test -p vs-daemon` | `VIBE_SHELL_LIVE=1` — панель с реальным `vibe` |
| `vs-rpc` | handshake (включая `not_initialized`), строковые коды, `conflict`, маппинг | `cargo test -p vs-rpc` (фейковый сервер в тесте) | `VIBE_SHELL_LIVE_RPC=1` — настоящий `vibe-app-server` |
| `vs-core` | склейка, табы/раскладка/state.json, lease-гейт, деградация, `capabilities` | `cargo test -p vs-core` | `VIBE_SHELL_LIVE=1` — `open_session_live` |
| web | DOM-рендер дерева/вкладок/вложений, склейка чанков, restore | `npm run test:shell`, `npm run test:terminal` (vitest + happy-dom) | — |

### 8.3. Что считается «зелёным»

- **Любая задача:** `cargo fmt --all --check`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test -p <crate>`, отсутствие `todo!()`/`unimplemented!()`/`dbg!()` в диффе.
- **M0:** `cargo test --workspace` + `./scripts/m0-check.sh` + `./scripts/check-vibe-untouched.sh` (mtime+sha256 всех файлов `~/.vibe/logs/session/**` до и после прогона идентичны). Живой `vibe` нужен только `open_session_live`; при его отсутствии тест SKIP (код 0), а не FAIL.
- **M1:** предыдущее + `./scripts/m1-check.sh` (включая `kill -9 vsd` и перезапуск UI).
- **M2:** предыдущее + `./scripts/m2-check.sh` (48 детей; `blocked` на реальном аппруве).
- **M3:** предыдущее + `./scripts/m3-check.sh` с `VIBE_SHELL_LIVE_RPC=1`; без `vibe-app-server` — SKIP, но тесты на схемах SP-5 обязательны.
- **M4:** `./scripts/dod.sh` + пороговые perf-скрипты + сборка `.deb`.

### 8.4. Запреты в тестах

Никакой записи в `~/.vibe` (проверяется `check-vibe-untouched.sh`); никаких сетевых вызовов; `sleep` вместо ожидания события запрещён — только ожидание с таймаутом и явной ошибкой; время инъектируется (`CoreConfig::now_ms`); тесты не зависят от порядка файловой системы и не делят один сокет (каждый тест — свой `tmpdir`).

---

## 9. Риски и снятие

| # | Риск | Как проявляется | Что делаем в коде | Как поймём, что реализовался |
|---|---|---|---|---|
| R-1 | **OOM одной панели** убивает демон и все сессии | `cat /dev/urandom` в панели → пропали все панели, окно пустое | Транзиентный systemd-скоуп на панель с `OOMPolicy=continue` (`Detach::SystemdScope`, доступность — SP-2) + `MemoryMax` на скоуп; при недоступности — панель в отдельном процессе-обёртке `vsd-pane` с `RLIMIT_AS`; в лог `PaneExited{signal:9}` | `scripts/oom-check.sh`: панель съедает 4 ГБ → демон и остальные панели живы, у пострадавшей `Exited{signal:9}` и кнопка «переподключить через --resume» |
| R-2 | **Конфликт лиза PTY ↔ RPC** | Открыли панель, затем RPC-вызов → `conflict`/зависание; либо второй `vibe` перехватывает лиз и первый умирает | Один владелец на сессию: `AppCore` держит карту `session_id → pane`; при живой панели RPC-вызовы к этой сессии запрещены (`RpcConflict`); при чужом `LeaseState::Alive` — `LeaseConflict`; политика — по вердикту SP-1 (ADR-0005) | `cargo test -p vs-core lease::` + `scripts/m2-check.sh --lease`: два клиента на одну сессию дают ровно один отказ с текстом, ни один процесс не умирает |
| R-3 | **Нет `blocked` у сессии без PTY** | Сессия ждёт ответа в другом терминале, а в оболочке «простой» | `Blocked` возможен только из `Osc7501/WindowTitle/ScreenHeuristic`; файловый статус `Blocked` не даёт никогда; в карточке подпись «статус из файла»; фильтр «ждут вас» считает только живые панели | Тест `never_blocked` (T07) + UI-тест: сессия с `status{type:"idle"}` и живой панелью в `blocked` показывает бейдж, без панели — «статус из файла» |
| R-4 | **`conflict` до `session/resume`** (FR-1/FR-4/FR-7 сцеплены с лизом) | Кнопка «вложения»/`config/*` отвечает `conflict`, UI выглядит сломанным | `Capabilities` в `vs-core`: набор доступных операций = f(`RpcHealth`, `bound_session`, `pane_alive`); UI строится из него, а не из хардкода кнопок | `cargo test -p vs-core capabilities::` — при `Degraded` набор пуст; в живом прогоне ни одна кнопка не даёт `conflict` |
| R-5 | **Нестабильность экспериментального RPC субагентов** | `session/subagents/read` меняет форму → падение десериализации, пустой список | Терпимый разбор ответов (`Option` + `#[serde(default)]`, игнор неизвестных полей); ошибка → `FilesOnly`, `interrupt` скрыт; эталон — схемы из `spikes/s5/schemas` | `cargo test -p vs-rpc subagents` на записанных ответах; лог `rpc.subagents.decode_failed`; при смене версии сервера тест падает, UI продолжает работать на файлах |
| R-6 | **Потеря комментариев при записи `config.toml`** | После «сохранить настройку» из файла исчезают все `#` | В v0.1 обёртки `config/write` нет вообще; греп-тест запрещает строку `config/write` в `crates/`; ADR-0005 фиксирует регламент бэкап+diff для будущего | `cargo test -p vs-core no_config_write` (статическая проверка исходников) + `git grep "config/write" crates/` пуст |
| R-7 | **Артефакты TUI / сломанный resize** (ratatui) | После перетаскивания дивайдера остаются «хвосты» рамок | Только дерево сплитов с `ratio` (И5); resize с debounce 16 мс; при изменении структуры — однократный nudge (resize на 1 строку и обратно, план Б из docs/03 §5) | `scripts/resize-check.sh`: 80×24→120×40→100×30, число `SIGWINCH` совпадает с ожиданием, `screen_text` совпадает с эталоном |
| R-8 | **Потеря байт при потоке >2 МБ/с** | `yes` в панели → «залипший» экран, xterm не догоняет | `CreditWindow` (512 KiB→2 MiB, ACK 192 KiB) + `Pause`/`DropOldest` с `dropped_bytes`; в UI маркер «поток урезан» при `truncated`/`Paused` | `./scripts/stream-check.sh`: 50 МБ, потери ≤1%, `Paused` ≤1 на прогон |
| R-9 | **Рассинхрон UI и демона после падения** | UI показывает панели, которых нет; ввод уходит в никуда | `HelloOk{panes}` + `ListPanes` при подключении; монотонный `seq`; после реконнекта `PaneData` заменяется снапшотом; осиротевшие панели помечаются `unowned` | `cargo test -p vs-daemon recovery::` + `./scripts/m1-check.sh --crash` (kill -9) |
| R-10 | **Случайная запись в `~/.vibe`** | Испорчен журнал/`meta.json` (хеш-цепочка; запрещено SPEC §5) | Все открытия — `OpenOptions::new().read(true)`; у `VibeStore` нет методов записи и нет зависимости `flock`; CI-тест сверяет mtime+sha256 | `./scripts/check-vibe-untouched.sh` после каждого гейта |

---

## 10. Правила работы кодеров

1. **Один файл — один владелец.** Работаешь только в своём каталоге (§3.1). Чужой `Cargo.toml` не правится; новые зависимости — запрос к ARCH (он правит `[workspace.dependencies]`).
2. **Задача = текст задания.** Строка из §7 + код из §4 + якоря `факт §N` — этого достаточно, доступа к чужим контекстам не требуется. Вопрос по контракту решается записью в `docs/contracts-changelog.md` (применяет ARCH, бампает `CONTRACT_VERSION`), а не в чате.
3. **Никакой самодеятельности в API Vibe.** Метод вне факта §2 вызывать запрещено. Если форма ответа неизвестна — ставишь `NEEDS-SPIKE SP-x` и **не пишешь** зависящий код.
4. **Не писать в `~/.vibe`.** Ни файла, ни каталога, ни lock. Чтение — только через `VibeStore`. Нарушение = откат задачи.
5. **Не отвечать на `ESC]7501;?`** — ни в тестах, ни в проде: ломает заголовок TUI (факт §3).
6. **Перед «готово»:** `cargo fmt --all`, `cargo clippy -p <crate> --all-targets -- -D warnings`, `cargo test -p <crate>`; для web — `npm run build` + `npm run test:<area>`. Ноль `todo!()`, `unimplemented!()`, `dbg!()`; логирование — через `tracing`.
7. **Фикстуры — только через `scripts/harvest-fixtures.sh`** (анонимизация обязательна). Реальные пути и ключи пользователя в репозиторий не попадают.
8. **Тест на каждую публичную функцию из §4**, которую реализуешь. Тест, который «проходит всегда», считается отсутствующим.
9. **Не менять критерии гейтов** и не ставить `#[ignore]`, чтобы пройти гейт. Порог/критерий — только ARCH.
10. **Не трогать чужие каталоги даже «на минуту»**, включая `docs/`, `scripts/`, корневой `Cargo.toml`, `web/src/contracts.ts`. Нужна правка — пункт `NEED-CHANGE` в отчёте с точным диффом-предложением.
11. **Ошибки типизированные.** Публичные функции возвращают свой `XxxError` (`thiserror`), `Send + Sync + 'static`. Проброс `anyhow::Error` через границу крейта запрещён; на границе UI всё маппится в `Problem` с `ProblemCode`.
12. **Никакой сети, телеметрии и «фоновых обновляторов»** в коде v0.1.

### 10.1. Формат отчёта о готовности (шаблон, копировать целиком)

```
TASK: T22 — open_session/close_pane/pane_write/pane_resize + LeaseConflict
COMMIT: <sha> (одна задача = один коммит)
FILES: crates/vs-core/src/terminal.rs (new), crates/vs-core/src/lib.rs (mod + pub use)
PUBLIC API DELTA: + AppCore::open_session, + AppCore::pane_ack   (контракт §4.8 без изменений)
FACTS USED: факт §1 (leases), факт §3 (resume-пикер), SP-3 RESULT.md
TESTS ADDED: core::terminal::tests::{open_resume_argv, lease_conflict_foreign_pid, reuse_same_pid}
COMMANDS + OUTPUT:
  $ cargo fmt --all --check                                 -> ok
  $ cargo clippy -p vs-core --all-targets -- -D warnings     -> Finished (0 warnings)
  $ cargo test -p vs-core                                    -> test result: ok. 17 passed; 0 failed
  $ ./scripts/check-vibe-untouched.sh                        -> OK (0 changed files under ~/.vibe)
  $ grep -rn "todo!\|unimplemented!\|dbg!" crates/vs-core/src -> (empty)
KNOWN GAPS: session/subagents/* не вызываются (M3); политика лиза зависит от SP-1 (см. R-2)
NEED-CHANGE: (нет)
```
Отчёт без блока `COMMANDS + OUTPUT` не принимается.

### 10.2. Роли и закрепление каталогов

| Роль | Каталог | Задачи |
|---|---|---|
| MODEL | `crates/vs-model/` | T01–T03 |
| STORE | `crates/vs-store/` | T04–T07, T37 |
| TERM | `crates/vs-termstate/` | T08–T10, T40 |
| PTY | `crates/vs-pty/` | T11–T12 |
| IPC | `crates/vs-ipc/` | T13–T15 |
| DAEMON | `crates/vs-daemon/` | T16–T20, T31, T52 |
| RPC | `crates/vs-rpc/` | T44–T46 |
| CORE | `crates/vs-core/` | T21–T22, T28–T30, T38, T42, T47 |
| APP | `apps/desktop/src-tauri/` | T23, T51 |
| WEB-TERM | `apps/desktop/web/src/terminal/`, `ipc.ts` | T24, T25, T32 |
| WEB-SHELL | `apps/desktop/web/src/shell/` | T26, T33–T35, T39, T41, T48, T50 |
| BUILD | `scripts/` | T27 (со-владелец), T36, T43, T49, T53, T54 |
| ARCH | `Cargo.toml`, `docs/`, `tests/fixtures/`, `web/src/contracts.ts` | T27, T55, T56 |
| SPIKE-A / SPIKE-B / SPIKE-C | `spikes/` | SP-1, SP-5 / SP-2, SP-6 / SP-3, SP-4 |

Тринадцать ролей на двенадцать ядер: APP и BUILD исполняет один человек, MODEL после T01 переключается на ARCH-фикстуры — блокировка контракта снимается уже на T01.

### 10.3. ADR, которые обязаны существовать к M4 (T55)

- **ADR-0001** — PTY принадлежит демону; план Б — `setsid` + потеря экрана (основание: SP-2).
- **ADR-0002** — состояние UI в JSON `state.json`, без SQLite (три сущности, поиск в памяти).
- **ADR-0003** — свой набор Tauri-команд, без `tauri-plugin-shell` (нет `shell:allow-execute`).
- **ADR-0004** — статус: только `7501 → заголовок OSC 0 → regex`; `OSC 133` отсутствует; на `]7501;?` не отвечаем.
- **ADR-0005** — политика лиза: один владелец на сессию; `config/write` в v0.1 отсутствует (потеря комментариев, факт §5.5).

---

## 11. Решения ARCH по запросам кодеров (ratification log)

Запросы пришли в отчётах и не меняют объём, только фиксируют то, что контракт не покрывал.

| # | Запрос | Решение ARCH |
|---|---|---|
| 1 | `check-contracts.mjs` просили в корневом `scripts/` | Сделана обёртка `scripts/check-contracts.mjs` → `apps/desktop/web/scripts/check-contracts.mjs`. В `m0-check.sh` добавлен пункт «web: контракт ↔ vs-model ↔ golden» + «web: типы и юнит-тесты» (пропускаются, если нет `node_modules`) |
| 2 | `contracts.ts` по §3.1 — ARCH, а по T24 его пишет WEB-TERM | Ратифицировано: файл принадлежит WEB-TERM, ARCH владеет только гейтом `check-contracts.mjs`. §3.1 читать так: «контракт проверяет ARCH, зеркало пишет WEB-TERM» |
| 3 | В §3.3 нет `@tauri-apps/api`, версии аддонов | Зафиксировано в `docs/contracts-changelog.md` §v1.2 (из `package-lock.json`) |
| 4 | §4.9 не говорит, что идёт в `Channel` | Решение: APP шлёт **`{seq, bytes}`** для данных (сырые байты как `ArrayBuffer`), `{exit}` для выхода, `Problem` для ошибок. WEB принимает обе формы — так и остаётся, но контракт зафиксирован на `{seq, bytes}` |
| 5 | Tauri 2 ждёт camelCase-ключи (`sessionId`) | Зафиксировано: `#[tauri::command(rename_all = "camelCase")]` для всех команд с `*_id` |
| 6 | `pane_write(data: Vec<u8>)` — вложенный `Uint8Array` не проходит | Решение v0.1: массив чисел (клавиши/вставки), как сделал WEB. Paste >256 КБ — отдельный raw-канал, вне v0.1 |
| 7 | `vs-core` требует рёбер `→ vs-termstate`, `→ vs-pty`, `tokio::sync` | Разрешено, внесено в `docs/contracts-changelog.md` §v1.1 |
| 8 | T38 «открыть вложение в соседней панели» противоречит SP-3 | T38 переформулирован: вложение — только read-only представление (журнал/история); терминальная панель — только для родительской сессии |
| 9 | В harvested-фикстурах были реальные живые pid | Исправлено: `FIXTURE_DEAD_PID = 999999` в `scripts/lib/vibe_anon.py`, фикстуры перегенерированы-обезличены |
| 10 | `OpenResult::session_id` для `New`/`Continue` | Решение: пустая строка до появления каталога `unified/<id>`; привязка панели — по лизу. Вымышленный id запрещён |

### Что остаётся NEEDS-SPIKE (не блокирует M0/M1)

- **SP-2** (живучесть + OOM одной панели): `Detach::SystemdScope` сейчас `NotSupported`, по умолчанию `setsid`. Проверить `systemd-run --user --scope -p OOMPolicy=continue` и решить, нужен ли он на Linux.
- **SP-4** (OSC 7501 `blocked` на реальном аппруве): нужен живой ход модели; до этого `blocked` держится на синтетической фикстуре.
- **SP-5** (схемы RPC): `SERVER_METHODS` = 210 и Pydantic-схемы читаются локально, но M3 за флагом.
- **SP-6** (2 МБ/с в webview): не измерялся, откладывается до M1-гейта.

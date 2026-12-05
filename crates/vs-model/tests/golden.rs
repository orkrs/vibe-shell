//! T03: golden-JSON снимка доски.
//!
//! Форма JSON — часть контракта: `snake_case` ключи, enum'ы тегированы снаружи
//! (`"Idle"`, `{"Running":{"active_turn":…}}`). Файл
//! `tests/golden/workspace_snapshot.json` — эталон для `contracts.ts` и
//! `scripts/check-contracts.mjs` (T24).

use vs_model::{
    BlockKind, DaemonHealth, Health, Identity, IdentityKind, LayoutNode, ObservedStatus, OpenMode,
    PaneId, Project, ProjectId, PtyExtra, PtySpec, RpcHealth, Session, SessionLayout, SessionMeta,
    SessionStatus, SplitDir, StatusSource, Subagent, SubagentSource, SubagentState, Tab, TabId,
    TabKind, Tokens, WorkspaceSnapshot, CONTRACT_VERSION,
};

const GOLDEN: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/golden/workspace_snapshot.json"
);

const ROOT_ID: &str = "ad589cf8-0000-4000-8000-000000000001";
const CHILD_ID: &str = "child-1a2b3c4d";
const GENERATED_AT_MS: i64 = 1_767_225_600_000;

fn session_meta() -> SessionMeta {
    SessionMeta {
        cwd: "/home/u/proj1".to_string(),
        origin_cwd: None,
        active_model: Some("mistral-large-2411".to_string()),
        agent_name: Some("vibe".to_string()),
        approval_policy: Some(String::new()),
        reasoning_effort: None,
    }
}

/// Фиксированный снимок: анонимизированные пути (`/home/u/…`) и фиксированное
/// время, чтобы golden-файл был детерминированным.
fn sample_snapshot() -> WorkspaceSnapshot {
    let project_id = ProjectId::from_cwd("/home/u/proj1/");
    let now = GENERATED_AT_MS;

    let root = Session {
        id: ROOT_ID.to_string(),
        project_id: project_id.clone(),
        identity: Identity {
            kind: IdentityKind::Root,
            session_id: ROOT_ID.to_string(),
            root_session_id: ROOT_ID.to_string(),
            parent_session_id: None,
            depth: 0,
        },
        title: None,
        display_name: "Почини сборку".to_string(),
        preview: "Почини сборку\nвторой строкой".to_string(),
        status: ObservedStatus {
            status: SessionStatus::Running {
                active_turn: Some("turn-1".to_string()),
            },
            source: StatusSource::Osc7501,
            at_ms: now,
        },
        tokens: Some(Tokens {
            input: 1200,
            output: 340,
            total: 1540,
            cached_input: Some(1000),
        }),
        context: Some(Tokens {
            input: 512,
            output: 128,
            total: 640,
            cached_input: None,
        }),
        meta: session_meta(),
        pinned: true,
        archived: false,
        subagent_ids: vec![CHILD_ID.to_string()],
        created_at_ms: 1_767_220_000_000,
        updated_at_ms: now,
    };

    let child = Session {
        id: CHILD_ID.to_string(),
        project_id: project_id.clone(),
        identity: Identity {
            kind: IdentityKind::Subagent,
            session_id: CHILD_ID.to_string(),
            root_session_id: ROOT_ID.to_string(),
            parent_session_id: Some(ROOT_ID.to_string()),
            depth: 1,
        },
        title: None,
        display_name: "сессия 1a2b3c4d".to_string(),
        preview: "субагент: читаю файлы".to_string(),
        status: ObservedStatus {
            status: SessionStatus::Idle,
            source: StatusSource::FileSummary,
            at_ms: 1_767_225_500_000,
        },
        tokens: None,
        context: None,
        meta: SessionMeta {
            cwd: "/home/u/proj1".to_string(),
            origin_cwd: None,
            active_model: None,
            agent_name: Some("explorer".to_string()),
            approval_policy: None,
            reasoning_effort: None,
        },
        pinned: false,
        archived: false,
        subagent_ids: Vec::new(),
        created_at_ms: 1_767_221_000_000,
        updated_at_ms: 1_767_225_500_000,
    };

    let subagent = Subagent {
        session_id: CHILD_ID.to_string(),
        parent_session_id: ROOT_ID.to_string(),
        root_session_id: ROOT_ID.to_string(),
        agent_name: Some("explorer".to_string()),
        agent_type: Some("subagent".to_string()),
        state: SubagentState::Waiting,
        model: Some("mistral-small-2411".to_string()),
        usage: Some(Tokens {
            input: 10,
            output: 20,
            total: 30,
            cached_input: None,
        }),
        cost_usd: Some(0.0),
        steps: Some(12),
        session_dir: "/home/u/.vibe/logs/session/unified/child-1a2b3c4d".to_string(),
        source: SubagentSource::FilesAndRpc,
    };

    let tabs = vec![
        Tab {
            id: TabId(0),
            session_id: ROOT_ID.to_string(),
            kind: TabKind::Terminal,
            title: TabKind::Terminal.default_title().to_string(),
            closeable: false,
        },
        Tab {
            id: TabId(1),
            session_id: ROOT_ID.to_string(),
            kind: TabKind::Subagents,
            title: TabKind::Subagents.default_title().to_string(),
            closeable: true,
        },
    ];

    let layouts = vec![SessionLayout {
        session_id: ROOT_ID.to_string(),
        root: LayoutNode::Split {
            dir: SplitDir::Horizontal,
            ratio: 0.5,
            first: Box::new(LayoutNode::Leaf {
                pane: PaneId {
                    tab: TabId(0),
                    leaf: 0,
                },
            }),
            second: Box::new(LayoutNode::Leaf {
                pane: PaneId {
                    tab: TabId(0),
                    leaf: 1,
                },
            }),
        },
    }];

    WorkspaceSnapshot {
        contract_version: CONTRACT_VERSION,
        generated_at_ms: now,
        projects: vec![Project {
            id: project_id,
            path: "/home/u/proj1".to_string(),
            name: "proj1".to_string(),
            pinned: false,
            session_ids: vec![ROOT_ID.to_string()],
            blocked_count: 0,
            running_count: 1,
        }],
        sessions: vec![root, child],
        subagents: vec![subagent],
        tabs,
        layouts,
        health: Health {
            daemon: DaemonHealth::Ready {
                pid: 4242,
                panes: 2,
            },
            rpc: RpcHealth::Ready {
                server_version: "3.2.0".to_string(),
            },
            warnings: vec!["lease: child-1a2b3c4d is stale".to_string()],
        },
    }
}

fn golden_text() -> String {
    std::fs::read_to_string(GOLDEN).unwrap_or_else(|e| panic!("read {GOLDEN}: {e}"))
}

fn snapshot_json() -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(&sample_snapshot()).expect("serialize snapshot")
    )
}

#[test]
fn golden_workspace_snapshot_matches_serialization() {
    let actual = snapshot_json();
    let expected = golden_text();
    if actual != expected {
        // Диагностика: показываем построчно первое расхождение.
        let (a, e): (Vec<&str>, Vec<&str>) = (actual.lines().collect(), expected.lines().collect());
        for (i, (left, right)) in a.iter().zip(e.iter()).enumerate() {
            assert_eq!(left, right, "first difference at line {}", i + 1);
        }
        panic!(
            "golden line count differs: actual {} lines, expected {} lines",
            a.len(),
            e.len()
        );
    }
}

#[test]
fn golden_workspace_snapshot_parses_back_to_same_json() {
    let parsed: WorkspaceSnapshot =
        serde_json::from_str(&golden_text()).expect("golden must deserialize");
    assert_eq!(parsed.contract_version, CONTRACT_VERSION);
    assert_eq!(parsed.generated_at_ms, GENERATED_AT_MS);
    assert_eq!(parsed.projects.len(), 1);
    assert_eq!(parsed.projects[0].id.as_str(), "/home/u/proj1");
    assert_eq!(parsed.sessions.len(), 2);
    assert_eq!(parsed.sessions[0].display_name, "Почини сборку");
    assert_eq!(parsed.subagents.len(), 1);
    assert_eq!(parsed.layouts[0].panes().len(), 2);
    let reserialized = format!(
        "{}\n",
        serde_json::to_string_pretty(&parsed).expect("reserialize")
    );
    assert_eq!(reserialized, golden_text(), "golden must be a fixed point");
}

#[test]
fn golden_snapshot_has_exact_top_level_keys() {
    let value: serde_json::Value = serde_json::from_str(&golden_text()).expect("json");
    let map = value.as_object().expect("object");
    let mut keys: Vec<&str> = map.keys().map(String::as_str).collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec![
            "contract_version",
            "generated_at_ms",
            "health",
            "layouts",
            "projects",
            "sessions",
            "subagents",
            "tabs",
        ]
    );
    assert_eq!(
        map["contract_version"].as_u64(),
        Some(u64::from(CONTRACT_VERSION))
    );
}

#[test]
fn golden_tab_kind_implemented_v01_only_terminal_and_subagents() {
    // Единственный источник правды для UI (инвариант 4 §4.1).
    assert!(TabKind::Terminal.is_implemented_v01());
    assert!(TabKind::Subagents.is_implemented_v01());
    for kind in [TabKind::Approvals, TabKind::History, TabKind::Packages] {
        assert!(!kind.is_implemented_v01(), "{kind:?} must be stub in v0.1");
    }
}

#[test]
fn golden_status_sources_mark_heuristics() {
    // Инвариант 1 §4.1: `Blocked` бывает только из живого PTY, поэтому
    // файловый источник обязан опознаваться как «не эвристика», а догадки —
    // как эвристика (UI рисует маркер «эвристика»).
    let blocked = SessionStatus::Blocked {
        kind: BlockKind::Permission,
    };
    for source in [
        StatusSource::Osc7501,
        StatusSource::Rpc,
        StatusSource::PaneExit,
    ] {
        let observed = ObservedStatus {
            status: blocked.clone(),
            source,
            at_ms: GENERATED_AT_MS,
        };
        assert!(observed.is_blocked(), "{source:?}");
        assert!(!observed.heuristic(), "{source:?} is not a heuristic");
    }
    for source in [StatusSource::WindowTitle, StatusSource::ScreenHeuristic] {
        let observed = ObservedStatus {
            status: blocked.clone(),
            source,
            at_ms: GENERATED_AT_MS,
        };
        assert!(observed.heuristic(), "{source:?} is a heuristic");
    }
    // файловый статус в снимке — `Idle`/`FileSummary`, то есть не `Blocked`
    let parsed: WorkspaceSnapshot = serde_json::from_str(&golden_text()).expect("golden");
    let file_status = &parsed.sessions[1].status;
    assert!(!file_status.is_blocked());
    assert_eq!(file_status.source, StatusSource::FileSummary);
    assert!(!file_status.heuristic());
}

#[test]
fn golden_pty_spec_and_open_mode_shape() {
    // Открытие сессии входит в снимок только косвенно, но формы DTO фиксируем здесь.
    let spec = PtySpec::for_mode(
        &OpenMode::Resume {
            session_id: ROOT_ID.to_string(),
        },
        (40, 120),
        &PtyExtra {
            vibe_bin: std::path::PathBuf::from("/home/u/.local/bin/vibe"),
            ..PtyExtra::default()
        },
    )
    .expect("spec");
    assert_eq!(spec.args, vec!["--resume", ROOT_ID]);
    let json = serde_json::to_value(&spec).expect("json");
    let mut keys: Vec<&str> = json
        .as_object()
        .expect("object")
        .keys()
        .map(String::as_str)
        .collect();
    keys.sort_unstable();
    assert_eq!(
        keys,
        vec!["args", "cols", "cwd", "detach", "env", "program", "rows"]
    );
    let mode = serde_json::to_value(OpenMode::New {
        cwd: "/home/u/proj1".to_string(),
        agent: None,
    })
    .expect("json");
    assert_eq!(
        mode,
        serde_json::json!({"New": {"cwd": "/home/u/proj1", "agent": null}})
    );
    // С профилем агента: `agent` — строка (MVP §2, `--agent <NAME>`).
    let mode = serde_json::to_value(OpenMode::New {
        cwd: "/home/u/proj1".to_string(),
        agent: Some("orchestrator".to_string()),
    })
    .expect("json");
    assert_eq!(
        mode,
        serde_json::json!({"New": {"cwd": "/home/u/proj1", "agent": "orchestrator"}})
    );
}

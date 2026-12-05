//! Запуск сессии: [`OpenMode`], [`PtySpec`], [`PtyExtra`] (контракт §4.1).
//!
//! `PtySpec::for_mode` — единственное место, где решается argv для `vibe`.
//! Точная форма флагов — NEEDS-SPIKE SP-3; до закрытия спайка разрешена
//! единственная реализация: `Resume => ["--resume", id]`, `Continue => ["-c"]`,
//! `New => []` либо `["--agent", name]` при выбранном профиле (факт §5.4,
//! план §5.3; `--agent <NAME>` существует в `vibe --help`, MVP §2).

use crate::ids::SessionId;
use crate::problem::{Problem, ProblemCode};
use serde::{Deserialize, Serialize};

/// Как открывать сессию.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum OpenMode {
    /// Продолжить конкретную сессию: `vibe --resume <id>`.
    Resume {
        /// Идентификатор сессии из каталога `~/.vibe/logs/session/unified/<id>`.
        session_id: SessionId,
    },
    /// Продолжить последнюю сессию в каталоге: `vibe -c`.
    Continue {
        /// Рабочий каталог для процесса.
        cwd: String,
    },
    /// Новая сессия в каталоге; при выбранном профиле — `vibe --agent <NAME>`
    /// (профили экономии из `packs/default/agents/`, MVP §2/§4).
    New {
        /// Рабочий каталог для процесса.
        cwd: String,
        /// Профиль агента (`--agent`); `None` — профиль по умолчанию.
        agent: Option<String>,
    },
}

/// Полное описание PTY-процесса; исполняется слоем `vs-pty`.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PtySpec {
    /// Абсолютный путь к бинарю `vibe`.
    pub program: String,
    /// Аргументы командной строки.
    pub args: Vec<String>,
    /// Рабочий каталог процесса.
    pub cwd: String,
    /// Полный набор переменных окружения (не дельта).
    pub env: Vec<(String, String)>,
    /// Строк в терминале.
    pub rows: u16,
    /// Колонок в терминале.
    pub cols: u16,
    /// Отсоединять ли процесс от UI (`Detach::Setsid` по умолчанию для демона).
    pub detach: bool,
}

/// Настройки UI, не входящие в контракт `OpenMode` (пути, доверие, worktree).
#[derive(Clone, Debug, Default)]
pub struct PtyExtra {
    /// Путь к бинарю `vibe` (из `CoreConfig::vibe_bin`).
    pub vibe_bin: std::path::PathBuf,
    /// Доверять каталогу без интерактивного вопроса.
    pub trust: bool,
    /// Имя worktree, если сессия открывается в нём.
    pub worktree: Option<String>,
    /// Дополнительные каталоги, доступные агенту.
    pub add_dirs: Vec<String>,
    /// Политика одобрений для новой сессии.
    pub approval_policy: Option<String>,
    /// Модель для новой сессии.
    pub model: Option<String>,
}

/// Переменные окружения, которые оболочка выставляет всегда (факт §3: PTY
/// отдаёт OSC 7501 при `TERM`-совместимом терминале).
const BASE_ENV: [(&str, &str); 2] = [("TERM", "xterm-256color"), ("COLORTERM", "truecolor")];

impl PtySpec {
    /// Собирает argv/cwd/env для режима открытия.
    ///
    /// Минимальные решения до закрытия SP-3 (зафиксированы в отчёте MODEL):
    /// * `Resume` не несёт `cwd` в контракте → `cwd == "."` (каталог демона);
    ///   реальный каталог сессии знает только `meta.json`/`listing-summary.json`;
    /// * `PtyExtra::{trust, worktree, add_dirs, approval_policy, model}` намеренно
    ///   **не** превращаются во флаги: контракт §4.1 требует точного argv;
    /// * `env` — только [`BASE_ENV`]; наследование `HOME/PATH/XDG_*/VIBE_*`
    ///   делает `vs-pty` (инвариант §4.4), в модели окружение фиксированное.
    pub fn for_mode(
        mode: &OpenMode,
        size: (u16, u16),
        extra: &PtyExtra,
    ) -> Result<PtySpec, Problem> {
        let (rows, cols) = size;
        if rows == 0 || cols == 0 {
            return Err(problem(
                ProblemCode::SpawnFailed,
                format!("invalid pty size {rows}x{cols}"),
            ));
        }

        let program = extra.vibe_bin.to_string_lossy().into_owned();
        if program.is_empty() {
            return Err(problem(
                ProblemCode::SpawnFailed,
                "vibe binary path is empty".to_string(),
            ));
        }

        let (args, cwd) = match mode {
            OpenMode::Resume { session_id } => {
                if session_id.trim().is_empty() {
                    return Err(problem(
                        ProblemCode::NotFound,
                        "resume: empty session id".to_string(),
                    ));
                }
                (
                    vec!["--resume".to_string(), session_id.clone()],
                    ".".to_string(),
                )
            }
            OpenMode::Continue { cwd } => {
                check_cwd(cwd)?;
                (vec!["-c".to_string()], cwd.clone())
            }
            OpenMode::New { cwd, agent } => {
                check_cwd(cwd)?;
                // SP-3: единственный необязательный флаг новой сессии — `--agent`.
                let mut args = Vec::new();
                if let Some(name) = agent {
                    if name.trim().is_empty() {
                        return Err(problem(
                            ProblemCode::SpawnFailed,
                            "new: empty agent name".to_string(),
                        ));
                    }
                    args.push("--agent".to_string());
                    args.push(name.clone());
                }
                (args, cwd.clone())
            }
        };

        Ok(PtySpec {
            program,
            args,
            cwd,
            env: BASE_ENV
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect(),
            rows,
            cols,
            detach: true,
        })
    }
}

fn check_cwd(cwd: &str) -> Result<(), Problem> {
    if cwd.trim().is_empty() {
        return Err(problem(
            ProblemCode::SpawnFailed,
            "cwd must not be empty".to_string(),
        ));
    }
    Ok(())
}

fn problem(code: ProblemCode, message: String) -> Problem {
    Problem {
        code,
        message,
        retryable: false,
        detail: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn extra() -> PtyExtra {
        PtyExtra {
            vibe_bin: std::path::PathBuf::from("/home/u/.local/bin/vibe"),
            trust: true,
            worktree: Some("wt-1".to_string()),
            add_dirs: vec!["/home/u/extra".to_string()],
            approval_policy: Some("ask".to_string()),
            model: Some("mistral-large".to_string()),
        }
    }

    #[test]
    fn resume_argv_is_exact() {
        let mode = OpenMode::Resume {
            session_id: "ad589cf8-0000-4000-8000-000000000001".to_string(),
        };
        let spec = PtySpec::for_mode(&mode, (40, 120), &extra()).unwrap();
        assert_eq!(
            spec.args,
            vec![
                "--resume".to_string(),
                "ad589cf8-0000-4000-8000-000000000001".to_string()
            ]
        );
        // доп. настройки не превращаются во флаги: argv строго из контракта
        assert_eq!(spec.args.len(), 2);
        assert_eq!(spec.program, "/home/u/.local/bin/vibe");
        assert_eq!((spec.rows, spec.cols), (40, 120));
        assert_eq!(spec.cwd, ".");
        assert!(spec.detach);
        assert_eq!(
            spec.env,
            vec![
                ("TERM".to_string(), "xterm-256color".to_string()),
                ("COLORTERM".to_string(), "truecolor".to_string()),
            ]
        );
    }

    #[test]
    fn child_session_id_resume_works() {
        let mode = OpenMode::Resume {
            session_id: "child-1a2b3c4d".to_string(),
        };
        let spec = PtySpec::for_mode(&mode, (24, 80), &extra()).unwrap();
        assert_eq!(spec.args, vec!["--resume", "child-1a2b3c4d"]);
    }

    #[test]
    fn continue_and_new_argv() {
        let cont = PtySpec::for_mode(
            &OpenMode::Continue {
                cwd: "/home/u/proj1".to_string(),
            },
            (24, 80),
            &extra(),
        )
        .unwrap();
        assert_eq!(cont.args, vec!["-c".to_string()]);
        assert_eq!(cont.cwd, "/home/u/proj1");

        let new = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj2".to_string(),
                agent: None,
            },
            (24, 80),
            &extra(),
        )
        .unwrap();
        assert!(new.args.is_empty());
        assert_eq!(new.cwd, "/home/u/proj2");
    }

    #[test]
    fn new_with_agent_argv() {
        // Профиль экономии выбран → единственный допустимый флаг: `--agent NAME`.
        let spec = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj2".to_string(),
                agent: Some("orchestrator".to_string()),
            },
            (24, 80),
            &extra(),
        )
        .unwrap();
        assert_eq!(
            spec.args,
            vec!["--agent".to_string(), "orchestrator".to_string()]
        );
        assert_eq!(spec.cwd, "/home/u/proj2");

        // Пустое имя профиля — типизированная проблема, а не молчаливый флаг.
        let err = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj2".to_string(),
                agent: Some("  ".to_string()),
            },
            (24, 80),
            &extra(),
        )
        .unwrap_err();
        assert_eq!(err.code, ProblemCode::SpawnFailed);
        assert!(err.message.contains("agent"), "{}", err.message);
    }

    #[test]
    fn invalid_inputs_are_typed_problems() {
        let empty_id = OpenMode::Resume {
            session_id: "  ".to_string(),
        };
        let err = PtySpec::for_mode(&empty_id, (24, 80), &extra()).unwrap_err();
        assert_eq!(err.code, ProblemCode::NotFound);
        assert!(!err.retryable);

        let err = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "".to_string(),
                agent: None,
            },
            (24, 80),
            &extra(),
        )
        .unwrap_err();
        assert_eq!(err.code, ProblemCode::SpawnFailed);

        let err = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj1".to_string(),
                agent: None,
            },
            (0, 80),
            &extra(),
        )
        .unwrap_err();
        assert_eq!(err.code, ProblemCode::SpawnFailed);
        assert!(err.message.contains("0x80"), "{}", err.message);

        let no_bin = PtyExtra::default();
        let err = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj1".to_string(),
                agent: None,
            },
            (24, 80),
            &no_bin,
        )
        .unwrap_err();
        assert_eq!(err.code, ProblemCode::SpawnFailed);
    }

    #[test]
    fn spec_serde_roundtrip() {
        let spec = PtySpec::for_mode(
            &OpenMode::New {
                cwd: "/home/u/proj1".to_string(),
                agent: None,
            },
            (30, 100),
            &extra(),
        )
        .unwrap();
        let json = serde_json::to_string(&spec).unwrap();
        let back: PtySpec = serde_json::from_str(&json).unwrap();
        assert_eq!(back.program, spec.program);
        assert_eq!(back.cwd, spec.cwd);
        assert_eq!(back.env, spec.env);
        assert_eq!((back.rows, back.cols), (spec.rows, spec.cols));
        assert_eq!(back.detach, spec.detach);
    }

    #[test]
    fn open_mode_serde_shape() {
        let mode = OpenMode::Resume {
            session_id: "s-1".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&mode).unwrap(),
            r#"{"Resume":{"session_id":"s-1"}}"#
        );
        let cont = OpenMode::Continue {
            cwd: "/home/u/p".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&cont).unwrap(),
            r#"{"Continue":{"cwd":"/home/u/p"}}"#
        );
        // Новая сессия: `agent` всегда в JSON (None → null) — фронт видит одно поле.
        let new_default = OpenMode::New {
            cwd: "/home/u/p".to_string(),
            agent: None,
        };
        assert_eq!(
            serde_json::to_string(&new_default).unwrap(),
            r#"{"New":{"cwd":"/home/u/p","agent":null}}"#
        );
        let new_scout = OpenMode::New {
            cwd: "/home/u/p".to_string(),
            agent: Some("scout".to_string()),
        };
        assert_eq!(
            serde_json::to_string(&new_scout).unwrap(),
            r#"{"New":{"cwd":"/home/u/p","agent":"scout"}}"#
        );
    }
}

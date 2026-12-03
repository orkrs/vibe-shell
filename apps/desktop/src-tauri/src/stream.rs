//! Кадры канала терминала (`terminal_stream`, §4.9).
//!
//! Терминальные байты идут **не через JSON**: `Channel<InvokeResponseBody>`
//! отдаёт их в xterm.js как `ArrayBuffer` без base64 (заголовок §4.9). Поэтому
//! канал двулик:
//!
//! * [`StreamFrame::Data`] → `InvokeResponseBody::Raw(bytes)` — сырые байты PTY,
//!   ровно в том порядке, в котором их отдал демон; APP их **не** интерпретирует
//!   (разбор — `vs-termstate` на бэкенде, §4.3);
//! * управляющие кадры → `InvokeResponseBody::Json` с обязательным полем
//!   `kind`: `"exit"`, `"paused"`, `"problem"`.
//!
//! Правило для WEB-TERM: сообщение канала — либо `ArrayBuffer`, либо объект с
//! `kind`. Ничего другого APP не присылает.

use crate::dto::ExitDto;
use serde::Serialize;
use tauri::ipc::InvokeResponseBody;
use vs_model::Problem;

/// Поле-дискриминатор управляющих кадров.
pub const CONTROL_KIND_KEY: &str = "kind";

/// `kind` для [`StreamFrame::Exit`].
pub const KIND_EXIT: &str = "exit";
/// `kind` для [`StreamFrame::Paused`].
pub const KIND_PAUSED: &str = "paused";
/// `kind` для [`StreamFrame::Problem`].
pub const KIND_PROBLEM: &str = "problem";

/// Один кадр канала терминала.
///
/// `PartialEq` не выводится: внутри [`Problem`], сравнивать его поля — дело
/// тестов на [`ProblemCode`].
#[derive(Clone, Debug)]
pub enum StreamFrame {
    /// Сырые байты панели (уходят как `ArrayBuffer`).
    Data(Vec<u8>),
    /// Процесс панели завершился: дальше байтов не будет.
    Exit(ExitDto),
    /// Демон срезал поток (`Paused`), байты потеряны — UI показывает маркер (§4.5).
    Paused {
        /// Сколько байт отброшено по кредитам/оверфлоу.
        dropped_bytes: u64,
    },
    /// Ошибка канала: поток закончился, панель нужно переоткрыть.
    Problem(Problem),
}

impl StreamFrame {
    /// Превращает кадр в тело сообщения канала.
    ///
    /// # Panics
    ///
    /// Не паникует: управляющие кадры сериализуются в `Json(String)`, а байты
    /// идут `Raw` без сериализации. `serde_json` на этих типах ошибиться не
    /// может, но на всякий случай ошибка превращается в `Problem`-кадр.
    #[must_use]
    pub fn into_body(self) -> InvokeResponseBody {
        match self {
            Self::Data(bytes) => InvokeResponseBody::Raw(bytes),
            Self::Exit(exit) => control(KIND_EXIT, &exit),
            Self::Paused { dropped_bytes } => {
                control(KIND_PAUSED, &PausedPayload { dropped_bytes })
            }
            Self::Problem(problem) => control(KIND_PROBLEM, &problem),
        }
    }
}

fn control<T: Serialize>(kind: &'static str, payload: &T) -> InvokeResponseBody {
    match serde_json::to_string(&ControlFrame { kind, payload }) {
        Ok(json) => InvokeResponseBody::Json(json),
        // Сериализация DTO с плоскими полями не может упасть; если это случилось —
        // честно отдаём кадр-проблему вместо паники.
        Err(err) => InvokeResponseBody::Json(format!(
            r#"{{"{CONTROL_KIND_KEY}":"{KIND_PROBLEM}","code":"Internal","message":"кадр канала не сериализуется","retryable":false,"detail":{}}}"#,
            serde_json::Value::String(err.to_string())
        )),
    }
}

#[derive(Serialize)]
struct ControlFrame<'a, T: Serialize> {
    kind: &'a str,
    #[serde(flatten)]
    payload: T,
}

#[derive(Serialize)]
struct PausedPayload {
    dropped_bytes: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use vs_model::ProblemCode;

    fn json_of(body: InvokeResponseBody) -> Value {
        match body {
            InvokeResponseBody::Json(json) => serde_json::from_str(&json).expect("json"),
            InvokeResponseBody::Raw(bytes) => {
                panic!("ожидался Json-кадр, пришли байты {bytes:?}")
            }
        }
    }

    #[test]
    fn data_bytes_are_passed_through_untouched() {
        // Битые UTF-8, NUL и ESC не должны пострадать: это поток TUI.
        let raw = b"\x1b[2J\x00\xff\xfehi".to_vec();
        match (StreamFrame::Data(raw.clone())).into_body() {
            InvokeResponseBody::Raw(bytes) => assert_eq!(bytes, raw),
            InvokeResponseBody::Json(json) => panic!("байты ушли как JSON: {json}"),
        }
    }

    #[test]
    fn exit_frame_has_kind_and_exit_fields() {
        let json = json_of(
            StreamFrame::Exit(ExitDto {
                code: Some(7),
                signal: None,
            })
            .into_body(),
        );
        assert_eq!(json[CONTROL_KIND_KEY], KIND_EXIT);
        assert_eq!(json["code"], 7);
        assert_eq!(json["signal"], Value::Null);
    }

    #[test]
    fn paused_frame_carries_dropped_bytes() {
        let json = json_of(StreamFrame::Paused { dropped_bytes: 42 }.into_body());
        assert_eq!(json[CONTROL_KIND_KEY], KIND_PAUSED);
        assert_eq!(json["dropped_bytes"], 42);
    }

    #[test]
    fn problem_frame_is_flat() {
        let json = json_of(
            StreamFrame::Problem(Problem {
                code: ProblemCode::DaemonDown,
                message: "демон не поднялся".to_string(),
                retryable: true,
                detail: None,
            })
            .into_body(),
        );
        assert_eq!(json[CONTROL_KIND_KEY], KIND_PROBLEM);
        assert_eq!(json["code"], "DaemonDown");
        assert_eq!(json["retryable"], true);
    }

    #[test]
    fn control_kinds_are_distinct() {
        assert_ne!(KIND_EXIT, KIND_PAUSED);
        assert_ne!(KIND_PAUSED, KIND_PROBLEM);
        assert_ne!(KIND_EXIT, KIND_PROBLEM);
        assert_eq!(CONTROL_KIND_KEY, "kind");
    }
}

//! Сообщения протокола и их проводное представление (docs/09 §4.5).
//!
//! Единственное место, где [`Request`]/[`Response`]/[`Event`] превращаются в кадры и обратно.
//! Демон (`vsd`) и ядро (`AppCore`) обязаны ходить через эти функции — иначе формат
//! расползётся по крейтам.
//!
//! Control-кадры несут JSON UTF-8 (`serde_json`), `Write`/`PaneData` — сырые байты.
//! `vs_termstate::Snapshot` (§4.3) и `vs_pty::ExitInfo` (§4.4) не `Serialize`, поэтому на
//! проводе им соответствуют DTO этого модуля; конверсии явные и обратимы.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use serde::{Deserialize, Serialize};
use vs_model::{ObservedStatus, PaneId, Problem, ProblemCode, SessionId};
use vs_pty::ExitInfo;
use vs_termstate::{Snapshot, SnapshotGap};

use crate::{encode, key_for_pane, pane_from_key, Frame, FrameOwned, IpcError, Op, MAX_FRAME};

/// Ключ control-кадра (всё, что не привязано к панели).
pub const CONTROL_KEY: u32 = 0;

/// Сообщение панели: `CreatePaneOk`, `PanesList`, `PaneExited`, `PaneStatus`, `Paused`.
#[derive(Clone, Debug)]
pub enum Response {
    /// `CreatePaneOk`: панель создана.
    PaneCreated {
        /// Идентификатор новой панели.
        pane: PaneId,
    },
    /// `SnapshotOk`: снимок экрана панели.
    Snapshot {
        /// Снимок из `vs_termstate`.
        snapshot: Snapshot,
    },
    /// `PanesList`: реестр живых панелей демона.
    Panes(Vec<PaneInfo>),
    /// `Ok`: `Ack`/`Close`/`Resize`/`Ping` выполнены.
    Ok,
}

/// Запрос к демону.
#[derive(Clone, Debug)]
pub enum Request {
    /// Создать панель по спецификации PTY.
    CreatePane {
        /// Сессия Vibe, к которой относится панель.
        session_id: SessionId,
        /// Спецификация процесса (argv/env/размер собирает CORE).
        spec: vs_model::PtySpec,
    },
    /// Записать байты в PTY панели.
    Write {
        /// Панель.
        pane: PaneId,
        /// Сырые байты клавиатуры/вставки.
        bytes: Vec<u8>,
    },
    /// Изменить размер PTY (TIOCSWINSZ ⇒ SIGWINCH).
    Resize {
        /// Панель.
        pane: PaneId,
        /// Строки.
        rows: u16,
        /// Колонки.
        cols: u16,
    },
    /// Закрыть панель (процесс добивается демоном).
    Close {
        /// Панель.
        pane: PaneId,
    },
    /// Запросить снапшот экрана.
    Snapshot {
        /// Панель.
        pane: PaneId,
    },
    /// Список панелей демона.
    ListPanes,
    /// Кредитное подтверждение полученных байтов.
    Ack {
        /// Панель.
        pane: PaneId,
        /// Сколько байтов клиент реально принял.
        bytes: u32,
    },
}

/// Событие демона (идёт клиенту без запроса).
#[derive(Clone, Debug)]
pub enum Event {
    /// Порция вывода панели.
    PaneData {
        /// Панель.
        pane: PaneId,
        /// Монотонный номер порции **в представлении получателя** (в заголовке §4.5 поля нет).
        seq: u32,
        /// Сырые байты терминала.
        bytes: Vec<u8>,
    },
    /// Наблюдаемый статус сессии (источник обязателен, §4.3).
    PaneStatus {
        /// Панель, из которой получен статус.
        pane: PaneId,
        /// Сессия.
        session_id: SessionId,
        /// Статус с источником и временем.
        status: ObservedStatus,
    },
    /// Процесс панели завершился.
    PaneExited {
        /// Панель.
        pane: PaneId,
        /// Код/сигнал завершения.
        exit: ExitInfo,
    },
    /// Демон урезал поток по кредитам.
    Paused {
        /// Панель.
        pane: PaneId,
        /// Сколько байтов выброшено.
        dropped_bytes: u64,
    },
    /// Ошибка на границе UI.
    Problem(Problem),
}

/// Запись реестра панелей.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PaneInfo {
    /// Панель.
    pub pane: PaneId,
    /// Сессия.
    pub session_id: SessionId,
    /// pid непосредственного ребёнка PTY.
    pub pid: u32,
    /// Строки PTY.
    pub rows: u16,
    /// Колонки PTY.
    pub cols: u16,
    /// Процесс жив.
    pub alive: bool,
}

// ---------------------------------------------------------------------------
// DTO провода
// ---------------------------------------------------------------------------

#[derive(Serialize, Deserialize)]
struct HelloRequest {
    token: String,
    protocol: u8,
}

#[derive(Serialize, Deserialize)]
struct HelloOkPayload {
    protocol: u8,
    pid: u32,
}

#[derive(Serialize, Deserialize)]
struct ErrorPayload {
    code: String,
    message: String,
}

#[derive(Serialize, Deserialize)]
struct CreatePanePayload {
    session_id: SessionId,
    spec: vs_model::PtySpec,
}

#[derive(Serialize, Deserialize)]
struct PanePayload {
    pane: PaneId,
}

#[derive(Serialize, Deserialize)]
struct ResizePayload {
    pane: PaneId,
    rows: u16,
    cols: u16,
}

#[derive(Serialize, Deserialize)]
struct AckPayload {
    pane: PaneId,
    bytes: u32,
}

#[derive(Serialize, Deserialize)]
struct PaneStatusPayload {
    pane: PaneId,
    session_id: SessionId,
    status: ObservedStatus,
}

#[derive(Serialize, Deserialize)]
struct ExitPayload {
    code: Option<i32>,
    signal: Option<i32>,
}

#[derive(Serialize, Deserialize)]
struct PausedPayload {
    pane: PaneId,
    dropped_bytes: u64,
}

/// Снимок на проводе: `ansi` упакован в base64, чтобы 2 MiB не превращались в 10 MiB JSON.
#[derive(Serialize, Deserialize)]
struct SnapshotWire {
    ansi_b64: String,
    rows: u16,
    cols: u16,
    truncated: bool,
    reason: Option<String>,
}

impl SnapshotWire {
    fn from_snapshot(snapshot: &Snapshot) -> Self {
        Self {
            ansi_b64: STANDARD.encode(&snapshot.ansi),
            rows: snapshot.rows,
            cols: snapshot.cols,
            truncated: snapshot.truncated,
            reason: snapshot.reason.map(reason_to_str).map(str::to_owned),
        }
    }

    fn into_snapshot(self) -> Result<Snapshot, IpcError> {
        let ansi = STANDARD
            .decode(self.ansi_b64.as_bytes())
            .map_err(|e| IpcError::Protocol(format!("snapshot ansi: {e}")))?;
        let reason = match self.reason.as_deref() {
            Some(raw) => Some(
                reason_from_str(raw)
                    .ok_or_else(|| IpcError::Protocol(format!("snapshot reason {raw}")))?,
            ),
            None => None,
        };
        Ok(Snapshot {
            ansi,
            rows: self.rows,
            cols: self.cols,
            truncated: self.truncated,
            reason,
        })
    }
}

fn reason_to_str(gap: SnapshotGap) -> &'static str {
    match gap {
        SnapshotGap::BudgetExceeded => "budget_exceeded",
        SnapshotGap::NoParser => "no_parser",
    }
}

fn reason_from_str(raw: &str) -> Option<SnapshotGap> {
    match raw {
        "budget_exceeded" => Some(SnapshotGap::BudgetExceeded),
        "no_parser" => Some(SnapshotGap::NoParser),
        _ => None,
    }
}

fn to_json<T: Serialize>(value: &T) -> Result<Vec<u8>, IpcError> {
    serde_json::to_vec(value).map_err(|e| IpcError::Protocol(format!("encode: {e}")))
}

fn from_json<T: for<'de> Deserialize<'de>>(bytes: &[u8]) -> Result<T, IpcError> {
    serde_json::from_slice(bytes).map_err(|e| IpcError::Protocol(format!("decode: {e}")))
}

// ---------------------------------------------------------------------------
// Hello / Error
// ---------------------------------------------------------------------------

/// `Hello` с токеном (§4.5: токен обязателен, иначе `Error{code:"unauthorized"}`).
///
/// S7 (docs/13 §2.3): ошибка сериализации возвращается, а не уходит пустым payload.
pub fn hello_request(token: &str) -> Result<Vec<u8>, IpcError> {
    let payload = serde_json::json!({ "token": token, "protocol": crate::PROTOCOL_VERSION });
    let bytes = to_json(&payload)?;
    let mut out = Vec::with_capacity(crate::HEADER_LEN + bytes.len());
    encode(
        &Frame {
            op: Op::Hello,
            key: CONTROL_KEY,
            payload: std::borrow::Cow::Owned(bytes),
        },
        &mut out,
    );
    Ok(out)
}

/// Разобрать `Hello` в токен.
pub fn decode_hello(payload: &[u8]) -> Result<String, IpcError> {
    let req: HelloRequest = from_json(payload)?;
    if req.protocol != crate::PROTOCOL_VERSION {
        return Err(IpcError::Protocol(format!(
            "hello protocol {} != {}",
            req.protocol,
            crate::PROTOCOL_VERSION
        )));
    }
    Ok(req.token)
}

/// `HelloOk` демона: протокол и pid (pid нужен клиенту для лога и `PidRecord`-сверки).
pub fn hello_ok(pid: u32) -> Result<Vec<u8>, IpcError> {
    let payload = to_json(&HelloOkPayload {
        protocol: crate::PROTOCOL_VERSION,
        pid,
    })?;
    let mut out = Vec::new();
    encode(
        &Frame {
            op: Op::HelloOk,
            key: CONTROL_KEY,
            payload: std::borrow::Cow::Owned(payload),
        },
        &mut out,
    );
    Ok(out)
}

/// Разобрать `HelloOk` в pid демона.
pub fn decode_hello_ok(payload: &[u8]) -> Result<(u8, u32), IpcError> {
    let ok: HelloOkPayload = from_json(payload)?;
    Ok((ok.protocol, ok.pid))
}

/// `Error`-кадр с кодом и сообщением.
pub fn error_frame(code: &str, message: &str) -> Result<Vec<u8>, IpcError> {
    let payload = error_payload(code, message)?;
    let mut out = Vec::new();
    encode(
        &Frame {
            op: Op::Error,
            key: CONTROL_KEY,
            payload: std::borrow::Cow::Owned(payload),
        },
        &mut out,
    );
    Ok(out)
}

/// Payload `Error`-кадра: `{"code": "...", "message": "..."}`.
///
/// S7: сериализация не «проглатывается» в пустой payload — ошибка уходит вызывающему.
pub fn error_payload(code: &str, message: &str) -> Result<Vec<u8>, IpcError> {
    to_json(&ErrorPayload {
        code: code.to_owned(),
        message: message.to_owned(),
    })
}

/// Разобрать payload `Error`-кадра в [`IpcError`].
pub fn decode_error(payload: &[u8]) -> IpcError {
    match from_json::<ErrorPayload>(payload) {
        Ok(err) if err.code == "unauthorized" => IpcError::Unauthorized,
        Ok(err) => IpcError::Remote {
            code: err.code,
            message: err.message,
        },
        Err(e) => e,
    }
}

/// Payload `Error`-кадра в [`Problem`] для UI.
#[must_use]
pub fn error_to_problem(payload: &[u8]) -> Problem {
    let (code, message) = match from_json::<ErrorPayload>(payload) {
        Ok(err) => (err.code, err.message),
        Err(e) => ("protocol".to_owned(), e.to_string()),
    };
    let problem_code = match code.as_str() {
        "unauthorized" | "protocol" => ProblemCode::DaemonProtocol,
        "pane_not_found" => ProblemCode::PaneNotFound,
        "spawn_failed" => ProblemCode::SpawnFailed,
        "daemon_down" => ProblemCode::DaemonDown,
        "io" => ProblemCode::Io,
        _ => ProblemCode::Internal,
    };
    Problem {
        code: problem_code,
        message: format!("{code}: {message}"),
        retryable: matches!(
            problem_code,
            ProblemCode::DaemonDown | ProblemCode::Io | ProblemCode::SpawnFailed
        ),
        detail: Some(code),
    }
}

// ---------------------------------------------------------------------------
// Request
// ---------------------------------------------------------------------------

/// Ключ кадра для запроса: панель → `(tab << 16) | leaf`, остальное → [`CONTROL_KEY`].
#[must_use]
pub fn request_key(req: &Request) -> u32 {
    match req {
        Request::CreatePane { .. } | Request::ListPanes => CONTROL_KEY,
        Request::Write { pane, .. }
        | Request::Resize { pane, .. }
        | Request::Close { pane }
        | Request::Snapshot { pane }
        | Request::Ack { pane, .. } => key_for_pane(*pane),
    }
}

/// Собрать кадр(ы) запроса. `Write` режется на чанки [`crate::CHUNK`], остальное — один кадр.
pub fn encode_request(req: &Request, out: &mut Vec<u8>) -> Result<(), IpcError> {
    let key = request_key(req);
    match req {
        Request::Write { pane, bytes } => {
            let key = key_for_pane(*pane);
            if bytes.is_empty() {
                push_raw(out, Op::Write, key, &[]);
                return Ok(());
            }
            for chunk in bytes.chunks(crate::CHUNK) {
                push_raw(out, Op::Write, key, chunk);
            }
            Ok(())
        }
        Request::CreatePane { session_id, spec } => {
            let payload = to_json(&CreatePanePayload {
                session_id: session_id.clone(),
                spec: spec.clone(),
            })?;
            push_json(out, Op::CreatePane, key, payload);
            Ok(())
        }
        Request::Resize { pane, rows, cols } => {
            let payload = to_json(&ResizePayload {
                pane: *pane,
                rows: *rows,
                cols: *cols,
            })?;
            push_json(out, Op::Resize, key, payload);
            Ok(())
        }
        Request::Close { pane } => {
            let payload = to_json(&PanePayload { pane: *pane })?;
            push_json(out, Op::Close, key, payload);
            Ok(())
        }
        Request::Snapshot { pane } => {
            let payload = to_json(&PanePayload { pane: *pane })?;
            push_json(out, Op::Snapshot, key, payload);
            Ok(())
        }
        Request::Ack { pane, bytes } => {
            let payload = to_json(&AckPayload {
                pane: *pane,
                bytes: *bytes,
            })?;
            push_json(out, Op::Ack, key, payload);
            Ok(())
        }
        Request::ListPanes => {
            push_json(out, Op::ListPanes, CONTROL_KEY, Vec::new());
            Ok(())
        }
    }
}

/// Разобрать кадр запроса.
pub fn decode_request(op: Op, key: u32, payload: &[u8]) -> Result<Request, IpcError> {
    match op {
        Op::CreatePane => {
            let parsed: CreatePanePayload = from_json(payload)?;
            Ok(Request::CreatePane {
                session_id: parsed.session_id,
                spec: parsed.spec,
            })
        }
        Op::Write => {
            if payload.len() > MAX_FRAME as usize {
                return Err(IpcError::Oversize(payload.len() as u32));
            }
            Ok(Request::Write {
                pane: pane_from_key(key),
                bytes: payload.to_vec(),
            })
        }
        Op::Resize => {
            let parsed: ResizePayload = from_json(payload)?;
            // S7 (docs/13 §2.3): нулевой размер ломает парсер экрана (NoParser) — валидируем здесь.
            if parsed.rows == 0 || parsed.cols == 0 {
                return Err(IpcError::Protocol(format!(
                    "resize с нулевым размером: {}x{}",
                    parsed.rows, parsed.cols
                )));
            }
            Ok(Request::Resize {
                pane: parsed.pane,
                rows: parsed.rows,
                cols: parsed.cols,
            })
        }
        Op::Close => {
            let parsed: PanePayload = from_json(payload)?;
            Ok(Request::Close { pane: parsed.pane })
        }
        Op::Snapshot => {
            let parsed: PanePayload = from_json(payload)?;
            Ok(Request::Snapshot { pane: parsed.pane })
        }
        Op::Ack => {
            let parsed: AckPayload = from_json(payload)?;
            Ok(Request::Ack {
                pane: parsed.pane,
                bytes: parsed.bytes,
            })
        }
        Op::ListPanes => Ok(Request::ListPanes),
        other => Err(IpcError::Protocol(format!(
            "op {other:?} не является запросом"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Response
// ---------------------------------------------------------------------------

/// Собрать кадр ответа на запрос с ключом `key`.
pub fn encode_response(resp: &Response, key: u32, out: &mut Vec<u8>) -> Result<(), IpcError> {
    match resp {
        Response::PaneCreated { pane } => {
            let payload = to_json(&PanePayload { pane: *pane })?;
            push_json(out, Op::CreatePaneOk, key, payload);
        }
        Response::Snapshot { snapshot } => {
            let payload = to_json(&SnapshotWire::from_snapshot(snapshot))?;
            if payload.len() as u32 > MAX_FRAME {
                return Err(IpcError::Oversize(payload.len() as u32));
            }
            push_json(out, Op::SnapshotOk, key, payload);
        }
        Response::Panes(panes) => {
            let payload = to_json(panes)?;
            push_json(out, Op::PanesList, key, payload);
        }
        Response::Ok => push_json(out, Op::Ack, key, Vec::new()),
    }
    Ok(())
}

/// Разобрать кадр ответа.
pub fn decode_response(op: Op, key: u32, payload: &[u8]) -> Result<Response, IpcError> {
    match op {
        Op::CreatePaneOk => {
            let parsed: PanePayload = from_json(payload)?;
            Ok(Response::PaneCreated { pane: parsed.pane })
        }
        Op::SnapshotOk => {
            let parsed: SnapshotWire = from_json(payload)?;
            Ok(Response::Snapshot {
                snapshot: parsed.into_snapshot()?,
            })
        }
        Op::PanesList => Ok(Response::Panes(from_json(payload)?)),
        Op::Ack => Ok(Response::Ok),
        Op::Error => Err(decode_error(payload)),
        other => Err(IpcError::Protocol(format!(
            "op {other:?} не является ответом (key {key})"
        ))),
    }
}

// ---------------------------------------------------------------------------
// Event
// ---------------------------------------------------------------------------

/// Собрать кадр события. `seq` не передаётся: поля `seq` в заголовке §4.5 нет.
pub fn encode_event(event: &Event, out: &mut Vec<u8>) -> Result<(), IpcError> {
    match event {
        Event::PaneData { pane, bytes, .. } => {
            let key = key_for_pane(*pane);
            for chunk in bytes.chunks(crate::CHUNK) {
                push_raw(out, Op::PaneData, key, chunk);
            }
        }
        Event::PaneStatus {
            pane,
            session_id,
            status,
        } => {
            let payload = to_json(&PaneStatusPayload {
                pane: *pane,
                session_id: session_id.clone(),
                status: status.clone(),
            })?;
            push_json(out, Op::PaneStatus, key_for_pane(*pane), payload);
        }
        Event::PaneExited { pane, exit } => {
            let payload = to_json(&ExitPayload {
                code: exit.code,
                signal: exit.signal,
            })?;
            push_json(out, Op::PaneExited, key_for_pane(*pane), payload);
        }
        Event::Paused {
            pane,
            dropped_bytes,
        } => {
            let payload = to_json(&PausedPayload {
                pane: *pane,
                dropped_bytes: *dropped_bytes,
            })?;
            push_json(out, Op::Paused, key_for_pane(*pane), payload);
        }
        Event::Problem(problem) => {
            let payload = error_payload(
                problem.detail.as_deref().unwrap_or("internal"),
                &problem.message,
            )?;
            push_json(out, Op::Error, CONTROL_KEY, payload);
        }
    }
    Ok(())
}

/// Разобрать кадр события. `seq` присваивает получатель — монотонно на панель.
pub fn decode_event(op: Op, key: u32, payload: &[u8], seq: u32) -> Result<Event, IpcError> {
    match op {
        Op::PaneData => Ok(Event::PaneData {
            pane: pane_from_key(key),
            seq,
            bytes: payload.to_vec(),
        }),
        Op::PaneStatus => {
            let parsed: PaneStatusPayload = from_json(payload)?;
            Ok(Event::PaneStatus {
                pane: parsed.pane,
                session_id: parsed.session_id,
                status: parsed.status,
            })
        }
        Op::PaneExited => {
            let parsed: ExitPayload = from_json(payload)?;
            Ok(Event::PaneExited {
                pane: pane_from_key(key),
                exit: ExitInfo {
                    code: parsed.code,
                    signal: parsed.signal,
                },
            })
        }
        Op::Paused => {
            let parsed: PausedPayload = from_json(payload)?;
            Ok(Event::Paused {
                pane: parsed.pane,
                dropped_bytes: parsed.dropped_bytes,
            })
        }
        Op::Error => Ok(Event::Problem(error_to_problem(payload))),
        other => Err(IpcError::Protocol(format!(
            "op {other:?} не является событием"
        ))),
    }
}

// ---------------------------------------------------------------------------
// helpers
// ---------------------------------------------------------------------------

fn push_json(out: &mut Vec<u8>, op: Op, key: u32, payload: Vec<u8>) {
    let frame = Frame {
        op,
        key,
        payload: std::borrow::Cow::Owned(payload),
    };
    encode(&frame, out);
}

fn push_raw(out: &mut Vec<u8>, op: Op, key: u32, payload: &[u8]) {
    let frame = Frame {
        op,
        key,
        payload: std::borrow::Cow::Borrowed(payload),
    };
    encode(&frame, out);
}

/// Разбор кадра, пришедшего от демона, в [`Response`] либо [`Event`].
///
/// Возвращает `Err(Protocol)`, если opcode не относится ни к ответам, ни к событиям.
pub fn classify(frame: &FrameOwned, seq: u32) -> Result<Incoming, IpcError> {
    match frame.op {
        Op::CreatePaneOk | Op::SnapshotOk | Op::PanesList | Op::Ack => Ok(Incoming::Response(
            decode_response(frame.op, frame.key, &frame.payload)?,
        )),
        Op::PaneData | Op::PaneStatus | Op::PaneExited | Op::Paused => Ok(Incoming::Event(
            decode_event(frame.op, frame.key, &frame.payload, seq)?,
        )),
        Op::Error => Err(decode_error(&frame.payload)),
        other => Err(IpcError::Protocol(format!("неожиданный op {other:?}"))),
    }
}

/// Классифицированный входящий кадр.
#[derive(Debug)]
pub enum Incoming {
    /// Ответ на запрос.
    Response(Response),
    /// Асинхронное событие.
    Event(Event),
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::{BlockKind, SessionStatus, StatusSource, TabId};

    fn pane(tab: u32, leaf: u16) -> PaneId {
        PaneId {
            tab: TabId(tab),
            leaf,
        }
    }

    fn spec() -> vs_model::PtySpec {
        vs_model::PtySpec {
            program: "/home/u/.local/bin/vibe".to_owned(),
            args: vec!["--resume".to_owned(), "sess-1".to_owned()],
            cwd: "/home/u/proj".to_owned(),
            env: vec![("TERM".to_owned(), "xterm-256color".to_owned())],
            rows: 40,
            cols: 120,
            detach: true,
        }
    }

    fn roundtrip_request(req: Request) {
        let mut wire = Vec::new();
        encode_request(&req, &mut wire).expect("encode");
        let mut cursor: &[u8] = &wire;
        let frame = crate::decode(&mut cursor).expect("decode").expect("кадр");
        assert!(cursor.is_empty());
        assert_eq!(frame.key, request_key(&req));
        let decoded = decode_request(frame.op, frame.key, &frame.payload).expect("request");
        assert_eq!(format!("{decoded:?}"), format!("{req:?}"));
    }

    #[test]
    fn request_roundtrip_all_variants() {
        roundtrip_request(Request::CreatePane {
            session_id: "sess-1".to_owned(),
            spec: spec(),
        });
        roundtrip_request(Request::Write {
            pane: pane(1, 0),
            bytes: b"ls -la\r".to_vec(),
        });
        roundtrip_request(Request::Resize {
            pane: pane(2, 1),
            rows: 50,
            cols: 200,
        });
        roundtrip_request(Request::Close { pane: pane(3, 0) });
        roundtrip_request(Request::Snapshot { pane: pane(4, 5) });
        roundtrip_request(Request::ListPanes);
        roundtrip_request(Request::Ack {
            pane: pane(6, 0),
            bytes: 4096,
        });
    }

    #[test]
    fn write_payload_is_raw_and_chunked() {
        let bytes: Vec<u8> = (0..(crate::CHUNK * 2 + 5))
            .map(|i| (i % 256) as u8)
            .collect();
        let mut wire = Vec::new();
        encode_request(
            &Request::Write {
                pane: pane(1, 1),
                bytes: bytes.clone(),
            },
            &mut wire,
        )
        .expect("encode");
        let mut cursor: &[u8] = &wire;
        let mut collected = Vec::new();
        let mut frames = 0;
        while !cursor.is_empty() {
            let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
            assert_eq!(frame.op, Op::Write);
            assert_eq!(frame.key, key_for_pane(pane(1, 1)));
            assert_eq!(frame.payload.len().min(crate::CHUNK), frame.payload.len());
            collected.extend_from_slice(&frame.payload);
            frames += 1;
        }
        assert_eq!(frames, 3);
        assert_eq!(collected, bytes);
        // Сырые байты не прошли через JSON: кадр несёт их один в один.
        assert_eq!(wire[3], 0, "Write идёт без JSON-флага");
    }

    #[test]
    fn empty_write_is_single_empty_frame() {
        let mut wire = Vec::new();
        encode_request(
            &Request::Write {
                pane: pane(1, 0),
                bytes: Vec::new(),
            },
            &mut wire,
        )
        .expect("encode");
        let mut cursor: &[u8] = &wire;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        assert!(frame.payload.is_empty());
        assert!(cursor.is_empty());
    }

    #[test]
    fn response_roundtrip_all_variants() {
        let snapshot = Snapshot {
            ansi: b"\x1b[1;32mhi\x1b[0m".to_vec(),
            rows: 24,
            cols: 80,
            truncated: true,
            reason: Some(SnapshotGap::NoParser),
        };
        let cases = vec![
            Response::PaneCreated { pane: pane(1, 2) },
            Response::Snapshot {
                snapshot: snapshot.clone(),
            },
            Response::Panes(vec![PaneInfo {
                pane: pane(7, 0),
                session_id: "s".to_owned(),
                pid: 42,
                rows: 40,
                cols: 120,
                alive: true,
            }]),
            Response::Ok,
        ];
        for resp in cases {
            let mut wire = Vec::new();
            encode_response(&resp, 0x0001_0002, &mut wire).expect("encode");
            let mut cursor: &[u8] = &wire;
            let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
            assert_eq!(frame.key, 0x0001_0002);
            let decoded = decode_response(frame.op, frame.key, &frame.payload).expect("response");
            match (&resp, &decoded) {
                (Response::Snapshot { snapshot: a }, Response::Snapshot { snapshot: b }) => {
                    assert_eq!(a.ansi, b.ansi);
                    assert_eq!(a.rows, b.rows);
                    assert_eq!(a.cols, b.cols);
                    assert_eq!(a.truncated, b.truncated);
                    assert_eq!(a.reason, b.reason);
                }
                _ => assert_eq!(format!("{decoded:?}"), format!("{resp:?}")),
            }
        }
    }

    #[test]
    fn snapshot_ansi_is_base64_encoded() {
        let snapshot = Snapshot {
            ansi: vec![0xff; 1024],
            rows: 1,
            cols: 1,
            truncated: false,
            reason: None,
        };
        let mut wire = Vec::new();
        encode_response(&Response::Snapshot { snapshot }, 0, &mut wire).expect("encode");
        let text = String::from_utf8_lossy(&wire);
        assert!(
            !text.contains("\\u{fffd}"),
            "бинарные байты не должны попадать в JSON"
        );
        assert!(wire.len() < 2000, "base64 не раздувает кадр сверх меры");
    }

    #[test]
    fn event_roundtrip_all_variants() {
        let status = ObservedStatus {
            status: SessionStatus::Blocked {
                kind: BlockKind::Permission,
            },
            source: StatusSource::Osc7501,
            at_ms: 1_700_000_000_001,
        };
        let events = vec![
            Event::PaneStatus {
                pane: pane(1, 0),
                session_id: "sess-1".to_owned(),
                status: status.clone(),
            },
            Event::PaneExited {
                pane: pane(2, 3),
                exit: ExitInfo {
                    code: None,
                    signal: Some(9),
                },
            },
            Event::Paused {
                pane: pane(4, 0),
                dropped_bytes: 8192,
            },
            Event::Problem(Problem {
                code: ProblemCode::DaemonDown,
                message: "нет демона".to_owned(),
                retryable: true,
                detail: Some("daemon_down".to_owned()),
            }),
        ];
        for event in events {
            let mut wire = Vec::new();
            encode_event(&event, &mut wire).expect("encode");
            let mut cursor: &[u8] = &wire;
            let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
            let decoded = decode_event(frame.op, frame.key, &frame.payload, 5).expect("event");
            match (&event, &decoded) {
                (Event::PaneStatus { status: a, .. }, Event::PaneStatus { status: b, .. }) => {
                    assert_eq!(format!("{a:?}"), format!("{b:?}"));
                }
                (
                    Event::Problem(Problem { code: a, .. }),
                    Event::Problem(Problem { code: b, .. }),
                ) => assert_eq!(a, b),
                _ => assert_eq!(format!("{decoded:?}"), format!("{event:?}")),
            }
        }
    }

    #[test]
    fn pane_data_event_is_raw_and_seq_from_caller() {
        let event = Event::PaneData {
            pane: pane(3, 1),
            seq: 0,
            bytes: b"\x1b[1mout\x1b[0m".to_vec(),
        };
        let mut wire = Vec::new();
        encode_event(&event, &mut wire).expect("encode");
        let mut cursor: &[u8] = &wire;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        assert_eq!(frame.op, Op::PaneData);
        assert_eq!(frame.key, key_for_pane(pane(3, 1)));
        assert_eq!(frame.payload, b"\x1b[1mout\x1b[0m");
        match decode_event(frame.op, frame.key, &frame.payload, 42).expect("event") {
            Event::PaneData {
                pane: got_pane,
                seq,
                bytes,
            } => {
                assert_eq!(got_pane, pane(3, 1));
                assert_eq!(seq, 42, "seq присваивает получатель");
                assert_eq!(bytes, b"\x1b[1mout\x1b[0m".to_vec());
            }
            other => panic!("ожидали PaneData, получили {other:?}"),
        }
    }

    #[test]
    fn hello_carries_token_and_protocol() {
        let frame_bytes = hello_request("tok-1").unwrap();
        let mut cursor: &[u8] = &frame_bytes;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        assert_eq!(frame.op, Op::Hello);
        assert_eq!(frame.key, CONTROL_KEY);
        assert_eq!(decode_hello(&frame.payload).expect("token"), "tok-1");

        let bad = br#"{"token":"t","protocol":99}"#;
        match decode_hello(bad) {
            Err(IpcError::Protocol(msg)) => assert!(msg.contains("protocol"), "{msg}"),
            other => panic!("ожидали Protocol, получили {other:?}"),
        }
    }

    #[test]
    fn hello_ok_and_error_frames() {
        let frame_bytes = hello_ok(777).unwrap();
        let mut cursor: &[u8] = &frame_bytes;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        assert_eq!(frame.op, Op::HelloOk);
        assert_eq!(
            decode_hello_ok(&frame.payload).expect("hello ok"),
            (crate::PROTOCOL_VERSION, 777)
        );

        match decode_error(&error_payload("unauthorized", "no token").unwrap()) {
            IpcError::Unauthorized => {}
            other => panic!("ожидали Unauthorized, получили {other:?}"),
        }
        match decode_error(&error_payload("pane_not_found", "pane t1:0").unwrap()) {
            IpcError::Remote { code, .. } => assert_eq!(code, "pane_not_found"),
            other => panic!("ожидали Remote, получили {other:?}"),
        }

        let problem = error_to_problem(&error_payload("spawn_failed", "boom").unwrap());
        assert_eq!(problem.code, ProblemCode::SpawnFailed);
        assert!(problem.retryable);
        let io = error_to_problem(&error_payload("io", "disk").unwrap());
        assert_eq!(io.code, ProblemCode::Io);
        let unknown = error_to_problem(&error_payload("wat", "?").unwrap());
        assert_eq!(unknown.code, ProblemCode::Internal);
        assert!(!unknown.retryable);
        assert_eq!(
            error_to_problem(b"not json").code,
            ProblemCode::DaemonProtocol
        );

        // error_frame — целый кадр, а не payload.
        let mut cursor: &[u8] = &error_frame("unauthorized", "bad").unwrap();
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        assert_eq!(frame.op, Op::Error);
        assert!(matches!(
            decode_error(&frame.payload),
            IpcError::Unauthorized
        ));
    }

    #[test]
    fn classify_splits_responses_and_events() {
        let mut wire = Vec::new();
        encode_response(&Response::Ok, 7, &mut wire).expect("encode");
        let mut cursor: &[u8] = &wire;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        match classify(&frame, 1).expect("classify") {
            Incoming::Response(Response::Ok) => {}
            other => panic!("ожидали Response(Ok), получили {other:?}"),
        }

        let mut wire = Vec::new();
        encode_event(
            &Event::Paused {
                pane: pane(1, 1),
                dropped_bytes: 5,
            },
            &mut wire,
        )
        .expect("encode");
        let mut cursor: &[u8] = &wire;
        let frame = crate::decode(&mut cursor).expect("decode").expect("frame");
        match classify(&frame, 3).expect("classify") {
            Incoming::Event(Event::Paused { dropped_bytes, .. }) => assert_eq!(dropped_bytes, 5),
            other => panic!("ожидали Event(Paused), получили {other:?}"),
        }

        let frame = FrameOwned {
            op: Op::Hello,
            key: 0,
            payload: Vec::new(),
        };
        assert!(matches!(classify(&frame, 0), Err(IpcError::Protocol(_))));
        let frame = FrameOwned {
            op: Op::Error,
            key: 0,
            payload: error_payload("unauthorized", "x").unwrap(),
        };
        assert!(matches!(classify(&frame, 0), Err(IpcError::Unauthorized)));
    }

    #[test]
    fn wrong_op_for_request_and_response_is_error() {
        assert!(matches!(
            decode_request(Op::PaneData, 0, b""),
            Err(IpcError::Protocol(_))
        ));
        assert!(matches!(
            decode_response(Op::Write, 0, b""),
            Err(IpcError::Protocol(_))
        ));
        assert!(matches!(
            decode_event(Op::Hello, 0, b"", 1),
            Err(IpcError::Protocol(_))
        ));
        assert!(matches!(
            decode_request(Op::Resize, 0, b"not json"),
            Err(IpcError::Protocol(_))
        ));
    }
}

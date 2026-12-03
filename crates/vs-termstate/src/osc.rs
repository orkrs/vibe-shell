//! OSC-сканер: `ESC ] … BEL|ST` через границы чанков.
//!
//! Источник формата — `docs/08-verified-facts.md` §3:
//! * `ESC]7501;state=idle:app=vibe ST`, при работе `state=working:app=vibe:msg=<base64>`,
//!   дальше `state=done`, `state=error`, `state=blocked:kind=permission|question`;
//! * заголовок — **OSC 0**: `ESC]0;Vibe BEL` / `>> Vibe` / `? Vibe`;
//! * `ESC]7501;?` vibe присылает сам, отвечать **нельзя** (переключает `use_protocol_presentation`
//!   и заголовок перестаёт декорироваться);
//! * OSC 11 и OSC 4 в потоке есть, но для статуса не нужны → игнорируются;
//! * `OSC 133` vibe не эмитит вообще → в цепочке отсутствует.
//!
//! Сканер только читает байты: у него нет writer'а и он не порождает ни одного байта наружу.

use base64::Engine as _;
use vs_model::BlockKind;

use crate::ProgramStatus;

/// Максимальный размер полезной нагрузки одного OSC. Длиннее — отбрасываем целиком,
/// чтобы поток `cat /dev/urandom` не съел память.
const OSC_MAX_PAYLOAD: usize = 8192;

/// Разобранный отчёт `ESC]7501;…`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Osc7501Report {
    /// Состояние программы (факт §3).
    pub status: ProgramStatus,
    /// `app=vibe`; `None`, если поля нет.
    pub app: Option<String>,
    /// Декодированный `msg` (base64 → UTF-8). `None`, если поля нет или base64 битая.
    pub msg: Option<String>,
}

/// Событие, найденное сканером в потоке.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OscEvent {
    /// Отчёт о статусе `ESC]7501;state=…`.
    Status(Osc7501Report),
    /// Запрос `ESC]7501;?`. Отвечать запрещено (факт §3, ADR-0004) — факт только считается.
    StatusQuery,
    /// Заголовок окна `ESC]0;<title>`.
    Title(String),
    /// `BEL` вне OSC (не терминатор последовательности).
    Bell,
}

/// `payload` — содержимое OSC **после** `7501;` (допускается и полный вид `7501;state=…`).
///
/// Возвращает `None`, если состояние неизвестно или `blocked` пришёл без известного `kind=`:
/// крейт не выдумывает статусов (факт §3 перечисляет ровно `permission|question`).
#[must_use]
pub fn parse_osc7501(payload: &[u8]) -> Option<ProgramStatus> {
    parse_osc7501_report(payload).map(|report| report.status)
}

/// Полный разбор отчёта 7501: статус + `app` + декодированный `msg`.
#[must_use]
pub fn parse_osc7501_report(payload: &[u8]) -> Option<Osc7501Report> {
    let text = std::str::from_utf8(payload).ok()?;
    let text = text.strip_prefix("7501;").unwrap_or(text);
    let mut state: Option<&str> = None;
    let mut kind: Option<&str> = None;
    let mut app: Option<String> = None;
    let mut msg: Option<String> = None;
    for field in text.split(':') {
        let Some((key, value)) = field.split_once('=') else {
            continue;
        };
        match key {
            "state" => state = Some(value),
            "kind" => kind = Some(value),
            "app" => app = Some(value.to_owned()),
            "msg" => msg = decode_msg(value),
            // Неизвестные поля игнорируем: формат может расшириться (R-5).
            _ => {}
        }
    }
    let status = parse_state(state?, kind)?;
    Some(Osc7501Report { status, app, msg })
}

fn parse_state(state: &str, kind: Option<&str>) -> Option<ProgramStatus> {
    match state {
        "idle" => Some(ProgramStatus::Idle),
        "working" => Some(ProgramStatus::Working),
        "done" => Some(ProgramStatus::Done),
        "error" => Some(ProgramStatus::Error),
        "blocked" => match kind {
            Some("permission") => Some(ProgramStatus::Blocked(BlockKind::Permission)),
            Some("question") => Some(ProgramStatus::Blocked(BlockKind::Question)),
            _ => None,
        },
        _ => None,
    }
}

/// `msg` — base64 (факт §3). Битая строка не роняет пайплайн: `None`.
fn decode_msg(value: &str) -> Option<String> {
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine
        .decode(value)
        .or_else(|_| base64::engine::general_purpose::STANDARD_NO_PAD.decode(value))
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// Заголовок OSC 0 → статус. Факт §3: `Vibe` (idle), `>> Vibe` (working), `? Vibe` (blocked).
///
/// У блокировки в заголовке нет `kind=`, поэтому источник `WindowTitle` даёт
/// `BlockKind::Permission` — в UI он помечается как «эвристика» (`ObservedStatus::heuristic()`).
#[must_use]
pub fn parse_osc0_title(payload: &str) -> Option<ProgramStatus> {
    match payload.trim() {
        "Vibe" => Some(ProgramStatus::Idle),
        ">> Vibe" => Some(ProgramStatus::Working),
        "? Vibe" => Some(ProgramStatus::Blocked(BlockKind::Permission)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScanState {
    Ground,
    Escape,
    Osc,
    OscEscape,
    Discard,
    DiscardEscape,
}

/// Инкрементальный сканер. Один экземпляр на панель, переживает разрезы на любые чанки.
#[derive(Clone, Debug)]
pub struct OscScanner {
    state: ScanState,
    payload: Vec<u8>,
    overflow: bool,
    dropped_payloads: u64,
}

impl Default for OscScanner {
    fn default() -> Self {
        Self::new()
    }
}

impl OscScanner {
    #[must_use]
    pub fn new() -> Self {
        Self {
            state: ScanState::Ground,
            payload: Vec::new(),
            overflow: false,
            dropped_payloads: 0,
        }
    }

    /// Сколько OSC-последовательностей отброшено из-за переполнения полезной нагрузки.
    #[must_use]
    pub fn dropped_payloads(&self) -> u64 {
        self.dropped_payloads
    }

    /// Скармливает байты, возвращает найденные события **в порядке появления**.
    pub fn push(&mut self, bytes: &[u8]) -> Vec<OscEvent> {
        let mut events = Vec::new();
        for &byte in bytes {
            match self.state {
                ScanState::Ground => match byte {
                    0x1b => self.state = ScanState::Escape,
                    0x07 => events.push(OscEvent::Bell),
                    _ => {}
                },
                ScanState::Escape => match byte {
                    b']' => {
                        self.state = ScanState::Osc;
                        self.payload.clear();
                        self.overflow = false;
                    }
                    0x1b => self.state = ScanState::Escape,
                    _ => self.state = ScanState::Ground,
                },
                ScanState::Osc => match byte {
                    0x07 => {
                        self.finish(&mut events);
                        self.state = ScanState::Ground;
                    }
                    0x1b => self.state = ScanState::OscEscape,
                    _ => self.push_payload(byte),
                },
                ScanState::OscEscape => match byte {
                    b'\\' => {
                        self.finish(&mut events);
                        self.state = ScanState::Ground;
                    }
                    0x1b => self.state = ScanState::OscEscape,
                    _ => {
                        self.push_payload(0x1b);
                        self.push_payload(byte);
                        self.state = if self.overflow {
                            ScanState::Discard
                        } else {
                            ScanState::Osc
                        };
                    }
                },
                ScanState::Discard => match byte {
                    0x07 => self.state = ScanState::Ground,
                    0x1b => self.state = ScanState::DiscardEscape,
                    _ => {}
                },
                ScanState::DiscardEscape => match byte {
                    b'\\' => self.state = ScanState::Ground,
                    0x1b => self.state = ScanState::DiscardEscape,
                    _ => self.state = ScanState::Discard,
                },
            }
        }
        events
    }

    fn push_payload(&mut self, byte: u8) {
        if self.payload.len() >= OSC_MAX_PAYLOAD {
            self.overflow = true;
            self.payload.clear();
            self.dropped_payloads += 1;
            self.state = ScanState::Discard;
            return;
        }
        self.payload.push(byte);
    }

    fn finish(&mut self, events: &mut Vec<OscEvent>) {
        if self.overflow {
            self.overflow = false;
            self.payload.clear();
            return;
        }
        let payload = std::mem::take(&mut self.payload);
        let Some((code, rest)) = split_code(&payload) else {
            return;
        };
        match code {
            7501 => {
                let text = String::from_utf8_lossy(rest);
                if text.trim() == "?" {
                    events.push(OscEvent::StatusQuery);
                } else if let Some(report) = parse_osc7501_report(rest) {
                    events.push(OscEvent::Status(report));
                }
            }
            // Заголовок vibe — только OSC 0 (факт §3). OSC 1/2 в потоке не наблюдались.
            0 => events.push(OscEvent::Title(String::from_utf8_lossy(rest).into_owned())),
            // OSC 11/4 и прочее к статусу отношения не имеют → игнор (T08).
            _ => {}
        }
    }
}

/// `b"7501;…"` → `(7501, b"…")`.
fn split_code(payload: &[u8]) -> Option<(u16, &[u8])> {
    let sep = payload.iter().position(|&b| b == b';')?;
    let code = std::str::from_utf8(&payload[..sep]).ok()?.parse().ok()?;
    Some((code, &payload[sep + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::BlockKind;

    #[test]
    fn parse_osc7501_states() {
        assert_eq!(
            parse_osc7501(b"state=idle:app=vibe"),
            Some(ProgramStatus::Idle)
        );
        assert_eq!(
            parse_osc7501(b"state=working:app=vibe"),
            Some(ProgramStatus::Working)
        );
        assert_eq!(
            parse_osc7501(b"state=done:app=vibe"),
            Some(ProgramStatus::Done)
        );
        assert_eq!(
            parse_osc7501(b"state=error:app=vibe"),
            Some(ProgramStatus::Error)
        );
        assert_eq!(
            parse_osc7501(b"state=blocked:kind=permission:app=vibe"),
            Some(ProgramStatus::Blocked(BlockKind::Permission))
        );
        assert_eq!(
            parse_osc7501(b"state=blocked:kind=question:app=vibe"),
            Some(ProgramStatus::Blocked(BlockKind::Question))
        );
    }

    #[test]
    fn parse_osc7501_accepts_full_payload_and_unknown_fields() {
        assert_eq!(
            parse_osc7501(b"7501;state=idle:app=vibe"),
            Some(ProgramStatus::Idle)
        );
        // Лишние поля не ломают разбор (формат может расшириться).
        assert_eq!(
            parse_osc7501(b"state=working:app=vibe:future=42"),
            Some(ProgramStatus::Working)
        );
    }

    #[test]
    fn parse_osc7501_rejects_unknown_and_incomplete() {
        assert_eq!(parse_osc7501(b"state=mystery:app=vibe"), None);
        assert_eq!(parse_osc7501(b"state=blocked:app=vibe"), None); // нет kind
        assert_eq!(parse_osc7501(b"state=blocked:kind=other"), None); // неизвестный kind
        assert_eq!(parse_osc7501(b"app=vibe"), None); // нет state
        assert_eq!(parse_osc7501(b""), None);
        // Не UTF-8 — не отчёт, а не паника.
        assert_eq!(parse_osc7501(&[0xff, 0xfe]), None);
        // `?` — запрос, а не статус.
        assert_eq!(parse_osc7501(b"?"), None);
    }

    #[test]
    fn parse_msg_is_base64_and_tolerates_garbage() {
        let good = parse_osc7501_report(b"state=working:app=vibe:msg=UnVubmluZw==").unwrap();
        assert_eq!(good.msg.as_deref(), Some("Running"));
        assert_eq!(good.app.as_deref(), Some("vibe"));
        // base64 без padding тоже принимается.
        let nopad = parse_osc7501_report(b"state=working:msg=UnVubmluZw").unwrap();
        assert_eq!(nopad.msg.as_deref(), Some("Running"));
        // Битая строка не роняет пайплайн: статус есть, сообщения нет.
        let broken = parse_osc7501_report(b"state=working:msg=***not-base64***").unwrap();
        assert_eq!(broken.status, ProgramStatus::Working);
        assert_eq!(broken.msg, None);
    }

    #[test]
    fn parse_osc0_title_forms() {
        assert_eq!(parse_osc0_title("Vibe"), Some(ProgramStatus::Idle));
        assert_eq!(parse_osc0_title(">> Vibe"), Some(ProgramStatus::Working));
        assert_eq!(
            parse_osc0_title("? Vibe"),
            Some(ProgramStatus::Blocked(BlockKind::Permission))
        );
        assert_eq!(parse_osc0_title("  Vibe  "), Some(ProgramStatus::Idle));
        assert_eq!(parse_osc0_title("bash"), None);
        assert_eq!(parse_osc0_title(""), None);
    }

    #[test]
    fn scanner_splits_osc_across_single_byte_chunks() {
        let bytes = b"\x1b]0;Vibe\x07\x1b]7501;state=idle:app=vibe\x1b\\";
        let whole = OscScanner::new().push(bytes);

        let mut scanner = OscScanner::new();
        let mut split = Vec::new();
        for byte in bytes {
            split.extend(scanner.push(&[*byte]));
        }
        assert_eq!(whole, split);
        assert_eq!(
            split,
            vec![
                OscEvent::Title("Vibe".to_owned()),
                OscEvent::Status(Osc7501Report {
                    status: ProgramStatus::Idle,
                    app: Some("vibe".to_owned()),
                    msg: None,
                }),
            ]
        );
    }

    #[test]
    fn scanner_reports_query_and_ignores_unrelated_osc() {
        let mut scanner = OscScanner::new();
        let events =
            scanner.push(b"\x1b]11;?\x07\x1b]4;0;?\x1b\\\x1b]7501;?\x1b\\\x1b]10;rgb:0/0/0\x07");
        assert_eq!(events, vec![OscEvent::StatusQuery]);
        // Запрос повторяется — факт считается каждый раз, ответа не появляется:
        // единственный результат `push` — события, байтов наружу сканер не отдаёт.
        assert_eq!(
            scanner.push(b"\x1b]7501;?\x1b\\"),
            vec![OscEvent::StatusQuery]
        );
    }

    #[test]
    fn scanner_distinguishes_bell_from_terminator() {
        let events = OscScanner::new().push(b"a\x07b\x1b]0;Vibe\x07c\x07");
        assert_eq!(
            events,
            vec![
                OscEvent::Bell,
                OscEvent::Title("Vibe".to_owned()),
                OscEvent::Bell,
            ]
        );
    }

    #[test]
    fn scanner_drops_oversized_osc_and_keeps_stream_alive() {
        let mut scanner = OscScanner::new();
        let mut huge = Vec::from(&b"\x1b]0;"[..]);
        huge.extend(std::iter::repeat_n(b'x', OSC_MAX_PAYLOAD + 10));
        huge.extend_from_slice(b"\x07");
        let events = scanner.push(&huge);
        assert!(events.is_empty());
        assert_eq!(scanner.dropped_payloads(), 1);
        // Следующая последовательность разбирается нормально.
        let events = scanner.push(b"\x1b]7501;state=done:app=vibe\x07");
        assert_eq!(
            events,
            vec![OscEvent::Status(Osc7501Report {
                status: ProgramStatus::Done,
                app: Some("vibe".to_owned()),
                msg: None,
            })]
        );
    }

    #[test]
    fn scanner_handles_esc_apex_inside_payload() {
        // `ESC` перед терминатором, но не `ST`: ESC должен остаться в payload.
        let events = OscScanner::new().push(b"\x1b]0;Vi\x1bb\x1b\\");
        assert_eq!(events, vec![OscEvent::Title("Vi\x1bb".to_owned())]);
    }
}

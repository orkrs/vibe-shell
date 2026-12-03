//! Кадры протокола демон↔UI (T13): формат, кодеки, ошибки.
//!
//! Формат — буквально docs/09 §4.5, см. таблицу в документации крейта ([`crate`]).
//! Кодек потоковый: [`decode`] не потребляет неполный кадр и возвращает `Ok(None)`.

use std::borrow::Cow;

use vs_model::PaneId;

/// Маркер начала кадра: `'v'` (0x76). Своё значение, с Orca (0x74) несовместимо.
pub const MAGIC: u8 = 0x76;
/// Версия формата. Меняется только вместе с opcodes и записью в `docs/contracts-changelog.md`.
pub const PROTOCOL_VERSION: u8 = 1;
/// Максимальный payload одного кадра: 8 MiB (§4.5).
pub const MAX_FRAME: u32 = 8 * 1024 * 1024;
/// Размер чанка вывода (как у референса, факт §4); сам формат — свой.
pub const CHUNK: usize = 48 * 1024;
/// Длина заголовка кадра в байтах.
pub const HEADER_LEN: usize = 12;
/// Флаг «payload — JSON UTF-8».
pub const FLAG_JSON: u8 = 0x01;

/// Opcode кадра (§4.5, значения менять нельзя без bump [`PROTOCOL_VERSION`]).
#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Op {
    /// `Hello` (0x01): `{"token": "...", "protocol": 1}`.
    Hello = 0x01,
    /// `HelloOk` (0x02): `{"protocol": 1, "pid": <pid демона>}`.
    HelloOk = 0x02,
    /// `CreatePane` (0x10).
    CreatePane = 0x10,
    /// `CreatePaneOk` (0x11).
    CreatePaneOk = 0x11,
    /// `Write` (0x12): сырые байты клавиатуры.
    Write = 0x12,
    /// `Resize` (0x13).
    Resize = 0x13,
    /// `Close` (0x14).
    Close = 0x14,
    /// `Ack` (0x15): кредитное подтверждение.
    Ack = 0x15,
    /// `Snapshot` (0x16): запрос снапшота панели.
    Snapshot = 0x16,
    /// `ListPanes` (0x17).
    ListPanes = 0x17,
    /// `PaneData` (0x20): сырые байты вывода.
    PaneData = 0x20,
    /// `PaneExited` (0x21).
    PaneExited = 0x21,
    /// `PaneStatus` (0x22).
    PaneStatus = 0x22,
    /// `SnapshotOk` (0x23).
    SnapshotOk = 0x23,
    /// `PanesList` (0x24).
    PanesList = 0x24,
    /// `Paused` (0x25): демон урезал поток.
    Paused = 0x25,
    /// `Ping` (0x30).
    Ping = 0x30,
    /// `Pong` (0x31).
    Pong = 0x31,
    /// `Error` (0x7f): `{"code": "...", "message": "..."}`.
    Error = 0x7f,
}

impl Op {
    /// Все известные opcodes в порядке объявления — используется тестами и реестром демона.
    pub const ALL: &'static [Op] = &[
        Op::Hello,
        Op::HelloOk,
        Op::CreatePane,
        Op::CreatePaneOk,
        Op::Write,
        Op::Resize,
        Op::Close,
        Op::Ack,
        Op::Snapshot,
        Op::ListPanes,
        Op::PaneData,
        Op::PaneExited,
        Op::PaneStatus,
        Op::SnapshotOk,
        Op::PanesList,
        Op::Paused,
        Op::Ping,
        Op::Pong,
        Op::Error,
    ];

    /// Число, которое уходит в байт `op`.
    #[must_use]
    pub const fn as_u8(self) -> u8 {
        self as u8
    }

    /// Разбор байта `op`; `None` — opcode не из этого протокола.
    #[must_use]
    pub const fn from_u8(byte: u8) -> Option<Self> {
        match byte {
            0x01 => Some(Op::Hello),
            0x02 => Some(Op::HelloOk),
            0x10 => Some(Op::CreatePane),
            0x11 => Some(Op::CreatePaneOk),
            0x12 => Some(Op::Write),
            0x13 => Some(Op::Resize),
            0x14 => Some(Op::Close),
            0x15 => Some(Op::Ack),
            0x16 => Some(Op::Snapshot),
            0x17 => Some(Op::ListPanes),
            0x20 => Some(Op::PaneData),
            0x21 => Some(Op::PaneExited),
            0x22 => Some(Op::PaneStatus),
            0x23 => Some(Op::SnapshotOk),
            0x24 => Some(Op::PanesList),
            0x25 => Some(Op::Paused),
            0x30 => Some(Op::Ping),
            0x31 => Some(Op::Pong),
            0x7f => Some(Op::Error),
            _ => None,
        }
    }

    /// Нужен ли сырой payload без JSON-переупаковки.
    #[must_use]
    pub const fn carries_raw_bytes(self) -> bool {
        matches!(self, Op::Write | Op::PaneData)
    }
}

impl TryFrom<u8> for Op {
    type Error = IpcError;

    fn try_from(value: u8) -> Result<Self, IpcError> {
        Op::from_u8(value)
            .ok_or_else(|| IpcError::Protocol(format!("unknown opcode 0x{value:02x}")))
    }
}

/// Кадр на отправку (payload может быть заимствованным).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame<'a> {
    /// Opcode.
    pub op: Op,
    /// Ключ панели (`(tab << 16) | leaf`) либо 0 у control-кадров.
    pub key: u32,
    /// Полезная нагрузка.
    pub payload: Cow<'a, [u8]>,
}

/// Кадр после разбора — владеет своим payload.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameOwned {
    /// Opcode.
    pub op: Op,
    /// Ключ панели либо 0.
    pub key: u32,
    /// Полезная нагрузка.
    pub payload: Vec<u8>,
}

impl FrameOwned {
    /// Собрать кадр в буфер.
    pub fn encode_into(&self, out: &mut Vec<u8>) {
        let borrowed = Frame {
            op: self.op,
            key: self.key,
            payload: Cow::Borrowed(&self.payload),
        };
        encode(&borrowed, out);
    }

    /// Полезная нагрузка как заимствованный кадр (удобно для конверсий).
    #[must_use]
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
}

/// Ошибки протокола и клиента (§4.5).
#[derive(Debug, thiserror::Error)]
pub enum IpcError {
    /// Ошибка ввода-вывода (сокет, файл).
    #[error(transparent)]
    Io(#[from] std::io::Error),
    /// Нарушение формата: magic, версия, opcode, неразбираемый JSON.
    #[error("protocol: {0}")]
    Protocol(String),
    /// Кадр больше [`MAX_FRAME`].
    #[error("frame oversize {0}")]
    Oversize(u32),
    /// Не дождались ответа за отведённое время.
    #[error("timeout")]
    Timeout,
    /// Демон недоступен (нет сокета / соединение отклонено / поток закрыт).
    #[error("daemon down")]
    DaemonDown,
    /// Токен не принят демоном.
    #[error("unauthorized")]
    Unauthorized,
    /// Ошибка, присланная демоном.
    #[error("remote {code}: {message}")]
    Remote {
        /// Строковый код ошибки демона.
        code: String,
        /// Текст ошибки.
        message: String,
    },
}

/// Записать кадр в `out` в формате §4.5.
///
/// Функция непроваливающаяся: размер payload не проверяется, [`MAX_FRAME`] контролирует
/// отправитель, а [`decode`] — получатель.
pub fn encode(f: &Frame<'_>, out: &mut Vec<u8>) {
    out.reserve(HEADER_LEN + f.payload.len());
    out.push(MAGIC);
    out.push(PROTOCOL_VERSION);
    out.push(f.op.as_u8());
    out.push(if f.op.carries_raw_bytes() {
        0
    } else {
        FLAG_JSON
    });
    out.extend_from_slice(&f.key.to_le_bytes());
    out.extend_from_slice(&(f.payload.len() as u32).to_le_bytes());
    out.extend_from_slice(&f.payload);
}

/// Разобрать один кадр с начала `buf`.
///
/// * `Ok(Some(frame))` — кадр разобран, `buf` сдвинут за него.
/// * `Ok(None)` — данных не хватает, `buf` **не изменён** (нужен ещё байт).
/// * `Err` — битый magic/версия/opcode ([`IpcError::Protocol`]) либо `len > `[`MAX_FRAME`]
///   ([`IpcError::Oversize`]).
///
/// Байт `flags` при разборе не проверяется (зарезервирован под расширения).
pub fn decode(buf: &mut &[u8]) -> Result<Option<FrameOwned>, IpcError> {
    let bytes = *buf;
    let Some(first) = bytes.first() else {
        return Ok(None);
    };
    if *first != MAGIC {
        return Err(IpcError::Protocol(format!("bad magic 0x{first:02x}")));
    }
    let Some(version) = bytes.get(1) else {
        return Ok(None);
    };
    if *version != PROTOCOL_VERSION {
        return Err(IpcError::Protocol(format!("unsupported version {version}")));
    }
    let Some(op_byte) = bytes.get(2) else {
        return Ok(None);
    };
    let op = Op::try_from(*op_byte)?;
    if bytes.len() < HEADER_LEN {
        return Ok(None);
    }
    let key = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let len = u32::from_le_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if len > MAX_FRAME {
        return Err(IpcError::Oversize(len));
    }
    let total = HEADER_LEN + len as usize;
    if bytes.len() < total {
        return Ok(None);
    }
    let payload = bytes[HEADER_LEN..total].to_vec();
    *buf = &bytes[total..];
    Ok(Some(FrameOwned { op, key, payload }))
}

/// Ключ панели для поля `key`: `(tab << 16) | leaf` (§4.5).
///
/// `tab` занимает старшие 16 бит, поэтому допустимы только `tab <= 0xFFFF` — большее
/// значение молча бы коллидировало с другой панелью или с `CONTROL_KEY`. Демон выделяет
/// `tab` через [`crate`]-registry с лимитом `0xFFFF` и отказывает в создании панели
/// (`ProblemCode::TooManyPanes`) вместо усечения; здесь — только защита по месту.
#[must_use]
pub fn key_for_pane(pane: PaneId) -> u32 {
    debug_assert!(
        pane.tab.0 <= 0xFFFF,
        "tab {} выходит за 16-битное адресное пространство ключа кадра",
        pane.tab.0
    );
    ((pane.tab.0 & 0xFFFF) << 16) | u32::from(pane.leaf)
}

/// Обратное к [`key_for_pane`] преобразование.
#[must_use]
pub fn pane_from_key(key: u32) -> PaneId {
    PaneId {
        tab: vs_model::TabId(key >> 16),
        leaf: (key & 0xFFFF) as u16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vs_model::TabId;

    fn frame(op: Op, key: u32, payload: &'static [u8]) -> Frame<'static> {
        Frame {
            op,
            key,
            payload: Cow::Borrowed(payload),
        }
    }

    fn roundtrip(op: Op, key: u32, payload: &'static [u8]) {
        let mut buf = Vec::new();
        encode(&frame(op, key, payload), &mut buf);
        assert_eq!(buf.len(), HEADER_LEN + payload.len(), "длина кадра");
        let mut slice: &[u8] = &buf;
        let decoded = decode(&mut slice).expect("decode").expect("кадр целиком");
        assert_eq!(decoded.op, op);
        assert_eq!(decoded.key, key);
        assert_eq!(decoded.payload, payload);
        assert!(slice.is_empty(), "буфер должен быть исчерпан");
    }

    #[test]
    fn roundtrip_all_opcodes() {
        for (idx, op) in Op::ALL.iter().copied().enumerate() {
            let key = 0x0001_0002_u32 + idx as u32;
            roundtrip(op, key, b"payload");
            assert_eq!(Op::from_u8(op.as_u8()), Some(op));
        }
    }

    #[test]
    fn header_layout_is_fixed() {
        let mut buf = Vec::new();
        encode(&frame(Op::Hello, 0x0102_0304, b"{}"), &mut buf);
        assert_eq!(
            &buf[..HEADER_LEN],
            &[
                MAGIC,
                PROTOCOL_VERSION,
                0x01,
                FLAG_JSON,
                0x04,
                0x03,
                0x02,
                0x01,
                2,
                0,
                0,
                0
            ]
        );
        assert_eq!(&buf[HEADER_LEN..], b"{}");
    }

    #[test]
    fn flags_mark_raw_ops() {
        for op in [Op::Write, Op::PaneData] {
            let mut buf = Vec::new();
            encode(&frame(op, 1, b"\x1b[A"), &mut buf);
            assert_eq!(buf[3], 0, "{op:?} должен идти без JSON-флага");
        }
        for op in [Op::Hello, Op::Resize, Op::Error] {
            let mut buf = Vec::new();
            encode(&frame(op, 1, b""), &mut buf);
            assert_eq!(buf[3], FLAG_JSON, "{op:?} должен идти с JSON-флагом");
        }
    }

    #[test]
    fn incomplete_frame_is_not_consumed() {
        let mut full = Vec::new();
        encode(&frame(Op::Write, 7, b"0123456789"), &mut full);
        for cut in 0..full.len() {
            let mut slice: &[u8] = &full[..cut];
            let expected = slice;
            let got = decode(&mut slice).expect("неполный кадр — не ошибка");
            if cut == 0 {
                assert!(got.is_none());
            } else {
                assert!(got.is_none(), "обрезка на {cut} байт должна дать None");
            }
            assert_eq!(
                slice, expected,
                "буфер не должен двигаться на обрезке {cut}"
            );
        }
        let mut slice: &[u8] = &full;
        let decoded = decode(&mut slice).expect("decode").expect("целиком");
        assert_eq!(decoded.payload, b"0123456789");
        assert!(slice.is_empty());
    }

    #[test]
    fn partial_then_complete_one_byte_at_a_time() {
        let mut full = Vec::new();
        encode(&frame(Op::PaneData, 0x0002_0003, b"abc"), &mut full);
        let mut got = None;
        for idx in 0..full.len() {
            let acc = &full[..=idx];
            let mut cursor = acc;
            match decode(&mut cursor).expect("decode") {
                Some(f) => {
                    got = Some(f);
                    assert!(cursor.is_empty());
                    break;
                }
                None => assert_eq!(cursor.len(), acc.len()),
            }
        }
        let f = got.expect("кадр должен собраться");
        assert_eq!(f.op, Op::PaneData);
        assert_eq!(f.payload, b"abc");
    }

    #[test]
    fn two_frames_in_one_buffer() {
        let mut buf = Vec::new();
        encode(&frame(Op::Ping, 1, b""), &mut buf);
        encode(&frame(Op::Pong, 2, b"pong"), &mut buf);
        let mut slice: &[u8] = &buf;
        let first = decode(&mut slice).unwrap().unwrap();
        assert_eq!(first.op, Op::Ping);
        assert_eq!(first.key, 1);
        let second = decode(&mut slice).unwrap().unwrap();
        assert_eq!(second.op, Op::Pong);
        assert_eq!(second.payload, b"pong");
        assert!(slice.is_empty());
        assert!(decode(&mut slice).unwrap().is_none());
    }

    #[test]
    fn bad_magic_is_error() {
        let mut buf = Vec::new();
        encode(&frame(Op::Ping, 0, b""), &mut buf);
        buf[0] = 0x74;
        let mut slice: &[u8] = &buf;
        match decode(&mut slice) {
            Err(IpcError::Protocol(msg)) => assert!(msg.contains("magic"), "{msg}"),
            other => panic!("ожидали Protocol, получили {other:?}"),
        }
    }

    #[test]
    fn bad_version_is_error() {
        let mut buf = Vec::new();
        encode(&frame(Op::Ping, 0, b""), &mut buf);
        buf[1] = PROTOCOL_VERSION + 1;
        let mut slice: &[u8] = &buf;
        match decode(&mut slice) {
            Err(IpcError::Protocol(msg)) => assert!(msg.contains("version"), "{msg}"),
            other => panic!("ожидали Protocol, получили {other:?}"),
        }
    }

    #[test]
    fn unknown_opcode_is_error() {
        let mut buf = Vec::new();
        encode(&frame(Op::Ping, 0, b""), &mut buf);
        buf[2] = 0x55;
        let mut slice: &[u8] = &buf;
        match decode(&mut slice) {
            Err(IpcError::Protocol(msg)) => assert!(msg.contains("opcode"), "{msg}"),
            other => panic!("ожидали Protocol, получили {other:?}"),
        }
    }

    #[test]
    fn oversize_length_is_error() {
        let mut header = vec![MAGIC, PROTOCOL_VERSION, Op::PaneData.as_u8(), 0];
        header.extend_from_slice(&0_u32.to_le_bytes());
        header.extend_from_slice(&(MAX_FRAME + 1).to_le_bytes());
        let mut slice: &[u8] = &header;
        match decode(&mut slice) {
            Err(IpcError::Oversize(len)) => assert_eq!(len, MAX_FRAME + 1),
            other => panic!("ожидали Oversize, получили {other:?}"),
        }
    }

    #[test]
    fn max_frame_length_without_payload_is_incomplete() {
        let mut header = vec![MAGIC, PROTOCOL_VERSION, Op::PaneData.as_u8(), 0];
        header.extend_from_slice(&0_u32.to_le_bytes());
        header.extend_from_slice(&MAX_FRAME.to_le_bytes());
        let mut slice: &[u8] = &header;
        // len == MAX_FRAME — ещё допустимо, но payload не пришёл.
        assert!(decode(&mut slice).unwrap().is_none());
        assert_eq!(slice.len(), header.len());
    }

    #[test]
    fn pane_key_roundtrip() {
        let pane = PaneId {
            tab: TabId(7),
            leaf: 3,
        };
        let key = key_for_pane(pane);
        assert_eq!(key, (7 << 16) | 3);
        assert_eq!(pane_from_key(key), pane);
        assert_eq!(key_for_pane(pane_from_key(key)), key);
    }

    #[test]
    fn pane_key_worst_case() {
        let pane = PaneId {
            tab: TabId(0xFFFF),
            leaf: 0xFFFF,
        };
        assert_eq!(key_for_pane(pane), u32::MAX);
        assert_eq!(pane_from_key(u32::MAX), pane);
        let zero = PaneId {
            tab: TabId(0),
            leaf: 0,
        };
        assert_eq!(key_for_pane(zero), 0);
    }

    #[test]
    fn empty_payload_is_legal() {
        roundtrip(Op::Snapshot, 0, b"");
    }
}

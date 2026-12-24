// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Complete decode of one 25-byte ASTM F3411-22a broadcast message.
//!
//! [`decode_message`] reports every field of the message, reserved bits included. Each field keeps
//! the raw code it was sent as, an explicit [`FieldState`], and a decoded value where the code has
//! one. Nothing is trimmed, relabelled, corrected or dropped: a code the standard reserves or does
//! not define is reported as such, beside its raw form.
//!
//! The function takes exactly 25 bytes, allocates nothing and cannot fail: every byte pattern has a
//! decode. A message type the standard does not define gives [`Body::Other`], with the header and
//! the raw bytes kept.

use crate::ASTM_EPOCH_UNIX;

/// Length of every broadcast message, header included.
pub const MESSAGE_LEN: usize = 25;

/// What a received code means. The raw code is always kept beside it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FieldState {
    /// An ordinary value, as received.
    Value,
    /// The code the standard sets aside for "unknown".
    Unknown,
    /// At a limit that means "at least" or "at most" this value.
    Saturated,
    /// Outside the range the standard states.
    OutOfRange,
    /// Reserved by the standard.
    Reserved,
    /// Left by the standard for private use.
    Private,
    /// Not defined by the standard.
    Undefined,
    /// Needs context this decoder does not have, such as the hour of reception.
    Unresolved,
    /// Bytes that do not have the form the field requires.
    Nonconforming,
}

impl FieldState {
    /// The state's name as written in records.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Value => "value",
            Self::Unknown => "unknown",
            Self::Saturated => "saturated",
            Self::OutOfRange => "out_of_range",
            Self::Reserved => "reserved",
            Self::Private => "private",
            Self::Undefined => "undefined",
            Self::Unresolved => "unresolved",
            Self::Nonconforming => "nonconforming",
        }
    }
}

/// A code from a list, a flag, a count or reserved bits: the raw number is the information.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Code<R = u8> {
    pub raw: R,
    pub state: FieldState,
}

/// A scaled number. `value` is absent when the code stands for no number.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Number<R> {
    pub raw: R,
    pub state: FieldState,
    pub value: Option<f64>,
}

/// Seconds since 2019-01-01T00:00:00Z.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Timestamp {
    pub raw: u32,
    pub state: FieldState,
    /// The same instant as Unix time.
    pub unix_seconds: u64,
}

/// Tenths of a second since an hour the message does not name. Resolving the hour needs a trusted
/// reception time, so a usable reading is [`FieldState::Unresolved`] here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HourTimestamp {
    pub raw: u16,
    pub state: FieldState,
    pub tenths_since_hour: Option<u16>,
}

/// A null-padded ASCII field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Text<'a> {
    /// The whole field, padding included.
    pub raw: &'a [u8],
    pub state: FieldState,
    /// The bytes before the first null, not trimmed. Absent when the field is all nulls.
    pub value: Option<&'a [u8]>,
    /// Bytes other than null follow the first null.
    pub data_after_null: bool,
    /// The value holds bytes above 0x7F.
    pub non_ascii: bool,
}

impl<'a> Text<'a> {
    fn decode(raw: &'a [u8]) -> Self {
        let end = raw.iter().position(|&b| b == 0).unwrap_or(raw.len());
        let (head, rest) = raw.split_at(end);
        let data_after_null = rest.iter().any(|&b| b != 0);
        let non_ascii = !head.is_ascii();
        let empty = head.is_empty() && !data_after_null;
        Self {
            raw,
            state: if empty {
                FieldState::Unknown
            } else if data_after_null || non_ascii {
                FieldState::Nonconforming
            } else {
                FieldState::Value
            },
            value: (!empty).then_some(head),
            data_after_null,
            non_ascii,
        }
    }

    /// The value as characters, one per byte. A byte above 0x7F maps to the character with that
    /// number, so none is lost.
    pub fn chars(&self) -> impl Iterator<Item = char> + 'a {
        self.value
            .unwrap_or_default()
            .iter()
            .copied()
            .map(char::from)
    }
}

/// A UUID as sent, most significant byte first. Displays in the usual hyphenated form.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Uuid<'a>(pub &'a [u8]);

impl core::fmt::Display for Uuid<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        for (i, byte) in self.0.iter().enumerate() {
            if matches!(i, 4 | 6 | 8 | 10) {
                f.write_str("-")?;
            }
            write!(f, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// The aircraft ID, read the way its ID type says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UasId<'a> {
    /// All 20 bytes.
    pub raw: &'a [u8],
    pub state: FieldState,
    pub id: Id<'a>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Id<'a> {
    /// All nulls: no ID was sent.
    None,
    /// Serial number, registration, or text sent with ID type "none".
    Text(Text<'a>),
    Uuid(Uuid<'a>),
    /// A session ID: its type and the 19 bytes that follow.
    Session {
        kind: u8,
        id: &'a [u8],
    },
    /// The ID type is not defined, so only the raw bytes have meaning.
    Undefined,
}

/// Message type 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BasicId<'a> {
    pub id_type: Code,
    pub ua_type: Code,
    pub uas_id: UasId<'a>,
    /// Three bytes, the first sent as the most significant.
    pub reserved: Code<u32>,
}

/// Message type 1.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Location {
    pub operational_status: Code,
    pub flag_reserved: Code,
    /// 0 above take-off, 1 above ground.
    pub height_type: Code,
    /// 1 adds 180 to the direction code.
    pub ew_segment: Code,
    /// Which of the two speed scales is used.
    pub speed_multiplier: Code,
    /// Degrees clockwise from true north, along the ground track.
    pub direction: Number<u8>,
    /// Ground speed, m/s.
    pub speed: Number<u8>,
    /// m/s, positive up.
    pub vertical_speed: Number<i8>,
    /// Degrees, WGS-84.
    pub latitude: Number<i32>,
    /// Degrees, WGS-84.
    pub longitude: Number<i32>,
    /// Metres, barometric, uncorrected, against the standard atmosphere.
    pub pressure_altitude: Number<u16>,
    /// Metres above the WGS-84 ellipsoid, not mean sea level.
    pub geodetic_altitude: Number<u16>,
    /// Metres above take-off or ground, as `height_type` says.
    pub height: Number<u16>,
    pub vertical_accuracy: Code,
    pub horizontal_accuracy: Code,
    pub baro_altitude_accuracy: Code,
    pub speed_accuracy: Code,
    pub timestamp: HourTimestamp,
    pub timestamp_reserved: Code,
    /// Seconds.
    pub timestamp_accuracy: Number<u8>,
    pub reserved: Code,
}

/// Message type 2, page 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthenticationPage0<'a> {
    pub auth_type: Code,
    pub page: Code,
    pub reserved: Code,
    pub last_page_index: Code,
    /// Bytes of authentication data over all pages.
    pub length: Code,
    pub timestamp: Timestamp,
    pub data: &'a [u8],
    /// The first byte of the data, for authentication type 5 only.
    pub method: Option<Code>,
}

/// Message type 2, pages 1 to 15.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AuthenticationPage<'a> {
    pub auth_type: Code,
    pub page: Code,
    pub data: &'a [u8],
}

/// Message type 3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelfIdText<'a> {
    pub description_type: Code,
    pub description: Text<'a>,
}

/// Message type 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OperatorId<'a> {
    pub id_type: Code,
    pub id: Text<'a>,
    /// Three bytes, the first sent as the most significant.
    pub reserved: Code<u32>,
}

/// The aircraft classification byte of the System message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct UaClassification {
    pub raw: u8,
    pub state: FieldState,
    /// European category and class, present when the classification type says the byte holds them.
    pub eu: Option<EuClassification>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EuClassification {
    pub category: Code,
    pub class: Code,
}

/// Message type 4.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct System {
    pub flags_reserved: Code,
    pub classification_type: Code,
    pub operator_location_type: Code,
    /// Degrees, WGS-84.
    pub operator_latitude: Number<i32>,
    /// Degrees, WGS-84.
    pub operator_longitude: Number<i32>,
    pub area_count: Code<u16>,
    /// Metres.
    pub area_radius: Number<u8>,
    /// Metres above the WGS-84 ellipsoid.
    pub area_ceiling: Number<u16>,
    /// Metres above the WGS-84 ellipsoid.
    pub area_floor: Number<u16>,
    pub ua_classification: UaClassification,
    /// Metres above the WGS-84 ellipsoid.
    pub operator_altitude: Number<u16>,
    pub timestamp: Timestamp,
    pub reserved: Code,
}

/// The part of a message its type gives meaning to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Body<'a> {
    BasicId(BasicId<'a>),
    Location(Location),
    AuthenticationPage0(AuthenticationPage0<'a>),
    AuthenticationPage(AuthenticationPage<'a>),
    SelfId(SelfIdText<'a>),
    System(System),
    OperatorId(OperatorId<'a>),
    /// No single-message layout for this type: read the raw bytes.
    Other,
}

/// One message, complete.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Message<'a> {
    pub raw: &'a [u8; MESSAGE_LEN],
    pub message_type: Code,
    pub protocol_version: Code,
    pub body: Body<'a>,
}

/// Decode one message. Defined for every input.
pub fn decode_message(raw: &[u8; MESSAGE_LEN]) -> Message<'_> {
    let (message_type, protocol_version) = header(raw[0]);
    Message {
        raw,
        message_type,
        protocol_version,
        body: match message_type.raw {
            0 => Body::BasicId(basic_id(raw)),
            1 => Body::Location(location(raw)),
            2 if low(raw[1]) == 0 => Body::AuthenticationPage0(authentication_page0(raw)),
            2 => Body::AuthenticationPage(authentication_page(raw)),
            3 => Body::SelfId(self_id(raw)),
            4 => Body::System(system(raw)),
            5 => Body::OperatorId(operator_id(raw)),
            _ => Body::Other,
        },
    }
}

/// The first byte of every message and Message Pack: type, then protocol version.
pub(crate) fn header(first: u8) -> (Code, Code) {
    let message_type = high(first);
    let version = low(first);
    (
        code(
            message_type,
            match message_type {
                0..=5 | 15 => FieldState::Value,
                _ => FieldState::Undefined,
            },
        ),
        code(
            version,
            match version {
                0..=2 => FieldState::Value,
                15 => FieldState::Private,
                _ => FieldState::Undefined,
            },
        ),
    )
}

fn basic_id(m: &[u8; MESSAGE_LEN]) -> BasicId<'_> {
    let id_type = high(m[1]);
    BasicId {
        id_type: code(
            id_type,
            match id_type {
                0..=4 => FieldState::Value,
                _ => FieldState::Undefined,
            },
        ),
        ua_type: code(low(m[1]), FieldState::Value),
        uas_id: uas_id(id_type, &m[2..22]),
        reserved: reserved(u32::from_be_bytes([0, m[22], m[23], m[24]])),
    }
}

fn uas_id(id_type: u8, raw: &[u8]) -> UasId<'_> {
    let (state, id) = match id_type {
        5.. => (FieldState::Undefined, Id::Undefined),
        _ if raw.iter().all(|&b| b == 0) => (FieldState::Unknown, Id::None),
        3 => {
            let (uuid, padding) = raw.split_at(16);
            let state = if padding.iter().all(|&b| b == 0) {
                FieldState::Value
            } else {
                FieldState::Nonconforming
            };
            (state, Id::Uuid(Uuid(uuid)))
        }
        4 => (
            FieldState::Value,
            Id::Session {
                kind: raw[0],
                id: &raw[1..],
            },
        ),
        _ => {
            let text = Text::decode(raw);
            (text.state, Id::Text(text))
        }
    };
    UasId { raw, state, id }
}

fn location(m: &[u8; MESSAGE_LEN]) -> Location {
    let flags = m[1];
    let status = high(flags);
    let ew_segment = flags >> 1 & 1;
    let multiplier = flags & 1;
    let (latitude, longitude) = position(m, 5);
    let timestamp = u16_at(m, 21);
    let accuracy = low(m[23]);
    Location {
        operational_status: code(status, listed_or_reserved(status, 4)),
        flag_reserved: reserved(flags >> 3 & 1),
        height_type: code(flags >> 2 & 1, FieldState::Value),
        ew_segment: code(ew_segment, FieldState::Value),
        speed_multiplier: code(multiplier, FieldState::Value),
        direction: direction(m[2], ew_segment),
        speed: speed(m[3], multiplier),
        vertical_speed: vertical_speed(m[4] as i8),
        latitude,
        longitude,
        pressure_altitude: altitude(u16_at(m, 13)),
        geodetic_altitude: altitude(u16_at(m, 15)),
        height: altitude(u16_at(m, 17)),
        vertical_accuracy: accuracy_code(high(m[19]), 6),
        horizontal_accuracy: accuracy_code(low(m[19]), 12),
        baro_altitude_accuracy: accuracy_code(high(m[20]), 6),
        speed_accuracy: accuracy_code(low(m[20]), 4),
        timestamp: HourTimestamp {
            raw: timestamp,
            state: match timestamp {
                0..=36_000 => FieldState::Unresolved,
                u16::MAX => FieldState::Unknown,
                _ => FieldState::OutOfRange,
            },
            tenths_since_hour: (timestamp <= 36_000).then_some(timestamp),
        },
        timestamp_reserved: reserved(high(m[23])),
        timestamp_accuracy: match accuracy {
            0 => no_number(accuracy, FieldState::Unknown),
            _ => number(accuracy, FieldState::Value, f64::from(accuracy) / 10.0),
        },
        reserved: reserved(m[24]),
    }
}

fn direction(raw: u8, ew_segment: u8) -> Number<u8> {
    match (raw, ew_segment) {
        (0..=179, _) => number(
            raw,
            FieldState::Value,
            f64::from(raw) + 180.0 * f64::from(ew_segment),
        ),
        // 361 degrees, the unknown direction, arrives as 180 + 181.
        (181, 1) => no_number(raw, FieldState::Unknown),
        _ => no_number(raw, FieldState::OutOfRange),
    }
}

fn speed(raw: u8, multiplier: u8) -> Number<u8> {
    let code = f64::from(raw);
    match (multiplier, raw) {
        (0, _) => number(raw, FieldState::Value, code * 0.25),
        (_, 255) => no_number(raw, FieldState::Unknown),
        (_, 254) => number(raw, FieldState::Saturated, code * 0.75 + 63.75),
        _ => number(raw, FieldState::Value, code * 0.75 + 63.75),
    }
}

fn vertical_speed(raw: i8) -> Number<i8> {
    let value = f64::from(raw) * 0.5;
    match raw {
        126 => no_number(raw, FieldState::Unknown),
        -124 | 124 => number(raw, FieldState::Saturated, value),
        -123..=123 => number(raw, FieldState::Value, value),
        _ => no_number(raw, FieldState::OutOfRange),
    }
}

/// Zero is the shared "worse than the scale, or unknown" code of the accuracy lists.
fn accuracy_code(raw: u8, last: u8) -> Code {
    code(
        raw,
        match raw {
            0 => FieldState::Unknown,
            _ => listed_or_reserved(raw, last),
        },
    )
}

fn auth_type(m: &[u8; MESSAGE_LEN]) -> Code {
    let raw = high(m[1]);
    code(raw, authentication_type(raw))
}

/// The state of an authentication type code.
pub const fn authentication_type(raw: u8) -> FieldState {
    match raw {
        0..=5 => FieldState::Value,
        6..=9 => FieldState::Reserved,
        _ => FieldState::Private,
    }
}

/// The method type of a specific authentication. Without data there is none, whatever the byte.
fn method(length: u8, raw: u8) -> Code {
    let state = match raw {
        _ if length == 0 => FieldState::Nonconforming,
        0 => FieldState::Reserved,
        1..=224 => FieldState::Value,
        _ => FieldState::Private,
    };
    code(raw, state)
}

fn authentication_page0(m: &[u8; MESSAGE_LEN]) -> AuthenticationPage0<'_> {
    AuthenticationPage0 {
        auth_type: auth_type(m),
        page: code(low(m[1]), FieldState::Value),
        reserved: reserved(high(m[2])),
        last_page_index: code(low(m[2]), FieldState::Value),
        length: code(m[3], FieldState::Value),
        timestamp: timestamp(m, 4),
        data: &m[8..],
        method: (high(m[1]) == 5).then(|| method(m[3], m[8])),
    }
}

fn authentication_page(m: &[u8; MESSAGE_LEN]) -> AuthenticationPage<'_> {
    AuthenticationPage {
        auth_type: auth_type(m),
        page: code(low(m[1]), FieldState::Value),
        data: &m[2..],
    }
}

fn self_id(m: &[u8; MESSAGE_LEN]) -> SelfIdText<'_> {
    SelfIdText {
        description_type: code(m[1], listed_or_private(m[1], 2)),
        description: Text::decode(&m[2..]),
    }
}

fn operator_id(m: &[u8; MESSAGE_LEN]) -> OperatorId<'_> {
    OperatorId {
        id_type: code(m[1], listed_or_private(m[1], 0)),
        id: Text::decode(&m[2..22]),
        reserved: reserved(u32::from_be_bytes([0, m[22], m[23], m[24]])),
    }
}

/// Lists that run from 0 to `last`, with 201 and up left for private use.
fn listed_or_private(raw: u8, last: u8) -> FieldState {
    match raw {
        201.. => FieldState::Private,
        _ => listed_or_reserved(raw, last),
    }
}

fn system(m: &[u8; MESSAGE_LEN]) -> System {
    let classification_type = m[1] >> 2 & 0b111;
    let location_type = m[1] & 0b11;
    let (operator_latitude, operator_longitude) = position(m, 2);
    System {
        flags_reserved: reserved(m[1] >> 5),
        classification_type: code(
            classification_type,
            listed_or_reserved(classification_type, 1),
        ),
        operator_location_type: code(
            location_type,
            match location_type {
                0..=2 => FieldState::Value,
                _ => FieldState::Undefined,
            },
        ),
        operator_latitude,
        operator_longitude,
        area_count: code(u16_at(m, 10), FieldState::Value),
        area_radius: number(m[12], FieldState::Value, f64::from(m[12]) * 10.0),
        area_ceiling: altitude(u16_at(m, 13)),
        area_floor: altitude(u16_at(m, 15)),
        ua_classification: ua_classification(m[17], classification_type),
        operator_altitude: altitude(u16_at(m, 18)),
        timestamp: timestamp(m, 20),
        reserved: reserved(m[24]),
    }
}

fn ua_classification(raw: u8, classification_type: u8) -> UaClassification {
    let eu = (classification_type == 1).then(|| EuClassification {
        category: code(high(raw), listed_or_reserved(high(raw), 3)),
        class: code(low(raw), listed_or_reserved(low(raw), 7)),
    });
    UaClassification {
        raw,
        // Any other classification type requires the byte to be zero.
        state: if eu.is_some() || raw == 0 {
            FieldState::Value
        } else {
            FieldState::Nonconforming
        },
        eu,
    }
}

const fn high(byte: u8) -> u8 {
    byte >> 4
}

const fn low(byte: u8) -> u8 {
    byte & 0x0F
}

const fn u16_at(m: &[u8; MESSAGE_LEN], at: usize) -> u16 {
    u16::from_le_bytes([m[at], m[at + 1]])
}

const fn u32_at(m: &[u8; MESSAGE_LEN], at: usize) -> u32 {
    u32::from_le_bytes([m[at], m[at + 1], m[at + 2], m[at + 3]])
}

pub(crate) const fn code<R>(raw: R, state: FieldState) -> Code<R>
where
    R: Copy,
{
    Code { raw, state }
}

/// Reserved bits are sent as zero; anything else is kept and marked.
fn reserved<R: Copy + PartialEq + From<u8>>(raw: R) -> Code<R> {
    code(
        raw,
        if raw == R::from(0) {
            FieldState::Value
        } else {
            FieldState::Nonconforming
        },
    )
}

/// Lists that run from 0 to `last` and reserve the rest.
fn listed_or_reserved(raw: u8, last: u8) -> FieldState {
    if raw <= last {
        FieldState::Value
    } else {
        FieldState::Reserved
    }
}

const fn number<R: Copy>(raw: R, state: FieldState, value: f64) -> Number<R> {
    Number {
        raw,
        state,
        value: Some(value),
    }
}

const fn no_number<R: Copy>(raw: R, state: FieldState) -> Number<R> {
    Number {
        raw,
        state,
        value: None,
    }
}

/// Altitudes and heights: half metres from -1000 m. Raw 0 is unknown. The top code decodes to half
/// a metre above the stated range.
fn altitude(raw: u16) -> Number<u16> {
    let value = f64::from(raw) * 0.5 - 1000.0;
    match raw {
        0 => no_number(raw, FieldState::Unknown),
        u16::MAX => number(raw, FieldState::OutOfRange, value),
        _ => number(raw, FieldState::Value, value),
    }
}

/// Latitude then longitude, from byte `at`. Both zero means the position is unknown. Otherwise each
/// is judged by its own range.
fn position(m: &[u8; MESSAGE_LEN], at: usize) -> (Number<i32>, Number<i32>) {
    let latitude = u32_at(m, at) as i32;
    let longitude = u32_at(m, at + 4) as i32;
    if latitude == 0 && longitude == 0 {
        return (
            no_number(latitude, FieldState::Unknown),
            no_number(longitude, FieldState::Unknown),
        );
    }
    (degrees(latitude, 90), degrees(longitude, 180))
}

fn degrees(raw: i32, limit: u32) -> Number<i32> {
    let state = if raw.unsigned_abs() <= limit * 10_000_000 {
        FieldState::Value
    } else {
        FieldState::OutOfRange
    };
    number(raw, state, f64::from(raw) / 1e7)
}

fn timestamp(m: &[u8; MESSAGE_LEN], at: usize) -> Timestamp {
    let raw = u32_at(m, at);
    Timestamp {
        raw,
        state: FieldState::Value,
        unix_seconds: ASTM_EPOCH_UNIX + u64::from(raw),
    }
}

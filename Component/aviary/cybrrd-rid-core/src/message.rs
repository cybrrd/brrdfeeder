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

/// The part of a message its type gives meaning to.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Body<'a> {
    BasicId(BasicId<'a>),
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
    let message_type = high(raw[0]);
    let version = low(raw[0]);
    Message {
        raw,
        message_type: code(
            message_type,
            match message_type {
                0..=5 | 15 => FieldState::Value,
                _ => FieldState::Undefined,
            },
        ),
        protocol_version: code(
            version,
            match version {
                0..=2 => FieldState::Value,
                15 => FieldState::Private,
                _ => FieldState::Undefined,
            },
        ),
        body: match message_type {
            0 => Body::BasicId(basic_id(raw)),
            _ => Body::Other,
        },
    }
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

const fn high(byte: u8) -> u8 {
    byte >> 4
}

const fn low(byte: u8) -> u8 {
    byte & 0x0F
}

const fn code<R>(raw: R, state: FieldState) -> Code<R>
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

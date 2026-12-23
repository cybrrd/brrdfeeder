// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Complete decode of one ASTM F3411-22a Message Pack.
//!
//! [`decode_pack`] reports the header as sent and gives back every message present, in the order
//! sent, repetitions included. A header that breaks the standard's rules is marked; the messages
//! are kept all the same. It allocates nothing.

use crate::message::{code, decode_message, header, Code, FieldState, Message, MESSAGE_LEN};

/// Bytes before the first message.
pub const PACK_HEADER_LEN: usize = 3;
/// The most messages a conforming Message Pack holds.
pub const MAX_MESSAGES: u8 = 9;
/// The message type that names a Message Pack.
pub const PACK_TYPE: u8 = 0xF;

/// One Message Pack, complete.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MessagePack<'a> {
    /// Every byte given, header and any surplus included.
    pub raw: &'a [u8],
    pub message_type: Code,
    pub protocol_version: Code,
    /// The size the sender claims for each message. Always read as 25, whatever it says.
    pub message_size: Code,
    /// How many messages the sender claims. Nonconforming when it is not 1 to 9, or is not the
    /// number present.
    pub count: Code,
    /// Whether the messages form a conforming Message Pack.
    pub state: FieldState,
}

impl<'a> MessagePack<'a> {
    fn body(&self) -> (&'a [[u8; MESSAGE_LEN]], &'a [u8]) {
        self.raw
            .get(PACK_HEADER_LEN..)
            .unwrap_or_default()
            .as_chunks()
    }

    /// Every message present, in order, whatever the count claims.
    pub fn messages(&self) -> impl ExactSizeIterator<Item = Message<'a>> + 'a {
        self.body().0.iter().map(decode_message)
    }

    /// Bytes after the last whole message.
    pub fn trailing(&self) -> &'a [u8] {
        self.body().1
    }

    /// The length a Message Pack with this count has.
    pub fn claimed_len(&self) -> usize {
        PACK_HEADER_LEN + usize::from(self.count.raw) * MESSAGE_LEN
    }
}

/// Decode a Message Pack whose transport framing has been removed. `None` only when the bytes end
/// before the header does.
pub fn decode_pack(raw: &[u8]) -> Option<MessagePack<'_>> {
    let &[first, size, count, ..] = raw else {
        return None;
    };
    let (message_type, protocol_version) = header(first);
    let conforming = |ok| {
        if ok {
            FieldState::Value
        } else {
            FieldState::Nonconforming
        }
    };
    let size_ok = usize::from(size) == MESSAGE_LEN;
    let mut pack = MessagePack {
        raw,
        message_type,
        protocol_version,
        message_size: code(size, conforming(size_ok)),
        count: code(count, FieldState::Value),
        state: FieldState::Value,
    };
    let count_ok = (1..=MAX_MESSAGES).contains(&count) && pack.claimed_len() == raw.len();
    pack.count.state = conforming(count_ok);
    pack.state = conforming(count_ok && size_ok && message_type.raw == PACK_TYPE);
    Some(pack)
}

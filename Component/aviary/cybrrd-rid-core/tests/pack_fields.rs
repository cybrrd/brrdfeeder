// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Message Pack rules beyond the conformance vectors: every header value and every length.

use cybrrd_rid_core::message::FieldState::{self, Nonconforming, Undefined, Value};
use cybrrd_rid_core::pack::decode_pack;

/// Messages that can be told apart: the second byte of each is its place.
fn pack(first: u8, size: u8, count: u8, present: u8, surplus: usize) -> Vec<u8> {
    let mut out = vec![first, size, count];
    for i in 0..present {
        let mut message = [0u8; 25];
        message[0] = 0x32;
        message[1] = i;
        out.extend(message);
    }
    out.resize(out.len() + surplus, 0xEE);
    out
}

#[test]
fn only_a_missing_header_gives_nothing() {
    let whole = pack(0xF2, 25, 1, 1, 0);
    for len in 0..=whole.len() {
        let decoded = decode_pack(&whole[..len]);
        assert_eq!(decoded.is_some(), len >= 3, "{len} bytes");
        if let Some(p) = decoded {
            assert_eq!(p.raw, &whole[..len]);
            assert_eq!(p.messages().len(), usize::from(len == whole.len()));
            assert_eq!(p.count.state == Value, len == whole.len(), "{len} bytes");
        }
    }
}

#[test]
fn every_count_keeps_every_message_in_order() {
    for claimed in 0..=u8::MAX {
        for present in 0..=11 {
            let raw = pack(0xF2, 25, claimed, present, 0);
            let p = decode_pack(&raw).expect("header");
            let places: Vec<u8> = p.messages().map(|m| m.raw[1]).collect();
            assert_eq!(places, (0..present).collect::<Vec<_>>());
            let good = claimed == present && (1..=9).contains(&claimed);
            let want = if good { Value } else { Nonconforming };
            assert_eq!((p.count.raw, p.count.state), (claimed, want));
            assert_eq!(p.state, want);
            assert_eq!(p.claimed_len(), 3 + 25 * usize::from(claimed));
        }
    }
}

#[test]
fn surplus_bytes_are_kept_and_marked() {
    for surplus in 0..25 {
        let raw = pack(0xF2, 25, 2, 2, surplus);
        let p = decode_pack(&raw).expect("header");
        assert_eq!(p.messages().len(), 2);
        assert_eq!(p.trailing(), vec![0xEE; surplus]);
        assert_eq!(p.state == Value, surplus == 0);
    }
}

#[test]
fn every_size_and_first_byte_is_reported() {
    for value in 0..=u8::MAX {
        let raw = pack(0xF2, value, 1, 1, 0);
        let p = decode_pack(&raw).expect("header");
        let want = if value == 25 { Value } else { Nonconforming };
        assert_eq!((p.message_size.raw, p.message_size.state), (value, want));
        assert_eq!((p.count.state, p.state), (Value, want));

        let raw = pack(value, 25, 1, 1, 0);
        let p = decode_pack(&raw).expect("header");
        let kind: (u8, FieldState) = match value >> 4 {
            k @ (0..=5 | 15) => (k, Value),
            k => (k, Undefined),
        };
        assert_eq!((p.message_type.raw, p.message_type.state), kind);
        assert_eq!(p.protocol_version.raw, value & 15);
        assert_eq!(p.state == Value, value >> 4 == 15);
    }
}

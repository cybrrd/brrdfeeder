// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! The older record's exact limits and reject reasons, found untested by mutation testing.

use cybrrd_rid_protocol::ble::{ingest_ad_result, BleMeta, BlePhy, Reject};
use cybrrd_rid_protocol::router::ingest_frame;

fn reject(payload: &[u8], extended: bool) -> Reject {
    let mut ad = vec![payload.len() as u8 + 5, 0x16, 0xFA, 0xFF, 0x0D, 0];
    ad.extend(payload);
    let phy = if extended {
        BlePhy::LeCoded
    } else {
        BlePhy::Le1M
    };
    ingest_ad_result(&ad, [0; 6], -50, BleMeta { phy, extended }).expect_err("refused")
}

#[test]
fn bluetooth_reject_reasons_are_exact() {
    let one = |kind: u8| {
        let mut m = [0u8; 25];
        m[0] = kind << 4;
        m
    };
    let pack = |header: [u8; 3], messages: &[[u8; 25]]| [&header[..], &messages.concat()].concat();
    // Three bytes are a whole header, so the count is what is wrong.
    assert_eq!(reject(&[0xF2, 25, 0], true), Reject::PackCount);
    assert_eq!(
        reject(&pack([0xF2, 24, 1], &[one(1)]), true),
        Reject::BadPayload
    );
    assert_eq!(
        reject(&pack([0x12, 25, 1], &[one(1)]), true),
        Reject::BadPayload
    );
    // One byte short of two messages.
    let mut short = pack([0xF2, 25, 2], &[one(1), one(1)]);
    short.pop();
    assert_eq!(reject(&short, true), Reject::BadPayload);
    // Well formed, with nothing the older record can carry.
    assert_eq!(
        reject(&pack([0xF2, 25, 1], &[one(3)]), true),
        Reject::NoLocation
    );
    assert_eq!(reject(&one(5), false), Reject::NoLocation);
    assert_eq!(reject(&one(6), false), Reject::BadPayload);
    assert_eq!(reject(&one(15), false), Reject::BadPayload);
}

/// Two or three bytes cannot hold an OUI and a type. The end of the frame follows at once, so reading
/// them as if they could would run past it.
#[test]
fn a_vendor_element_too_short_for_a_type_is_stepped_over() {
    for length in 0..4u8 {
        let mut frame = vec![0u8; 36];
        frame[0] = 0x80;
        frame.extend([221, length]);
        frame.extend(&[0xFA, 0x0B, 0xBC][..usize::from(length)]);
        assert!(ingest_frame(&frame, -50).is_none());
    }
}

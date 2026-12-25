// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! The edges of every coded field, beyond what the conformance vectors reach: each code of each list,
//! both sides of each limit, and proof that no bit of a message goes unreported.

use cybrrd_rid_core::message::{decode_message, Body, FieldState, Id, Message, MESSAGE_LEN};
use cybrrd_rid_core::{decode_message_pack_strict, ParseError, RidPack};
use FieldState::{
    Nonconforming, OutOfRange, Private, Reserved, Saturated, Undefined, Unknown, Unresolved,
};

type Raw = [u8; MESSAGE_LEN];

/// A message of this type with some bytes set, the rest zero.
fn message(kind: u8, set: &[(usize, &[u8])]) -> Raw {
    let mut m = [0; MESSAGE_LEN];
    m[0] = kind << 4 | 2;
    for (at, bytes) in set {
        m[*at..at + bytes.len()].copy_from_slice(bytes);
    }
    m
}

macro_rules! body {
    ($raw:expr, $kind:ident) => {
        match decode_message($raw).body {
            Body::$kind(body) => body,
            other => panic!("decoded as {other:?}"),
        }
    };
}

/// The state of every code from 0, written as runs: (state, last code of the run).
fn runs(expected: &[(FieldState, u8)], state_of: impl Fn(u8) -> (u8, FieldState)) {
    let mut code = 0;
    for &(state, last) in expected {
        while code <= last {
            assert_eq!(state_of(code), (code, state), "code {code}");
            if code == u8::MAX {
                return;
            }
            code += 1;
        }
    }
}

#[test]
fn state_names_are_distinct() {
    let names = [
        (FieldState::Value, "value"),
        (Unknown, "unknown"),
        (Saturated, "saturated"),
        (OutOfRange, "out_of_range"),
        (Reserved, "reserved"),
        (Private, "private"),
        (Undefined, "undefined"),
        (Unresolved, "unresolved"),
        (Nonconforming, "nonconforming"),
    ];
    for (state, name) in names {
        assert_eq!(state.name(), name);
    }
}

#[test]
fn header_codes() {
    runs(
        &[
            (FieldState::Value, 5),
            (Undefined, 14),
            (FieldState::Value, 15),
        ],
        |c| {
            let m = message(c, &[]);
            let t = decode_message(&m).message_type;
            (t.raw, t.state)
        },
    );
    runs(
        &[(FieldState::Value, 2), (Undefined, 14), (Private, 15)],
        |c| {
            let m = message(0, &[(0, &[c])]);
            let v = decode_message(&m).protocol_version;
            (v.raw, v.state)
        },
    );
    for kind in 6..=15 {
        assert_eq!(decode_message(&message(kind, &[])).body, Body::Other);
    }
}

#[test]
fn basic_id_codes_and_forms() {
    runs(&[(FieldState::Value, 4), (Undefined, 15)], |c| {
        let m = message(0, &[(1, &[c << 4])]);
        let t = body!(&m, BasicId).id_type;
        (t.raw, t.state)
    });
    // No ID at all, whatever form was announced; an unlisted form stays undefined.
    for id_type in 0..=15u8 {
        let m = message(0, &[(1, &[id_type << 4])]);
        let id = body!(&m, BasicId).uas_id;
        let want = if id_type <= 4 {
            (Unknown, Id::None)
        } else {
            (Undefined, Id::Undefined)
        };
        assert_eq!((id.state, id.id), want, "ID type {id_type}");
    }
    // Text sent with ID type "none" is kept as text, not promoted to a serial.
    let m = message(0, &[(2, b" x ")]);
    let id = body!(&m, BasicId).uas_id;
    let Id::Text(t) = id.id else {
        panic!("the ID is not kept as text");
    };
    assert_eq!((t.value, t.state), (Some(&b" x "[..]), FieldState::Value));
    // A UUID is 16 bytes; the four after it are padding.
    for (at, state) in [
        (17, FieldState::Value),
        (18, Nonconforming),
        (21, Nonconforming),
    ] {
        let m = message(0, &[(1, &[3 << 4]), (2, &[0xAB]), (at, &[1])]);
        let id = body!(&m, BasicId).uas_id;
        assert_eq!(id.state, state, "byte {at}");
        assert!(matches!(id.id, Id::Uuid(u) if u.0.len() == 16 && u.0[0] == 0xAB));
    }
    // Three reserved bytes, first one most significant.
    let m = message(0, &[(22, &[1, 2, 3])]);
    let r = body!(&m, BasicId).reserved;
    assert_eq!((r.raw, r.state), (0x01_02_03, Nonconforming));
}

#[test]
fn text_keeps_what_was_sent() {
    let field = |bytes: &[u8]| {
        let m = message(3, &[(2, bytes)]);
        let t = body!(&m, SelfId).description;
        assert_eq!(t.raw, &m[2..]);
        (
            t.state,
            t.value.map(<[u8]>::to_vec),
            t.data_after_null,
            t.non_ascii,
        )
    };
    assert_eq!(field(b""), (Unknown, None, false, false));
    let full = [b'z'; 23];
    assert_eq!(
        field(&full),
        (FieldState::Value, Some(full.to_vec()), false, false)
    );
    assert_eq!(field(b"\0late"), (Nonconforming, Some(vec![]), true, false));
    assert_eq!(
        field(b"a\x7f"),
        (FieldState::Value, Some(b"a\x7f".to_vec()), false, false)
    );
    assert_eq!(
        field(b"a\x80"),
        (Nonconforming, Some(b"a\x80".to_vec()), false, true)
    );
    // Bytes above 0x7F after the null are not part of the value.
    assert_eq!(
        field(b"a\0\x80"),
        (Nonconforming, Some(b"a".to_vec()), true, false)
    );
}

#[test]
fn location_codes() {
    let nibble = |at: usize, shift: u8, pick: fn(&Message) -> (u8, FieldState)| {
        move |c: u8| pick(&decode_message(&message(1, &[(at, &[c << shift])])))
    };
    macro_rules! pick {
        ($field:ident) => {
            |m| match m.body {
                Body::Location(l) => (l.$field.raw, l.$field.state),
                _ => panic!("not a Location"),
            }
        };
    }
    runs(
        &[(FieldState::Value, 4), (Reserved, 15)],
        nibble(1, 4, pick!(operational_status)),
    );
    let upper = |last| [(Unknown, 0), (FieldState::Value, last), (Reserved, 15)];
    runs(&upper(6), nibble(19, 4, pick!(vertical_accuracy)));
    runs(&upper(12), nibble(19, 0, pick!(horizontal_accuracy)));
    runs(&upper(6), nibble(20, 4, pick!(baro_altitude_accuracy)));
    runs(&upper(4), nibble(20, 0, pick!(speed_accuracy)));
}

#[test]
fn location_scales() {
    let at = |set: &[(usize, &[u8])]| body!(&message(1, set), Location);
    let direction = |raw, west: u8| {
        let d = at(&[(1, &[west << 1]), (2, &[raw])]).direction;
        assert_eq!(d.raw, raw);
        (d.state, d.value)
    };
    assert_eq!(direction(0, 0), (FieldState::Value, Some(0.0)));
    assert_eq!(direction(179, 0), (FieldState::Value, Some(179.0)));
    assert_eq!(direction(0, 1), (FieldState::Value, Some(180.0)));
    assert_eq!(direction(179, 1), (FieldState::Value, Some(359.0)));
    assert_eq!(direction(181, 1), (Unknown, None));
    for (raw, west) in [(180, 0), (181, 0), (255, 0), (180, 1), (182, 1), (255, 1)] {
        assert_eq!(direction(raw, west), (OutOfRange, None), "{raw} {west}");
    }

    let speed = |raw, fast| {
        let s = at(&[(1, &[fast]), (3, &[raw])]).speed;
        assert_eq!(s.raw, raw);
        (s.state, s.value)
    };
    assert_eq!(speed(0, 0), (FieldState::Value, Some(0.0)));
    assert_eq!(speed(254, 0), (FieldState::Value, Some(63.5)));
    assert_eq!(speed(255, 0), (FieldState::Value, Some(63.75)));
    assert_eq!(speed(0, 1), (FieldState::Value, Some(63.75)));
    assert_eq!(speed(253, 1), (FieldState::Value, Some(253.5)));
    assert_eq!(speed(254, 1), (Saturated, Some(254.25)));
    assert_eq!(speed(255, 1), (Unknown, None));

    for raw in i8::MIN..=i8::MAX {
        let v = at(&[(4, &[raw as u8])]).vertical_speed;
        let value = Some(f64::from(raw) / 2.0);
        let want = match i32::from(raw).abs() {
            0..=123 => (FieldState::Value, value),
            124 => (Saturated, value),
            126 if raw > 0 => (Unknown, None),
            _ => (OutOfRange, None),
        };
        assert_eq!((v.raw, (v.state, v.value)), (raw, want));
    }

    for (raw, state, tenths) in [
        (0u16, Unresolved, Some(0)),
        (36_000, Unresolved, Some(36_000)),
        (36_001, OutOfRange, None),
        (65_534, OutOfRange, None),
        (65_535, Unknown, None),
    ] {
        let t = at(&[(21, &raw.to_le_bytes())]).timestamp;
        assert_eq!((t.raw, t.state, t.tenths_since_hour), (raw, state, tenths));
    }
    let accuracy = |raw| {
        let a = at(&[(23, &[raw])]).timestamp_accuracy;
        (a.raw, a.state, a.value)
    };
    assert_eq!(accuracy(0), (0, Unknown, None));
    assert_eq!(accuracy(1), (1, FieldState::Value, Some(0.1)));
    assert_eq!(accuracy(15), (15, FieldState::Value, Some(1.5)));

    for (raw, state, value) in [
        (0u16, Unknown, None),
        (1, FieldState::Value, Some(-999.5)),
        (2000, FieldState::Value, Some(0.0)),
        (65_534, FieldState::Value, Some(31_767.0)),
        (65_535, OutOfRange, Some(31_767.5)),
    ] {
        for (byte, pick) in [(13, 0), (15, 1), (17, 2)] {
            let l = at(&[(byte, &raw.to_le_bytes())]);
            let a = [l.pressure_altitude, l.geodetic_altitude, l.height][pick];
            assert_eq!((a.raw, a.state, a.value), (raw, state, value));
        }
    }
}

/// One coordinate of zero is an ordinary place; only both zero means unknown. Each coordinate keeps its
/// own state, for the aircraft and for the operator.
#[test]
fn positions() {
    let in_both = |lat: i32, lon: i32| {
        let l = body!(
            &message(1, &[(5, &lat.to_le_bytes()), (9, &lon.to_le_bytes())]),
            Location
        );
        let s = body!(
            &message(4, &[(2, &lat.to_le_bytes()), (6, &lon.to_le_bytes())]),
            System
        );
        assert_eq!(l.latitude, s.operator_latitude);
        assert_eq!(l.longitude, s.operator_longitude);
        assert_eq!((l.latitude.raw, l.longitude.raw), (lat, lon));
        (
            (l.latitude.state, l.latitude.value),
            (l.longitude.state, l.longitude.value),
        )
    };
    let value = |v| (FieldState::Value, Some(v));
    let outside = |v| (OutOfRange, Some(v));
    assert_eq!(in_both(0, 0), ((Unknown, None), (Unknown, None)));
    assert_eq!(in_both(0, 10_000_000), (value(0.0), value(1.0)));
    assert_eq!(in_both(10_000_000, 0), (value(1.0), value(0.0)));
    assert_eq!(
        in_both(900_000_000, -1_800_000_000),
        (value(90.0), value(-180.0))
    );
    assert_eq!(
        in_both(-900_000_001, 1_800_000_000),
        (outside(-90.000_000_1), value(180.0))
    );
    assert_eq!(
        in_both(-900_000_000, 1_800_000_001),
        (value(-90.0), outside(180.000_000_1))
    );
    assert_eq!(in_both(i32::MIN, i32::MAX).0 .0, OutOfRange);
}

#[test]
fn authentication_codes() {
    for page in [0u8, 1, 15] {
        runs(
            &[(FieldState::Value, 5), (Reserved, 9), (Private, 15)],
            |c| {
                let m = message(2, &[(1, &[c << 4 | page])]);
                let (t, p) = match decode_message(&m).body {
                    Body::AuthenticationPage0(a) if page == 0 => (a.auth_type, a.page),
                    Body::AuthenticationPage(a) if page != 0 => (a.auth_type, a.page),
                    other => panic!("page {page} decoded as {other:?}"),
                };
                assert_eq!((p.raw, p.state), (page, FieldState::Value));
                (t.raw, t.state)
            },
        );
    }
    let m = message(2, &[(4, &[0xFF; 4])]);
    let t = body!(&m, AuthenticationPage0).timestamp;
    assert_eq!((t.raw, t.unix_seconds), (u32::MAX, 5_841_268_095));
}

#[test]
fn authentication_method_types() {
    let method = |auth_type: u8, length: u8, code: u8| {
        let m = message(2, &[(1, &[auth_type << 4]), (3, &[length]), (8, &[code])]);
        body!(&m, AuthenticationPage0)
            .method
            .map(|c| (c.raw, c.state))
    };
    runs(
        &[(Reserved, 0), (FieldState::Value, 224), (Private, 255)],
        |c| method(5, 1, c).expect("type 5 names its method"),
    );
    assert_eq!(method(5, 0, 7), Some((7, FieldState::Nonconforming)));
    for auth_type in (0..16).filter(|t| *t != 5) {
        assert_eq!(method(auth_type, 1, 7), None);
    }
}

#[test]
fn description_and_operator_id_types() {
    runs(
        &[(FieldState::Value, 2), (Reserved, 200), (Private, 255)],
        |c| {
            let m = message(3, &[(1, &[c])]);
            let t = body!(&m, SelfId).description_type;
            (t.raw, t.state)
        },
    );
    runs(
        &[(FieldState::Value, 0), (Reserved, 200), (Private, 255)],
        |c| {
            let m = message(5, &[(1, &[c])]);
            let t = body!(&m, OperatorId).id_type;
            (t.raw, t.state)
        },
    );
    let m = message(5, &[(22, &[1, 2, 3])]);
    let r = body!(&m, OperatorId).reserved;
    assert_eq!((r.raw, r.state), (0x01_02_03, Nonconforming));
}

#[test]
fn system_codes() {
    runs(&[(FieldState::Value, 1), (Reserved, 7)], |c| {
        let t = body!(&message(4, &[(1, &[c << 2])]), System).classification_type;
        (t.raw, t.state)
    });
    runs(&[(FieldState::Value, 2), (Undefined, 3)], |c| {
        let t = body!(&message(4, &[(1, &[c])]), System).operator_location_type;
        (t.raw, t.state)
    });
    // The classification byte has category and class only when the type says so.
    let classified = |kind: u8, raw: u8| {
        body!(&message(4, &[(1, &[kind << 2]), (17, &[raw])]), System).ua_classification
    };
    runs(&[(FieldState::Value, 3), (Reserved, 15)], |c| {
        let category = classified(1, c << 4).eu.expect("European").category;
        (category.raw, category.state)
    });
    runs(&[(FieldState::Value, 7), (Reserved, 15)], |c| {
        let class = classified(1, c).eu.expect("European").class;
        (class.raw, class.state)
    });
    for kind in [0, 2, 7] {
        assert_eq!(classified(kind, 0).state, FieldState::Value);
        assert_eq!(classified(kind, 0x13).state, Nonconforming);
        assert_eq!(classified(kind, 0x13).eu, None);
        assert_eq!(classified(kind, 0x13).raw, 0x13);
    }
    let radius = body!(&message(4, &[(12, &[255])]), System).area_radius;
    assert_eq!((radius.raw, radius.value), (255, Some(2550.0)));
}

/// Changing any single bit of a message changes the decoded fields, so no bit is dropped unseen.
#[test]
fn every_bit_is_reported() {
    /// The decoded fields alone, without the raw message kept beside them.
    fn fields(m: &Raw) -> String {
        let d = decode_message(m);
        format!("{:?} {:?} {:?}", d.message_type, d.protocol_version, d.body)
    }
    let seeds = [
        message(0, &[(1, &[0x12]), (2, b"SERIAL")]),
        message(0, &[(1, &[0x32]), (2, &[7; 16])]),
        message(0, &[(1, &[0x42]), (2, &[7; 20])]),
        message(1, &[(1, &[0x24]), (5, &[9; 14])]),
        message(2, &[(1, &[0x10])]),
        message(2, &[(1, &[0x11])]),
        message(3, &[(2, b"Survey")]),
        message(4, &[(1, &[0x05]), (2, &[9; 8])]),
        message(5, &[(2, b"OP-1")]),
    ];
    for seed in seeds {
        let before = fields(&seed);
        for bit in 0..MESSAGE_LEN * 8 {
            let mut changed = seed;
            changed[bit / 8] ^= 1 << (bit % 8);
            assert_ne!(fields(&changed), before, "bit {bit} of {seed:02x?}");
        }
    }
}

/// Found by mutation testing: nothing checked where "too short" ends, or that an empty record holds no
/// observation.
#[test]
fn shortest_packs_and_empty_record() {
    let refused = |bytes: &[u8]| decode_message_pack_strict(bytes).expect_err("refused");
    assert_eq!(refused(&[]), ParseError::TooShort);
    assert_eq!(refused(&[0xF2, 25]), ParseError::TooShort);
    assert_eq!(refused(&[0xF2, 25, 0]), ParseError::BadMessageCount);
    assert!(!RidPack::default().has_observation());
}

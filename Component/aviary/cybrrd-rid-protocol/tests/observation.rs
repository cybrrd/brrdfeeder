// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! The complete transport decode beyond the conformance vectors: one deviation at a time, frames cut at
//! every length, values only a receiver can supply, several payloads in one frame, and the identity memory.

use cybrrd_rid_core::message::FieldState;
use cybrrd_rid_protocol::observation::{
    observe_bluetooth, observe_wifi, AddressType, BeaconFrame, BluetoothDecoder, Content,
    Controller, Envelope, EventType, Inference, NotRemoteId, Observation, Phy,
};
use serde_json::Value;
use std::time::{Duration, Instant};

const VECTORS: &str = include_str!("conformance/vectors/transports.jsonl");

fn vector(id: &str, index: usize) -> Vec<u8> {
    let v = VECTORS
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).expect("vector JSON"))
        .find(|v| v["id"] == id)
        .unwrap_or_else(|| panic!("no vector {id}"));
    let h = v["frames"][index]["hex"].as_str().expect("hex").to_owned();
    (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn beacon() -> Vec<u8> {
    vector("bcn-ordinary", 0)
}
fn nan() -> Vec<u8> {
    vector("nan-ordinary", 0)
}
fn sync() -> Vec<u8> {
    vector("nan-sync-beacon", 0)
}
fn bt5() -> Vec<u8> {
    vector("bt5-ordinary", 0)
}
fn basic_id() -> Vec<u8> {
    vector("bt4-six-messages", 0)
}
fn location() -> Vec<u8> {
    vector("bt4-six-messages", 1)
}

/// The Remote ID element is the last one of the reference beacon.
const ELEMENT: usize = 259 - 210;

fn controller(extended: bool) -> Controller {
    Controller {
        address: [2, 0, 0, 0, 0, 1],
        address_type: None,
        extended,
        primary_phy: if extended { Phy::LeCoded } else { Phy::Le1M },
        secondary_phy: None,
        event_type: None,
        data_id: None,
        set_id: None,
        secondary_length: None,
        tx_power_dbm: None,
    }
}

fn marks(o: &Observation) -> Vec<&'static str> {
    let mut rows: Vec<_> = o.nonconformities.iter().map(|n| n.row).collect();
    rows.dedup();
    rows
}

#[track_caller]
fn one<'a>(found: Result<Vec<Observation<'a>>, NotRemoteId>) -> Observation<'a> {
    let mut found = found.expect("an observation");
    assert_eq!(found.len(), 1);
    found.remove(0)
}

/// Change one byte and name the rows that must then be marked. No row means the change is allowed.
#[track_caller]
fn wifi_marks(mut frame: Vec<u8>, at: usize, value: u8, want: &[&str]) {
    assert_ne!(frame[at], value, "the change must change something");
    frame[at] = value;
    assert_eq!(
        marks(&one(observe_wifi(&frame, None))),
        want,
        "byte {at} = {value}"
    );
}

#[test]
fn beacon_deviations_are_marked_one_by_one() {
    let e = ELEMENT;
    assert_eq!(beacon()[e..e + 6], [221, 208, 0xFA, 0x0B, 0xBC, 0x0D]);
    for (at, value, want) in [
        (0, 0x50, &["T-BCN-FRAME"][..]),
        (1, 0x40, &["T-BCN-FRAME"]),
        (1, 0x08, &[]), // a retry is ordinary
        (22, 0x01, &["T-BCN-FRAME"]),
        (22, 0x10, &[]), // sequence number, not fragment
        (e + 5, 0x0E, &["T-BCN-OUI", "T-BCN-PACK"]),
        (e + 6, 0xFF, &[]), // any counter
        (e + 7, 0xE2, &["T-BCN-PACK"]),
        (e + 8, 24, &["T-BCN-PACK"]),
        (e + 9, 0, &["T-BCN-IE", "T-BCN-PACK"]),
        (e + 9, 7, &["T-BCN-IE"]),
        (e + 9, 9, &["T-BCN-IE", "T-BCN-PACK"]),
        (e + 9, 10, &["T-BCN-IE", "T-BCN-PACK"]),
    ] {
        wifi_marks(beacon(), at, value, want);
    }
    // Another OUI is another maker's element.
    let mut other = beacon();
    other[e + 2] ^= 1;
    assert_eq!(observe_wifi(&other, None), Err(NotRemoteId::NoSignature));
    // Another vendor type is kept, but not read as if it were Remote ID.
    let mut kept = beacon();
    kept[e + 5] = 0x0E;
    let kept = one(observe_wifi(&kept, None));
    assert_eq!(kept.content, Content::Unreadable(&beacon()[e + 7..]));
}

/// Nine messages are the most the standard allows. Only NAN has room for a tenth: the beacon element and
/// the Bluetooth advertising data have one-byte lengths that end before it.
#[test]
fn nine_messages_pass_and_ten_are_kept_and_marked() {
    let extra = |n: usize| vec![0x32; 25 * n];
    let mut frame = beacon();
    frame.extend(extra(1));
    frame[ELEMENT + 1] += 25;
    frame[ELEMENT + 9] = 9;
    assert!(marks(&one(observe_wifi(&frame, None))).is_empty());

    let mut ad = bt5();
    ad.extend(extra(1));
    ad[0] += 25;
    ad[8] = 9;
    assert!(marks(&one(observe_bluetooth(&ad, controller(true)))).is_empty());

    for (count, want) in [(9, &[][..]), (10, &["T-NAN-PACK"])] {
        let whole = nan();
        let info = 4 + 25 * count;
        let mut frame = whole[..247].to_vec();
        frame.extend(extra(count - 8));
        frame.extend(&whole[247..]);
        frame[31..33].copy_from_slice(&(info as u16 + 10).to_le_bytes());
        frame[42] = info as u8;
        frame[46] = count as u8;
        let o = one(observe_wifi(&frame, None));
        assert_eq!(marks(&o), want);
        assert_eq!(o.content.messages().len(), count);
    }
}

#[test]
fn beacon_values_are_reported_as_sent() {
    let mut frame = beacon();
    frame[1] = 0x08;
    frame[10..22].copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]);
    let o = one(observe_wifi(&frame, Some(5180)));
    let Envelope::Beacon(b) = o.envelope else {
        panic!("{:?}", o.envelope)
    };
    assert_eq!(b.frame, BeaconFrame::Beacon);
    assert_eq!(b.frame_control, [0x80, 0x08]);
    assert_eq!(b.transmitter, [1, 2, 3, 4, 5, 6]);
    assert_eq!(b.bssid, [7, 8, 9, 10, 11, 12]);
    assert_eq!(b.frequency_mhz, Some(5180));
    assert_eq!(b.message_counter, Some(42));
    assert!(
        o.nonconformities.is_empty(),
        "any beacon channel is allowed"
    );
}

#[test]
fn every_payload_in_a_beacon_is_kept_in_order() {
    let mut frame = beacon();
    let element = frame[ELEMENT..].to_vec();
    let mut bad = element.clone();
    bad[9] = 0;
    frame.extend(&bad);
    frame.extend(&element);
    let found = observe_wifi(&frame, None).expect("observations");
    let marked: Vec<_> = found.iter().map(marks).collect();
    assert_eq!(
        marked,
        [vec![], vec!["T-BCN-IE", "T-BCN-PACK"], vec![]],
        "a bad payload hides neither neighbour"
    );
    // A payload that is cut off is kept beside a whole one.
    frame.truncate(frame.len() - 1);
    let found = observe_wifi(&frame, None).expect("observations");
    assert_eq!(marks(&found[2]), ["T-BCN-IE", "T-BCN-PACK"]);
    assert_eq!(found[2].content.messages().len(), 7);
}

/// What is left of a frame cut at any length: a reason before the signature, a marked observation after.
#[test]
fn frames_cut_at_every_length_leave_a_reason_or_a_mark() {
    let whole = beacon();
    for len in 0..whole.len() {
        let got = observe_wifi(&whole[..len], None);
        // The two elements before the Remote ID one end at 46 and 49.
        let clean_end = [36, 46, 49].contains(&len);
        if len < ELEMENT + 5 {
            let want = if clean_end {
                NotRemoteId::NoSignature
            } else {
                NotRemoteId::Truncated
            };
            assert_eq!(got, Err(want), "beacon cut to {len}");
        } else {
            let o = one(got);
            assert!(marks(&o).contains(&"T-BCN-IE"), "beacon cut to {len}");
            assert_eq!(marks(&o).contains(&"T-BCN-OUI"), len < ELEMENT + 6);
            assert_eq!(marks(&o).contains(&"T-BCN-COUNTER"), len < ELEMENT + 7);
        }
    }
    let whole = nan();
    for len in 0..whole.len() {
        let got = observe_wifi(&whole[..len], None);
        if len < 39 {
            let want = if len == 30 {
                NotRemoteId::NoSignature
            } else {
                NotRemoteId::Truncated
            };
            assert_eq!(got, Err(want), "NAN cut to {len}");
        } else {
            let o = one(got);
            let extension_gone = len == whole.len() - 7;
            assert_eq!(marks(&o).contains(&"T-NAN-FRAME"), !extension_gone, "{len}");
            assert_eq!(marks(&o).contains(&"T-NAN-SDA"), len < 247, "{len}");
            assert_eq!(marks(&o).contains(&"T-NAN-INSTANCE"), len < 41, "{len}");
            assert_eq!(marks(&o).contains(&"T-NAN-CONTROL"), len < 42, "{len}");
            assert_eq!(marks(&o).contains(&"T-NAN-INFOLEN"), len < 43, "{len}");
            assert_eq!(marks(&o).contains(&"T-NAN-COUNTER"), len < 44, "{len}");
        }
    }
    let whole = bt5();
    for len in 0..whole.len() {
        let got = observe_bluetooth(&whole[..len], controller(true));
        if len < 4 {
            let want = if len == 0 {
                NotRemoteId::NoSignature
            } else {
                NotRemoteId::Truncated
            };
            assert_eq!(got, Err(want), "advertisement cut to {len}");
        } else {
            let o = one(got);
            assert!(marks(&o).contains(&"T-BT5-ADSERVICE"));
            assert_eq!(marks(&o).contains(&"T-BT5-COUNTER"), len < 6);
        }
    }
    let whole = location();
    for len in 4..whole.len() {
        let o = one(observe_bluetooth(&whole[..len], controller(false)));
        assert!(marks(&o).contains(&"T-BT4-ADLEN"));
        assert_eq!(marks(&o).contains(&"T-BT4-APPCODE"), len < 5);
        assert_eq!(marks(&o).contains(&"T-BT4-COUNTER"), len < 6);
        assert!(marks(&o).contains(&"T-BT4-MESSAGE"));
    }
}

#[test]
fn nan_deviations_are_marked_one_by_one() {
    let frame = nan();
    assert_eq!(frame.len(), 254);
    assert_eq!(frame[247..250], [0x0E, 4, 0]);
    for (at, value, want) in [
        (1, 0x40, &["T-NAN-FRAME"][..]),
        (1, 0x08, &[]),
        (21, 0xFE, &["T-NAN-CLUSTER"]),
        (24, 0x09, &["T-NAN-CATEGORY"]),
        (25, 0x0A, &["T-NAN-CATEGORY"]),
        (39, 2, &["T-NAN-INSTANCE"]),
        (40, 1, &["T-NAN-INSTANCE"]),
        (41, 0x30, &["T-NAN-CONTROL"]),
        (42, 203, &["T-NAN-SDA", "T-NAN-INFOLEN"]),
        (43, 0xFF, &[]),
        (44, 0xE2, &["T-NAN-PACK"]),
        (45, 24, &["T-NAN-PACK"]),
        (46, 7, &["T-NAN-INFOLEN", "T-NAN-PACK"]),
        (46, 9, &["T-NAN-INFOLEN", "T-NAN-PACK"]),
        (248, 3, &["T-NAN-FRAME", "T-NAN-SDEA"]),
        (250, 2, &["T-NAN-SDEA"]),
        (252, 3, &["T-NAN-SDEA"]),
        (253, 0x77, &[]), // the service update indicator is the sender's to choose
    ] {
        wifi_marks(nan(), at, value, want);
    }
    for at in [26, 29, 30, 33, 38] {
        let mut other = nan();
        other[at] ^= 1;
        assert_eq!(
            observe_wifi(&other, None),
            Err(NotRemoteId::NoSignature),
            "byte {at}"
        );
    }
}

/// Optional fields come before the service info when the control byte says so. Their layout is not
/// guessed: the bytes are kept and no counter or length is claimed.
#[test]
fn nan_with_another_control_layout_is_kept_unread() {
    for control in [0x00, 0x01, 0x14, 0x18, 0x50] {
        let mut frame = nan();
        frame[41] = control;
        let o = one(observe_wifi(&frame, None));
        let Envelope::Nan(n) = o.envelope else {
            panic!("{:?}", o.envelope)
        };
        assert_eq!(n.service_control, Some(control));
        assert_eq!((n.service_info_length, n.message_counter), (None, None));
        assert_eq!(o.content, Content::Unreadable(&frame[42..247]));
        assert_eq!(
            marks(&o),
            [
                "T-NAN-CONTROL",
                "T-NAN-INFOLEN",
                "T-NAN-COUNTER",
                "T-NAN-PACK"
            ]
        );
    }
}

#[test]
fn nan_attributes_are_found_in_any_order_and_number() {
    let whole = nan();
    let (head, descriptor, extension) = (&whole[..30], &whole[30..247], &whole[247..]);
    let built = |parts: &[&[u8]]| [&[head], parts].concat().concat();

    let swapped = built(&[extension, descriptor]);
    let o = one(observe_wifi(&swapped, None));
    assert!(o.nonconformities.is_empty());
    let Envelope::Nan(n) = o.envelope else {
        panic!("{:?}", o.envelope)
    };
    assert_eq!(n.extension, Some(extension));

    let without = built(&[descriptor]);
    let o = one(observe_wifi(&without, None));
    assert!(o.nonconformities.is_empty(), "the extension is optional");

    let mut second = extension.to_vec();
    second[6] = 0x55;
    let twice = built(&[extension, descriptor, &second, descriptor]);
    let found = observe_wifi(&twice, None).expect("observations");
    assert_eq!(found.len(), 2);
    for o in &found {
        assert_eq!(marks(o), ["T-NAN-SDEA"]);
        assert!(matches!(o.envelope, Envelope::Nan(n) if n.extension == Some(extension)));
    }

    let mut foreign = descriptor.to_vec();
    foreign[3] ^= 1;
    let beside = built(&[&foreign, descriptor]);
    assert!(one(observe_wifi(&beside, None)).nonconformities.is_empty());

    let ragged = built(&[descriptor, &[0x0E]]);
    assert_eq!(marks(&one(observe_wifi(&ragged, None))), ["T-NAN-FRAME"]);
    let ragged_other = built(&[&foreign, &[0x0E]]);
    assert_eq!(
        observe_wifi(&ragged_other, None),
        Err(NotRemoteId::Truncated)
    );
}

#[test]
fn nan_channel_is_carried_and_judged() {
    let frame = nan();
    for (mhz, want) in [
        (None, &[][..]),
        (Some(2437), &[]),
        (Some(5745), &[]),
        (Some(2412), &["T-NAN-CHANNEL"]),
    ] {
        let o = one(observe_wifi(&frame, mhz));
        assert_eq!(marks(&o), want);
        assert!(matches!(o.envelope, Envelope::Nan(n) if n.frequency_mhz == mhz));
    }
}

#[test]
fn sync_beacon_is_kept_as_evidence() {
    let frame = sync();
    let o = one(observe_wifi(&frame, Some(2437)));
    let Envelope::NanSyncBeacon(s) = o.envelope else {
        panic!("{:?}", o.envelope)
    };
    assert_eq!(s.frame_control, [0x80, 0]);
    assert_eq!(s.transmitter, frame[10..16]);
    assert_eq!(s.cluster_id, frame[16..22]);
    assert_eq!(
        (s.master_preference, s.random_factor),
        (Some(0xFE), Some(0xEA))
    );
    assert_eq!(s.cluster_attribute, Some(&frame[50..63]));
    assert!(s.announces_remote_id);
    assert_eq!(s.frequency_mhz, Some(2437));
    assert_eq!(o.content, Content::None);
    assert!(o.content.messages().is_empty());
    assert!(o.nonconformities.is_empty());

    assert_eq!(frame[42..47], [0, 2, 0, 0xFE, 0xEA]);
    assert_eq!(frame[47..50], [1, 13, 0]);
    let row = &["T-NAN-SYNCBEACON"][..];
    for (at, value) in [(1, 0x40), (21, 0), (45, 1), (46, 1), (47, 9), (37, 33)] {
        wifi_marks(sync(), at, value, row);
    }
    // Known by its cluster when it names no service, and by its service when the cluster differs.
    wifi_marks(sync(), 71, 0, &[]);
    let mut stranger = sync();
    stranger[21] = 0;
    stranger[71] = 0;
    assert_eq!(observe_wifi(&stranger, None), Err(NotRemoteId::NoSignature));
    // One stray byte after the attributes.
    let mut ragged = sync();
    ragged.push(0);
    ragged[37] += 1;
    assert_eq!(marks(&one(observe_wifi(&ragged, None))), row);
}

#[test]
fn frames_of_other_kinds_are_refused_with_a_reason() {
    assert_eq!(observe_wifi(&[], None), Err(NotRemoteId::Truncated));
    for first in 0..=u8::MAX {
        let mut frame = beacon();
        frame[0] = first;
        let got = observe_wifi(&frame, None);
        match first {
            0x80 | 0x50 => assert!(got.is_ok()),
            _ => assert_eq!(got, Err(NotRemoteId::NoSignature), "{first:#x}"),
        }
    }
    let not_ours = [3, 0x16, 0xFA, 0xFE];
    assert_eq!(
        observe_bluetooth(&not_ours, controller(false)),
        Err(NotRemoteId::NoSignature)
    );
}

#[test]
fn bluetooth_deviations_are_marked_one_by_one() {
    #[track_caller]
    fn check(mut ad: Vec<u8>, extended: bool, at: usize, value: u8, want: &[&str]) {
        assert_ne!(ad[at], value);
        ad[at] = value;
        let o = one(observe_bluetooth(&ad, controller(extended)));
        assert_eq!(marks(&o), want, "byte {at} = {value}");
    }
    check(location(), false, 0, 29, &["T-BT4-ADLEN", "T-BT4-MESSAGE"]);
    check(
        location(),
        false,
        4,
        0x0C,
        &["T-BT4-APPCODE", "T-BT4-MESSAGE"],
    );
    check(location(), false, 5, 0xFF, &[]);
    for kind in 1..=5 {
        let base = if kind == 1 { basic_id() } else { location() };
        check(base, false, 6, kind << 4 | 2, &[]);
    }
    check(location(), false, 6, 0x62, &["T-BT4-MESSAGE"]);
    check(bt5(), true, 4, 0x0C, &["T-BT5-ADSERVICE", "T-BT5-PACK"]);
    check(bt5(), true, 5, 0xFF, &[]);
    check(bt5(), true, 6, 0xE2, &["T-BT5-PACK"]);
    check(bt5(), true, 7, 24, &["T-BT5-PACK"]);
    for count in [0, 7, 9] {
        check(bt5(), true, 8, count, &["T-BT5-PACK"]);
    }
    // One message where a Message Pack belongs, and the other way round.
    let ad = location();
    let o = one(observe_bluetooth(&ad, controller(true)));
    assert_eq!(marks(&o), ["T-BT5-PACK"]);
    assert_eq!(o.content.messages().len(), 1);
    let ad = bt5();
    let o = one(observe_bluetooth(&ad, controller(false)));
    assert_eq!(marks(&o), ["T-BT4-ADLEN", "T-BT4-MESSAGE"]);
    assert_eq!(o.content.messages().len(), 8);
    assert!(matches!(o.envelope, Envelope::Bluetooth4(_)));
}

/// A damaged header must not turn a Message Pack into one wrong message.
#[test]
fn a_pack_with_a_wrong_type_is_still_read_as_a_pack() {
    let mut ad = bt5();
    ad[6] = 0x12;
    let o = one(observe_bluetooth(&ad, controller(true)));
    let Content::Pack(p) = o.content else {
        panic!("{:?}", o.content)
    };
    assert_eq!((p.message_type.raw, p.messages().len()), (1, 8));
    assert_eq!(p.state, FieldState::Nonconforming);
}

#[test]
fn what_the_controller_reports_is_carried_and_judged() {
    let ad = bt5();
    let full = Controller {
        address: [1, 2, 3, 4, 5, 6],
        address_type: Some(AddressType::Public),
        extended: true,
        primary_phy: Phy::LeCoded,
        secondary_phy: Some(Phy::LeCoded),
        event_type: Some(EventType::Extended(0)),
        data_id: Some(0xABC),
        set_id: Some(7),
        secondary_length: Some(19 + 8 * 25),
        tx_power_dbm: None,
    };
    let o = one(observe_bluetooth(&ad, full));
    assert!(o.nonconformities.is_empty());
    assert!(matches!(o.envelope, Envelope::Bluetooth5(b) if b.controller == full));
    let with = |change: fn(&mut Controller)| {
        let mut c = full;
        change(&mut c);
        marks(&one(observe_bluetooth(&ad, c)))
    };
    assert!(with(|c| c.secondary_length = Some(18 + 8 * 25)).is_empty());
    for (got, want) in [
        (
            with(|c| c.secondary_length = Some(17 + 8 * 25)),
            "T-BT5-LENGTH",
        ),
        (
            with(|c| c.secondary_length = Some(20 + 8 * 25)),
            "T-BT5-LENGTH",
        ),
        (with(|c| c.secondary_length = Some(0)), "T-BT5-LENGTH"),
        (with(|c| c.primary_phy = Phy::Le1M), "T-BT5-PHY"),
        (with(|c| c.secondary_phy = Some(Phy::Le2M)), "T-BT5-PHY"),
        (
            with(|c| c.event_type = Some(EventType::Extended(0x01))),
            "T-BT5-ADVTYPE",
        ),
        (
            with(|c| c.event_type = Some(EventType::Extended(0x02))),
            "T-BT5-ADVTYPE",
        ),
        (
            with(|c| c.event_type = Some(EventType::Extended(0x10))),
            "T-BT5-ADVTYPE",
        ),
        // A legacy report cannot describe extended advertising.
        (
            with(|c| c.event_type = Some(EventType::Legacy(0))),
            "T-BT5-ADVTYPE",
        ),
    ] {
        assert_eq!(got, [want]);
    }
    // Data status bits say how the report was split up, not what kind of advertising it is.
    assert!(with(|c| c.event_type = Some(EventType::Extended(0x20))).is_empty());

    let ad = location();
    let legacy = Controller {
        primary_phy: Phy::Le1M,
        event_type: Some(EventType::Extended(0x10)),
        address_type: Some(AddressType::Random),
        ..controller(false)
    };
    let o = one(observe_bluetooth(&ad, legacy));
    assert!(o.nonconformities.is_empty());
    assert!(matches!(o.envelope, Envelope::Bluetooth4(b) if b.controller == legacy));
    for (c, want) in [
        (
            Controller {
                event_type: Some(EventType::Extended(0x13)),
                ..legacy
            },
            "T-BT4-ADVTYPE",
        ),
        (
            Controller {
                event_type: Some(EventType::Extended(0)),
                ..legacy
            },
            "T-BT4-ADVTYPE",
        ),
        (
            Controller {
                primary_phy: Phy::LeCoded,
                ..legacy
            },
            "T-BT4-PHY",
        ),
        (
            Controller {
                secondary_phy: Some(Phy::Le2M),
                ..legacy
            },
            "T-BT4-PHY",
        ),
    ] {
        assert_eq!(marks(&one(observe_bluetooth(&ad, c))), [want]);
    }
    let same = Controller {
        secondary_phy: Some(Phy::Le1M),
        ..legacy
    };
    assert!(marks(&one(observe_bluetooth(&ad, same))).is_empty());
}

#[test]
fn other_advertising_data_around_the_payload_is_stepped_over() {
    let ad = [
        &[2, 1, 6][..],
        &location(),
        &[3, 0x16, 0xFA, 0xFE],
        &basic_id(),
    ]
    .concat();
    let found = observe_bluetooth(&ad, controller(false)).expect("observations");
    let kinds: Vec<u8> = found
        .iter()
        .flat_map(|o| o.content.messages())
        .map(|m| m.message_type.raw)
        .collect();
    assert_eq!(kinds, [1, 0]);
    // A zero length ends the data; what follows is padding.
    let padded = [&[0][..], &location()].concat();
    assert_eq!(
        observe_bluetooth(&padded, controller(false)),
        Err(NotRemoteId::NoSignature)
    );
}

fn at(address: u8) -> Controller {
    Controller {
        address: [2, 0, 0, 0, 0, address],
        ..controller(false)
    }
}

fn joined(o: &Observation) -> Vec<([u8; 25], u64)> {
    o.inferences
        .iter()
        .map(|Inference::EarlierBasicId { message, age, .. }| (*message, age.as_secs()))
        .collect()
}

#[test]
fn an_earlier_identity_is_an_inference_and_expires() {
    let (id, loc) = (basic_id(), location());
    let raw_id: [u8; 25] = id[6..].try_into().expect("one message");
    let start = Instant::now();
    let after = |s| start + Duration::from_secs(s);
    let mut d = BluetoothDecoder::default();

    let first = one(d.observe(&loc, at(1), start));
    assert!(joined(&first).is_empty(), "kept, and nothing invented");
    assert!(joined(&one(d.observe(&id, at(1), start))).is_empty());
    let o = one(d.observe(&loc, at(1), after(59)));
    assert_eq!(joined(&o), [(raw_id, 59)]);
    assert_eq!(
        o.inferences,
        [Inference::EarlierBasicId {
            address: at(1).address,
            message: raw_id,
            age: Duration::from_secs(59)
        }]
    );
    assert_eq!(
        o.content.messages()[0].raw,
        &loc[6..],
        "received bytes only"
    );
    assert!(joined(&one(d.observe(&loc, at(2), after(59)))).is_empty());
    // A frame that names the aircraft itself gets nothing added, although an earlier name is known.
    let mut again = BluetoothDecoder::default();
    one(again.observe(&id, at(1), start));
    assert!(joined(&one(again.observe(&id, at(1), after(1)))).is_empty());
    assert!(joined(&one(d.observe(&loc, at(1), after(60)))).is_empty());
}

#[test]
fn one_identity_of_each_type_is_remembered_latest_first_seen_again() {
    let start = Instant::now();
    let after = |s| start + Duration::from_secs(s);
    let mut d = BluetoothDecoder::default();
    let serial = basic_id();
    let mut registration = basic_id();
    registration[7] = 0x22;
    let mut newer = basic_id();
    newer[8] = b'9';
    for (s, ad) in [&serial, &registration, &newer].into_iter().enumerate() {
        one(d.observe(ad, at(1), after(s as u64)));
    }
    let loc = location();
    let o = one(d.observe(&loc, at(1), after(10)));
    let message = |ad: &[u8]| -> [u8; 25] { ad[6..].try_into().expect("one message") };
    assert_eq!(
        joined(&o),
        [(message(&registration), 9), (message(&newer), 8)]
    );
    // Each expires by its own age.
    let o = one(d.observe(&loc, at(1), after(61)));
    assert_eq!(joined(&o), [(message(&newer), 59)]);

    // An empty Basic ID names nobody: it is not remembered and does not hide what is.
    let mut empty = basic_id();
    empty[8..28].fill(0);
    let o = one(d.observe(&empty, at(1), after(61)));
    assert_eq!(joined(&o), [(message(&newer), 59)]);
    assert!(joined(&one(d.observe(&empty, at(3), after(61)))).is_empty());
    assert!(joined(&one(d.observe(&loc, at(3), after(61)))).is_empty());
}

#[test]
fn a_pack_teaches_identity_too() {
    let mut d = BluetoothDecoder::default();
    let now = Instant::now();
    let mut coded = at(1);
    coded.extended = true;
    coded.primary_phy = Phy::LeCoded;
    let pack = bt5();
    assert!(joined(&one(d.observe(&pack, coded, now))).is_empty());
    let loc = location();
    let o = one(d.observe(&loc, at(1), now));
    assert_eq!(joined(&o).len(), 2, "serial and registration");
}

#[test]
fn identity_memory_is_bounded_and_forgets_the_oldest_address() {
    let mut d = BluetoothDecoder::default();
    let start = Instant::now();
    let after = |ms| start + Duration::from_millis(ms);
    let (id, loc) = (basic_id(), location());
    for n in 0..128 {
        one(d.observe(&id, at(n), after(u64::from(n))));
    }
    // Heard again when full: nobody is pushed out, and address 0 is no longer the oldest.
    one(d.observe(&id, at(0), after(200)));
    for n in 0..128 {
        assert_eq!(
            joined(&one(d.observe(&loc, at(n), after(201)))).len(),
            1,
            "{n}"
        );
    }
    one(d.observe(&id, at(200), after(202)));
    for (n, known) in [(0, 1), (1, 0), (2, 1), (200, 1)] {
        assert_eq!(
            joined(&one(d.observe(&loc, at(n), after(203)))).len(),
            known,
            "{n}"
        );
    }
}

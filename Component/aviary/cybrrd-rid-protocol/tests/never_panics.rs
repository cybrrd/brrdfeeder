// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Property: no bytes from the air may panic the decoder, and any record it returns must serialize.
//!
//! Random bytes alone are nearly always refused at the first check, so most inputs start from a real
//! conformance vector and are then damaged: bytes overwritten, then cut short or extended.

use cybrrd_rid_core::message::decode_message;
use cybrrd_rid_core::pack::decode_pack;
use cybrrd_rid_core::{decode_message_pack, decode_message_pack_strict, decode_single_message};
use cybrrd_rid_protocol::ble::{BleDecoder, BleMeta, BlePhy};
use cybrrd_rid_protocol::observation::{
    observe_bluetooth, observe_wifi, BluetoothDecoder, Controller, EventType, Phy,
};
use cybrrd_rid_protocol::record::{
    ClockTrust, ReceiverPosition, ReceiverPositionSource, Reception, Recorder,
};
use cybrrd_rid_protocol::router::ingest_frame;
use proptest::prelude::*;
use serde_json::Value;
use std::time::{Duration, Instant};

const MESSAGES: &str =
    include_str!("../../cybrrd-rid-core/tests/conformance/vectors/messages.jsonl");
const PACKS: &str = include_str!("../../cybrrd-rid-core/tests/conformance/vectors/packs.jsonl");
const TRANSPORTS: &str = include_str!("conformance/vectors/transports.jsonl");

fn bytes(v: &Value) -> Vec<u8> {
    let h = v["hex"].as_str().expect("hex");
    (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn lines(text: &str) -> impl Iterator<Item = Value> + '_ {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("vector JSON"))
}

fn payloads() -> Vec<Vec<u8>> {
    lines(MESSAGES)
        .chain(lines(PACKS))
        .filter(|v| v.get("hex").is_some())
        .map(|v| bytes(&v))
        .collect()
}

fn frames(bluetooth: bool) -> Vec<Vec<u8>> {
    lines(TRANSPORTS)
        .filter_map(|v| v["frames"].as_array().cloned())
        .flatten()
        .filter(|f| f.get("phy").is_some() == bluetooth)
        .map(|f| bytes(&f))
        .collect()
}

/// A seed with up to eight bytes overwritten, then cut or extended; one case in five is pure noise.
fn damaged(seeds: Vec<Vec<u8>>) -> impl Strategy<Value = Vec<u8>> {
    assert!(
        !seeds.is_empty(),
        "no seeds: the property would prove nothing"
    );
    let from_seed = (
        proptest::sample::select(seeds),
        proptest::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 0..8),
        any::<prop::sample::Index>(),
        0..3u8,
        proptest::collection::vec(any::<u8>(), 0..64),
    )
        .prop_map(|(mut b, edits, cut, shape, tail)| {
            for (at, value) in edits {
                let i = at.index(b.len());
                b[i] = value;
            }
            match shape {
                1 => b.truncate(cut.index(b.len() + 1)),
                2 => b.extend(tail),
                _ => {}
            }
            b
        });
    prop_oneof![4 => from_seed, 1 => proptest::collection::vec(any::<u8>(), 0..600)]
}

/// Every candidate frame ends in one record for each payload it holds, or in a counted reason. A frame
/// that shows it is Remote ID always gives a record: the only reasons left are that it showed nothing.
fn accounted(recorder: &mut Recorder, records: &[Value], raw: &[u8], payloads: usize) -> bool {
    let reason = recorder
        .take_drops(0, 1)
        .and_then(|d| Some(d["counts"].get(0)?["reason"].clone()));
    let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
    records.len() == payloads
        && match reason {
            Some(reason) => payloads == 0 && (reason == "no_signature" || reason == "truncated"),
            None => payloads > 0,
        }
        && records
            .iter()
            .all(|r| r["reception"]["raw_frame_hex"] == hex.as_str())
}

/// 9999-12-31T23:59:59.999999Z, the last time the format can write.
const LAST_US: u64 = 253_402_300_799_999_999;

fn evidence() -> impl Strategy<Value = Reception> {
    (
        0..=LAST_US,
        any::<u64>(),
        any::<bool>(),
        any::<Option<i32>>(),
        (
            any::<[f64; 2]>(),
            any::<Option<f32>>(),
            any::<Option<u64>>(),
        ),
    )
        .prop_map(
            |(received_at_us, monotonic_ns, trusted, rssi_dbm, (place, number, fix))| Reception {
                received_at_us,
                monotonic_ns,
                clock_trust: if trusted {
                    ClockTrust::Trusted
                } else {
                    ClockTrust::Unknown
                },
                clock_source: "any",
                rssi_dbm,
                channel: None,
                data_rate_kbps: None,
                position: (fix.is_some() || number.is_some()).then_some(ReceiverPosition {
                    latitude: place[0],
                    longitude: place[1],
                    altitude_m: number,
                    source: match fix {
                        Some(us) => ReceiverPositionSource::Gps {
                            measured_at_us: us % LAST_US,
                            fix_quality: us as u8,
                            satellites: None,
                            hdop: number,
                        },
                        None => ReceiverPositionSource::Configured,
                    },
                }),
            },
        )
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 20_000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn payload_decoders(b in damaged(payloads())) {
        let _ = decode_message_pack(&b);
        let _ = decode_message_pack_strict(&b);
        let _ = decode_single_message(&b);
        if let Some(m) = b.first_chunk() {
            let _ = decode_message(m);
        }
        if let Some(pack) = decode_pack(&b) {
            // Nothing is lost: header, messages and trailing bytes are the whole input.
            prop_assert_eq!(3 + 25 * pack.messages().len() + pack.trailing().len(), b.len());
        }
    }

    #[test]
    fn wifi_frames(b in damaged(frames(false)), rssi in any::<i32>(), reception in evidence()) {
        if let Some(record) = ingest_frame(&b, rssi) {
            prop_assert!(serde_json::to_string(&record).is_ok());
            // Whatever the older path accepts, the complete one must keep.
            prop_assert!(observe_wifi(&b, None).is_ok());
        }
        for o in observe_wifi(&b, Some(rssi.unsigned_abs())).unwrap_or_default() {
            prop_assert_eq!(o.raw, b.as_slice());
            let _ = o.content.messages();
        }
        let mut recorder = Recorder::new("n", "v", || [0; 16]);
        let records = recorder.wifi(&b, &reception);
        let payloads = observe_wifi(&b, None).map_or(0, |o| o.len());
        prop_assert!(accounted(&mut recorder, &records, &b, payloads) || !matches!(b.first(), Some(0x80 | 0x50 | 0xD0)));
    }

    #[test]
    fn bluetooth_sequences(
        ads in proptest::collection::vec((damaged(frames(true)), any::<bool>(), any::<bool>(), 0..3u8), 1..6),
        rssi in any::<i32>(),
        reception in evidence(),
    ) {
        // One decoder across the sequence: the identity cache is part of what must hold.
        let mut decoder = BleDecoder::default();
        let mut complete = BluetoothDecoder::default();
        let mut recorder = Recorder::new("n", "v", || [0; 16]);
        let start = Instant::now();
        for (ad, coded, extended, last) in ads {
            let phy = if coded { BlePhy::LeCoded } else { BlePhy::Le1M };
            let address = [2, 0, 0, 0, 0, last];
            let controller = Controller {
                address,
                address_type: None,
                extended,
                primary_phy: if coded { Phy::LeCoded } else { Phy::Le1M },
                secondary_phy: None,
                event_type: None,
                data_id: None,
                set_id: Some(last),
                secondary_length: Some(rssi as u16),
                tx_power_dbm: None,
            };
            let event_type = match rssi % 3 {
                0 => Some(EventType::Extended(rssi as u16)),
                1 => Some(EventType::Legacy(rssi as u8)),
                _ => None,
            };
            let reported = Controller { event_type, ..controller };
            let records = recorder.bluetooth(&ad, reported, &reception);
            let payloads = observe_bluetooth(&ad, controller).map_or(0, |o| o.len());
            prop_assert!(accounted(&mut recorder, &records, &ad, payloads));
            let kept = complete.observe(&ad, controller, start + Duration::from_secs(30 * u64::from(last)));
            if let Some(record) = decoder.ingest(&ad, address, rssi, BleMeta { phy, extended }) {
                prop_assert!(serde_json::to_string(&record).is_ok());
                prop_assert!(kept.is_ok());
            }
        }
    }
}

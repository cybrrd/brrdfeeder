// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! The G2 record beyond the conformance rules: every decoded field in its place, times, absent values,
//! cut and unusual frames, inferences, and the drop report. `conformance/expected-record.json` holds
//! the expected values that were committed before the code.

mod support;

use cybrrd_rid_protocol::observation::{AddressType, Controller, EventType, Phy};
use cybrrd_rid_protocol::record::{
    Channel, ChannelSource, ClockTrust, Radio, ReceiverPosition, Reception, Transport,
};
use serde_json::{json, Value};
use support::{advertisement, bytes, controller, hex, reception, record, recorder, vectors};

const TRANSPORTS: &str = include_str!("conformance/vectors/transports.jsonl");
const EXPECTED: &str = include_str!("conformance/expected-record.json");
const MESSAGES: &str =
    include_str!("../../cybrrd-rid-core/tests/conformance/vectors/messages.jsonl");

/// Register field -> where the record holds it, within its message.
const FIELDS: &[(&str, &str)] = &[
    ("F-HDR-TYPE", "/header/message_type"),
    ("F-HDR-VERSION", "/header/protocol_version"),
    ("F-BID-IDTYPE", "/id_type"),
    ("F-BID-UATYPE", "/ua_type"),
    ("F-BID-UASID", "/uas_id"),
    ("F-BID-RESERVED", "/reserved"),
    ("F-LOC-STATUS", "/operational_status"),
    ("F-LOC-FLAG-RESERVED", "/flags_reserved"),
    ("F-LOC-HEIGHTTYPE", "/height_type"),
    ("F-LOC-EWSEGMENT", "/ew_direction_segment"),
    ("F-LOC-SPEEDMULT", "/speed_multiplier"),
    ("F-LOC-DIRECTION", "/track_direction"),
    ("F-LOC-SPEED", "/speed"),
    ("F-LOC-VSPEED", "/vertical_speed"),
    ("F-LOC-LAT", "/latitude"),
    ("F-LOC-LON", "/longitude"),
    ("F-LOC-PRESSALT", "/pressure_altitude"),
    ("F-LOC-GEOALT", "/geodetic_altitude"),
    ("F-LOC-HEIGHT", "/height"),
    ("F-LOC-VACC", "/vertical_accuracy"),
    ("F-LOC-HACC", "/horizontal_accuracy"),
    ("F-LOC-BACC", "/baro_altitude_accuracy"),
    ("F-LOC-SACC", "/speed_accuracy"),
    ("F-LOC-TIMESTAMP", "/timestamp"),
    ("F-LOC-TSRESERVED", "/timestamp_reserved"),
    ("F-LOC-TSACC", "/timestamp_accuracy"),
    ("F-LOC-RESERVED", "/reserved"),
    ("F-AU0-TYPE", "/auth_type"),
    ("F-AU0-PAGE", "/page_number"),
    ("F-AU0-RESERVED", "/last_page_reserved"),
    ("F-AU0-LASTPAGE", "/last_page_index"),
    ("F-AU0-LENGTH", "/length"),
    ("F-AU0-TIMESTAMP", "/timestamp"),
    ("F-AU0-DATA", "/data"),
    ("F-AUN-TYPE", "/auth_type"),
    ("F-AUN-PAGE", "/page_number"),
    ("F-AUN-DATA", "/data"),
    ("F-SID-TYPE", "/description_type"),
    ("F-SID-TEXT", "/description"),
    ("F-SYS-RESERVED", "/flags_reserved"),
    ("F-SYS-CLASSTYPE", "/classification_type"),
    ("F-SYS-OPLOCTYPE", "/operator_location_type"),
    ("F-SYS-OPLAT", "/operator_latitude"),
    ("F-SYS-OPLON", "/operator_longitude"),
    ("F-SYS-AREACOUNT", "/area_count"),
    ("F-SYS-AREARADIUS", "/area_radius"),
    ("F-SYS-AREACEIL", "/area_ceiling"),
    ("F-SYS-AREAFLOOR", "/area_floor"),
    ("F-SYS-UACLASS", "/ua_classification"),
    ("F-SYS-OPALT", "/operator_altitude"),
    ("F-SYS-TIMESTAMP", "/timestamp"),
    ("F-SYS-RESERVEDEND", "/reserved"),
    ("F-OID-TYPE", "/operator_id_type"),
    ("F-OID-ID", "/operator_id"),
    ("F-OID-RESERVED", "/reserved"),
];

/// One message as a record holds it, received with this evidence.
fn message_with(message_hex: &str, r: &Reception) -> Value {
    let f = advertisement(message_hex);
    let data = bytes(f["hex"].as_str().expect("hex"));
    let mut records = recorder().bluetooth(&data, controller(&f), r);
    assert_eq!(records.len(), 1);
    records[0]["message"].take()
}

fn message(message_hex: &str) -> Value {
    message_with(message_hex, &reception(0))
}

fn untrusted() -> Reception {
    Reception {
        clock_trust: ClockTrust::Untrusted,
        ..reception(0)
    }
}

fn message_vector(id: &str) -> String {
    let all = vectors(MESSAGES);
    let v = all.iter().find(|v| v["id"] == id).expect("vector");
    v["hex"].as_str().expect("hex").to_owned()
}

fn frame(id: &str) -> Value {
    let all = vectors(TRANSPORTS);
    let v = all.iter().find(|v| v["id"] == id).expect("vector");
    v["frames"][0].clone()
}

fn near(got: &Value, want: &Value) -> bool {
    match (got.as_f64(), want.as_f64()) {
        (Some(g), Some(w)) => (g - w).abs() <= 1e-9,
        _ => got == want,
    }
}

#[test]
fn every_vector_field_is_in_its_place() {
    let mut checked = 0;
    for v in vectors(MESSAGES) {
        let id = v["id"].as_str().expect("id");
        let raw = v["hex"].as_str().expect("hex");
        // Untrusted, so the Location hour stays unresolved, as in the vectors.
        let m = message_with(raw, &untrusted());
        assert_eq!(m["raw_hex"], raw, "{id}");
        assert_eq!(m["index"], 0);
        for (field, want) in v["fields"].as_object().expect("fields") {
            let path = FIELDS.iter().find(|(f, _)| f == field).expect(field).1;
            let got = m.pointer(path).unwrap_or_else(|| panic!("{id}: {path}"));
            for (key, w) in want.as_object().expect("field") {
                let g = match (field.as_str(), key.as_str()) {
                    // The record names a code instead of repeating it as a value.
                    ("F-LOC-STATUS", "value") => &got["raw"],
                    ("F-BID-UASID", "value") => &got["text"],
                    ("F-SYS-UACLASS", "category" | "class_code") => &got[key]["raw"],
                    // Scored as times below.
                    (_, "unix_seconds" | "tenths_since_hour") => continue,
                    _ => &got[key],
                };
                assert!(near(g, w), "{id} {field} {key}: got {g}, want {w}");
                checked += 1;
            }
            // Nothing beyond what the vector gives, apart from names and rulings.
            for value in [
                "value",
                "text",
                "uuid",
                "session_id_hex",
                "value_utc",
                "data_after_null",
                "non_ascii",
            ] {
                let expected = match value {
                    // A text field always says whether it holds either.
                    "data_after_null" | "non_ascii" => {
                        let text = want.get("value").is_some() && got.get("raw_hex").is_some();
                        if text && want.get(value).is_none() {
                            assert_eq!(got[value], false, "{id} {field} {value}");
                        }
                        text
                    }
                    "text" => want.get("value").is_some() && field == "F-BID-UASID",
                    "value_utc" => want.get("unix_seconds").is_some(),
                    "value" if ["F-LOC-STATUS", "F-BID-UASID"].contains(&field.as_str()) => false,
                    _ => want.get(value).is_some(),
                };
                assert_eq!(got.get(value).is_some(), expected, "{id} {field} {value}");
            }
        }
    }
    assert!(checked > 1500, "only {checked} values checked");
}

#[test]
fn every_message_kind_has_its_class() {
    for (id, class, kind, name) in [
        ("bid-serial", "BasicIdMessage", "basic_id", "basic_id"),
        (
            "loc-ordinary",
            "LocationVectorMessage",
            "location_vector",
            "location_vector",
        ),
        (
            "au0-uas-sig",
            "AuthenticationPage0Message",
            "authentication_page0",
            "authentication",
        ),
        (
            "aun-page1",
            "AuthenticationPageMessage",
            "authentication_page",
            "authentication",
        ),
        ("sid-text", "SelfIdMessage", "self_id", "self_id"),
        ("sys-ordinary", "SystemMessage", "system", "system"),
        (
            "oid-basic",
            "OperatorIdMessage",
            "operator_id",
            "operator_id",
        ),
    ] {
        let m = message(&message_vector(id));
        assert_eq!(
            (&m["message_class"], &m["kind"]),
            (&json!(class), &json!(kind))
        );
        assert_eq!(m["header"]["message_type"]["label"], name);
    }
    let m = message(&message_vector("msg-type-undefined"));
    assert_eq!(m["message_class"], "UndefinedTypeMessage");
    assert_eq!(m["kind"], "undefined_type");
    assert!(m["header"]["message_type"].get("label").is_none());
}

#[test]
fn codes_are_named_as_the_standard_lists_them() {
    let m = message(&message_vector("loc-ordinary"));
    for (slot, label) in [
        ("operational_status", "airborne"),
        ("height_type", "above_ground_level"),
        ("ew_direction_segment", "below_180"),
        ("speed_multiplier", "x0.25"),
        ("vertical_accuracy", "lt_10m"),
        ("horizontal_accuracy", "lt_10m"),
        ("baro_altitude_accuracy", "lt_25m"),
        ("speed_accuracy", "lt_3mps"),
    ] {
        assert_eq!(m[slot]["label"], label, "{slot}");
    }
    let m = message(&message_vector("loc-acc-unknown"));
    assert_eq!(m["horizontal_accuracy"]["label"], "ge_18520m_or_unknown");
    assert_eq!(m["horizontal_accuracy"]["state"], "unknown");
    let m = message(&message_vector("loc-acc-reserved"));
    assert!(m["horizontal_accuracy"].get("label").is_none());

    let m = message(&message_vector("bid-uatype-15"));
    assert_eq!(m["id_type"]["label"], "serial_number");
    assert_eq!(m["ua_type"]["label"], "other");
    assert_eq!(
        message(&message_vector("au0-uas-sig"))["auth_type"]["label"],
        "uas_id_signature"
    );
    assert_eq!(
        message(&message_vector("sid-emergency"))["description_type"]["label"],
        "emergency"
    );
    assert_eq!(
        message(&message_vector("oid-basic"))["operator_id_type"]["label"],
        "operator_id"
    );
    let m = message(&message_vector("sys-ordinary"));
    assert_eq!(m["classification_type"]["label"], "european_union");
    assert_eq!(m["operator_location_type"]["label"], "dynamic");
    assert_eq!(m["ua_classification"]["category"]["label"], "open");
    assert_eq!(m["ua_classification"]["class_code"]["label"], "class_2");
}

/// The vector with one byte changed.
fn changed(id: &str, at: usize, byte: u8) -> Value {
    let mut raw = bytes(&message_vector(id));
    raw[at] = byte;
    message(&hex(&raw))
}

#[test]
fn a_reading_that_rests_on_a_ruling_names_it() {
    let ruling = |m: &Value, slot: &str| m[slot].get("ambiguity").cloned();
    let some = |id: &str| Some(json!(id));
    let plain = message(&message_vector("loc-ordinary"));
    for (slot, want) in [
        ("track_direction", None),
        ("speed", None),
        ("vertical_speed", None),
        ("latitude", None),
        ("pressure_altitude", some("AMB-06")),
        ("geodetic_altitude", None),
        ("timestamp", some("AMB-15")),
    ] {
        assert_eq!(ruling(&plain, slot), want, "{slot}");
    }
    for (id, slot, want) in [
        ("loc-direction-unknown", "track_direction", some("AMB-17")),
        (
            "loc-direction-out-of-range",
            "track_direction",
            some("AMB-17"),
        ),
        ("loc-speed-low-max", "speed", some("AMB-10")),
        ("loc-speed-unknown", "speed", some("AMB-10")),
        ("loc-vspeed-saturated", "vertical_speed", some("AMB-09")),
        ("loc-alt-top-code", "geodetic_altitude", some("AMB-03")),
        ("loc-alt-below-top", "geodetic_altitude", None),
        ("loc-ts-unknown", "timestamp", None),
        ("loc-ts-out-of-range", "timestamp", None),
        ("bid-idtype-undefined", "id_type", some("AMB-12")),
        (
            "sys-oplocation-undefined",
            "operator_location_type",
            some("AMB-11"),
        ),
        ("sys-ordinary", "operator_location_type", None),
        ("au0-uas-sig", "timestamp", some("AMB-05")),
    ] {
        assert_eq!(ruling(&message(&message_vector(id)), slot), want, "{id}");
    }
    // The last ID type the standard lists.
    assert_eq!(ruling(&changed("bid-serial", 1, 0x42), "id_type"), None);
    let version = |id| message(&message_vector(id))["header"]["protocol_version"].clone();
    assert_eq!(version("hdr-version-private")["ambiguity"], "AMB-08");
    assert!(version("hdr-version-undefined").get("ambiguity").is_none());
}

fn expected(section: &str) -> Value {
    let mut all: Value = serde_json::from_str(EXPECTED).expect("expected values");
    all[section].take()
}

fn cases(section: &str, at_least: usize) -> Vec<Value> {
    let cases = expected(section)["cases"].take();
    let cases = cases.as_array().expect("cases").clone();
    assert!(cases.len() >= at_least, "{section}: cases are missing");
    cases
}

/// Microseconds since 1970 for a time as the record writes it, found by asking the record.
fn microseconds(time: &str) -> u64 {
    let raw = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
    let written = |received_at_us| {
        let r = Reception {
            received_at_us,
            ..reception(0)
        };
        let record = recorder().wifi(&raw, &r).remove(0);
        record["reception"]["received_at_utc"]
            .as_str()
            .expect("time")
            .to_owned()
    };
    // Times of one form sort as text, so halving the range finds it.
    let (mut low, mut high) = (0, 4_102_444_800_000_000);
    while low < high {
        let middle = (low + high) / 2;
        if written(middle).as_str() < time {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    assert_eq!(written(low), time);
    low
}

#[test]
fn the_location_hour_is_the_one_closest_to_reception_by_a_trusted_clock() {
    use ClockTrust::{Trusted, Unknown, Untrusted};
    for case in cases("location_hour", 18) {
        let tenths = case["tenths"].as_u64().expect("tenths") as u16;
        let received_at_us = microseconds(case["received"].as_str().expect("time"));
        let mut raw = bytes(&message_vector("loc-ordinary"));
        raw[21..23].copy_from_slice(&tenths.to_le_bytes());
        for clock_trust in [Trusted, Untrusted, Unknown] {
            let r = Reception {
                received_at_us,
                clock_trust,
                ..reception(0)
            };
            let t = message_with(&hex(&raw), &r)["timestamp"].take();
            let mut want = json!({"raw": tenths, "state": "unresolved", "ambiguity": "AMB-15"});
            if clock_trust == Trusted && !case["value_utc"].is_null() {
                want["state"] = "value".into();
                want["value_utc"] = case["value_utc"].clone();
            }
            assert_eq!(t, want, "{case}");
        }
    }
}

#[test]
fn times_are_written_as_utc() {
    let written = |received_at_us| {
        let r = Reception {
            received_at_us,
            ..reception(0)
        };
        let raw = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
        recorder().wifi(&raw, &r)[0]["reception"]["received_at_utc"].clone()
    };
    for (seconds, want) in [
        (0, "1970-01-01T00:00:00.000001Z"),
        (951_782_399, "2000-02-28T23:59:59.000001Z"),
        (951_782_400, "2000-02-29T00:00:00.000001Z"),
        (951_868_800, "2000-03-01T00:00:00.000001Z"),
        (1_709_164_800, "2024-02-29T00:00:00.000001Z"),
        (1_735_689_599, "2024-12-31T23:59:59.000001Z"),
        (1_735_689_600, "2025-01-01T00:00:00.000001Z"),
        (1_740_787_200, "2025-03-01T00:00:00.000001Z"),
        (4_107_542_400, "2100-03-01T00:00:00.000001Z"),
    ] {
        assert_eq!(written(seconds * 1_000_000 + 1), want);
    }
    let m = message(&message_vector("sys-ordinary"));
    assert_eq!(m["timestamp"]["value_utc"], "2026-12-03T12:26:40.000000Z");
}

#[test]
fn the_receiver_evidence_is_written_as_given() {
    let raw = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
    let given = Reception {
        channel: Some(support::CHANNEL_6),
        data_rate_kbps: Some(5_500),
        ..reception(0)
    };
    let r = recorder().wifi(&raw, &given)[0]["reception"].clone();
    assert_eq!(
        r,
        json!({
            "received_at_utc": "2026-12-21T12:00:00.250000Z", "monotonic_ns": 5_000_000_000_u64,
            "clock_trust": "trusted", "clock_source": "gps", "transport": "wifi_beacon",
            "rssi_dbm": -60, "channel": 6, "frequency_mhz": 2437, "channel_source": "radiotap",
            "band": "2.4GHz",
            "receiver_position": {"source": "configured", "latitude": 40.5, "longitude": -95.25, "altitude_m": 320.1},
            "data_rate_kbps": 5_500, "raw_frame_hex": hex(&raw),
        })
    );
    // What was not reported is not there.
    let bare = Reception {
        rssi_dbm: None,
        clock_trust: ClockTrust::Unknown,
        clock_source: "system",
        ..reception(0)
    };
    let r = recorder().wifi(&raw, &bare)[0]["reception"].clone();
    assert_eq!(
        r,
        json!({
            "received_at_utc": "2026-12-21T12:00:00.250000Z", "monotonic_ns": 5_000_000_000_u64,
            "clock_trust": "unknown", "clock_source": "system", "transport": "wifi_beacon",
            "receiver_position": {"source": "configured", "latitude": 40.5, "longitude": -95.25, "altitude_m": 320.1},
            "raw_frame_hex": hex(&raw),
        })
    );
    // A fix has its time and quality. A value that is no number is left out.
    let fix = Reception {
        position: Some(support::FIX),
        ..reception(0)
    };
    let mut want = json!({
        "source": "gps", "latitude": 41.125, "longitude": -96.75, "altitude_m": 301.3,
        "measured_at_utc": "2026-12-21T11:59:59.350000Z", "fix_quality": 1, "satellites": 9,
        "hdop": 0.9,
    });
    let r = recorder().wifi(&raw, &fix)[0]["reception"]["receiver_position"].clone();
    assert_eq!(r, want);
    let bad = Reception {
        position: Some(ReceiverPosition {
            altitude_m: Some(f32::NAN),
            ..support::FIX
        }),
        ..fix
    };
    want.as_object_mut().expect("object").remove("altitude_m");
    let r = recorder().wifi(&raw, &bad)[0]["reception"]["receiver_position"].clone();
    assert_eq!(r, want);
    // A place that is not known is said to be so. It has no coordinates, least of all zeros.
    let nowhere = Reception {
        position: None,
        ..fix
    };
    let r = recorder().wifi(&raw, &nowhere)[0]["reception"]["receiver_position"].clone();
    assert_eq!(r, json!({"source": "unknown"}));
    assert_eq!(
        recorder().wifi(&raw, &untrusted())[0]["reception"]["clock_trust"],
        "untrusted"
    );
}

#[test]
fn a_channel_set_by_the_receiver_is_not_evidence_against_the_sender() {
    let raw = bytes(frame("nan-ordinary")["hex"].as_str().expect("hex"));
    let on = |number, frequency_mhz, source| {
        let r = Reception {
            channel: Some(Channel {
                number: Some(number),
                frequency_mhz,
                source,
            }),
            ..reception(0)
        };
        recorder().wifi(&raw, &r).remove(0)
    };
    let measured = on(36, 5180, ChannelSource::Radiotap);
    assert_eq!(measured["reception"]["band"], "5GHz");
    assert_eq!(
        measured["nonconformities"],
        json!([{"register_id": "T-NAN-CHANNEL", "element": "reception.channel",
                "detail": "neither channel 6 nor channel 149"}])
    );
    let configured = on(36, 5180, ChannelSource::Configured);
    assert_eq!(configured["reception"]["channel_source"], "configured");
    assert!(configured.get("nonconformities").is_none());
    assert!(on(1, 5955, ChannelSource::Configured)["reception"]
        .get("band")
        .is_none());
}

#[test]
fn wifi_framing_is_written_as_sent() {
    let record = |id| {
        let r = support::record(&mut recorder(), &frame(id), 0).remove(0);
        (r["beacon"].clone(), r["nan"].clone(), r)
    };
    let (beacon, nan, _) = record("bcn-ordinary");
    assert!(nan.is_null());
    assert_eq!(
        beacon,
        json!({
            "frame_type": 0, "frame_subtype": 8, "transmitter_address_hex": "021122334455",
            "bssid_hex": "021122334455", "element_id": 221, "element_length": 208,
            "oui_hex": "fa0bbc", "vendor_type": 13, "message_counter": 42,
        })
    );
    let (probe, _, _) = record("bcn-as-probe-response");
    assert_eq!(probe["frame_subtype"], 5);
    let (beacon, nan, r) = record("nan-ordinary");
    assert!(beacon.is_null());
    assert_eq!(r["reception"]["transport"], "wifi_nan");
    let transmitter = frame("nan-ordinary")["hex"].as_str().expect("hex")[20..32].to_owned();
    assert_eq!(
        nan,
        json!({
            "frame_type": 0, "frame_subtype": 13, "transmitter_address_hex": transmitter,
            "cluster_id_hex": "506f9a0100ff", "category": 4, "action": 9, "oui_hex": "506f9a",
            "oui_type": 19, "attribute_id": 3, "attribute_length": 214,
            "service_id_hex": "8869199d9209", "instance_id": 1, "requestor_id": 0,
            "service_control": 16, "service_info_length": 204, "message_counter": 43,
            "sdea": {"attribute_id": 14, "length": 4, "instance_id": 1, "control": 512,
                     "service_update_indicator": 43},
        })
    );
}

#[test]
fn bluetooth_framing_is_written_as_reported() {
    let f = frame("bt5-ordinary");
    let data = bytes(f["hex"].as_str().expect("hex"));
    let full = Controller {
        address_type: Some(AddressType::Public),
        secondary_phy: Some(Phy::Le2M),
        event_type: Some(EventType::Extended(0x01)),
        data_id: Some(0xABC),
        set_id: Some(7),
        secondary_length: Some(219),
        tx_power_dbm: Some(-4),
        ..controller(&f)
    };
    let r = recorder().bluetooth(&data, full, &reception(0)).remove(0);
    assert_eq!(
        r["bt5"],
        json!({
            "advertising_type": 1, "advertising_type_list": "hci_extended_event_type",
            "tx_power_dbm": -4, "primary_phy": "le_coded", "secondary_phy": "le_2m",
            "address_hex": "c2005e005301", "address_type": "public", "adi_data_id": 0xABC,
            "adi_set_id": 7, "secondary_length": 219, "ad_length": 208, "ad_type": 22,
            "service_uuid": 0xFFFA, "application_code": 13, "message_counter": 48,
        })
    );
    assert_eq!(
        r["reception"]["phy"], "le_2m",
        "the data came on the secondary channel"
    );
    assert_eq!(r["reception"]["transport"], "bt5_long_range");
    let elements: Vec<_> = r["nonconformities"]
        .as_array()
        .expect("some")
        .iter()
        .map(|n| (n["register_id"].clone(), n["element"].clone()))
        .collect();
    assert_eq!(
        elements,
        [
            (json!("T-BT5-ADVTYPE"), json!("bt5.advertising_type")),
            (json!("T-BT5-PHY"), json!("bt5.primary_phy")),
        ]
    );

    let bare = Controller {
        address_type: None,
        ..controller(&f)
    };
    let r = recorder().bluetooth(&data, bare, &reception(0)).remove(0);
    assert_eq!(r["bt5"]["address_type"], "unknown");
    for absent in [
        "secondary_phy",
        "adi_data_id",
        "adi_set_id",
        "secondary_length",
    ] {
        assert!(r["bt5"].get(absent).is_none(), "{absent}");
    }
    assert_eq!(r["reception"]["phy"], "le_coded");

    let f = frame("bt4-location-first");
    let r = record(&mut recorder(), &f, 0).remove(0);
    assert_eq!(
        (
            &r["bt4"]["phy"],
            &r["bt4"]["advertising_type"],
            &r["bt4"]["ad_length"]
        ),
        (&json!("le_1m"), &json!(16), &json!(30))
    );
    assert_eq!(r["reception"]["transport"], "bt4_legacy");
    assert_eq!(r["bt4"]["address_type"], "random");
}

#[test]
fn a_pack_is_whole_and_in_order() {
    let f = frame("bcn-ie-extra-byte");
    let r = record(&mut recorder(), &f, 0).remove(0);
    let pack = &r["pack"];
    assert_eq!(pack["header"]["message_type"]["label"], "message_pack");
    assert_eq!(
        pack["message_size"],
        json!({"raw": 25, "state": "value", "value": 25})
    );
    assert_eq!(pack["message_count"]["raw"], 8);
    let raw = pack["raw_hex"].as_str().expect("hex");
    assert_eq!(raw.len(), 2 * (3 + 8 * 25 + 1), "the extra byte is kept");
    let messages = pack["messages"].as_array().expect("messages");
    assert_eq!(messages.len(), 8);
    for (i, m) in messages.iter().enumerate() {
        assert_eq!(m["index"], i);
        assert_eq!(m["raw_hex"], raw[6 + 50 * i..56 + 50 * i]);
    }
    assert!(r.get("message").is_none());
    assert!(!r["nonconformities"].as_array().expect("marked").is_empty());
}

#[test]
fn every_framing_row_names_a_part_of_the_record() {
    let source = include_str!("../src/observation.rs");
    let rows: Vec<&str> = source
        .split('"')
        .filter(|s| s.starts_with("T-") && s.len() < 20)
        .collect();
    assert!(rows.len() > 30);
    let record = include_str!("../src/record.rs");
    for row in rows {
        assert!(record.contains(&format!("\"{row}\"")), "{row}");
    }
}

/// The one envelope a record has.
fn envelope(record: &Value) -> &Value {
    let mut found = ["beacon", "nan", "nan_sync", "bt4", "bt5"]
        .iter()
        .filter_map(|slot| record.get(slot));
    let envelope = found.next().expect("an envelope");
    assert!(found.next().is_none(), "one envelope only");
    envelope
}

/// Record a vector's frame cut to this many bytes. `None` when it was counted instead.
fn cut(id: &str, length: usize) -> Option<Value> {
    let mut f = frame(id);
    let whole = f["hex"].as_str().expect("hex").to_owned();
    f["hex"] = whole[..2 * length].into();
    let mut rec = recorder();
    let mut records = record(&mut rec, &f, 0);
    let dropped = rec.take_drops(0, 1);
    assert_eq!(
        records.len() + usize::from(dropped.is_some()),
        1,
        "{id} cut to {length}: a record or a reason"
    );
    if let Some(report) = dropped {
        let reason = &report["counts"][0]["reason"];
        assert!(
            ["no_signature", "truncated"].contains(&reason.as_str().expect("reason")),
            "{id} cut to {length}: {reason}"
        );
    }
    records.pop()
}

#[test]
fn an_absent_value_is_listed_with_its_reason() {
    for case in cases("absent", 25) {
        let id = case["vector"].as_str().expect("vector");
        let whole = frame(id)["hex"].as_str().expect("hex").len() / 2;
        let length = case["length"].as_u64().map_or_else(
            || whole - case["from_end"].as_u64().expect("from_end") as usize,
            |n| n as usize,
        );
        let r = cut(id, length).expect("a record");
        let absent = envelope(&r).get("absent").cloned();
        // The list is left out when nothing is absent.
        assert_eq!(absent.unwrap_or(json!([])), case["absent"], "{case}");
        assert_ne!(absent_and_given(&r), Some(true), "{case}");
    }
}

/// Is any value both given and listed as absent?
fn absent_and_given(record: &Value) -> Option<bool> {
    let envelope = envelope(record);
    let absent = envelope.get("absent")?.as_array().expect("a list");
    Some(absent.iter().any(|a| {
        let path = a["slot"].as_str().expect("slot").replace('.', "/");
        envelope.pointer(&format!("/{path}")).is_some()
    }))
}

#[test]
fn a_frame_cut_anywhere_after_its_signature_gives_a_marked_record() {
    // The first length at which each frame has shown that it is Remote ID.
    for (id, signature) in [
        ("bcn-ordinary", 54),
        ("nan-ordinary", 39),
        ("nan-sync-beacon", 42),
        ("bt4-location-first", 4),
        ("bt5-ordinary", 4),
    ] {
        let whole = frame(id)["hex"].as_str().expect("hex").to_owned();
        for length in 1..whole.len() / 2 {
            let r = cut(id, length);
            assert_eq!(r.is_some(), length >= signature, "{id} cut to {length}");
            let Some(r) = r else { continue };
            assert_eq!(r["reception"]["raw_frame_hex"], whole[..2 * length]);
            // Without its 7-byte extension attribute, which is optional, the NAN frame is whole.
            let conforming = id == "nan-ordinary" && length == whole.len() / 2 - 7;
            assert_eq!(
                r.get("nonconformities").is_none(),
                conforming,
                "{id} cut to {length}"
            );
        }
    }
}

#[test]
fn a_whole_frame_that_leaves_a_value_out_says_it_was_not_sent() {
    let absent = |r: &Value| envelope(r).get("absent").cloned().expect("a list");
    let listed = |slots: &[(&str, &str)]| -> Value {
        slots
            .iter()
            .map(|(slot, reason)| json!({"slot": slot, "reason": reason}))
            .collect()
    };
    // The vendor element ends after its OUI, and the frame ends with it.
    let mut raw = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
    raw.truncate(54);
    raw[50] = 3;
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    let both = [("vendor_type", "not_sent"), ("message_counter", "not_sent")];
    assert_eq!(absent(&r), listed(&both));
    // The same for service data that ends after its UUID.
    let f = frame("bt4-location-first");
    let r = recorder()
        .bluetooth(&[3, 0x16, 0xFA, 0xFF], controller(&f), &reception(0))
        .remove(0);
    let want = [
        ("application_code", "not_sent"),
        ("message_counter", "not_sent"),
        ("tx_power_dbm", "not_reported"),
    ];
    assert_eq!(absent(&r), listed(&want));
    // A control byte that puts another field before the service info: where the rest is, is unknown.
    let mut raw = bytes(frame("nan-ordinary")["hex"].as_str().expect("hex"));
    raw[41] = 0x14;
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    let want = [
        ("service_info_length", "unreadable"),
        ("message_counter", "unreadable"),
    ];
    assert_eq!(absent(&r), listed(&want));
    assert!(r.get("pack").is_none() && r.get("message").is_none());
    // An extension attribute that is whole and too short to be one.
    let mut raw = bytes(frame("nan-ordinary")["hex"].as_str().expect("hex"));
    raw.truncate(raw.len() - 7);
    raw.extend([0x0E, 2, 0, 1, 0]);
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    assert_eq!(absent(&r), listed(&[("sdea", "unreadable")]));
    // One without its last byte, and whole.
    raw.truncate(raw.len() - 5);
    raw.extend([0x0E, 3, 0, 1, 0, 2]);
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    let want = [("sdea.service_update_indicator", "not_sent")];
    assert_eq!(absent(&r), listed(&want));
    // A synchronisation beacon with no attribute but the service ID list.
    let sync = bytes(frame("nan-sync-beacon")["hex"].as_str().expect("hex"));
    let mut raw = sync[..42].to_vec();
    raw[37] = 13;
    raw.extend(&sync[sync.len() - 9..]);
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    let want = [
        ("master_preference", "not_sent"),
        ("random_factor", "not_sent"),
        ("cluster_attribute_hex", "not_sent"),
    ];
    assert_eq!(absent(&r), listed(&want));
    assert_eq!(r["nan_sync"]["announces_remote_id"], true);
}

#[test]
fn a_synchronisation_beacon_is_recorded_as_part_of_nan() {
    let want = expected("nan_sync_beacon");
    let r = record(&mut recorder(), &frame("nan-sync-beacon"), 0).remove(0);
    assert_eq!(r["nan_sync"], want["nan_sync"]);
    assert_eq!(r["reception"]["transport"], want["transport"]);
    assert!(r.get("nonconformities").is_none());
    assert!(r.get("pack").is_none() && r.get("message").is_none());
    // Another cluster that names the service is kept and marked.
    let mut raw = bytes(frame("nan-sync-beacon")["hex"].as_str().expect("hex"));
    raw[21] = 0;
    let r = recorder().wifi(&raw, &reception(0)).remove(0);
    assert_eq!(r["nan_sync"]["cluster_id_hex"], "506f9a010000");
    assert_eq!(r["nonconformities"][0]["element"], "nan_sync");
}

#[test]
fn an_advertising_type_names_its_list() {
    let f = frame("bt4-location-first");
    let data = bytes(f["hex"].as_str().expect("hex"));
    let with = |event_type| {
        let c = Controller {
            event_type,
            ..controller(&f)
        };
        recorder().bluetooth(&data, c, &reception(0)).remove(0)
    };
    for case in cases("advertising_type", 5) {
        let code = case["code"].as_u64().expect("code") as u16;
        let r = with(Some(if case["list"] == "hci_legacy_event_type" {
            EventType::Legacy(code as u8)
        } else {
            EventType::Extended(code)
        }));
        assert_eq!(r["bt4"]["advertising_type"], case["code"]);
        assert_eq!(r["bt4"]["advertising_type_list"], case["list"]);
        let conforming = r.get("nonconformities").is_none();
        assert_eq!(conforming, case["conforming"], "{case}");
        if !conforming {
            assert_eq!(r["nonconformities"][0]["register_id"], "T-BT4-ADVTYPE");
        }
    }
    let r = with(None);
    assert_eq!(
        r["bt4"]["absent"],
        json!([{"slot": "advertising_type", "reason": "not_reported"},
               {"slot": "advertising_type_list", "reason": "not_reported"},
               {"slot": "tx_power_dbm", "reason": "not_reported"}])
    );
}

#[test]
fn a_frequency_that_is_no_known_channel_is_kept() {
    let raw = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
    let r = Reception {
        channel: Some(Channel {
            number: None,
            frequency_mhz: 2400,
            source: ChannelSource::Radiotap,
        }),
        ..reception(0)
    };
    let r = recorder().wifi(&raw, &r)[0]["reception"].clone();
    assert!(r.get("channel").is_none());
    assert_eq!(
        (&r["frequency_mhz"], &r["channel_source"], &r["band"]),
        (&json!(2400), &json!("radiotap"), &json!("2.4GHz"))
    );
}

#[test]
fn drops_are_counted_reported_once_and_apart_from_other_frames() {
    let mut rec = recorder();
    assert!(rec.take_drops(0, 1).is_none());
    // A data frame is no candidate; an ordinary beacon is one, without a signature.
    assert!(rec.wifi(&[0x08; 60], &reception(0)).is_empty());
    assert!(rec.wifi(&[], &reception(0)).is_empty());
    assert!(rec.take_drops(0, 1).is_none());
    let mut plain = vec![0; 36];
    for first in [0x80, 0x50, 0x80] {
        plain[0] = first;
        assert!(rec.wifi(&plain, &reception(0)).is_empty());
    }
    let f = frame("bt5-ordinary");
    assert!(rec
        .bluetooth(&[2, 1, 6], controller(&f), &reception(0))
        .is_empty());
    rec.drop_frame(Transport::Nan, "bad_fcs");
    assert_eq!(
        rec.take_drops(0, 60_000_000).expect("a report"),
        json!({
            "node": {"node_id": support::NODE, "software_version": support::VERSION},
            "interval_start_utc": "1970-01-01T00:00:00.000000Z",
            "interval_end_utc": "1970-01-01T00:01:00.000000Z",
            "counts": [
                {"transport": "bt5_long_range", "reason": "no_signature", "count": 1},
                {"transport": "wifi_nan", "reason": "bad_fcs", "count": 1},
                {"transport": "wifi_beacon", "reason": "no_signature", "count": 3},
            ],
        })
    );
    assert!(rec.take_drops(0, 1).is_none());
}

#[test]
fn records_are_numbered_without_gaps_and_a_frame_keeps_one_number() {
    let mut rec = recorder();
    let mut two = bytes(frame("bcn-ordinary")["hex"].as_str().expect("hex"));
    let element = two[two.len() - 210..].to_vec();
    two.extend(element);
    let numbers = |records: &[Value]| -> Vec<(u64, String)> {
        records
            .iter()
            .map(|r| {
                (
                    r["identity"]["capture_sequence"].as_u64().expect("number"),
                    r["identity"]["observation_id"]
                        .as_str()
                        .expect("id")
                        .to_owned(),
                )
            })
            .collect()
    };
    let first = numbers(&rec.wifi(&two, &reception(0)));
    assert_eq!(first.len(), 2);
    assert_eq!((first[0].0, first[1].0), (0, 0));
    assert_ne!(first[0].1, first[1].1);
    assert_eq!(first[0].1, "00000000-0000-4000-8000-000000000001");
    assert!(rec.wifi(&[0x80; 10], &reception(1)).is_empty());
    assert_eq!(numbers(&rec.wifi(&two, &reception(2)))[0].0, 1);
}

#[test]
fn an_inference_points_at_the_observation_it_rests_on() {
    let all = vectors(TRANSPORTS);
    let six = all
        .iter()
        .find(|v| v["id"] == "bt4-six-messages")
        .expect("vector");
    let (id, loc) = (&six["frames"][0], &six["frames"][1]);
    let of = |r: &Value| {
        r["identity"]["observation_id"]
            .as_str()
            .expect("id")
            .to_owned()
    };
    let mut rec = recorder();
    let first = record(&mut rec, id, 0).remove(0);
    assert!(first.get("inferences").is_none());
    let joined = record(&mut rec, loc, 15).remove(0);
    let raw = first["message"]["raw_hex"].as_str().expect("hex");
    assert_eq!(
        joined["inferences"],
        json!([{
            "kind": "earlier_basic_id",
            "basis": format!("address c2005e005301 sent Basic ID message {raw} 1.500 s before this advertisement"),
            "related_observation_ids": [of(&first)],
            "basic_id_raw_hex": raw,
        }])
    );
    // The latest observation of that message, not the first.
    let again = record(&mut rec, id, 20).remove(0);
    let joined = record(&mut rec, loc, 30).remove(0);
    assert_eq!(
        joined["inferences"][0]["related_observation_ids"],
        json!([of(&again)])
    );
    // A controller that gives no advertising type no longer costs the record, or the link to it.
    let data = bytes(id["hex"].as_str().expect("hex"));
    let silent = Controller {
        event_type: None,
        ..controller(id)
    };
    let heard = rec.bluetooth(&data, silent, &reception(40)).remove(0);
    let joined = record(&mut rec, loc, 50).remove(0);
    assert_eq!(joined["inferences"].as_array().expect("one").len(), 1);
    assert_eq!(
        joined["inferences"][0]["related_observation_ids"],
        json!([of(&heard)])
    );
    // A minute after it was last heard, nothing is concluded.
    assert!(record(&mut rec, loc, 640)
        .remove(0)
        .get("inferences")
        .is_none());
}

#[test]
fn each_id_type_and_address_keeps_its_own_origin() {
    let mut rec = recorder();
    let mut send = |message_hex: &str, last: u8, n: u64| {
        let f = advertisement(message_hex);
        let c = Controller {
            address: [2, 0, 0, 0, 0, last],
            ..controller(&f)
        };
        rec.bluetooth(&bytes(f["hex"].as_str().expect("hex")), c, &reception(n))
            .remove(0)
    };
    let id = |r: &Value| r["identity"]["observation_id"].clone();
    let (serial, uuid) = (message_vector("bid-serial"), message_vector("bid-utm-uuid"));
    let a_serial = id(&send(&serial, 1, 0));
    let a_uuid = id(&send(&uuid, 1, 1));
    let b_serial = id(&send(&serial, 2, 2));
    // 126 more addresses: as many as are remembered. The first two must still be known.
    for last in 3..=128 {
        send(&serial, last, 3);
        send(&uuid, last, 3);
    }
    let loc = message_vector("loc-ordinary");
    let origins = |r: &Value| -> Vec<Value> {
        r["inferences"]
            .as_array()
            .expect("some")
            .iter()
            .map(|i| i["related_observation_ids"][0].clone())
            .collect()
    };
    assert_eq!(origins(&send(&loc, 1, 4)), [a_serial, a_uuid]);
    assert_eq!(origins(&send(&loc, 2, 5)), [b_serial]);
}

#[test]
fn the_memory_of_origins_is_bounded() {
    // 2,048 are held. The oldest goes first.
    let mut rec = recorder();
    let f = advertisement(&message_vector("bid-serial"));
    let data = bytes(f["hex"].as_str().expect("hex"));
    let mut heard = |n: u16| {
        let [high, low] = n.to_be_bytes();
        let c = Controller {
            address: [2, 0, 0, 0, high, low],
            ..controller(&f)
        };
        rec.bluetooth(&data, c, &reception(0));
        c
    };
    for n in 0..3_000 {
        heard(n);
    }
    let last = heard(3_000);
    let loc = advertisement(&message_vector("loc-ordinary"));
    let r = rec
        .bluetooth(
            &bytes(loc["hex"].as_str().expect("hex")),
            last,
            &reception(1),
        )
        .remove(0);
    assert_eq!(
        r["inferences"][0]["related_observation_ids"]
            .as_array()
            .expect("one")
            .len(),
        1
    );
}

#[test]
fn frames_lost_unseen_add_up_until_reported() {
    let mut rec = recorder();
    rec.lost_unseen(Radio::Bluetooth, 0);
    assert!(rec.take_drops(0, 1).is_none());
    rec.lost_unseen(Radio::Wifi, 3);
    rec.lost_unseen(Radio::Wifi, 4);
    let report = rec.take_drops(0, 1).expect("a report");
    assert_eq!(
        report["lost_unseen"],
        json!([{"radio": "wifi", "count": 7}])
    );
    assert!(rec.take_drops(0, 1).is_none());
}

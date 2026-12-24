// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! G2 conformance harness for F3411-22a transport framing (Wi-Fi Beacon, NAN, Bluetooth 4 and 5).
//!
//! `tests/conformance/vectors/transports.jsonl` holds whole frames and, per register row, the value
//! on the air and whether it conforms. Wi-Fi frames come from the independent reference builder.
//!
//! Scoring, per frame and row:
//! * a conforming frame must yield a record, with the right value where the row is one the decoder reports;
//! * a frame that deviates on a row must yield a record that marks that row as nonconforming;
//! * a row the decoder has no way to report is absent.
//!
//! That is done twice. `g2_rows` and `g2_rules` score `observation`, the complete transport decode, where a
//! row passes only if its value is reported as sent and exactly the deviating rows are marked, and the
//! messages come back whole. `rows` and `rules` score the older record, which the engine still uses.
//!
//! The outcome must equal `tests/conformance/predictions.json`, committed before this test existed.
//! Everything is in one test because the Bluetooth reject counters are global to the process.

use cybrrd_rid_core::message::{Body, FieldState, Id};
use cybrrd_rid_protocol::ble::{self, BleDecoder, BleMeta, BlePhy};
use cybrrd_rid_protocol::observation::{
    observe_wifi, AddressType, BeaconFrame, BluetoothDecoder, Content, Controller, Envelope,
    EventType, Inference, Observation, Phy,
};
use cybrrd_rid_protocol::router::ingest_frame;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Instant;

const VECTORS: &str = include_str!("conformance/vectors/transports.jsonl");
const PREDICTIONS: &str = include_str!("conformance/predictions.json");

/// The committed text, or the file of this name in the folder `RID_CAPTURE_VECTORS` points at. Real recordings
/// hold serials and positions, so they are kept private and scored with this same test.
fn source(name: &str, public: &str) -> String {
    std::env::var_os("RID_CAPTURE_VECTORS").map_or_else(
        || public.to_owned(),
        |dir| {
            let path = std::path::Path::new(&dir).join(name);
            std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
        },
    )
}

/// Rows today's record cannot carry in full.
const NOT_REPORTED: &[&str] = &[
    "T-BCN-BSSID",
    "T-BCN-CHANNEL",
    "T-NAN-SDEA",
    "T-NAN-CHANNEL",
    "T-BT4-ADVTYPE",
    "T-BT4-TXADD",
    "T-BT5-ADVTYPE",
    "T-BT5-ADVA",
    "T-BT5-ADI",
    "T-BT5-LENGTH",
];

#[derive(Default)]
struct Outcome {
    pass: usize,
    fail: usize,
    absent: usize,
    failures: Vec<String>,
}

impl Outcome {
    fn score(&mut self, ok: bool, why: String) {
        if ok {
            self.pass += 1;
        } else {
            self.fail += 1;
            self.failures.push(why);
        }
    }

    fn verdict(&self) -> &'static str {
        match (self.pass, self.fail, self.absent) {
            (0, 0, _) => "absent",
            (_, 0, 0) => "pass",
            (0, _, _) => "fail",
            _ => "partial",
        }
    }
}

fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn address(text: &str) -> [u8; 6] {
    let parts: Vec<u8> = text
        .split(':')
        .map(|p| u8::from_str_radix(p, 16).expect("address"))
        .collect();
    parts.try_into().expect("six bytes")
}

/// Bluetooth drops counted with a reason so far. Wi-Fi has no such counter.
fn counted_drops() -> u64 {
    ble::reject_counts().iter().sum::<u64>() + ble::unassociated_dropped_total()
}

/// Is the reported value right? Rows that are framing constants need only the record to exist.
fn reported_right(row: &str, want: &Value, record: &Value) -> bool {
    match row {
        "T-BCN-FRAME" => record["transport"] == "wifi_beacon",
        "T-NAN-FRAME" => record["transport"] == "wifi_nan",
        "T-BT4-PHY" => record["transport"] == "bt4_legacy",
        "T-BT5-PHY" => record["transport"] == "bt5_long_range",
        "T-BCN-COUNTER" | "T-NAN-COUNTER" | "T-BT4-COUNTER" | "T-BT5-COUNTER" => {
            &record["message_counter"] == want
        }
        "T-BCN-PACK" | "T-NAN-PACK" | "T-BT5-PACK" => record["hardware_serial"] == want["serial"],
        "T-NAN-CLUSTER" => &record["wifi_bssid"] == want,
        "T-BT4-ADVA" => &record["mac_address"] == want,
        _ => true,
    }
}

/// Does the record name this row as nonconforming? Today's record has no such member.
fn marked(row: &str, record: &Value) -> bool {
    record["nonconformities"]
        .as_array()
        .is_some_and(|n| n.iter().any(|x| x["row"] == row))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn colons(bytes: &[u8]) -> String {
    let parts: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    parts.join(":")
}

fn phy_name(phy: Phy) -> &'static str {
    match phy {
        Phy::Le1M => "le_1m",
        Phy::Le2M => "le_2m",
        Phy::LeCoded => "le_coded",
    }
}

/// The Message Pack as the vectors write it: header values and the first serial number.
fn pack_value(content: &Content) -> Value {
    let Content::Pack(pack) = content else {
        return Value::Null;
    };
    let serial = pack.messages().find_map(|m| match m.body {
        Body::BasicId(b) if b.id_type.raw == 1 => match b.uas_id.id {
            Id::Text(t) => Some(t.chars().collect::<String>()),
            _ => None,
        },
        _ => None,
    });
    json!({"size": pack.message_size.raw, "count": pack.count.raw, "serial": serial})
}

/// Every framing row the observation reports, in the form the vectors use.
fn framing(o: &Observation) -> BTreeMap<&'static str, Value> {
    match &o.envelope {
        Envelope::Beacon(b) => BTreeMap::from([
            (
                "T-BCN-FRAME",
                match b.frame {
                    BeaconFrame::Beacon => "beacon".into(),
                    BeaconFrame::ProbeResponse => "probe_response".into(),
                },
            ),
            (
                "T-BCN-IE",
                json!({"id": b.element_id, "length": b.element_length}),
            ),
            (
                "T-BCN-OUI",
                (hex(&b.oui) + &hex(b.vendor_type.as_slice())).into(),
            ),
            ("T-BCN-COUNTER", json!(b.message_counter)),
            ("T-BCN-PACK", pack_value(&o.content)),
            (
                "T-BCN-BSSID",
                json!({"transmitter": colons(&b.transmitter), "bssid": colons(&b.bssid)}),
            ),
            ("T-BCN-CHANNEL", json!(b.frequency_mhz)),
        ]),
        Envelope::Nan(n) => BTreeMap::from([
            (
                "T-NAN-FRAME",
                if n.frame_control[0] == 0xD0 {
                    "action".into()
                } else {
                    Value::Null
                },
            ),
            ("T-NAN-CATEGORY", hex(&n.category_action).into()),
            ("T-NAN-OUI", hex(&n.oui_type).into()),
            (
                "T-NAN-SDA",
                json!({"id": n.attribute_id, "length": n.attribute_length}),
            ),
            ("T-NAN-SERVICEID", hex(&n.service_id).into()),
            (
                "T-NAN-INSTANCE",
                (hex(n.instance_id.as_slice()) + &hex(n.requestor_id.as_slice())).into(),
            ),
            ("T-NAN-CONTROL", json!(n.service_control)),
            ("T-NAN-INFOLEN", json!(n.service_info_length)),
            ("T-NAN-COUNTER", json!(n.message_counter)),
            ("T-NAN-PACK", pack_value(&o.content)),
            ("T-NAN-CLUSTER", colons(&n.cluster_id).into()),
            ("T-NAN-SDEA", json!(n.extension.map(hex))),
            ("T-NAN-CHANNEL", json!(n.frequency_mhz)),
        ]),
        Envelope::NanSyncBeacon(s) => BTreeMap::from([(
            "T-NAN-SYNCBEACON",
            json!({"cluster": colons(&s.cluster_id)}),
        )]),
        Envelope::Bluetooth4(b) => BTreeMap::from([
            (
                "T-BT4-ADVTYPE",
                json!(b.controller.event_type.map(event_code)),
            ),
            (
                "T-BT4-TXADD",
                json!(b.controller.address_type.map(address_type)),
            ),
            ("T-BT4-ADVA", colons(&b.controller.address).into()),
            ("T-BT4-ADLEN", b.ad_length.into()),
            ("T-BT4-ADTYPE", b.ad_type.into()),
            ("T-BT4-UUID", hex(&b.service_uuid).into()),
            ("T-BT4-APPCODE", json!(b.application_code)),
            ("T-BT4-COUNTER", json!(b.message_counter)),
            (
                "T-BT4-MESSAGE",
                match &o.content {
                    Content::Pack(p) => p.message_type.raw.into(),
                    c => json!(c.messages().first().map(|m| m.message_type.raw)),
                },
            ),
            ("T-BT4-PHY", phy_name(b.controller.primary_phy).into()),
        ]),
        Envelope::Bluetooth5(b) => BTreeMap::from([
            (
                "T-BT5-ADVTYPE",
                json!(b.controller.event_type.map(event_code)),
            ),
            ("T-BT5-PHY", phy_name(b.controller.primary_phy).into()),
            (
                "T-BT5-ADVA",
                json!({"address": colons(&b.controller.address),
                       "type": b.controller.address_type.map(address_type)}),
            ),
            (
                "T-BT5-ADI",
                json!(b.controller.data_id.zip(b.controller.set_id)),
            ),
            (
                "T-BT5-ADSERVICE",
                (hex(&[b.ad_length, b.ad_type])
                    + &hex(&b.service_uuid)
                    + &hex(b.application_code.as_slice()))
                    .into(),
            ),
            ("T-BT5-COUNTER", json!(b.message_counter)),
            ("T-BT5-PACK", pack_value(&o.content)),
            ("T-BT5-LENGTH", json!(b.controller.secondary_length)),
        ]),
    }
}

fn event_code(kind: EventType) -> u16 {
    match kind {
        EventType::Extended(bits) => bits,
        EventType::Legacy(code) => code.into(),
    }
}

fn address_type(kind: AddressType) -> &'static str {
    match kind {
        AddressType::Public => "public",
        AddressType::Random => "random",
    }
}

/// What the receiver passes in beside the bytes. The vectors state it only where they were given it;
/// where they say null it is left out here, and `tests/observation.rs` shows it is carried when given.
fn controller(f: &Value) -> Controller {
    let extended = f["extended"].as_bool().expect("extended");
    Controller {
        address: address(f["addr"].as_str().expect("addr")),
        // The made-up address in the vectors is a random one; only the Bluetooth 5 rows say so.
        address_type: extended.then_some(AddressType::Random),
        extended,
        primary_phy: if f["phy"] == "le_coded" {
            Phy::LeCoded
        } else {
            Phy::Le1M
        },
        secondary_phy: None,
        event_type: None,
        data_id: None,
        set_id: None,
        secondary_length: None,
        tx_power_dbm: None,
    }
}

/// Score one frame against the complete decode.
fn score_observations(
    id: &str,
    f: &Value,
    raw: &[u8],
    observations: &[Observation],
    earlier: &BTreeSet<Vec<u8>>,
    rows: &mut BTreeMap<String, Outcome>,
    rules: &mut BTreeMap<String, Outcome>,
) {
    let wanted = f["rows"].as_object().expect("rows");
    let conforming = f["conforming"].as_bool().expect("conforming");
    let one = match observations {
        [one] => Some(one),
        _ => None,
    };
    let reported = one.map(framing).unwrap_or_default();
    let marked: BTreeSet<&str> = one
        .iter()
        .flat_map(|o| o.nonconformities.iter().map(|n| n.row))
        .collect();
    for (row, want) in wanted {
        let ok = reported.get(row.as_str()) == Some(&want["value"])
            && marked.contains(row.as_str()) != want["conforming"].as_bool().expect("conforming");
        rows.entry(row.clone()).or_default().score(
            ok,
            format!(
                "{id}: got {:?}, marked {marked:?}, want {want}",
                reported.get(row.as_str())
            ),
        );
    }
    // A mark on any row the vector does not call nonconforming is as wrong as a missing one.
    let surplus: Vec<&&str> = marked
        .iter()
        .filter(|m| wanted.get(**m).is_none_or(|w| w["conforming"] == true))
        .collect();
    assert!(surplus.is_empty(), "{id}: marked {surplus:?} without cause");
    let mut rule = |name: &str, ok: bool, why: &str| {
        rules
            .entry(name.into())
            .or_default()
            .score(ok, format!("{id}: {why}"));
    };
    rule("RX-NODROP", one.is_some(), "no single observation");
    if !conforming {
        rule("OWNER-NONSTANDARD-KEPT", one.is_some(), "not kept");
    }
    let Some(o) = one else { return };
    // The frame comes back whole, and so does every message in it, in order.
    assert_eq!(o.raw, raw, "{id}: raw frame");
    let on_air: Vec<u8> = o
        .content
        .messages()
        .iter()
        .flat_map(|m| m.raw.to_vec())
        .collect();
    let sync = matches!(o.envelope, Envelope::NanSyncBeacon(_));
    assert_eq!(on_air.is_empty(), sync, "{id}: messages");
    assert!(hex(raw).contains(&hex(&on_air)), "{id}: messages in order");
    // Earlier identities appear only as inferences, and always when there is one to name.
    if f.get("phy").is_some() {
        let names_itself = o.content.messages().iter().any(is_identity);
        let joined: BTreeSet<Vec<u8>> = o
            .inferences
            .iter()
            .map(|Inference::EarlierBasicId { message, .. }| message.to_vec())
            .collect();
        let want = if names_itself {
            BTreeSet::new()
        } else {
            earlier.clone()
        };
        rule(
            "RX-INFERENCE",
            joined == want,
            "earlier identity not kept apart",
        );
    }
}

fn is_identity(m: &cybrrd_rid_core::message::Message) -> bool {
    matches!(m.body, Body::BasicId(b) if b.uas_id.state != FieldState::Unknown)
}

#[test]
fn transports_match_preregistered_predictions() {
    let mut rows: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut rules: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut g2_rows: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut g2_rules: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut frames = 0;
    for line in source("transports.jsonl", VECTORS)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line).expect("vector JSON");
        if v.get("header").is_some() {
            continue;
        }
        let mut decoder = BleDecoder::default();
        let mut complete = BluetoothDecoder::default();
        let mut identities: BTreeSet<Vec<u8>> = BTreeSet::new();
        for (index, f) in v["frames"].as_array().expect("frames").iter().enumerate() {
            frames += 1;
            let id = format!("{}#{index}", v["id"].as_str().expect("id"));
            let data = bytes(f["hex"].as_str().expect("hex"));
            let bluetooth = f.get("phy").is_some();
            let observations = if bluetooth {
                complete.observe(&data, controller(f), Instant::now())
            } else {
                observe_wifi(&data, None)
            }
            .unwrap_or_default();
            score_observations(
                &id,
                f,
                &data,
                &observations,
                &identities,
                &mut g2_rows,
                &mut g2_rules,
            );
            for m in observations.iter().flat_map(|o| o.content.messages()) {
                if is_identity(&m) {
                    identities.insert(m.raw.to_vec());
                }
            }

            let before = counted_drops();
            let decoded = if bluetooth {
                let phy = if f["phy"] == "le_coded" {
                    BlePhy::LeCoded
                } else {
                    BlePhy::Le1M
                };
                let meta = BleMeta {
                    phy,
                    extended: f["extended"].as_bool().expect("extended"),
                };
                decoder.ingest(&data, address(f["addr"].as_str().expect("addr")), -60, meta)
            } else {
                ingest_frame(&data, -60)
            };
            let counted = counted_drops() > before;
            let record = decoded.map(|d| serde_json::to_value(d).expect("record serializes"));
            let conforming = f["conforming"].as_bool().expect("conforming");

            for (row, r) in f["rows"].as_object().expect("rows") {
                let outcome = rows.entry(row.clone()).or_default();
                if NOT_REPORTED.contains(&row.as_str()) {
                    outcome.absent += 1;
                    continue;
                }
                match &record {
                    None => outcome.score(false, format!("{id}: no record")),
                    Some(rec) if conforming => {
                        outcome.score(
                            reported_right(row, &r["value"], rec),
                            format!("{id}: wrong value, want {}", r["value"]),
                        );
                    }
                    Some(rec) => outcome.score(
                        marked(row, rec),
                        format!("{id}: accepted without marking the deviation"),
                    ),
                }
            }

            rules
                .entry("RX-NODROP".into())
                .or_default()
                .score(record.is_some() || counted, format!("{id}: silent drop"));
            if !conforming {
                rules
                    .entry("OWNER-NONSTANDARD-KEPT".into())
                    .or_default()
                    .score(record.is_some(), format!("{id}: not kept"));
            }
            // A Bluetooth 4 message other than a Basic ID cannot itself carry a serial.
            if let (Some(rec), Some(kind)) = (&record, f["rows"]["T-BT4-MESSAGE"]["value"].as_u64())
            {
                if kind != 0 && rec.get("hardware_serial").is_some() {
                    rules.entry("RX-INFERENCE".into()).or_default().score(
                        rec.get("inferences").is_some(),
                        format!("{id}: joined serial reported as received"),
                    );
                }
            }
        }
    }

    let predictions: Value =
        serde_json::from_str(&source("predictions-transport.json", PREDICTIONS))
            .expect("predictions JSON");
    let mut mismatches = Vec::new();
    println!(
        "transports: {frames} frames, {} rows, {} rules",
        rows.len(),
        rules.len()
    );
    for (section, outcomes) in [
        ("g2_rows", &g2_rows),
        ("g2_rules", &g2_rules),
        ("rows", &rows),
        ("rules", &rules),
    ] {
        println!("{section}");
        let wants = predictions[section]
            .as_object()
            .expect("predictions section");
        for (name, t) in outcomes {
            let (actual, want) = (
                t.verdict(),
                wants.get(name).and_then(Value::as_str).unwrap_or("(none)"),
            );
            println!(
                "{name:20} {:>3} {:>3} {:>3}  {actual:8} {want:8}",
                t.pass, t.fail, t.absent
            );
            for f in &t.failures {
                println!("    {f}");
            }
            if actual != want {
                mismatches.push(format!(
                    "{section} {name}: actual {actual}, predicted {want}"
                ));
            }
        }
        for name in wants.keys().filter(|n| !outcomes.contains_key(*n)) {
            mismatches.push(format!(
                "{section} {name}: predicted but no vector covers it"
            ));
        }
    }
    assert!(
        mismatches.is_empty(),
        "outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! G2 conformance harness for the record as a whole: receiver evidence, version stamp, operator position.
//!
//! Every record the decoder returns for the transport vectors must carry the G2 members each rule needs.
//! `rules` scores the older record only. The engine wraps it in an envelope that names the node; the
//! envelope is scored with the engine, not here. `g2_rules` scores the G2 record, `record::Recorder`,
//! which must carry the evidence it was given, exactly. The outcome must equal
//! `tests/conformance/predictions-record.json`, committed before this test existed.

mod support;

use cybrrd_rid_protocol::ble::{BleDecoder, BleMeta, BlePhy};
use cybrrd_rid_protocol::router::ingest_frame;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use support::{bytes, vectors};

const TRANSPORTS: &str = include_str!("conformance/vectors/transports.jsonl");
const MESSAGES: &str =
    include_str!("../../cybrrd-rid-core/tests/conformance/vectors/messages.jsonl");
const PREDICTIONS: &str = include_str!("conformance/predictions-record.json");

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

/// Rule -> the members of the G2 record that must all be present.
const MEMBERS: &[(&str, &[&str])] = &[
    (
        "RX-TIME",
        &[
            "/reception/received_at_utc",
            "/reception/monotonic_ns",
            "/reception/clock_trust",
            "/reception/clock_source",
        ],
    ),
    ("RX-RAW", &["/reception/raw_frame_hex"]),
    ("RX-POSITION", &["/reception/receiver_position"]),
    ("RX-RADIO", &["/reception/transport", "/reception/rssi_dbm"]),
    (
        "RX-IDENTITY",
        &["/identity/observation_id", "/identity/capture_sequence"],
    ),
    ("RX-NODE", &["/node/node_id", "/node/software_version"]),
    (
        "OWNER-VERSION-STAMP",
        &["/ecologee_protocol", "/ecologee_protocol_version"],
    ),
    ("TGN-4.4-VERSION", &["/ecologee_protocol_version"]),
];

fn address(text: &str) -> [u8; 6] {
    let parts: Vec<u8> = text
        .split(':')
        .map(|p| u8::from_str_radix(p, 16).expect("address"))
        .collect();
    parts.try_into().expect("six bytes")
}

#[test]
fn records_match_preregistered_predictions() {
    // System messages with a known operator position, by their bytes on the air.
    let systems: Vec<(String, f64, f64)> = vectors(&source("messages.jsonl", MESSAGES))
        .iter()
        .filter_map(|m| {
            let f = &m["fields"];
            Some((
                m["hex"].as_str()?.to_owned(),
                f["F-SYS-OPLAT"]["value"].as_f64()?,
                f["F-SYS-OPLON"]["value"].as_f64()?,
            ))
        })
        .collect();
    assert!(!systems.is_empty(), "no System vector with a position");

    let mut outcomes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut score = |rule, ok| {
        let t = outcomes.entry(rule).or_default();
        if ok {
            t.0 += 1;
        } else {
            t.1 += 1;
        }
    };
    let mut records = 0;
    for v in vectors(&source("transports.jsonl", TRANSPORTS)) {
        let mut decoder = BleDecoder::default();
        for f in v["frames"].as_array().expect("frames") {
            let hex = f["hex"].as_str().expect("hex");
            let decoded = if f.get("phy").is_some() {
                let phy = if f["phy"] == "le_coded" {
                    BlePhy::LeCoded
                } else {
                    BlePhy::Le1M
                };
                let meta = BleMeta {
                    phy,
                    extended: f["extended"].as_bool().expect("extended"),
                };
                decoder.ingest(
                    &bytes(hex),
                    address(f["addr"].as_str().expect("addr")),
                    -60,
                    meta,
                )
            } else {
                ingest_frame(&bytes(hex), -60)
            };
            let Some(record) = decoded.map(|d| serde_json::to_value(d).expect("record serializes"))
            else {
                continue;
            };
            records += 1;
            for (rule, members) in MEMBERS {
                score(
                    *rule,
                    members
                        .iter()
                        .all(|m| record.pointer(m).is_some_and(|x| !x.is_null())),
                );
            }
            if let Some((_, lat, lon)) = systems.iter().find(|(h, _, _)| hex.contains(h.as_str())) {
                let near = |member: &str, want: f64| {
                    record["operator_pos"][member]
                        .as_f64()
                        .is_some_and(|got| (got - want).abs() < 1e-7)
                };
                score(
                    "OWNER-OPERATOR-POSITION",
                    near("lat", *lat) && near("lon", *lon),
                );
            }
        }
    }
    assert!(records > 0, "the decoder returned no record at all");

    let predictions: Value = serde_json::from_str(&source("predictions-record.json", PREDICTIONS))
        .expect("predictions JSON");
    let wants = predictions["rules"].as_object().expect("rules");
    let mut mismatches = Vec::new();
    println!("record rules over {records} records");
    for (rule, want) in wants {
        let (pass, fail) = outcomes.get(rule.as_str()).copied().unwrap_or_default();
        let actual = match (pass, fail) {
            (0, 0) => "untested",
            (_, 0) => "pass",
            (0, _) => "fail",
            _ => "partial",
        };
        println!("{rule:22} {pass:>3} {fail:>3}  {actual:8} {want}");
        if want != actual {
            mismatches.push(format!("{rule}: actual {actual}, predicted {want}"));
        }
    }
    for rule in outcomes.keys().filter(|r| !wants.contains_key(**r)) {
        mismatches.push(format!("{rule}: scored but not predicted"));
    }
    assert!(
        mismatches.is_empty(),
        "outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

/// Six address bytes as the record writes them.
fn plain(address: &str) -> String {
    address.replace(':', "").to_lowercase()
}

#[test]
fn g2_records_match_preregistered_predictions() {
    let systems: Vec<(String, Value, Value)> = vectors(&source("messages.jsonl", MESSAGES))
        .iter()
        .filter_map(|m| {
            let f = &m["fields"];
            f["F-SYS-OPLAT"]["value"].as_f64()?;
            f["F-SYS-OPLON"]["value"].as_f64()?;
            Some((
                m["hex"].as_str()?.to_owned(),
                f["F-SYS-OPLAT"]["value"].clone(),
                f["F-SYS-OPLON"]["value"].clone(),
            ))
        })
        .collect();

    let mut outcomes: BTreeMap<&str, (usize, usize)> = BTreeMap::new();
    let mut score = |rule, ok| {
        let t = outcomes.entry(rule).or_default();
        if ok {
            t.0 += 1;
        } else {
            t.1 += 1;
        }
    };
    let mut no_record = Vec::new();
    let mut ids = BTreeSet::new();
    let (mut records, mut frames) = (0, 0);
    for v in vectors(&source("transports.jsonl", TRANSPORTS)) {
        let mut recorder = support::recorder();
        // Observation ID -> the Basic ID messages it holds, for this sender.
        let mut named: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut sequence = 0;
        for (n, f) in (0..).zip(v["frames"].as_array().expect("frames")) {
            frames += 1;
            let id = v["id"].as_str().expect("id");
            let hex = f["hex"].as_str().expect("hex");
            let kept = support::record(&mut recorder, f, n);
            let dropped = recorder.take_drops(0, 1);
            score("RX-NODROP", kept.is_empty() == dropped.is_some());
            if let Some(report) = dropped {
                let reason = report["counts"][0]["reason"].as_str().expect("reason");
                no_record.push(format!("{id}#{n}: {reason}"));
            }
            let given = support::reception(n);
            let bluetooth = f.get("phy").is_some();
            for r in &kept {
                records += 1;
                let (reception, identity) = (&r["reception"], &r["identity"]);
                let ms = 250 + 100 * n;
                score(
                    "RX-TIME",
                    reception["received_at_utc"]
                        == format!(
                            "2026-12-21T12:{:02}:{:02}.{:03}000Z",
                            ms / 60_000,
                            ms / 1000 % 60,
                            ms % 1000
                        )
                        && reception["monotonic_ns"] == given.monotonic_ns
                        && reception["clock_trust"] == "trusted"
                        && reception["clock_source"] == given.clock_source,
                );
                let messages: Vec<&Value> = r["pack"]["messages"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .chain(r.get("message"))
                    .collect();
                score(
                    "RX-RAW",
                    // Only a synchronisation beacon has no message to keep.
                    reception["raw_frame_hex"] == hex
                        && messages.is_empty() == r.get("nan_sync").is_some()
                        && messages
                            .iter()
                            .all(|m| hex.contains(m["raw_hex"].as_str().expect("raw"))),
                );
                let radio = if bluetooth {
                    let (slot, transport, phy) = if f["extended"] == true {
                        ("bt5", "bt5_long_range", "primary_phy")
                    } else {
                        ("bt4", "bt4_legacy", "phy")
                    };
                    reception["transport"] == transport
                        && reception.get("channel").is_none()
                        && r[slot]["address_hex"] == plain(f["addr"].as_str().expect("addr"))
                        && r[slot]["address_type"] == "random"
                        && r[slot][phy] == f["phy"]
                } else {
                    let (slot, transport) = if hex.starts_with("d0") {
                        ("nan", "wifi_nan")
                    } else if v["transport"] == "nan" {
                        ("nan_sync", "wifi_nan")
                    } else {
                        ("beacon", "wifi_beacon")
                    };
                    reception["transport"] == transport
                        && reception["channel"] == 6
                        && reception["channel_source"] == "radiotap"
                        && r[slot]["transmitter_address_hex"] == hex[20..32]
                };
                score("RX-RADIO", radio && reception["rssi_dbm"] == -60);
                let observation = identity["observation_id"].as_str().expect("id").to_owned();
                score(
                    "RX-IDENTITY",
                    identity["capture_sequence"] == sequence
                        && observation.len() == 36
                        && ids.insert(format!("{id}/{observation}")),
                );
                score(
                    "RX-NODE",
                    r["node"]["node_id"] == support::NODE
                        && r["node"]["software_version"] == support::VERSION,
                );
                score(
                    "RX-POSITION",
                    reception["receiver_position"]
                        == json!({
                            "source": "configured", "latitude": 40.5, "longitude": -95.25,
                            "altitude_m": 320.1,
                        }),
                );
                score(
                    "OWNER-VERSION-STAMP",
                    r["ecologee_protocol"] == "RemoteID_F3411_22a"
                        && r["ecologee_protocol_version"] == "0.5.0",
                );
                score(
                    "TGN-4.4-VERSION",
                    r["generation"] == "G2" && r["ecologee_protocol_version"] == "0.5.0",
                );
                for (_, lat, lon) in systems.iter().filter(|(h, _, _)| hex.contains(h.as_str())) {
                    let near = |got: &Value, want: &Value| {
                        got["value"]
                            .as_f64()
                            .is_some_and(|g| (g - want.as_f64().expect("degrees")).abs() < 1e-9)
                    };
                    score(
                        "OWNER-OPERATOR-POSITION",
                        messages.iter().any(|m| {
                            near(&m["operator_latitude"], lat)
                                && near(&m["operator_longitude"], lon)
                        }),
                    );
                }
                // One made-up sender per vector: a Bluetooth frame that names nobody rests on
                // every earlier one that did, and says which.
                let names: Vec<String> = messages
                    .iter()
                    .filter(|m| m["kind"] == "basic_id" && m["uas_id"]["state"] != "unknown")
                    .map(|m| m["raw_hex"].as_str().expect("raw").to_owned())
                    .collect();
                let inferred: Vec<&Value> = r["inferences"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|i| i["kind"] == "earlier_basic_id")
                    .collect();
                let expected = bluetooth && names.is_empty() && !named.is_empty();
                score(
                    "RX-INFERENCE",
                    inferred.is_empty() != expected
                        && inferred.iter().all(|i| {
                            let basis = i["basis"].as_str().expect("basis");
                            i["related_observation_ids"][0]
                                .as_str()
                                .and_then(|o| named.get(o))
                                .is_some_and(|m| m.iter().any(|raw| basis.contains(raw.as_str())))
                        }),
                );
                if !names.is_empty() {
                    named.insert(observation, names);
                }
            }
            sequence += u64::from(!kept.is_empty());
        }
    }
    assert!(records > 0, "the recorder returned no record at all");

    let predictions: Value = serde_json::from_str(&source("predictions-record.json", PREDICTIONS))
        .expect("predictions JSON");
    let wants = predictions["g2_rules"].as_object().expect("g2_rules");
    let mut mismatches = Vec::new();
    println!("G2 record rules over {records} records from {frames} frames");
    for (rule, want) in wants {
        let (pass, fail) = outcomes.get(rule.as_str()).copied().unwrap_or_default();
        let actual = match (pass, fail) {
            (0, 0) => "untested",
            (_, 0) => "pass",
            (0, _) => "fail",
            _ => "partial",
        };
        println!("{rule:24} {pass:>4} {fail:>3}  {actual:8} {want}");
        if want != actual {
            mismatches.push(format!("{rule}: actual {actual}, predicted {want}"));
        }
    }
    for rule in outcomes.keys().filter(|r| !wants.contains_key(**r)) {
        mismatches.push(format!("{rule}: scored but not predicted"));
    }
    if predictions["g2_no_record"] != Value::from(no_record.clone()) {
        mismatches.push(format!("frames without a record: {no_record:?}"));
    }
    assert!(
        mismatches.is_empty(),
        "outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

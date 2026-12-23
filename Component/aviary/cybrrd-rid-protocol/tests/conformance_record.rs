// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! G2 conformance harness for the record as a whole: receiver evidence, version stamp, operator position.
//!
//! Every record the decoder returns for the transport vectors must carry the G2 members each rule needs.
//! This scores the decoder's record only. The engine wraps it in an envelope that names the node; the
//! envelope is scored with the engine, not here. The outcome must equal
//! `tests/conformance/predictions-record.json`, committed before this test existed.

use cybrrd_rid_protocol::ble::{BleDecoder, BleMeta, BlePhy};
use cybrrd_rid_protocol::router::ingest_frame;
use serde_json::Value;
use std::collections::BTreeMap;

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

fn vectors(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("vector JSON"))
        .filter(|v| v.get("header").is_none())
        .collect()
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

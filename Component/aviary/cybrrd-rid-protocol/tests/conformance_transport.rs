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
//! The outcome must equal `tests/conformance/predictions.json`, committed before this test existed.
//! Everything is in one test because the Bluetooth reject counters are global to the process.

use cybrrd_rid_protocol::ble::{self, BleDecoder, BleMeta, BlePhy};
use cybrrd_rid_protocol::router::ingest_frame;
use serde_json::Value;
use std::collections::BTreeMap;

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

#[test]
fn transports_match_preregistered_predictions() {
    let mut rows: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut rules: BTreeMap<String, Outcome> = BTreeMap::new();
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
        for (index, f) in v["frames"].as_array().expect("frames").iter().enumerate() {
            frames += 1;
            let id = format!("{}#{index}", v["id"].as_str().expect("id"));
            let data = bytes(f["hex"].as_str().expect("hex"));
            let bluetooth = f.get("phy").is_some();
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
    for (section, outcomes) in [("rows", &rows), ("rules", &rules)] {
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
                mismatches.push(format!("{name}: actual {actual}, predicted {want}"));
            }
        }
        for name in wants.keys().filter(|n| !outcomes.contains_key(*n)) {
            mismatches.push(format!("{name}: predicted but no vector covers it"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

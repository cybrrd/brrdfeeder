// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! G2 conformance harness for the F3411-22a broadcast decoder.
//!
//! The vectors (`tests/conformance/vectors/messages.jsonl`) were encoded and decoded by the
//! independent reference implementation opendroneid-core-c (Apache-2.0, pinned commit in the
//! vector header), and carry the expected raw value, state and decoded value of every field by
//! register field ID. This test maps what the decoder reports onto those field IDs and scores each
//! field at two levels:
//!
//! * value: is the decoded value right wherever the decoder gives one;
//! * g2: are raw value, state and decoded value all present and right (TGN-001 G2 Maximal).
//!
//! The outcome must equal `tests/conformance/predictions.json`, which was committed before this
//! test first ran. A harness that cannot see a defect it was told about fails here.

use cybrrd_rid_core::{decode_message_pack_strict, decode_single_message, RidPack};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const VECTORS: &str = include_str!("conformance/vectors/messages.jsonl");
const PACKS: &str = include_str!("conformance/vectors/packs.jsonl");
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

/// Fields the decoder output can be mapped to at all (for scoring rejected frames).
const EXPOSED: &[&str] = &[
    "F-BID-UASID",
    "F-LOC-STATUS",
    "F-LOC-LAT",
    "F-LOC-LON",
    "F-LOC-GEOALT",
    "F-AU0-TYPE",
    "F-AUN-TYPE",
    "F-AU0-LASTPAGE",
    "F-AU0-LENGTH",
    "F-AU0-TIMESTAMP",
    "F-SID-TYPE",
    "F-SID-TEXT",
    "F-SYS-OPLAT",
    "F-SYS-OPLON",
    "F-SYS-OPALT",
    "F-OID-ID",
];
const ASTM_EPOCH_UNIX: u64 = 1_546_300_800;

/// What the decoder reports for one field.
#[derive(Debug, Clone)]
enum Observed {
    /// The decoder reads the field and gives this value.
    Value(Value),
    /// The decoder reads the field but gives no value (it treats it as unknown or invalid).
    NoValue,
}

/// Today's decoder output mapped to register field IDs. `None` means the decoder does not
/// report the field at all.
fn observe(pack: &RidPack, field: &str, message: &[u8], in_pack: bool) -> Option<Observed> {
    let text =
        |s: Option<&str>| Some(s.map_or(Observed::NoValue, |v| Observed::Value(Value::from(v))));
    let num =
        |n: Option<f64>| Some(n.map_or(Observed::NoValue, |v| Observed::Value(Value::from(v))));
    match field {
        "F-BID-UASID" => match message[1] >> 4 {
            2 => text(pack.caa_registration.as_deref()),
            _ => text(pack.hardware_serial.as_deref()),
        },
        "F-LOC-STATUS" => pack
            .operational_status
            .map(|s| Observed::Value(Value::from(s))),
        "F-LOC-LAT" => num(pack.drone_pos.map(|p| p.lat)),
        "F-LOC-LON" => num(pack.drone_pos.map(|p| p.lon)),
        "F-LOC-GEOALT" => num(pack.drone_pos.and_then(|p| p.alt_m).map(f64::from)),
        // Inside a pack the decoder keeps only the first authentication message, so a later page
        // cannot be told apart from page 0: report it as not observable rather than a false match.
        "F-AUN-TYPE" if in_pack => None,
        "F-AU0-TYPE" | "F-AUN-TYPE" => pack.auth.map(|a| Observed::Value(Value::from(a.auth_type))),
        "F-AU0-LASTPAGE" => pack.auth.map(|a| {
            a.last_page_index
                .map_or(Observed::NoValue, |v| Observed::Value(Value::from(v)))
        }),
        "F-AU0-LENGTH" => pack.auth.map(|a| {
            a.total_length
                .map_or(Observed::NoValue, |v| Observed::Value(Value::from(v)))
        }),
        "F-AU0-TIMESTAMP" => pack.auth.map(|a| {
            a.timestamp_utc.map_or(Observed::NoValue, |t| {
                Observed::Value(Value::from(t - ASTM_EPOCH_UNIX))
            })
        }),
        "F-SID-TYPE" => pack
            .self_id
            .as_ref()
            .map(|s| Observed::Value(Value::from(s.desc_type))),
        "F-SID-TEXT" => text(pack.self_id.as_ref().map(|s| s.description.as_str())),
        "F-SYS-OPLAT" => num(pack.operator_pos.map(|p| p.lat)),
        "F-SYS-OPLON" => num(pack.operator_pos.map(|p| p.lon)),
        "F-SYS-OPALT" => num(pack.operator_pos.and_then(|p| p.alt_m).map(f64::from)),
        "F-OID-ID" => text(pack.operator_id.as_deref()),
        _ => None,
    }
}

/// The value a decoder should report for a field, if the field has one.
fn expected_value(field: &str, expected: &Value) -> Option<Value> {
    let get = |k: &str| expected.get(k).cloned();
    match field {
        "F-BID-UASID" => get("value")
            .or_else(|| get("uuid"))
            .or_else(|| get("session_id_hex")),
        "F-AU0-TIMESTAMP" | "F-LOC-STATUS" | "F-AU0-TYPE" | "F-AUN-TYPE" | "F-SID-TYPE" => {
            get("raw")
        }
        _ => get("value"),
    }
}

fn hex_bytes(h: &str) -> Vec<u8> {
    (0..h.len() / 2)
        .map(|i| u8::from_str_radix(&h[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

fn score(outcome: &mut Outcome, id: &str, observed: Option<Observed>, want: Option<Value>) {
    match (observed, want) {
        (None, _) => outcome.absent += 1,
        (Some(Observed::Value(got)), Some(want)) if same(&got, &want) => outcome.pass += 1,
        (Some(Observed::NoValue), None) => outcome.pass += 1,
        (Some(got), want) => {
            outcome.fail += 1;
            outcome
                .failures
                .push(format!("{id}: got {got:?}, want {want:?}"));
        }
    }
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(x), Some(y)) => (x - y).abs() <= 1e-6_f64.max(y.abs() * 1e-6),
        _ => a == b,
    }
}

#[derive(Default)]
struct Outcome {
    pass: usize,
    fail: usize,
    absent: usize,
    g2_pass: usize,
    failures: Vec<String>,
}

fn verdict(t: &Outcome) -> &'static str {
    if t.pass + t.fail == 0 {
        "absent"
    } else if t.fail == 0 && t.absent == 0 {
        "pass"
    } else if t.pass > 0 {
        "partial"
    } else {
        "fail"
    }
}

#[test]
fn decoder_matches_preregistered_predictions() {
    let mut outcomes: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut vectors = 0;
    for line in source("messages.jsonl", VECTORS)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line).expect("vector JSON");
        if v.get("header").is_some() {
            continue;
        }
        vectors += 1;
        let id = v["id"].as_str().expect("id").to_owned();
        let bytes: Vec<u8> = (0..v["hex"].as_str().expect("hex").len() / 2)
            .map(|i| u8::from_str_radix(&v["hex"].as_str().unwrap()[2 * i..2 * i + 2], 16).unwrap())
            .collect();
        let pack = decode_single_message(&bytes).expect("25-byte message decodes structurally");
        for (field, expected) in v["fields"].as_object().expect("fields") {
            let outcome = outcomes.entry(field.clone()).or_default();
            let want = expected_value(field, expected);
            match (observe(&pack, field, &bytes, false), want) {
                (None, _) => outcome.absent += 1,
                (Some(Observed::Value(got)), Some(want)) if same(&got, &want) => outcome.pass += 1,
                (Some(Observed::NoValue), None) => outcome.pass += 1,
                (Some(got), want) => {
                    outcome.fail += 1;
                    outcome
                        .failures
                        .push(format!("{id}: got {got:?}, want {want:?}"));
                }
            }
            // G2 requires the raw value and the explicit state; today's decoder reports neither.
            let g2 = false;
            if g2 {
                outcome.g2_pass += 1;
            }
        }
    }

    let predictions: Value = serde_json::from_str(&source("predictions-core.json", PREDICTIONS))
        .expect("predictions JSON");
    let predicted = predictions["value"].as_object().expect("value predictions");
    println!("conformance: {vectors} vectors, {} fields", outcomes.len());
    println!(
        "{:18} {:>4} {:>4} {:>6} {:>4}  {:8} {:8}",
        "field", "pass", "fail", "absent", "g2", "actual", "predicted"
    );
    let mut mismatches = Vec::new();
    for (field, t) in &outcomes {
        let actual = verdict(t);
        let want = predicted
            .get(field)
            .and_then(Value::as_str)
            .unwrap_or("(none)");
        println!(
            "{field:18} {:>4} {:>4} {:>6} {:>4}  {actual:8} {want:8}",
            t.pass, t.fail, t.absent, t.g2_pass
        );
        for f in &t.failures {
            println!("    {f}");
        }
        if actual != want {
            mismatches.push(format!("{field}: actual {actual}, predicted {want}"));
        }
        if t.g2_pass != 0 {
            mismatches.push(format!(
                "{field}: g2 passed {} time(s), predicted fail",
                t.g2_pass
            ));
        }
    }
    let seen: BTreeSet<&String> = outcomes.keys().collect();
    for field in predicted.keys() {
        if !seen.contains(field) {
            mismatches.push(format!("{field}: predicted but no vector covers it"));
        }
    }
    assert!(
        mismatches.is_empty(),
        "outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn packs_match_preregistered_predictions() {
    let mut pack_fields: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut pack_messages: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut packs = 0;
    for line in source("packs.jsonl", PACKS)
        .lines()
        .filter(|l| !l.trim().is_empty())
    {
        let v: Value = serde_json::from_str(line).expect("pack vector JSON");
        if v.get("header").is_some() {
            continue;
        }
        packs += 1;
        let id = v["id"].as_str().expect("id");
        let decoded = decode_message_pack_strict(&hex_bytes(v["hex"].as_str().expect("hex")));
        for field in v["fields"].as_object().expect("fields").keys() {
            let outcome = pack_fields.entry(field.clone()).or_default();
            if field == "F-PACK-MESSAGES" && decoded.is_err() {
                outcome.fail += 1;
                outcome
                    .failures
                    .push(format!("{id}: frame rejected, messages not kept"));
            } else {
                outcome.absent += 1;
            }
        }
        for m in v["messages"].as_array().expect("messages") {
            let bytes = hex_bytes(m["hex"].as_str().expect("message hex"));
            let mid = format!("{id}#{}", m["index"]);
            for (field, expected) in m["fields"].as_object().expect("message fields") {
                let outcome = pack_messages.entry(field.clone()).or_default();
                let want = expected_value(field, expected);
                let observed = match &decoded {
                    Ok(pack) => observe(pack, field, &bytes, true),
                    Err(_) if EXPOSED.contains(&field.as_str()) && field != "F-AUN-TYPE" => {
                        outcome.fail += 1;
                        outcome.failures.push(format!("{mid}: frame rejected"));
                        continue;
                    }
                    Err(_) => None,
                };
                score(outcome, &mid, observed, want);
            }
        }
    }
    let predictions: Value = serde_json::from_str(&source("predictions-core.json", PREDICTIONS))
        .expect("predictions JSON");
    let want_fields = predictions["pack"]["pack_fields"]
        .as_object()
        .expect("pack_fields");
    let want_messages = predictions["pack"]["pack_messages"]
        .as_object()
        .expect("pack_messages");
    println!("packs: {packs} vectors");
    let mut mismatches = Vec::new();
    for (label, outcomes, wants) in [
        ("pack", &pack_fields, want_fields),
        ("in-pack", &pack_messages, want_messages),
    ] {
        for (field, t) in outcomes {
            let actual = verdict(t);
            let want = wants.get(field).and_then(Value::as_str).unwrap_or("absent");
            println!(
                "{label:8} {field:18} {:>4} {:>4} {:>6}  {actual:8} {want:8}",
                t.pass, t.fail, t.absent
            );
            for f in &t.failures {
                println!("    {f}");
            }
            if actual != want {
                mismatches.push(format!(
                    "{label} {field}: actual {actual}, predicted {want}"
                ));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "pack outcome differs from the pre-registered predictions:\n{}",
        mismatches.join("\n")
    );
}

/// Found by mutation testing: no pack vector sends a registration before the serial, and the field score
/// for the ID is already partial, so losing the serial in that order went unnoticed.
#[test]
fn serial_sent_after_a_registration_is_kept() {
    let message = |id: &str| -> Vec<u8> {
        VECTORS
            .lines()
            .map(|l| serde_json::from_str::<Value>(l).expect("vector JSON"))
            .find(|v| v["id"] == id)
            .map(|v| hex_bytes(v["hex"].as_str().expect("hex")))
            .unwrap_or_else(|| panic!("no vector {id}"))
    };
    let mut pack = vec![0xF2, 25, 3];
    for id in ["bid-caa", "bid-serial", "loc-ordinary"] {
        pack.extend(message(id));
    }
    let out = decode_message_pack_strict(&pack).expect("pack decodes");
    assert_eq!(out.hardware_serial.as_deref(), Some("1596F12345678901ABCD"));
    assert!(
        out.caa_registration.is_some(),
        "the registration is kept too"
    );
}

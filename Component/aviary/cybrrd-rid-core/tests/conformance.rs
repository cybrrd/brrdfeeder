// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! G2 conformance harness for the F3411-22a broadcast decoder.
//!
//! The vectors (`tests/conformance/vectors/messages.jsonl`) were encoded and decoded by the
//! independent reference implementation opendroneid-core-c (Apache-2.0, pinned commit in the
//! vector header), and carry the expected raw value, state and decoded value of every field by
//! register field ID. This test maps what the decoder reports onto those field IDs and scores each
//! field three times (Message Packs twice, at g2 and flat):
//!
//! * value: is the decoded value from `decode_message` right wherever it gives one;
//! * g2: are raw value, state and decoded value all present and right (TGN-001 G2 Maximal);
//! * flat: the value level again, for the older merged output (`decode_single_message`).
//!
//! The outcome must equal `tests/conformance/predictions.json`. Its first version was committed before
//! this test first ran, and a prediction changes only together with the decoder. A harness that cannot
//! see a defect it was told about fails here.

use cybrrd_rid_core::message::{
    decode_message, Body, Code, FieldState, HourTimestamp, Id, Number, Text, Timestamp,
};
use cybrrd_rid_core::pack::decode_pack;
use cybrrd_rid_core::{decode_message_pack_strict, decode_single_message, RidPack};
use serde_json::{json, Value};
use std::collections::BTreeMap;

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

/// The merged decoder output mapped to register field IDs. `None` means the decoder does not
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

fn coded<R: Copy + Into<u64>>(c: Code<R>) -> Value {
    json!({"raw": c.raw.into(), "state": c.state.name()})
}

/// A code that is its own value, such as a count.
fn counted<R: Copy + Into<u64>>(c: Code<R>) -> Value {
    json!({"raw": c.raw.into(), "state": c.state.name(), "value": c.raw.into()})
}

fn scaled<R: Copy + Into<i64>>(n: Number<R>) -> Value {
    let mut out = json!({"raw": n.raw.into(), "state": n.state.name()});
    if let Some(value) = n.value {
        out["value"] = value.into();
    }
    out
}

fn instant(t: Timestamp) -> Value {
    json!({"raw": t.raw, "state": t.state.name(), "unix_seconds": t.unix_seconds})
}

fn tenths(t: HourTimestamp) -> Value {
    let mut out = json!({"raw": t.raw, "state": t.state.name()});
    if let Some(tenths) = t.tenths_since_hour {
        out["tenths_since_hour"] = tenths.into();
    }
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn opaque(bytes: &[u8]) -> Value {
    json!({"raw_hex": hex(bytes), "state": FieldState::Value.name()})
}

fn text_field(t: &Text) -> Value {
    let mut out = json!({"raw_hex": hex(t.raw), "state": t.state.name()});
    if t.value.is_some() {
        out["value"] = t.chars().collect::<String>().into();
    }
    if t.data_after_null {
        out["data_after_null"] = true.into();
    }
    if t.non_ascii {
        out["non_ascii"] = true.into();
    }
    out
}

/// Everything `decode_message` reports, by register field ID, in the form the vectors use.
fn complete(message: &[u8]) -> BTreeMap<&'static str, Value> {
    let bytes = message.try_into().expect("25 bytes");
    let m = decode_message(bytes);
    assert_eq!(m.raw, bytes, "the raw message is kept");
    let mut out = BTreeMap::from([
        ("F-HDR-TYPE", coded(m.message_type)),
        ("F-HDR-VERSION", counted(m.protocol_version)),
    ]);
    match m.body {
        Body::BasicId(b) => {
            let mut id = match b.uas_id.id {
                Id::Text(t) => text_field(&t),
                _ => json!({"raw_hex": hex(b.uas_id.raw), "state": b.uas_id.state.name()}),
            };
            assert_eq!(id["raw_hex"], hex(b.uas_id.raw));
            assert_eq!(id["state"], b.uas_id.state.name());
            match b.uas_id.id {
                Id::Uuid(u) => id["uuid"] = u.to_string().into(),
                Id::Session { kind, id: session } => {
                    id["session_id_type"] = kind.into();
                    id["session_id_hex"] = hex(session).into();
                }
                Id::Text(_) | Id::None | Id::Undefined => {}
            }
            out.extend([
                ("F-BID-IDTYPE", coded(b.id_type)),
                ("F-BID-UATYPE", coded(b.ua_type)),
                ("F-BID-UASID", id),
                ("F-BID-RESERVED", coded(b.reserved)),
            ]);
        }
        Body::Location(l) => out.extend([
            ("F-LOC-STATUS", counted(l.operational_status)),
            ("F-LOC-FLAG-RESERVED", coded(l.flag_reserved)),
            ("F-LOC-HEIGHTTYPE", coded(l.height_type)),
            ("F-LOC-EWSEGMENT", coded(l.ew_segment)),
            ("F-LOC-SPEEDMULT", coded(l.speed_multiplier)),
            ("F-LOC-DIRECTION", scaled(l.direction)),
            ("F-LOC-SPEED", scaled(l.speed)),
            ("F-LOC-VSPEED", scaled(l.vertical_speed)),
            ("F-LOC-LAT", scaled(l.latitude)),
            ("F-LOC-LON", scaled(l.longitude)),
            ("F-LOC-PRESSALT", scaled(l.pressure_altitude)),
            ("F-LOC-GEOALT", scaled(l.geodetic_altitude)),
            ("F-LOC-HEIGHT", scaled(l.height)),
            ("F-LOC-VACC", coded(l.vertical_accuracy)),
            ("F-LOC-HACC", coded(l.horizontal_accuracy)),
            ("F-LOC-BACC", coded(l.baro_altitude_accuracy)),
            ("F-LOC-SACC", coded(l.speed_accuracy)),
            ("F-LOC-TIMESTAMP", tenths(l.timestamp)),
            ("F-LOC-TSRESERVED", coded(l.timestamp_reserved)),
            ("F-LOC-TSACC", scaled(l.timestamp_accuracy)),
            ("F-LOC-RESERVED", coded(l.reserved)),
        ]),
        Body::AuthenticationPage0(a) => out.extend([
            ("F-AU0-TYPE", coded(a.auth_type)),
            ("F-AU0-PAGE", counted(a.page)),
            ("F-AU0-RESERVED", coded(a.reserved)),
            ("F-AU0-LASTPAGE", counted(a.last_page_index)),
            ("F-AU0-LENGTH", counted(a.length)),
            ("F-AU0-TIMESTAMP", instant(a.timestamp)),
            ("F-AU0-DATA", opaque(a.data)),
        ]),
        Body::AuthenticationPage(a) => out.extend([
            ("F-AUN-TYPE", coded(a.auth_type)),
            ("F-AUN-PAGE", counted(a.page)),
            ("F-AUN-DATA", opaque(a.data)),
        ]),
        Body::SelfId(s) => out.extend([
            ("F-SID-TYPE", coded(s.description_type)),
            ("F-SID-TEXT", text_field(&s.description)),
        ]),
        Body::OperatorId(o) => out.extend([
            ("F-OID-TYPE", coded(o.id_type)),
            ("F-OID-ID", text_field(&o.id)),
            ("F-OID-RESERVED", coded(o.reserved)),
        ]),
        Body::System(s) => {
            let mut class =
                json!({"raw": s.ua_classification.raw, "state": s.ua_classification.state.name()});
            if let Some(eu) = s.ua_classification.eu {
                class["category"] = eu.category.raw.into();
                class["class_code"] = eu.class.raw.into();
            }
            out.extend([
                ("F-SYS-RESERVED", coded(s.flags_reserved)),
                ("F-SYS-CLASSTYPE", coded(s.classification_type)),
                ("F-SYS-OPLOCTYPE", coded(s.operator_location_type)),
                ("F-SYS-OPLAT", scaled(s.operator_latitude)),
                ("F-SYS-OPLON", scaled(s.operator_longitude)),
                ("F-SYS-AREACOUNT", counted(s.area_count)),
                ("F-SYS-AREARADIUS", scaled(s.area_radius)),
                ("F-SYS-AREACEIL", scaled(s.area_ceiling)),
                ("F-SYS-AREAFLOOR", scaled(s.area_floor)),
                ("F-SYS-UACLASS", class),
                ("F-SYS-OPALT", scaled(s.operator_altitude)),
                ("F-SYS-TIMESTAMP", instant(s.timestamp)),
                ("F-SYS-RESERVEDEND", coded(s.reserved)),
            ]);
        }
        Body::Other => {}
    }
    out
}

/// Raw value, state and everything decoded: the same entries, no more and no fewer. Whole numbers and
/// text must be identical; a decoded fraction may differ by a rounding step.
fn identical(got: &Value, want: &Value) -> bool {
    let (Some(got), Some(want)) = (got.as_object(), want.as_object()) else {
        return false;
    };
    got.len() == want.len()
        && want.iter().all(|(key, w)| match (got.get(key), w) {
            (Some(g), w) if w.is_f64() || g.is_f64() => match (g.as_f64(), w.as_f64()) {
                (Some(g), Some(w)) => (g - w).abs() <= 1e-9,
                _ => false,
            },
            (g, w) => g == Some(w),
        })
}

/// The decoded value of a field as `complete` or a vector writes it: what the code stands for, or the
/// code itself where the code is the information. `None` when the state says there is no value.
fn decoded_value(field: &str, report: &Value) -> Option<Value> {
    let get = |k: &str| report.get(k).cloned();
    match field {
        "F-AU0-TIMESTAMP" | "F-SYS-TIMESTAMP" => get("unix_seconds"),
        "F-LOC-TIMESTAMP" => get("tenths_since_hour"),
        _ => expected_value(field, report).or_else(|| {
            (report["state"] == "value").then(|| get("raw").or_else(|| get("raw_hex")))?
        }),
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
    g2_failures: Vec<String>,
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

fn g2_verdict(t: &Outcome) -> &'static str {
    match t.g2_pass {
        0 if t.g2_failures.is_empty() => "absent",
        0 => "fail",
        _ if t.g2_failures.is_empty() => "pass",
        _ => "partial",
    }
}

/// Raw value, state and value against the vector. A field that is not reported is a failure here.
fn score_g2(outcome: &mut Outcome, id: &str, report: Option<&Value>, want: &Value) {
    if report.is_some_and(|r| identical(r, want)) {
        outcome.g2_pass += 1;
    } else {
        outcome
            .g2_failures
            .push(format!("{id}: got {report:?}, want {want}"));
    }
}

/// Everything `decode_pack` reports about the Message Pack itself, in the form the vectors use.
fn complete_pack(raw: &[u8]) -> BTreeMap<&'static str, Value> {
    let Some(pack) = decode_pack(raw) else {
        return BTreeMap::new();
    };
    let kinds: Vec<u8> = pack.messages().map(|m| m.message_type.raw).collect();
    BTreeMap::from([
        ("F-HDR-TYPE", coded(pack.message_type)),
        ("F-HDR-VERSION", counted(pack.protocol_version)),
        ("F-PACK-SIZE", coded(pack.message_size)),
        ("F-PACK-COUNT", coded(pack.count)),
        (
            "F-PACK-MESSAGES",
            json!({"state": pack.state.name(), "present": kinds.len(), "kinds": kinds}),
        ),
    ])
}

#[test]
fn decoder_matches_preregistered_predictions() {
    let mut outcomes: BTreeMap<String, Outcome> = BTreeMap::new();
    let mut flat: BTreeMap<String, Outcome> = BTreeMap::new();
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
        let reported = complete(&bytes);
        for (field, expected) in v["fields"].as_object().expect("fields") {
            let merged = flat.entry(field.clone()).or_default();
            score(
                merged,
                &id,
                observe(&pack, field, &bytes, false),
                expected_value(field, expected),
            );
            let outcome = outcomes.entry(field.clone()).or_default();
            let report = reported.get(field.as_str());
            let observed =
                report.map(|r| decoded_value(field, r).map_or(Observed::NoValue, Observed::Value));
            score(outcome, &id, observed, decoded_value(field, expected));
            match report {
                Some(r) if identical(r, expected) => outcome.g2_pass += 1,
                Some(r) => outcome
                    .g2_failures
                    .push(format!("{id}: got {r}, want {expected}")),
                None => {}
            }
        }
        for field in reported.keys() {
            assert!(
                v["fields"].get(field).is_some(),
                "{id}: {field} reported, but the message does not hold it"
            );
        }
    }

    let predictions: Value = serde_json::from_str(&source("predictions-core.json", PREDICTIONS))
        .expect("predictions JSON");
    println!("conformance: {vectors} vectors, {} fields", outcomes.len());
    println!(
        "{:18} {:>4} {:>4} {:>6} {:>4}  {:8} {:8} {:8}",
        "field", "pass", "fail", "absent", "g2", "value", "g2", "flat"
    );
    let mut mismatches = Vec::new();
    for (field, t) in &outcomes {
        let g2 = g2_verdict(t);
        let merged = &flat[field];
        println!(
            "{field:18} {:>4} {:>4} {:>6} {:>4}  {:8} {g2:8} {:8}",
            t.pass,
            t.fail,
            t.absent,
            t.g2_pass,
            verdict(t),
            verdict(merged)
        );
        for f in t.failures.iter().chain(&t.g2_failures) {
            println!("    {f}");
        }
        for f in &merged.failures {
            println!("    flat {f}");
        }
        for (level, actual) in [("value", verdict(t)), ("g2", g2), ("flat", verdict(merged))] {
            let want = predictions[level][field].as_str().unwrap_or("(none)");
            if actual != want {
                mismatches.push(format!(
                    "{level} {field}: actual {actual}, predicted {want}"
                ));
            }
        }
        // "partial" alone would hide one more failure, so the vectors that fail are named.
        let failing: Vec<&str> = t
            .g2_failures
            .iter()
            .filter_map(|f| f.split(": ").next())
            .collect();
        let named: Vec<&str> = predictions["g2_failures"][field]
            .as_array()
            .map(|a| a.iter().filter_map(Value::as_str).collect())
            .unwrap_or_default();
        if failing != named {
            mismatches.push(format!(
                "g2 {field}: fails on {failing:?}, predicted {named:?}"
            ));
        }
    }
    for level in ["value", "g2", "flat"] {
        for field in predictions[level]
            .as_object()
            .expect("predictions by field")
            .keys()
        {
            if !outcomes.contains_key(field) {
                mismatches.push(format!(
                    "{level} {field}: predicted but no vector covers it"
                ));
            }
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
        let raw = hex_bytes(v["hex"].as_str().expect("hex"));
        let decoded = decode_message_pack_strict(&raw);
        let reported = complete_pack(&raw);
        let kept: Vec<&[u8]> = decode_pack(&raw)
            .map(|p| p.messages().map(|m| m.raw.as_slice()).collect())
            .unwrap_or_default();
        assert_eq!(
            kept.len(),
            v["messages"].as_array().expect("messages").len(),
            "{id}: every message present is given back, and no more"
        );
        for (field, expected) in v["fields"].as_object().expect("fields") {
            let outcome = pack_fields.entry(field.clone()).or_default();
            score_g2(outcome, id, reported.get(field.as_str()), expected);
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
            let index = m["index"].as_u64().expect("index") as usize;
            // The message at this place in the order sent, not merely one like it.
            let in_place = kept.get(index).map(|raw| complete(raw));
            assert_eq!(kept.get(index), Some(&bytes.as_slice()), "{mid}: order");
            for (field, expected) in m["fields"].as_object().expect("message fields") {
                let outcome = pack_messages.entry(field.clone()).or_default();
                let report = in_place.as_ref().and_then(|r| r.get(field.as_str()));
                score_g2(outcome, &mid, report, expected);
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
    let want_g2 = &predictions["pack"]["g2"];
    for (label, outcomes, wants) in [
        ("pack", &pack_fields, want_fields),
        ("in-pack", &pack_messages, want_messages),
    ] {
        let g2 = want_g2[label].as_object().expect("pack g2 predictions");
        for field in g2.keys().filter(|f| !outcomes.contains_key(*f)) {
            mismatches.push(format!(
                "{label} {field}: predicted but no vector covers it"
            ));
        }
        for (field, t) in outcomes {
            let actual = verdict(t);
            let want = wants.get(field).and_then(Value::as_str).unwrap_or("absent");
            println!(
                "{label:8} {field:18} {:>4} {:>4} {:>6} {:>4}  flat {actual:8} g2 {:8}",
                t.pass,
                t.fail,
                t.absent,
                t.g2_pass,
                g2_verdict(t)
            );
            for f in &t.failures {
                println!("    flat {f}");
            }
            for f in &t.g2_failures {
                println!("    {f}");
            }
            let want_complete = g2.get(field).and_then(Value::as_str).unwrap_or("(none)");
            if g2_verdict(t) != want_complete {
                mismatches.push(format!(
                    "{label} g2 {field}: actual {}, predicted {want_complete}",
                    g2_verdict(t)
                ));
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

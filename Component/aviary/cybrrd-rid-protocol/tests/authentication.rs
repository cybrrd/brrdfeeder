// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Authentication pages in the G2 record: joined, flagged, and never in place of what was received.
//!
//! `authentication.jsonl` gives whole frames and the outcome of each. It was committed before the code.

mod support;

use cybrrd_rid_protocol::record::{Reception, Recorder};
use proptest::prelude::*;
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use support::{bytes, controller, hex, reception, recorder, vectors};

const VECTORS: &str = include_str!("conformance/vectors/authentication.jsonl");
/// How long after the first page of a set another may join it.
const HOLD_MS: u64 = 5000;
/// How many page sets are held.
const SETS: u32 = 128;

fn at(ms: u64) -> Reception {
    Reception {
        monotonic_ns: 5_000_000_000 + ms * 1_000_000,
        ..reception(0)
    }
}

fn receive(recorder: &mut Recorder, frame: &Value) -> Value {
    let data = bytes(frame["hex"].as_str().expect("hex"));
    let reception = at(frame["at_ms"].as_u64().expect("at_ms"));
    let mut records = if frame.get("phy").is_some() {
        recorder.bluetooth(&data, controller(frame), &reception)
    } else {
        recorder.wifi(&data, &reception)
    };
    assert_eq!(records.len(), 1, "every frame gives its record at once");
    records.remove(0)
}

fn messages(record: &Value) -> Vec<&Value> {
    record["pack"]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .chain(record.get("message"))
        .collect()
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn joined(record: &Value) -> Vec<&Value> {
    list(&record["inferences"])
        .iter()
        .filter(|i| i["kind"] == "reassembled_authentication")
        .collect()
}

/// Run the vectors of these requirements. Every frame must have exactly the outcome stated.
fn run(requirement: &str, at_least: usize) {
    let mut frames = 0;
    for v in vectors(VECTORS) {
        if !list(&v["requirements"]).contains(&requirement.into()) {
            continue;
        }
        let mut recorder = recorder();
        let mut ids = Vec::new();
        for (n, f) in list(&v["frames"]).iter().enumerate() {
            let name = format!("{}#{n}", v["id"]);
            let record = receive(&mut recorder, f);
            frames += 1;

            // What was received is all there, in order.
            let raw: String = messages(&record)
                .iter()
                .map(|m| m["raw_hex"].as_str().expect("raw"))
                .collect();
            let frame = f["hex"].as_str().expect("hex");
            assert!(raw.len() >= 50 && frame.contains(&raw), "{name}: messages");

            let got: Vec<_> = joined(&record)
                .iter()
                .map(|i| i["authentication"].clone())
                .collect();
            assert_eq!(Value::from(got), f["authentication"], "{name}: joined");
            for (i, earlier) in joined(&record).iter().zip(list(&f["related"])) {
                let want: Vec<&String> = list(earlier)
                    .iter()
                    .map(|r| &ids[r.as_u64().expect("frame") as usize])
                    .collect();
                let got: Vec<&str> = list(&i["related_observation_ids"])
                    .iter()
                    .map(|r| r.as_str().expect("id"))
                    .collect();
                assert_eq!(got, want, "{name}: earlier records");
                assert_eq!(i.get("related_observation_ids").is_none(), want.is_empty());
            }

            let flags: Vec<Value> = list(&record["nonconformities"])
                .iter()
                .filter(|n| n["register_id"].as_str().expect("row").starts_with("BMG"))
                .map(|n| json!([n["register_id"], n["element"]]))
                .collect();
            assert_eq!(Value::from(flags), f["flags"], "{name}: flags");
            for m in messages(&record) {
                let want = (m["kind"] == "authentication_page0").then(|| f.get("method"));
                assert_eq!(
                    m.get("specific_method_type"),
                    want.flatten(),
                    "{name}: method"
                );
            }
            ids.push(
                record["identity"]["observation_id"]
                    .as_str()
                    .expect("id")
                    .to_owned(),
            );
        }
        let given_up = recorder
            .take_drops(0, 1)
            .map_or(json!([]), |d| d["authentication_given_up"].clone());
        assert_eq!(given_up, v["given_up"], "{}: given up", v["id"]);
        assert!(recorder.take_drops(0, 1).is_none(), "reported once");
    }
    assert!(frames >= at_least, "only {frames} frames for {requirement}");
}

#[test]
fn pages_are_joined_by_number_and_the_rest_is_flagged() {
    run("BMG0160", 50);
}

#[test]
fn pages_are_joined_only_within_one_counter_value() {
    run("BUR0060", 50);
}

#[test]
fn data_under_type_0_is_flagged_and_kept() {
    run("BMG0120", 5);
}

#[test]
fn data_under_type_4_is_flagged_and_kept() {
    run("BMG0180", 5);
}

#[test]
fn the_method_of_type_5_is_decoded() {
    run("BMG0185", 6);
}

/// Page `number` of a three-page message of 63 bytes. `variant` changes every byte of data.
fn page(number: u8, variant: u8) -> [u8; 25] {
    let mut m = [variant * 16 + number + 1; 25];
    m[0] = 0x22;
    m[1] = 0x10 | number;
    if number == 0 {
        m[2] = 2;
        m[3] = 63;
    }
    m
}

fn advertisement(sender: u32, extended: bool, counter: u8, pages: &[[u8; 25]], ms: u64) -> Value {
    let body = if extended {
        format!("f219{:02x}{}", pages.len(), hex(&pages.concat()))
    } else {
        hex(&pages[0])
    };
    let [_, a, b, c] = sender.to_be_bytes();
    json!({
        "hex": format!("{:02x}16faff0d{counter:02x}{body}", 5 + body.len() / 2),
        "addr": format!("c2:00:5e:{a:02x}:{b:02x}:{c:02x}"),
        "phy": if extended { "le_coded" } else { "le_1m" },
        "extended": extended,
        "at_ms": ms,
    })
}

#[test]
fn the_memory_of_pages_is_bounded() {
    let held = |record: &Value| joined(record)[0]["authentication"]["pages_held"].clone();
    let mut recorder = recorder();
    for sender in 0..SETS {
        receive(
            &mut recorder,
            &advertisement(sender, false, 1, &[page(0, 0)], 0),
        );
    }
    // Every one of them is held.
    let first = receive(&mut recorder, &advertisement(0, false, 1, &[page(1, 0)], 1));
    assert_eq!(held(&first), json!([0, 1]));
    assert!(recorder.take_drops(0, 1).is_none());
    // One more, and the oldest is given up and counted.
    receive(
        &mut recorder,
        &advertisement(SETS, false, 1, &[page(0, 0)], 2),
    );
    assert_eq!(
        recorder.take_drops(0, 1).expect("report")["authentication_given_up"],
        json!([{"transport": "bt4_legacy", "reason": "memory", "count": 1}])
    );
    let second = receive(&mut recorder, &advertisement(1, false, 1, &[page(1, 0)], 3));
    assert_eq!(
        held(&second),
        json!([0, 1]),
        "the next oldest is still held"
    );
    let again = receive(&mut recorder, &advertisement(0, false, 1, &[page(2, 0)], 4));
    assert_eq!(held(&again), json!([2]), "the oldest is gone");
}

#[test]
fn page_sets_given_up_are_reported_beside_lost_frames() {
    let mut recorder = recorder();
    receive(&mut recorder, &advertisement(0, false, 1, &[page(0, 0)], 0));
    receive(&mut recorder, &advertisement(0, false, 2, &[page(0, 0)], 0));
    assert!(recorder
        .bluetooth(
            &[2, 1, 6],
            controller(&advertisement(0, false, 1, &[page(0, 0)], 0)),
            &at(0)
        )
        .is_empty());
    let report = recorder.take_drops(0, 1).expect("report");
    assert_eq!(report["counts"][0]["reason"], "no_signature");
    assert_eq!(report["counts"][0]["count"], 1);
    assert_eq!(
        report["authentication_given_up"][0]["reason"],
        "other_counter"
    );
    // Time alone gives up a set, seen at the next frame of any kind.
    recorder.wifi(&[0x80], &at(HOLD_MS));
    let report = recorder.take_drops(0, 1).expect("report");
    assert_eq!(report["authentication_given_up"][0]["reason"], "expired");
}

#[test]
fn a_frame_without_pages_has_nothing_joined() {
    let messages = include_str!("../../cybrrd-rid-core/tests/conformance/vectors/messages.jsonl");
    let mut with_pages = 0;
    for v in vectors(messages) {
        let mut f = support::advertisement(v["hex"].as_str().expect("hex"));
        f["at_ms"] = 0.into();
        let record = receive(&mut recorder(), &f);
        let pages = v["hex"].as_str().expect("hex").starts_with('2');
        assert_eq!(joined(&record).len(), usize::from(pages), "{}", v["id"]);
        with_pages += usize::from(pages);
    }
    assert!(with_pages >= 5);
}

/// Sender, extended, counter, when, and the pages of one record.
type Seen = (u32, bool, u8, u64, BTreeSet<[u8; 25]>);
type Step = (u32, bool, u8, Vec<(u8, u8)>, u64);

fn steps() -> impl Strategy<Value = Vec<Step>> {
    let pages = proptest::collection::vec((0..4u8, 0..2u8), 1..5);
    proptest::collection::vec((0..2u32, any::<bool>(), 0..2u8, pages, 0..2500u64), 1..12)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 5_000, failure_persistence: None, ..ProptestConfig::default() })]

    /// Whatever arrives in whatever order: only pages of one sender, transport and counter are joined, all
    /// received less than 5 seconds after the first, and the data is theirs byte for byte.
    #[test]
    fn nothing_foreign_or_old_is_ever_joined(steps in steps()) {
        let mut recorder = recorder();
        let mut seen: BTreeMap<String, Seen> = BTreeMap::new();
        let mut ms = 0;
        for (sender, extended, counter, pages, step) in steps {
            ms += step;
            let sent: Vec<[u8; 25]> = pages.iter().map(|&(n, variant)| page(n, variant)).collect();
            let sent = if extended { sent } else { sent[..1].to_vec() };
            let record = receive(&mut recorder, &advertisement(sender, extended, counter, &sent, ms));
            let own: BTreeSet<[u8; 25]> = sent.iter().copied().collect();
            let result = joined(&record);
            prop_assert_eq!(result.len(), 1);
            let (a, mut sources) = (&result[0]["authentication"], own.clone());
            for id in list(&result[0]["related_observation_ids"]) {
                let (s, e, c, when, theirs) = &seen[id.as_str().expect("id")];
                prop_assert_eq!((*s, *e, *c), (sender, extended, counter));
                prop_assert!(ms - when < HOLD_MS);
                sources.extend(theirs);
            }
            let numbered = |from: &BTreeSet<[u8; 25]>, n: u8| -> Vec<[u8; 25]> {
                from.iter().filter(|m| m[1] & 15 == n).copied().collect()
            };
            if let Some(data) = a["data_hex"].as_str() {
                // From this frame alone when it holds the whole message, else from all the pages held.
                let whole = (0..3).all(|n| numbered(&own, n).len() == 1) && numbered(&own, 3).len() < 2;
                let from = if whole { &own } else { &sources };
                let mut want = Vec::new();
                for n in 0..3 {
                    let pages = numbered(from, n);
                    prop_assert_eq!(pages.len(), 1, "page {} is not certain", n);
                    want.extend(&pages[0][if n == 0 { 8 } else { 2 }..]);
                }
                prop_assert_eq!(data, hex(&want));
                prop_assert_eq!(&a["state"], "complete");
            } else {
                prop_assert_ne!(&a["state"], "complete");
                prop_assert!((0..3).any(|n| numbered(&own, n).len() != 1) || numbered(&own, 3).len() > 1);
            }
            // Every page of the message is either held or missing.
            for n in 0..3u8 {
                let (held, missing) = (list(&a["pages_held"]).contains(&n.into()), list(&a["missing_pages"]).contains(&n.into()));
                prop_assert!(!(held && missing));
                prop_assert!(held || missing || a.get("last_page_index").is_none());
            }
            let id = record["identity"]["observation_id"].as_str().expect("id").to_owned();
            seen.insert(id, (sender, extended, counter, ms, own));
        }
    }
}

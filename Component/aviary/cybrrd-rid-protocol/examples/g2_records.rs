// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Print the G2 record of every conformance vector, one JSON object a line, then the drop reports.
//! A schema check outside this repository reads them. Name a folder to use its `transports.jsonl`
//! and `messages.jsonl` instead; those records then hold whatever the folder does.

#[path = "../tests/support/mod.rs"]
mod support;

use cybrrd_rid_protocol::observation::{Controller, EventType};
use cybrrd_rid_protocol::record::{Channel, ChannelSource, ClockTrust, Radio, Reception};
use serde_json::{json, Value};

fn main() {
    let folder = std::env::args().nth(1);
    let read = |name: &str, public: &str| {
        folder.as_ref().map_or_else(
            || public.to_owned(),
            |dir| std::fs::read_to_string(format!("{dir}/{name}")).expect("vector file"),
        )
    };
    let transports = read(
        "transports.jsonl",
        include_str!("../tests/conformance/vectors/transports.jsonl"),
    );
    let messages = read(
        "messages.jsonl",
        include_str!("../../cybrrd-rid-core/tests/conformance/vectors/messages.jsonl"),
    );
    let frames = support::vectors(&transports)
        .into_iter()
        .map(|v| {
            (
                v["id"].clone(),
                v["frames"].as_array().cloned().expect("frames"),
            )
        })
        .chain(support::vectors(&messages).into_iter().map(|v| {
            let advertisement = support::advertisement(v["hex"].as_str().expect("hex"));
            (v["id"].clone(), vec![advertisement])
        }));
    for (id, frames) in frames {
        let mut recorder = support::recorder();
        for (n, frame) in (0..).zip(&frames) {
            for record in support::record(&mut recorder, frame, n) {
                println!(
                    "{}",
                    json!({"vector": id, "class": "RidObservation", "record": record})
                );
            }
        }
        if let Some(report) = recorder.take_drops(support::RECEIVED_US, support::RECEIVED_US + 1) {
            println!(
                "{}",
                json!({"vector": id, "class": "DropReport", "record": report})
            );
        }
    }
    if folder.is_none() {
        let mut recorder = support::recorder();
        recorder.lost_unseen(Radio::Wifi, 7);
        recorder.lost_unseen(Radio::Bluetooth, 2);
        println!(
            "{}",
            json!({"vector": "lost-unseen", "class": "DropReport", "record": recorder.take_drops(0, 1)})
        );
        unusual(&transports);
        authentication();
    }
}

/// The authentication vectors, whose frames state when they arrive, with the page sets given up.
fn authentication() {
    for v in support::vectors(include_str!(
        "../tests/conformance/vectors/authentication.jsonl"
    )) {
        let mut recorder = support::recorder();
        let print = |class: &str, record: Value| {
            println!(
                "{}",
                json!({"vector": v["id"], "class": class, "record": record})
            );
        };
        for frame in v["frames"].as_array().expect("frames") {
            let data = support::bytes(frame["hex"].as_str().expect("hex"));
            let reception = Reception {
                monotonic_ns: frame["at_ms"].as_u64().expect("at_ms") * 1_000_000,
                ..support::reception(0)
            };
            let records = if frame.get("phy").is_some() {
                recorder.bluetooth(&data, support::controller(frame), &reception)
            } else {
                recorder.wifi(&data, &reception)
            };
            for record in records {
                print("RidObservation", record);
            }
        }
        if let Some(report) = recorder.take_drops(0, 1) {
            print("DropReport", report);
        }
    }
}

/// The public vectors again, as a schema check needs them: cut at every length, and with what a
/// receiver may say or not say about them.
fn unusual(transports: &str) {
    let print = |id: &Value, records: Vec<Value>| {
        for record in records {
            println!(
                "{}",
                json!({"vector": id, "class": "RidObservation", "record": record})
            );
        }
    };
    let mut recorder = support::recorder();
    for v in support::vectors(transports) {
        let frame = &v["frames"][0];
        let hex = frame["hex"].as_str().expect("hex");
        for length in 1..hex.len() / 2 {
            let mut cut = frame.clone();
            cut["hex"] = hex[..2 * length].into();
            print(&v["id"], support::record(&mut recorder, &cut, 0));
        }
        let data = support::bytes(hex);
        if frame.get("phy").is_some() {
            for event_type in [None, Some(EventType::Legacy(3))] {
                let c = Controller {
                    event_type,
                    tx_power_dbm: Some(-4),
                    ..support::controller(frame)
                };
                print(
                    &v["id"],
                    recorder.bluetooth(&data, c, &support::reception(0)),
                );
            }
        } else {
            for (clock_trust, clock_source) in [
                (ClockTrust::Trusted, "network"),
                (ClockTrust::Untrusted, "system"),
                (ClockTrust::Unknown, "system"),
            ] {
                let r = Reception {
                    position: (clock_trust != ClockTrust::Unknown).then_some(support::FIX),
                    clock_trust,
                    clock_source,
                    channel: Some(Channel {
                        number: None,
                        frequency_mhz: 2400,
                        source: ChannelSource::Radiotap,
                    }),
                    ..support::reception(0)
                };
                print(&v["id"], recorder.wifi(&data, &r));
            }
        }
    }
}

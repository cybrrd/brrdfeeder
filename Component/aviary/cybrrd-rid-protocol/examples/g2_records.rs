// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Print the G2 record of every conformance vector, one JSON object a line, then the drop reports.
//! A schema check outside this repository reads them. Name a folder to use its `transports.jsonl`
//! and `messages.jsonl` instead; those records then hold whatever the folder does.

#[path = "../tests/support/mod.rs"]
mod support;

use serde_json::json;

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
}

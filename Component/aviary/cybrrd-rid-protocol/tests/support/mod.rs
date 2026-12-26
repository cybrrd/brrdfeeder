// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! A stand-in receiver: feeds vector frames to a `Recorder` with fixed, recognisable evidence.

#![allow(dead_code)] // Each user of this file needs a different part of it.

use cybrrd_rid_protocol::observation::{AddressType, Controller, EventType, Phy};
use cybrrd_rid_protocol::record::{
    Channel, ChannelSource, ClockTrust, ReceiverPosition, ReceiverPositionSource, Reception,
    Recorder,
};
use serde_json::Value;

pub const NODE: &str = "test-node";
pub const VERSION: &str = "0.0.0-test";
/// 2026-12-21T12:00:00.250Z.
pub const RECEIVED_US: u64 = 1_797_854_400_250_000;

pub fn vectors(text: &str) -> Vec<Value> {
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str::<Value>(l).expect("vector JSON"))
        .filter(|v| v.get("header").is_none())
        .collect()
}

pub fn bytes(hex: &str) -> Vec<u8> {
    (0..hex.len() / 2)
        .map(|i| u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).expect("hex"))
        .collect()
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Observation IDs that count up, so a test can tell them apart.
pub fn recorder() -> Recorder {
    let mut n = 0u128;
    Recorder::new(NODE, VERSION, move || {
        n += 1;
        n.to_be_bytes()
    })
}

/// Evidence for the frame numbered `n`, one tenth of a second after the one before.
pub fn reception(n: u64) -> Reception {
    Reception {
        received_at_us: RECEIVED_US + n * 100_000,
        monotonic_ns: 5_000_000_000 + n * 100_000_000,
        clock_trust: ClockTrust::Trusted,
        clock_source: "gps",
        rssi_dbm: Some(-60),
        channel: None,
        data_rate_kbps: None,
        position: Some(SETTINGS),
    }
}

/// A made-up place.
pub const SETTINGS: ReceiverPosition = ReceiverPosition {
    latitude: 40.5,
    longitude: -95.25,
    altitude_m: Some(320.1),
    source: ReceiverPositionSource::Configured,
};

pub const FIX: ReceiverPosition = ReceiverPosition {
    latitude: 41.125,
    longitude: -96.75,
    altitude_m: Some(301.3),
    source: ReceiverPositionSource::Gps {
        measured_at_us: RECEIVED_US - 900_000,
        fix_quality: 1,
        satellites: Some(9),
        hdop: Some(0.9),
    },
};

pub const CHANNEL_6: Channel = Channel {
    number: Some(6),
    frequency_mhz: 2437,
    source: ChannelSource::Radiotap,
};

/// The controller of a Bluetooth vector. The vectors do not carry the event type, so this receiver
/// reports the one the standard asks for.
pub fn controller(frame: &Value) -> Controller {
    let extended = frame["extended"].as_bool().expect("extended");
    let address = bytes(&frame["addr"].as_str().expect("addr").replace(':', ""));
    Controller {
        address: address.try_into().expect("six bytes"),
        address_type: Some(AddressType::Random),
        extended,
        primary_phy: if frame["phy"] == "le_coded" {
            Phy::LeCoded
        } else {
            Phy::Le1M
        },
        secondary_phy: None,
        event_type: Some(EventType::Extended(if extended { 0 } else { 0x10 })),
        data_id: None,
        set_id: None,
        secondary_length: None,
        tx_power_dbm: None,
    }
}

/// Record one vector frame, numbered `n`.
pub fn record(recorder: &mut Recorder, frame: &Value, n: u64) -> Vec<Value> {
    let data = bytes(frame["hex"].as_str().expect("hex"));
    if frame.get("phy").is_some() {
        recorder.bluetooth(&data, controller(frame), &reception(n))
    } else {
        let reception = Reception {
            channel: Some(CHANNEL_6),
            ..reception(n)
        };
        recorder.wifi(&data, &reception)
    }
}

/// A message vector as the Bluetooth 4 advertisement that would carry it.
pub fn advertisement(message_hex: &str) -> Value {
    serde_json::json!({
        "hex": format!("1e16faff0d00{message_hex}"),
        "addr": "c2:00:5e:00:53:01", "phy": "le_1m", "extended": false,
    })
}

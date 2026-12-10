// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use crate::store::{Slot, model_key};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;
use std::collections::BTreeSet;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Index {
    pub format: String,
    pub models: Vec<Member>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Member {
    pub key: String,
    pub sha256: String,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Current,
    Withdrawn,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Candidate,
    Identified,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbRule {
    pub vendor_id: String,
    pub product_id: String,
    pub driver: Option<String>,
    pub descriptor: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Model {
    pub key: String,
    pub product: String,
    pub hardware: String,
    pub slot: Slot,
    pub status: Status,
    pub positive_usb: UsbRule,
    pub negative_usb: UsbRule,
    pub strength: Strength,
    pub profile_revision: String,
    pub profile: String,
    pub notes: String,
    pub instructions: String,
}

// Issuance is reviewed independently of incoming catalogues. A withdrawal
// retains its issued identity; a different product or chipset needs a new key.
const ISSUED: &[(&str, &str, &str)] = &[
    ("RBM-0003", "VFAN UBX-G7020KT and VK-162", "u-blox 7"),
    (
        "RBM-0008",
        "Adafruit Ultimate GPS Breakout - 66 channel w/10 Hz updates - PA1616S",
        "MediaTek MTK3339",
    ),
];

fn parse<T: DeserializeOwned>(bytes: &[u8]) -> Result<T, String> {
    // Deserialize the original bytes, so duplicate fields are never collapsed.
    serde_json::from_slice(bytes).map_err(|e| format!("invalid catalogue JSON: {e}"))
}

pub(super) fn index(bytes: &[u8]) -> Result<Index, String> {
    let value: Value = parse(bytes)?;
    if !value.is_object()
        || !value["models"]
            .as_array()
            .is_some_and(|v| v.iter().all(Value::is_object))
    {
        return Err("expected a catalogue object with model entries".into());
    }
    let index: Index = parse(bytes)?;
    if index.format != "brrd.catalogue.v1" {
        return Err("unsupported catalogue format".into());
    }
    let mut keys = BTreeSet::new();
    for member in &index.models {
        if !model_key(&member.key) {
            return Err("malformed RBM key".into());
        }
        if !keys.insert(member.key.as_str()) {
            return Err("reused model key in catalogue".into());
        }
        if member.sha256.len() != 64 || !lower_hex(&member.sha256) {
            return Err("invalid model digest".into());
        }
    }
    if keys != ISSUED.iter().map(|(key, _, _)| *key).collect() {
        return Err("catalogue does not contain the issued Release A models".into());
    }
    Ok(index)
}

fn lower_hex(s: &str) -> bool {
    s.bytes()
        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn model(bytes: &[u8], key: &str) -> Result<Model, String> {
    let value: Value = parse(bytes)?;
    if !value.is_object()
        || !value["positive_usb"].is_object()
        || !value["negative_usb"].is_object()
    {
        return Err("expected model and USB rule objects".into());
    }
    let m: Model = parse(bytes)?;
    if m.key != key {
        return Err("model key disagrees with catalogue".into());
    }
    if !ISSUED.contains(&(key, m.product.as_str(), m.hardware.as_str())) {
        return Err("issued key reused for a different product".into());
    }
    if m.slot != Slot::Gps {
        return Err("invalid slot for issued GPS model".into());
    }
    if key == "RBM-0008" && m.strength != Strength::Candidate {
        return Err("shared bridge cannot identify RBM-0008".into());
    }
    for rule in [&m.positive_usb, &m.negative_usb] {
        if [&rule.vendor_id, &rule.product_id]
            .iter()
            .any(|s| s.len() != 4 || !lower_hex(s))
        {
            return Err("invalid USB identity".into());
        }
        if [&rule.driver, &rule.descriptor]
            .iter()
            .any(|v| v.as_ref().is_some_and(|s| s.trim().is_empty()))
        {
            return Err("empty USB evidence".into());
        }
    }
    if [&m.profile_revision, &m.profile, &m.notes, &m.instructions]
        .iter()
        .any(|s| s.trim().is_empty())
    {
        return Err("missing model profile, notes or instructions".into());
    }
    Ok(m)
}

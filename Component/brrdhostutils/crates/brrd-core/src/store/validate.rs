// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;

pub fn model_key(s: &str) -> bool {
    s.strip_prefix("RBM-").is_some_and(|hex| {
        hex.len() == 4
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(&b))
    })
}
fn digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn object_keys(value: &Value, allowed: &[&str]) -> bool {
    value.as_object().is_some_and(|m| {
        m.iter()
            .all(|(k, v)| allowed.contains(&k.as_str()) && v.is_string())
    })
}

/// Validate a v1 state image before publishing it or accepting a checkpoint.
pub fn validate_image(name: &str, row: &Image) -> Result<(), StoreError> {
    let layout = TABLES
        .iter()
        .find(|t| t.state && t.name == name)
        .ok_or_else(|| invalid(name))?;
    if row.len() != layout.columns.len() {
        return Err(invalid(format!("{name} image columns")));
    }
    for c in layout.columns {
        let v = row.get(c.name).ok_or_else(|| invalid(c.name))?;
        let valid = if v.is_null() {
            c.nullable
        } else if c.json {
            true
        } else {
            match c.storage {
                "INTEGER" => v.is_i64(),
                "TEXT" => v.is_string(),
                "REAL" => v.as_f64().is_some_and(f64::is_finite),
                _ => false,
            }
        };
        if !valid {
            return Err(invalid(format!("{name}.{}", c.name)));
        }
    }
    let value = serde_json::to_value(row).map_err(invalid)?;
    let decode = |r: Result<(), serde_json::Error>| r.map_err(invalid);
    macro_rules! typed {
        ($t:ty) => {
            decode(serde_json::from_value::<$t>(value).map(|_| ()))?
        };
    }
    match name {
        "model_evidence" => typed!(ModelEvidence),
        "devices" => typed!(Device),
        "slots" => typed!(SlotStatus),
        "preferences" => typed!(Preference),
        "coverage" => typed!(Coverage),
        "containers" => typed!(Container),
        "receiver_status" => typed!(ReceiverStatus),
        "history_window" => typed!(HistoryWindow),
        "migration" => typed!(Migration),
        _ => return Err(invalid(name)),
    }
    if row["utc_trusted"] == 1 && row["observed_utc_ms"].is_null() {
        return Err(invalid("trusted observation lacks UTC"));
    }
    if row.get("attachment").is_some_and(|v| v == 0)
        || (name == "slots"
            && ["binding_gen", "mapped_gen", "engine_gen"]
                .iter()
                .any(|k| row[*k] == 0))
    {
        return Err(invalid("zero generation"));
    }
    for field in ["desired_key", "model_key"] {
        if row
            .get(field)
            .and_then(Value::as_str)
            .is_some_and(|s| !model_key(s))
        {
            return Err(invalid(field));
        }
    }
    if let Some(keys) = row.get("candidate_keys").and_then(Value::as_array)
        && (keys.windows(2).any(|p| p[0].as_str() >= p[1].as_str())
            || keys.iter().any(|v| !v.as_str().is_some_and(model_key)))
    {
        return Err(invalid("candidate_keys"));
    }
    let valid = match name {
        "devices" => object_keys(
            &row["details"],
            &["serial", "hardware_address", "descriptor"],
        ),
        "model_evidence" => {
            row["catalogue_digest"].as_str().is_some_and(digest)
                && object_keys(
                    &row["match_inputs"],
                    &["bus", "vendor_id", "product_id", "driver", "descriptor"],
                )
                && row["preference_rank"] != 0
        }
        "preferences" => (row["mode"] == "preferred") == !row["desired_key"].is_null(),
        "coverage" => {
            let gaps: Vec<(u64, Option<u64>)> =
                serde_json::from_value(row["gaps"].clone()).map_err(invalid)?;
            gaps.iter()
                .all(|(start, end)| end.is_none_or(|t| t >= *start))
                && gaps.windows(2).all(|p| p[0].1.is_some_and(|n| n < p[1].0))
        }
        "history_window" => {
            row["floor_rev"].as_u64() <= row["head_rev"].as_u64()
                && row["base_last_seq"].as_u64() <= row["head_seq"].as_u64()
                && row["revision"] == row["head_rev"]
        }
        _ => true,
    };
    if valid {
        Ok(())
    } else {
        Err(invalid(format!("{name} image values")))
    }
}
pub(super) fn validate_history(s: &Snapshot) -> Result<(), StoreError> {
    let base = s
        .replay_base
        .first()
        .ok_or_else(|| invalid("missing base"))?;
    if base.payload.len() != TABLES.iter().filter(|t| t.state).count() {
        return Err(invalid("incomplete base"));
    }
    for t in TABLES.iter().filter(|t| t.state) {
        for row in base.payload.get(t.name).ok_or_else(|| invalid(t.name))? {
            validate_image(t.name, row)?;
        }
    }
    for e in &s.events {
        e.kind.validate_detail(&e.payload.detail)?;
        if e.utc_trusted.0 && e.observed_utc_ms.is_none() {
            return Err(invalid("trusted event lacks UTC"));
        }
        for ch in &e.payload.changes {
            let t = TABLES
                .iter()
                .find(|t| t.state && t.name == ch.table)
                .ok_or_else(|| invalid(&ch.table))?;
            if ch.before.is_none() && ch.after.is_none() {
                return Err(invalid("empty change"));
            }
            for row in ch.before.iter().chain(&ch.after) {
                validate_image(t.name, row)?;
                if t.key.len() != ch.key.len()
                    || t.key
                        .iter()
                        .zip(&ch.key)
                        .any(|(k, v)| row.get(*k) != Some(v))
                {
                    return Err(invalid("change key"));
                }
            }
        }
    }
    Ok(())
}
impl EventKind {
    pub fn validate_detail(self, detail: &Image) -> Result<(), StoreError> {
        use EventKind::*;
        let fields: &[(&str, &str)] = match self {
            WriterStart | WriterStop | InventoryComplete | SourceLost | SourceRecovered => {
                &[("covered_source", "source"), ("epoch", "int")]
            }
            CatalogueActivated => &[("catalogue_digest", "digest")],
            DeviceSeen | DeviceChanged | DeviceRemoved | DeviceReturned | Qualified | Refused
            | DeviceFault | DeviceRecovered => &[("attachment", "positive"), ("slot", "slot?")],
            MissedEvent => &[
                ("covered_source", "source"),
                ("affected_table", "table"),
                ("affected_key", "array"),
                ("since_ms", "int?"),
                ("confirmed_ms", "int"),
            ],
            BindingChanged | TransportPublished | EngineUse | SlotChanged => {
                &[("slot", "slot"), ("binding_gen", "int?")]
            }
            GpsStatus | ContainerStatus | SourceInvalidated => &[("covered_source", "source")],
            Rollup => &[
                ("start_ms", "int"),
                ("end_ms", "int"),
                ("count", "positive"),
            ],
            PreferenceChanged => &[
                ("slot", "slot"),
                ("request_id", "text"),
                ("expected_revision", "int"),
                ("resulting_revision", "int"),
            ],
            MigrationChanged | Upgrade => &[("release", "text"), ("slot", "slot?")],
            Checkpoint | HistoryRetired => &[
                ("floor_rev", "int"),
                ("base_last_seq", "int"),
                ("retired_count", "int"),
            ],
        };
        if fields.len() != detail.len() {
            return Err(invalid("unexpected event detail fields"));
        }
        for (key, ty) in fields {
            let v = detail
                .get(*key)
                .ok_or_else(|| invalid("missing detail field"))?;
            let valid = match *ty {
                "source" => serde_json::from_value::<Source>(v.clone()).is_ok(),
                "slot" | "slot?" => {
                    (ty == &"slot?" && v.is_null())
                        || serde_json::from_value::<Slot>(v.clone()).is_ok()
                }
                "array" => v.is_array(),
                "text" => v.is_string(),
                "table" => v
                    .as_str()
                    .and_then(|s| TABLES.iter().find(|t| t.name == s))
                    .is_some_and(|t| t.state),
                "digest" => v.as_str().is_some_and(|s| {
                    s.len() == 64
                        && s.bytes()
                            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                }),
                "int" | "int?" | "positive" => {
                    (ty == &"int?" && v.is_null())
                        || v.as_i64()
                            .is_some_and(|n| n >= i64::from(ty == &"positive"))
                }
                _ => false,
            };
            if !valid {
                return Err(invalid(format!("invalid detail field {key}")));
            }
        }
        Ok(())
    }
}

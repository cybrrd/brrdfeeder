// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;

/// Release A accepts evidence for these tables. The writer owns the envelope.
#[derive(Clone, Debug)]
pub enum Row {
    Model(ModelEvidence),
    Device(Device),
    Slot(SlotStatus),
    Receiver(ReceiverStatus),
    Container(Container),
    Coverage(Coverage),
}
impl Row {
    pub(crate) fn parts(&self) -> Result<(&'static str, Image)> {
        Ok(match self {
            Self::Model(r) => ("model_evidence", image(r)?),
            Self::Device(r) => ("devices", image(r)?),
            Self::Slot(r) => ("slots", image(r)?),
            Self::Receiver(r) => ("receiver_status", image(r)?),
            Self::Container(r) => ("containers", image(r)?),
            Self::Coverage(r) => ("coverage", image(r)?),
        })
    }
}
#[derive(Clone, Debug)]
pub enum Mutation {
    Put(Box<Row>),
    Delete {
        table: &'static str,
        key: Vec<Value>,
    },
}
#[derive(Clone, Debug)]
pub struct Observation {
    pub kind: EventKind,
    pub source: Source,
    pub method: Method,
    pub time: Stamp,
    pub reason: String,
    pub detail: Image,
    pub changes: Vec<Mutation>,
}
impl Observation {
    pub(crate) fn check(&self) -> Result<()> {
        use EventKind::*;
        let fields: &[(&str, &str)] = match self.kind {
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
            _ => return Err("unsupported observation kind".into()),
        };
        if fields.len() != self.detail.len() {
            return Err("unexpected event detail fields".into());
        }
        for (key, ty) in fields {
            let v = self.detail.get(*key).ok_or("missing detail field")?;
            let valid = match *ty {
                "source" => serde_json::from_value::<Source>(v.clone()).is_ok(),
                "slot" | "slot?" => {
                    (ty == &"slot?" && v.is_null())
                        || serde_json::from_value::<Slot>(v.clone()).is_ok()
                }
                "array" => v.is_array(),
                "table" => v
                    .as_str()
                    .and_then(|s| table(s).ok())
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
                return Err(format!("invalid detail field {key}").into());
            }
        }
        Ok(())
    }
}

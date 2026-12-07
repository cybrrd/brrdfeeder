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
        if matches!(
            self.kind,
            PreferenceChanged | MigrationChanged | Upgrade | Checkpoint | HistoryRetired
        ) {
            return Err("unsupported observation kind".into());
        }
        Ok(self.kind.validate_detail(&self.detail)?)
    }
}

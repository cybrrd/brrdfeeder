// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;

/// Release A accepts evidence for these tables. The writer owns the envelope.
#[derive(Clone, Debug, PartialEq)]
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
#[derive(Clone, Debug, PartialEq)]
pub enum Mutation {
    Put(Box<Row>),
    /// Withdraw catalogue-derived fields without reconfirming USB presence.
    ClearDeviceMatch {
        boot_id: String,
        attachment: u64,
    },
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

/// Collapse only consecutive confirmations of identical rows. Changed values,
/// deletes and distinct transitions keep their own durable sequence numbers.
pub(crate) fn coalesce(batch: &[Observation]) -> Result<Vec<Observation>> {
    let mut out: Vec<Observation> = Vec::with_capacity(batch.len());
    for item in batch {
        if item.kind == EventKind::Rollup {
            item.check()?;
            let start = item.detail["start_ms"]
                .as_u64()
                .ok_or("invalid rollup start")?;
            let end = item.detail["end_ms"].as_u64().ok_or("invalid rollup end")?;
            if start > end || end != item.time.ms {
                return Err("invalid rollup interval".into());
            }
            if let Some(prev) = out.last_mut()
                && prev.kind == EventKind::Rollup
                && prev.source == item.source
                && prev.method == item.method
                && prev.reason == item.reason
                && !item.changes.is_empty()
                && item.changes.iter().all(|c| matches!(c, Mutation::Put(_)))
                && prev.changes == item.changes
                && start >= prev.time.ms
                && end.saturating_sub(
                    prev.detail["start_ms"]
                        .as_u64()
                        .ok_or("invalid rollup start")?,
                ) <= BATCH_MS
            {
                let count = prev.detail["count"]
                    .as_i64()
                    .and_then(|a| a.checked_add(item.detail["count"].as_i64()?))
                    .ok_or("rollup count exhausted")?;
                prev.detail.insert("count".into(), count.into());
                prev.detail.insert("end_ms".into(), end.into());
                prev.time = item.time;
                continue;
            }
        }
        out.push(item.clone());
    }
    Ok(out)
}

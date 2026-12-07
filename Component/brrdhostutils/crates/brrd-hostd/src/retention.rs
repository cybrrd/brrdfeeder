// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use std::collections::VecDeque;

pub(crate) struct Revision {
    pub events: Vec<Event>,
    pub bytes: u64,
}
impl Revision {
    pub fn new(events: Vec<Event>) -> Result<Self> {
        let bytes = encoded_size(&events)?;
        Ok(Self { events, bytes })
    }
    fn expired(&self, boot: &str, now: Stamp, age_s: u64) -> bool {
        self.events.iter().all(|e| {
            let age = if e.boot_id == boot {
                now.ms.checked_sub(e.observed_ms)
            } else if e.utc_trusted.0 {
                now.utc_ms
                    .zip(e.observed_utc_ms)
                    .and_then(|(n, t)| n.checked_sub(t)?.try_into().ok())
            } else {
                None
            };
            age.is_some_and(|age| age > age_s.saturating_mul(1000))
        })
    }
}
pub(crate) fn encoded_size(item: &impl Serialize) -> Result<u64> {
    Ok(serde_json::to_vec(item)?.len().try_into()?)
}
pub(crate) struct History {
    pub base: ReplayBase,
    pub suffix: VecDeque<Revision>,
    pub suffix_bytes: u64,
}
impl History {
    /// Build a replacement off to the side. Publish it only with the new head.
    pub fn plan(
        &self,
        now: Stamp,
        rows: &BaseImages,
        head: &mut HistoryWindow,
        events: &mut [Event],
        image_budget: u64,
    ) -> Result<(Option<ReplayBase>, usize, u64)> {
        let mut next_base = None;
        let mut retired = 0;
        let mut bytes = self.suffix_bytes;
        let mut base_bytes = encoded_size(&self.base)?;
        let snapshot_bytes = encoded_size(rows)?;
        loop {
            let last = events.last_mut().ok_or("empty commit")?;
            last.payload
                .changes
                .last_mut()
                .ok_or("missing envelope change")?
                .after = Some(image(head)?);
            let new_bytes = encoded_size(&events)?;
            let used = bytes
                .saturating_add(new_bytes)
                .saturating_add(base_bytes)
                .saturating_add(snapshot_bytes.max(base_bytes))
                .saturating_add(512);
            let next = self.suffix.get(retired);
            if used <= head.byte_limit.min(image_budget)
                && !next.is_some_and(|r| r.expired(&head.evidence.boot_id, now, head.age_limit_s))
            {
                return Ok((next_base, retired, new_bytes));
            }
            let rev = next.ok_or("current snapshot and commit exceed history budget")?;
            let base = next_base.get_or_insert_with(|| self.base.clone());
            for event in &rev.events {
                apply(&mut base.payload, event)?;
            }
            let end = rev.events.last().ok_or("empty retained revision")?;
            base.floor_rev = end.revision;
            base.base_last_seq = end.seq;
            base.boot_id = end.boot_id.clone();
            base.boot_count = end.boot_count;
            base.writer_id = end.writer_id.clone();
            base_bytes = encoded_size(base)?;
            head.floor_rev = base.floor_rev;
            head.base_last_seq = base.base_last_seq;
            head.retired_count = base.base_last_seq;
            retired += 1;
            bytes = bytes.checked_sub(rev.bytes).ok_or("invalid history size")?;
        }
    }
}

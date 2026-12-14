// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Single-writer publication of unit-local observations. All readers use SQLite directly.
#![forbid(unsafe_code)]
mod budget;
pub use budget::wal_budget_blocked;
mod database;
mod observation;
mod retention;
use brrd_core::store::*;
use database::*;
pub use observation::*;
use retention::*;
use rusqlite::{Connection, DEFAULT_NAME, FileControl};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

pub type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;
#[derive(Clone, Copy, Debug)]
pub struct Stamp {
    pub ms: u64,
    /// Trusted UTC only. None until independently established.
    pub utc_ms: Option<i64>,
}
#[derive(Clone, Copy, Debug)]
pub struct Limits {
    pub bytes: u64,
    pub age_s: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            bytes: HISTORY_BYTES,
            age_s: HISTORY_AGE_S,
        }
    }
}

pub struct Writer {
    db: Connection,
    disk: budget::DiskBudget,
    _owner: File,
    boot: String,
    id: String,
    head: HistoryWindow,
    rows: BaseImages,
    history: History,
    pending_loss: Vec<Source>,
    utc_deadline: Option<u64>,
}
pub fn new_token() -> Result<String> {
    Ok(std::fs::read_to_string("/proc/sys/kernel/random/uuid")?
        .trim()
        .to_owned())
}
fn advance(n: u64) -> Result<u64> {
    n.checked_add(1)
        .filter(|&v| v <= i64::MAX as u64)
        .ok_or_else(|| "store counter exhausted".into())
}
fn genesis(db: &mut Connection, boot: &str, id: &str, time: Stamp, limits: Limits) -> Result<()> {
    let tx = db.transaction()?;
    schema(&tx)?;
    let head = HistoryWindow {
        evidence: Evidence {
            revision: 0,
            boot_id: boot.into(),
            writer_id: id.into(),
            boot_count: 0,
            source: Source::Writer,
            method: Method::Event,
            observed_ms: time.ms,
            observed_utc_ms: time.utc_ms,
            utc_trusted: Flag(time.utc_ms.is_some()),
            valid_until_ms: None,
            reason: "Store created".into(),
        },
        stream_gen: new_token()?,
        lifecycle: Lifecycle::Starting,
        lease_until_ms: time.ms,
        floor_rev: 0,
        head_rev: 0,
        base_last_seq: 0,
        head_seq: 0,
        retired_count: 0,
        byte_limit: limits.bytes,
        age_limit_s: limits.age_s,
        replay_state: Replay::Complete,
    };
    let mut payload = empty_images();
    payload.insert("history_window".into(), vec![image(&head)?]);
    let base = ReplayBase {
        stream_gen: head.stream_gen.clone(),
        floor_rev: 0,
        base_last_seq: 0,
        boot_id: boot.into(),
        boot_count: 0,
        writer_id: id.into(),
        payload_version: 1,
        payload,
    };
    save(&tx, "history_window", &image(&head)?)?;
    save(&tx, "replay_base", &image(&base)?)?;
    tx.commit()?;
    Ok(())
}
impl Writer {
    pub fn open(path: &Path, boot: &str, id: &str, time: Stamp, limits: Limits) -> Result<Self> {
        let owner = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o640)
            .open(path)?;
        owner
            .try_lock()
            .map_err(|e| format!("cannot acquire writer lock: {e}"))?;
        let path = std::fs::canonicalize(path)?;
        let path = path.as_path();
        let mut db = Connection::open(path)?;
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION
            && (version != 0
                || db.query_row("SELECT count(*) FROM sqlite_schema", [], |r| {
                    r.get::<_, i64>(0)
                })? != 0)
        {
            return Err("incompatible existing store".into());
        }
        db.execute_batch(
            "PRAGMA trusted_schema=OFF; PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;",
        )?;
        let mode: String = db.pragma_query_value(None, "journal_mode", |r| r.get(0))?;
        if mode != "wal" {
            return Err("store requires WAL".into());
        }
        db.file_control(DEFAULT_NAME, FileControl::PersistWal(&mut 1))?;
        let disk = budget::DiskBudget::configure(&db, path)?;
        if version == 0 {
            genesis(&mut db, boot, id, time, limits)?;
        }
        let mut w = Self::load(path, db, disk, owner, boot, id)?;
        w.lifecycle(Lifecycle::Starting, time)?;
        let mut verified = w.history.base.payload.clone();
        for batch in &w.history.suffix {
            for event in &batch.events {
                apply(&mut verified, event)?;
            }
        }
        if verified != w.rows {
            return Err("retained history disagrees with snapshot".into());
        }
        Ok(w)
    }
    fn load(
        path: &Path,
        db: Connection,
        disk: budget::DiskBudget,
        owner: File,
        boot: &str,
        id: &str,
    ) -> Result<Self> {
        let s = Reader::open(path)?.snapshot()?;
        let head = s
            .history_window
            .into_iter()
            .next()
            .ok_or("missing envelope")?;
        let base = s.replay_base.into_iter().next().ok_or("missing base")?;
        let mut history = History {
            base,
            suffix: Default::default(),
            suffix_bytes: 0,
        };
        if history.base.floor_rev != head.floor_rev
            || history.base.base_last_seq != head.base_last_seq
            || history.base.stream_gen != head.stream_gen
        {
            return Err("checkpoint disagrees with envelope".into());
        }

        let mut seq = head.base_last_seq;
        let mut rev = head.floor_rev;
        for group in s.events.chunk_by(|a, b| a.revision == b.revision) {
            rev = advance(rev)?;
            for e in group {
                seq = advance(seq)?;
                if e.seq != seq || e.revision != rev || e.stream_gen != head.stream_gen {
                    return Err("retained history gap".into());
                }
            }
            let batch = Revision::new(group.to_vec())?;
            history.suffix_bytes += batch.bytes;
            history.suffix.push_back(batch);
        }
        let mut live = empty_images();
        macro_rules! live {
            ($field:ident) => {
                live.insert(
                    stringify!($field).into(),
                    s.$field.iter().map(image).collect::<Result<Vec<_>>>()?,
                );
            };
        }
        live!(coverage);
        live!(devices);
        live!(slots);
        live!(receiver_status);
        live!(model_evidence);
        live!(containers);
        live!(preferences);
        live!(migration);
        live.insert("history_window".into(), vec![image(&head)?]);
        if seq != head.head_seq || rev != head.head_rev {
            return Err("retained history disagrees with snapshot".into());
        }
        Ok(Self {
            db,
            disk,
            _owner: owner,
            boot: boot.into(),
            id: id.into(),
            head,
            rows: live,
            history,
            pending_loss: Vec::new(),
            utc_deadline: None,
        })
    }
    /// The UTC witness expires independently of the writer lease.
    pub fn set_utc_deadline(&mut self, deadline: Option<u64>) {
        self.utc_deadline = deadline;
    }

    /// Row deadlines belong to the source, not to the writer clock.
    pub fn observation_evidence(&self) -> Evidence {
        Evidence {
            valid_until_ms: None,
            ..self.head.evidence.clone()
        }
    }

    pub fn head(&self) -> &HistoryWindow {
        &self.head
    }
    /// Recover the last verified activation from retained v1 history or a model
    /// row in its checkpoint. An empty, fully pruned stream carries no digest.
    pub fn last_catalogue_digest(&self) -> Option<&str> {
        for event in self
            .history
            .suffix
            .iter()
            .rev()
            .flat_map(|r| r.events.iter().rev())
        {
            if event.kind == EventKind::CatalogueActivated {
                return event.payload.detail.get("catalogue_digest")?.as_str();
            }
            if event.kind == EventKind::SourceInvalidated
                && event.source == Source::Host
                && event
                    .payload
                    .detail
                    .get("covered_source")
                    .and_then(Value::as_str)
                    == Some("host")
            {
                return None;
            }
            for change in event
                .payload
                .changes
                .iter()
                .rev()
                .filter(|c| c.table == "model_evidence")
            {
                if let Some(row) = change.after.as_ref().or(change.before.as_ref()) {
                    return row.get("catalogue_digest")?.as_str();
                }
            }
        }
        self.history
            .base
            .payload
            .get("model_evidence")?
            .first()?
            .get("catalogue_digest")?
            .as_str()
    }

    pub fn current(&self) -> &BaseImages {
        &self.rows
    }
    pub fn running(&mut self, now: Stamp) -> Result<()> {
        self.flush_losses(now)?;
        self.lifecycle(Lifecycle::Running, now)
    }
    pub fn stop(mut self, now: Stamp) -> Result<()> {
        self.flush_losses(now)?;
        self.lifecycle(Lifecycle::Stopped, now)
    }
    fn lifecycle(&mut self, state: Lifecycle, now: Stamp) -> Result<()> {
        let (kind, reason) = match state {
            Lifecycle::Starting => (EventKind::WriterStart, "Writer starting"),
            Lifecycle::Running => (EventKind::InventoryComplete, "Writer running"),
            Lifecycle::Stopped => (EventKind::WriterStop, "Writer stopped"),
        };
        let seq = advance(self.head.head_seq)?;
        let interrupted = state == Lifecycle::Starting
            && self.head.head_seq != 0
            && self.head.lifecycle != Lifecycle::Stopped;
        let mut coverage = self.coverage_row(Source::Writer)?;
        if interrupted {
            Self::open_gap(&mut coverage, seq);
        }
        if state == Lifecycle::Starting
            || (state == Lifecycle::Running && coverage.coverage_state == CoverageState::Lost)
        {
            coverage.epoch = advance(coverage.epoch)?;
        }
        coverage.coverage_state = match state {
            Lifecycle::Starting => CoverageState::Starting,
            Lifecycle::Running => CoverageState::Observing,
            Lifecycle::Stopped => CoverageState::Lost,
        };
        if state == Lifecycle::Running
            && let Some((_, end @ None)) = coverage.gaps.last_mut()
        {
            *end = Some(seq - 1);
        }
        coverage.last_positive_ms = (state == Lifecycle::Running).then_some(now.ms);
        coverage.deadline_ms = Some(now.ms.saturating_add(LEASE_MS));
        let epoch = coverage.epoch;
        let mut changes = vec![Mutation::Put(Box::new(Row::Coverage(coverage)))];
        if interrupted {
            // A blocked writer cannot leave a final marker. The start event is
            // the first durable boundary at which the new incarnation can say so.
            for source in [Source::Host, Source::Containers, Source::Engine] {
                let row = self.lost_coverage(source, seq, now)?;
                changes.push(Mutation::Put(Box::new(Row::Coverage(row))));
            }
        }
        let obs = Observation {
            kind,
            source: Source::Writer,
            method: Method::Event,
            time: now,
            reason: reason.into(),
            detail: image(&json!({"covered_source":"writer","epoch":epoch}))?,
            changes,
        };
        self.commit(&[obs], Some(state), now)
    }
    /// Commit each slice immediately. An error leaves the failing batch unchanged;
    /// the caller can use the durable head to identify previously completed batches.
    pub fn publish(&mut self, items: &[Observation], now: Stamp) -> Result<()> {
        self.flush_losses(now)?;
        for batch in items.chunks(BATCH_RECORDS) {
            let records = observation::coalesce(batch)?;
            if let Err(error) = self.commit(&records, None, now) {
                if error.is::<rusqlite::Error>() || error.is::<std::io::Error>() {
                    for obs in batch {
                        if !self.pending_loss.contains(&obs.source) {
                            self.pending_loss.push(obs.source);
                        }
                    }
                    // The storage fault may still be active. Keep the notice for the next commit.
                    if !wal_budget_blocked(error.as_ref()) {
                        let _ = self.flush_losses(now);
                    }
                }
                return Err(error);
            }
        }
        Ok(())
    }
    /// Sources whose rows could not be durably published. A successful loss
    /// notice leaves them lost until a producer supplies positive evidence.
    pub fn pending_loss(&self) -> &[Source] {
        &self.pending_loss
    }
    fn flush_losses(&mut self, now: Stamp) -> Result<()> {
        if self.pending_loss.is_empty() {
            return Ok(());
        }
        self.commit_losses(
            &self.pending_loss.clone(),
            now,
            now,
            "Observation commit failed",
        )
    }
    fn coverage_row(&self, source: Source) -> Result<Coverage> {
        let name = serde_json::to_value(source)?;
        let old = self
            .rows
            .get("coverage")
            .into_iter()
            .flatten()
            .find(|r| r.get("covered_source") == Some(&name));
        let mut row: Coverage = match old {
            Some(row) => serde_json::from_value(serde_json::to_value(row)?)?,
            None => Coverage {
                evidence: self.observation_evidence(),
                covered_source: source,
                epoch: if source == Source::Writer { 0 } else { 1 },
                coverage_state: CoverageState::Starting,
                last_positive_ms: None,
                deadline_ms: None,
                gaps: vec![],
            },
        };
        if row.evidence.boot_id != self.boot || row.evidence.writer_id != self.id {
            row.last_positive_ms = None;
        }
        Ok(row)
    }
    fn open_gap(row: &mut Coverage, seq: u64) {
        if !row.gaps.last().is_some_and(|g| g.1.is_none()) {
            row.gaps.push((seq, None));
        }
    }
    fn lost_coverage(&self, source: Source, seq: u64, since: Stamp) -> Result<Coverage> {
        let mut row = self.coverage_row(source)?;
        row.coverage_state = CoverageState::Lost;
        row.deadline_ms = Some(since.ms);
        row.evidence.valid_until_ms = None;
        Self::open_gap(&mut row, seq);
        Ok(row)
    }
    /// Write the interruption before collecting or publishing fresh source facts.
    pub fn disclose_wal_gap(&mut self, since: Stamp, now: Stamp) -> Result<()> {
        // While blocked, avoid rebuilding a transaction that cannot commit.
        self.disk.before_commit(&self.db)?;
        self.commit_losses(
            &[
                Source::Writer,
                Source::Host,
                Source::Containers,
                Source::Engine,
            ],
            since,
            now,
            "Observation paused at WAL budget",
        )
    }
    fn commit_losses(
        &mut self,
        sources: &[Source],
        since: Stamp,
        now: Stamp,
        reason: &str,
    ) -> Result<()> {
        let mut notices = Vec::new();
        for (offset, source) in sources.iter().enumerate() {
            let seq = advance(self.head.head_seq + offset as u64)?;
            let coverage = self.lost_coverage(*source, seq, since)?;
            notices.push(Observation {
                kind: EventKind::SourceLost,
                source: Source::Writer,
                method: Method::Event,
                time: since,
                reason: reason.into(),
                detail: image(&json!({"covered_source":source,"epoch":coverage.epoch}))?,
                changes: vec![Mutation::Put(Box::new(Row::Coverage(coverage)))],
            });
        }
        self.commit(&notices, None, now)?;
        self.pending_loss.clear();
        Ok(())
    }
    fn commit(
        &mut self,
        batch: &[Observation],
        state: Option<Lifecycle>,
        now: Stamp,
    ) -> Result<()> {
        let mut rows = self.rows.clone();
        let mut head = self.head.clone();
        let mut count = if head.evidence.boot_id == self.boot {
            head.evidence.boot_count
        } else {
            0
        };
        head.head_rev = advance(head.head_rev)?;
        let mut events = Vec::new();
        for obs in batch {
            obs.check()?;
            if state.is_none() && matches!(obs.kind, EventKind::WriterStart | EventKind::WriterStop)
            {
                return Err("writer lifecycle is managed internally".into());
            }
            if obs.time.ms > now.ms {
                return Err("observation follows commit time".into());
            }
            head.head_seq = advance(head.head_seq)?;
            count = advance(count)?;
            let evidence = Evidence {
                revision: head.head_rev,
                boot_id: self.boot.clone(),
                writer_id: self.id.clone(),
                boot_count: count,
                source: obs.source,
                method: obs.method,
                observed_ms: obs.time.ms,
                observed_utc_ms: obs.time.utc_ms,
                utc_trusted: Flag(obs.time.utc_ms.is_some()),
                valid_until_ms: None,
                reason: obs.reason.clone(),
            };
            let mut changes = Vec::new();
            for mutation in &obs.changes {
                let (name, k, row) = match mutation {
                    Mutation::Put(row) => {
                        let (name, mut data) = row.parts()?;
                        let valid = data.get("valid_until_ms").cloned();
                        data.extend(image(&evidence)?);
                        if let Some(v) = valid {
                            data.insert("valid_until_ms".into(), v);
                        }
                        validate_image(name, &data)?;
                        (name, key(name, &data)?, Some(data))
                    }
                    Mutation::ClearDeviceMatch {
                        boot_id,
                        attachment,
                    } => {
                        let device = rows["devices"]
                            .iter()
                            .find(|d| d["boot_id"] == *boot_id && d["attachment"] == *attachment)
                            .ok_or("cannot invalidate an absent device")?;
                        let mut row: Device =
                            serde_json::from_value(serde_json::to_value(device)?)?;
                        row.candidate_keys.clear();
                        row.eligibility = Eligibility::Unassigned;
                        row.slot = None;
                        row.kind = DeviceKind::Peripheral;
                        row.evidence.revision = head.head_rev;
                        row.evidence.reason =
                            "Last USB observation; catalogue classification invalidated".into();
                        (
                            "devices",
                            vec![json!(boot_id), json!(attachment)],
                            Some(image(&row)?),
                        )
                    }
                    Mutation::Delete { table, key }
                        if matches!(
                            *table,
                            "devices"
                                | "model_evidence"
                                | "slots"
                                | "receiver_status"
                                | "coverage"
                                | "containers"
                        ) =>
                    {
                        (*table, key.clone(), None)
                    }
                    _ => return Err("invalid deletion target".into()),
                };
                changes.push(replace(&mut rows, name, &k, row)?);
            }
            events.push(Event {
                stream_gen: head.stream_gen.clone(),
                seq: head.head_seq,
                revision: head.head_rev,
                boot_id: self.boot.clone(),
                boot_count: count,
                writer_id: self.id.clone(),
                source: obs.source,
                method: obs.method,
                observed_ms: obs.time.ms,
                observed_utc_ms: obs.time.utc_ms,
                utc_trusted: evidence.utc_trusted,
                kind: obs.kind,
                payload_version: 1,
                payload: EventPayload {
                    changes,
                    detail: obs.detail.clone(),
                },
                reason: obs.reason.clone(),
            });
            head.evidence = evidence;
        }
        head.evidence.source = Source::Writer;
        head.evidence.observed_ms = now.ms;
        head.evidence.observed_utc_ms = now.utc_ms;
        head.evidence.utc_trusted = Flag(now.utc_ms.is_some());
        head.evidence.valid_until_ms = now.utc_ms.and(self.utc_deadline);
        if let Some(s) = state {
            head.lifecycle = s;
            head.lease_until_ms = now.ms.saturating_add(LEASE_MS);
        } else {
            head.evidence.reason.clone_from(&self.head.evidence.reason);
            head.evidence.method = self.head.evidence.method;
        }
        let k = vec![json!(head.stream_gen)];
        let change = replace(&mut rows, "history_window", &k, Some(image(&head)?))?;
        events
            .last_mut()
            .ok_or("empty commit")?
            .payload
            .changes
            .push(change);
        let (base, retired, bytes) =
            self.history
                .plan(now, &rows, &mut head, &mut events, self.disk.image_budget)?;
        rows.insert("history_window".into(), vec![image(&head)?]);
        self.disk.before_commit(&self.db)?;
        let tx = self.db.transaction()?;
        for e in &events {
            for ch in &e.payload.changes {
                if let Some(row) = &ch.after {
                    save(&tx, &ch.table, row)?
                } else {
                    remove(&tx, &ch.table, &ch.key)?
                }
            }
            save(&tx, "events", &image(e)?)?;
        }
        if let Some(base) = &base {
            save(&tx, "replay_base", &image(base)?)?;
            let stored: String = tx.query_row(
                "SELECT payload FROM replay_base WHERE stream_gen=?1 AND floor_rev=?2",
                (&base.stream_gen, i64::try_from(base.floor_rev)?),
                |r| r.get(0),
            )?;
            if serde_json::from_str::<BaseImages>(&stored)? != base.payload {
                return Err("checkpoint verification failed".into());
            }
            tx.execute(
                "DELETE FROM replay_base WHERE stream_gen=?1 AND floor_rev<?2",
                (&base.stream_gen, i64::try_from(base.floor_rev)?),
            )?;
            tx.execute(
                "DELETE FROM events WHERE stream_gen=?1 AND seq<=?2",
                (&base.stream_gen, i64::try_from(base.base_last_seq)?),
            )?;
        }
        tx.commit()?;
        if let Some(b) = base {
            self.history.base = b;
        }
        for old in self.history.suffix.drain(..retired) {
            self.history.suffix_bytes -= old.bytes
        }
        self.history.suffix.push_back(Revision { bytes, events });
        self.history.suffix_bytes += bytes;
        self.head = head;
        self.rows = rows;
        Ok(())
    }
}

#[cfg(test)]
mod fixtures;
#[cfg(test)]
mod writer_tests;

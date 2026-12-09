// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_core::store::*;
use brrd_hostd::{Mutation, Observation, Result, Row, Stamp, Writer};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
#[path = "report.rs"]
mod report;
#[path = "status_sources.rs"]
mod status_sources;
use status_sources::*;
pub(crate) use status_sources::{LinuxStatus, STATUS};

fn stored<T: DeserializeOwned>(w: &Writer, table: &str) -> Result<Vec<T>> {
    w.current()
        .get(table)
        .ok_or("missing state table")?
        .iter()
        .map(|r| Ok(serde_json::from_value(serde_json::to_value(r)?)?))
        .collect()
}
fn put(row: Row) -> Mutation {
    Mutation::Put(Box::new(row))
}
fn record(
    kind: EventKind,
    source: Source,
    method: Method,
    time: Stamp,
    reason: &str,
    detail: Value,
    changes: Vec<Mutation>,
) -> Result<Observation> {
    Ok(Observation {
        kind,
        source,
        method,
        time,
        reason: reason.into(),
        detail: serde_json::from_value(detail)?,
        changes,
    })
}
fn coverage(
    w: &Writer,
    source: Source,
    good: bool,
    method: Method,
    now: Stamp,
) -> Result<Observation> {
    let evidence = w.head().evidence.clone();
    let mut row = stored::<Coverage>(w, "coverage")?
        .into_iter()
        .find(|r| r.covered_source == source)
        .unwrap_or(Coverage {
            evidence: evidence.clone(),
            covered_source: source,
            epoch: 0,
            coverage_state: CoverageState::Starting,
            last_positive_ms: None,
            deadline_ms: None,
            gaps: vec![],
        });
    let new_epoch = row.evidence.writer_id != evidence.writer_id
        || row.coverage_state != CoverageState::Observing;
    if row.evidence.boot_id != evidence.boot_id || row.evidence.writer_id != evidence.writer_id {
        row.last_positive_ms = None;
    }
    let seq = w
        .head()
        .head_seq
        .checked_add(1)
        .ok_or("sequence exhausted")?;
    let kind = if good {
        if new_epoch {
            row.epoch = row.epoch.checked_add(1).ok_or("epoch exhausted")?;
        }
        if let Some((_, end @ None)) = row.gaps.last_mut() {
            *end = Some(seq - 1);
        }
        row.last_positive_ms = Some(now.ms);
        row.deadline_ms = Some(now.ms.saturating_add(LEASE_MS));
        row.coverage_state = CoverageState::Observing;
        if new_epoch {
            EventKind::SourceRecovered
        } else {
            EventKind::InventoryComplete
        }
    } else {
        if !row.gaps.last().is_some_and(|g| g.1.is_none()) {
            row.gaps.push((seq, None));
        }
        row.deadline_ms = Some(now.ms);
        row.coverage_state = CoverageState::Lost;
        EventKind::SourceLost
    };
    record(
        kind,
        source,
        method,
        now,
        if good {
            "Source observed"
        } else {
            "Observation unavailable"
        },
        json!({"covered_source":source,"epoch":row.epoch}),
        vec![put(Row::Coverage(row))],
    )
}

pub(crate) fn import(
    w: &mut Writer,
    src: &mut impl StatusSources,
    method: Method,
    now: Stamp,
) -> Result<()> {
    let reading = src
        .report()
        .and_then(|b| report::parse(&b, w.head().evidence.clone(), now));
    let mut events = vec![coverage(w, Source::Engine, reading.is_ok(), method, now)?];
    if let Ok(mut r) = reading {
        let old = stored::<ReceiverStatus>(w, "receiver_status")?
            .into_iter()
            .find(|s| s.binding_gen == 0);
        let frozen = old.as_ref().is_some_and(|old| {
            old.evidence.boot_id == w.head().evidence.boot_id
                && old.sample_utc_ms.is_some()
                && old.sample_utc_ms == r.sample_utc_ms
                && old.report_utc_ms < r.report_utc_ms
        });
        let reason = if frozen {
            "Measurements have not advanced since the last successful sample"
        } else {
            "Engine report; receiver unconfirmed"
        };
        // A repeated read retains the original import time and provenance.
        if let Some(old) = old.as_ref()
            && old.evidence.writer_id == w.head().evidence.writer_id
        {
            r.import_ms = old.import_ms;
            r.evidence = old.evidence.clone();
            if *old == r {
                return w.publish(&events, now);
            }
        }
        r.import_ms = now.ms;
        events.push(record(
            EventKind::GpsStatus,
            Source::Engine,
            method,
            now,
            reason,
            json!({"covered_source":"engine"}),
            vec![put(Row::Receiver(r))],
        )?);
    }
    w.publish(&events, now)
}

pub(crate) fn units(
    w: &mut Writer,
    src: &mut impl StatusSources,
    method: Method,
    now: Stamp,
) -> Result<Option<Unit>> {
    let mut changes = Vec::new();
    let mut engine = None;
    let mut observed = false;
    for name in [ContainerName::Engine, ContainerName::Brrdhouse] {
        let unit = src.unit(name).ok();
        observed |= unit.is_some();
        let mut evidence = w.head().evidence.clone();
        evidence.valid_until_ms = None;
        let row = Container {
            evidence,
            name,
            runtime: unit.as_ref().map_or(Runtime::Unknown, |u| u.runtime),
            invocation: unit.as_ref().and_then(|u| u.invocation.clone()),
            health: None,
            transition_ms: unit.as_ref().and_then(|u| u.transition_ms),
            exit_cause: unit.as_ref().and_then(|u| u.cause.clone()),
        };
        changes.push(record(
            EventKind::ContainerStatus,
            Source::Containers,
            method,
            now,
            if unit.is_some() {
                "Supervised unit observed"
            } else {
                "Unit observation unavailable"
            },
            json!({"covered_source":"containers"}),
            vec![put(Row::Container(row))],
        )?);
        if name == ContainerName::Engine {
            engine = unit;
        }
    }
    changes.insert(0, coverage(w, Source::Containers, observed, method, now)?);
    w.publish(&changes, now)?;
    Ok(engine)
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;

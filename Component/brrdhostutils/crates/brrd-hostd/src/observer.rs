// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_core::store::*;
use brrd_hostd::{Mutation, Observation, Result, Row, Stamp, Writer};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
#[path = "catalogue.rs"]
mod catalogue;
pub(crate) use catalogue::{Catalogue, activate};
#[path = "inventory.rs"]
mod inventory;
#[path = "linux_usb.rs"]
mod linux_usb;
#[path = "mapping.rs"]
mod mapping;
#[path = "report.rs"]
mod report;
#[path = "status_sources.rs"]
mod status_sources;
use status_sources::*;
pub(crate) use status_sources::{LinuxStatus, STATUS, console_uid};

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
    let evidence = w.observation_evidence();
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

fn reconciling_change(
    source: Source,
    table: &str,
    key: Value,
    old: &Evidence,
    now: Stamp,
) -> Value {
    json!({"covered_source":source,"affected_table":table,"affected_key":[key],"since_ms":old.observed_ms,"confirmed_ms":now.ms})
}

const STALE_POSITION: &str = "engine reports stale position";

// Compare only the facts imported by report::parse. The host can compute a
// different expiry for the same input when its clock witness changes.
fn same_report(old: &ReceiverStatus, new: &ReceiverStatus, stale_position: bool) -> bool {
    old.binding_gen == new.binding_gen
        && old.engine_invocation == new.engine_invocation
        && old.report_utc_ms == new.report_utc_ms
        && old.sample_utc_ms == new.sample_utc_ms
        && old.interval_s == new.interval_s
        && old.sensor_state == new.sensor_state
        && old.fix_quality == new.fix_quality
        && old.satellites_used == new.satellites_used
        && old.hdop == new.hdop
        && old.error_count == new.error_count
        && old.rating == new.rating
        && old.clock_trusted == new.clock_trusted
        && old.cleared == new.cleared
        && old.per_system == new.per_system
        && old.evidence.reason.contains(STALE_POSITION) == stale_position
}

pub(crate) fn import(
    w: &mut Writer,
    src: &mut impl StatusSources,
    method: Method,
    clock: impl Fn() -> Stamp,
) -> Result<()> {
    let bytes = src.report();
    let now = clock();
    let reading = bytes.and_then(|b| report::parse(&b, w.observation_evidence(), now));
    publish_report(w, reading, method, now)
}

fn publish_report(
    w: &mut Writer,
    reading: Result<(ReceiverStatus, bool)>,
    method: Method,
    now: Stamp,
) -> Result<()> {
    let mut events = vec![coverage(w, Source::Engine, reading.is_ok(), method, now)?];
    if let Ok((r, stale_position)) = reading {
        let old = stored::<ReceiverStatus>(w, "receiver_status")?
            .into_iter()
            .find(|s| s.binding_gen == 0);
        if let Some(prior) = &old
            && prior.evidence.writer_id == w.head().evidence.writer_id
            && prior.evidence.boot_id == w.head().evidence.boot_id
            && same_report(prior, &r, stale_position)
        {
            // Confirm the source without restamping or replacing its evidence.
            return w.publish(&events, now);
        }
        let frozen = old.as_ref().is_some_and(|old| {
            old.evidence.boot_id == w.head().evidence.boot_id
                && old.sample_utc_ms.is_some()
                && old.sample_utc_ms == r.sample_utc_ms
                && old.report_utc_ms < r.report_utc_ms
        });
        let mut reason = if frozen {
            "Measurements have not advanced since the last successful sample"
        } else {
            "Engine report; receiver unconfirmed"
        }
        .to_string();
        // A backwards correction can put an expired fix inside the age window.
        // Carry uncertainty with that sample, even if the report itself advances.
        if let Some(prior) = old.as_ref()
            && prior.evidence.boot_id == w.head().evidence.boot_id
            && prior.sample_utc_ms.is_some()
            && prior.sample_utc_ms == r.sample_utc_ms
            && prior
                .sample_age_ms(Clock {
                    boot: &w.head().evidence.boot_id,
                    ms: now.ms,
                    trusted_utc_ms: now.utc_ms,
                })
                .is_none()
        {
            reason.push_str("; ");
            reason.push_str(SAMPLE_CLOCK_GAP);
        }
        if stale_position {
            reason.push_str("; ");
            reason.push_str(STALE_POSITION);
        }
        if r.satellites_used == Some(0) || r.hdop == Some(0.0) {
            reason.push_str("; reported zero has uncertain validity");
        }
        let (kind, detail) = match old.as_ref() {
            Some(old)
                if method == Method::Reconcile
                    && old.evidence.writer_id == w.head().evidence.writer_id =>
            {
                (
                    EventKind::MissedEvent,
                    reconciling_change(
                        Source::Engine,
                        "receiver_status",
                        json!(r.binding_gen),
                        &old.evidence,
                        now,
                    ),
                )
            }
            _ => (EventKind::GpsStatus, json!({"covered_source":"engine"})),
        };
        events.push(record(
            kind,
            Source::Engine,
            method,
            now,
            &reason,
            detail,
            vec![put(Row::Receiver(r))],
        )?);
    }
    w.publish(&events, now)
}

pub(crate) fn units(
    w: &mut Writer,
    src: &mut impl StatusSources,
    methods: [Method; 2],
    clock: impl Fn() -> Stamp,
) -> Result<Option<Unit>> {
    let previous = stored::<Container>(w, "containers")?;
    let mut changes = Vec::new();
    let mut engine = None;
    let mut observed = false;
    for (name, method) in [ContainerName::Engine, ContainerName::Brrdhouse]
        .into_iter()
        .zip(methods)
    {
        let unit = src.unit(name).ok();
        let now = clock();
        observed |= unit.is_some();
        let mut evidence = w.observation_evidence();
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
        let prior = previous.iter().find(|c| c.name == name);
        let (kind, detail) = match prior {
            Some(old)
                if unit.is_some()
                    && old.evidence.writer_id == w.head().evidence.writer_id
                    && method == Method::Reconcile
                    && old.runtime != Runtime::Unknown
                    && (old.runtime != row.runtime || old.invocation != row.invocation) =>
            {
                (
                    EventKind::MissedEvent,
                    reconciling_change(
                        Source::Containers,
                        "containers",
                        json!(name),
                        &old.evidence,
                        now,
                    ),
                )
            }
            _ => (
                EventKind::ContainerStatus,
                json!({"covered_source":"containers"}),
            ),
        };
        changes.push(record(
            kind,
            Source::Containers,
            method,
            now,
            if unit.is_some() {
                "Supervised unit observed"
            } else {
                "Unit observation unavailable"
            },
            detail,
            vec![put(Row::Container(row))],
        )?);
        if name == ContainerName::Engine {
            engine = unit;
        }
    }
    let now = clock();
    changes.insert(
        0,
        coverage(
            w,
            Source::Containers,
            observed,
            if methods.contains(&Method::Event) {
                Method::Event
            } else {
                Method::Reconcile
            },
            now,
        )?,
    );
    w.publish(&changes, now)?;
    Ok(engine)
}

#[cfg(test)]
#[path = "observer_tests.rs"]
mod tests;

pub(crate) struct Host<'a> {
    inventory: inventory::Inventory<'a>,
    usb: linux_usb::LinuxUsb,
}
impl<'a> Host<'a> {
    pub(crate) fn new(catalogue: Catalogue<'a>) -> Self {
        Self {
            inventory: inventory::Inventory::new(catalogue),
            usb: Default::default(),
        }
    }

    pub(crate) fn observe(
        &mut self,
        w: &mut Writer,
        full: bool,
        now: impl Fn() -> Stamp,
    ) -> Result<bool> {
        self.inventory.observe(w, &mut self.usb, full, now)
    }
    pub(crate) fn mapping(
        &self,
        w: &mut Writer,
        engine: Option<&Unit>,
        method: Method,
        now: impl Fn() -> Stamp,
    ) -> Result<()> {
        mapping::project(
            w,
            self.inventory.catalogue.ok(),
            &mut mapping::Legacy,
            engine,
            method,
            now,
        )
    }
}

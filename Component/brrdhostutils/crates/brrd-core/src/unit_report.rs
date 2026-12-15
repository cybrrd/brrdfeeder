// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Human-readable observations for both local utilities. No discovery or writer connection.
use crate::{plain_label, store::*};
use rustix::time::{ClockId, clock_gettime};
use std::{
    fmt::Display,
    path::{Path, PathBuf},
};

pub enum UnitReport {
    Report(Vec<String>),
    Refused(Vec<String>),
}

impl UnitReport {
    pub fn into_lines(self) -> Vec<String> {
        match self {
            Self::Report(lines) | Self::Refused(lines) => lines,
        }
    }
}

pub fn read_local() -> UnitReport {
    let path = std::env::var_os("BRRD_STATE_DB")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/var/lib/brrd-hostd/state.db"));
    let snapshot = match Reader::open(&path).and_then(|mut r| r.snapshot()) {
        Ok(s) => s,
        Err(e) => return unavailable(&path, e),
    };
    let boot = match std::fs::read_to_string("/proc/sys/kernel/random/boot_id") {
        Ok(b) => b,
        Err(_) => return refused(&path, "cannot read the current boot identity"),
    };
    let now = clock_gettime(ClockId::Boottime);
    let ms = now.tv_sec as u64 * 1000 + now.tv_nsec as u64 / 1_000_000;
    // Advance a trusted same-boot witness using the suspend-aware clock. A
    // retained wall-clock reading from another boot cannot establish UTC now.
    let trusted_utc_ms = snapshot.history_window.first().and_then(|w| {
        let wall = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis()
            .try_into()
            .ok()?;
        trusted_now(&w.evidence, boot.trim(), ms, wall)
    });
    render(
        &snapshot,
        Clock {
            boot: boot.trim(),
            ms,
            trusted_utc_ms,
        },
    )
}

// The reader can run before the writer sees a step, or while it is stalled.
fn trusted_now(e: &Evidence, boot: &str, ms: u64, wall: i64) -> Option<i64> {
    if e.boot_id != boot || !e.utc_trusted.0 || ms > e.valid_until_ms? {
        return None;
    }
    let estimate = e
        .observed_utc_ms?
        .checked_add(ms.checked_sub(e.observed_ms)?.try_into().ok()?)?;
    (wall.abs_diff(estimate) <= UTC_STEP_MS).then_some(estimate)
}

/// Read a fresh transaction with a caller-supplied clock (e.g. a bench reader).
pub fn read_at(path: &Path, clock: Clock<'_>) -> UnitReport {
    match Reader::open(path).and_then(|mut r| r.snapshot()) {
        Ok(s) => render(&s, clock),
        Err(e) => unavailable(path, e),
    }
}

fn never_run() -> UnitReport {
    UnitReport::Report(vec![
        "Unit state: Store absent (observer has never run here)".into(),
        "Last writer witness: unknown".into(),
    ])
}

fn refused(path: &Path, reason: &str) -> UnitReport {
    UnitReport::Refused(vec![
        format!(
            "Unit state: Unavailable ({}): {reason}",
            plain_label(&path.to_string_lossy())
        ),
        "Last writer witness: unknown".into(),
    ])
}

fn unavailable(path: &Path, error: StoreError) -> UnitReport {
    use rusqlite::ErrorCode;
    use std::io::ErrorKind;

    let reason = match error {
        StoreError::Absent => return never_run(),
        StoreError::NotRegular => "the store path is not a regular file",
        StoreError::MissingWalSidecars => "required database sidecar files are missing",
        StoreError::Incompatible(_) => "unsupported store format or invalid contents",
        StoreError::Io(e) => match e.kind() {
            ErrorKind::PermissionDenied => "permission denied",
            ErrorKind::IsADirectory => "the store path is a directory",
            ErrorKind::NotADirectory => "a path component is not a directory",
            _ => "cannot read the store file",
        },
        StoreError::Sql(e) => match e.sqlite_error_code() {
            Some(ErrorCode::NotADatabase) => "not a database file",
            Some(ErrorCode::DatabaseCorrupt) => "the database is damaged",
            Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => "the database is busy",
            Some(ErrorCode::CannotOpen) => "cannot open the database or its sidecar files",
            _ => "cannot read the stored observations",
        },
    };
    refused(path, reason)
}

fn value(v: Option<impl Display>) -> String {
    v.map(|v| v.to_string()).unwrap_or_else(|| "unknown".into())
}
fn age(ms: Option<u64>) -> String {
    ms.map(|t| format!("{} s", t / 1000))
        .unwrap_or_else(|| "unknown".into())
}

fn witness(lines: &mut Vec<String>, e: &Evidence, freshness: Freshness, clock: Clock<'_>) {
    lines.push(format!(
        "  {} | {:?} {:?} | age {} | revision {}",
        freshness.label(),
        e.source,
        e.method,
        age(e.age_ms(clock)),
        e.revision
    ));
    lines.push(format!(
        "  Observed {} ms on boot {} (counter {})",
        e.observed_ms, e.boot_id, e.boot_count
    ));
    lines.push(format!("  Reason: {}", e.reason));
}

fn render(s: &Snapshot, clock: Clock<'_>) -> UnitReport {
    let Some(w) = s.history_window.first() else {
        return never_run();
    };
    let status = s.writer_status(clock);
    let mut lines = vec![
        format!(
            "Unit state as of revision {} (stream {})",
            w.head_rev, w.stream_gen
        ),
        format!(
            "Writer: {:?} | stored {:?} | incarnation {}",
            status.state, w.lifecycle, w.evidence.writer_id
        ),
        format!(
            "Last writer witness: {} ms on boot {} | age {}",
            w.evidence.observed_ms,
            w.evidence.boot_id,
            age(w.evidence.age_ms(clock))
        ),
        format!("Lease deadline: {} ms on writer boot", w.lease_until_ms),
        format!(
            "History: revisions {} to {} | {} records retired | age {}",
            w.floor_rev,
            w.head_rev,
            w.retired_count,
            if s.history_age_verified(clock) {
                "verified"
            } else {
                "unverified"
            }
        ),
    ];
    lines.push(match active_catalogue(s) {
        Some(digest) => format!("Catalogue: {digest}"),
        None => "Catalogue: no verified catalogue".into(),
    });
    lines.push(format!("Read at {} ms on boot {}", clock.ms, clock.boot));
    match status.state {
        WriterState::Stopped => lines.push(format!(
            "Orderly stop at {} ms on writer boot",
            w.evidence.observed_ms
        )),
        WriterState::Expired => lines.push(format!(
            "Lease expired after {} ms on writer boot; stop time unknown",
            w.lease_until_ms
        )),
        WriterState::Running => lines.push("Running at last witness; lease unexpired".into()),
        _ => (),
    }
    coverage(&mut lines, s, clock);
    jobs(&mut lines, s, clock);
    inventory(&mut lines, s, clock);
    containers(&mut lines, s, clock);
    if s.receiver_status.is_empty() {
        lines.push("Engine GPS report: Unavailable | measurements unknown".into());
    }
    for r in &s.receiver_status {
        gps(&mut lines, s, r, clock);
    }
    for e in &s.events {
        lines.push(format!(
            "History r{} #{}: {:?} | {:?} {:?} | {} ms on {} | {}",
            e.revision, e.seq, e.kind, e.source, e.method, e.observed_ms, e.boot_id, e.reason
        ));
    }
    lines.iter_mut().for_each(|line| *line = plain_label(line));
    UnitReport::Report(lines)
}

// Use the activation or invalidation in this pinned snapshot, including when
// no devices are attached. After pruning, model changes or a checkpoint row
// can be the only remaining witness (the same boundary as the A4 writer).
fn active_catalogue(s: &Snapshot) -> Option<&str> {
    for event in s.events.iter().rev() {
        match event.kind {
            EventKind::CatalogueActivated => {
                return event.payload.detail.get("catalogue_digest")?.as_str();
            }
            EventKind::SourceInvalidated
                if event.source == Source::Host
                    && event.payload.detail.get("covered_source")?.as_str() == Some("host") =>
            {
                return None;
            }
            _ => {}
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
    s.replay_base
        .first()?
        .payload
        .get("model_evidence")?
        .first()?
        .get("catalogue_digest")?
        .as_str()
}

fn candidates(keys: &[String]) -> String {
    if keys.is_empty() {
        "(none)".into()
    } else {
        keys.join(", ")
    }
}

fn coverage(lines: &mut Vec<String>, s: &Snapshot, clock: Clock<'_>) {
    for source in [
        Source::Writer,
        Source::Host,
        Source::Containers,
        Source::Engine,
    ] {
        let Some(r) = s.coverage.iter().find(|r| r.covered_source == source) else {
            lines.push(format!("{source:?} coverage: Unavailable"));
            continue;
        };
        lines.push(format!(
            "{source:?} coverage: {:?} | epoch {} | last positive {} ms | deadline {} ms",
            r.coverage_state,
            r.epoch,
            value(r.last_positive_ms),
            value(r.deadline_ms)
        ));
        for (start, end) in &r.gaps {
            lines.push(format!(
                "  Coverage gap: sequences {start} to {}",
                end.map(|v| v.to_string()).unwrap_or_else(|| "open".into())
            ));
        }
        witness(
            lines,
            &r.evidence,
            s.coverage_freshness(source, clock),
            clock,
        );
    }
}

fn jobs(lines: &mut Vec<String>, s: &Snapshot, clock: Clock<'_>) {
    for (slot, job) in [
        (Slot::Wifi, "Wi-Fi Remote ID scanning"),
        (Slot::Bluetooth, "Bluetooth Remote ID scanning"),
        (Slot::Gps, "Position and time"),
    ] {
        let Some(r) = s.slots.iter().find(|r| r.slot == slot) else {
            lines.push(format!("{job}: Unavailable"));
            continue;
        };
        let scope = if r.implemented.0 {
            "covered"
        } else {
            "outside release coverage"
        };
        let fresh = s.slot_freshness(Some(r), clock);
        let fresh = if r.state == SlotState::Active
            && s.containers.iter().any(|c| {
                c.name == ContainerName::Engine
                    && c.evidence.boot_id == clock.boot
                    && matches!(c.runtime, Runtime::Stopped | Runtime::Failed)
                    && c.evidence.observed_ms >= r.evidence.observed_ms
            }) {
            Freshness::Stale
        } else {
            fresh
        };
        if slot == Slot::Gps
            && r.state == SlotState::Faulted
            && r.evidence.reason.starts_with(PENDING_BRIDGE)
        {
            if fresh == Freshness::Current {
                lines.push("Receiver present. Identification pending.".into());
            }
            lines.push(format!(
                "{job}: {} Pending ({scope}) — {PENDING_BRIDGE}",
                fresh.label()
            ));
        } else {
            lines.push(format!("{job}: {} {:?} ({scope})", fresh.label(), r.state));
        }
        witness(lines, &r.evidence, fresh, clock);
        lines.push(format!(
            "  Model: {} | attachment: {} | binding: {}",
            value(r.model_key.as_deref()),
            value(r.attachment),
            value(r.binding_gen)
        ));
        let mapping =
            if r.selection == Selection::None && r.evidence.reason.contains(MAPPING_UNKNOWN) {
                "Unknown".into()
            } else {
                format!("{:?}", r.selection)
            };
        lines.push(format!(
            "  Mapping: {} | generation {} | transport {}",
            mapping,
            value(r.mapped_gen),
            value(r.transport_ref.as_deref())
        ));
        let use_state = if fresh == Freshness::Current
            && r.state == SlotState::Active
            && r.binding_gen.is_some()
            && r.engine_gen == r.binding_gen
        {
            "confirmed"
        } else {
            "unconfirmed"
        };
        lines.push(format!(
            "  Engine use: {use_state} | witnessed generation {}",
            value(r.engine_gen)
        ));
        if let Some(action) = &r.next_action {
            lines.push(format!("  Next action: {action}"));
        }
    }
}

fn inventory(lines: &mut Vec<String>, s: &Snapshot, clock: Clock<'_>) {
    if s.devices.is_empty() {
        lines.push(
            if s.coverage_freshness(Source::Host, clock) == Freshness::Current {
                "Inventory: no devices observed".into()
            } else {
                "Inventory: no retained devices; current presence unknown".into()
            },
        );
    }
    let catalogued: std::collections::BTreeSet<_> = s
        .model_evidence
        .iter()
        .map(|model| (&model.evidence.boot_id, model.attachment))
        .collect();
    for d in &s.devices {
        let fresh = s.row_freshness(Some(&d.evidence), clock);
        lines.push(format!(
            "Attachment {}: {} {:?} present | {:?} | port owner: {:?}",
            d.attachment,
            fresh.label(),
            d.kind,
            d.bus,
            d.owner
        ));
        witness(lines, &d.evidence, fresh, clock);
        lines.push(format!(
            "  Candidates: {} | eligibility: {:?}",
            candidates(&d.candidate_keys),
            d.eligibility
        ));
        if d.eligibility == Eligibility::Pending
            && !catalogued.contains(&(&d.evidence.boot_id, d.attachment))
        {
            for key in &d.candidate_keys {
                lines.push(format!("  Unconfirmed {key} candidate"));
            }
        }
        for (k, v) in &d.details {
            lines.push(format!("  {k}: {v}"));
        }
    }
    for r in &s.model_evidence {
        lines.push(format!(
            "Model evidence for attachment {}: {} ({:?})",
            r.attachment,
            candidates(&r.candidate_keys),
            r.eligibility
        ));
        if r.eligibility == Eligibility::Pending && r.candidate_keys.iter().any(|k| k == "RBM-0008")
        {
            lines.push("  Unconfirmed RBM-0008 candidate".into());
        }
        for (k, v) in &r.match_inputs {
            lines.push(format!("  {k}: {v}"));
        }
        witness(
            lines,
            &r.evidence,
            s.row_freshness(Some(&r.evidence), clock),
            clock,
        );
    }
}

fn containers(lines: &mut Vec<String>, s: &Snapshot, clock: Clock<'_>) {
    for name in [ContainerName::Engine, ContainerName::Brrdhouse] {
        if let Some(c) = s.containers.iter().find(|c| c.name == name) {
            let fresh = s.row_freshness(Some(&c.evidence), clock);
            lines.push(format!(
                "{name:?} container: {} {:?} | invocation {}",
                fresh.label(),
                c.runtime,
                value(c.invocation.as_deref())
            ));
            lines.push(format!(
                "  Health: {} | transition {} ms | exit cause: {}",
                value(c.health.map(|h| format!("{h:?}"))),
                value(c.transition_ms),
                value(c.exit_cause.as_deref())
            ));
            witness(lines, &c.evidence, fresh, clock);
        } else {
            lines.push(format!("{name:?} container: Unavailable"));
        }
    }
}

fn gps(lines: &mut Vec<String>, s: &Snapshot, r: &ReceiverStatus, clock: Clock<'_>) {
    let attribution = if r.binding_gen == 0 {
        "receiver unconfirmed".into()
    } else {
        format!("reported binding {}", r.binding_gen)
    };
    lines.push(format!(
        "Engine GPS report: {attribution} | invocation {}",
        value(r.engine_invocation.as_deref())
    ));
    witness(
        lines,
        &r.evidence,
        s.receiver_freshness(Some(r), true, false, clock),
        clock,
    );
    lines.push(format!(
        "  Report UTC ms: {} | source age {}",
        value(r.report_utc_ms),
        age(r.report_age_ms(clock))
    ));
    lines.push(format!(
        "  Sample UTC ms: {} | sample age {}",
        value(r.sample_utc_ms),
        age(r.sample_age_ms(clock))
    ));
    lines.push(format!(
        "  Imported at {} ms on {}",
        r.import_ms, r.evidence.boot_id
    ));
    let freshness = |present, sample| s.receiver_freshness(Some(r), present, sample, clock);
    if let Some(sample) = r.sample_utc_ms
        && freshness(true, false) == Freshness::Current
        && freshness(true, true) == Freshness::Stale
        && r.report_utc_ms.is_some_and(|t| t > sample)
    {
        lines.push(format!(
            "  Stale position. Measurements have not advanced since {sample} UTC ms"
        ));
    }
    let mut field = |name, v: Option<String>, sample| {
        let label = freshness(v.is_some(), sample).label();
        lines.push(format!("  {name}: {label} {}", value(v)));
    };
    field(
        "Sensor state",
        r.sensor_state.map(|x| format!("{x:?}")),
        false,
    );
    field("Fix quality", r.fix_quality.map(|x| x.to_string()), true);
    field(
        "Satellites used",
        r.satellites_used.map(|x| x.to_string()),
        true,
    );
    field("HDOP", r.hdop.map(|x| x.to_string()), true);
    field("Rating", r.rating.map(|x| format!("{x:?}")), true);
    field(
        "Engine clearance",
        r.cleared.map(|v| v.0.to_string()),
        false,
    );
    field(
        "Clock trusted",
        r.clock_trusted.map(|v| v.0.to_string()),
        false,
    );
    field("Error count", r.error_count.map(|v| v.to_string()), false);
    field(
        "Per constellation",
        r.per_system.as_ref().map(|v| format!("{v:?}")),
        true,
    );
    if r.satellites_used == Some(0) || r.hdop == Some(0.0) {
        lines.push("  Engine-reported zero; validity uncertain".into());
    }
}

#[cfg(test)]
mod clock_tests {
    use super::*;

    #[test]
    fn reader_requires_a_live_same_boot_utc_witness() {
        let mut e = Evidence {
            revision: 1,
            boot_id: "B".into(),
            writer_id: "W".into(),
            boot_count: 1,
            source: Source::Writer,
            method: Method::Event,
            observed_ms: 100,
            observed_utc_ms: Some(10000),
            utc_trusted: Flag(true),
            valid_until_ms: Some(200),
            reason: "clock check".into(),
        };
        assert_eq!(trusted_now(&e, "B", 200, 10100), Some(10100));
        for (boot, ms, wall) in [
            ("C", 200, 10100),
            ("B", 201, 10101),
            ("B", 99, 9999),
            ("B", 200, 5000),
            ("B", 200, 20000),
        ] {
            assert_eq!(trusted_now(&e, boot, ms, wall), None);
        }
        e.valid_until_ms = None;
        assert_eq!(trusted_now(&e, "B", 200, 10100), None);
    }
}

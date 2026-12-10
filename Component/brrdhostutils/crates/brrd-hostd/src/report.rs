// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use serde::Deserialize;
use std::{fs::OpenOptions, io::Read, os::unix::fs::OpenOptionsExt, path::Path};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};

const MAX_REPORT: u64 = 1024 * 1024;

#[derive(Deserialize)]
struct Envelope {
    schema_version: u32,
    written_at: String,
    status_interval_secs: u64,
    heartbeat: Heartbeat,
    #[serde(rename = "inventory")]
    _inventory: Section,
    #[serde(rename = "links")]
    _links: Section,
}
#[derive(Deserialize)]
struct Section {}
#[derive(Deserialize)]
struct Heartbeat {
    gps: Option<Vitals>,
    os_clock_trusted: Option<bool>,
    position_status: Option<PositionStatus>,
}
#[derive(Deserialize)]
struct PositionStatus {
    state: String,
}
#[derive(Default, Deserialize)]
struct Vitals {
    state: Option<SensorState>,
    last_reading_ms: Option<i64>,
    fix_quality: Option<u8>,
    sat_count: Option<u8>,
    hdop: Option<f64>,
    error_count: Option<u64>,
}

pub(super) fn read_regular(path: &Path, cap: u64) -> Result<Vec<u8>> {
    // Pin the inode without opening a device, even across atomic replacement.
    let handle = OpenOptions::new()
        .read(true)
        .custom_flags((rustix::fs::OFlags::PATH | rustix::fs::OFlags::NOFOLLOW).bits() as i32)
        .open(path)?;
    if !handle.metadata()?.is_file() {
        return Err("expected a regular file".into());
    }
    use std::os::fd::AsRawFd;
    let file = std::fs::File::open(format!("/proc/self/fd/{}", handle.as_raw_fd()))?;
    let mut bytes = Vec::new();
    file.take(cap + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > cap {
        return Err("file exceeds observation limit".into());
    }
    Ok(bytes)
}
pub(super) fn read_status(path: &Path) -> Result<Vec<u8>> {
    // Reject devices and FIFOs before opening; NOFOLLOW also rejects a substituted symlink.
    if !std::fs::symlink_metadata(path)?.is_file() {
        return Err("invalid status file type".into());
    }
    read_regular(path, MAX_REPORT)
}

pub(super) fn parse(
    bytes: &[u8],
    evidence: Evidence,
    now: Stamp,
) -> Result<(ReceiverStatus, bool)> {
    // Never forward parser diagnostics: a foreign value could carry position or a credential.
    let parsed = || -> Option<(ReceiverStatus, bool)> {
        if bytes.len() as u64 > MAX_REPORT {
            return None;
        }
        let envelope: Envelope = serde_json::from_slice(bytes).ok()?;
        let report: i64 = (OffsetDateTime::parse(&envelope.written_at, &Rfc3339)
            .ok()?
            .unix_timestamp_nanos()
            / 1_000_000)
            .try_into()
            .ok()?;
        let interval = envelope.status_interval_secs;
        let span = interval.checked_mul(1000 * REPORT_INTERVALS)?;
        let gps = envelope.heartbeat.gps.unwrap_or_default();
        if envelope.schema_version != 1
            || interval == 0
            || span > i64::MAX as u64
            || report < 0
            || now.utc_ms.is_some_and(|t| report > t)
            || gps.last_reading_ms.is_some_and(|t| t < 0 || t > report)
            || gps.error_count.is_some_and(|n| n > i64::MAX as u64)
            || gps.hdop.is_some_and(|v| v < 0.0)
        {
            return None;
        }
        let stale_position = envelope
            .heartbeat
            .position_status
            .as_ref()
            .is_some_and(|p| p.state == "stale");
        let mut evidence = evidence;
        evidence.valid_until_ms = match (now.utc_ms, envelope.heartbeat.os_clock_trusted) {
            (Some(t), trust) if trust != Some(false) => {
                let age = u64::try_from(t.checked_sub(report)?).ok()?;
                Some(if age <= span {
                    now.ms.saturating_add(span - age)
                } else {
                    now.ms.saturating_sub(age - span)
                })
            }
            _ => Some(now.ms.saturating_sub(1)),
        };
        Some((
            ReceiverStatus {
                evidence,
                binding_gen: 0,
                engine_invocation: None,
                report_utc_ms: Some(report),
                sample_utc_ms: gps.last_reading_ms,
                import_ms: now.ms,
                interval_s: Some(interval),
                sensor_state: gps.state,
                fix_quality: gps.fix_quality.map(u64::from),
                satellites_used: gps.sat_count.map(u64::from),
                hdop: gps.hdop,
                error_count: gps.error_count,
                rating: None,
                clock_trusted: envelope.heartbeat.os_clock_trusted.map(Flag),
                cleared: None,
                per_system: None,
            },
            stale_position,
        ))
    };
    parsed().ok_or_else(|| "invalid engine status".into())
}

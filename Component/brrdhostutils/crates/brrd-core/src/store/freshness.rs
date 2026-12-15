// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
#[derive(Debug, Clone, Copy)]
pub struct Clock<'a> {
    pub boot: &'a str,
    pub ms: u64,
    pub trusted_utc_ms: Option<i64>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WriterState {
    Starting,
    Running,
    Stopped,
    Expired,
    PreviousBoot,
    Rebuilding,
    Unavailable,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WriterStatus<'a> {
    pub state: WriterState,
    pub last_witness: Option<&'a Evidence>,
    pub since_ms: Option<u64>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Freshness {
    Current,
    Stale,
    Unavailable,
}
impl Freshness {
    pub fn label(self) -> &'static str {
        match self {
            Self::Current => "Current",
            Self::Stale => "Last known",
            Self::Unavailable => "Unavailable",
        }
    }
}
impl Evidence {
    pub fn age_ms(&self, clock: Clock<'_>) -> Option<u64> {
        if self.boot_id == clock.boot {
            return clock.ms.checked_sub(self.observed_ms);
        }
        if !self.utc_trusted.0 {
            return None;
        }
        utc_age(clock, self.observed_utc_ms)
    }
}
fn utc_age(clock: Clock<'_>, utc: Option<i64>) -> Option<u64> {
    u64::try_from(clock.trusted_utc_ms?.checked_sub(utc?)?).ok()
}
impl Snapshot {
    pub fn writer_status(&self, clock: Clock<'_>) -> WriterStatus<'_> {
        let Some(w) = self.history_window.first() else {
            return WriterStatus {
                state: WriterState::Unavailable,
                last_witness: None,
                since_ms: None,
            };
        };
        let state = if w.evidence.boot_id != clock.boot {
            WriterState::PreviousBoot
        } else if w.lifecycle == Lifecycle::Stopped {
            WriterState::Stopped
        } else if clock.ms > w.lease_until_ms {
            WriterState::Expired
        } else if w.lifecycle == Lifecycle::Starting {
            WriterState::Starting
        } else if w.replay_state == Replay::Rebuilding {
            WriterState::Rebuilding
        } else {
            WriterState::Running
        };
        WriterStatus {
            state,
            last_witness: Some(&w.evidence),
            since_ms: match state {
                WriterState::PreviousBoot => None,
                WriterState::Expired => Some(w.lease_until_ms),
                _ => Some(w.evidence.observed_ms),
            },
        }
    }
    fn confirmed(&self, e: &Evidence, clock: Clock<'_>) -> bool {
        self.history_window.first().is_some_and(|w| {
            w.evidence.writer_id == e.writer_id
                && e.boot_id == clock.boot
                && e.observed_ms <= clock.ms
                && e.valid_until_ms.is_none_or(|d| clock.ms <= d)
        })
    }
    fn observing(&self, source: Source, clock: Clock<'_>) -> bool {
        self.coverage.iter().any(|row| {
            row.covered_source == source
                && self.confirmed(&row.evidence, clock)
                && row.coverage_state == CoverageState::Observing
                && row.last_positive_ms.is_some_and(|t| t <= clock.ms)
                && row.deadline_ms.is_some_and(|d| clock.ms <= d)
        })
    }
    pub fn row_freshness(&self, row: Option<&Evidence>, clock: Clock<'_>) -> Freshness {
        let Some(e) = row else {
            return Freshness::Unavailable;
        };
        if self.writer_status(clock).state == WriterState::Running
            && self.confirmed(e, clock)
            && self.observing(e.source, clock)
        {
            Freshness::Current
        } else {
            Freshness::Stale
        }
    }
    /// The envelope and coverage describe their own status and have no recursive dependency.
    pub fn writer_freshness(&self, clock: Clock<'_>) -> Freshness {
        match self.writer_status(clock).state {
            WriterState::Unavailable => Freshness::Unavailable,
            WriterState::Running => Freshness::Current,
            _ => Freshness::Stale,
        }
    }
    pub fn coverage_freshness(&self, source: Source, clock: Clock<'_>) -> Freshness {
        if !self.coverage.iter().any(|r| r.covered_source == source) {
            return Freshness::Unavailable;
        }
        if self.writer_status(clock).state == WriterState::Running && self.observing(source, clock)
        {
            Freshness::Current
        } else {
            Freshness::Stale
        }
    }
    /// An unknown age in the retained interval remains visible after a boot change.
    pub fn history_age_verified(&self, clock: Clock<'_>) -> bool {
        self.events.iter().all(|e| {
            if e.boot_id == clock.boot {
                e.observed_ms <= clock.ms
            } else {
                e.utc_trusted.0 && utc_age(clock, e.observed_utc_ms).is_some()
            }
        })
    }
    pub fn slot_freshness(&self, row: Option<&SlotStatus>, clock: Clock<'_>) -> Freshness {
        if row.is_some_and(|r| r.state == SlotState::Active)
            && !self.observing(Source::Engine, clock)
        {
            return Freshness::Stale;
        }
        self.row_freshness(row.map(|r| &r.evidence), clock)
    }
    /// Pass the requested field's presence so a NULL never becomes last-known data.
    pub fn receiver_freshness(
        &self,
        row: Option<&ReceiverStatus>,
        field_present: bool,
        sample: bool,
        clock: Clock<'_>,
    ) -> Freshness {
        let Some(r) = row.filter(|_| field_present) else {
            return Freshness::Unavailable;
        };
        let limit = r
            .interval_s
            .filter(|&n| n > 0)
            .and_then(|n| n.checked_mul(1000 * REPORT_INTERVALS));
        let eligible = |age: Option<u64>| age.zip(limit).is_some_and(|(age, limit)| age <= limit);
        let exited = self.containers.iter().any(|c| {
            c.name == ContainerName::Engine
                && c.evidence.boot_id == clock.boot
                && (matches!(c.runtime, Runtime::Stopped | Runtime::Failed)
                    || matches!((&c.invocation,&r.engine_invocation),(Some(a),Some(b)) if a!=b))
        });
        if r.clock_trusted == Some(Flag(false))
            || exited
            || !eligible(r.report_age_ms(clock))
            || (sample && !eligible(r.sample_age_ms(clock)))
        {
            return Freshness::Stale;
        }
        self.row_freshness(Some(&r.evidence), clock)
    }
}
impl ReceiverStatus {
    // The writer may have recovered UTC since this report was imported.
    // Check continuity with the original observation, even on an unchanged
    // row. A small backwards offset must not buy the sample more time.
    fn source_age_ms(&self, clock: Clock<'_>, source: Option<i64>) -> Option<u64> {
        let e = &self.evidence;
        if !e.utc_trusted.0 {
            return None;
        }
        let age = utc_age(clock, source)?;
        if e.boot_id != clock.boot {
            return Some(age);
        }
        let elapsed = clock.ms.checked_sub(e.observed_ms)?;
        let projected = e.observed_utc_ms?.checked_add(elapsed.try_into().ok()?)?;
        if projected.abs_diff(clock.trusted_utc_ms?) > UTC_STEP_MS {
            return None;
        }
        let boot_age = u64::try_from(projected.checked_sub(source?)?).ok()?;
        Some(age.max(boot_age))
    }

    pub fn report_age_ms(&self, clock: Clock<'_>) -> Option<u64> {
        self.source_age_ms(clock, self.report_utc_ms)
    }
    pub fn sample_age_ms(&self, clock: Clock<'_>) -> Option<u64> {
        if self.evidence.reason.contains(SAMPLE_CLOCK_GAP) {
            return None;
        }
        self.source_age_ms(clock, self.sample_utc_ms)
    }
}

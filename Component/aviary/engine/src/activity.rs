// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Local-only RID observations. The radio threads do no file or network I/O.
//! Retain complete decoder output, never the receiver's private node envelope.
use cybrrd_rid_protocol::models::TelemetryData;
use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::Instant;

const RECENT: usize = 32;
const MAX_IDS: usize = 8192;
const DAY_MS: u64 = 86_400_000;

#[derive(Debug, Serialize, Clone)]
pub struct Detection {
    pub sequence: u64,
    heard_ms: u64,
    first_ms: u64,
    last_ms: u64,
    data: TelemetryData,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    sampled_boottime_secs: Option<u64>,
    pub detections_last_hour: u64,
    aircraft_today: Option<usize>,
    pub recent: Vec<Detection>,
}

#[derive(Default)]
struct History {
    sequence: u64,
    seconds: VecDeque<(u64, u64)>,
    day: u64,
    first_heard: HashMap<String, u64>,
    overflow: bool,
    recent: VecDeque<Detection>,
}

pub struct Activity {
    start: Instant,
    history: Mutex<History>,
}

impl Default for Activity {
    fn default() -> Self {
        Self {
            start: Instant::now(),
            history: Mutex::default(),
        }
    }
}

impl Activity {
    pub fn record(&self, data: &TelemetryData) {
        let mut history = self.history.lock().unwrap_or_else(|e| e.into_inner());
        history.record(
            data,
            crate::heartbeat::now_unix_ms(),
            self.start.elapsed().as_secs(),
        );
    }

    pub fn snapshot(&self) -> Snapshot {
        self.history
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .snapshot(
                crate::heartbeat::now_unix_ms(),
                self.start.elapsed().as_secs(),
            )
    }
}

impl History {
    fn advance(&mut self, ms: u64, second: u64) {
        // Count the most recent 3600 monotonic seconds even across a clock step.
        while self
            .seconds
            .front()
            .is_some_and(|(s, _)| second.saturating_sub(*s) >= 3600)
        {
            self.seconds.pop_front();
        }
        if self.day != ms / DAY_MS {
            self.day = ms / DAY_MS;
            self.first_heard.clear();
            self.overflow = false;
        }
    }

    fn record(&mut self, data: &TelemetryData, ms: u64, second: u64) {
        self.advance(ms, second);
        match self.seconds.back_mut() {
            Some((s, n)) if *s == second => *n += 1,
            _ => self.seconds.push_back((second, 1)),
        }
        let id = &data.drone_id;
        let mut first_ms = ms;
        // Neither a shared UNKNOWN label nor a rotating MAC identifies an aircraft.
        if !id.is_empty() && id != "UNKNOWN" {
            if let Some(first) = self.first_heard.get(id) {
                first_ms = *first;
                for row in &mut self.recent {
                    if row.heard_ms / DAY_MS == self.day && row.data.drone_id == *id {
                        row.last_ms = ms;
                    }
                }
            } else if self.first_heard.len() < MAX_IDS {
                self.first_heard.insert(id.clone(), ms);
            } else {
                self.overflow = true;
            }
        }
        self.sequence += 1;
        if self.recent.len() == RECENT {
            self.recent.pop_back();
        }
        self.recent.push_front(Detection {
            sequence: self.sequence,
            heard_ms: ms,
            first_ms,
            last_ms: ms,
            data: data.clone(),
        });
    }

    fn snapshot(&mut self, ms: u64, second: u64) -> Snapshot {
        self.advance(ms, second);
        Snapshot {
            sampled_boottime_secs: crate::memory::boottime(),
            detections_last_hour: self.seconds.iter().map(|(_, n)| n).sum(),
            aircraft_today: (!self.overflow).then_some(self.first_heard.len()),
            recent: self.recent.iter().cloned().collect(),
        }
    }
}

#[cfg(test)]
pub fn fixture(id: &str) -> TelemetryData {
    serde_json::from_value(serde_json::json!({
        "drone_id":id, "protocol":"ASTM_F3411_22a", "transport":"wifi_nan",
        "mac_address":"02:01:02:03:04:05","signal_rssi_dbm":-53
    }))
    .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn newest_first_full_fields_and_distinct_known_ids_only() {
        let mut history = History::default();
        let mut frame = fixture("ABC");
        frame.operator_id = Some("OP-17".into());
        frame.rx_channel = Some(11);
        history.record(&frame, 1000, 1);
        history.record(&fixture("UNKNOWN"), 2000, 2);
        history.record(&fixture("UNKNOWN"), 2500, 2);
        history.record(&fixture("ABC"), 3000, 3);
        let snapshot = history.snapshot(3000, 3);
        assert_eq!(snapshot.detections_last_hour, 4);
        assert_eq!(snapshot.aircraft_today, Some(1));
        assert_eq!(snapshot.recent[0].first_ms, 1000);
        assert_eq!(snapshot.recent[1].first_ms, 2500);
        assert_eq!(snapshot.recent[2].last_ms, 2000);
        assert_eq!(snapshot.recent[3].last_ms, 3000);
        assert_eq!(
            serde_json::to_value(&snapshot.recent[3].data).unwrap(),
            serde_json::to_value(frame).unwrap()
        );
        assert_eq!(history.snapshot(4000, 3601).detections_last_hour, 3);
        assert_eq!(history.snapshot(5000, 3603).detections_last_hour, 0);
    }

    #[test]
    fn bounds_and_utc_rollover_do_not_invent_aircraft() {
        let mut history = History::default();
        for n in 0..=MAX_IDS {
            history.record(&fixture(&n.to_string()), DAY_MS - 1, 0);
        }
        let full = history.snapshot(DAY_MS - 1, 0);
        assert_eq!(full.aircraft_today, None);
        assert_eq!(full.recent.len(), RECENT);
        assert_eq!(full.detections_last_hour, MAX_IDS as u64 + 1);
        assert_eq!(history.snapshot(DAY_MS, 1).aircraft_today, Some(0));
        history.record(&fixture("1"), DAY_MS, 1);
        let next = history.snapshot(DAY_MS, 1);
        assert_eq!(next.aircraft_today, Some(1));
        assert_eq!(next.recent[0].first_ms, DAY_MS);
        assert_eq!(next.detections_last_hour, MAX_IDS as u64 + 2);
    }
}

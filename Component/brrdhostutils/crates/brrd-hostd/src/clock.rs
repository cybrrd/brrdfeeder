// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 cyBRRD Corporation
use brrd_core::store::{LEASE_MS, UTC_STEP_MS};
use brrd_hostd::Stamp;
use rustix::time::{ClockId, clock_gettime};
use std::{cell::Cell, process::Command, sync::mpsc, thread, time::Duration};

const QUERY_SECS: u64 = 2;
const POLL_SECS: u64 = 10;

#[derive(Clone, Copy)]
struct Reading {
    ms: u64,
    wall: i64,
}
impl Reading {
    fn read() -> Self {
        let boot = clock_gettime(ClockId::Boottime);
        let wall = clock_gettime(ClockId::Realtime);
        Self {
            ms: boot.tv_sec as u64 * 1000 + boot.tv_nsec as u64 / 1_000_000,
            wall: wall
                .tv_sec
                .saturating_mul(1000)
                .saturating_add(wall.tv_nsec as i64 / 1_000_000),
        }
    }

    fn consistent(self, later: Self) -> bool {
        later.ms >= self.ms
            && later.wall >= 0
            && (i128::from(later.wall) - i128::from(self.wall) - i128::from(later.ms - self.ms))
                .unsigned_abs()
                <= u128::from(UTC_STEP_MS)
    }
}

fn positive(answer: std::io::Result<std::process::Output>) -> bool {
    answer.is_ok_and(|o| o.status.success() && o.stdout == b"b true\n")
}

fn synchronized() -> bool {
    // Bound the entire process, including bus connection and service activation.
    positive(
        Command::new("/usr/bin/timeout")
            .args([
                "--signal=KILL",
                &QUERY_SECS.to_string(),
                "/usr/bin/busctl",
                "--system",
                "get-property",
                "org.freedesktop.timedate1",
                "/org/freedesktop/timedate1",
                "org.freedesktop.timedate1",
                "NTPSynchronized",
            ])
            .output(),
    )
}

#[derive(Default)]
struct Trust {
    anchor: Cell<Option<Reading>>,
}

impl Trust {
    fn sample(&self, now: Reading) -> Stamp {
        let trusted = self
            .anchor
            .get()
            .is_some_and(|start| start.consistent(now) && now.ms - start.ms < LEASE_MS);
        if !trusted {
            self.anchor.set(None);
        }
        Stamp {
            ms: now.ms,
            utc_ms: trusted.then_some(now.wall),
        }
    }

    fn answer(&self, start: Reading, now: Reading, yes: bool) {
        let continuous = self.anchor.get().is_none_or(|prior| prior.consistent(now));
        self.anchor.set(
            (yes && continuous && start.consistent(now) && now.ms - start.ms <= QUERY_SECS * 1000)
                .then_some(start),
        );
    }
}

pub(crate) struct Clock {
    trust: Trust,
    replies: mpsc::Receiver<(Reading, bool)>,
}

impl Clock {
    pub(crate) fn start() -> Self {
        // A blocked bus never stalls inventory. No response can accumulate across boots.
        let (tx, replies) = mpsc::sync_channel(0);
        thread::spawn(move || {
            while tx.send((Reading::read(), synchronized())).is_ok() {
                thread::sleep(Duration::from_secs(POLL_SECS));
            }
        });
        Self {
            trust: Trust::default(),
            replies,
        }
    }

    pub(crate) fn now(&self) -> Stamp {
        self.trust.sample(Reading::read())
    }

    pub(crate) fn poll(&self) -> Option<u64> {
        match self.replies.try_recv() {
            Ok((start, yes)) => self.trust.answer(start, Reading::read(), yes),
            Err(mpsc::TryRecvError::Disconnected) => self.trust.anchor.set(None),
            Err(mpsc::TryRecvError::Empty) => {}
        }
        self.now();
        self.trust
            .anchor
            .get()
            .map(|r| r.ms.saturating_add(LEASE_MS - 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn strict_bus_answer() {
        use std::os::unix::process::ExitStatusExt;
        let answer = |status, bytes: &[u8]| {
            Ok(std::process::Output {
                status: std::process::ExitStatus::from_raw(status),
                stdout: bytes.to_vec(),
                stderr: vec![],
            })
        };
        assert!(positive(answer(0, b"b true\n")));
        for invalid in [
            answer(0, b"b false\n"),
            answer(0, b"true\n"),
            answer(0, b"b true\nextra"),
            answer(1 << 8, b"b true\n"),
            Err(std::io::ErrorKind::TimedOut.into()),
            Err(std::io::ErrorKind::NotFound.into()),
        ] {
            assert!(!positive(invalid));
        }
    }

    fn at(ms: u64) -> Reading {
        Reading {
            ms,
            wall: 1_000_000 + ms as i64,
        }
    }

    #[test]
    fn clock_starts_unknown_and_expires_even_without_a_reply() {
        let t = Trust::default();
        assert_eq!(t.sample(at(0)).utc_ms, None);
        t.answer(at(1), at(200), true);
        assert!(t.sample(at(LEASE_MS)).utc_ms.is_some());
        assert_eq!(t.sample(at(LEASE_MS + 1)).utc_ms, None);
        t.answer(at(0), at(QUERY_SECS * 1000 + 1), true);
        assert!(t.anchor.get().is_none());
        t.answer(at(2), at(3), true);
        t.answer(at(4), at(5), false);
        assert!(t.anchor.get().is_none());
    }

    #[test]
    fn jump_invalidates_current_and_inflight_answers() {
        for delta in [-5000, 5000] {
            let t = Trust::default();
            t.answer(at(100), at(110), true);
            let shifted = Reading {
                wall: at(400).wall + delta,
                ..at(400)
            };
            assert_eq!(t.sample(shifted).utc_ms, None);
            t.answer(at(300), shifted, true);
            assert_eq!(t.sample(shifted).utc_ms, None);
            t.answer(shifted, shifted, true);
            assert!(t.sample(shifted).utc_ms.is_some());
            assert_eq!(t.sample(at(0)).utc_ms, None);
        }
    }
}

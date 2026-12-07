// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use crate::fixtures::{Fixture, stamp};
use std::time::{Duration, Instant};
use tempfile::TempDir;

fn diagnostic(ms: u64) -> Result<Observation> {
    Ok(Observation {
        kind: EventKind::Rollup,
        source: Source::Host,
        method: Method::Reconcile,
        time: stamp(ms),
        reason: "Inventory confirmed".into(),
        detail: image(&json!({"start_ms":ms,"end_ms":ms,"count":8}))?,
        changes: vec![],
    })
}
#[test]
fn writer_lock_restart_and_boot_order() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("state");
    assert!(matches!(Reader::open(&path), Err(StoreError::Absent)));
    assert!(!path.exists());
    let mut w = Writer::open(&path, "B", "W", stamp(10), Limits::default())?;
    assert!(
        Writer::open(&path, "B", "W2", stamp(11), Limits::default()).is_err(),
        "second writer admitted"
    );
    w.running(stamp(12))?;
    let mut r = Reader::open(&path)?;
    let s = r.snapshot()?;
    assert_eq!(s.replay_base[0].floor_rev, 0);
    assert_eq!(s.replay_base[0].payload.len(), 9);
    drop(w);
    let clock = Clock {
        boot: "B",
        ms: LEASE_MS + 13,
        trusted_utc_ms: None,
    };
    let expired = s.writer_status(clock);
    assert_eq!(expired.state, WriterState::Expired);
    assert_eq!(expired.since_ms, Some(12 + LEASE_MS));
    assert_eq!(expired.last_witness.unwrap().observed_ms, 12);
    let previous = s.writer_status(Clock { boot: "C", ..clock });
    assert_eq!(previous.state, WriterState::PreviousBoot);
    assert_eq!(previous.since_ms, None);
    let w = Writer::open(&path, "B", "W2", stamp(20), Limits::default())?;
    assert_eq!(w.head().evidence.boot_count, 3);
    w.stop(stamp(30))?;
    let stopped = r.snapshot()?.writer_status(Clock { ms: 31, ..clock }).state;
    assert_eq!(stopped, WriterState::Stopped);
    let w = Writer::open(&path, "C", "W3", stamp(1), Limits::default())?;
    assert_eq!(w.head().evidence.boot_count, 1);
    assert_eq!(w.head().head_seq, 5);
    Ok(())
}
#[test]
fn short_transactions_preserve_burst_order_and_rollback() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("s");
    let mut w = Writer::open(&path, "B", "W", stamp(0), Limits::default())?;
    let start = Instant::now();
    w.publish(&[diagnostic(1)?], stamp(1))?;
    let mut reader = Reader::open(&path)?;
    assert_eq!(reader.snapshot()?.history_window[0].head_seq, 2);
    assert!(start.elapsed() <= Duration::from_millis(BATCH_MS));
    let burst = (2..35).map(diagnostic).collect::<Result<Vec<_>>>()?;
    let start = Instant::now();
    w.publish(&burst, stamp(35))?;
    let s = reader.snapshot()?;
    assert!(start.elapsed() <= Duration::from_millis(BATCH_MS));
    assert_eq!(s.events.len(), 35);
    assert_eq!(s.events.iter().filter(|e| e.revision == 3).count(), 32);
    assert_eq!(s.events.last().unwrap().seq, 35);
    assert_eq!(s.events.last().unwrap().revision, 4);
    let before = w.current().clone();
    w.db.execute_batch("CREATE TEMP TRIGGER fail_commit BEFORE INSERT ON events BEGIN SELECT RAISE(ABORT,'injected commit failure'); END;")?;
    assert!(w.publish(&[diagnostic(40)?], stamp(40)).is_err());
    assert_eq!(&before, w.current());
    assert_eq!(reader.snapshot()?.history_window[0].head_rev, 4);
    Ok(())
}
#[test]
fn pruning_retires_whole_revisions_and_preserves_current_rows() -> Result<()> {
    for (limits, step) in [
        (
            Limits {
                bytes: 14_000,
                age_s: 9999,
            },
            1,
        ),
        (
            Limits {
                bytes: HISTORY_BYTES,
                age_s: 1,
            },
            800,
        ),
    ] {
        let dir = TempDir::new()?;
        let path = dir.path().join("s");
        let mut w = Writer::open(&path, "B", "W", stamp(0), limits)?;
        for i in 1..20 {
            let t = i * step;
            w.publish(&[diagnostic(t)?, diagnostic(t)?], stamp(t))?;
        }
        let s = Reader::open(&path)?.snapshot()?;
        let h = &s.history_window[0];
        assert!(h.floor_rev > 0, "history unbounded");
        assert!(h.floor_rev < h.head_rev);
        assert_eq!(s.events.first().unwrap().seq, h.base_last_seq + 1);
        assert_eq!(h.retired_count, h.base_last_seq);
        assert_eq!(s.replay_base[0].floor_rev, h.floor_rev);
        assert_eq!(
            s.events.iter().filter(|e| e.revision == h.head_rev).count(),
            2
        );
        let mut rebuilt = s.replay_base[0].payload.clone();
        for e in &s.events {
            apply(&mut rebuilt, e)?;
        }
        assert_eq!(&rebuilt, w.current());
        assert!(encoded_size(&s.events)? + encoded_size(&s.replay_base)? < limits.bytes);
        drop(w);
        let w = Writer::open(&path, "B", "W2", stamp(20 * step), limits)?;
        assert_eq!(w.head().head_rev, h.head_rev + 1);
    }
    Ok(())
}
#[test]
fn failed_pass_and_missed_removal_publish_provenance() -> Result<()> {
    let f = Fixture::new()?;
    let mut w = Writer::open(&f.path, "B", "W2", stamp(11000), Limits::default())?;
    w.running(stamp(11001))?;
    let s = f.read()?;
    let mut host = s
        .coverage
        .into_iter()
        .find(|r| r.covered_source == Source::Host)
        .unwrap();
    host.coverage_state = CoverageState::Lost;
    host.gaps = vec![(w.head().head_seq + 1, None)];
    let t = 12000;
    let lost = Observation {
        kind: EventKind::SourceLost,
        source: Source::Host,
        method: Method::Reconcile,
        time: stamp(t),
        reason: "Scan failed".into(),
        detail: image(&json!({"covered_source":"host","epoch":1}))?,
        changes: vec![Mutation::Put(Box::new(Row::Coverage(host.clone())))],
    };
    w.publish(&[lost], stamp(t))?;
    let s = f.read()?;
    assert_eq!(s.devices.len(), 1);
    let gps = s.slots.iter().find(|r| r.slot == Slot::Gps).unwrap();
    assert_eq!(
        s.slot_freshness(
            Some(gps),
            Clock {
                boot: "B",
                ms: t,
                trusted_utc_ms: None
            }
        ),
        Freshness::Stale
    );
    let t = t + RECONCILE_MS;
    let mut gps = gps.clone();
    gps.state = SlotState::Empty;
    gps.selection = Selection::None;
    gps.attachment = None;
    gps.binding_gen = None;
    gps.model_key = None;
    host.coverage_state = CoverageState::Observing;
    host.epoch = 2;
    host.last_positive_ms = Some(t);
    host.deadline_ms = Some(t + LEASE_MS);
    host.gaps[0].1 = Some(w.head().head_seq);
    let obs = Observation {
        kind: EventKind::MissedEvent,
        source: Source::Host,
        method: Method::Reconcile,
        time: stamp(t),
        reason: "Removal confirmed by inventory".into(),
        detail: image(
            &json!({"covered_source":"host","affected_table":"devices","affected_key":["B",7],"since_ms":10000,"confirmed_ms":t}),
        )?,
        changes: vec![
            Mutation::Delete {
                table: "devices",
                key: vec![json!("B"), json!(7)],
            },
            Mutation::Put(Box::new(Row::Slot(gps))),
            Mutation::Put(Box::new(Row::Coverage(host))),
        ],
    };
    w.publish(&[obs], stamp(t))?;
    let s = f.read()?;
    assert!(s.devices.is_empty());
    assert_eq!(
        s.events
            .iter()
            .filter(|e| e.kind == EventKind::MissedEvent)
            .count(),
        1
    );
    assert_eq!(s.events.last().unwrap().payload.changes.len(), 4);
    let gps = s.slots.iter().find(|r| r.slot == Slot::Gps).unwrap();
    assert_eq!(gps.evidence.method, Method::Reconcile);
    assert_eq!(gps.evidence.observed_ms, t);
    assert_eq!(gps.evidence.revision, w.head().head_rev);
    Ok(())
}
#[test]
fn rejects_foreign_versions_and_required_values() -> Result<()> {
    let f = Fixture::new()?;
    for (sql, restore) in [
        ("PRAGMA user_version=2", "PRAGMA user_version=1"),
        (
            "UPDATE slots SET state='future'",
            "UPDATE slots SET state='ready'",
        ),
        (
            "UPDATE replay_base SET payload_version=2",
            "UPDATE replay_base SET payload_version=1",
        ),
        (
            "ALTER TABLE slots RENAME COLUMN state TO other",
            "ALTER TABLE slots RENAME COLUMN other TO state",
        ),
    ] {
        f.db.execute_batch(sql)?;
        assert!(
            matches!(
                Reader::open(&f.path)?.snapshot(),
                Err(StoreError::Incompatible(_))
            ),
            "{sql}"
        );
        f.db.execute_batch(restore)?;
    }
    Ok(())
}

#[test]
fn pinned_reader_bounds_wal_and_publishes_loss_on_recovery() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("s");
    let mut w = Writer::open(&path, "B", "W", stamp(0), Limits::default())?;
    let mut db = Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let pin = db.transaction()?;
    let pinned: i64 = pin.query_row("SELECT head_rev FROM history_window", [], |r| r.get(0))?;
    let mut pressure = false;
    for t in 1..500 {
        if let Err(e) = w.publish(&[diagnostic(t)?], stamp(t)) {
            assert!(e.to_string().contains("pins the WAL"), "{e}");
            pressure = true;
            break;
        }
    }
    assert!(pressure, "pinned reader did not bound WAL");
    assert_eq!(w.pending_loss(), [Source::Host]);
    assert_eq!(
        pin.query_row("SELECT head_rev FROM history_window", [], |r| r
            .get::<_, i64>(0))?,
        pinned
    );
    let physical = std::fs::read_dir(dir.path())?
        .try_fold(0, |sum, e| std::io::Result::Ok(sum + e?.metadata()?.len()))?;
    assert!(
        physical <= HISTORY_BYTES,
        "store and sidecars consumed {physical} bytes"
    );
    pin.commit()?;
    w.publish(&[diagnostic(999)?], stamp(999))?;
    assert!(w.pending_loss().is_empty());
    let s = Reader::open(&path)?.snapshot()?;
    let lost = s
        .coverage
        .iter()
        .find(|r| r.covered_source == Source::Host)
        .unwrap();
    assert_eq!(lost.coverage_state, CoverageState::Lost);
    assert_eq!(lost.gaps.len(), 1);
    assert_eq!(lost.gaps[0].1, None);
    Ok(())
}
#[test]
fn interrupted_floor_switch_is_atomic() -> Result<()> {
    use std::{env, fs, process::Command, thread};
    if let Some(path) = env::var_os("BRRD_FLOOR_CHILD") {
        let path = std::path::PathBuf::from(path);
        let mut w = Writer::open(
            &path,
            "B",
            "W",
            stamp(0),
            Limits {
                bytes: HISTORY_BYTES,
                age_s: 1,
            },
        )?;
        w.running(stamp(0))?;
        let ready = path.with_extension("ready");
        let hold = move || {
            fs::write(&ready, "ready").unwrap();
            thread::sleep(Duration::from_secs(30));
            false
        };
        if env::var_os("BRRD_BEFORE_COMMIT").is_some() {
            w.db.commit_hook(Some(hold))?;
            w.publish(&[diagnostic(2000)?], stamp(2000))?;
        } else {
            w.publish(&[diagnostic(2000)?], stamp(2000))?;
            hold();
        }
        return Ok(());
    }
    for before in [true, false] {
        let dir = TempDir::new()?;
        let path = dir.path().join("s");
        let mut cmd = Command::new(env::current_exe()?);
        cmd.args([
            "--exact",
            "writer_tests::interrupted_floor_switch_is_atomic",
        ])
        .env("BRRD_FLOOR_CHILD", &path);
        if before {
            cmd.env("BRRD_BEFORE_COMMIT", "1");
        }
        let mut child = cmd.spawn()?;
        let start = Instant::now();
        while !path.with_extension("ready").exists() {
            assert!(child.try_wait()?.is_none());
            if start.elapsed() > Duration::from_secs(10) {
                child.kill()?;
                child.wait()?;
                return Err("floor switch timeout".into());
            }
            thread::sleep(Duration::from_millis(5));
        }
        child.kill()?;
        child.wait()?;
        let s = Reader::open(&path)?.snapshot()?;
        let h = &s.history_window[0];
        assert_eq!(
            (h.head_rev, h.floor_rev),
            if before { (2, 0) } else { (3, 2) }
        );
        assert_eq!(s.replay_base[0].floor_rev, h.floor_rev);
        let w = Writer::open(&path, "B", "W2", stamp(3000), Limits::default())?;
        assert_eq!(w.head().head_rev, h.head_rev + 1);
    }
    Ok(())
}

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

#[test]
fn buffered_arrival_and_repeated_inventory_keep_event_order() -> Result<()> {
    let f = Fixture::new()?;
    let mut w = Writer::open(&f.path, "B", "W2", stamp(12000), Limits::default())?;
    let mut device = f.read()?.devices.remove(0);
    device.attachment = 8;
    let seen = Observation {
        kind: EventKind::DeviceSeen,
        source: Source::Host,
        method: Method::Event,
        time: stamp(12100),
        reason: "Receiver connected".into(),
        detail: image(&json!({"attachment":8,"slot":"gps"}))?,
        changes: vec![Mutation::Put(Box::new(Row::Device(device)))],
    };
    let mut items = vec![seen.clone()];
    for t in 12101..12121 {
        let mut pass = diagnostic(t)?;
        pass.detail.insert("count".into(), 1.into());
        pass.changes = seen.changes.clone();
        items.push(pass);
    }
    w.publish(&items, stamp(12121))?;
    let s = f.read()?;
    assert_eq!(s.devices.len(), 2);
    let end = s.events.last().unwrap();
    assert_eq!(end.kind, EventKind::Rollup);
    assert_eq!(end.payload.detail["count"], 20);
    assert_eq!(end.payload.detail["start_ms"], 12101);
    assert_eq!(end.payload.detail["end_ms"], 12120);
    let seen = &s.events[s.events.len() - 2];
    assert_eq!(seen.kind, EventKind::DeviceSeen);
    assert_eq!(seen.seq + 1, end.seq);
    assert_eq!(s.devices[1].evidence.observed_ms, 12120);
    Ok(())
}

#[test]
fn production_budget_retains_recent_evidence_across_many_commits() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("s");
    let mut w = Writer::open(&path, "B", "W", stamp(0), Limits::default())?;
    for i in 1..=400 {
        let mut observation = diagnostic(i)?;
        observation.reason = "r".repeat(4096);
        w.publish(&[observation], stamp(i))?;
    }
    let s = Reader::open(&path)?.snapshot()?;
    let h = &s.history_window[0];
    assert!(h.floor_rev > 0 && h.floor_rev < h.head_rev);
    assert_eq!(h.byte_limit, HISTORY_BYTES);
    assert!(s.events.len() > 1);
    assert_eq!(s.events.last().unwrap().observed_ms, 400);
    let physical = std::fs::read_dir(dir.path())?
        .try_fold(0, |sum, e| std::io::Result::Ok(sum + e?.metadata()?.len()))?;
    assert!(physical <= HISTORY_BYTES, "physical bytes {physical}");
    Ok(())
}

#[test]
fn age_remains_unknown_across_boot_until_utc_is_trusted() -> Result<()> {
    let dir = TempDir::new()?;
    let path = dir.path().join("s");
    let limits = Limits {
        bytes: HISTORY_BYTES,
        age_s: 1,
    };
    let w = Writer::open(&path, "B", "W", stamp(2000), limits)?;
    w.stop(stamp(2100))?;
    let mut w = Writer::open(
        &path,
        "C",
        "W2",
        Stamp {
            ms: 10,
            utc_ms: None,
        },
        limits,
    )?;
    let mut reader = Reader::open(&path)?;
    let s = reader.snapshot()?;
    assert!(!s.history_age_verified(Clock {
        boot: "C",
        ms: 10,
        trusted_utc_ms: None
    }));
    assert_eq!(w.head().floor_rev, 0);
    let now = Stamp {
        ms: 11,
        utc_ms: Some(2_000_000),
    };
    w.running(now)?;
    assert_eq!(w.head().floor_rev, 2);
    assert!(reader.snapshot()?.history_age_verified(Clock {
        boot: "C",
        ms: 11,
        trusted_utc_ms: now.utc_ms
    }));
    Ok(())
}

#[test]
fn foreign_payloads_and_missing_wal_are_refused() -> Result<()> {
    let f = Fixture::new()?;
    for (sql, undo) in [
        (
            r#"UPDATE devices SET details='{"descriptor":"A","descriptor":"B"}'"#,
            "UPDATE devices SET details='{}'",
        ),
        (
            r#"UPDATE devices SET details='{"outside":"unknown"}'"#,
            "UPDATE devices SET details='{}'",
        ),
        (
            "UPDATE replay_base SET payload=json_set(payload,'$.slots[0].state','future')",
            "UPDATE replay_base SET payload=json_set(payload,'$.slots[0].state','empty')",
        ),
        (
            "UPDATE coverage SET utc_trusted=1",
            "UPDATE coverage SET utc_trusted=0",
        ),
    ] {
        f.db.execute_batch(sql)?;
        assert!(
            matches!(
                f.read().unwrap_err().downcast_ref::<StoreError>(),
                Some(StoreError::Incompatible(_))
            ),
            "{sql}"
        );
        f.db.execute_batch(undo)?;
    }
    f.db.execute_batch("PRAGMA user_version=2")?;
    let plain = std::process::Command::new("go")
        .args(["run", "tests/reader.go"])
        .arg(&f.path)
        .args(["B", "12000"])
        .output()?;
    assert!(plain.status.success());
    assert_eq!(
        serde_json::from_slice::<Value>(&plain.stdout)?,
        "Incompatible schema"
    );
    let path = f.path.with_file_name("foreign.db");
    let db = Connection::open(&path)?;
    db.execute_batch("PRAGMA journal_mode=WAL;CREATE TABLE marker(value INTEGER)")?;
    drop(db);
    assert!(matches!(
        Reader::open(&path),
        Err(StoreError::MissingWalSidecars)
    ));
    assert!(!path.with_extension("db-wal").exists());
    Ok(())
}

#[test]
fn schema_v1_has_the_registered_columns_and_keys() -> Result<()> {
    let f = Fixture::new()?;
    let common = "revision:I boot_id:T writer_id:T boot_count:I source:T method:T observed_ms:I observed_utc_ms:I? utc_trusted:I valid_until_ms:I? reason:T";
    let contract = [
        (
            "model_evidence",
            "boot_id attachment catalogue_digest",
            "attachment:I catalogue_digest:T candidate_keys:T match_inputs:T profile_revision:T? eligibility:T preference_rank:I?",
        ),
        (
            "devices",
            "boot_id attachment",
            "attachment:I bus:T kind:T details:T candidate_keys:T slot:T? eligibility:T owner:T",
        ),
        (
            "preferences",
            "slot",
            "slot:T mode:T desired_key:T? preference_revision:I request_id:T? intent_origin:T",
        ),
        (
            "slots",
            "slot",
            "slot:T implemented:I binding_gen:I? model_key:T? attachment:I? selection:T state:T mapped_gen:I? transport_ref:T? engine_gen:I? next_action:T?",
        ),
        (
            "receiver_status",
            "binding_gen",
            "binding_gen:I engine_invocation:T? report_utc_ms:I? sample_utc_ms:I? import_ms:I interval_s:I? sensor_state:T? fix_quality:I? satellites_used:I? hdop:R? error_count:I? rating:T? clock_trusted:I? cleared:I? per_system:T?",
        ),
        (
            "containers",
            "name",
            "name:T invocation:T? runtime:T health:T? transition_ms:I? exit_cause:T?",
        ),
        (
            "coverage",
            "covered_source",
            "covered_source:T epoch:I coverage_state:T last_positive_ms:I? deadline_ms:I? gaps:T",
        ),
        (
            "history_window",
            "stream_gen",
            "stream_gen:T lifecycle:T lease_until_ms:I floor_rev:I head_rev:I base_last_seq:I head_seq:I retired_count:I byte_limit:I age_limit_s:I replay_state:T",
        ),
        (
            "migration",
            "slot",
            "slot:T series_id:T attempt_count:I outcome:T retry_delay_s:I? verified_owner:T",
        ),
        (
            "events",
            "stream_gen seq",
            "stream_gen:T seq:I revision:I boot_id:T boot_count:I writer_id:T source:T method:T observed_ms:I observed_utc_ms:I? utc_trusted:I kind:T payload_version:I payload:T reason:T",
        ),
        (
            "replay_base",
            "stream_gen floor_rev",
            "stream_gen:T floor_rev:I base_last_seq:I boot_id:T boot_count:I writer_id:T payload_version:I payload:T",
        ),
    ];
    let count: i64 = f.db.query_row(
        "SELECT count(*) FROM sqlite_schema WHERE type='table'",
        [],
        |r| r.get(0),
    )?;
    assert_eq!(count, 11);
    for (name, pk, own) in contract {
        let all = if matches!(name, "events" | "replay_base") {
            own.into()
        } else {
            format!("{common} {own}")
        };
        let mut stmt =
            f.db.prepare("SELECT name,type,[notnull],pk FROM pragma_table_info(?) ORDER BY cid")?;
        let actual = stmt
            .query_map([name], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, bool>(2)?,
                    r.get::<_, u32>(3)? as usize,
                ))
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let cols = all.split_whitespace().collect::<Vec<_>>();
        assert_eq!(actual.len(), cols.len(), "{name}");
        for ((col, ty, required, key), expected) in actual.into_iter().zip(cols) {
            let (field, spec) = expected.split_once(':').unwrap();
            let sql = match spec.trim_end_matches('?') {
                "T" => "TEXT",
                "I" => "INTEGER",
                "R" => "REAL",
                _ => unreachable!(),
            };
            assert_eq!(
                (col.as_str(), ty.as_str(), required, key),
                (
                    field,
                    sql,
                    !spec.ends_with('?'),
                    pk.split_whitespace()
                        .position(|p| p == field)
                        .map_or(0, |i| i + 1)
                ),
                "{name}.{field}"
            );
        }
    }
    Ok(())
}

#[test]
fn rebooted_receiver_needs_new_inventory_and_counter() -> Result<()> {
    let f = Fixture::new()?;
    let mut w = Writer::open(&f.path, "B", "W2", stamp(12000), Limits::default())?;
    w.running(stamp(12000))?;
    let s = f.read()?;
    let mut gps = s.slots.into_iter().find(|r| r.slot == Slot::Gps).unwrap();
    gps.state = SlotState::Active;
    gps.engine_gen = Some(7);
    let host = s
        .coverage
        .into_iter()
        .find(|r| r.covered_source == Source::Host)
        .unwrap();
    let mut engine = host.clone();
    engine.covered_source = Source::Engine;
    let old = Observation {
        kind: EventKind::InventoryComplete,
        source: Source::Host,
        method: Method::Reconcile,
        time: stamp(12000),
        reason: "Synthetic inventory".into(),
        detail: image(&json!({"covered_source":"host","epoch":1}))?,
        changes: vec![
            Mutation::Put(Box::new(Row::Coverage(host.clone()))),
            Mutation::Put(Box::new(Row::Coverage(engine))),
            Mutation::Put(Box::new(Row::Slot(gps.clone()))),
        ],
    };
    w.publish(&[old], stamp(12000))?;
    let s = f.read()?;
    let active = s.slots.iter().find(|r| r.slot == Slot::Gps);
    assert_eq!(
        s.slot_freshness(
            active,
            Clock {
                boot: "B",
                ms: 12000,
                trusted_utc_ms: None
            }
        ),
        Freshness::Current
    );
    drop(w);
    let clock = Clock {
        boot: "C",
        ms: 1,
        trusted_utc_ms: None,
    };
    let s = f.read()?;
    let active = s.slots.iter().find(|r| r.slot == Slot::Gps).unwrap();
    assert_eq!(active.state, SlotState::Active);
    assert_eq!(s.slot_freshness(Some(active), clock), Freshness::Stale);
    assert_eq!(active.evidence.age_ms(clock), None);
    let now = Stamp {
        ms: 2,
        utc_ms: None,
    };
    let mut w = Writer::open(&f.path, "C", "W3", now, Limits::default())?;
    assert_eq!(w.head().evidence.boot_count, 1);
    w.running(now)?;
    gps.state = SlotState::Empty;
    gps.selection = Selection::None;
    gps.attachment = None;
    gps.model_key = None;
    gps.binding_gen = None;
    gps.engine_gen = None;
    let mut host = host;
    host.last_positive_ms = Some(2);
    host.deadline_ms = Some(2 + LEASE_MS);
    host.epoch += 1;
    let absent = Observation {
        kind: EventKind::MissedEvent,
        source: Source::Host,
        method: Method::Reconcile,
        time: now,
        reason: "Confirmed absent in new boot".into(),
        detail: image(
            &json!({"covered_source":"host","affected_table":"devices","affected_key":["B",7],"since_ms":null,"confirmed_ms":2}),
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
    w.publish(&[absent], now)?;
    let s = f.read()?;
    assert!(s.devices.is_empty());
    let gps = s.slots.iter().find(|r| r.slot == Slot::Gps).unwrap();
    assert_eq!(gps.evidence.boot_id, "C");
    assert_eq!(gps.state, SlotState::Empty);
    assert_eq!(
        s.slot_freshness(Some(gps), Clock { ms: 2, ..clock }),
        Freshness::Current
    );
    let count = w.head().evidence.boot_count;
    drop(w);
    let w = Writer::open(&f.path, "C", "W4", now, Limits::default())?;
    assert_eq!(w.head().evidence.boot_count, count + 1);
    Ok(())
}

#[test]
fn concurrent_snapshot_readers_pin_complete_revisions() -> Result<()> {
    let f = Fixture::new()?;
    let mut w = Writer::open(&f.path, "B", "W2", stamp(11000), Limits::default())?;
    let path = &f.path;
    let barrier = std::sync::Barrier::new(3);
    std::thread::scope(|scope| -> Result<()> {
        let mut readers = Vec::new();
        for _ in 0..2 {
            readers.push(scope.spawn(|| -> Result<()> {
                let mut r = Reader::open(path)?;
                barrier.wait();
                for _ in 0..12 {
                    let s = r.snapshot()?;
                    let head = &s.history_window[0];
                    assert_eq!(head.head_rev, s.events.last().unwrap().revision);
                    assert_eq!(
                        s.coverage
                            .iter()
                            .find(|r| r.covered_source == Source::Writer)
                            .unwrap()
                            .evidence
                            .revision,
                        head.head_rev
                    );
                    assert!(s.slots.iter().any(|r| r.slot == Slot::Gps));
                    assert!(s.containers.is_empty());
                }
                Ok(())
            }));
        }
        barrier.wait();
        for t in 11001..11013 {
            w.running(stamp(t))?;
        }
        for r in readers {
            r.join().unwrap()?;
        }
        Ok(())
    })
}

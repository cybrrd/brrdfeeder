// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;

pub(super) fn writer_lock_restart_and_boot_order() -> Result<()> {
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

pub(super) fn pruning_retires_whole_revisions_and_preserves_current_rows() -> Result<()> {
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

pub(super) fn age_remains_unknown_across_boot_until_utc_is_trusted() -> Result<()> {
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

pub(super) fn rebooted_receiver_needs_new_inventory_and_counter() -> Result<()> {
    let f = Fixture::new()?;
    let mut w = Writer::open(&f.path, "B", "W2", stamp(12000), Limits::default())?;
    w.running(stamp(12000))?;
    let s = f.read()?;
    let mut gps = s.slots.into_iter().find(|r| r.slot == Slot::Gps).unwrap();
    gps.state = SlotState::Active;
    gps.engine_gen = Some(7);
    let mut host = s
        .coverage
        .into_iter()
        .find(|r| r.covered_source == Source::Host)
        .unwrap();
    assert_eq!(host.coverage_state, CoverageState::Lost);
    assert!(host.gaps.last().is_some_and(|gap| gap.1.is_none()));
    // This synthetic observation positively reconfirms the sources in W2.
    host.coverage_state = CoverageState::Observing;
    host.epoch += 1;
    host.last_positive_ms = Some(12000);
    host.deadline_ms = Some(12000 + LEASE_MS);
    host.gaps.last_mut().unwrap().1 = Some(w.head().head_seq);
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
    let mut host = f
        .read()?
        .coverage
        .into_iter()
        .find(|r| r.covered_source == Source::Host)
        .unwrap();
    assert_eq!(host.coverage_state, CoverageState::Lost);
    host.coverage_state = CoverageState::Observing;
    host.gaps.last_mut().unwrap().1 = Some(w.head().head_seq);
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

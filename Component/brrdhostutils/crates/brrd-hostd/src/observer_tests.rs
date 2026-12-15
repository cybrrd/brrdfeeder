// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use tempfile::TempDir;
struct Synthetic {
    report: Vec<u8>,
    engine: Runtime,
    console: Option<Runtime>,
}
impl StatusSources for Synthetic {
    fn report(&mut self) -> Result<Vec<u8>> {
        Ok(self.report.clone())
    }
    fn unit(&mut self, name: ContainerName) -> Result<Unit> {
        let runtime = match name {
            ContainerName::Engine => self.engine,
            ContainerName::Brrdhouse => self.console.ok_or("inaccessible")?,
        };
        Ok(Unit {
            runtime,
            invocation: Some(format!("{name:?}")),
            transition_ms: Some(42),
            cgroup: None,
            cause: (runtime == Runtime::Failed).then(|| "signal".into()),
        })
    }
}
fn stamp(ms: u64) -> Stamp {
    Stamp {
        ms,
        utc_ms: Some(ms as i64),
    }
}
fn payload(written: &str) -> Value {
    json!({"schema_version":1,"written_at":written,"status_interval_secs":5,"inventory":{},"links":{},"heartbeat":{"gps":{"state":"degraded","last_reading_ms":10000,"sat_count":8,"hdop":1.2,"error_count":0},"position_status":{"state":"stale"},"current_position":{"opaque":"EXCLUDED_FIELD"},"os_clock_trusted":true}})
}
fn fixture() -> Result<(TempDir, Writer, Synthetic)> {
    let dir = TempDir::new()?;
    let mut w = Writer::open(
        &dir.path().join("state.db"),
        "B",
        "W",
        stamp(10_000),
        Default::default(),
    )?;
    w.running(stamp(10_000))?;
    Ok((
        dir,
        w,
        Synthetic {
            report: serde_json::to_vec(&payload("1970-01-01T00:00:10Z"))?,
            engine: Runtime::Running,
            console: None,
        },
    ))
}
fn snapshot(dir: &TempDir) -> Result<Snapshot> {
    Ok(Reader::open(&dir.path().join("state.db"))?.snapshot()?)
}
#[test]
fn frozen_sample() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    import(&mut w, &mut src, Method::Event, || stamp(10000))?;
    let first = snapshot(&dir)?.receiver_status.remove(0);
    assert_eq!(
        (first.sample_utc_ms, first.fix_quality, first.error_count),
        (Some(10000), None, Some(0))
    );
    import(&mut w, &mut src, Method::Reconcile, || stamp(11000))?;
    assert_eq!(first, snapshot(&dir)?.receiver_status[0]);
    let ms = 86_410_000;
    src.report = serde_json::to_vec(&payload("1970-01-02T00:00:10Z"))?;
    w.running(stamp(ms))?;
    import(&mut w, &mut src, Method::Event, || stamp(ms))?;
    let s = snapshot(&dir)?;
    let row = &s.receiver_status[0];
    let clock = Clock {
        boot: "B",
        ms,
        trusted_utc_ms: Some(ms as i64),
    };
    assert_eq!(
        (row.sample_utc_ms, row.satellites_used, row.hdop),
        (Some(10000), Some(8), Some(1.2))
    );
    assert!(row.evidence.reason.contains("not advanced"));
    assert!(
        row.evidence
            .reason
            .contains("engine reports stale position")
    );
    assert_eq!(
        s.receiver_freshness(Some(row), true, true, clock),
        Freshness::Stale
    );
    assert_eq!(
        s.receiver_freshness(Some(row), true, false, clock),
        Freshness::Current
    );
    assert_eq!(row.report_age_ms(clock), Some(0));
    assert_eq!(row.sample_age_ms(clock), Some(86_400_000));
    assert!(row.cleared.is_none() && row.per_system.is_none());
    assert!(!serde_json::to_string(&s)?.contains("EXCLUDED_FIELD"));
    src.report = b"invalid".to_vec();
    import(&mut w, &mut src, Method::Event, || stamp(ms + 1))?;
    let s = snapshot(&dir)?;
    assert_eq!(&s.receiver_status[0], row);
    assert_eq!(
        s.coverage_freshness(Source::Engine, clock),
        Freshness::Stale
    );
    Ok(())
}
#[test]
fn independent_units() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    for (n, console, expected) in [
        (0, None, Runtime::Unknown),
        (1, Some(Runtime::Failed), Runtime::Failed),
    ] {
        src.console = console;
        units(&mut w, &mut src, [Method::Reconcile; 2], || {
            stamp(10000 + n)
        })?;
        let s = snapshot(&dir)?;
        assert_eq!(s.containers.len(), 2);
        assert_eq!(
            s.containers
                .iter()
                .find(|c| c.name == ContainerName::Brrdhouse)
                .unwrap()
                .runtime,
            expected
        );
        assert_eq!(
            s.containers
                .iter()
                .find(|c| c.name == ContainerName::Engine)
                .unwrap()
                .runtime,
            Runtime::Running
        );
    }
    Ok(())
}
#[path = "host_tests.rs"]
mod host;

#[test]
fn missing_invalid_and_expired_reports() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut p = payload("1970-01-01T00:00:10Z");
    p["heartbeat"]["gps"]["sat_count"] = Value::Null;
    p["heartbeat"]["gps"]["hdop"] = json!(0.0);
    src.report = serde_json::to_vec(&p)?;
    import(&mut w, &mut src, Method::Reconcile, || stamp(10000))?;
    let s = snapshot(&dir)?;
    let row = &s.receiver_status[0];
    assert!(row.satellites_used.is_none());
    assert_eq!(row.hdop, Some(0.0));
    assert!(row.evidence.reason.contains("uncertain validity"));
    for (ms, value) in [(25000, Freshness::Current), (25001, Freshness::Stale)] {
        assert_eq!(
            s.receiver_freshness(
                Some(row),
                true,
                true,
                Clock {
                    boot: "B",
                    ms,
                    trusted_utc_ms: Some(ms as i64)
                }
            ),
            value
        );
    }
    for (key, value) in [
        ("written_at", json!("2100-01-01T00:00:00Z")),
        ("schema_version", json!(2)),
        ("status_interval_secs", json!(0)),
        ("heartbeat", Value::Null),
    ] {
        let mut bad = p.clone();
        bad[key] = value;
        src.report = serde_json::to_vec(&bad)?;
        import(&mut w, &mut src, Method::Event, || stamp(10100))?;
        let s = snapshot(&dir)?;
        assert_eq!(s.receiver_status[0], *row);
        assert_eq!(
            s.coverage
                .iter()
                .find(|r| r.covered_source == Source::Engine)
                .unwrap()
                .coverage_state,
            CoverageState::Lost
        );
    }
    p["heartbeat"]["os_clock_trusted"] = Value::Bool(false);
    src.report = serde_json::to_vec(&p)?;
    import(&mut w, &mut src, Method::Event, || stamp(11000))?;
    let s = snapshot(&dir)?;
    let clock = Clock {
        boot: "B",
        ms: 11000,
        trusted_utc_ms: Some(11000),
    };
    assert_eq!(
        s.receiver_freshness(s.receiver_status.first(), true, true, clock),
        Freshness::Stale
    );
    Ok(())
}
#[test]
fn reconciled_status_changes() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    src.console = Some(Runtime::Running);
    units(&mut w, &mut src, [Method::Reconcile; 2], || stamp(10000))?;
    import(&mut w, &mut src, Method::Event, || stamp(10000))?;
    src.console = Some(Runtime::Stopped);
    let mut p = payload("1970-01-01T00:00:10Z");
    p["heartbeat"]["gps"]["sat_count"] = json!(6);
    src.report = serde_json::to_vec(&p)?;
    for ms in [11000, 12000] {
        units(&mut w, &mut src, [Method::Reconcile; 2], || stamp(ms))?;
        import(&mut w, &mut src, Method::Reconcile, || stamp(ms))?;
    }
    let s = snapshot(&dir)?;
    let missed: Vec<_> = s
        .events
        .iter()
        .filter(|e| e.kind == EventKind::MissedEvent)
        .collect();
    assert_eq!(missed.len(), 2);
    assert_eq!(s.receiver_status[0].satellites_used, Some(6));
    for m in missed {
        assert!(
            m.payload
                .changes
                .iter()
                .any(|c| c.table == m.payload.detail["affected_table"]
                    && c.before.is_some()
                    && c.after.is_some())
        );
    }
    Ok(())
}

#[test]
fn rollback_does_not_renew_an_expired_sample() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    import(&mut w, &mut src, Method::Event, || stamp(10_000))?;
    for (ms, wall, written) in [
        (30_000, 11_000, "1970-01-01T00:00:10Z"),
        (31_000, 12_000, "1970-01-01T00:00:12Z"),
    ] {
        src.report = serde_json::to_vec(&payload(written))?;
        import(&mut w, &mut src, Method::Reconcile, || Stamp {
            ms,
            utc_ms: Some(wall),
        })?;
        let s = snapshot(&dir)?;
        let clock = Clock {
            boot: "B",
            ms,
            trusted_utc_ms: Some(wall),
        };
        let row = &s.receiver_status[0];
        assert_eq!(row.sample_utc_ms, Some(10_000));
        assert_eq!(row.sample_age_ms(clock), None);
        assert_eq!(
            s.receiver_freshness(Some(row), true, true, clock),
            Freshness::Stale
        );
    }
    Ok(())
}

#[test]
fn unchanged_untrusted_report_then_missed_count() -> Result<()> {
    // UTC offsets from boot time at import, two confirmations, correction and reread.
    let steady = Some(0);
    let mut failures = Vec::new();
    for (case, engine_trust, offsets) in [
        ("unknown", true, [None; 5]),
        ("veto", false, [steady; 5]),
        ("steady", true, [steady; 5]),
        ("rounding", true, [steady, Some(1), steady, Some(1), steady]),
        (
            "loss and recovery",
            true,
            [steady, None, steady, steady, steady],
        ),
        (
            "cold recovery",
            true,
            [None, steady, steady, steady, steady],
        ),
    ] {
        let (dir, mut w, mut src) = fixture()?;
        let mut p = payload("1970-01-01T00:00:10Z");
        p["heartbeat"]["os_clock_trusted"] = json!(engine_trust);
        p["heartbeat"]["gps"]["sat_count"] = json!(13);
        src.report = serde_json::to_vec(&p)?;
        let mut unchanged = 0;
        let mut misses = [0; 4];
        for (step, offset) in offsets.into_iter().enumerate() {
            let ms = 10_000 + step as u64 * RECONCILE_MS;
            let now = Stamp {
                ms,
                utc_ms: offset.map(|delta| ms as i64 + delta),
            };
            if step == 0 {
                import(&mut w, &mut src, Method::Event, || now)?;
                continue;
            }
            if step == 3 {
                p["heartbeat"]["gps"]["sat_count"] = json!(12);
                src.report = serde_json::to_vec(&p)?;
            }
            w.running(now)?;
            let prior = snapshot(&dir)?;
            import(&mut w, &mut src, Method::Reconcile, || now)?;
            let s = snapshot(&dir)?;
            let r = &s.receiver_status[0];
            let clock = Clock {
                boot: "B",
                ms,
                trusted_utc_ms: now.utc_ms,
            };
            let cov = s
                .coverage
                .iter()
                .find(|c| c.covered_source == Source::Engine)
                .unwrap();
            assert_eq!(cov.last_positive_ms, Some(ms));
            assert_eq!(cov.deadline_ms, Some(ms + LEASE_MS));
            assert_eq!(
                s.coverage_freshness(Source::Engine, clock),
                Freshness::Current
            );
            assert_eq!(r.sample_utc_ms, Some(10_000));
            assert_eq!(
                s.receiver_freshness(Some(r), true, true, clock),
                Freshness::Stale
            );
            let events: Vec<_> = s
                .events
                .iter()
                .filter(|e| e.seq > prior.history_window[0].head_seq)
                .collect();
            assert_eq!(events[0].kind, EventKind::InventoryComplete);
            assert_eq!(events[0].method, Method::Reconcile);
            assert_eq!(events[0].source, Source::Engine);
            misses[step - 1] = events
                .iter()
                .filter(|e| e.kind == EventKind::MissedEvent)
                .count();
            if step == 3 {
                assert_eq!(events.len(), 2);
                let correction = events[1];
                assert_eq!(correction.kind, EventKind::MissedEvent);
                assert_eq!(correction.revision, r.evidence.revision);
                assert_eq!(correction.revision, cov.evidence.revision);
                assert_eq!(r.import_ms, ms);
                assert_eq!(r.satellites_used, Some(12));
                assert_eq!(
                    correction.payload.detail["affected_table"],
                    "receiver_status"
                );
                let change = &correction.payload.changes[0];
                assert_eq!(change.table, "receiver_status");
                assert_eq!(change.before.as_ref().unwrap()["satellites_used"], 13);
                assert_eq!(change.after.as_ref().unwrap()["satellites_used"], 12);
            } else if events.len() == 1 && s.receiver_status == prior.receiver_status {
                unchanged += 1;
            }
        }
        eprintln!("{case}: unchanged {unchanged}/3, reconcile misses {misses:?}");
        if unchanged != 3 || misses != [0, 0, 1, 0] {
            failures.push(case);
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
    Ok(())
}

#[test]
fn each_imported_fact_can_trigger_a_correction() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut p = payload("1970-01-01T00:00:10Z");
    p["heartbeat"]["gps"]["fix_quality"] = json!(2);
    src.report = serde_json::to_vec(&p)?;
    import(&mut w, &mut src, Method::Event, || stamp(10_000))?;
    let mut ms = 11_000;
    for (pointer, value) in [
        ("/written_at", json!("1970-01-01T00:00:11Z")),
        ("/status_interval_secs", json!(10)),
        ("/heartbeat/gps/error_count", json!(1)),
        ("/heartbeat/gps/error_count", Value::Null),
        ("/heartbeat/gps/last_reading_ms", Value::Null),
        ("/heartbeat/gps/fix_quality", Value::Null),
        ("/heartbeat/gps/sat_count", Value::Null),
        ("/heartbeat/gps/hdop", Value::Null),
        ("/heartbeat/gps/state", Value::Null),
        ("/heartbeat/os_clock_trusted", Value::Null),
        ("/heartbeat/os_clock_trusted", json!(false)),
        ("/heartbeat/position_status/state", json!("current")),
        ("/heartbeat/position_status/state", json!("stale")),
    ] {
        *p.pointer_mut(pointer).unwrap() = value;
        src.report = serde_json::to_vec(&p)?;
        import(&mut w, &mut src, Method::Reconcile, || stamp(ms))?;
        let s = snapshot(&dir)?;
        let last = s.events.last().unwrap();
        assert_eq!(last.kind, EventKind::MissedEvent, "{pointer}");
        assert_eq!(last.revision, s.receiver_status[0].evidence.revision);
        assert_eq!(s.receiver_status[0].import_ms, ms);
        // Formatting and unimported fields do not change the observed facts.
        p["inventory"]["unused"] = json!(ms);
        src.report = serde_json::to_vec_pretty(&p)?;
        import(&mut w, &mut src, Method::Event, || stamp(ms + 1))?;
        let next = snapshot(&dir)?;
        assert_eq!(next.receiver_status, s.receiver_status, "{pointer}");
        assert_eq!(next.history_window[0].head_seq, last.seq + 1);
        assert_eq!(
            next.events.last().unwrap().kind,
            EventKind::InventoryComplete
        );
        ms += 2;
    }
    Ok(())
}

#[test]
fn clock_changes_affect_freshness_without_an_import() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut p = payload("1970-01-01T00:00:10Z");
    p["heartbeat"]["gps"]["last_reading_ms"] = json!(9000);
    src.report = serde_json::to_vec(&p)?;
    import(&mut w, &mut src, Method::Event, || stamp(10_000))?;
    let first = snapshot(&dir)?.receiver_status;
    for (ms, wall, age) in [
        (11_000, None, None),
        (12_000, Some(17_000), None),
        (13_000, Some(13_000), Some(4_000)),
        (24_000, Some(24_000), Some(15_000)),
        (24_001, Some(24_000), Some(15_001)),
    ] {
        import(&mut w, &mut src, Method::Reconcile, || Stamp {
            ms,
            utc_ms: wall,
        })?;
        let s = snapshot(&dir)?;
        let clock = Clock {
            boot: "B",
            ms,
            trusted_utc_ms: wall,
        };
        assert_eq!(s.receiver_status, first);
        let r = &s.receiver_status[0];
        assert_eq!(r.sample_age_ms(clock), age);
        assert_eq!(
            s.receiver_freshness(Some(r), true, true, clock) == Freshness::Current,
            age.is_some_and(|a| a <= 15_000)
        );
        assert_eq!(
            s.receiver_freshness(Some(r), true, false, clock) == Freshness::Current,
            age.is_some()
        );
    }
    Ok(())
}

// These fields currently have fixed parser defaults. Inject one change at the
// parsed-report boundary and exercise the same reconcile and writer as import.
fn displayed_correction(mutate: impl FnOnce(&mut ReceiverStatus)) -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    import(&mut w, &mut src, Method::Event, || stamp(10_000))?;
    let before = snapshot(&dir)?;
    let now = stamp(11_000);
    let (mut r, stale) = report::parse(&src.report, w.observation_evidence(), now)?;
    assert!(same_report(&before.receiver_status[0], &r, stale));
    mutate(&mut r);
    publish_report(&mut w, Ok((r.clone(), stale)), Method::Reconcile, now)?;
    let after = snapshot(&dir)?;
    let event = after.events.last().unwrap();
    assert_eq!(event.kind, EventKind::MissedEvent);
    assert_eq!(event.seq, before.history_window[0].head_seq + 2);
    assert_eq!(event.payload.detail["affected_key"], json!([r.binding_gen]));
    let stored = after
        .receiver_status
        .iter()
        .find(|s| s.binding_gen == r.binding_gen)
        .unwrap();
    assert_eq!(stored.evidence.revision, event.revision);
    assert_eq!(stored.import_ms, now.ms);
    r.evidence = stored.evidence.clone();
    assert_eq!(stored, &r);
    Ok(())
}

#[test]
fn displayed_binding_gen_correction() -> Result<()> {
    displayed_correction(|r| r.binding_gen = 1)
}

#[test]
fn displayed_engine_invocation_correction() -> Result<()> {
    displayed_correction(|r| r.engine_invocation = Some("engine-2".into()))
}

#[test]
fn displayed_rating_correction() -> Result<()> {
    displayed_correction(|r| r.rating = Some(Rating::Acceptable))
}

#[test]
fn displayed_cleared_correction() -> Result<()> {
    displayed_correction(|r| r.cleared = Some(Flag(false)))
}

#[test]
fn displayed_per_system_correction() -> Result<()> {
    displayed_correction(|r| r.per_system = Some([("GPS".into(), 8)].into()))
}

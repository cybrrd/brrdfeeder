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
    json!({"schema_version":1,"written_at":written,"status_interval_secs":5,"inventory":{},"links":{},"heartbeat":{"gps":{"state":"degraded","last_reading_ms":10000,"sat_count":8,"hdop":1.2,"error_count":0},"current_position":"EXCLUDED_FIELD","os_clock_trusted":true}})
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
    import(&mut w, &mut src, Method::Event, stamp(10000))?;
    let first = snapshot(&dir)?.receiver_status.remove(0);
    assert_eq!(
        (first.sample_utc_ms, first.fix_quality, first.error_count),
        (Some(10000), None, Some(0))
    );
    import(&mut w, &mut src, Method::Reconcile, stamp(11000))?;
    assert_eq!(first, snapshot(&dir)?.receiver_status[0]);
    let ms = 86_410_000;
    src.report = serde_json::to_vec(&payload("1970-01-02T00:00:10Z"))?;
    w.running(stamp(ms))?;
    import(&mut w, &mut src, Method::Event, stamp(ms))?;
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
    import(&mut w, &mut src, Method::Event, stamp(ms + 1))?;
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
        units(&mut w, &mut src, Method::Reconcile, stamp(10000 + n))?;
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

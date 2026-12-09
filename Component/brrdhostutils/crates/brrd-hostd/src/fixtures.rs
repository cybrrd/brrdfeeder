// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use std::{path::PathBuf, process::Command};
use tempfile::TempDir;

pub(super) fn stamp(ms: u64) -> Stamp {
    Stamp {
        ms,
        utc_ms: Some(990_000 + ms as i64),
    }
}
pub(super) struct Fixture {
    _dir: TempDir,
    pub(super) path: PathBuf,
    pub(super) db: Connection,
}
impl Fixture {
    pub(super) fn new() -> Result<Self> {
        let dir = TempDir::new()?;
        let path = dir.path().join("state.db");
        let mut db = Connection::open(&path)?;
        db.execute_batch("PRAGMA journal_mode=WAL")?;
        genesis(&mut db, "B", "W", stamp(10_000), Limits::default())?;
        let mut w = Reader::open(&path)?.snapshot()?.history_window.remove(0);
        w.stream_gen = "G".into();
        w.lifecycle = Lifecycle::Running;
        w.head_rev = 10;
        w.head_seq = 10;
        w.floor_rev = 10;
        w.base_last_seq = 10;
        w.retired_count = 10;
        w.lease_until_ms = 70_000;
        let common = Evidence {
            revision: 10,
            boot_id: "B".into(),
            writer_id: "W".into(),
            boot_count: 10,
            source: Source::Host,
            method: Method::Reconcile,
            observed_ms: 10_000,
            observed_utc_ms: None,
            utc_trusted: Flag(false),
            valid_until_ms: None,
            reason: "Inventory complete".into(),
        };
        w.evidence = Evidence {
            source: Source::Writer,
            method: Method::Event,
            reason: "Observation running".into(),
            ..common.clone()
        };
        let mut rows = empty_images();
        let mut add = |name: &str, extra: Value, common: &Evidence| -> Result<()> {
            let mut row: Image = table(name)?
                .columns
                .iter()
                .map(|c| (c.name.into(), Value::Null))
                .collect();
            row.extend(image(common)?);
            row.extend(image(&extra)?);
            let k = key(name, &row)?;
            replace(&mut rows, name, &k, Some(row))?;
            Ok(())
        };
        add("history_window", serde_json::to_value(&w)?, &w.evidence)?;
        add(
            "coverage",
            json!({"covered_source":"host","coverage_state":"observing","epoch":1,"last_positive_ms":10000,"deadline_ms":70000,"gaps":[]}),
            &w.evidence,
        )?;
        add(
            "devices",
            json!({"attachment":7,"bus":"usb","kind":"receiver","details":{},"candidate_keys":["RBM-0003"],"slot":"gps","eligibility":"eligible","owner":"engine"}),
            &common,
        )?;
        for slot in ["gps", "wifi", "bluetooth"] {
            let fields = if slot == "gps" {
                json!({"slot":"gps","implemented":1,"binding_gen":7,"model_key":"RBM-0003","attachment":7,"selection":"legacy","state":"ready","reason":"Receiver connected"})
            } else {
                json!({"slot":slot,"implemented":0,"selection":"none","state":"empty","reason":"Outside release coverage"})
            };
            add("slots", fields, &common)?;
        }
        let tx = db.transaction()?;
        tx.execute_batch("DELETE FROM history_window; DELETE FROM replay_base;")?;
        for (t, list) in &rows {
            for r in list {
                save(&tx, t, r)?
            }
        }
        let base = ReplayBase {
            payload: rows,
            stream_gen: "G".into(),
            floor_rev: 10,
            base_last_seq: 10,
            boot_id: "B".into(),
            boot_count: 10,
            writer_id: "W".into(),
            payload_version: 1,
        };
        save(&tx, "replay_base", &image(&base)?)?;
        tx.commit()?;
        Ok(Self {
            _dir: dir,
            path,
            db,
        })
    }
    pub(super) fn read(&self) -> Result<Snapshot> {
        Ok(Reader::open(&self.path)?.snapshot()?)
    }
    fn compare(&self, boot: &str, ms: u64) -> Result<Vec<Value>> {
        let output = Command::new("go")
            .args(["run", "tests/reader.go"])
            .arg(&self.path)
            .args([boot, &ms.to_string()])
            .output()?;
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let plain = String::from_utf8(output.stdout)?
            .lines()
            .map(serde_json::from_str)
            .collect::<std::result::Result<Vec<Value>, _>>()?;
        let s = self.read()?;
        let clock = Clock {
            boot,
            ms,
            trusted_utc_ms: Some(990000 + ms as i64),
        };
        let gps = s.slots.iter().find(|r| r.slot == Slot::Gps).unwrap();
        let freshness = s.slot_freshness(Some(gps), clock);
        let receiver = s.receiver_status.first();
        let count = receiver.and_then(|r| r.satellites_used);
        let rf = s.receiver_freshness(receiver, count.is_some(), true, clock);
        let mut rust = vec![
            json!([1]),
            json!([
                gps.evidence.revision,
                gps.slot,
                gps.state,
                gps.model_key,
                code(freshness),
                freshness.label(),
                gps.evidence.age_ms(clock).map(|t| t / 1000),
                gps.binding_gen,
                gps.evidence.method,
                gps.evidence.reason
            ]),
            json!(s.slots.iter().map(|r| r.slot).collect::<Vec<_>>()),
            json!(s.devices.iter().map(|d| d.attachment).collect::<Vec<_>>()),
            json!([s.history_window[0].lifecycle]),
            json!([count, code(rf), rf.label()]),
        ];
        rust.extend(s.events.iter().map(|e| {
            json!([
                e.revision,
                e.seq,
                e.kind,
                e.payload_version,
                e.payload.detail.get("slot")
            ])
        }));
        assert_eq!(plain, rust, "independent SQL and typed snapshot differ");
        Ok(rust)
    }
}
fn code(f: Freshness) -> &'static str {
    match f {
        Freshness::Current => "current",
        Freshness::Stale => "stale",
        Freshness::Unavailable => "unavailable",
    }
}

#[test]
fn two_readers_at_revisions_10_and_11() -> Result<()> {
    let f = Fixture::new()?;
    let base = f.compare("B", 12000)?;
    assert_eq!(
        base[1],
        json!([
            10,
            "gps",
            "ready",
            "RBM-0003",
            "current",
            "Current",
            2,
            7,
            "reconcile",
            "Receiver connected"
        ])
    );
    assert_eq!(base[5], json!([null, "unavailable", "Unavailable"]));
    let foreign = f.compare("C", 12000)?;
    assert_eq!(foreign[1][4], "stale");
    assert!(foreign[1][6].is_null());
    assert_eq!(f.compare("B", 70001)?[1][4], "stale");
    f.db.execute_batch(
        "UPDATE history_window SET writer_id='W2',lifecycle='starting',head_rev=11,revision=11",
    )?;
    let restart = f.compare("B", 12000)?;
    assert_eq!(restart[1][4], "stale");
    assert_eq!(restart[1][6], 2);
    f.db.execute_batch(
        "UPDATE history_window SET writer_id='W',lifecycle='running',head_rev=10,revision=10",
    )?;
    let s = f.read()?;
    let mut gps = s.slots.into_iter().find(|r| r.slot == Slot::Gps).unwrap();
    let mut head = s.history_window[0].clone();
    let dbefore = image(&s.devices[0])?;
    let sbefore = image(&gps)?;
    let hbefore = image(&head)?;
    gps.binding_gen = None;
    gps.attachment = None;
    gps.model_key = None;
    gps.selection = Selection::None;
    gps.state = SlotState::Empty;
    gps.evidence.revision = 11;
    gps.evidence.boot_count = 11;
    gps.evidence.observed_ms = 13000;
    gps.evidence.method = Method::Event;
    gps.evidence.reason = "Receiver disconnected".into();
    head.evidence.revision = 11;
    head.evidence.boot_count = 11;
    head.evidence.observed_ms = 13000;
    head.head_rev = 11;
    head.head_seq = 11;
    let event = Event {
        stream_gen: "G".into(),
        revision: 11,
        seq: 11,
        boot_id: "B".into(),
        writer_id: "W".into(),
        boot_count: 11,
        source: Source::Host,
        method: Method::Event,
        observed_ms: 13000,
        observed_utc_ms: None,
        utc_trusted: Flag(false),
        kind: EventKind::DeviceRemoved,
        payload_version: 1,
        reason: gps.evidence.reason.clone(),
        payload: EventPayload {
            detail: image(&json!({"slot":"gps","attachment":7}))?,
            changes: vec![
                Change {
                    table: "devices".into(),
                    key: vec![json!("B"), json!(7)],
                    before: Some(dbefore),
                    after: None,
                },
                Change {
                    table: "slots".into(),
                    key: vec![json!("gps")],
                    before: Some(sbefore),
                    after: Some(image(&gps)?),
                },
                Change {
                    table: "history_window".into(),
                    key: vec![json!("G")],
                    before: Some(hbefore),
                    after: Some(image(&head)?),
                },
            ],
        },
    };
    let db = Connection::open(&f.path)?;
    let file = OpenOptions::new().read(true).write(true).open(&f.path)?;
    file.try_lock()?;
    let disk = budget::DiskBudget::configure(&db, &f.path)?;
    // The register begins in an existing writer incarnation.
    let mut writer = Writer::load(&f.path, db, disk, file, "B", "W")?;
    let time = Stamp {
        ms: 13000,
        utc_ms: None,
    };
    let observation = Observation {
        kind: event.kind,
        source: event.source,
        method: event.method,
        time,
        reason: event.reason.clone(),
        detail: event.payload.detail.clone(),
        changes: vec![
            Mutation::Delete {
                table: "devices",
                key: vec![json!("B"), json!(7)],
            },
            Mutation::Put(Box::new(Row::Slot(gps))),
        ],
    };
    let path = f.path.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    writer.db.commit_hook(Some(move || {
        let before = Reader::open(&path)
            .and_then(|mut r| r.snapshot())
            .map(|s| s.history_window[0].head_rev);
        tx.send(before).is_err()
    }))?;
    writer.publish(&[observation], time)?;
    assert_eq!(rx.recv()??, 10);
    assert_eq!(f.read()?.events, vec![event]);
    let post = f.compare("B", 14000)?;
    assert_eq!(
        post[1],
        json!([
            11,
            "gps",
            "empty",
            null,
            "current",
            "Current",
            1,
            null,
            "event",
            "Receiver disconnected"
        ])
    );
    assert_eq!(post[2], json!(["bluetooth", "gps", "wifi"]));
    assert_eq!(post[3], json!([]));
    assert_eq!(post[6], json!([11, 11, "device_removed", 1, "gps"]));
    Ok(())
}

#[test]
fn sample_and_source_deadlines_are_independent() -> Result<()> {
    let f = Fixture::new()?;
    f.db.execute_batch("INSERT INTO coverage SELECT revision,boot_id,writer_id,boot_count,source,method,observed_ms,observed_utc_ms,utc_trusted,valid_until_ms,reason,'engine',epoch,coverage_state,last_positive_ms,deadline_ms,gaps FROM coverage;
INSERT INTO containers(revision,boot_id,writer_id,boot_count,source,method,observed_ms,utc_trusted,reason,name,runtime) VALUES(10,'B','W',10,'containers','reconcile',10000,0,'Inventory complete','engine','running');
INSERT INTO receiver_status(revision,boot_id,writer_id,boot_count,source,method,observed_ms,observed_utc_ms,utc_trusted,valid_until_ms,reason,binding_gen,report_utc_ms,sample_utc_ms,import_ms,interval_s,sensor_state,satellites_used) VALUES(10,'B','W',10,'engine','reconcile',10000,1000000,1,25000,'Inventory complete',7,1000000,1000000,10000,5,'healthy',8)")?;
    assert_eq!(f.compare("B", 25000)?[5], json!([8, "current", "Current"]));
    assert_eq!(f.compare("B", 25001)?[5], json!([8, "stale", "Last known"]));
    f.db.execute_batch("UPDATE receiver_status SET valid_until_ms=60000,report_utc_ms=1015001,import_ms=25001,satellites_used=9")?;
    assert_eq!(f.compare("B", 25001)?[5], json!([9, "stale", "Last known"]));
    f.db.execute_batch(
        "UPDATE receiver_status SET sample_utc_ms=1015001; UPDATE containers SET runtime='stopped'",
    )?;
    assert_eq!(f.compare("B", 25001)?[5], json!([9, "stale", "Last known"]));
    f.db.execute_batch("UPDATE coverage SET coverage_state='lost' WHERE covered_source='engine'")?;
    assert_eq!(f.compare("B", 25001)?[1][4], "current");
    Ok(())
}

#[test]
fn writer_coverage_and_row_expiry_are_separate() -> Result<()> {
    let f = Fixture::new()?;
    let clock = Clock {
        boot: "B",
        ms: 12000,
        trusted_utc_ms: None,
    };
    for (change, expected_writer, expected_source, expected_row) in [
        (
            "",
            WriterState::Running,
            Freshness::Current,
            Freshness::Current,
        ),
        (
            "UPDATE coverage SET coverage_state='lost'",
            WriterState::Running,
            Freshness::Stale,
            Freshness::Stale,
        ),
        (
            "UPDATE coverage SET coverage_state='observing', deadline_ms=11999",
            WriterState::Running,
            Freshness::Stale,
            Freshness::Stale,
        ),
        (
            "UPDATE coverage SET deadline_ms=70000;UPDATE slots SET valid_until_ms=11999",
            WriterState::Running,
            Freshness::Current,
            Freshness::Stale,
        ),
        (
            "UPDATE slots SET valid_until_ms=NULL, state='active' WHERE slot='gps'",
            WriterState::Running,
            Freshness::Current,
            Freshness::Stale,
        ),
        (
            "UPDATE history_window SET replay_state='rebuilding'",
            WriterState::Rebuilding,
            Freshness::Stale,
            Freshness::Stale,
        ),
        (
            "UPDATE history_window SET lifecycle='stopped'",
            WriterState::Stopped,
            Freshness::Stale,
            Freshness::Stale,
        ),
    ] {
        f.db.execute_batch(change)?;
        let s = f.read()?;
        let gps = s.slots.iter().find(|r| r.slot == Slot::Gps);
        assert_eq!(s.writer_status(clock).state, expected_writer);
        assert_eq!(s.coverage_freshness(Source::Host, clock), expected_source);
        assert_eq!(s.slot_freshness(gps, clock), expected_row, "{change}");
    }
    Ok(())
}

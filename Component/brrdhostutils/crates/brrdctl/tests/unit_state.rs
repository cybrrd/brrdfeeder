// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_config::app::{App, Intent};
use brrd_core::{
    SnapshotSource,
    store::*,
    unit_report::{UnitReport, read_at},
};
use brrd_hostd::{Limits, Result, Row, Writer};
use ratatui::{Terminal, backend::TestBackend};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
};

#[path = "unit_state/fixture.rs"]
mod fixture;
use fixture::*;

struct Input {
    path: PathBuf,
    clock: Clock<'static>,
    already_read: std::cell::Cell<bool>,
}
impl Input {
    fn report(&self) -> UnitReport {
        assert!(
            !self.already_read.replace(true),
            "unexpected additional table read"
        );
        read_at(&self.path, self.clock)
    }
}
impl SnapshotSource for Input {
    fn snapshot(&mut self) -> brrd_core::Snapshot {
        panic!("unexpected system discovery")
    }
    fn unit_report(&mut self) -> Vec<String> {
        self.report().into_lines()
    }
}

// Start both UI reads together, then compare each rendered body line, including
// the history tail. A tick cannot reread the pinned page.
fn compare(name: &str, path: &Path, clock: Clock<'static>, expected: &[&str]) -> Result<String> {
    compare_exit(name, path, clock, expected, 0)
}
fn compare_exit(
    name: &str,
    path: &Path,
    clock: Clock<'static>,
    expected: &[&str],
    code: u8,
) -> Result<String> {
    let barrier = Arc::new(Barrier::new(2));
    let input = || Input {
        path: path.to_owned(),
        clock,
        already_read: Default::default(),
    };
    let (cli, screen) = std::thread::scope(|scope| -> Result<_> {
        let source = input();
        let cli_barrier = barrier.clone();
        let cli = scope.spawn(move || {
            cli_barrier.wait();
            let mut out = Vec::new();
            let mut err = Vec::new();
            assert_eq!(
                brrdctl::run_with_unit(
                    ["brrdctl", "unit"],
                    || panic!("unexpected system discovery"),
                    || source.report(),
                    &mut out,
                    &mut err
                )
                .unwrap(),
                code
            );
            if code == 0 {
                assert!(err.is_empty());
                String::from_utf8(out).unwrap()
            } else {
                assert!(out.is_empty());
                String::from_utf8(err).unwrap()
            }
        });
        let mut app = App::new(input());
        app.intent(Intent::MoveDown);
        barrier.wait();
        app.intent(Intent::Open);
        app.tick();
        let cli = cli.join().unwrap();
        let mut terminal = Terminal::new(TestBackend::new(220, 200))?;
        terminal.draw(|f| app.draw(f))?;
        let screen: Vec<_> = (4..199)
            .map(|y| {
                (0..220)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
                    .trim_end()
                    .to_owned()
            })
            .take_while(|line| !line.is_empty())
            .collect();
        assert!(screen.len() < 195);
        Ok((cli, screen))
    })?;
    assert_eq!(
        cli.lines().collect::<Vec<_>>(),
        screen,
        "display mismatch: {name}"
    );
    for part in expected {
        assert!(cli.contains(part), "{name}: missing {part}\n{cli}");
    }
    println!(
        "=== {name}: {} equal body lines ===\n[CLI]\n{cli}[Terminal: Status > Unit State]\n{}",
        screen.len(),
        screen.join("\n")
    );
    Ok(cli)
}

#[test]
fn writer_states_and_source_evidence() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    compare(
        "never run",
        &path,
        clock(1),
        &[
            "Store absent (observer has never run here)",
            "witness: unknown",
        ],
    )?;
    assert!(!path.exists());
    let open = |id, ms| Writer::open(&path, "boot-A", id, stamp(ms), Limits::default());
    let mut w = open("one", 10)?;
    compare("starting", &path, clock(11), &["Writer: Starting"])?;
    w.running(stamp(1000))?;
    for source in [Source::Engine, Source::Host, Source::Containers] {
        coverage(&mut w, source, 1000, false)?;
    }
    slots(&mut w, 1000)?;
    let empty = compare(
        "running, empty inventory",
        &path,
        clock(2000),
        &[
            "Wi-Fi Remote ID scanning: Current Empty (outside release coverage)",
            "Bluetooth Remote ID scanning: Current Empty",
            "Position and time: Current Empty (covered)",
            "No sensors observed",
            "Engine GPS report: Unavailable",
        ],
    )?;
    for line in [
        "Host coverage: Observing | epoch 1 | last positive 1000 ms | deadline 61000 ms",
        "Inventory: no devices observed",
    ] {
        assert!(
            empty.lines().any(|row| row == line),
            "empty inventory: missing {line}"
        );
    }
    inventory(&mut w, 2000)?;
    containers(&mut w, 2000, false)?;
    engine(&mut w, 2000, 2000)?;
    compare(
        "puck in use, shared bridge",
        &path,
        clock(3000),
        &[
            "Unconfirmed RBM-0008 candidate",
            "Engine use: confirmed",
            "Engine container: Current Running",
            "Brrdhouse container: Current Failed",
            "Satellites used: Current 0",
            "validity uncertain",
            "Fix quality: Unavailable unknown",
        ],
    )?;
    compare(
        "expired engine report, writer running",
        &path,
        clock(17001),
        &[
            "Writer: Running",
            "Engine coverage: Observing",
            "Sensor state: Last known Degraded",
            "Satellites used: Last known 0",
            "Attachment 1: Current Receiver present",
        ],
    )?;
    compare(
        "live store without trusted sample age",
        &path,
        Clock {
            trusted_utc_ms: None,
            ..clock(3000)
        },
        &[
            "sample age unknown",
            "Satellites used: Last known 0",
            "Fix quality: Unavailable unknown",
        ],
    )?;
    let later = 2000 + DAY;
    w.running(stamp(later))?;
    for source in [Source::Engine, Source::Host, Source::Containers] {
        coverage(&mut w, source, later, false)?;
    }
    inventory(&mut w, later)?;
    containers(&mut w, later, false)?;
    engine(&mut w, later, 2000)?;
    compare(
        "frozen after 24 hours",
        &path,
        clock(later + 1000),
        &[
            "Attachment 1: Current Receiver present",
            "port owner: Unknown",
            "invocation engine-A",
            "Sensor state: Current Degraded",
            "Stale position. Measurements have not advanced since 1002000 UTC ms",
            "Sample UTC ms: 1002000 | sample age 86401 s",
            "Satellites used: Last known 0",
            "HDOP: Last known 9.4",
            "Engine clearance: Unavailable unknown",
        ],
    )?;
    containers(&mut w, later + 1, true)?;
    compare(
        "witnessed engine exit before coverage loss",
        &path,
        clock(later + 1000),
        &[
            "Engine coverage: Observing",
            "Engine container: Current Stopped",
            "Engine use: unconfirmed",
            "Position and time: Last known Active",
            "Sensor state: Last known Degraded",
        ],
    )?;
    coverage(&mut w, Source::Engine, later + 2, true)?;
    compare(
        "source disconnected",
        &path,
        clock(later + 1000),
        &[
            "Writer: Running",
            "Engine coverage: Lost",
            "Position and time: Last known Active",
            "Engine use: unconfirmed",
            "Satellites used: Last known 0",
        ],
    )?;
    containers(&mut w, later + 3, true)?;
    compare(
        "engine stopped",
        &path,
        clock(later + 1000),
        &[
            "Attachment 1: Current Receiver present",
            "Engine container: Current Stopped",
            "Sensor state: Last known Degraded",
        ],
    )?;
    w.stop(stamp(later + 4))?;
    compare(
        "orderly stop",
        &path,
        clock(later + 1000),
        &[
            "Orderly stop at 86402004 ms",
            "Writer: Stopped",
            "Attachment 1: Last known",
        ],
    )?;
    let mut w = open("two", later + 1001)?;
    w.running(stamp(later + 1002))?;
    drop(w); // Unclean exit: no stop record is published.
    compare(
        "unclean exit within lease",
        &path,
        clock(later + 1003),
        &[
            "stored Running",
            "Running at last witness; lease unexpired",
            "Attachment 1: Last known",
        ],
    )?;
    compare(
        "expired unclean writer",
        &path,
        clock(later + 1003 + LEASE_MS),
        &[
            "Writer: Expired | stored Running",
            "stop time unknown",
            "Attachment 1: Last known",
        ],
    )?;
    let reboot = compare(
        "reboot without trusted UTC",
        &path,
        Clock {
            boot: "boot-B",
            // A mistaken subtraction across boots would yield a plausible age.
            ms: later + 10_000,
            trusted_utc_ms: None,
        },
        &[
            "Writer: PreviousBoot",
            "sample age unknown",
            "History:",
            "age unverified",
            "Last known Active",
        ],
    )?;
    for line in [
        "Last writer witness: 86403002 ms on boot boot-A | age unknown",
        "  Last known | Host Reconcile | age unknown | revision 18",
    ] {
        assert!(
            reboot.lines().any(|row| row == line),
            "reboot without trusted UTC: missing {line}"
        );
    }
    Ok(())
}

#[test]
fn catalogue_witness_after_pruning() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unit.db");
    let mut w = Writer::open(
        &path,
        "boot-A",
        "fixture",
        stamp(0),
        Limits {
            age_s: 1,
            ..Limits::default()
        },
    )?;
    let digest = "c".repeat(64);
    let model = ModelEvidence {
        evidence: w.head().evidence.clone(),
        attachment: 1,
        catalogue_digest: digest.clone(),
        candidate_keys: vec![],
        match_inputs: Default::default(),
        eligibility: Eligibility::Unassigned,
        profile_revision: None,
        preference_rank: None,
    };
    publish(
        &mut w,
        Source::Host,
        EventKind::DeviceSeen,
        1,
        "Observed USB device",
        serde_json::json!({"attachment":1,"slot":null}),
        vec![Row::Model(model)],
    )?;
    w.running(stamp(2000))?;
    let heading = format!("Catalogue: {digest}");
    compare(
        "checkpoint model",
        &path,
        clock(2000),
        &[
            &heading,
            "Model evidence for attachment 1: (none) (Unassigned)",
        ],
    )?;
    let removal = brrd_hostd::Observation {
        kind: EventKind::DeviceRemoved,
        source: Source::Host,
        method: Method::Reconcile,
        time: stamp(2001),
        reason: "Device removed".into(),
        detail: serde_json::from_value(serde_json::json!({"attachment":1,"slot":null}))?,
        changes: vec![brrd_hostd::Mutation::Delete {
            table: "model_evidence",
            key: vec![
                serde_json::json!("boot-A"),
                serde_json::json!(1),
                serde_json::json!(digest),
            ],
        }],
    };
    w.publish(&[removal], stamp(2001))?;
    compare(
        "removed model in retained history",
        &path,
        clock(2001),
        &[&heading],
    )?;
    w.running(stamp(4000))?;
    compare(
        "no retained activation or model",
        &path,
        clock(4000),
        &["Catalogue: no verified catalogue"],
    )?;
    Ok(())
}

#[test]
fn active_catalogue_without_attachments() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unit.db");
    let mut w = Writer::open(&path, "boot-A", "fixture", stamp(1), Limits::default())?;
    let digest = "b".repeat(64);
    publish(
        &mut w,
        Source::Host,
        EventKind::CatalogueActivated,
        2,
        "Verified catalogue activated",
        serde_json::json!({"catalogue_digest":digest}),
        vec![],
    )?;
    compare(
        "activated without devices",
        &path,
        clock(3),
        &[&format!("Catalogue: {digest}")],
    )?;
    publish(
        &mut w,
        Source::Host,
        EventKind::SourceInvalidated,
        4,
        "Catalogue refused",
        serde_json::json!({"covered_source":"host"}),
        vec![],
    )?;
    let refused = compare(
        "refused after activation",
        &path,
        clock(5),
        &["Catalogue: no verified catalogue"],
    )?;
    assert!(!refused.contains(&digest));
    Ok(())
}

#[test]
fn verified_inventory_matches_the_recorded_catalogue() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unit.db");
    let mut w = Writer::open(&path, "boot-A", "fixture", stamp(1), Limits::default())?;
    inventory(&mut w, 2)?;
    let snapshot = Reader::open(&path)?.snapshot()?;
    let activations: Vec<_> = snapshot
        .events
        .iter()
        .filter(|e| e.kind == EventKind::CatalogueActivated)
        .collect();
    assert_eq!(activations.len(), 1);
    let digest = "c8453699eba981dfe403287df0a1511537d7ffcd80cac87dfd322d589c63c9f1";
    assert_eq!(activations[0].payload.detail["catalogue_digest"], digest);
    assert_eq!(snapshot.model_evidence.len(), 2);
    assert_eq!(
        snapshot.devices[1].evidence.reason,
        "Shared bridge; receiver model unconfirmed"
    );
    assert_eq!(
        snapshot.slots[0].transport_ref.as_deref(),
        Some("/run/brrdfeeder-gps/device")
    );
    assert_eq!(snapshot.events.last().unwrap().kind, EventKind::SlotChanged);
    for (d, m) in snapshot.devices.iter().zip(&snapshot.model_evidence) {
        assert_eq!(m.catalogue_digest, digest);
        assert_eq!(m.attachment, d.attachment);
        assert_eq!(m.evidence.revision, d.evidence.revision);
        assert_eq!(m.candidate_keys, d.candidate_keys);
        assert_eq!(m.eligibility, d.eligibility);
        assert_eq!(m.preference_rank, None);
        assert_eq!(m.match_inputs["bus"], "usb");
    }
    compare(
        "verified digest",
        &path,
        clock(3),
        &[
            &format!("Catalogue: {digest}"),
            "Model evidence for attachment 1: RBM-0003 (Eligible)",
            "Model evidence for attachment 2: RBM-0008 (Pending)",
        ],
    )?;
    Ok(())
}

#[test]
fn device_only_candidates_in_both_displays() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unit.db");
    let mut w = Writer::open(
        &path,
        "boot-A",
        "candidate-test",
        stamp(1),
        Limits::default(),
    )?;
    let mut bridge = Device {
        evidence: w.head().evidence.clone(),
        attachment: 2,
        bus: Bus::Usb,
        kind: DeviceKind::Receiver,
        details: [("descriptor".into(), "10c4:ea60".into())].into(),
        candidate_keys: vec!["RBM-0008".into()],
        slot: Some(Slot::Gps),
        eligibility: Eligibility::Pending,
        owner: Owner::Unknown,
    };
    let catalogue = ModelEvidence {
        evidence: bridge.evidence.clone(),
        attachment: 2,
        catalogue_digest: "a".repeat(64),
        candidate_keys: bridge.candidate_keys.clone(),
        eligibility: Eligibility::Pending,
        match_inputs: Default::default(),
        preference_rank: None,
        profile_revision: None,
    };
    let check = |name, expected: &[&str]| -> Result<()> {
        let report = compare(name, &path, clock(100), &[])?;
        let actual: Vec<_> = report
            .lines()
            .filter(|line| line.starts_with("  Unconfirmed "))
            .collect();
        assert_eq!(actual, expected, "{name}");
        Ok(())
    };
    let publish_rows = |w: &mut Writer, time, rows| {
        publish(
            w,
            Source::Host,
            EventKind::InventoryComplete,
            time,
            "Observed USB inventory",
            serde_json::json!({"covered_source":"host","epoch":1}),
            rows,
        )
    };
    let one = "  Unconfirmed RBM-0008 candidate";
    let two = "  Unconfirmed RBM-0003 candidate";
    publish_rows(&mut w, 2, vec![Row::Device(bridge.clone())])?;
    w.stop(stamp(3))?;
    let snapshot = Reader::open(&path)?.snapshot()?;
    assert_eq!(
        snapshot.writer_status(clock(100)).state,
        WriterState::Stopped
    );
    assert_eq!(snapshot.devices.len(), 1);
    assert!(snapshot.model_evidence.is_empty());
    let legacy = compare(
        "legacy A2 bridge",
        &path,
        clock(100),
        &[
            "Catalogue: no verified catalogue",
            "  Candidates: RBM-0008 | eligibility: Pending\n  Unconfirmed RBM-0008 candidate\n  descriptor: 10c4:ea60",
        ],
    )?;
    assert!(!legacy.contains("Model evidence for attachment"));
    check("device only", &[one])?;
    let mut w = Writer::open(&path, "boot-A", "next-writer", stamp(4), Limits::default())?;
    bridge.owner = Owner::Engine;
    bridge.candidate_keys.insert(0, "RBM-0003".into());
    publish_rows(&mut w, 5, vec![Row::Device(bridge.clone())])?;
    compare(
        "recorded device owner",
        &path,
        clock(100),
        &["port owner: Engine"],
    )?;
    check("two device candidates", &[two, one])?;
    for (i, eligibility) in [
        Eligibility::Eligible,
        Eligibility::Refused,
        Eligibility::Faulted,
        Eligibility::Unassigned,
    ]
    .into_iter()
    .enumerate()
    {
        bridge.eligibility = eligibility;
        publish_rows(&mut w, 6 + i as u64, vec![Row::Device(bridge.clone())])?;
        check("non-pending eligibility", &[])?;
    }
    bridge.eligibility = Eligibility::Pending;
    bridge.candidate_keys.clear();
    publish_rows(&mut w, 10, vec![Row::Device(bridge.clone())])?;
    check("empty candidates", &[])?;
    compare(
        "empty set",
        &path,
        clock(100),
        &["Candidates: (none) | eligibility: Pending"],
    )?;
    bridge.candidate_keys = vec!["RBM-0003".into()];
    publish_rows(
        &mut w,
        11,
        vec![Row::Device(bridge.clone()), Row::Model(catalogue)],
    )?;
    check("catalogue takes precedence", &[one])?;
    bridge.attachment = 3;
    publish_rows(&mut w, 12, vec![Row::Device(bridge.clone())])?;
    check("catalogue scoped to its attachment", &[two, one])?;
    w.stop(stamp(13))?;
    let mut w = Writer::open(&path, "boot-B", "after-reboot", stamp(1), Limits::default())?;
    bridge.attachment = 2;
    publish_rows(&mut w, 2, vec![Row::Device(bridge)])?;
    check("attachment number reused after reboot", &[two, two, one])?;
    Ok(())
}

#[test]
fn foreign_store_reports_failure_without_repair() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("foreign");
    std::fs::write(&path, b"foreign data")?;
    compare_exit("malformed", &path, clock(1), &["Unavailable"], 3)?;
    assert_eq!(std::fs::read(path)?, b"foreign data");
    Ok(())
}

#[test]
fn abrupt_writer_exit_with_committed_wal() -> Result<()> {
    const FIXTURE: &str = "BRRD_TEST_ABRUPT_WRITER_STORE";
    if let Some(path) = std::env::var_os(FIXTURE) {
        let mut w = Writer::open(
            Path::new(&path),
            "boot-A",
            "abrupt",
            stamp(1000),
            Limits::default(),
        )?;
        w.running(stamp(2000))?;
        coverage(&mut w, Source::Host, 2000, false)?;
        slots(&mut w, 2000)?;
        // Leave immediately after commit, without a stop record or Rust/SQLite destructors.
        std::process::exit(83);
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let status = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", "abrupt_writer_exit_with_committed_wal"])
        .env(FIXTURE, &path)
        .status()?;
    assert_eq!(status.code(), Some(83));
    assert!(std::fs::metadata(dir.path().join("state.db-wal"))?.len() > 32);
    compare(
        "crash with committed WAL",
        &path,
        clock(2001),
        &[
            "stored Running",
            "Last writer witness: 2000 ms",
            "Position and time: Current Empty",
        ],
    )?;
    compare(
        "crashed writer past lease",
        &path,
        clock(2001 + LEASE_MS),
        &["Writer: Expired", "Position and time: Last known Empty"],
    )?;
    Ok(())
}

#[test]
fn open_page_stays_on_one_revision_until_refresh() -> Result<()> {
    struct Store(PathBuf);
    impl SnapshotSource for Store {
        fn snapshot(&mut self) -> brrd_core::Snapshot {
            panic!("unexpected system discovery")
        }
        fn unit_report(&mut self) -> Vec<String> {
            read_at(&self.0, clock(3000)).into_lines()
        }
    }
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let mut w = Writer::open(&path, "boot-A", "page", stamp(1), Limits::default())?;
    w.running(stamp(1000))?;
    let original = w.head().head_rev;
    let mut app = App::new(Store(path.clone()));
    app.intent(Intent::MoveDown);
    app.intent(Intent::Open);
    let mut terminal = Terminal::new(TestBackend::new(80, 24))?;
    let mut body = |app: &App| -> Result<String> {
        terminal.draw(|f| app.draw(f))?;
        Ok((4..23)
            .map(|y| {
                (0..80)
                    .map(|x| terminal.backend().buffer()[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n"))
    };
    let first = body(&app)?;
    assert!(first.contains(&format!("as of revision {original} ")));
    w.running(stamp(2000))?;
    app.tick();
    app.intent(Intent::MoveDown);
    app.intent(Intent::MoveUp);
    assert_eq!(body(&app)?, first);
    app.intent(Intent::Refresh);
    assert!(body(&app)?.contains(&format!("as of revision {} ", w.head().head_rev)));
    Ok(())
}

#[test]
fn snapshots_remain_whole_during_publication() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let mut writer = Writer::open(&path, "boot-A", "publisher", stamp(1), Limits::default())?;
    writer.running(stamp(2))?;
    // Each pair of independent readers races the next commit. Either revision
    // is valid; its header and last event must always agree.
    let start = Barrier::new(3);
    let barrier = &start;
    let path = &path;
    std::thread::scope(|readers| -> Result<()> {
        for _ in 0..2 {
            readers.spawn(move || {
                let mut results = Vec::new();
                for _ in 0..8 {
                    barrier.wait();
                    results.push(read_at(path, clock(20)).into_lines());
                    barrier.wait();
                }
                for (i, lines) in results.iter().enumerate() {
                    let rev = lines[0]
                        .split_whitespace()
                        .nth(5)
                        .unwrap()
                        .parse::<usize>()
                        .unwrap();
                    assert!(
                        lines
                            .last()
                            .unwrap()
                            .starts_with(&format!("History r{rev} "))
                    );
                    assert!((2 + i..=3 + i).contains(&rev));
                }
            });
        }
        for i in 0..8 {
            barrier.wait();
            writer.running(stamp(3 + i))?;
            barrier.wait();
        }
        Ok(())
    })
}

#[test]
fn unit_exit_status_and_streams() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let run = || {
        std::process::Command::new(env!("CARGO_BIN_EXE_brrdctl"))
            .arg("unit")
            .env("BRRD_STATE_DB", &path)
            .output()
    };
    // A present unreadable store is a command failure.
    std::fs::write(&path, b"foreign data")?;
    let refused = run()?;
    assert_eq!(refused.status.code(), Some(3));
    assert!(refused.stdout.is_empty());
    assert!(!refused.stderr.is_empty());
    std::fs::remove_file(&path)?;
    let absent = run()?;
    assert_eq!(absent.status.code(), Some(0));
    assert!(String::from_utf8(absent.stdout)?.contains("never run"));
    assert!(absent.stderr.is_empty());
    let mut writer = Writer::open(&path, "boot-A", "exit-test", stamp(1), Limits::default())?;
    writer.running(stamp(2))?;
    let normal = run()?;
    assert_eq!(normal.status.code(), Some(0));
    assert!(String::from_utf8(normal.stdout)?.contains("Unit state as of revision 2"));
    assert!(normal.stderr.is_empty());
    Ok(())
}

#[test]
fn refusal_names_path_and_plain_reason_in_both_displays() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("unit.db");
    let verify = |reason: &str| -> Result<()> {
        let message = format!("Unit state: Unavailable ({}): {reason}", path.display());
        let lines = compare_exit("refusal", &path, clock(10), &[&message], 3)?;
        assert_eq!(lines, format!("{message}\nLast writer witness: unknown\n"));
        Ok(())
    };
    std::fs::write(&path, b"not a database file")?;
    verify("not a database file")?;
    std::fs::remove_file(&path)?;
    let w = Writer::open(&path, "boot-A", "refusal", stamp(1), Limits::default())?;
    w.stop(stamp(2))?;
    std::fs::remove_file(dir.path().join("unit.db-wal"))?;
    verify("required database sidecar files are missing")?;
    let status = std::process::Command::new("python3").args(["-c",
        "import sqlite3,sys; db=sqlite3.connect(sys.argv[1]); db.execute('PRAGMA journal_mode=DELETE'); db.execute('ALTER TABLE slots RENAME COLUMN next_action TO unexpected'); db.close()"])
        .arg(&path).status()?;
    assert!(status.success());
    verify("unsupported store format or invalid contents")?;
    Ok(())
}

#[test]
fn scroll_stops_at_last_full_viewport() -> Result<()> {
    struct Rows;
    impl SnapshotSource for Rows {
        fn snapshot(&mut self) -> brrd_core::Snapshot {
            panic!("unexpected discovery")
        }
        fn unit_report(&mut self) -> Vec<String> {
            (1..=40).map(|i| format!("row {i}")).collect()
        }
    }
    let mut app = App::new(Rows);
    app.intent(Intent::MoveDown);
    app.intent(Intent::Open);
    for (height, first, last) in [(24, 22, 40), (50, 1, 40), (24, 22, 40)] {
        let mut term = Terminal::new(TestBackend::new(80, height))?;
        term.draw(|f| app.draw(f))?;
        for _ in 0..80 {
            app.intent(Intent::MoveDown);
        }
        term.draw(|f| app.draw(f))?;
        let line = |y: u16| {
            (0..80)
                .map(|x| term.backend().buffer()[(x, y)].symbol())
                .collect::<String>()
                .trim_end()
                .to_string()
        };
        assert_eq!(line(4), format!("row {first}"));
        assert_eq!(line(4 + last - first), format!("row {last}"));
    }
    Ok(())
}

#[test]
fn local_store_in_both_binaries() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("observations.db");
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let mut w = Writer::open(
        &path,
        boot.trim(),
        "local-test",
        stamp(1),
        Limits::default(),
    )?;
    engine(&mut w, 1000, 500)?;
    w.stop(stamp(2000))?;

    let result = std::process::Command::new("python3")
        .arg("-B")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../brrd-config/tests/unit_store_check.py"
        ))
        .arg(env!("CARGO"))
        .arg(env!("CARGO_BIN_EXE_brrdctl"))
        .arg(&path)
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()?;
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(())
}

#[test]
#[ignore = "requires bubblewrap and unprivileged Linux namespaces"]
fn observer_store_in_both_binaries() -> Result<()> {
    let status = std::process::Command::new("python3")
        .arg("-B")
        .arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../brrd-config/tests/observer_store_check.py"
        ))
        .arg(env!("CARGO"))
        .arg(env!("CARGO_BIN_EXE_brrdctl"))
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()?;
    assert!(status.success(), "observer-to-utilities check failed");
    Ok(())
}

#[test]
fn pending_bridge_and_unrelated_fault_in_both_tools() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("state.db");
    let mut w = Writer::open(&path, "boot-A", "W", stamp(1), Limits::default())?;
    w.running(stamp(2))?;
    coverage(&mut w, Source::Host, 3, false)?;
    inventory(&mut w, 4)?;
    let view = Reader::open(&path)?.snapshot()?;
    let mut slot = view
        .slots
        .into_iter()
        .find(|s| s.slot == Slot::Gps)
        .unwrap();
    slot.attachment = Some(2);
    slot.model_key = None;
    slot.engine_gen = None;
    slot.state = SlotState::Faulted;
    for (time, reason) in [(5, PENDING_BRIDGE), (6, "Transport validation failed")] {
        publish(
            &mut w,
            Source::Host,
            EventKind::SlotChanged,
            time,
            reason,
            serde_json::json!({"slot":"gps","binding_gen":slot.binding_gen}),
            vec![Row::Slot(slot.clone())],
        )?;
        let text = compare(reason, &path, clock(time), &[reason])?;
        assert_eq!(text.contains("Receiver present. Identification pending.\nPosition and time: Current Pending (covered)"),time==5);
        assert_eq!(
            text.contains("Position and time: Current Faulted (covered)"),
            time == 6
        );
    }
    Ok(())
}

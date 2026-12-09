// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_core::store::{Clock, Lifecycle, Reader, WriterState};
use rusqlite::{Connection, OpenFlags};
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt},
    path::Path,
    process::{Child, Command},
    thread,
    time::{Duration, Instant},
};
use tempfile::TempDir;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn start(path: &Path, previous: &str) -> Result<Child> {
    let mut p = Command::new(env!("CARGO_BIN_EXE_brrd-hostd"))
        .arg(path)
        .spawn()?;
    let until = Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(s) = Reader::open(path).and_then(|mut r| r.snapshot()) {
            let w = &s.history_window[0];
            if w.lifecycle == Lifecycle::Running && w.evidence.writer_id != previous {
                return Ok(p);
            }
        }
        assert!(p.try_wait()?.is_none(), "writer exited before publishing");
        if Instant::now() > until {
            p.kill()?;
            p.wait()?;
            return Err("writer startup timeout".into());
        }
        thread::sleep(Duration::from_millis(10));
    }
}
#[test]
fn read_committed_wal() {
    if let Some(path) = std::env::var_os("BRRD_FIXTURE_STORE") {
        let path = Path::new(&path);
        let expected = std::env::var("BRRD_FIXTURE_REV")
            .unwrap()
            .parse::<u64>()
            .unwrap();
        let s = Reader::open(path).unwrap().snapshot().unwrap();
        assert_eq!(s.history_window[0].head_rev, expected);
        assert_eq!(s.events.last().unwrap().revision, expected);
        if std::env::var_os("BRRD_FIXTURE_SECOND_UID").is_some() {
            assert!(
                fs::OpenOptions::new().write(true).open(path).is_err(),
                "reader has write access"
            );
        }
        let plain = Command::new("python3")
            .args(["-c", include_str!("snapshot.py")])
            .arg(path)
            .output()
            .unwrap();
        assert!(
            plain.status.success(),
            "{}",
            String::from_utf8_lossy(&plain.stderr)
        );
        assert_eq!(
            serde_json::to_value(&s).unwrap(),
            serde_json::from_slice::<serde_json::Value>(&plain.stdout).unwrap()
        );
        eprintln!(
            "reader uid {}, store uid {}, revision {}",
            fs::metadata("/proc/self").unwrap().uid(),
            path.metadata().unwrap().uid(),
            expected
        );
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let sql: i64 = db
            .query_row("SELECT head_rev FROM history_window", [], |r| r.get(0))
            .unwrap();
        assert_eq!(sql as u64, expected);
    }
}
fn fresh_reader(path: &Path, probe: &Path) -> Result<String> {
    let s = Reader::open(path)?.snapshot()?;
    let w = &s.history_window[0];
    let mut cmd = if std::env::var_os("BRRD_FIXTURE_SECOND_UID").is_some() {
        let mut c = Command::new("setpriv");
        c.args([
            "--reuid",
            "65534",
            "--regid",
            &path.metadata()?.gid().to_string(),
            "--clear-groups",
        ])
        .arg(probe);
        c
    } else {
        Command::new(probe)
    };
    let output = cmd
        .args(["--exact", "read_committed_wal", "--nocapture"])
        .env("BRRD_FIXTURE_STORE", path)
        .env("BRRD_FIXTURE_REV", w.head_rev.to_string())
        .output()?;
    assert!(
        output.status.success(),
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    eprint!("{}", String::from_utf8_lossy(&output.stderr));
    Ok(w.evidence.writer_id.clone())
}
#[test]
fn new_readers_after_signal_crash_and_before_restart() -> Result<()> {
    let dir = TempDir::new_in("/tmp")?;
    fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o750))?;
    let probe = dir.path().join("reader");
    fs::copy(std::env::current_exe()?, &probe)?;
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o750))?;
    let path = dir.path().join("state.db");
    let mut daemon = start(&path, "")?;
    let id = fresh_reader(&path, &probe)?;
    assert!(
        !Command::new(env!("CARGO_BIN_EXE_brrd-hostd"))
            .arg(&path)
            .status()?
            .success()
    );
    assert!(
        Command::new("kill")
            .args(["-TERM", &daemon.id().to_string()])
            .status()?
            .success()
    );
    assert!(daemon.wait()?.success());
    fresh_reader(&path, &probe)?;
    assert_eq!(
        Reader::open(&path)?.snapshot()?.history_window[0].lifecycle,
        Lifecycle::Stopped
    );
    let mut daemon = start(&path, &id)?;
    daemon.kill()?;
    daemon.wait()?;
    let wal = dir.path().join("state.db-wal");
    assert!(
        wal.metadata()?.len() > 32,
        "crash fixture requires committed WAL pages"
    );
    fresh_reader(&path, &probe)?;
    let s = Reader::open(&path)?.snapshot()?;
    let head = &s.history_window[0];
    assert_eq!(head.lifecycle, Lifecycle::Running);
    assert_eq!(
        s.writer_status(Clock {
            boot: "next-boot",
            ms: 0,
            trusted_utc_ms: None
        })
        .state,
        WriterState::PreviousBoot
    );
    assert_eq!(
        head.evidence.age_ms(Clock {
            boot: "next-boot",
            ms: 0,
            trusted_utc_ms: None
        }),
        None
    );
    Ok(())
}

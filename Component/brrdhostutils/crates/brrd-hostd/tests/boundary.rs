// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Run explicitly on a Linux host with unprivileged bubblewrap namespaces.
use brrd_core::store::{ContainerName, Eligibility, Lifecycle, Reader, Runtime};
use rustix::fs::inotify::{self, CreateFlags, ReadFlags, WatchFlags};
use std::{
    fs,
    mem::MaybeUninit,
    os::unix::fs::{PermissionsExt, symlink},
    path::Path,
    process::Command,
};
use tempfile::TempDir;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
fn watch_tree(fd: &std::os::fd::OwnedFd, path: &Path, mask: WatchFlags) -> Result<usize> {
    inotify::add_watch(fd, path, mask)?;
    let mut count = 1;
    for child in fs::read_dir(path)? {
        let child = child?;
        if child.file_type()?.is_dir() {
            count += watch_tree(fd, &child.path(), mask)?;
        }
    }
    Ok(count)
}
#[test]
#[ignore = "requires bwrap, Linux user namespaces and a local read-only /usr mount"]
fn executable_write_boundary() -> Result<()> {
    let dir = TempDir::new()?;
    let root = dir.path().join("root");
    for path in [
        "usr",
        "proc",
        "state",
        "etc/udev/rules.d",
        "run/systemd/units",
        "run/user/42/systemd/units",
        "dev",
        "sys/bus/usb/devices/1-2",
        "var/lib/brrdfeeder-status",
        "tmp",
    ] {
        fs::create_dir_all(root.join(path))?;
    }
    for name in ["bin", "lib", "lib64"] {
        symlink(format!("usr/{name}"), root.join(name))?;
    }
    for (key, value) in [
        ("busnum", "1"),
        ("devnum", "2"),
        ("idVendor", "10c4"),
        ("idProduct", "ea60"),
    ] {
        fs::write(root.join("sys/bus/usb/devices/1-2").join(key), value)?;
    }
    fs::write(root.join("etc/passwd"), "brrdhouse:x:42:42::/:/bin/false\n")?;
    fs::write(
        root.join("etc/udev/rules.d/97-local.rules"),
        "# synthetic owner rule\n",
    )?;
    fs::write(
        root.join("var/lib/brrdfeeder-status/status.json"),
        r#"{"schema_version":1,"written_at":"1970-01-01T00:00:10Z","status_interval_secs":5,"heartbeat":{"gps":{"state":"degraded","sat_count":8,"last_reading_ms":10000,"hdop":1.2,"error_count":0},"position_status":{"state":"stale"}},"inventory":{},"links":{}}"#,
    )?;
    let shim = dir.path().join("systemctl");
    fs::write(
        &shim,
        r#"#!/bin/sh
if [ "$1" = "--no-pager" ]; then shift; fi
if [ "$1" = "--user" ]; then shift; fi
if [ "$1" != "show" ]; then echo unexpected > /unexpected-command; exit 1; fi
case "$2" in
  brrdfeeder-engine.service) echo ActiveState=active ;;
  brrdhouse.service) echo ActiveState=inactive ;;
  *) echo unexpected > /unexpected-unit; exit 1 ;;
esac
echo LoadState=loaded
"#,
    )?;
    fs::set_permissions(&shim, fs::Permissions::from_mode(0o755))?;
    // Prepare mount targets before arming the witness. All persistent writable
    // paths visible to the daemon are now in this synthetic tree.
    fs::write(root.join("observer"), "")?;
    fs::write(root.join("dev/null"), "")?;
    let port = root.join("dev/cybrrd_gps");
    fs::write(&port, "synthetic port sentinel")?;
    let watch = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let mask = WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MODIFY
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::ATTRIB
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO;
    let dirs = watch_tree(&watch, &root, mask)?;
    let port_watch = inotify::add_watch(&watch, &port, WatchFlags::OPEN)?;
    let state = inotify::add_watch(&watch, root.join("state"), mask)?;
    let status = Command::new("bwrap")
        .args([
            "--die-with-parent",
            "--unshare-user",
            "--unshare-pid",
            "--unshare-net",
            "--unshare-ipc",
            "--unshare-uts",
            "--clearenv",
            "--setenv",
            "PATH",
            "/usr/bin",
            "--bind",
        ])
        .arg(&root)
        .arg("/")
        .args(["--ro-bind", "/usr", "/usr", "--ro-bind"])
        .arg(shim)
        .arg("/usr/bin/systemctl")
        .arg("--ro-bind")
        .arg(env!("CARGO_BIN_EXE_brrd-hostd"))
        .arg("/observer")
        .args([
            "--proc",
            "/proc",
            "--remount-ro",
            "/proc",
            "--chdir",
            "/",
            "--",
            "/usr/bin/timeout",
            "--preserve-status",
            "--signal=TERM",
            "3",
            "/observer",
            "/state/state.db",
        ])
        .status()?;
    assert!(status.success(), "isolated observer failed");
    let mut bytes = [MaybeUninit::uninit(); 16384];
    let mut events = inotify::Reader::new(watch, &mut bytes);
    let mut writes = 0;
    loop {
        match events.next() {
            Ok(e) => {
                assert!(!e.events().contains(ReadFlags::QUEUE_OVERFLOW));
                assert_ne!(e.wd(), port_watch, "observer opened receiver port");
                assert_eq!(
                    e.wd(),
                    state,
                    "mutation outside observer state in synthetic host"
                );
                writes += 1;
            }
            Err(rustix::io::Errno::AGAIN) => break,
            Err(e) => return Err(e.into()),
        }
    }
    assert!(writes > 0);
    let s = Reader::open(&root.join("state/state.db"))?.snapshot()?;
    assert_eq!(s.history_window[0].lifecycle, Lifecycle::Stopped);
    assert_eq!(s.devices.len(), 1);
    assert_eq!(s.devices[0].eligibility, Eligibility::Unassigned);
    assert!(s.devices[0].candidate_keys.is_empty());
    assert!(s.model_evidence.is_empty());
    assert_eq!(s.receiver_status[0].satellites_used, Some(8));
    assert!(
        s.containers
            .iter()
            .any(|c| c.name == ContainerName::Engine && c.runtime == Runtime::Running)
    );
    assert!(
        s.containers
            .iter()
            .any(|c| c.name == ContainerName::Brrdhouse && c.runtime == Runtime::Stopped)
    );
    eprintln!(
        "watched directories {dirs}, state mutation events {writes}, outside mutation events 0, USB devices 1, units 2, reports 1"
    );
    Ok(())
}

#[test]
#[ignore = "requires bubblewrap, Linux namespaces, OpenSSL and a private Cargo target directory"]
fn verified_catalogue_observer() -> Result<()> {
    let status = Command::new("python3")
        .args(["-B", "../../tools/test-observer-catalogue.py", "-v"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .status()?;
    assert!(status.success(), "real observer catalogue tests failed");
    Ok(())
}

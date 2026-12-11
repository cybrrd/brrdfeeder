// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
#![forbid(unsafe_code)]
mod observer;
mod watch;
use brrd_core::catalogue::{INSTALLED_DIR, VerifiedCatalogue};
use brrd_core::store::{BATCH_MS, Method, RECONCILE_MS, WAL_RETRY_MS};
use brrd_hostd::{Limits, Result, Stamp, Writer, new_token, wal_budget_blocked};
use rustix::time::{ClockId, clock_gettime};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};
use std::path::Path;
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};
fn now() -> Stamp {
    let t = clock_gettime(ClockId::Boottime);
    Stamp {
        ms: t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000,
        utc_ms: Path::new("/run/systemd/timesync/synchronized")
            .is_file()
            .then(|| {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .ok()?
                    .as_millis()
                    .try_into()
                    .ok()
            })
            .flatten(),
    }
}
fn main() -> Result<()> {
    let mut args = std::env::args_os().skip(1);
    let path = PathBuf::from(args.next().ok_or("usage: brrd-hostd STORE")?);
    if args.next().is_some() {
        return Err("usage: brrd-hostd STORE".into());
    }
    run(&path, Path::new(INSTALLED_DIR))
}

fn run(path: &Path, catalogue_dir: &Path) -> Result<()> {
    let mut signals = Signals::new([SIGINT, SIGTERM])?;
    let (send, stop) = mpsc::channel();
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = send.send(());
        }
    });
    let loaded = VerifiedCatalogue::load(catalogue_dir);
    let catalogue = loaded.as_ref().map_err(String::as_str);
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let id = new_token()?;
    let mut writer = loop {
        match Writer::open(path, boot.trim(), &id, now(), Limits::default()) {
            Ok(w) => break w,
            Err(e) if wal_budget_blocked(e.as_ref()) => {
                if stopping(&stop, WAL_RETRY_MS) {
                    return Ok(());
                }
            }
            Err(e) => return Err(e),
        }
    };
    let mut activated = false;
    loop {
        let result = (|| {
            if !activated {
                observer::activate(&mut writer, catalogue, now())?;
                activated = true;
            }
            observe(&mut writer, &stop, catalogue)
        })();
        match result {
            Ok(()) => break,
            Err(e) if wal_budget_blocked(e.as_ref()) => {
                let since = now();
                loop {
                    let stopping = stopping(&stop, WAL_RETRY_MS);
                    match writer.disclose_wal_gap(since, now()) {
                        Ok(()) if stopping => return finish(writer),
                        Ok(()) => break,
                        Err(e) if wal_budget_blocked(e.as_ref()) => {
                            if stopping {
                                return Ok(());
                            }
                        }
                        Err(e) => return Err(e),
                    }
                }
                // All watch queues and partial observations are dropped. The next
                // pass subscribes, scans and reads each live source anew.
            }
            Err(e) => return Err(e),
        }
    }
    finish(writer)
}

fn finish(writer: Writer) -> Result<()> {
    match writer.stop(now()) {
        Err(e) if wal_budget_blocked(e.as_ref()) => Ok(()),
        result => result,
    }
}

fn stopping(stop: &mpsc::Receiver<()>, delay_ms: u64) -> bool {
    !matches!(
        stop.recv_timeout(Duration::from_millis(delay_ms)),
        Err(mpsc::RecvTimeoutError::Timeout)
    )
}

fn observe(
    writer: &mut Writer,
    stop: &mpsc::Receiver<()>,
    catalogue: observer::Catalogue<'_>,
) -> Result<()> {
    let mut sources = observer::LinuxStatus;
    let mut watch = watch::Watch::new(Path::new(observer::STATUS));
    let mut host = observer::Host::new(catalogue);
    let mut engine_watch = watch::Watch::new(Path::new(
        "/run/systemd/units/invocation:brrdfeeder-engine.service",
    ));
    let mut console_watch = observer::console_uid().ok().map(|uid| {
        watch::Watch::new(&PathBuf::from(format!(
            "/run/user/{uid}/systemd/units/invocation:brrdhouse.service"
        )))
    });
    let mut link_watch = watch::Watch::new(Path::new("/dev/cybrrd_gps"));
    let mut transport_watch = watch::Watch::new(Path::new("/run/brrdfeeder-gps/device"));
    let mut next = 0;
    loop {
        let status_changed = watch.changed();
        let unit_hints = [
            engine_watch.changed(),
            console_watch.as_mut().and_then(|watch| watch.changed()),
        ];
        let mapping_hints = [link_watch.changed(), transport_watch.changed()];
        let stamp = now();
        let full = stamp.ms >= next;
        let inventory_changed = host.observe(writer, full, now)?;
        if full
            || inventory_changed
            || mapping_hints.iter().any(Option::is_some)
            || unit_hints.iter().any(Option::is_some)
        {
            let engine = observer::units(
                writer,
                &mut sources,
                unit_hints.map(|hint| hint.unwrap_or(Method::Reconcile)),
                now,
            )?;
            let on_event = mapping_hints.contains(&Some(Method::Event))
                || unit_hints.contains(&Some(Method::Event))
                || (!full && inventory_changed);
            host.mapping(
                writer,
                engine.as_ref(),
                if on_event {
                    Method::Event
                } else {
                    Method::Reconcile
                },
                now,
            )?;
        }
        if full || status_changed.is_some() {
            observer::import(
                writer,
                &mut sources,
                status_changed.unwrap_or(Method::Reconcile),
                now,
            )?;
        }
        if full {
            writer.running(now())?;
            next = stamp.ms.saturating_add(RECONCILE_MS);
        }
        if stopping(stop, BATCH_MS) {
            return Ok(());
        }
    }
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
#![forbid(unsafe_code)]
mod clock;
mod observer;
mod watch;
use brrd_core::catalogue::{INSTALLED_DIR, VerifiedCatalogue};
use brrd_core::store::{BATCH_MS, Method, RECONCILE_MS, WAL_RETRY_MS};
use brrd_hostd::{Limits, Result, Writer, new_token, wal_budget_blocked};
use clock::Clock;
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};
use std::path::Path;
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};
fn main() -> Result<()> {
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("--version")) {
        println!("{} {}", env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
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
    let clock = Clock::start();
    let now = || clock.now();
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
            observe(&mut writer, &stop, catalogue, &clock)
        })();
        match result {
            Ok(()) => break,
            Err(e) if wal_budget_blocked(e.as_ref()) => {
                let since = now();
                loop {
                    let stopping = stopping(&stop, WAL_RETRY_MS);
                    match writer.disclose_wal_gap(since, now()) {
                        Ok(()) if stopping => return finish(writer, &clock),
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
    finish(writer, &clock)
}

fn finish(writer: Writer, clock: &Clock) -> Result<()> {
    match writer.stop(clock.now()) {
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
    clock: &Clock,
) -> Result<()> {
    let now = || clock.now();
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
        writer.set_utc_deadline(clock.poll());
        let stamp = now();
        let trust_changed = stamp.utc_ms.is_some() != writer.head().evidence.utc_trusted.0;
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
        if full || status_changed.is_some() || (trust_changed && stamp.utc_ms.is_some()) {
            observer::import(
                writer,
                &mut sources,
                status_changed.unwrap_or(Method::Reconcile),
                now,
            )?;
        }
        if full || trust_changed {
            writer.running(now())?;
        }
        if full {
            next = stamp.ms.saturating_add(RECONCILE_MS);
        }
        if stopping(stop, BATCH_MS) {
            return Ok(());
        }
    }
}

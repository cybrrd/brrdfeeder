// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
#![forbid(unsafe_code)]
mod observer;
mod watch;
use brrd_core::store::{Method, RECONCILE_MS};
use brrd_hostd::{Limits, Result, Stamp, Writer, new_token};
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
    let mut signals = Signals::new([SIGINT, SIGTERM])?;
    let (send, stop) = mpsc::channel();
    thread::spawn(move || {
        if signals.forever().next().is_some() {
            let _ = send.send(());
        }
    });
    let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id")?;
    let mut writer = Writer::open(&path, boot.trim(), &new_token()?, now(), Limits::default())?;
    let mut sources = observer::LinuxStatus;
    let mut watch = watch::Watch::new(Path::new(observer::STATUS));
    let mut next = 0;
    loop {
        let changed = watch.changed();
        let stamp = now();
        if stamp.ms >= next {
            observer::units(&mut writer, &mut sources, Method::Reconcile, stamp)?;
            observer::import(&mut writer, &mut sources, Method::Reconcile, stamp)?;
            writer.running(now())?;
            next = stamp.ms.saturating_add(RECONCILE_MS);
        } else if changed {
            observer::import(&mut writer, &mut sources, Method::Event, stamp)?;
        }
        if !matches!(
            stop.recv_timeout(Duration::from_millis(brrd_core::store::BATCH_MS)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ) {
            break;
        }
    }
    writer.stop(now())
}

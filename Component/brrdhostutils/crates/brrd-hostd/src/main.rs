// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
#![forbid(unsafe_code)]
use brrd_core::store::RECONCILE_MS;
use brrd_hostd::{Limits, Result, Stamp, Writer, new_token};
use rustix::time::{ClockId, clock_gettime};
use signal_hook::{
    consts::{SIGINT, SIGTERM},
    iterator::Signals,
};
use std::{path::PathBuf, sync::mpsc, thread, time::Duration};
fn now() -> Stamp {
    let t = clock_gettime(ClockId::Boottime);
    Stamp {
        ms: t.tv_sec as u64 * 1000 + t.tv_nsec as u64 / 1_000_000,
        utc_ms: None,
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
    writer.running(now())?;
    while matches!(
        stop.recv_timeout(Duration::from_millis(RECONCILE_MS)),
        Err(mpsc::RecvTimeoutError::Timeout)
    ) {
        writer.running(now())?;
    }
    writer.stop(now())
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Optional: a G2 record of every Remote ID frame the radios receive, for local files, for sending,
//! or both.
//!
//! Files are written only when `capture.g2_records` is set, and records are sent only when
//! `backhaul.remote_id_format` is `g2`. The receive loops hand each frame over before anything
//! filters it, and never wait. A frame that gives no record, or whose record is lost, is counted in a
//! drop report in the files, and in the log when records are sent.

use crate::backhaul::G2Sender;
use crate::clock_discipline::TimeTrust;
use crate::g2_input::{
    event_transport, kernel_synchronised, receiver_position, reception, reports, wifi,
    wifi_transport, Advertisement, Joiner, Report,
};
use crate::node_config::G2RecordsYaml;
use crate::sensor_gps::GpsFix;
use arc_swap::ArcSwap;
use cybrrd_rid_protocol::models::NodeLocation;
use cybrrd_rid_protocol::record::{Radio, Reception, Recorder, Transport};
use serde_json::Value;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{sync_channel, Receiver, RecvTimeoutError, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Several seconds of the busiest channel we have recorded. A frame is a few hundred bytes.
const QUEUE: usize = 4096;
const SYNC_EVERY: Duration = Duration::from_secs(10);
const REPORT_EVERY: Duration = Duration::from_secs(60);
/// How old a kernel stamp may be before it is taken to come from another clock.
const STAMP_LIMIT: Duration = Duration::from_secs(10);
/// Indexes `Shared::lost`.
const TRANSPORTS: [Transport; 4] = [
    Transport::Beacon,
    Transport::Nan,
    Transport::Bluetooth4,
    Transport::Bluetooth5,
];

/// Indexes `Shared::unseen`.
const RADIOS: [Radio; 2] = [Radio::Wifi, Radio::Bluetooth];

enum Item {
    Wifi {
        packet: Vec<u8>,
        configured: Option<u32>,
        reception: Reception,
    },
    Bluetooth {
        event: Vec<u8>,
        reception: Reception,
    },
    /// Write what is left, then answer.
    Finish(SyncSender<()>),
}

struct Shared {
    start: Instant,
    trust: Arc<TimeTrust>,
    place: Place,
    /// Frames the full queue turned away.
    lost: [AtomicU64; 4],
    /// Frames the operating system dropped before a receive loop could read them, on each of `RADIOS`.
    unseen: [AtomicU64; 2],
    sender: Option<G2Sender>,
}

/// What says where the receiver is.
pub struct Place {
    pub settings: NodeLocation,
    pub gps: Arc<ArcSwap<Option<GpsFix>>>,
}

/// Turns the system's running total for one open receiver into the increase since the last reading.
#[derive(Default)]
pub struct Total(u32);

impl Total {
    pub fn increase(&mut self, now: u32) -> u64 {
        now.wrapping_sub(std::mem::replace(&mut self.0, now)).into()
    }
}

/// The receive loops' end. Cloned into each.
#[derive(Clone)]
pub struct Tap {
    queue: SyncSender<Item>,
    shared: Arc<Shared>,
}

/// Start recording. `node_id` and the engine's own version go into every record.
pub fn start(
    files: Option<G2RecordsYaml>,
    sender: Option<G2Sender>,
    node_id: &str,
    trust: Arc<TimeTrust>,
    place: Place,
) -> io::Result<Tap> {
    if let Some(cfg) = &files {
        println!(
            "[g2-records] writing G2 records to {}, at most {} files of {} bytes",
            cfg.directory.display(),
            cfg.max_files,
            cfg.max_bytes
        );
    }
    println!(
        "[g2-records] {}",
        match sender {
            Some(_) => "sending G2, a record of every frame; G0 is not sent",
            None => "no G2 record is sent",
        }
    );
    let (tap, writer) = prepare(files, sender, node_id, trust, place, QUEUE);
    std::thread::Builder::new()
        .name("g2-records".into())
        .spawn(move || writer.run())?;
    Ok(tap)
}

fn prepare(
    files: Option<G2RecordsYaml>,
    sender: Option<G2Sender>,
    node: &str,
    trust: Arc<TimeTrust>,
    place: Place,
    size: usize,
) -> (Tap, Writer) {
    let (queue, items) = sync_channel(size);
    let shared = Arc::new(Shared {
        start: Instant::now(),
        trust,
        place,
        lost: Default::default(),
        unseen: Default::default(),
        sender,
    });
    let writer = Writer {
        items,
        recorder: Recorder::new(node, env!("CARGO_PKG_VERSION"), random),
        joiner: Joiner::default(),
        files: files.map(Files::new),
        report_every: REPORT_EVERY,
        shared: Arc::clone(&shared),
        since: SystemTime::now(),
        report: None,
        failing: false,
    };
    (Tap { queue, shared }, writer)
}

/// Sixteen bytes from the kernel. It can refuse only before it has gathered enough at boot.
fn random() -> [u8; 16] {
    let mut bytes = [0u8; 16];
    // SAFETY: the pointer and length describe `bytes`, which outlives the call.
    while unsafe { libc::getrandom(bytes.as_mut_ptr().cast(), bytes.len(), 0) } != 16 {
        std::thread::sleep(Duration::from_millis(10));
    }
    bytes
}

/// When a frame arrived, by the wall clock and since the recorder started.
///
/// The kernel stamps a packet as it arrives, with the wall clock that `now` reads. The capture loop
/// gets it up to a tenth of a second later, so the stamp is the better time.
fn arrival(stamp: SystemTime, now: SystemTime, monotonic: Duration) -> (SystemTime, Duration) {
    match now.duration_since(stamp) {
        Ok(waited) if waited <= STAMP_LIMIT => (stamp, monotonic.saturating_sub(waited)),
        _ => (now, monotonic),
    }
}

impl Tap {
    /// Offer one packet from the monitor interface. `configured` is the channel the radio was set to.
    pub fn wifi(&self, packet: &pcap::Packet<'_>, configured: Option<u32>) {
        let Some(transport) = wifi_transport(packet.data) else {
            return;
        };
        let stamp = Duration::new(
            u64::try_from(packet.header.ts.tv_sec).unwrap_or_default(),
            u32::try_from(packet.header.ts.tv_usec).unwrap_or_default() * 1000,
        );
        let (at, monotonic) = arrival(
            UNIX_EPOCH + stamp,
            SystemTime::now(),
            self.shared.start.elapsed(),
        );
        self.offer(
            transport,
            Item::Wifi {
                packet: packet.data.to_vec(),
                configured: configured.filter(|channel| *channel != 0),
                reception: self.reception(at, monotonic),
            },
        );
    }

    /// Offer one event from the Bluetooth controller.
    pub fn bluetooth(&self, event: &[u8]) {
        let Some(transport) = event_transport(event) else {
            return;
        };
        self.offer(
            transport,
            Item::Bluetooth {
                event: event.to_vec(),
                reception: self.reception(SystemTime::now(), self.shared.start.elapsed()),
            },
        );
    }

    /// Report frames the operating system dropped before the receive loop could read them.
    pub fn unseen(&self, radio: Radio, count: u64) {
        for (unseen, _) in self
            .shared
            .unseen
            .iter()
            .zip(RADIOS)
            .filter(|(_, r)| *r == radio)
        {
            unseen.fetch_add(count, Ordering::Relaxed);
        }
    }

    /// Write what is queued and a last drop report, waiting at most `limit`.
    pub fn finish(&self, limit: Duration) {
        let (done, wait) = sync_channel(1);
        let deadline = Instant::now() + limit;
        while self.queue.try_send(Item::Finish(done.clone())).is_err() {
            if Instant::now() >= deadline {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = wait.recv_timeout(deadline.saturating_duration_since(Instant::now()));
    }

    fn reception(&self, at: SystemTime, monotonic: Duration) -> Reception {
        let Shared { trust, place, .. } = &*self.shared;
        let fix = place.gps.load();
        let position = receiver_position(&place.settings, fix.as_ref().as_ref(), at);
        reception(at, monotonic, trust, kernel_synchronised(), position)
    }

    fn offer(&self, transport: Transport, item: Item) {
        let at = match &item {
            Item::Wifi { reception, .. } | Item::Bluetooth { reception, .. } => {
                reception.received_at_us
            }
            Item::Finish(_) => return,
        };
        let accepted = self.queue.try_send(item).is_ok();
        if let Some(sender) = &self.shared.sender {
            sender.queued(accepted, at);
        }
        if !accepted {
            for (lost, _) in self
                .shared
                .lost
                .iter()
                .zip(TRANSPORTS)
                .filter(|(_, t)| *t == transport)
            {
                lost.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

struct Writer {
    items: Receiver<Item>,
    recorder: Recorder,
    joiner: Joiner,
    files: Option<Files>,
    report_every: Duration,
    shared: Arc<Shared>,
    /// Start of the interval the next drop report covers.
    since: SystemTime,
    /// A drop report not yet written.
    report: Option<Value>,
    failing: bool,
}

impl Writer {
    fn run(mut self) {
        let (mut synced, mut reported) = (Instant::now(), Instant::now());
        loop {
            match self.items.recv_timeout(SYNC_EVERY.min(self.report_every)) {
                Ok(Item::Finish(done)) => {
                    self.write_unfinished();
                    self.write_report();
                    self.sync();
                    let _ = done.send(());
                }
                Ok(item) => self.write_item(item),
                // Nothing came for a while, so neither will the rest of an advertisement.
                Err(RecvTimeoutError::Timeout) => self.write_unfinished(),
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if reported.elapsed() >= self.report_every {
                reported = Instant::now();
                self.write_report();
            }
            if synced.elapsed() >= SYNC_EVERY {
                synced = Instant::now();
                self.sync();
            }
        }
        self.write_unfinished();
        self.write_report();
        self.sync();
    }

    fn write_advertisements(&mut self, advertisements: Vec<Advertisement>) {
        for a in advertisements {
            let records = self.recorder.bluetooth(&a.data, a.controller, &a.reception);
            let transport = Transport::of_bluetooth(&a.controller);
            self.write(transport, &records, a.reception.received_at_us);
        }
    }

    fn write_unfinished(&mut self) {
        let unfinished = self.joiner.expired(u64::MAX);
        self.write_advertisements(unfinished);
    }

    fn write_item(&mut self, item: Item) {
        match item {
            Item::Wifi {
                packet,
                configured,
                reception,
            } => {
                let Some(transport) = wifi_transport(&packet) else {
                    return;
                };
                match wifi(&packet, configured, reception) {
                    Ok((frame, reception)) => {
                        let records = self.recorder.wifi(frame, &reception);
                        self.write(transport, &records, reception.received_at_us);
                    }
                    Err(reason) => self.recorder.drop_frame(transport, reason),
                }
            }
            Item::Bluetooth { event, reception } => {
                for report in reports(&event) {
                    match report {
                        Report::Whole {
                            data,
                            controller,
                            rssi_dbm,
                            piece,
                        } => {
                            let reception = Reception {
                                rssi_dbm,
                                ..reception
                            };
                            let done = self.joiner.add(piece, data, controller, reception);
                            self.write_advertisements(done);
                        }
                        Report::Unusable { transport, reason } => {
                            self.recorder.drop_frame(transport, reason);
                        }
                    }
                }
            }
            Item::Finish(_) => {}
        }
    }

    /// The records of one frame go to the files together or not at all. Sending does not depend on
    /// the files, nor they on it.
    fn write(&mut self, transport: Transport, records: &[Value], received_at_us: u64) {
        if let Some(sender) = &self.shared.sender {
            for record in records {
                sender.send(record, received_at_us);
            }
        }
        if !records.is_empty() && !self.put(records) {
            self.recorder.drop_frame(transport, "write_failed");
        }
    }

    fn write_report(&mut self) {
        for (lost, transport) in self.shared.lost.iter().zip(TRANSPORTS) {
            for _ in 0..lost.swap(0, Ordering::Relaxed) {
                self.recorder.drop_frame(transport, "queue_full");
            }
        }
        for (unseen, radio) in self.shared.unseen.iter().zip(RADIOS) {
            self.recorder
                .lost_unseen(radio, unseen.swap(0, Ordering::Relaxed));
        }
        // One that could not be written is tried again first. The counts since then stay in the
        // recorder, for the next.
        if self.report.is_none() {
            let now = SystemTime::now();
            self.report = self.recorder.take_drops(micros(self.since), micros(now));
            self.since = now;
            if let (Some(report), Some(_)) = (&self.report, &self.shared.sender) {
                println!("[g2-records] frames without a record: {report}");
            }
        }
        if let Some(report) = self.report.take() {
            if !self.put(std::slice::from_ref(&report)) {
                self.report = Some(report);
            }
        }
    }

    fn sync(&self) {
        if let Some(files) = &self.files {
            files.sync();
        }
    }

    fn put(&mut self, records: &[Value]) -> bool {
        let Some(files) = &mut self.files else {
            return true;
        };
        let lines: String = records.iter().map(|r| format!("{r}\n")).collect();
        match files.append(lines.as_bytes()) {
            Ok(()) => {
                if std::mem::take(&mut self.failing) {
                    eprintln!("[g2-records] writing again");
                }
                true
            }
            Err(error) => {
                if !std::mem::replace(&mut self.failing, true) {
                    eprintln!("[g2-records] cannot write; lost records are counted: {error}");
                }
                false
            }
        }
    }
}

fn micros(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_micros() as u64
}

/// Numbered files, the oldest removed to keep to the limit. The number only grows, so the order does
/// not depend on the clock.
struct Files {
    cfg: G2RecordsYaml,
    active: Option<(File, u64)>,
}

impl Files {
    fn new(cfg: G2RecordsYaml) -> Self {
        Self { cfg, active: None }
    }

    fn append(&mut self, lines: &[u8]) -> io::Result<()> {
        let size = lines.len() as u64;
        let (mut file, used) = match self.active.take() {
            Some((file, used)) if used + size <= self.cfg.max_bytes => (file, used),
            full => {
                if let Some((file, _)) = full {
                    file.sync_data()?;
                }
                (self.open_next()?, 0)
            }
        };
        if let Err(error) = file.write_all(lines) {
            // Take back a partial line and stay in this file: a full disk must not cost older ones.
            if file.set_len(used).is_ok() {
                self.active = Some((file, used));
            }
            return Err(error);
        }
        self.active = Some((file, used + size));
        Ok(())
    }

    fn open_next(&self) -> io::Result<File> {
        fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(&self.cfg.directory)?;
        let mut numbers = Vec::new();
        for entry in fs::read_dir(&self.cfg.directory)? {
            numbers.extend(entry?.file_name().to_str().and_then(number));
        }
        numbers.sort_unstable();
        let next = numbers.last().map_or(1, |last| last + 1);
        // Room first: a failed open must not leave more files behind on every retry.
        let surplus = (numbers.len() + 1).saturating_sub(self.cfg.max_files);
        for old in &numbers[..surplus] {
            fs::remove_file(self.path(*old))?;
        }
        OpenOptions::new()
            .append(true)
            .create_new(true)
            .mode(0o600)
            .open(self.path(next))
    }

    fn path(&self, number: u64) -> PathBuf {
        self.cfg.directory.join(format!("g2-{number:020}.jsonl"))
    }

    fn sync(&self) {
        if let Some((file, _)) = &self.active {
            if let Err(error) = file.sync_data() {
                eprintln!("[g2-records] cannot flush to disk: {error}");
            }
        }
    }
}

fn number(name: &str) -> Option<u64> {
    let digits = name.strip_prefix("g2-")?.strip_suffix(".jsonl")?;
    (digits.len() == 20).then(|| digits.parse().ok()).flatten()
}

#[cfg(test)]
#[path = "g2_records_tests.rs"]
mod tests;

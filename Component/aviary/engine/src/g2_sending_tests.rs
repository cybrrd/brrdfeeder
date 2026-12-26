// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! From a packet as the radio delivers it to the server, with `backhaul.remote_id_format: g2`.
use super::*;
use crate::nats_publisher::tests::{until, Fixture, Peer};
use crate::nats_publisher::NatsHandle;
use crate::outage_spool::DEFAULT_CAP;
use crate::telemetry_loss::{Boundary, Gap};

const SUBJECT: &str = "cybrrd.telemetry.frame.rid.test-node";

/// A recorder that sends, with its writer not yet running.
fn sending(f: &Fixture, files: Option<G2RecordsYaml>, queue: usize) -> (Tap, Writer, NatsHandle) {
    let handle = f.start();
    let sender = G2Sender::new(handle.clone(), f.counters.clone(), "test-node");
    let trust = Arc::new(TimeTrust::new());
    let (tap, writer) = prepare(files, Some(sender), "test-node", trust, place(), queue);
    (tap, writer, handle)
}

/// One packet through the step the capture loop runs. G0 records have nowhere to go, as in main.
fn receive(packet: &[u8], at: SystemTime, tap: &Tap) {
    let mut pipeline = pipeline(None, 0);
    assert!(with_packet(packet, at, |p| {
        capture::receive(p, Some(tap), None, &mut pipeline)
    }));
}

fn beacon() -> Vec<u8> {
    monitor(0, &data(&vector("bcn-ordinary")[0]))
}

async fn finish(tap: &Tap) {
    let tap = tap.clone();
    tokio::task::spawn_blocking(move || tap.finish(Duration::from_secs(20)))
        .await
        .unwrap();
}

fn gaps(f: &Fixture) -> Vec<Gap> {
    f.counters.loss.lock().unwrap().gaps()
}

/// Every vector over both radios, with the server away until the engine has stopped.
#[tokio::test(flavor = "multi_thread")]
async fn what_is_recorded_is_sent_once_in_order_and_unchanged() {
    let dir = Dir::new("sent");
    let f = Fixture::new(DEFAULT_CAP);
    let (tap, writer, handle) = sending(&f, Some(dir.config()), QUEUE);
    std::thread::spawn(move || writer.run());
    let expected = expected();
    let sensor = sensor(Some(tap.clone()));
    for id in expected["vectors"]["wifi"].as_object().unwrap().keys() {
        for frame in vector(id) {
            receive(&monitor(0, &data(&frame)), SystemTime::now(), &tap);
        }
    }
    for id in expected["vectors"]["bluetooth"].as_object().unwrap().keys() {
        for frame in vector(id) {
            let _ = sensor.receive(&vector_event(&frame));
        }
    }
    finish(&tap).await;
    let written: Vec<Vec<u8>> = dir
        .names()
        .iter()
        .flat_map(|n| {
            let text = fs::read_to_string(dir.0.join(n)).unwrap();
            text.lines()
                .map(|l| l.as_bytes().to_vec())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_eq!(written.len(), 18);
    assert!(
        handle.status.spool_bytes.load(Ordering::Relaxed) > 0,
        "not safe on disk when the engine ends"
    );

    let peer = Peer::start(&f, true).await;
    assert!(handle.rotate_credentials().await); // Connects now instead of after the next wait.
    until(
        || handle.status.spool_bytes.load(Ordering::Relaxed) == 0,
        60,
    )
    .await;
    assert!(*peer.seen.lock().unwrap() == written, "sent is not written");
    let subjects = peer.subjects.lock().unwrap();
    assert!(subjects.len() == 18 && subjects.iter().all(|s| s == SUBJECT));
    assert!(gaps(&f).is_empty());
    assert_eq!(f.counters.drain(), (0, 0, 0, 0));
}

#[tokio::test(flavor = "multi_thread")]
async fn every_frame_is_sent_with_or_without_files() {
    let unwritable = Dir::new("sent-unwritable");
    fs::write(&unwritable.0, "a file where the directory should be").unwrap();
    for files in [None, Some(unwritable.config())] {
        let f = Fixture::new(DEFAULT_CAP);
        let peer = Peer::start(&f, true).await;
        let (tap, writer, _handle) = sending(&f, files, QUEUE);
        std::thread::spawn(move || writer.run());
        // Enough that records sent without waiting for one another would change places.
        for _ in 0..200 {
            receive(&beacon(), SystemTime::now(), &tap);
        }
        finish(&tap).await;
        until(|| peer.seen.lock().unwrap().len() >= 200, 60).await;
        let seen = peer.seen.lock().unwrap();
        let numbers: Vec<_> = seen
            .iter()
            .map(|m| serde_json::from_slice::<Value>(m).unwrap())
            .map(|r| r["identity"]["capture_sequence"].as_u64().unwrap())
            .collect();
        assert_eq!(numbers, Vec::from_iter(0..200));
        assert_eq!(f.counters.drain(), (0, 0, 0, 0));
    }
}

/// The drop report speaks of files only where files are kept.
#[tokio::test(flavor = "multi_thread")]
async fn without_files_no_file_is_reported_as_failed() {
    let f = Fixture::new(DEFAULT_CAP);
    let (tap, mut writer, _handle) = sending(&f, None, QUEUE);
    receive(&beacon(), SystemTime::now(), &tap);
    let drops = tokio::task::spawn_blocking(move || {
        let item = writer.items.recv().unwrap();
        writer.write_item(item);
        writer.recorder.take_drops(0, 1)
    });
    assert_eq!(drops.await.unwrap(), None);
}

/// A loss is reported by when the frame was received, not when sending it was tried.
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_sent_is_counted_as_lost() {
    let at = |seconds| SystemTime::now() - Duration::from_secs(seconds);
    let ms = |time| micros(time) / 1000;

    // The disk buffer holds one record.
    let (first, last) = (at(6), at(3));
    let f = Fixture::new(9_000);
    let (tap, writer, _handle) = sending(&f, None, QUEUE);
    std::thread::spawn(move || writer.run());
    for time in [at(9), first, last] {
        receive(&beacon(), time, &tap);
    }
    finish(&tap).await;
    assert_eq!(f.counters.drain(), (0, 2, 0, 0));
    let spool = |count| Gap {
        boundary: Boundary::OutageSpool,
        count,
        first_capture_ms: ms(first),
        last_capture_ms: ms(last),
    };
    assert_eq!(gaps(&f), [spool(2)]);

    // The queue holds one frame and nobody reads it.
    let f = Fixture::new(DEFAULT_CAP);
    let (tap, writer, _handle) = sending(&f, None, 1);
    for time in [at(9), first, last] {
        receive(&beacon(), time, &tap);
    }
    assert_eq!(f.counters.drain(), (2, 0, 0, 0));
    let queue = Gap {
        boundary: Boundary::CaptureBackhaul,
        ..spool(2)
    };
    assert_eq!(gaps(&f), [queue]);
    assert!(f.counters.loss.lock().unwrap().impaired());
    // Room again: the next frame ends the gap.
    std::thread::spawn(move || writer.run());
    finish(&tap).await;
    receive(&beacon(), SystemTime::now(), &tap);
    assert!(!f.counters.loss.lock().unwrap().impaired());
}

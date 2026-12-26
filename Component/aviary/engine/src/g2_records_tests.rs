// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! From a packet as the radio delivers it to a line in a file.
use super::*;
use crate::audit::DropCounters;
use crate::capture::{self, ForwardContext, PostParse};
use crate::g2_input::extended_report;
use crate::rid_ble::RidBle;
use cybrrd_rid_protocol::models::{Node, NodeLocation, PositionSource};
use cybrrd_rid_protocol::record::ReceiverPosition;
use serde_json::json;
use std::collections::HashSet;
use std::os::unix::fs::PermissionsExt;

#[path = "g2_sending_tests.rs"]
mod sending;

const VECTORS: &str =
    include_str!("../../cybrrd-rid-protocol/tests/conformance/vectors/transports.jsonl");
const REMOTE_ID_AD: [u8; 5] = [0x16, 0xFA, 0xFF, 0x0D, 0x01];

fn expected() -> Value {
    serde_json::from_str(include_str!("../tests/fixtures/g2-records/expected.json")).unwrap()
}

fn place() -> Place {
    let settings = &expected()["receiver_position"]["configured"];
    Place {
        settings: NodeLocation {
            lat: settings["latitude"].as_f64().unwrap(),
            lon: settings["longitude"].as_f64().unwrap(),
            alt_m: settings["altitude_m"].as_f64().unwrap() as f32,
            position_source: Some(PositionSource::ConfigStatic),
        },
        gps: Arc::default(),
    }
}

fn settings() -> Option<ReceiverPosition> {
    receiver_position(&place().settings, None, UNIX_EPOCH)
}

struct Dir(PathBuf);
impl Dir {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("g2-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        Self(path)
    }
    fn config(&self) -> G2RecordsYaml {
        G2RecordsYaml {
            directory: self.0.clone(),
            ..Default::default()
        }
    }
    fn names(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        names
    }
    /// Every line of every file, each a whole JSON object.
    fn lines(&self) -> Vec<Value> {
        self.names()
            .iter()
            .flat_map(|n| {
                let text = fs::read_to_string(self.0.join(n)).unwrap();
                assert!(text.is_empty() || text.ends_with('\n'), "a cut line in {n}");
                text.lines()
                    .map(|l| serde_json::from_str(l).unwrap())
                    .collect::<Vec<Value>>()
            })
            .collect()
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
        let _ = fs::remove_file(&self.0);
    }
}

fn vector(id: &str) -> Vec<Value> {
    let v = VECTORS
        .lines()
        .map(|l| serde_json::from_str::<Value>(l).unwrap())
        .find(|v| v["id"] == id)
        .unwrap();
    v["frames"].as_array().unwrap().clone()
}

fn data(frame: &Value) -> Vec<u8> {
    hex::decode(frame["hex"].as_str().unwrap()).unwrap()
}

/// A monitor-mode packet: channel 6, 1 Mbit/s, -61 dBm.
fn monitor(flags: u8, frame: &[u8]) -> Vec<u8> {
    let mut p = vec![0, 0, 15, 0, 0x2E, 0, 0, 0, flags, 2];
    p.extend(2437u16.to_le_bytes());
    p.extend([0xA0, 0, (-61i8) as u8]);
    p.extend(frame);
    p
}

/// One packet through the step the capture loop runs, with the recorder on.
fn offer(data: &[u8], tap: &Tap) {
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let mut pipeline = pipeline(tx, 60_000);
    assert!(with_packet(data, SystemTime::now(), |p| {
        capture::receive(p, Some(tap), None, &mut pipeline)
    }));
}

fn with_packet<R>(data: &[u8], at: SystemTime, f: impl FnOnce(&pcap::Packet<'_>) -> R) -> R {
    let at = at.duration_since(UNIX_EPOCH).unwrap();
    let header = pcap::PacketHeader {
        ts: libc::timeval {
            tv_sec: at.as_secs() as _,
            tv_usec: at.subsec_micros().into(),
        },
        caplen: data.len() as u32,
        len: data.len() as u32,
    };
    f(&pcap::Packet {
        header: &header,
        data,
    })
}

/// One extended report header: random address, event type, PHYs, signal strength.
fn extended(flags: u16, phys: (u8, u8), rssi: i8, data: &[u8]) -> Vec<u8> {
    let mut h = flags.to_le_bytes().to_vec();
    h.extend([1, 1, 0x53, 0, 0x5E, 0, 0xC2, phys.0, phys.1]);
    h.extend([if flags & 0x10 == 0 { 5 } else { 0xFF }, 127, rssi as u8]);
    h.extend([0; 9]);
    h.push(data.len() as u8);
    h.extend(data);
    h
}

fn legacy(kind: u8, rssi: i8, data: &[u8]) -> Vec<u8> {
    let mut h = vec![kind, 1, 1, 0x53, 0, 0x5E, 0, 0xC2, data.len() as u8];
    h.extend(data);
    h.push(rssi as u8);
    h
}

fn event(kind: u8, reports: &[Vec<u8>]) -> Vec<u8> {
    let body = reports.concat();
    let length = u8::try_from(body.len() + 2).expect("longer than an event can be");
    let mut e = vec![4, 0x3E, length, kind, reports.len() as u8];
    e.extend(body);
    e
}

fn vector_event(frame: &Value) -> Vec<u8> {
    let phy = if frame["phy"] == "le_coded" { 3 } else { 1 };
    let flags = if frame["extended"] == true { 0 } else { 0x10 };
    let second = if flags == 0 { phy } else { 0 };
    event(0x0D, &[extended(flags, (phy, second), -70, &data(frame))])
}

fn begin(dir: &Dir) -> Tap {
    start(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
    )
    .unwrap()
}

/// The records and the drop reports in the files, once the writer is done.
fn finished(dir: &Dir, tap: &Tap) -> (Vec<Value>, Vec<Value>) {
    tap.finish(Duration::from_secs(20));
    if !dir.0.exists() {
        return Default::default();
    }
    dir.lines()
        .into_iter()
        .partition(|l| l.get("identity").is_some())
}

fn counts(reports: &[Value]) -> Vec<(String, String, u64)> {
    let text = |v: &Value| v.as_str().unwrap().to_owned();
    reports
        .iter()
        .flat_map(|r| r["counts"].as_array().unwrap())
        .map(|c| {
            let count = c["count"].as_u64().unwrap();
            (text(&c["transport"]), text(&c["reason"]), count)
        })
        .collect()
}

fn wanted(case: &Value) -> Vec<(String, String, u64)> {
    let Some(c) = case.get("counted") else {
        return Vec::new();
    };
    let text = |i: usize| c[i].as_str().unwrap().to_owned();
    vec![(text(0), text(1), 1)]
}

#[test]
fn every_vector_frame_received_is_on_disk() {
    let dir = Dir::new("vectors");
    let expected = expected();
    let before = SystemTime::now();
    let tap = begin(&dir);
    let mut direct = Recorder::new("test-node", env!("CARGO_PKG_VERSION"), || [0; 16]);
    let mut want = Vec::new();
    // Evidence for the direct recorder. What differs by moment is compared on its own below.
    let base = reception(
        before,
        Duration::ZERO,
        &TimeTrust::new(),
        Some(false),
        settings(),
    );
    for (id, count) in expected["vectors"]["wifi"].as_object().unwrap() {
        for frame in vector(id) {
            let packet = monitor(0, &data(&frame));
            offer(&packet, &tap);
            let (frame, r) = wifi(&packet, None, base).unwrap();
            let records = direct.wifi(frame, &r);
            assert_eq!(records.len(), 1);
            want.extend(records.into_iter().map(|r| (r, hex::encode(frame))));
        }
        assert_eq!(vector(id).len() as u64, count.as_u64().unwrap(), "{id}");
    }
    for (id, count) in expected["vectors"]["bluetooth"].as_object().unwrap() {
        for frame in vector(id) {
            let event = vector_event(&frame);
            tap.bluetooth(&event);
            let (controller, rssi_dbm) =
                extended_report(event[5..].first_chunk().unwrap()).unwrap();
            let r = Reception { rssi_dbm, ..base };
            let records = direct.bluetooth(&data(&frame), controller, &r);
            assert_eq!(records.len(), 1);
            want.extend(records.into_iter().map(|r| (r, hex::encode(data(&frame)))));
        }
        assert_eq!(vector(id).len() as u64, count.as_u64().unwrap(), "{id}");
    }
    let (records, reports) = finished(&dir, &tap);
    let after = SystemTime::now();
    assert_eq!((records.len(), reports.len()), (18, 0));

    let mut ids = HashSet::new();
    let mut last = 0;
    for (n, (mut got, (mut want, raw))) in records.into_iter().zip(want).enumerate() {
        assert_eq!(got["reception"]["raw_frame_hex"], raw, "frame {n}");
        assert_eq!(got["identity"]["capture_sequence"], n);
        assert_eq!(got["node"]["node_id"], "test-node");
        assert_eq!(got["node"]["software_version"], env!("CARGO_PKG_VERSION"));
        assert_eq!(got["ecologee_protocol"], "RemoteID_F3411_22a");
        assert_eq!(got["ecologee_protocol_version"], "0.6.0");
        let id = got["identity"]["observation_id"]
            .as_str()
            .unwrap()
            .to_owned();
        assert_eq!((id.len(), &id[14..15]), (36, "4"), "a random UUID");
        assert!(ids.insert(id), "an observation ID given twice");

        let at = got["reception"]["received_at_utc"].as_str().unwrap();
        let at = chrono::DateTime::parse_from_rfc3339(at).unwrap();
        assert!(micros(before) <= at.timestamp_micros() as u64);
        assert!(at.timestamp_micros() as u64 <= micros(after));
        let monotonic = got["reception"]["monotonic_ns"].as_u64().unwrap();
        assert!(
            monotonic >= last && u128::from(monotonic) <= tap.shared.start.elapsed().as_nanos()
        );
        last = monotonic;
        let trust = match kernel_synchronised() {
            Some(true) => ("trusted", "network"),
            Some(false) => ("untrusted", "system"),
            None => ("unknown", "system"),
        };
        assert_eq!(got["reception"]["clock_trust"], trust.0);
        assert_eq!(got["reception"]["clock_source"], trust.1);

        // The rest is what the recorder makes of the same frame.
        for r in [&mut got, &mut want] {
            r["identity"]["observation_id"].take();
            for key in [
                "received_at_utc",
                "monotonic_ns",
                "clock_trust",
                "clock_source",
            ] {
                r["reception"][key].take();
            }
            let messages = match r["pack"]["messages"].as_array_mut() {
                Some(m) => m.iter_mut().collect(),
                None => vec![&mut r["message"]],
            };
            for m in messages {
                if m.get("timestamp").is_some() {
                    m["timestamp"].take(); // Its hour follows the reception time.
                }
            }
            for i in r["inferences"].as_array_mut().into_iter().flatten() {
                i.as_object_mut()
                    .unwrap()
                    .retain(|k, _| !k.contains("observation"));
                // The seconds since the earlier message follow the reception time too.
                let basis = i["basis"].as_str().unwrap();
                if let Some((before, _)) = basis.rsplit_once(" s before") {
                    i["basis"] = json!(before.rsplit_once(' ').unwrap().0);
                }
            }
        }
        assert_eq!(got, want, "frame {n}");
    }
}

#[test]
fn a_wifi_packet_is_recorded_or_counted() {
    let beacon = data(&vector("bcn-ordinary")[0]);
    let nan = data(&vector("nan-ordinary")[0]);
    let mut plain = beacon[..36].to_vec();
    plain.extend([0, 3, b'a', b'b', b'c']);
    let with_check = |frame: &[u8]| [frame, &[1, 2, 3, 4]].concat();
    let overlong = |frame: &[u8]| {
        let mut p = monitor(0, frame);
        (p[2], p[3]) = (0xFF, 0xFF);
        p
    };
    let packet = |name: &str| match name {
        "ordinary" => monitor(0, &beacon),
        "no signal strength, channel or rate in the header" => {
            [&[0, 0, 8, 0, 0, 0, 0, 0], &beacon[..]].concat()
        }
        "check sequence attached" => monitor(0x10, &with_check(&beacon)),
        "bad check sequence" => monitor(0x50, &with_check(&beacon)),
        "check sequence cut" => monitor(0x10, &beacon[..3]),
        "header longer than the packet, beacon payload" => overlong(&beacon),
        "header longer than the packet, NAN payload" => overlong(&nan),
        "header longer than the packet, no Remote ID" => overlong(&plain),
        "beacon without Remote ID" => monitor(0, &plain),
        "data frame" => monitor(0, &[&[0x08], &beacon[1..]].concat()),
        other => panic!("{other}"),
    };
    let expected = expected();
    let cases = expected["wifi"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 10);
    for case in cases {
        let dir = Dir::new("wifi-case");
        let tap = begin(&dir);
        offer(&packet(case["name"].as_str().unwrap()), &tap);
        let (records, reports) = finished(&dir, &tap);
        assert_eq!(records.len(), usize::from(case["record"] == true), "{case}");
        for r in &records {
            assert_eq!(
                r["reception"]["raw_frame_hex"],
                hex::encode(&beacon),
                "{case}"
            );
        }
        assert_eq!(counts(&reports), wanted(case), "{case}");
    }
}

#[test]
fn a_bluetooth_report_is_recorded_or_counted() {
    let bt4 = data(&vector("bt4-location-first")[0]);
    let bt5 = data(&vector("bt5-ordinary")[0]);
    let other = [2, 1, 6, 3, 0xFF, 0x4C, 0];
    let coded = |flags| extended(flags, (3, 3), -70, &bt5);
    let one = |report| event(0x0D, &[report]);
    let make = |name: &str| match name {
        "legacy report" => event(2, &[legacy(3, -70, &bt4)]),
        "legacy report, connectable" => event(2, &[legacy(0, -70, &bt4)]),
        "legacy report, no signal strength" => event(2, &[legacy(3, 127, &bt4)]),
        "legacy report without Remote ID" => event(2, &[legacy(3, -70, &other)]),
        "extended report" => one(coded(0)),
        "extended report, connectable" => one(coded(1)),
        "extended report, no signal strength" => one(extended(0, (3, 3), 127, &bt5)),
        "extended report, anonymous" => {
            let mut r = coded(0);
            r[2] = 0xFF;
            one(r)
        }
        "extended report on LE 1M only" => one(extended(0, (1, 1), -70, &bt5)),
        "extended report, more data to come" => one(coded(0x20)),
        "extended report, cut by the controller" => one(coded(0x40)),
        "extended report, reserved data status" => one(coded(0x60)),
        "extended report, unlisted PHY" => one(extended(0, (4, 3), -70, &bt5)),
        "fragment without Remote ID" => one(extended(0x20, (3, 3), -70, &other)),
        "two reports, the second cut" => {
            // One event holds at most 255 bytes, so the first is a pack of one message.
            let short = data(&vector("bt4-carries-pack")[0]);
            let first = extended(0, (3, 3), -70, &short);
            let second = extended(0, (3, 3), -70, &REMOTE_ID_AD);
            let mut e = event(0x0D, &[first, second]);
            e.pop();
            e[2] -= 1;
            e
        }
        "fewer reports than the event says" => {
            let mut e = one(coded(0));
            e[4] = 2;
            e
        }
        "event length wrong" => {
            let mut e = one(coded(0));
            e[2] -= 1;
            e
        }
        "bytes after the last report" => {
            let mut e = one(coded(0));
            e.extend(REMOTE_ID_AD);
            e[2] += REMOTE_ID_AD.len() as u8;
            e
        }
        "another event" => vec![4, 0x3E, 2, 0x0A, 0],
        other => panic!("{other}"),
    };
    let expected = expected();
    let cases = expected["bluetooth"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 19);
    for case in cases {
        let name = case["name"].as_str().unwrap();
        let dir = Dir::new("ble-case");
        let tap = begin(&dir);
        let today = sensor(Some(tap.clone()))
            .receive(&make(name))
            .map_or_else(|_| json!("error"), |(_, ads, _)| json!(ads.len()));
        assert_eq!(today, case["today"], "{name}");
        let (records, reports) = finished(&dir, &tap);
        assert_eq!(json!(records.len()), case["records"], "{name}");
        assert_eq!(counts(&reports), wanted(case), "{name}");
        for r in &records {
            let silent = name.ends_with("no signal strength");
            assert_eq!(r["reception"].get("rssi_dbm").is_none(), silent, "{name}");
        }
    }
}

fn sensor(tap: Option<Tap>) -> RidBle {
    RidBle(
        Default::default(),
        Arc::new(arc_swap::ArcSwapOption::empty()),
        Default::default(),
        tap,
    )
}

/// The rest of the engine's receive path, as main builds it.
fn pipeline(
    tx: impl Into<Option<tokio::sync::mpsc::Sender<cybrrd_rid_protocol::models::NormalizedTelemetry>>>,
    dedup_window_ms: u64,
) -> PostParse {
    let context = ForwardContext {
        tx: tx.into(),
        node: Node {
            id: "test-node".into(),
            location: NodeLocation {
                lat: 1.0,
                lon: 2.0,
                alt_m: 3.0,
                position_source: None,
            },
            version: "test".into(),
        },
        counters: DropCounters::new(),
        hunter: None,
        lock_on_duration_ms: 0,
        gps: Arc::new(arc_swap::ArcSwap::from_pointee(None)),
        observation_store: None,
    };
    PostParse::new(context, dedup_window_ms)
}

/// What the engine hands on for sending, from every vector and every kind of unusual packet, over
/// both radios. Only the moment of sending is left out.
fn published(tap: Option<&Tap>, dedup_window_ms: u64) -> Vec<String> {
    let (tx, mut rx) = tokio::sync::mpsc::channel(1024);
    let pipeline = |tx| pipeline(tx, dedup_window_ms);
    let (mut wifi, mut bluetooth) = (pipeline(tx.clone()), pipeline(tx));
    let sensor = sensor(tap.cloned());
    let mut decoder = cybrrd_rid_protocol::ble::BleDecoder::default();
    let expected = expected();
    for id in expected["vectors"]["wifi"].as_object().unwrap().keys() {
        for flags in [0, 0x10, 0x50] {
            let mut packet = monitor(flags, &data(&vector(id)[0]));
            packet.extend(vec![0; if flags == 0 { 0 } else { 4 }]);
            for packet in [&packet[..], &packet[..60], &packet[..10]] {
                assert!(with_packet(packet, SystemTime::now(), |p| {
                    capture::receive(p, tap, None, &mut wifi)
                }));
            }
        }
    }
    for id in expected["vectors"]["bluetooth"].as_object().unwrap().keys() {
        for frame in vector(id) {
            let ordinary = vector_event(&frame);
            let mut connectable = ordinary.clone();
            connectable[5] |= 1;
            for event in [&ordinary[..], &connectable, &ordinary[..20]] {
                let Ok((_, ads, _)) = sensor.receive(event) else {
                    continue;
                };
                for ad in ads {
                    if let Some(t) = decoder.ingest(&ad.ad, ad.addr, ad.rssi, ad.meta) {
                        assert!(bluetooth.forward(t));
                    }
                }
            }
        }
    }
    drop((wifi, bluetooth));
    let mut out = Vec::new();
    while let Ok(mut payload) = rx.try_recv() {
        payload.timestamp_utc = 0;
        out.push(serde_json::to_string(&payload).unwrap());
    }
    out
}

#[test]
fn what_is_published_does_not_change() {
    let dir = Dir::new("published");
    let tap = begin(&dir);
    // Every reading, then only the first of each drone.
    let [all, first] = [0, 60_000].map(|window| {
        let off = published(None, window);
        assert_eq!(off, published(Some(&tap), window));
        off.len()
    });
    assert!(all > first && first > 0, "{all} and {first} payloads");
    // The recorder did run, and saw more than the older path handed on.
    assert!(finished(&dir, &tap).0.len() > all + first);
}

#[test]
fn the_kernel_stamp_is_the_reception_time() {
    let expected = expected();
    let cases = expected["time"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 6);
    for case in cases {
        let ms =
            |key: &str| Duration::from_millis((case[key].as_f64().unwrap() * 1e3).round() as u64);
        let got = arrival(
            UNIX_EPOCH + ms("stamp"),
            UNIX_EPOCH + ms("now"),
            ms("monotonic"),
        );
        assert_eq!(got, (UNIX_EPOCH + ms("at"), ms("at_monotonic")), "{case}");
    }
    // And it is what reaches the record.
    let dir = Dir::new("stamp");
    let tap = begin(&dir);
    let at = SystemTime::now() - Duration::from_millis(1500);
    let packet = monitor(0, &data(&vector("bcn-ordinary")[0]));
    with_packet(&packet, at, |p| tap.wifi(p, None));
    let (records, _) = finished(&dir, &tap);
    let got = records[0]["reception"]["received_at_utc"].as_str().unwrap();
    let got = chrono::DateTime::parse_from_rfc3339(got).unwrap();
    assert_eq!(got.timestamp_micros() as u64, micros(at));
}

#[test]
fn the_tuned_channel_is_used_only_when_the_header_names_none() {
    let dir = Dir::new("channel");
    let tap = begin(&dir);
    let beacon = data(&vector("bcn-ordinary")[0]);
    let silent = [&[0, 0, 8, 0, 0, 0, 0, 0], &beacon[..]].concat();
    for (packet, configured) in [
        (monitor(0, &beacon), Some(149)),
        (silent.clone(), Some(149)),
        (silent.clone(), Some(0)),
        (silent, None),
    ] {
        with_packet(&packet, SystemTime::now(), |p| tap.wifi(p, configured));
    }
    let got: Vec<_> = finished(&dir, &tap)
        .0
        .iter()
        .map(|r| {
            (
                r["reception"]["channel"].clone(),
                r["reception"]["channel_source"].clone(),
            )
        })
        .collect();
    let none = (Value::Null, Value::Null);
    assert_eq!(
        got,
        [
            (json!(6), json!("radiotap")),
            (json!(149), json!("configured")),
            none.clone(),
            none
        ]
    );
}

#[test]
fn files_are_private_numbered_and_bounded() {
    let expected = expected();
    let dir = Dir::new("files");
    let cfg = G2RecordsYaml {
        max_bytes: 100,
        max_files: 3,
        ..dir.config()
    };
    let line = |n: u32| format!("{{\"n\":{n:034}}}\n"); // 41 bytes, so two to a file.
    let mut files = Files::new(cfg.clone());
    for n in 0..4 {
        files.append(line(n).as_bytes()).unwrap();
    }
    assert_eq!(json!(dir.names()), expected["files"]["names"]);
    for n in dir.names() {
        let meta = fs::metadata(dir.0.join(n)).unwrap();
        assert_eq!(meta.len(), 82);
        let mode = format!("{:04o}", meta.permissions().mode() & 0o7777);
        assert_eq!(mode, expected["files"]["mode"]);
    }
    assert_eq!(
        fs::metadata(&dir.0).unwrap().permissions().mode() & 0o7777,
        0o700
    );
    // A restart starts a new file with the next number and keeps to the limit.
    fs::write(dir.0.join("g2-7.jsonl"), "not ours\n").unwrap();
    let mut files = Files::new(cfg);
    for n in 4..9 {
        files.append(line(n).as_bytes()).unwrap();
    }
    let names: Vec<String> = [3, 4, 5].map(|n| format!("g2-{n:020}.jsonl")).into();
    assert_eq!(dir.names(), [&names[..], &["g2-7.jsonl".into()]].concat());
    // Exactly full is not over the limit, and a line larger than a file still goes somewhere.
    let mut files = Files::new(G2RecordsYaml {
        max_bytes: 82,
        ..dir.config()
    });
    for n in 0..2 {
        files.append(line(n).as_bytes()).unwrap();
    }
    assert_eq!(files.active.as_ref().unwrap().1, 82);
    files.append(&[b' '; 200]).unwrap();
    assert_eq!(files.active.as_ref().unwrap().1, 200);
}

#[test]
fn a_full_queue_is_counted_and_never_waited_for() {
    let dir = Dir::new("queue");
    let (tap, writer) = prepare(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
        2,
    );
    let beacon = monitor(0, &data(&vector("bcn-ordinary")[0]));
    let nan = monitor(0, &data(&vector("nan-ordinary")[0]));
    let coded = vector_event(&vector("bt5-ordinary")[0]);
    let legacy = vector_event(&vector("bt4-location-first")[0]);
    offer(&beacon, &tap);
    offer(&nan, &tap);
    // Nobody is reading, so a wait here would never end.
    offer(&beacon, &tap);
    for _ in 0..2 {
        offer(&nan, &tap);
    }
    for _ in 0..3 {
        tap.bluetooth(&legacy);
    }
    for _ in 0..4 {
        tap.bluetooth(&coded);
    }
    let started = Instant::now();
    tap.finish(Duration::from_millis(100));
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "finish outstayed its limit"
    );
    std::thread::spawn(move || writer.run());
    let (records, reports) = finished(&dir, &tap);
    assert_eq!(records.len(), 2);
    let lost = |t: &str, n| (t.to_owned(), "queue_full".to_owned(), n);
    let mut got = counts(&reports);
    got.sort();
    assert_eq!(
        got,
        [
            lost("bt4_legacy", 3),
            lost("bt5_long_range", 4),
            lost("wifi_beacon", 1),
            lost("wifi_nan", 2)
        ]
    );
}

#[test]
fn lost_frames_are_reported_while_running() {
    let dir = Dir::new("interval");
    let (tap, mut writer) = prepare(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
        8,
    );
    writer.report_every = Duration::from_millis(50);
    std::thread::spawn(move || writer.run());
    offer(&monitor(0x50, &data(&vector("bcn-ordinary")[0])), &tap);
    // Nothing asks for the report.
    let limit = Instant::now() + Duration::from_secs(20);
    while !dir.0.exists() || dir.lines().is_empty() {
        assert!(Instant::now() < limit, "no drop report");
        std::thread::sleep(Duration::from_millis(20));
    }
    let bad = ("wifi_beacon".to_owned(), "bad_fcs".to_owned(), 1);
    assert_eq!(counts(&dir.lines()), [bad]);
}

#[test]
fn a_record_that_cannot_be_written_is_counted() {
    let dir = Dir::new("unwritable");
    let tap = begin(&dir);
    let beacon = monitor(0, &data(&vector("bcn-ordinary")[0]));
    let nan = monitor(0, &data(&vector("nan-ordinary")[0]));
    fs::write(&dir.0, "a file where the directory should be").unwrap();
    offer(&beacon, &tap);
    offer(&beacon, &tap);
    tap.finish(Duration::from_secs(20)); // The report cannot be written either, and is kept.
    offer(&nan, &tap);
    tap.finish(Duration::from_secs(20));
    fs::remove_file(&dir.0).unwrap();
    offer(&beacon, &tap);
    tap.finish(Duration::from_secs(20));
    let (records, reports) = finished(&dir, &tap);
    assert_eq!(records.len(), 1);
    assert_eq!(
        records[0]["identity"]["capture_sequence"], 3,
        "the gap shows the loss"
    );
    let lost = |t: &str, n| (t.to_owned(), "write_failed".to_owned(), n);
    assert_eq!(
        counts(&reports),
        [lost("wifi_beacon", 2), lost("wifi_nan", 1)]
    );
    // Each report covers its own time, the second from where the first ended.
    assert_eq!(
        reports[0]["interval_end_utc"],
        reports[1]["interval_start_utc"]
    );
}

#[test]
fn a_full_disk_costs_no_older_file() {
    let dir = Dir::new("full");
    let mut files = Files::new(dir.config());
    files.append(b"{}\n").unwrap();
    let full = OpenOptions::new().append(true).open("/dev/full").unwrap();
    files.active = Some((full, 0));
    for _ in 0..20 {
        assert!(files.append(b"{}\n").is_err());
        if files.active.is_none() {
            // A device cannot be cut back as a file can; put it back to try again.
            let full = OpenOptions::new().append(true).open("/dev/full").unwrap();
            files.active = Some((full, 0));
        }
    }
    assert_eq!(dir.names().len(), 1);
}

#[test]
fn a_partly_written_line_is_taken_back() {
    // A file-size limit makes the kernel accept only the start of a write. It holds for a whole
    // process, so this runs in one of its own.
    if std::env::var_os("G2_PARTIAL_LINE").is_none() {
        let me = std::env::current_exe().unwrap();
        let run = std::process::Command::new(me)
            .args([
                "--exact",
                "g2_records::tests::a_partly_written_line_is_taken_back",
            ])
            .env("G2_PARTIAL_LINE", "1")
            .output()
            .unwrap();
        assert!(
            run.status.success(),
            "{}",
            String::from_utf8_lossy(&run.stdout)
        );
        assert!(String::from_utf8_lossy(&run.stdout).contains("1 passed"));
        return;
    }
    let dir = Dir::new("partial");
    let mut files = Files::new(dir.config());
    files.append(b"{\"n\":1}\n").unwrap();
    let limit = |bytes| {
        let limit = libc::rlimit {
            rlim_cur: bytes,
            rlim_max: libc::RLIM_INFINITY,
        };
        // SAFETY: both calls only read their arguments. The signal would otherwise end the process.
        unsafe {
            libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
            assert_eq!(libc::setrlimit(libc::RLIMIT_FSIZE, &limit), 0);
        }
    };
    limit(12);
    assert!(files.append(b"{\"n\":2}\n").is_err());
    limit(libc::RLIM_INFINITY);
    files.append(b"{\"n\":3}\n").unwrap();
    assert_eq!(dir.lines(), [json!({"n": 1}), json!({"n": 3})]);
    assert_eq!(dir.names().len(), 1);
}

#[test]
fn the_setting_is_off_by_default_and_checked() {
    use crate::node_config::EngineConfig;
    let reference = include_str!("../../config.yaml");
    let load = |setting: &str| {
        let text = reference.replacen("  g2_records: null\n", setting, 1);
        serde_saphyr::from_str::<EngineConfig>(&text).map(|c| c.capture.g2_records)
    };
    assert!(load("").unwrap().is_none());
    assert!(load("  g2_records: null\n").unwrap().is_none());
    let expected = expected();
    let default = load("  g2_records: {}\n").unwrap().unwrap();
    default.validate().unwrap();
    assert_eq!(
        json!({"directory": default.directory, "max_bytes": default.max_bytes, "max_files": default.max_files}),
        expected["files"]["default"]
    );
    for text in expected["files"]["refused"].as_array().unwrap() {
        let text = text.as_str().unwrap();
        let read = load(&format!("  g2_records: {{{text}}}\n"));
        assert!(
            read.map_or(true, |c| c.unwrap().validate().is_err()),
            "{text} was accepted"
        );
    }
    for text in [
        "max_bytes: 1048576",
        "max_bytes: 268435456",
        "max_files: 2",
        "max_files: 16",
    ] {
        let read = load(&format!("  g2_records: {{{text}}}\n"));
        read.unwrap().unwrap().validate().unwrap();
    }
}

/// Send recordings through the same receive steps. `G2_REPLAY_FROM` holds FLIGHT/UNIT/{wifi,ble}
/// folders; the files go to `G2_REPLAY_TO`. Both are private, so only counts are shown. With
/// `G2_REPLAY_SERVER` the records are also sent to that NATS server, by way of a disk buffer.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "needs private recordings"]
async fn recordings_replayed() {
    let folder = |name: &str| PathBuf::from(std::env::var_os(name).expect(name));
    let list = |path: PathBuf| -> Vec<PathBuf> {
        let Ok(found) = fs::read_dir(path) else {
            return Vec::new();
        };
        let mut paths: Vec<_> = found.map(|e| e.unwrap().path()).collect();
        paths.sort();
        paths
    };
    let to = folder("G2_REPLAY_TO");
    let server = std::env::var("G2_REPLAY_SERVER").ok().map(|url| {
        crate::nats_publisher::tests::Fixture::new(crate::outage_spool::DEFAULT_CAP).at(url)
    });
    let raw = |path: PathBuf| {
        let mut files = list(path);
        files.retain(|f| f.file_name().unwrap().to_string_lossy().starts_with("raw-"));
        files
    };
    let name = |path: &std::path::Path| path.file_name().unwrap().to_str().unwrap().to_owned();
    for flight in list(folder("G2_REPLAY_FROM")) {
        for unit in list(flight.clone()) {
            if !unit.join("wifi").is_dir() {
                continue;
            }
            let cfg = G2RecordsYaml {
                directory: to.join(format!("{}-{}", name(&flight), name(&unit))),
                max_bytes: 4 * 1024 * 1024, // Small enough to rotate, large enough to lose none.
                max_files: 16,
            };
            let sender = server
                .as_ref()
                .map(|(f, handle)| G2Sender::new(handle.clone(), f.counters.clone(), "replay"));
            let tap = start(
                Some(cfg),
                sender,
                "replay",
                Arc::new(TimeTrust::new()),
                place(),
            )
            .unwrap();
            let sensor = sensor(Some(tap.clone()));
            let (tx, _rx) = tokio::sync::mpsc::channel(1);
            let mut pipeline = pipeline(tx, 1000);
            let (mut packets, mut events) = (0, 0);
            // Far faster than any radio, so let the writer catch up before the queue can fill.
            let pace = |n: u32| {
                if n % 2000 == 0 {
                    tap.finish(Duration::from_secs(60));
                }
            };
            for file in raw(unit.join("wifi")) {
                let mut capture = pcap::Capture::from_file(file).unwrap();
                while let Ok(packet) = capture.next_packet() {
                    assert!(capture::receive(&packet, Some(&tap), None, &mut pipeline));
                    packets += 1;
                    pace(packets);
                }
            }
            for file in raw(unit.join("ble")) {
                let bytes = fs::read(file).unwrap();
                let mut rest = &bytes[16..];
                while let Some((header, after)) = rest.split_first_chunk::<24>() {
                    let word = |i| u32::from_be_bytes(*header[i..].first_chunk().unwrap());
                    // The recorder may have been stopped in the middle of the last entry.
                    let Some((data, after)) = after.split_at_checked(word(4) as usize) else {
                        break;
                    };
                    rest = after;
                    // A Linux monitor recording: 3 is an event, written without its type byte.
                    if word(8) & 0xFFFF == 3 {
                        let _ = sensor.receive(&[&[4], data].concat());
                        events += 1;
                        pace(events);
                    }
                }
            }
            tap.finish(Duration::from_secs(60));
            println!(
                "{} {}: {packets} packets, {events} events",
                name(&flight),
                name(&unit)
            );
        }
    }
    if let Some((f, handle)) = server {
        let left = || handle.status.spool_bytes.load(Ordering::Relaxed);
        crate::nats_publisher::tests::until(|| left() == 0, 60).await;
        assert!(f.counters.loss.lock().unwrap().gaps().is_empty());
        assert_eq!(f.counters.drain(), (0, 0, 0, 0));
    }
}

/// A full nine-message pack, as Bluetooth 5 carries it: longer than any one report can hold.
fn full_pack() -> Vec<u8> {
    let short = data(&vector("bt5-ordinary")[0]);
    let mut ad = vec![233, 0x16, 0xFA, 0xFF, 0x0D, 7, 0xF2, 25, 9];
    for _ in 0..9 {
        ad.extend(&short[9..34]);
    }
    assert_eq!(ad.len(), 234);
    ad
}

fn piece(sender: &str, status: u16, rssi: i8, bytes: &[u8]) -> Vec<u8> {
    let mut r = extended(status << 5, (3, 3), rssi, bytes);
    match sender {
        "a" => {}
        "a2" => r[11] = 6,
        "b" => r[3] ^= 1,
        other => panic!("{other}"),
    }
    r
}

#[test]
fn pieces_of_one_advertisement_are_joined() {
    let expected = expected();
    let pack = full_pack();
    let cases = expected["split"]["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 8);
    let n = |v: &Value| v.as_u64().unwrap();
    for case in cases {
        let dir = Dir::new("split");
        let (tap, mut writer) = prepare(
            Some(dir.config()),
            None,
            "test-node",
            Arc::new(TimeTrust::new()),
            place(),
            8,
        );
        let second = Duration::from_secs(1);
        for (i, p) in case["pieces"].as_array().unwrap().iter().enumerate() {
            let bytes = &pack[n(&p[2]) as usize..n(&p[3]) as usize];
            let report = piece(
                p[0].as_str().unwrap(),
                n(&p[1]) as u16,
                -70 - i as i8,
                bytes,
            );
            let at = second + Duration::from_millis(n(&p[4]));
            writer.write_item(Item::Bluetooth {
                event: event(0x0D, &[report]),
                reception: tap.reception(UNIX_EPOCH + at, at),
            });
        }
        writer.write_unfinished();
        writer.write_report();
        let (records, reports): (Vec<_>, Vec<_>) = dir
            .lines()
            .into_iter()
            .partition(|l| l.get("identity").is_some());
        let want = case["records"].as_array().unwrap();
        assert_eq!(records.len(), want.len(), "{case}");
        for (got, want) in records.iter().zip(want) {
            let bytes = &pack[n(&want[0]) as usize..n(&want[1]) as usize];
            let reception = &got["reception"];
            assert_eq!(reception["raw_frame_hex"], hex::encode(bytes), "{case}");
            let at = second + Duration::from_millis(n(&want[3]));
            assert_eq!(reception["monotonic_ns"], at.as_nanos() as u64, "{case}");
            // Each piece had its own signal strength; the first of this advertisement counts.
            let first = case["pieces"]
                .as_array()
                .unwrap()
                .iter()
                .position(|p| p[4] == want[3]);
            assert_eq!(reception["rssi_dbm"], -70 - first.unwrap() as i64, "{case}");
            assert_eq!(got["bt5"]["advertising_type"], n(&want[2]) << 5, "{case}");
            if !want[4].is_null() {
                let messages = got["pack"]["messages"].as_array().unwrap();
                assert_eq!(json!(messages.len()), want[4], "{case}");
            }
        }
        let counted: u64 = counts(&reports).iter().map(|c| c.2).sum();
        assert_eq!(counted, n(&case["counted"]), "{case}");
        // A leftover end has no Remote ID header, and its first byte promises more than is there.
        for (transport, reason, _) in counts(&reports) {
            let got = (transport.as_str(), reason.as_str());
            assert_eq!(got, ("bt5_long_range", "truncated"), "{case}");
        }
    }
}

#[test]
fn unfinished_advertisements_are_bounded_and_none_is_lost() {
    let dir = Dir::new("bounded");
    let (tap, mut writer) = prepare(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
        8,
    );
    let pack = full_pack();
    let mut offer = |sender: u8, bytes: &[u8]| {
        let mut report = piece("a", 1, -70, bytes);
        report[3] = sender;
        writer.write_item(Item::Bluetooth {
            event: event(0x0D, &[report]),
            reception: tap.reception(UNIX_EPOCH, Duration::ZERO),
        });
    };
    // One sender more than are kept: the oldest is written then, not dropped.
    for sender in 0..=64 {
        offer(sender, &pack[..200]);
    }
    assert_eq!(dir.lines().len(), 1);
    // And one that never ends is written once it is longer than an advertisement can be.
    for _ in 0..7 {
        offer(64, &[0; 205]);
    }
    offer(64, &[0; 15]);
    assert_eq!(dir.lines().len(), 1);
    offer(64, &[0; 1]);
    assert_eq!(dir.lines().len(), 2);
    let raw = dir.lines()[1]["reception"]["raw_frame_hex"].clone();
    assert_eq!(raw.as_str().unwrap().len(), 2 * 1650);
    writer.write_unfinished();
    assert_eq!(dir.lines().len(), 65);
}

#[test]
fn todays_signal_strength_is_that_of_the_frame() {
    // As a two-antenna radio reports it: -61 for the frame, then -70 on antenna 0 and -64 on 1.
    let mut raw = vec![0, 0, 21, 0];
    for present in [0xA000_0020_u32, 0xA000_0820, 0x0000_0820] {
        raw.extend(present.to_le_bytes());
    }
    raw.extend([-61i8 as u8, -70i8 as u8, 0, -64i8 as u8, 1]);
    raw.extend(data(&vector("bcn-ordinary")[0]));
    let (tx, mut rx) = tokio::sync::mpsc::channel(1);
    let mut pipeline = pipeline(tx, 0);
    assert!(with_packet(&raw, SystemTime::now(), |p| {
        capture::receive(p, None, None, &mut pipeline)
    }));
    let sent = serde_json::to_value(rx.try_recv().unwrap()).unwrap();
    assert_eq!(sent["data"]["signal_rssi_dbm"], -61);
}

#[test]
fn frames_the_system_dropped_are_reported_by_radio() {
    let expected = &expected()["lost_unseen"];
    let mut total = Total::default();
    let increase: Vec<u64> = expected["readings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| total.increase(r.as_u64().unwrap() as u32))
        .collect();
    assert_eq!(json!(increase), expected["increase"]);

    let dir = Dir::new("unseen");
    let (tap, mut writer) = prepare(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
        8,
    );
    tap.unseen(Radio::Wifi, 0);
    writer.write_report();
    assert!(!dir.0.exists(), "a report of nothing");
    tap.unseen(Radio::Wifi, 4);
    tap.unseen(Radio::Bluetooth, 2);
    tap.unseen(Radio::Wifi, 3);
    writer.write_report();
    writer.write_report();
    offer(&monitor(0x50, &data(&vector("bcn-ordinary")[0])), &tap);
    while let Ok(item) = writer.items.try_recv() {
        writer.write_item(item);
    }
    writer.write_report();
    let [lost, other] = &dir.lines()[..] else {
        panic!("{:?}", dir.lines());
    };
    let want = &expected["report"];
    assert_eq!(
        lost["lost_unseen"],
        json!([{"radio": "wifi", "count": want["wifi"]}, {"radio": "bluetooth", "count": want["bluetooth"]}])
    );
    assert_eq!(lost["counts"], json!([]));
    assert_eq!(other.get("lost_unseen"), None);
}

#[test]
fn the_system_counts_what_a_full_socket_drops() {
    use std::os::fd::AsRawFd;
    let receiver = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let to = receiver.local_addr().unwrap();
    let sender = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let dropped = || crate::rid_ble::dropped(receiver.as_raw_fd()).unwrap();
    assert_eq!(dropped(), 0);
    let sent = 2000;
    for _ in 0..sent {
        sender.send_to(&[0; 1000], to).unwrap();
    }
    receiver.set_nonblocking(true).unwrap();
    let mut buffer = [0; 1000];
    let read = std::iter::from_fn(|| receiver.recv(&mut buffer).ok()).count();
    assert!(read < sent);
    assert_eq!(dropped() as usize, sent - read);

    // The Bluetooth receiver reports them, once.
    let dir = Dir::new("socket");
    let (tap, mut writer) = prepare(
        Some(dir.config()),
        None,
        "test-node",
        Arc::new(TimeTrust::new()),
        place(),
        8,
    );
    let ble = RidBle(
        crate::node_config::RidBleYaml::absent(),
        Arc::default(),
        Arc::default(),
        Some(tap),
    );
    let mut total = Total::default();
    for _ in 0..2 {
        ble.count_lost(receiver.as_raw_fd(), &mut total);
        writer.write_report();
    }
    let [report] = &dir.lines()[..] else {
        panic!("{:?}", dir.lines());
    };
    assert_eq!(
        report["lost_unseen"],
        json!([{"radio": "bluetooth", "count": sent - read}])
    );
}

/// Needs a network of its own: `unshare -rn` runs it as an ordinary user.
#[test]
#[ignore = "opens a capture: unshare -rn sh -c 'ip link set lo up; TEST-BINARY --ignored the_capture_library'"]
fn the_capture_library_counts_what_the_kernel_drops() {
    let mut cap = pcap::Capture::from_device("lo")
        .unwrap()
        .promisc(true)
        .timeout(100)
        .open()
        .unwrap()
        .setnonblock()
        .unwrap();
    let sender = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let sink = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let to = sink.local_addr().unwrap();
    let sent = 20_000;
    for _ in 0..sent {
        sender.send_to(&[0; 1000], to).unwrap();
    }
    // The last block of packets is handed over when its 100 ms are up.
    std::thread::sleep(Duration::from_millis(300));
    let read = std::iter::from_fn(|| cap.next_packet().ok().map(|_| ())).count();
    let stat = cap.stats().unwrap();
    println!("sent {sent}, read {read}, dropped {}", stat.dropped);
    assert!(stat.dropped > 0);
    // The kernel offers each loopback packet twice, going out and coming in; the library shows one.
    assert_eq!(2 * read + stat.dropped as usize, 2 * sent);
}

/// The fix of the expected results, as the GPS sensor gives it, without what it did not get.
fn fix(measured_at_ms: i64, not_reported: &[Value]) -> GpsFix {
    let fix = &expected()["receiver_position"]["fix"];
    let value = |key: &str| {
        let missing = not_reported.iter().any(|k| k == key);
        if missing {
            0.0
        } else {
            fix[key].as_f64().unwrap()
        }
    };
    GpsFix {
        lat: value("latitude"),
        lon: value("longitude"),
        alt_m: value("altitude_m") as f32,
        fix_quality: value("fix_quality") as u8,
        sat_count: value("satellites") as u8,
        hdop: value("hdop") as f32,
        fix_at_ms: measured_at_ms,
        gps_utc_ms: None,
        altitude_reported: value("altitude_m") != 0.0,
    }
}

#[test]
fn a_record_says_where_the_receiver_was() {
    let expected = &expected()["receiver_position"];
    let measured = expected["fix"]["measured_at_ms"].as_i64().unwrap();
    let cases = expected["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 9);
    let mut recorder = Recorder::new("test-node", "0", || [0; 16]);
    let frame = data(&vector("bcn-ordinary")[0]);
    for case in cases {
        let nothing = Vec::new();
        let not_reported = case["not_reported"].as_array().unwrap_or(&nothing);
        let fix = case["age_ms"].as_i64().map(|_| fix(measured, not_reported));
        let at = measured + case["age_ms"].as_i64().unwrap_or_default();
        let at = UNIX_EPOCH + Duration::from_millis(at as u64);
        let settings = if case["configured"] == false {
            // As the engine reads settings that hold no position.
            NodeLocation {
                lat: 0.0,
                lon: 0.0,
                alt_m: 0.0,
                position_source: None,
            }
        } else {
            place().settings
        };
        let position = receiver_position(&settings, fix.as_ref(), at);
        let r = reception(at, Duration::ZERO, &TimeTrust::new(), None, position);
        let source = case["source"].as_str().unwrap();
        let mut want = expected[format!("{source}_record")].clone();
        for key in not_reported {
            want.as_object_mut().unwrap().remove(key.as_str().unwrap());
        }
        let got = &recorder.wifi(&frame, &r)[0]["reception"]["receiver_position"];
        assert_eq!(*got, want, "{case}");
    }
}

#[test]
fn the_position_in_a_record_is_the_one_at_reception() {
    let expected = &expected()["receiver_position"];
    let dir = Dir::new("position");
    let place = place();
    let gps = Arc::clone(&place.gps);
    let trust = Arc::new(TimeTrust::new());
    let (tap, mut writer) = prepare(Some(dir.config()), None, "test-node", trust, place, 8);
    let packet = monitor(0, &data(&vector("bcn-ordinary")[0]));
    let event = vector_event(&vector("bt5-ordinary")[0]);
    offer(&packet, &tap);
    let now = micros(SystemTime::now()) as i64 / 1000;
    gps.store(Arc::new(Some(fix(now, &[]))));
    tap.bluetooth(&event);
    offer(&packet, &tap);
    gps.store(Arc::new(Some(fix(now - 60_000, &[]))));
    tap.bluetooth(&event);
    while let Ok(item) = writer.items.try_recv() {
        writer.write_item(item);
    }
    let sources: Vec<Value> = dir
        .lines()
        .iter()
        .map(|r| r["reception"]["receiver_position"]["source"].clone())
        .collect();
    assert_eq!(sources, ["configured", "gps", "gps", "configured"]);
    assert_eq!(
        dir.lines()[0]["reception"]["receiver_position"],
        expected["configured_record"]
    );
}

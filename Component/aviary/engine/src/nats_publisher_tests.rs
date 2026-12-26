// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Synthetic loopback protocol peer; never contacts a node or production broker.
use super::*;
use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::AtomicUsize;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

pub(crate) fn fixture_frame(index: u64) -> Vec<u8> {
    use cybrrd_rid_protocol::{astm::parse_message_pack, models::*};
    let mut pack = vec![0u8; 78];
    pack[..3].copy_from_slice(&[0xF2, 25, 3]);
    pack[4] = 0x10;
    pack[5..25].copy_from_slice(b"TEST-ONLY-B06-000001");
    pack[28] = 0x12;
    pack[29] = 0x27;
    pack[33..37].copy_from_slice(&410_000_000_i32.to_le_bytes());
    pack[37..41].copy_from_slice(&(-960_000_000_i32).to_le_bytes());
    pack[43..45].copy_from_slice(&2201_u16.to_le_bytes());
    pack[53] = 0x42;
    pack[55..59].copy_from_slice(&410_000_000_i32.to_le_bytes());
    pack[59..63].copy_from_slice(&(-960_000_000_i32).to_le_bytes());
    pack[71..73].copy_from_slice(&2201_u16.to_le_bytes());
    let mut data = parse_message_pack(&pack, [2, 0, 0, 0, 0, 1], -40).unwrap();
    data.operator_id = Some("TEST-ONLY-OPERATOR".into());
    data.self_id = Some(SelfIdInfo {
        desc_type: 0,
        description: "Synthetic outage test".into(),
    });
    data.wifi_bssid = Some("02:00:00:00:00:02".into());
    data.rx_channel = Some(6);
    data.rx_channel_source = Some(RxChannelSource::Radiotap);
    let node:Node=serde_json::from_value(json!({"id":"test-node","version":"0.9.0-test-only", "location":{"lat":41.0,"lon":-96.0,"alt_m":300.0,"position_source":"gps_live"}})).unwrap();
    serde_json::to_vec(&NormalizedTelemetry {
        wire_format_version: Some(WIRE_FORMAT_VERSION),
        node,
        timestamp_utc: 1_800_000_000_000 + index * 40,
        data,
    })
    .unwrap()
}
pub(crate) struct Fixture {
    root: PathBuf,
    config: Config,
    credentials: String,
    address: std::net::SocketAddr,
    socket: Mutex<Option<tokio::net::TcpSocket>>,
    pub(crate) counters: DropCounters,
}
impl Fixture {
    pub(crate) fn new(cap: u64) -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let base = std::env::var_os("B06_TEST_ROOT")
            .map(PathBuf::from)
            .unwrap_or_else(std::env::temp_dir);
        let root = base.join(format!(
            "outage-peer-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&root).unwrap();
        let credentials = root.join("test-only.creds");
        let key = nkeys::KeyPair::new_user();
        std::fs::write(&credentials,format!("-----BEGIN NATS USER JWT-----\nTEST-ONLY-NOT-A-REAL-JWT\n------END NATS USER JWT------\n\n-----BEGIN USER NKEY SEED-----\n{}\n------END USER NKEY SEED------\n",key.seed().unwrap())).unwrap();
        // Reserve the OS-assigned port through the outage; do not listen until
        // the peer starts. Closing and rebinding here races other parallel tests.
        let socket = tokio::net::TcpSocket::new_v4().unwrap();
        socket.bind("127.0.0.1:0".parse().unwrap()).unwrap();
        let address = socket.local_addr().unwrap();
        Self {
            config: Config {
                directory: root.join("spool"),
                cap_bytes: cap,
            },
            credentials: credentials.to_string_lossy().into_owned(),
            root,
            address,
            socket: Mutex::new(Some(socket)),
            counters: DropCounters::new(),
        }
    }
    pub(crate) fn start(&self) -> NatsHandle {
        self.start_with(format!("nats://{}", self.address))
    }
    /// With a real server in place of the peer.
    pub(crate) fn at(self, url: String) -> (Self, NatsHandle) {
        let handle = self.start_with(url);
        (self, handle)
    }
    fn start_with(&self, url: String) -> NatsHandle {
        start(
            vec![url],
            self.credentials.clone(),
            self.counters.clone(),
            &self.config,
        )
        .unwrap()
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}
pub(crate) struct Peer {
    batch_bytes: Arc<Mutex<Vec<usize>>>,
    pub(crate) seen: Arc<Mutex<Vec<Vec<u8>>>>,
    /// The subject of each message in `seen`.
    pub(crate) subjects: Arc<Mutex<Vec<String>>>,
    task: tokio::task::JoinHandle<()>,
}
impl Drop for Peer {
    fn drop(&mut self) {
        self.task.abort();
    }
}
impl Peer {
    pub(crate) async fn start(fixture: &Fixture, confirm: bool) -> Self {
        let socket = fixture
            .socket
            .lock()
            .unwrap()
            .take()
            .expect("peer already started");
        let listener = socket.listen(1024).unwrap();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let saved = seen.clone();
        let subjects = Arc::new(Mutex::new(Vec::new()));
        let saved_subjects = subjects.clone();
        let batch_bytes = Arc::new(Mutex::new(Vec::new()));
        let saved_batches = batch_bytes.clone();
        let task = tokio::spawn(async move {
            let mut connections = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    result=listener.accept()=>{
                        let Ok((stream,_))=result else {break;};let seen=saved.clone();let subjects=saved_subjects.clone();
                        let batches=saved_batches.clone();
                        connections.spawn(async move {
                            let (rd,mut wr)=stream.into_split();let mut rd=BufReader::new(rd);
                            if wr.write_all(b"INFO {\"server_id\":\"TEST-ONLY-B06\",\"server_name\":\"TEST-ONLY\",\"version\":\"2.11.17\",\"proto\":1,\"host\":\"127.0.0.1\",\"max_payload\":1048576,\"headers\":true}\r\n").await.is_err(){return;}
                            let mut subscriptions=Vec::<(String,String)>::new();
                            let mut batch_bytes = 0;
                            loop {
                                let mut line=String::new();if rd.read_line(&mut line).await.unwrap_or(0)==0 {return;}
                                let fields:Vec<_>=line.split_whitespace().collect();
                                match fields.first().copied() {
                                    Some("CONNECT")=>{},
                                    Some("PING")=>{if wr.write_all(b"PONG\r\n").await.is_err(){return;}},
                                    Some("PONG")=>{},
                                    Some("SUB")=>{subscriptions.push((fields[1].into(),fields.last().unwrap().to_string()));},
                                    Some("UNSUB")=>{subscriptions.retain(|(_,sid)|sid!=fields[1]);},
                                    Some("PUB")=>{
                                        let len:usize=fields.last().unwrap().parse().unwrap();let mut raw=vec![0;len+2];
                                        if rd.read_exact(&mut raw).await.is_err(){return;}raw.truncate(len);
                                        if fields[1].starts_with("$JS.API.STREAM.INFO.") {
                                            batches.lock().unwrap().push(batch_bytes);
                                            batch_bytes = 0;
                                            if !confirm {continue;}
                                            let reply=fields[2];
                                            let Some((_,sid))=subscriptions.iter().find(|(subject,_)|reply.starts_with(subject.trim_end_matches(['>','*']))) else {continue;};
                                            let config=async_nats::jetstream::stream::Config{name:"CYBRRD_CONTROL".into(),..Default::default()};
                                            let body=serde_json::to_vec(&json!({"config":config,"created":"2026-01-01T00:00:00Z","state":{"messages":0,"bytes":0,"first_seq":0,"first_ts":"2026-01-01T00:00:00Z","last_seq":0,"last_ts":"2026-01-01T00:00:00Z","consumer_count":0}})).unwrap();
                                            if wr.write_all(format!("MSG {reply} {sid} {}\r\n",body.len()).as_bytes()).await.is_err(){return;}
                                            if wr.write_all(&body).await.is_err() || wr.write_all(b"\r\n").await.is_err(){return;}
                                        } else {batch_bytes += raw.len(); subjects.lock().unwrap().push(fields[1].to_owned()); seen.lock().unwrap().push(raw);}
                                    },
                                    _=>panic!("unexpected synthetic NATS operation: {line}"),
                                }
                            }
                        });
                    },
                    _=connections.join_next(), if !connections.is_empty()=>{},
                }
            }
        });
        Self {
            seen,
            subjects,
            task,
            batch_bytes,
        }
    }
}
#[tokio::test]
async fn fixture_reserves_ephemeral_port_until_peer_starts() {
    let fixtures: Vec<_> = (0..32).map(|_| Fixture::new(1024)).collect();
    let mut addresses = std::collections::HashSet::new();
    for fixture in &fixtures {
        assert!(fixture.address.ip().is_loopback());
        assert_ne!(fixture.address.port(), 0);
        assert!(addresses.insert(fixture.address));
        assert_eq!(
            std::net::TcpListener::bind(fixture.address)
                .unwrap_err()
                .kind(),
            std::io::ErrorKind::AddrInUse,
            "outage endpoint must stay reserved until peer startup"
        );
    }
    let mut peers = Vec::new();
    for fixture in &fixtures {
        peers.push(Peer::start(fixture, true).await);
        let mut stream = tokio::net::TcpStream::connect(fixture.address)
            .await
            .unwrap();
        let mut greeting = [0; 5];
        timeout(Duration::from_secs(5), stream.read_exact(&mut greeting))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(&greeting, b"INFO ");
    }
}
pub(crate) async fn until(mut ready: impl FnMut() -> bool, seconds: u64) {
    let end = tokio::time::Instant::now() + Duration::from_secs(seconds);
    while !ready() {
        assert!(
            tokio::time::Instant::now() < end,
            "synthetic broker condition timed out"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}
// Portable no-loss contract: admission, gap count, drain, exact count, byte
// identity and ordering are always asserted. The local-disk fsync ceiling is
// NOT part of this portable contract — shared-runner storage outliers must not
// fail an otherwise complete no-loss proof. The observed maximum is always
// logged; only an explicitly opted-in local-disk drill may enforce a ceiling.
async fn outage(count: u64, interval_ms: u64) {
    outage_with_latency_ceiling(count, interval_ms, None).await;
}
async fn outage_with_latency_ceiling(count: u64, interval_ms: u64, ceiling_us: Option<u64>) {
    let f = Fixture::new(crate::outage_spool::DEFAULT_CAP);
    let handle = f.start();
    let started = tokio::time::Instant::now();
    for i in 0..count {
        if interval_ms > 0 {
            tokio::time::sleep_until(started + Duration::from_millis(i * interval_ms)).await;
        }
        assert!(
            handle
                .publish(
                    "cybrrd.telemetry.frame.rid.test-node".into(),
                    fixture_frame(i)
                )
                .await,
            "spool refused observation {i}"
        );
        if i > 0 && i % 1500 == 0 {
            println!(
                "OUTAGE accepted={i} elapsed_s={:.1} spool_bytes={}",
                started.elapsed().as_secs_f64(),
                handle.status.spool_bytes.load(Ordering::Relaxed)
            );
        }
    }
    println!(
        "OUTAGE complete accepted={count} elapsed_s={:.3} stored_bytes={} max_append_fsync_us={}",
        started.elapsed().as_secs_f64(),
        handle.status.spool_bytes.load(Ordering::Relaxed),
        handle.status.max_sync_us.load(Ordering::Relaxed)
    );
    assert!(f.counters.loss.lock().unwrap().gaps().is_empty());
    let peer = Peer::start(&f, true).await;
    // Rotate triggers an immediate reconnect, without modifying credentials.
    assert!(handle.rotate_credentials().await);
    until(
        || handle.status.spool_bytes.load(Ordering::Relaxed) == 0,
        120,
    )
    .await;
    let seen = peer.seen.lock().unwrap();
    assert_eq!(seen.len(), count as usize);
    for (i, raw) in seen.iter().enumerate() {
        assert_eq!(
            *raw,
            fixture_frame(i as u64),
            "payload/order changed at {i}"
        );
    }
    println!(
        "REPLAY PASS accepted={count} received={} byte_identical=true ordered=true dropped=0",
        seen.len()
    );
    if let Some(ceiling) = ceiling_us {
        assert!(
            handle.status.max_sync_us.load(Ordering::Relaxed) <= ceiling,
            "append/fsync exceeded {ceiling} us (local-disk acceptance ceiling)"
        );
    }
}
#[tokio::test]
async fn broker_down_drains_handoff_and_replays_ordered() {
    outage(2500, 0).await;
}
#[tokio::test]
#[ignore = "one hour real-time loopback outage drill; opt in explicitly"]
async fn broker_down_25_per_second_for_60_minutes() {
    outage_with_latency_ceiling(90_000, 40, Some(250_000)).await;
}
#[tokio::test]
#[ignore = "local-disk acceptance drill: asserts the 250 ms append/fsync ceiling on this machine's real storage; not a hardware-independent guarantee; opt in explicitly"]
async fn broker_down_local_disk_latency_acceptance_drill() {
    outage_with_latency_ceiling(2500, 0, Some(250_000)).await;
}
#[tokio::test]
#[should_panic(expected = "append/fsync exceeded 0 us")]
async fn local_disk_latency_enforcement_fires_when_ceiling_exceeded() {
    // Negative control: a zero ceiling can never hold after real appends, so
    // the drill's enforcement path must fire. Proves the ceiling stays a live
    // assert in the drill path, not decorative logging.
    outage_with_latency_ceiling(2500, 0, Some(0)).await;
}
#[tokio::test]
async fn full_spool_counts_exact_drops_without_changing_oldest() {
    let f = Fixture::new(1024);
    let handle = f.start();
    assert!(handle.publish("test".into(), vec![1; 900]).await);
    let segment = f.config.directory.join("00000000000000000001.seg");
    let original = std::fs::read(&segment).unwrap();
    for i in 0..137 {
        assert!(
            !handle
                .publish(
                    "test".into(),
                    serde_json::to_vec(&json!({"timestamp_utc":1000+i,"data":"x".repeat(100)}))
                        .unwrap()
                )
                .await
        );
    }
    assert_eq!(std::fs::read(segment).unwrap(), original);
    let ledger = f.counters.loss.lock().unwrap();
    let gap = &ledger.gaps()[0];
    assert_eq!(
        (gap.count, gap.first_capture_ms, gap.last_capture_ms),
        (137, 1000, 1136)
    );
    assert_eq!(
        ledger.pending().iter().map(|g| g.count).collect::<Vec<_>>(),
        vec![1, 10, 100]
    );
}
#[tokio::test]
async fn socket_flush_without_broker_barrier_keeps_saved_batch() {
    let f = Fixture::new(1024 * 1024);
    let handle = f.start();
    for i in 0..10 {
        assert!(handle.publish("test".into(), fixture_frame(i)).await);
    }
    let before = handle.status.spool_bytes.load(Ordering::Relaxed);
    let peer = Peer::start(&f, false).await;
    assert!(handle.rotate_credentials().await);
    until(|| peer.seen.lock().unwrap().len() == 10, 10).await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(
        handle.status.spool_bytes.load(Ordering::Relaxed),
        before,
        "local flush falsely retired custody"
    );
    drop(peer);
}

#[tokio::test]
#[ignore = "subprocess fixture for SIGKILL test; requires explicit private paths"]
async fn crash_writer_child() {
    let directory = PathBuf::from(std::env::var_os("B06_CHILD_SPOOL").expect("child spool"));
    let credentials = std::env::var("B06_CHILD_CREDS").unwrap();
    let url = std::env::var("B06_CHILD_URL").unwrap();
    assert!(url.starts_with("nats://127.0.0.1:"));
    let ready = PathBuf::from(std::env::var_os("B06_CHILD_READY").unwrap());
    let handle = start(
        vec![url],
        credentials,
        DropCounters::new(),
        &Config {
            directory,
            cap_bytes: 1024 * 1024 * 16,
        },
    )
    .unwrap();
    for i in 0..1000 {
        assert!(
            handle
                .publish(
                    "cybrrd.telemetry.frame.rid.test-node".into(),
                    fixture_frame(i)
                )
                .await
        );
    }
    // Publish a complete marker: existence must never expose an empty file
    // to the parent while parallel test processes are competing for I/O.
    let pending_ready = ready.with_extension("pending");
    std::fs::write(&pending_ready, b"1000").unwrap();
    std::fs::File::open(&pending_ready)
        .unwrap()
        .sync_all()
        .unwrap();
    std::fs::rename(&pending_ready, &ready).unwrap();
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
#[tokio::test]
async fn sigkill_mid_outage_restarts_and_replays_identical_set() {
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};
    let f = Fixture::new(16 * 1024 * 1024);
    let ready = f.root.join("ready");
    let log = std::fs::File::create(f.root.join("child.log")).unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "nats_publisher::tests::crash_writer_child",
            "--ignored",
            "--nocapture",
        ])
        .env("B06_CHILD_SPOOL", &f.config.directory)
        .env("B06_CHILD_CREDS", &f.credentials)
        .env("B06_CHILD_URL", format!("nats://{}", f.address))
        .env("B06_CHILD_READY", &ready)
        .stdin(Stdio::null())
        .stdout(log.try_clone().unwrap())
        .stderr(log)
        .spawn()
        .unwrap();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    while !ready.exists() {
        assert!(
            child.try_wait().unwrap().is_none(),
            "crash fixture exited early"
        );
        if tokio::time::Instant::now() >= deadline {
            let _ = child.kill();
            panic!("crash fixture stalled");
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(std::fs::read(&ready).unwrap(), b"1000");
    child.kill().unwrap();
    assert_eq!(child.wait().unwrap().signal(), Some(libc::SIGKILL));
    let peer = Peer::start(&f, true).await;
    let handle = f.start();
    until(
        || handle.status.spool_bytes.load(Ordering::Relaxed) == 0,
        30,
    )
    .await;
    let seen = peer.seen.lock().unwrap();
    assert_eq!(seen.len(), 1000);
    for (i, raw) in seen.iter().enumerate() {
        assert_eq!(*raw, fixture_frame(i as u64));
    }
    println!("SIGKILL PASS durable accepted=1000; restart replay=1000; identical ordered set");
}

#[tokio::test]
async fn full_producer_handoff_backpressures_without_drop() {
    let counters = DropCounters::new();
    let (tx, mut rx) = mpsc::channel(1);
    let (rotation, _) = watch::channel(0);
    let (_, rotated) = watch::channel(0);
    let (accepted, _) = oneshot::channel();
    assert!(tx
        .try_send(Ingest {
            message: Outbound::new("first".into(), vec![]),
            retained_by_caller: false,
            accepted,
        })
        .is_ok());
    let handle = NatsHandle {
        rotation,
        rotated,
        tx,
        counters: counters.clone(),
        status: Arc::new(NatsStatus::default()),
    };
    let pending = tokio::spawn(async move { handle.publish("second".into(), vec![2]).await });
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(
        !pending.is_finished(),
        "full handoff dropped instead of waiting"
    );
    assert_eq!(counters.publish_failed.load(Ordering::Relaxed), 0);
    assert!(counters.loss.lock().unwrap().gaps().is_empty());
    assert_eq!(rx.recv().await.unwrap().message.subject, "first");
    let second = rx.recv().await.unwrap();
    assert_eq!(second.message.subject, "second");
    second.accepted.send(true).unwrap();
    assert!(pending.await.unwrap());
}

#[tokio::test]
#[ignore = "requires the pinned local NATS fixture; run engine/tests/run-broker-tests.py"]
async fn broker_real_stream_info_confirms_ordered_batch() {
    use futures::StreamExt;
    struct Broker(std::process::Child);
    impl Drop for Broker {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let f = Fixture::new(1024 * 1024);
    let config = f.root.join("broker.json");
    std::fs::write(
        &config,
        serde_json::to_vec(&json!({
            "host":"127.0.0.1", "port":-1, "ports_file_dir":f.root,
            "jetstream":{"store_dir":f.root.join("jetstream")}
        }))
        .unwrap(),
    )
    .unwrap();
    let _broker = Broker(
        std::process::Command::new(std::env::var("D40_NATS_SERVER").unwrap())
            .arg("-c")
            .arg(config)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap(),
    );
    let ports_file = f.root.join(format!("nats-server_{}.ports", _broker.0.id()));
    let client = timeout(Duration::from_secs(10), async {
        loop {
            let url = std::fs::read(&ports_file)
                .ok()
                .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
                .and_then(|ports| ports["nats"][0].as_str().map(str::to_owned));
            if let Some(url) = url {
                if let Ok(c) = async_nats::connect(url).await {
                    break c;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        broker_barrier(&client).await.is_err(),
        "missing control stream falsely confirmed"
    );
    async_nats::jetstream::new(client.clone())
        .create_stream(async_nats::jetstream::stream::Config {
            name: "CYBRRD_CONTROL".into(),
            subjects: vec!["test.control.>".into()],
            ..Default::default()
        })
        .await
        .unwrap();
    let mut received = client.subscribe("test.telemetry").await.unwrap();
    broker_barrier(&client).await.unwrap();
    let mut disk = Spool::open(&f.config).unwrap();
    for i in 0..1000 {
        assert!(disk
            .append(&Outbound::new("test.telemetry".into(), fixture_frame(i)))
            .unwrap());
    }
    let disk = Arc::new(Mutex::new(disk));
    let status = Arc::new(NatsStatus::default());
    status
        .spool_bytes
        .store(disk.lock().unwrap().bytes(), Ordering::Relaxed);
    let (rotation, mut changed) = watch::channel(0);
    let (task_disk, task_status) = (disk.clone(), status.clone());
    let task = tokio::spawn(async move {
        pump(
            &client,
            &task_disk,
            &Notify::new(),
            &task_status,
            &mut changed,
        )
        .await
    });
    for i in 0..1000 {
        let message = timeout(Duration::from_secs(10), received.next())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(message.payload.as_ref(), fixture_frame(i));
    }
    until(|| status.spool_bytes.load(Ordering::Relaxed) == 0, 10).await;
    rotation.send(1).unwrap();
    assert!(matches!(task.await.unwrap(), PumpExit::Rotate));
    assert!(disk
        .lock()
        .unwrap()
        .peek(1, crate::nats_publisher::PUBLISH_BATCH_BYTES)
        .unwrap()
        .messages
        .is_empty());
    println!(
        "REAL BROKER PASS: 1000 byte-identical ordered records, retired after stream-info reply"
    );
}

#[tokio::test]
async fn producer_handoff_recovery_keeps_history_and_pending_alerts() {
    let f = Fixture::new(1024 * 1024);
    let handle = f.start();
    handle.counters.record_loss(Boundary::ProducerHandoff, 42);
    let (gaps, pending) = {
        let ledger = handle.counters.loss.lock().unwrap();
        assert!(ledger.impaired());
        (ledger.gaps(), ledger.pending())
    };
    assert!(handle.publish("test".into(), fixture_frame(43)).await);
    handle.counters.resumed(Boundary::OutageSpool);
    {
        let ledger = handle.counters.loss.lock().unwrap();
        assert!(
            !ledger.impaired(),
            "ProducerHandoff remained permanently impaired after successful admission"
        );
        assert_eq!(ledger.gaps(), gaps);
        assert_eq!(ledger.pending(), pending);
    }
    let reopened = Ledger::open(&f.config.directory).unwrap();
    assert!(!reopened.impaired());
    assert_eq!(reopened.gaps(), gaps);
    assert_eq!(reopened.pending(), pending);
}

#[tokio::test]
async fn refused_durable_admission_does_not_resume_producer_handoff() {
    let f = Fixture::new(46);
    let handle = f.start();
    handle.counters.record_loss(Boundary::ProducerHandoff, 42);
    assert!(!handle.publish("test".into(), fixture_frame(43)).await);
    handle.counters.resumed(Boundary::OutageSpool);
    let ledger = handle.counters.loss.lock().unwrap();
    assert!(
        ledger.impaired(),
        "refused admission falsely cleared producer impairment"
    );
    assert_eq!(ledger.gaps()[0].boundary, Boundary::ProducerHandoff);
    assert_eq!(ledger.gaps()[0].count, 1);
}

#[tokio::test]
async fn publisher_confirms_each_byte_bounded_large_record_batch() {
    let f = Fixture::new(32 * 1024 * 1024);
    let handle = f.start();
    let payload_len = 1024 * 1024 - 46 - "test.telemetry".len();
    for i in 0..17_u8 {
        assert!(
            handle
                .publish("test.telemetry".into(), vec![i; payload_len])
                .await
        );
    }
    let peer = Peer::start(&f, true).await;
    assert!(handle.rotate_credentials().await);
    until(
        || handle.status.spool_bytes.load(Ordering::Relaxed) == 0,
        30,
    )
    .await;
    let batches = peer.batch_bytes.lock().unwrap();
    assert!(batches.iter().filter(|size| **size > 0).count() >= 5);
    assert!(
        batches.iter().all(|size| *size <= 4 * 1024 * 1024),
        "publisher materialized/sent a count-only large-record batch: {batches:?}"
    );
    let seen = peer.seen.lock().unwrap();
    assert_eq!(seen.len(), 17);
    for (i, payload) in seen.iter().enumerate() {
        assert_eq!(payload.len(), payload_len);
        assert!(payload.iter().all(|byte| *byte == i as u8));
    }
}

#[tokio::test]
async fn local_mode_has_no_delivery_or_spool() {
    let handle = NatsHandle::local(DropCounters::new());
    assert!(handle.tx.is_closed());
    assert!(!handle.publish("test.local".into(), vec![1]).await);
    assert_eq!(handle.status.connection_state(), "disabled");
    assert_eq!(handle.status.spool_bytes.load(Ordering::Relaxed), 0);
    assert_eq!(handle.counters.publish_failed.load(Ordering::Relaxed), 0);
}

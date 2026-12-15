// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::super::inventory::{Change, Inventory, InventorySource, Usb};
use super::super::mapping::{Mapping, MappingSource};
use super::*;
use std::collections::VecDeque;
fn puck() -> Usb {
    Usb {
        bus: 1,
        number: 2,
        vendor: 0x1546,
        product: 0x01a7,
        driver: None,
        product_name: None,
    }
}
fn bridge(n: u16) -> Usb {
    Usb {
        bus: 1,
        number: n,
        vendor: 0x10c4,
        product: 0xea60,
        driver: None,
        product_name: None,
    }
}
#[derive(Default)]
struct BusSource {
    online: bool,
    fail: bool,
    scan: Vec<Usb>,
    during: VecDeque<Vec<Change>>,
    pending: Vec<Change>,
}
impl InventorySource for BusSource {
    fn subscribe(&mut self) -> Result<()> {
        self.online = true;
        Ok(())
    }
    fn scan(&mut self) -> Result<Vec<Usb>> {
        assert!(self.online, "enumerated before subscribing");
        if self.fail {
            return Err("incomplete scan".into());
        }
        self.pending
            .extend(self.during.pop_front().unwrap_or_default());
        Ok(self.scan.clone())
    }
    fn drain(&mut self) -> Result<Vec<Change>> {
        Ok(std::mem::take(&mut self.pending))
    }
}
struct Link {
    held: bool,
}
impl MappingSource for Link {
    fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping> {
        Ok(Mapping {
            usb: Some(puck()),
            alias: mapping::Alias::Resolved,
            runtime: true,
            rules: vec!["99-fixture.rules".into()],
            notes: Vec::new(),
            incomplete: false,
            same_host_node: self.held,
            holder: engine
                .filter(|u| self.held && u.runtime == Runtime::Running)
                .and_then(|u| u.invocation.clone()),
        })
    }
}
#[test]
fn inventory_race_and_recovery() -> Result<()> {
    let (dir, mut w, _) = fixture()?;
    let mut inv = Inventory::default();
    let mut bus = BusSource {
        scan: vec![puck()],
        during: VecDeque::from([vec![
            Change {
                usb: bridge(4),
                add: true,
            },
            Change {
                usb: bridge(4),
                add: true,
            },
        ]]),
        ..Default::default()
    };
    inv.observe(&mut w, &mut bus, true, || stamp(10000))?;
    let first = snapshot(&dir)?;
    assert_eq!(first.devices.len(), 2);
    assert_eq!(
        first
            .events
            .iter()
            .filter(|e| e.kind == EventKind::DeviceSeen && e.method == Method::Event)
            .count(),
        1
    );
    let mut link = Link { held: false };
    mapping::project(&mut w, None, &mut link, None, Method::Reconcile, || {
        stamp(10000)
    })?;
    bus.scan = vec![bridge(4)];
    bus.fail = true;
    inv.observe(&mut w, &mut bus, true, || stamp(55000))?;
    let gap = snapshot(&dir)?;
    assert_eq!(gap.devices, first.devices);
    assert_eq!(
        gap.coverage
            .iter()
            .find(|r| r.covered_source == Source::Host)
            .unwrap()
            .coverage_state,
        CoverageState::Lost
    );
    bus.fail = false;
    inv.observe(&mut w, &mut bus, false, || stamp(55001))?;
    let s = snapshot(&dir)?;
    let missed: Vec<_> = s
        .events
        .iter()
        .filter(|e| e.kind == EventKind::MissedEvent)
        .collect();
    assert_eq!(missed.len(), 1);
    let e = missed[0];
    assert_eq!(
        (e.method, e.observed_ms, e.boot_id.as_str()),
        (Method::Reconcile, 55001, "B")
    );
    assert!(
        e.payload
            .changes
            .iter()
            .any(|c| c.table == "devices" && c.after.is_none() && c.before.is_some())
    );
    assert!(
        e.payload
            .changes
            .iter()
            .any(|c| c.table == "slots" && c.after.as_ref().unwrap()["attachment"].is_null())
    );
    assert_eq!(s.devices.len(), 1);
    bus.scan.push(puck());
    inv.observe(&mut w, &mut bus, true, || stamp(100001))?;
    inv.observe(&mut w, &mut bus, true, || stamp(145001))?;
    let s = snapshot(&dir)?;
    assert_eq!(s.devices.len(), 2);
    assert_eq!(
        s.events
            .iter()
            .filter(|e| e.kind == EventKind::MissedEvent)
            .count(),
        2
    );
    assert!(
        s.events
            .windows(2)
            .all(|e| e[0].boot_count < e[1].boot_count)
    );
    Ok(())
}
#[test]
fn unverified_inventory_preserves_mapping_without_assigning_models() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut inv = Inventory::default();
    let mut bus = BusSource {
        scan: vec![puck()],
        ..Default::default()
    };
    inv.observe(&mut w, &mut bus, true, || stamp(10000))?;
    let mut link = Link { held: true };
    let unit = src.unit(ContainerName::Engine)?;
    mapping::project(&mut w, None, &mut link, Some(&unit), Method::Event, || {
        stamp(10000)
    })?;
    let before = snapshot(&dir)?;
    for usb in [
        Usb {
            vendor: 1,
            product: 1,
            driver: None,
            product_name: None,
            number: 8,
            bus: 1,
        },
        Usb {
            vendor: 1,
            product: 2,
            driver: None,
            product_name: None,
            number: 9,
            bus: 1,
        },
        bridge(3),
        bridge(4),
    ] {
        bus.pending.push(Change { usb, add: true });
    }
    inv.observe(&mut w, &mut bus, false, || stamp(11000))?;
    mapping::project(&mut w, None, &mut link, Some(&unit), Method::Event, || {
        stamp(11000)
    })?;
    let s = snapshot(&dir)?;
    assert_eq!(s.devices.len(), 5);
    assert!(s.devices.iter().all(|d| d.slot.is_none()
        && d.candidate_keys.is_empty()
        && d.eligibility == Eligibility::Unassigned));
    assert!(s.model_evidence.is_empty());
    assert_eq!(before.slots, s.slots);
    assert_eq!(s.slots[0].state, SlotState::Active);
    assert!(s.slots[0].model_key.is_none());
    assert!(s.preferences.is_empty() && s.migration.is_empty());
    Ok(())
}
#[test]
fn legacy_mapping() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut bus = BusSource {
        scan: vec![puck(), bridge(3)],
        ..Default::default()
    };
    let mut inv = Inventory::default();
    inv.observe(&mut w, &mut bus, true, || stamp(10000))?;
    let engine = units(&mut w, &mut src, [Method::Event; 2], || stamp(10000))?;
    let mut link = Link { held: false };
    mapping::project(
        &mut w,
        None,
        &mut link,
        engine.as_ref(),
        Method::Event,
        || stamp(10000),
    )?;
    let s = snapshot(&dir)?;
    let slot = &s.slots[0];
    assert!(slot.engine_gen.is_none());
    assert!(slot.mapped_gen.is_some() && slot.selection == Selection::Legacy);
    assert!(slot.evidence.reason.contains("99-fixture.rules"));
    link.held = true;
    mapping::project(
        &mut w,
        None,
        &mut link,
        engine.as_ref(),
        Method::Event,
        || stamp(10100),
    )?;
    import(&mut w, &mut src, Method::Event, || stamp(10100))?;
    let before = snapshot(&dir)?;
    assert!(before.slots[0].engine_gen.is_some() && before.slots[0].state == SlotState::Active);
    let held = before
        .devices
        .iter()
        .find(|d| Some(d.attachment) == before.slots[0].attachment)
        .unwrap();
    assert_eq!(held.owner, Owner::Engine);
    assert_eq!(held.evidence.revision, before.slots[0].evidence.revision);
    inv.observe(&mut w, &mut bus, true, || stamp(10150))?;
    assert!(
        snapshot(&dir)?
            .devices
            .iter()
            .any(|d| d.owner == Owner::Engine)
    );
    src.engine = Runtime::Stopped;
    let engine = units(&mut w, &mut src, [Method::Event; 2], || stamp(10200))?;
    mapping::project(
        &mut w,
        None,
        &mut link,
        engine.as_ref(),
        Method::Event,
        || stamp(10200),
    )?;
    let after = snapshot(&dir)?;
    let clock = Clock {
        boot: "B",
        ms: 10200,
        trusted_utc_ms: Some(10200),
    };
    assert!(after.slots[0].engine_gen.is_none());
    assert_eq!(after.devices.len(), 2);
    let released = after
        .devices
        .iter()
        .find(|d| d.attachment == held.attachment)
        .unwrap();
    assert_eq!(released.owner, Owner::Unknown);
    assert_eq!(released.evidence.revision, after.slots[0].evidence.revision);
    assert_eq!(
        after.row_freshness(Some(&after.devices[0].evidence), clock),
        Freshness::Current
    );
    assert_eq!(
        after.receiver_freshness(after.receiver_status.first(), true, true, clock),
        Freshness::Stale
    );
    Ok(())
}
#[test]
fn observer_write_boundary() -> Result<()> {
    use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
    use std::{fs, mem::MaybeUninit};
    let dir = TempDir::new()?;
    let state = dir.path().join("state");
    fs::create_dir(&state)?;
    let mut src = Synthetic {
        report: serde_json::to_vec(&payload("1970-01-01T00:00:10Z"))?,
        engine: Runtime::Running,
        console: Some(Runtime::Running),
    };
    let host = dir.path().join("host");
    fs::create_dir(&host)?;
    let rule = host.join("99-fixture.rules");
    fs::write(&rule, b"legacy rule")?;
    let (mut holder, mut receiver) = std::os::unix::net::UnixStream::pair()?;
    use std::io::{Read, Write};
    let watch = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC)?;
    let mask = WatchFlags::MODIFY
        | WatchFlags::ATTRIB
        | WatchFlags::CLOSE_WRITE
        | WatchFlags::CREATE
        | WatchFlags::DELETE
        | WatchFlags::MOVED_FROM
        | WatchFlags::MOVED_TO;
    let root_id = inotify::add_watch(&watch, dir.path(), mask)?;
    let state_id = inotify::add_watch(&watch, &state, mask)?;
    let host_id = inotify::add_watch(&watch, &host, mask)?;
    let mut w = Writer::open(
        &state.join("state.db"),
        "B",
        "W",
        stamp(10000),
        Default::default(),
    )?;
    w.running(stamp(10000))?;
    let mut bus = BusSource {
        scan: vec![puck()],
        ..Default::default()
    };
    Inventory::default().observe(&mut w, &mut bus, true, || stamp(10100))?;
    let engine = units(&mut w, &mut src, [Method::Event; 2], || stamp(10100))?;
    mapping::project(
        &mut w,
        None,
        &mut Link { held: true },
        engine.as_ref(),
        Method::Event,
        || stamp(10100),
    )?;
    import(&mut w, &mut src, Method::Event, || stamp(10100))?;
    w.stop(stamp(11000))?;
    holder.write_all(b"ok")?;
    let mut data = [0; 2];
    receiver.read_exact(&mut data)?;
    assert_eq!(&data, b"ok");
    let mut bytes = [MaybeUninit::uninit(); 8192];
    let mut reader = inotify::Reader::new(watch, &mut bytes);
    let mut writes = 0;
    loop {
        match reader.next() {
            Ok(e) => {
                assert!(
                    ![root_id, host_id].contains(&e.wd()),
                    "write outside state directory"
                );
                assert_eq!(e.wd(), state_id);
                writes += 1;
            }
            Err(rustix::io::Errno::AGAIN) => break,
            Err(e) => return Err(e.into()),
        }
    }
    assert!(writes > 0);
    assert_eq!(fs::read(rule)?, b"legacy rule");
    Ok(())
}
#[test]
fn frozen_sample_with_witnessed_holder() -> Result<()> {
    let (dir, mut w, mut src) = fixture()?;
    let mut bus = BusSource {
        scan: vec![puck()],
        ..Default::default()
    };
    let mut inv = Inventory::default();
    let mut link = Link { held: true };
    let mut attachment = None;
    for (ms, written) in [
        (10000, "1970-01-01T00:00:10Z"),
        (86_410_000, "1970-01-02T00:00:10Z"),
    ] {
        w.running(stamp(ms))?;
        inv.observe(&mut w, &mut bus, true, || stamp(ms))?;
        let engine = units(&mut w, &mut src, [Method::Reconcile; 2], || stamp(ms))?;
        mapping::project(
            &mut w,
            None,
            &mut link,
            engine.as_ref(),
            Method::Reconcile,
            || stamp(ms),
        )?;
        src.report = serde_json::to_vec(&payload(written))?;
        import(&mut w, &mut src, Method::Event, || stamp(ms))?;
        let s = snapshot(&dir)?;
        let gps = &s.slots[0];
        assert_eq!(gps.state, SlotState::Active);
        assert!(gps.engine_gen.is_some() && gps.attachment.is_some());
        if let Some(previous) = attachment {
            assert_eq!(gps.attachment, Some(previous));
        }
        attachment = gps.attachment;
        let reading = &s.receiver_status[0];
        assert_eq!(reading.sensor_state, Some(SensorState::Degraded));
        assert!(
            reading
                .evidence
                .reason
                .contains("engine reports stale position")
        );
        if ms > 10000 {
            let clock = Clock {
                boot: "B",
                ms,
                trusted_utc_ms: Some(ms as i64),
            };
            assert_eq!(reading.sample_utc_ms, Some(10000));
            assert_eq!(
                s.receiver_freshness(Some(reading), reading.hdop.is_some(), true, clock)
                    .label(),
                "Last known"
            );
            assert_eq!(
                s.receiver_freshness(
                    Some(reading),
                    reading.satellites_used.is_some(),
                    true,
                    clock
                )
                .label(),
                "Last known"
            );
            assert_eq!(s.slot_freshness(Some(gps), clock), Freshness::Current);
        }
    }
    Ok(())
}

#[test]
fn recycled_device_number_cannot_confirm_use() -> Result<()> {
    struct ContainerOnly;
    impl MappingSource for ContainerOnly {
        fn mapping(&mut self, engine: Option<&Unit>) -> Result<Mapping> {
            let mut m = Link { held: true }.mapping(engine)?;
            m.same_host_node = false;
            Ok(m)
        }
    }
    let (dir, mut w, mut src) = fixture()?;
    Inventory::default().observe(
        &mut w,
        &mut BusSource {
            scan: vec![puck()],
            ..Default::default()
        },
        true,
        || stamp(10000),
    )?;
    let engine = src.unit(ContainerName::Engine)?;
    mapping::project(
        &mut w,
        None,
        &mut ContainerOnly,
        Some(&engine),
        Method::Event,
        || stamp(10000),
    )?;
    let s = snapshot(&dir)?;
    assert!(s.slots[0].engine_gen.is_none());
    assert!(
        s.slots[0]
            .evidence
            .reason
            .contains("Engine holds mapped port")
    );
    assert!(
        s.slots[0]
            .evidence
            .reason
            .contains("attachment unconfirmed")
    );
    Ok(())
}

struct Paths<'a> {
    alias: &'a std::path::Path,
    runtime: &'a std::path::Path,
}

impl MappingSource for Paths<'_> {
    fn mapping(&mut self, _: Option<&Unit>) -> Result<Mapping> {
        Ok(Mapping::collect(self.alias, self.runtime, None))
    }
}

#[test]
fn empty_requires_observed_absence() -> Result<()> {
    use std::path::Path;
    let (dir, mut w, _) = fixture()?;
    let absent = dir.path().join("missing");
    let dangling = dir.path().join("dangling");
    std::os::unix::fs::symlink(&absent, &dangling)?;
    let catalogue = brrd_core::catalogue::VerifiedCatalogue::load(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../catalogue"),
    )?;
    let mut inv = Inventory::new(Ok(&catalogue));
    let mut bus = BusSource::default();
    let mut ms = 10_000;
    // A peripheral with no GPS match must not count as a receiver.
    let peripheral = Usb {
        vendor: 0x1d6b,
        product: 2,
        ..puck()
    };
    for scan in [vec![], vec![peripheral], vec![bridge(3)]] {
        let present = scan == [bridge(3)];
        bus.scan = scan;
        inv.observe(&mut w, &mut bus, true, || stamp(ms))?;
        for (alias, link_note) in [
            (absent.as_path(), "GPS alias absent"),
            (Path::new("/dev/zero"), "legacy GPS link observed"),
            (dir.path(), "GPS alias unavailable"),
            (
                dangling.as_path(),
                "legacy GPS link observed, target unresolved",
            ),
        ] {
            for (runtime, node_note) in [
                (absent.as_path(), "runtime mapping absent"),
                (Path::new("/dev/zero"), "runtime node observed"),
                (dir.path(), "runtime mapping unavailable"),
            ] {
                ms += 1;
                mapping::project(
                    &mut w,
                    Some(&catalogue),
                    &mut Paths { alias, runtime },
                    None,
                    Method::Reconcile,
                    || stamp(ms),
                )?;
                let s = snapshot(&dir)?;
                let slot = &s.slots[0];
                let reason = &slot.evidence.reason;
                eprintln!(
                    "devices={} bridge={present} {:?} {reason}",
                    s.devices.len(),
                    slot.state
                );
                assert!(
                    reason.contains(link_note) && reason.contains(node_note),
                    "{reason}"
                );
                assert_eq!(
                    slot.state,
                    if !present && alias == absent {
                        SlotState::Empty
                    } else {
                        SlotState::Faulted
                    },
                    "{reason}"
                );
                assert_eq!(reason.starts_with(PENDING_BRIDGE), present);
                assert!(slot.attachment.is_none() && slot.engine_gen.is_none());
            }
        }
    }
    Ok(())
}

#[test]
fn incomplete_inventory_cannot_establish_empty() -> Result<()> {
    let (dir, mut w, _) = fixture()?;
    let absent = dir.path().join("missing");
    let mut paths = Paths {
        alias: &absent,
        runtime: dir.path(),
    };
    let mut inv = Inventory::default();
    let mut bus = BusSource {
        fail: true,
        ..Default::default()
    };
    inv.observe(&mut w, &mut bus, true, || stamp(10_000))?;
    mapping::project(&mut w, None, &mut paths, None, Method::Reconcile, || {
        stamp(10_000)
    })?;
    assert!(snapshot(&dir)?.slots.is_empty());

    bus.fail = false;
    inv.observe(&mut w, &mut bus, true, || stamp(11_000))?;
    mapping::project(&mut w, None, &mut paths, None, Method::Reconcile, || {
        stamp(11_001 + LEASE_MS)
    })?;
    assert!(snapshot(&dir)?.slots.is_empty());

    // With an unclassified attachment, a refused catalogue leaves candidacy unknown.
    bus.scan.push(bridge(3));
    let now = stamp(12_000 + LEASE_MS);
    inv.observe(&mut w, &mut bus, true, || now)?;
    mapping::project(&mut w, None, &mut paths, None, Method::Reconcile, || now)?;
    let prior = snapshot(&dir)?.slots;
    assert_eq!(prior[0].state, SlotState::Faulted);
    bus.fail = true;
    bus.scan.clear();
    let later = stamp(now.ms + 1);
    inv.observe(&mut w, &mut bus, true, || later)?;
    mapping::project(&mut w, None, &mut paths, None, Method::Reconcile, || later)?;
    let s = snapshot(&dir)?;
    assert_eq!(s.slots, prior);
    assert_eq!(
        s.slot_freshness(
            s.slots.first(),
            Clock {
                boot: "B",
                ms: later.ms,
                trusted_utc_ms: later.utc_ms
            }
        ),
        Freshness::Stale
    );
    Ok(())
}

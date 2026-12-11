// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use brrd_core::store::*;
use brrd_hostd::{Mutation, Observation, Result, Row, Stamp, Writer};
use serde_json::json;

pub(super) const DAY: u64 = 86_400_000;
pub(super) fn stamp(ms: u64) -> Stamp {
    Stamp {
        ms,
        utc_ms: Some(1_000_000 + ms as i64),
    }
}
pub(super) fn clock(ms: u64) -> Clock<'static> {
    Clock {
        boot: "boot-A",
        ms,
        trusted_utc_ms: stamp(ms).utc_ms,
    }
}

pub(super) fn publish(
    w: &mut Writer,
    source: Source,
    kind: EventKind,
    time: u64,
    reason: &str,
    detail: serde_json::Value,
    rows: Vec<Row>,
) -> Result<()> {
    let observation = Observation {
        source,
        kind,
        method: Method::Reconcile,
        time: stamp(time),
        reason: reason.into(),
        detail: serde_json::from_value(detail)?,
        changes: rows
            .into_iter()
            .map(|r| Mutation::Put(Box::new(r)))
            .collect(),
    };
    w.publish(&[observation], stamp(time))
}
pub(super) fn coverage(w: &mut Writer, source: Source, time: u64, lost: bool) -> Result<()> {
    let r = Coverage {
        evidence: w.head().evidence.clone(),
        covered_source: source,
        epoch: 1,
        coverage_state: if lost {
            CoverageState::Lost
        } else {
            CoverageState::Observing
        },
        last_positive_ms: Some(if lost { time - 1 } else { time }),
        deadline_ms: Some(time + LEASE_MS),
        gaps: vec![],
    };
    publish(
        w,
        Source::Writer,
        if lost {
            EventKind::SourceLost
        } else {
            EventKind::SourceRecovered
        },
        time,
        if lost {
            "Source disconnected"
        } else {
            "Source observed"
        },
        json!({"covered_source":source,"epoch":1}),
        vec![Row::Coverage(r)],
    )
}
pub(super) fn slots(w: &mut Writer, time: u64) -> Result<()> {
    let rows = [Slot::Wifi, Slot::Bluetooth, Slot::Gps]
        .into_iter()
        .map(|slot| {
            Row::Slot(SlotStatus {
                evidence: w.head().evidence.clone(),
                slot,
                implemented: Flag(slot == Slot::Gps),
                binding_gen: None,
                model_key: None,
                attachment: None,
                selection: Selection::None,
                state: SlotState::Empty,
                mapped_gen: None,
                transport_ref: None,
                engine_gen: None,
                next_action: None,
            })
        })
        .collect();
    publish(
        w,
        Source::Host,
        EventKind::InventoryComplete,
        time,
        "No sensors observed",
        json!({"covered_source":"host","epoch":1}),
        rows,
    )
}
pub(super) fn inventory(w: &mut Writer, time: u64) -> Result<()> {
    // SHA-256 of the signed index for the checked-in catalogue-src entries.
    let digest = "c8453699eba981dfe403287df0a1511537d7ffcd80cac87dfd322d589c63c9f1";
    let reconfirm = w.last_catalogue_digest() == Some(digest);
    if !reconfirm {
        publish(
            w,
            Source::Host,
            EventKind::CatalogueActivated,
            time,
            "Verified catalogue activated",
            json!({"catalogue_digest":digest}),
            vec![],
        )?;
    }
    let e = w.head().evidence.clone();
    let puck = Device {
        evidence: e.clone(),
        attachment: 1,
        bus: Bus::Usb,
        kind: DeviceKind::Receiver,
        details: [("descriptor".into(), "USB 001/001 1546:01a7".into())].into(),
        candidate_keys: vec!["RBM-0003".into()],
        slot: Some(Slot::Gps),
        eligibility: Eligibility::Eligible,
        owner: Owner::Unknown,
    };
    let bridge = Device {
        attachment: 2,
        eligibility: Eligibility::Pending,
        owner: Owner::Unknown,
        candidate_keys: vec!["RBM-0008".into()],
        details: [("descriptor".into(), "USB 001/002 10c4:ea60".into())].into(),
        ..puck.clone()
    };
    let mut refreshed = Vec::new();
    for (device, vendor, product, profile) in [
        (puck, "1546", "01a7", Some("1".to_owned())),
        (bridge, "10c4", "ea60", None),
    ] {
        let model = ModelEvidence {
            evidence: e.clone(),
            attachment: device.attachment,
            catalogue_digest: digest.into(),
            candidate_keys: device.candidate_keys.clone(),
            match_inputs: [
                ("bus".into(), "usb".into()),
                ("vendor_id".into(), vendor.into()),
                ("product_id".into(), product.into()),
            ]
            .into(),
            eligibility: device.eligibility,
            profile_revision: profile,
            preference_rank: None,
        };
        let attachment = device.attachment;
        let slot = device.slot;
        let reason = if device.eligibility == Eligibility::Pending {
            "Shared bridge; receiver model unconfirmed"
        } else {
            "Receiver candidate observed"
        };
        let rows = [Row::Device(device), Row::Model(model)];
        if reconfirm {
            refreshed.extend(rows);
        } else {
            publish(
                w,
                Source::Host,
                EventKind::DeviceSeen,
                time,
                reason,
                json!({"attachment":attachment,"slot":slot}),
                rows.into(),
            )?;
        }
    }
    if reconfirm {
        publish(
            w,
            Source::Host,
            EventKind::Rollup,
            time,
            "USB inventory reconfirmed",
            json!({"start_ms":time,"end_ms":time,"count":refreshed.len()}),
            refreshed,
        )?;
    }
    let slot = SlotStatus {
        evidence: e,
        slot: Slot::Gps,
        implemented: Flag(true),
        binding_gen: Some(4),
        model_key: Some("RBM-0003".into()),
        attachment: Some(1),
        selection: Selection::Legacy,
        state: SlotState::Active,
        mapped_gen: Some(4),
        transport_ref: Some("/run/brrdfeeder-gps/device".into()),
        engine_gen: Some(4),
        next_action: None,
    };
    publish(
        w,
        Source::Host,
        if reconfirm {
            EventKind::Rollup
        } else {
            EventKind::SlotChanged
        },
        time,
        "Engine holds receiver port; legacy GPS link observed",
        if reconfirm {
            json!({"start_ms":time,"end_ms":time,"count":1})
        } else {
            json!({"slot":"gps","binding_gen":slot.binding_gen})
        },
        vec![Row::Slot(slot)],
    )
}
pub(super) fn engine(w: &mut Writer, time: u64, sample: u64) -> Result<()> {
    let r = ReceiverStatus {
        evidence: w.head().evidence.clone(),
        binding_gen: 4,
        engine_invocation: Some("engine-A".into()),
        report_utc_ms: stamp(time).utc_ms,
        sample_utc_ms: stamp(sample).utc_ms,
        import_ms: time,
        interval_s: Some(5),
        sensor_state: Some(SensorState::Degraded),
        fix_quality: None,
        satellites_used: Some(0),
        hdop: Some(9.4),
        error_count: None,
        rating: None,
        clock_trusted: None,
        cleared: None,
        per_system: None,
    };
    publish(
        w,
        Source::Engine,
        EventKind::GpsStatus,
        time,
        "Engine waiting for GPS fix",
        json!({"covered_source":"engine"}),
        vec![Row::Receiver(r)],
    )
}
pub(super) fn containers(w: &mut Writer, time: u64, stopped: bool) -> Result<()> {
    let engine = Container {
        evidence: w.head().evidence.clone(),
        name: ContainerName::Engine,
        invocation: Some("engine-A".into()),
        runtime: if stopped {
            Runtime::Stopped
        } else {
            Runtime::Running
        },
        health: None,
        transition_ms: Some(time),
        exit_cause: None,
    };
    let console = Container {
        name: ContainerName::Brrdhouse,
        runtime: Runtime::Failed,
        invocation: Some("console-A".into()),
        exit_cause: Some("exit 1".into()),
        ..engine.clone()
    };
    publish(
        w,
        Source::Containers,
        EventKind::ContainerStatus,
        time,
        "Container state witnessed",
        json!({"covered_source":"containers"}),
        vec![Row::Container(engine), Row::Container(console)],
    )
}

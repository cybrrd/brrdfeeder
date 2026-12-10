// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Usb {
    pub bus: u16,
    pub number: u16,
    pub vendor: u16,
    pub product: u16,
}
impl Usb {
    pub fn descriptor(&self) -> String {
        format!(
            "USB {:03}/{:03} {:04x}:{:04x}",
            self.bus, self.number, self.vendor, self.product
        )
    }
    fn row(&self, evidence: Evidence, attachment: u64) -> Device {
        let candidate = match (self.vendor, self.product) {
            (0x1546, 0x01a7) => Some("RBM-0003"),
            (0x10c4, 0xea60) => Some("RBM-0008"),
            _ => None,
        };
        Device {
            evidence,
            attachment,
            bus: Bus::Usb,
            kind: if candidate.is_some() {
                DeviceKind::Receiver
            } else {
                DeviceKind::Peripheral
            },
            details: BTreeMap::from([("descriptor".into(), self.descriptor())]),
            candidate_keys: candidate.into_iter().map(str::to_owned).collect(),
            slot: candidate.map(|_| Slot::Gps),
            eligibility: if candidate.is_some() {
                Eligibility::Pending
            } else {
                Eligibility::Unassigned
            },
            owner: Owner::Unknown,
        }
    }
}
pub(super) struct Change {
    pub add: bool,
    pub usb: Usb,
}
pub(super) trait InventorySource {
    fn subscribe(&mut self) -> Result<()>;
    fn scan(&mut self) -> Result<Vec<Usb>>;
    fn drain(&mut self) -> Result<Vec<Change>>;
}
#[derive(Default)]
pub(super) struct Inventory {
    subscribed: bool,
}
impl Inventory {
    pub(super) fn observe(
        &mut self,
        w: &mut Writer,
        src: &mut impl InventorySource,
        full: bool,
        clock: impl Fn() -> Stamp,
    ) -> Result<bool> {
        let recover = !self.subscribed;
        let result = (|| -> Result<_> {
            if recover {
                src.subscribe()?;
                self.subscribed = true;
            }
            let scan = if full || recover {
                Some(src.scan()?)
            } else {
                None
            };
            let events = src.drain()?;
            Ok((scan, events))
        })();
        let now = clock();
        let Ok((scan, events)) = result else {
            self.subscribed = false;
            let lost = stored::<Coverage>(w, "coverage")?.into_iter().any(|c| {
                c.covered_source == Source::Host
                    && c.evidence.writer_id == w.head().evidence.writer_id
                    && c.coverage_state == CoverageState::Lost
            });
            if !lost {
                w.publish(
                    &[coverage(w, Source::Host, false, Method::Reconcile, now)?],
                    now,
                )?;
            }
            return Ok(false);
        };
        let prior_pass = stored::<Coverage>(w, "coverage")?
            .into_iter()
            .any(|c| c.covered_source == Source::Host && c.last_positive_ms.is_some());
        // Replay the buffered edges over the scan. A remove/add at the same bus
        // address ends the old attachment even when both scan images look alike.
        let mut desired = scan.map(|rows| {
            rows.into_iter()
                .map(|u| (u.descriptor(), u))
                .collect::<BTreeMap<_, _>>()
        });
        let changed = desired.is_some() || !events.is_empty();
        let mut notified = BTreeSet::new();
        for event in events {
            let first = notified.insert(event.usb.descriptor());
            if first
                && !event.add
                && desired
                    .as_ref()
                    .is_some_and(|rows| rows.contains_key(&event.usb.descriptor()))
                && find(w, &event.usb)?.is_none()
            {
                insert(w, &event.usb, Method::Reconcile, prior_pass, now)?;
            }
            if let Some(rows) = &mut desired {
                if event.add {
                    rows.insert(event.usb.descriptor(), event.usb.clone());
                } else {
                    rows.remove(&event.usb.descriptor());
                }
            }
            let prior = find(w, &event.usb)?;
            if event.add && prior.is_none() {
                insert(w, &event.usb, Method::Event, false, now)?;
            }
            if !event.add
                && let Some(row) = prior
            {
                remove(w, &row, Method::Event, false, now)?;
            }
        }
        if let Some(rows) = desired {
            let boot = w.head().evidence.boot_id.clone();
            let mut confirmed = BTreeSet::new();
            let mut rollup = Vec::new();
            for old in stored::<Device>(w, "devices")? {
                let key = old.details.get("descriptor");
                if old.evidence.boot_id == boot
                    && let Some(usb) = key.and_then(|k| rows.get(k))
                {
                    confirmed.insert(usb.descriptor());
                    if notified.contains(&usb.descriptor()) {
                        continue;
                    }
                    rollup.push(put(Row::Device(
                        usb.row(old.evidence.clone(), old.attachment),
                    )));
                } else {
                    remove(w, &old, Method::Reconcile, true, now)?;
                }
            }
            for (key, usb) in &rows {
                if !confirmed.contains(key) {
                    insert(w, usb, Method::Reconcile, prior_pass, now)?;
                }
            }
            let mut out = vec![coverage(w, Source::Host, true, Method::Reconcile, now)?];
            if !rollup.is_empty() {
                out.push(record(
                    EventKind::Rollup,
                    Source::Host,
                    Method::Reconcile,
                    now,
                    "USB inventory reconfirmed",
                    json!({"start_ms":now.ms,"end_ms":now.ms,"count":rollup.len()}),
                    rollup,
                )?);
            }
            w.publish(&out, now)?;
        }
        Ok(changed)
    }
}
fn find(w: &Writer, usb: &Usb) -> Result<Option<Device>> {
    let key = usb.descriptor();
    Ok(stored::<Device>(w, "devices")?.into_iter().find(|d| {
        d.evidence.boot_id == w.head().evidence.boot_id && d.details.get("descriptor") == Some(&key)
    }))
}
fn event(
    w: &Writer,
    row: &Device,
    method: Method,
    missed: bool,
    add: bool,
    now: Stamp,
    changes: Vec<Mutation>,
) -> Result<Observation> {
    let reason = if add {
        match row.candidate_keys.first().map(String::as_str) {
            Some("RBM-0008") => "Shared bridge; receiver model unconfirmed",
            Some(_) => "Receiver candidate observed",
            None => "Present; no slot applies",
        }
    } else {
        "Device disconnected"
    };
    let (kind, detail) = if missed {
        let since = if add {
            stored::<Coverage>(w, "coverage")?
                .into_iter()
                .find(|c| {
                    c.covered_source == Source::Host
                        && c.evidence.boot_id == w.head().evidence.boot_id
                })
                .and_then(|c| c.last_positive_ms)
        } else {
            (row.evidence.boot_id == w.head().evidence.boot_id).then_some(row.evidence.observed_ms)
        };
        (
            EventKind::MissedEvent,
            json!({"covered_source":"host","affected_table":"devices","affected_key":[row.evidence.boot_id,row.attachment],"since_ms":since,"confirmed_ms":now.ms}),
        )
    } else {
        (
            if add {
                EventKind::DeviceSeen
            } else {
                EventKind::DeviceRemoved
            },
            json!({"attachment":row.attachment,"slot":row.slot}),
        )
    };
    record(kind, Source::Host, method, now, reason, detail, changes)
}
fn insert(w: &mut Writer, usb: &Usb, method: Method, missed: bool, now: Stamp) -> Result<()> {
    let attachment = w
        .head()
        .head_seq
        .checked_add(1)
        .ok_or("attachment exhausted")?;
    let row = usb.row(w.head().evidence.clone(), attachment);
    w.publish(
        &[event(
            w,
            &row,
            method,
            missed,
            true,
            now,
            vec![put(Row::Device(row.clone()))],
        )?],
        now,
    )
}
fn remove(w: &mut Writer, row: &Device, method: Method, missed: bool, now: Stamp) -> Result<()> {
    let mut changes = vec![Mutation::Delete {
        table: "devices",
        key: vec![json!(row.evidence.boot_id), json!(row.attachment)],
    }];
    for mut slot in stored::<SlotStatus>(w, "slots")? {
        if slot.evidence.boot_id == row.evidence.boot_id && slot.attachment == Some(row.attachment)
        {
            if let Some(gen_id) = slot.binding_gen
                && stored::<ReceiverStatus>(w, "receiver_status")?
                    .iter()
                    .any(|r| r.binding_gen == gen_id)
            {
                changes.push(Mutation::Delete {
                    table: "receiver_status",
                    key: vec![json!(gen_id)],
                });
            }
            slot.attachment = None;
            slot.binding_gen = None;
            slot.mapped_gen = None;
            slot.engine_gen = None;
            slot.transport_ref = None;
            slot.selection = Selection::None;
            slot.state = SlotState::Empty;
            slot.model_key = None;
            slot.next_action = None;
            changes.push(put(Row::Slot(slot)));
        }
    }
    w.publish(&[event(w, row, method, missed, false, now, changes)?], now)
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use brrd_core::catalogue::{Attachment, Match, VerifiedCatalogue};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Usb {
    pub bus: u16,
    pub number: u16,
    pub vendor: u16,
    pub product: u16,
    pub driver: Option<String>,
    pub product_name: Option<String>,
}
impl Usb {
    pub fn descriptor(&self) -> String {
        format!(
            "USB {:03}/{:03} {:04x}:{:04x}",
            self.bus, self.number, self.vendor, self.product
        )
    }
    pub(super) fn match_model(&self, catalogue: &VerifiedCatalogue, in_use: Option<&str>) -> Match {
        catalogue.match_attachment(
            &Attachment {
                bus: Some(Bus::Usb),
                vendor_id: Some(&format!("{:04x}", self.vendor)),
                product_id: Some(&format!("{:04x}", self.product)),
                driver: self.driver.as_deref(),
                descriptor: self.product_name.as_deref(),
            },
            in_use,
        )
    }

    fn rows(
        &self,
        catalogue: Catalogue<'_>,
        evidence: Evidence,
        attachment: u64,
    ) -> (Device, Option<ModelEvidence>) {
        let model = catalogue.ok().map(|cat| {
            let matched = self.match_model(cat, None);
            ModelEvidence {
                evidence: evidence.clone(),
                attachment,
                catalogue_digest: cat.digest().to_owned(),
                candidate_keys: matched.candidate_keys,
                match_inputs: matched.match_inputs,
                eligibility: matched.eligibility,
                profile_revision: matched.profile_revision,
                preference_rank: None,
            }
        });
        let candidates = model
            .as_ref()
            .map(|m| m.candidate_keys.clone())
            .unwrap_or_default();
        let gps = !candidates.is_empty();
        let device = Device {
            evidence,
            attachment,
            bus: Bus::Usb,
            kind: if gps {
                DeviceKind::Receiver
            } else {
                DeviceKind::Peripheral
            },
            details: BTreeMap::from([("descriptor".into(), self.descriptor())]),
            candidate_keys: candidates,
            slot: gps.then_some(Slot::Gps),
            eligibility: model
                .as_ref()
                .map_or(Eligibility::Unassigned, |m| m.eligibility),
            owner: Owner::Unknown,
        };
        (device, model)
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
pub(super) struct Inventory<'a> {
    pub(super) catalogue: Catalogue<'a>,
    subscribed: bool,
}
#[cfg(test)]
impl Default for Inventory<'_> {
    fn default() -> Self {
        Self::new(Err("catalogue unavailable"))
    }
}
impl<'a> Inventory<'a> {
    pub(super) fn new(catalogue: Catalogue<'a>) -> Self {
        Self {
            subscribed: false,
            catalogue,
        }
    }

    fn host_coverage(&self, w: &Writer, good: bool, now: Stamp) -> Result<Observation> {
        let mut event = coverage(w, Source::Host, good, Method::Reconcile, now)?;
        if let Err(reason) = self.catalogue {
            event.reason.push_str("; catalogue refused: ");
            event.reason.push_str(reason);
        }
        Ok(event)
    }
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
                w.publish(&[self.host_coverage(w, false, now)?], now)?;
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
                insert(
                    self.catalogue,
                    w,
                    &event.usb,
                    Method::Reconcile,
                    prior_pass,
                    now,
                )?;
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
                insert(self.catalogue, w, &event.usb, Method::Event, false, now)?;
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
                    let (mut device, model) =
                        usb.rows(self.catalogue, old.evidence, old.attachment);
                    // Inventory confirms presence. Only the mapping pass changes the holder.
                    device.owner = old.owner;
                    rollup.push(put(Row::Device(device)));
                    rollup.extend(model.map(|m| put(Row::Model(m))));
                } else {
                    remove(w, &old, Method::Reconcile, true, now)?;
                }
            }
            for (key, usb) in &rows {
                if !confirmed.contains(key) {
                    insert(self.catalogue, w, usb, Method::Reconcile, prior_pass, now)?;
                }
            }
            let mut out = vec![self.host_coverage(w, true, now)?];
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
fn insert(
    catalogue: Catalogue<'_>,
    w: &mut Writer,
    usb: &Usb,
    method: Method,
    missed: bool,
    now: Stamp,
) -> Result<()> {
    let attachment = w
        .head()
        .head_seq
        .checked_add(1)
        .ok_or("attachment exhausted")?;
    let (row, model) = usb.rows(catalogue, w.observation_evidence(), attachment);
    let mut changes = vec![put(Row::Device(row.clone()))];
    changes.extend(model.map(|m| put(Row::Model(m))));
    w.publish(&[event(w, &row, method, missed, true, now, changes)?], now)
}
fn remove(w: &mut Writer, row: &Device, method: Method, missed: bool, now: Stamp) -> Result<()> {
    let mut changes = vec![Mutation::Delete {
        table: "devices",
        key: vec![json!(row.evidence.boot_id), json!(row.attachment)],
    }];
    changes.extend(
        stored::<ModelEvidence>(w, "model_evidence")?
            .into_iter()
            .filter(|m| {
                m.evidence.boot_id == row.evidence.boot_id && m.attachment == row.attachment
            })
            .map(catalogue::forget),
    );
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

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::{Status, Strength, UsbRule, VerifiedCatalogue};
use crate::store::{Bus, Eligibility};
use std::collections::BTreeMap;

/// Passive fields of one attachment. Omit values the observer did not witness.
#[derive(Default)]
pub struct Attachment<'a> {
    pub bus: Option<Bus>,
    pub vendor_id: Option<&'a str>,
    pub product_id: Option<&'a str>,
    pub driver: Option<&'a str>,
    pub descriptor: Option<&'a str>,
}

#[derive(Debug)]
pub struct Match {
    pub candidate_keys: Vec<String>,
    pub eligibility: Eligibility,
    pub match_inputs: BTreeMap<String, String>,
    pub profile_revision: Option<String>,
    /// Separately witnessed existing use of a withdrawn model, never a selection.
    pub retained_model: Option<String>,
    pub warning: Option<String>,
}

impl UsbRule {
    fn matches(&self, observed: &Attachment<'_>, used: &mut BTreeMap<String, String>) -> bool {
        if observed.vendor_id != Some(self.vendor_id.as_str())
            || observed.product_id != Some(self.product_id.as_str())
        {
            return false;
        }
        for (field, expected, actual) in [
            ("driver", &self.driver, observed.driver),
            ("descriptor", &self.descriptor, observed.descriptor),
        ] {
            if let Some(expected) = expected {
                if let Some(actual) = actual {
                    used.insert(field.into(), actual.into());
                }
                if actual != Some(expected.as_str()) {
                    return false;
                }
            }
        }
        true
    }
}

impl VerifiedCatalogue {
    /// The caller may supply a model already witnessed in use on this very
    /// attachment. It cannot strengthen recognition or qualify a new use.
    pub fn match_attachment(&self, observed: &Attachment<'_>, in_use: Option<&str>) -> Match {
        let mut used = BTreeMap::new();
        if let Some(bus) = observed.bus {
            let name = match bus {
                Bus::Usb => "usb",
                Bus::Pci => "pci",
                Bus::Other => "other",
            };
            used.insert("bus".into(), name.into());
        }
        let mut candidates = Vec::new();
        if observed.bus == Some(Bus::Usb) {
            for (field, value) in [
                ("vendor_id", observed.vendor_id),
                ("product_id", observed.product_id),
            ] {
                if let Some(value) = value {
                    used.insert(field.into(), value.into());
                }
            }
            for model in &self.models {
                if model.positive_usb.matches(observed, &mut used)
                    && !model.negative_usb.matches(observed, &mut used)
                {
                    candidates.push(model);
                }
            }
        }
        let (eligibility, revision) = match candidates.as_slice() {
            [] => (Eligibility::Unassigned, None),
            rows if rows.iter().all(|m| m.status == Status::Withdrawn) => {
                (Eligibility::Refused, None)
            }
            [model] if model.strength == Strength::Identified => {
                (Eligibility::Eligible, Some(model.profile_revision.clone()))
            }
            _ => (Eligibility::Pending, None),
        };
        let retained = self
            .models
            .iter()
            .find(|m| m.status == Status::Withdrawn && Some(m.key.as_str()) == in_use);
        Match {
            candidate_keys: candidates.iter().map(|m| m.key.clone()).collect(),
            eligibility,
            match_inputs: used,
            profile_revision: revision,
            retained_model: retained.map(|m| m.key.clone()),
            warning: retained.map(|m| format!("{} is withdrawn; existing use continues", m.key)),
        }
    }
}

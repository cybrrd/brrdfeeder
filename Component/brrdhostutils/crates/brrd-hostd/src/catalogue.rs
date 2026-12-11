// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use brrd_core::catalogue::VerifiedCatalogue;

pub(crate) type Catalogue<'a> = std::result::Result<&'a VerifiedCatalogue, &'a str>;

pub(super) fn forget(row: ModelEvidence) -> Mutation {
    Mutation::Delete {
        table: "model_evidence",
        key: vec![
            json!(row.evidence.boot_id),
            json!(row.attachment),
            json!(row.catalogue_digest),
        ],
    }
}

pub(crate) fn activate(w: &mut Writer, catalogue: Catalogue<'_>, now: Stamp) -> Result<()> {
    let digest = catalogue.ok().map(VerifiedCatalogue::digest);
    let mut changes: Vec<_> = stored::<ModelEvidence>(w, "model_evidence")?
        .into_iter()
        .filter(|row| Some(row.catalogue_digest.as_str()) != digest)
        .map(forget)
        .collect();
    let previous = w.last_catalogue_digest();
    if digest.is_none() || digest != previous {
        // Drop classifications from the old trust decision even when inventory
        // is unavailable. The retained USB observation keeps its original stamp.
        changes.extend(
            stored::<Device>(w, "devices")?
                .into_iter()
                .filter(|d| !d.candidate_keys.is_empty())
                .map(|d| Mutation::ClearDeviceMatch {
                    boot_id: d.evidence.boot_id,
                    attachment: d.attachment,
                }),
        );
    }
    let event = match catalogue {
        Ok(verified) => {
            if changes.is_empty() && previous == digest {
                return Ok(());
            }
            record(
                EventKind::CatalogueActivated,
                Source::Host,
                Method::Reconcile,
                now,
                "Verified catalogue activated",
                json!({"catalogue_digest": verified.digest()}),
                changes,
            )?
        }
        Err(reason) => record(
            EventKind::SourceInvalidated,
            Source::Host,
            Method::Reconcile,
            now,
            &format!("Catalogue refused: {reason}"),
            json!({"covered_source":"host"}),
            changes,
        )?,
    };
    w.publish(&[event], now)
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
pub(super) fn read_all(tx: &rusqlite::Transaction<'_>) -> Result<Snapshot, StoreError> {
    Ok(Snapshot {
        model_evidence: read_table(tx, &TABLES[0])?,
        devices: read_table(tx, &TABLES[1])?,
        preferences: read_table(tx, &TABLES[2])?,
        slots: read_table(tx, &TABLES[3])?,
        receiver_status: read_table(tx, &TABLES[4])?,
        containers: read_table(tx, &TABLES[5])?,
        coverage: read_table(tx, &TABLES[6])?,
        history_window: read_table(tx, &TABLES[7])?,
        migration: read_table(tx, &TABLES[8])?,
        events: read_table(tx, &TABLES[9])?,
        replay_base: read_table(tx, &TABLES[10])?,
    })
}

// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use std::process::Command;

#[test]
#[ignore = "requires bubblewrap and unprivileged Linux namespaces"]
fn held_snapshot_recovers_or_records_an_interrupted_restart() {
    let status = Command::new("python3")
        .arg("-B")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/wal_retry.py"))
        .arg(env!("CARGO_BIN_EXE_brrd-hostd"))
        .arg((brrd_core::store::HISTORY_BYTES / 2).to_string())
        .status()
        .unwrap();
    assert!(status.success(), "daemon recovery fixture failed");
}

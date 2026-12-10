// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use std::path::PathBuf;

#[derive(Debug)]
struct PinnedWal;
impl std::fmt::Display for PinnedWal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("reader pins the WAL at its disk budget")
    }
}
impl std::error::Error for PinnedWal {}

/// Other I/O refusals, including unrelated WouldBlock errors, remain fatal.
pub fn wal_budget_blocked(error: &(dyn std::error::Error + 'static)) -> bool {
    error
        .downcast_ref::<std::io::Error>()
        .and_then(std::io::Error::get_ref)
        .is_some_and(|cause| cause.is::<PinnedWal>())
}

/// Reserve the SQLite WAL index, a bounded main file and space for a complete
/// transaction even if a reader pins the current WAL end mark. With page spill
/// disabled SQLite writes each dirty page at most once at commit.
pub(crate) struct DiskBudget {
    wal: PathBuf,
    checkpoint_at: u64,
    pub image_budget: u64,
}
impl DiskBudget {
    pub fn configure(db: &Connection, path: &Path) -> Result<Self> {
        const WAL_INDEX_BYTES: u64 = 32 * 1024;
        const WAL_HEADER_BYTES: u64 = 32;
        const FRAME_HEADER_BYTES: u64 = 24;
        let page_size: u64 = db
            .pragma_query_value(None, "page_size", |r| r.get::<_, u32>(0))?
            .into();
        let checkpoint_at = (HISTORY_BYTES - WAL_INDEX_BYTES - WAL_HEADER_BYTES) / 3;
        let pages = u32::try_from(checkpoint_at / (page_size + FRAME_HEADER_BYTES))?;
        let actual: u32 =
            db.query_row(&format!("PRAGMA max_page_count={pages}"), [], |r| r.get(0))?;
        if actual > pages {
            return Err("existing store exceeds trial disk budget".into());
        }
        db.execute_batch("PRAGMA cache_spill=OFF")?;
        db.busy_timeout(std::time::Duration::ZERO)?;
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        Ok(Self {
            wal: wal.into(),
            checkpoint_at,
            image_budget: u64::from(pages) * page_size / 2,
        })
    }
    pub fn before_commit(&self, db: &Connection) -> Result<()> {
        let len = match self.wal.metadata() {
            Ok(m) => m.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => 0,
            Err(e) => return Err(e.into()),
        };
        if len >= self.checkpoint_at {
            let busy: i64 = db.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |r| r.get(0))?;
            if busy != 0 {
                return Err(std::io::Error::new(std::io::ErrorKind::WouldBlock, PinnedWal).into());
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_budget_refusal_is_retryable() {
        use std::io::{Error, ErrorKind};
        assert!(wal_budget_blocked(&Error::new(
            ErrorKind::WouldBlock,
            PinnedWal
        )));
        assert!(!wal_budget_blocked(&Error::new(
            ErrorKind::WouldBlock,
            "other caller"
        )));
        assert!(!wal_budget_blocked(&Error::from(
            ErrorKind::PermissionDenied
        )));
    }
}

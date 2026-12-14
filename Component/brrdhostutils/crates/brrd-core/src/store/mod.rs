// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Schema v1 of the local observation store.
#![forbid(unsafe_code)]
mod freshness;
mod json;
pub mod layout;
mod model;
mod read;
mod validate;
pub use freshness::*;
use layout::{Layout, TABLES};
pub use model::*;
use rusqlite::{Connection, OpenFlags, Transaction, types::ValueRef};
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::{fmt, path::Path};
pub use validate::{model_key, validate_image};

// Stable reason labels for the v1 slot projection and both readers.
pub const PENDING_BRIDGE: &str = "qualification pending, shared USB bridge";
pub const MAPPING_UNKNOWN: &str = "legacy mapping evidence incomplete";
pub const SAMPLE_CLOCK_GAP: &str = "sample age unverified across clock discontinuity";
pub const SCHEMA_VERSION: i64 = 1;
pub const RECONCILE_MS: u64 = 45_000;
/// Maximum discrepancy between wall time and elapsed boot time.
pub const UTC_STEP_MS: u64 = 1_000;
pub const LEASE_MS: u64 = 60_000;
pub const HISTORY_BYTES: u64 = 4 * 1024 * 1024;
pub const HISTORY_AGE_S: u64 = 30 * 24 * 3600;
pub const BATCH_RECORDS: usize = 32;
pub const WAL_RETRY_MS: u64 = 1_000;
pub const BATCH_MS: u64 = 250;
pub const REPORT_INTERVALS: u64 = 3;

#[derive(Debug)]
pub enum StoreError {
    Absent,
    MissingWalSidecars,
    NotRegular,
    Incompatible(String),
    Io(std::io::Error),
    Sql(rusqlite::Error),
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingWalSidecars => write!(f, "WAL sidecars unavailable"),
            Self::NotRegular => write!(f, "the store path is not a regular file"),
            Self::Absent => write!(f, "Store absent"),
            Self::Incompatible(reason) => write!(f, "Incompatible schema: {reason}"),
            Self::Io(e) => e.fmt(f),
            Self::Sql(e) => e.fmt(f),
        }
    }
}
impl std::error::Error for StoreError {}
impl From<rusqlite::Error> for StoreError {
    fn from(e: rusqlite::Error) -> Self {
        Self::Sql(e)
    }
}
fn invalid(e: impl fmt::Display) -> StoreError {
    StoreError::Incompatible(e.to_string())
}

pub struct Reader(Connection);
impl Reader {
    pub fn open(path: &Path) -> Result<Self, StoreError> {
        use rustix::fs::{Mode, OFlags, open};
        use std::io::Read;
        use std::os::fd::AsRawFd;

        // O_PATH follows links and pins the inode without opening a device or
        // waiting for a FIFO peer. Read the header from precisely that inode.
        let pinned = open(path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty()).map_err(|e| {
            if e == rustix::io::Errno::NOENT {
                StoreError::Absent
            } else {
                StoreError::Io(e.into())
            }
        })?;
        let pinned = std::fs::File::from(pinned);
        let kind = pinned.metadata().map_err(StoreError::Io)?.file_type();
        if kind.is_dir() {
            return Err(StoreError::Io(std::io::ErrorKind::IsADirectory.into()));
        }
        if !kind.is_file() {
            return Err(StoreError::NotRegular);
        }
        let fd_path = format!("/proc/self/fd/{}", pinned.as_raw_fd());
        let mut file = std::fs::File::open(&fd_path).map_err(StoreError::Io)?;
        // SQLite permits even a read-only connection to create missing WAL
        // sidecars in a writable directory. A v1 writer persists both files.
        let mut header = [0u8; 20];
        match file.read_exact(&mut header) {
            Ok(()) if &header[..16] == b"SQLite format 3\0" && header[18..] == [2, 2] => {
                let target = std::fs::read_link(&fd_path).map_err(StoreError::Io)?;
                for suffix in ["-wal", "-shm"] {
                    let mut sidecar = target.as_os_str().to_owned();
                    sidecar.push(suffix);
                    if !Path::new(&sidecar).try_exists().map_err(StoreError::Io)? {
                        return Err(StoreError::MissingWalSidecars);
                    }
                }
            }
            Err(e) if e.kind() != std::io::ErrorKind::UnexpectedEof => {
                return Err(StoreError::Io(e));
            }
            _ => (),
        }
        let db = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
        )?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
        Ok(Self(db))
    }
    pub fn snapshot(&mut self) -> Result<Snapshot, StoreError> {
        let tx = self.0.transaction()?;
        let version: i64 = tx.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version != SCHEMA_VERSION {
            return Err(invalid(format!("version {version}")));
        }
        let result = read::read_all(&tx)?;
        if result.history_window.len() != 1 || result.replay_base.len() != 1 {
            return Err(invalid("expected a single envelope and checkpoint"));
        }
        if result.events.iter().any(|e| e.payload_version != 1)
            || result.replay_base.iter().any(|b| b.payload_version != 1)
        {
            return Err(invalid("unknown payload version"));
        }
        validate::validate_history(&result)?;
        tx.commit()?;
        Ok(result)
    }
}

fn read_table<T: DeserializeOwned>(
    tx: &Transaction<'_>,
    table: &Layout,
) -> Result<Vec<T>, StoreError> {
    let names = table
        .columns
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(",");
    let sql = format!(
        "SELECT {names} FROM {} ORDER BY {}",
        table.name,
        table.key.join(",")
    );
    let mut stmt = tx.prepare(&sql).map_err(|e| match e {
        rusqlite::Error::SqlInputError { .. } => invalid(e),
        _ => StoreError::Sql(e),
    })?;
    let mut rows = stmt.query([])?;
    let mut result = Vec::new();
    while let Some(row) = rows.next()? {
        let mut fields = serde_json::Map::new();
        for (i, col) in table.columns.iter().enumerate() {
            let value = match (row.get_ref(i)?, col.storage) {
                (ValueRef::Null, _) if col.nullable => Value::Null,
                (ValueRef::Integer(n), "INTEGER") => n.into(),
                (ValueRef::Real(n), "REAL") => serde_json::Number::from_f64(n)
                    .map(Value::Number)
                    .ok_or_else(|| invalid(col.name))?,
                (ValueRef::Text(bytes), "TEXT") if col.json => json::parse(bytes)?,
                (ValueRef::Text(bytes), "TEXT") => {
                    std::str::from_utf8(bytes).map_err(invalid)?.into()
                }
                _ => return Err(invalid(format!("{}.{}", table.name, col.name))),
            };
            fields.insert(col.name.into(), value);
        }
        if table.state {
            validate_image(table.name, &fields.clone().into_iter().collect())?;
        }
        result.push(serde_json::from_value(Value::Object(fields)).map_err(invalid)?);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reader_cannot_create_or_write() -> Result<(), Box<dyn std::error::Error>> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("state");
        assert!(matches!(Reader::open(&path), Err(StoreError::Absent)));
        assert!(!path.exists());
        Connection::open(&path)?.execute_batch("CREATE TABLE marker(value INTEGER)")?;
        let r = Reader::open(&path)?;
        r.0.execute_batch("PRAGMA query_only=OFF")?;
        assert!(
            matches!(r.0.execute("INSERT INTO marker VALUES(1)",[]),Err(rusqlite::Error::SqliteFailure(e,_)) if e.code==rusqlite::ErrorCode::ReadOnly),
            "reader can write"
        );
        Ok(())
    }
}

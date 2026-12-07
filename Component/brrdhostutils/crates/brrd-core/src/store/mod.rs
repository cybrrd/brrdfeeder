// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Schema v1 of the local observation store.
#![forbid(unsafe_code)]
mod freshness;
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
pub use validate::validate_image;

pub const SCHEMA_VERSION: i64 = 1;
pub const RECONCILE_MS: u64 = 45_000;
pub const LEASE_MS: u64 = 60_000;
pub const HISTORY_BYTES: u64 = 4 * 1024 * 1024;
pub const HISTORY_AGE_S: u64 = 30 * 24 * 3600;
pub const BATCH_RECORDS: usize = 32;
pub const BATCH_MS: u64 = 250;
pub const REPORT_INTERVALS: u64 = 3;

#[derive(Debug)]
pub enum StoreError {
    Absent,
    Incompatible(String),
    Io(std::io::Error),
    Sql(rusqlite::Error),
}
impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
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
        match path.try_exists() {
            Ok(false) => return Err(StoreError::Absent),
            Err(e) => return Err(StoreError::Io(e)),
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
                (ValueRef::Text(bytes), "TEXT") if col.json => {
                    serde_json::from_slice(bytes).map_err(invalid)?
                }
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

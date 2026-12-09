// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
use super::*;
use brrd_core::store::layout::{Layout, TABLES};
use rusqlite::{params_from_iter, types::Value as SqlValue};
use std::cmp::Ordering;

pub(crate) fn table(name: &str) -> Result<&'static Layout> {
    TABLES
        .iter()
        .find(|t| t.name == name)
        .ok_or_else(|| format!("unknown table {name}").into())
}
pub(crate) fn schema(tx: &Connection) -> Result<()> {
    for t in TABLES {
        let mut cols = t
            .columns
            .iter()
            .map(|c| {
                format!(
                    "{} {}{}",
                    c.name,
                    c.storage,
                    if c.nullable { "" } else { " NOT NULL" }
                )
            })
            .collect::<Vec<_>>();
        cols.push(format!("PRIMARY KEY ({})", t.key.join(",")));
        if t.name == "events" {
            cols.push("UNIQUE (stream_gen,boot_id,boot_count)".into());
        }
        tx.execute_batch(&format!(
            "CREATE TABLE {} ({}) STRICT",
            t.name,
            cols.join(",")
        ))?;
    }
    tx.pragma_update(None, "user_version", SCHEMA_VERSION)?;
    Ok(())
}
pub(crate) fn image<T: Serialize>(row: &T) -> Result<Image> {
    Ok(serde_json::from_value(serde_json::to_value(row)?)?)
}
fn sql(v: &Value, json: bool) -> Result<SqlValue> {
    Ok(match v {
        Value::Null => SqlValue::Null,
        _ if json => SqlValue::Text(v.to_string()),
        Value::String(s) => SqlValue::Text(s.clone()),
        Value::Number(n) if n.is_i64() => SqlValue::Integer(n.as_i64().ok_or("invalid integer")?),
        Value::Number(n) if n.is_f64() => SqlValue::Real(n.as_f64().ok_or("invalid real")?),
        _ => return Err("invalid SQL scalar".into()),
    })
}
pub(crate) fn save(db: &Connection, name: &str, row: &Image) -> Result<()> {
    let t = table(name)?;
    let values = t
        .columns
        .iter()
        .map(|c| sql(row.get(c.name).ok_or("missing image column")?, c.json))
        .collect::<Result<Vec<_>>>()?;
    let cols = t
        .columns
        .iter()
        .map(|c| c.name)
        .collect::<Vec<_>>()
        .join(",");
    let args = vec!["?"; values.len()].join(",");
    db.execute(
        &format!("INSERT OR REPLACE INTO {name} ({cols}) VALUES ({args})"),
        params_from_iter(values),
    )?;
    Ok(())
}
pub(crate) fn remove(db: &Connection, name: &str, key: &[Value]) -> Result<()> {
    let pred = table(name)?
        .key
        .iter()
        .map(|s| format!("{s}=?"))
        .collect::<Vec<_>>()
        .join(" AND ");
    let values = key
        .iter()
        .map(|v| sql(v, false))
        .collect::<Result<Vec<_>>>()?;
    db.execute(
        &format!("DELETE FROM {name} WHERE {pred}"),
        params_from_iter(values),
    )?;
    Ok(())
}
pub(crate) fn key(name: &str, row: &Image) -> Result<Vec<Value>> {
    table(name)?
        .key
        .iter()
        .map(|k| row.get(*k).cloned().ok_or_else(|| "missing key".into()))
        .collect()
}
pub(crate) fn empty_images() -> BaseImages {
    TABLES
        .iter()
        .filter(|t| t.state)
        .map(|t| (t.name.into(), vec![]))
        .collect()
}
fn compare(a: &Value, b: &Value) -> Result<Ordering> {
    match (a, b) {
        (Value::String(a), Value::String(b)) => Ok(a.cmp(b)),
        (Value::Number(a), Value::Number(b)) => Ok(a
            .as_i64()
            .ok_or("invalid key")?
            .cmp(&b.as_i64().ok_or("invalid key")?)),
        _ => Err("incompatible key".into()),
    }
}
/// Keep the checkpoint arrays in SQL primary-key order, including integer keys.
pub(crate) fn replace(
    rows: &mut BaseImages,
    name: &str,
    k: &[Value],
    after: Option<Image>,
) -> Result<Change> {
    let t = table(name)?;
    if k.len() != t.key.len()
        || after
            .as_ref()
            .is_some_and(|row| key(name, row).ok().as_deref() != Some(k))
    {
        return Err("key differs from row image".into());
    }
    let list = rows.get_mut(name).ok_or("missing state table")?;
    let mut pos = 0;
    let mut before = None;
    while pos < list.len() {
        let old = key(name, &list[pos])?;
        let mut ord = Ordering::Equal;
        for (a, b) in old.iter().zip(k) {
            ord = compare(a, b)?;
            if !ord.is_eq() {
                break;
            }
        }
        if ord.is_ge() {
            if ord.is_eq() {
                before = Some(list.remove(pos));
            }
            break;
        }
        pos += 1;
    }
    if let Some(row) = &after {
        list.insert(pos, row.clone())
    } else if before.is_none() {
        return Err("delete of absent row".into());
    }
    Ok(Change {
        table: name.into(),
        key: k.to_vec(),
        before,
        after,
    })
}
pub(crate) fn apply(rows: &mut BaseImages, event: &Event) -> Result<()> {
    for ch in &event.payload.changes {
        let actual = replace(rows, &ch.table, &ch.key, ch.after.clone())?;
        if actual.before != ch.before {
            return Err("checkpoint before-image mismatch".into());
        }
    }
    Ok(())
}

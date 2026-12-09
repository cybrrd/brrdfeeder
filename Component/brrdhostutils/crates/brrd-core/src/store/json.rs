// SPDX-License-Identifier: AGPL-3.0-or-later
// SPDX-FileCopyrightText: 2026 Macawi LLC
//! Read JSON columns without silently overwriting duplicate map keys.
use serde::{
    Deserialize, Deserializer,
    de::{Error, MapAccess, SeqAccess, Visitor},
};
use serde_json::{Map, Number, Value};
use std::fmt;

struct Cell(Value);
struct CellVisitor;
impl<'de> Deserialize<'de> for Cell {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(CellVisitor)
    }
}
impl<'de> Visitor<'de> for CellVisitor {
    type Value = Cell;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("schema v1 JSON")
    }
    fn visit_bool<E: Error>(self, v: bool) -> Result<Cell, E> {
        Ok(Cell(v.into()))
    }
    fn visit_i64<E: Error>(self, v: i64) -> Result<Cell, E> {
        Ok(Cell(v.into()))
    }
    fn visit_u64<E: Error>(self, v: u64) -> Result<Cell, E> {
        Ok(Cell(i64::try_from(v).map_err(E::custom)?.into()))
    }
    fn visit_f64<E: Error>(self, v: f64) -> Result<Cell, E> {
        Ok(Cell(Value::Number(
            Number::from_f64(v).ok_or_else(|| E::custom("non-finite real"))?,
        )))
    }
    fn visit_str<E: Error>(self, v: &str) -> Result<Cell, E> {
        Ok(Cell(v.into()))
    }
    fn visit_unit<E: Error>(self) -> Result<Cell, E> {
        Ok(Cell(Value::Null))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Cell, A::Error> {
        let mut arr = Vec::new();
        while let Some(Cell(value)) = seq.next_element()? {
            arr.push(value)
        }
        Ok(Cell(Value::Array(arr)))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Cell, A::Error> {
        let mut obj = Map::new();
        while let Some((key, Cell(value))) = map.next_entry()? {
            if obj.insert(key, value).is_some() {
                return Err(A::Error::custom("duplicate JSON key"));
            }
        }
        Ok(Cell(Value::Object(obj)))
    }
}
pub(super) fn parse(bytes: &[u8]) -> Result<Value, super::StoreError> {
    let Cell(value) = serde_json::from_slice(bytes).map_err(super::invalid)?;
    if value.is_null() {
        return Err(super::invalid("use SQL NULL for an absent JSON column"));
    }
    Ok(value)
}

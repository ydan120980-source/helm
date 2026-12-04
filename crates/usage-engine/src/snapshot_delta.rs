use crate::local_snapshot::select_snapshot;
use crate::snapshot_codec::pack;
use crate::time::is_iso_date;
use serde_json::{json, Value};
use std::collections::HashMap;

// G9: JS plans deltas by row object identity (WeakMap). Rust Values carry no
// identity, so structural equality stands in until the projection layer reuses
// Rc rows; referenced rows are value-equal either way, restoration stays exact.
pub fn snapshot_delta(previous: Option<&Value>, next: &Value, base_revision: i64, catalog: Option<&Value>) -> Result<Option<Value>, String> {
    let Some(previous) = previous else { return Ok(None) };
    if base_revision.abs() > 9_007_199_254_740_991 {
        return Ok(None);
    }
    let next_daily = next.get("daily").and_then(|v| v.as_array()).ok_or("INVALID_USAGE_SNAPSHOT")?;
    let empty: Vec<Value> = Vec::new();
    let next_hourly = next.get("hourly").and_then(|v| v.as_array()).unwrap_or(&empty);
    if next_daily.len() > 100_000 || next_hourly.len() > 50_000 {
        return Err("INVALID_USAGE_SNAPSHOT".to_string());
    }
    fn row_key(row: &Value) -> (Option<&str>, Option<i64>, Option<&str>, Option<&str>) {
        (
            row.get("date").and_then(Value::as_str),
            row.get("hour").and_then(Value::as_i64),
            row.get("agent").and_then(Value::as_str),
            row.get("model").and_then(Value::as_str),
        )
    }
    let plan = |before: &[Value], after: &[Value]| -> Option<(Vec<Value>, Vec<i64>)> {
        let mut index_by_key: HashMap<(Option<&str>, Option<i64>, Option<&str>, Option<&str>), Vec<usize>> =
            HashMap::with_capacity(before.len());
        for (index, row) in before.iter().enumerate() {
            index_by_key.entry(row_key(row)).or_default().push(index);
        }
        let mut changed = 0;
        let mut rows: Vec<Value> = Vec::new();
        let mut order: Vec<i64> = Vec::new();
        for row in after {
            let found = index_by_key
                .get(&row_key(row))
                .and_then(|candidates| candidates.iter().copied().find(|&index| &before[index] == row));
            if let Some(index) = found {
                order.push(index as i64);
            } else {
                changed += 1;
                if changed > 4096 {
                    return None;
                }
                rows.push(row.clone());
                order.push(-(rows.len() as i64));
            }
        }
        Some((rows, order))
    };
    let empty_slice: &[Value] = &[];
    let prev_daily = previous.get("daily").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(empty_slice);
    let prev_hourly = previous.get("hourly").and_then(Value::as_array).map(Vec::as_slice).unwrap_or(empty_slice);
    let Some((daily_rows, daily_order)) = plan(prev_daily, next_daily) else { return Ok(None) };
    let Some((hourly_rows, hourly_order)) = plan(prev_hourly, next_hourly) else { return Ok(None) };
    let mut changed_snapshot = serde_json::Map::new();
    if let Some(obj) = next.as_object() {
        for (k, v) in obj {
            if k != "daily" && k != "hourly" {
                changed_snapshot.insert(k.clone(), v.clone());
            }
        }
    }
    changed_snapshot.insert("daily".into(), json!(daily_rows));
    changed_snapshot.insert("hourly".into(), json!(hourly_rows));
    let mut selected = select_snapshot(&Value::Object(changed_snapshot), catalog)?;
    let mut start: Option<String> = None;
    for row in next_daily {
        let date = row.get("date").and_then(|v| v.as_str()).unwrap_or("");
        if !is_iso_date(date) {
            return Err("INVALID_USAGE_ROW".to_string());
        }
        if start.as_deref().map(|s| date < s).unwrap_or(true) {
            start = Some(date.to_string());
        }
    }
    selected.as_object_mut().unwrap().insert("coverageStart".into(), json!(start));
    let mut out = pack(&selected).as_object().cloned().unwrap_or_default();
    out.insert("codec".into(), json!("LocalUsageDeltaV1"));
    out.insert("baseRevision".into(), json!(base_revision));
    out.insert("dailyOrder".into(), json!(daily_order));
    out.insert("hourlyOrder".into(), json!(hourly_order));
    Ok(Some(Value::Object(out)))
}
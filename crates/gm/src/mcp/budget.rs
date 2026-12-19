//! Answers sized for an agent's context: a summary with counts first, then one page of the long
//! list, saying what was left out and how to get the rest (`offset`, `limit`, `detail: true`).

use serde_json::{Value, json};

/// About how much of one answer a list may fill by default, in bytes of JSON.
pub(super) const BUDGET: usize = 8_000;

/// `offset` and `limit` from the arguments; `limit` defaults to `default` and is at most 500.
pub(super) fn paging(args: &Value, default: usize) -> (usize, usize) {
    let n = |k: &str| args.get(k).and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())));
    (n("offset").unwrap_or(0) as usize, n("limit").map(|l| l as usize).unwrap_or(default).clamp(1, 500))
}

/// Whether the caller asked for everything (`detail: true`).
pub(super) fn detail(args: &Value) -> bool {
    args.get("detail").is_some_and(|v| v.as_bool() == Some(true) || v.as_str() == Some("true"))
}

/// One page of `items` from `offset`: at most `limit` items, and no more than `budget` bytes of
/// JSON unless `limit` was given (at least one item either way). The second value says what the
/// page holds and, when there is more, the `offset` that continues it.
pub(super) fn page(
    items: Vec<Value>,
    args: &Value,
    default_limit: usize,
    budget: usize,
    what: &str,
) -> (Vec<Value>, Value) {
    let (offset, limit) = paging(args, default_limit);
    let asked = args.get("limit").is_some() || detail(args);
    let total = items.len();
    let mut out = Vec::new();
    let mut size = 0;
    for it in items.into_iter().skip(offset).take(if detail(args) { usize::MAX } else { limit }) {
        let n = it.to_string().len();
        if !asked && !out.is_empty() && size + n > budget {
            break;
        }
        size += n;
        out.push(it);
    }
    let shown = out.len();
    let mut meta = json!({ "total": total, "offset": offset, "shown": shown });
    if offset + shown < total {
        meta["next_offset"] = json!(offset + shown);
        meta["note"] = json!(format!(
            "{shown} of {total} {what} shown (from {offset}); pass offset={} for the next ones, or a larger limit",
            offset + shown
        ));
    }
    (out, meta)
}

/// A list cut to its first `n` entries, with how many were left out.
pub(super) fn first(v: &Value, n: usize) -> Value {
    match v.as_array() {
        Some(a) if a.len() > n => {
            let mut out: Vec<Value> = a.iter().take(n).cloned().collect();
            out.push(json!(format!("… {} more", a.len() - n)));
            json!(out)
        }
        _ => v.clone(),
    }
}

/// Counts of a field's values over a list: `{"merge": 38, "duplicate": 21}`.
pub(super) fn counts(items: &[Value], field: &str) -> Value {
    let mut m: std::collections::BTreeMap<String, usize> = Default::default();
    for it in items {
        let k = match &it[field] {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            other => other.to_string(),
        };
        *m.entry(k).or_default() += 1;
    }
    json!(m)
}

/// min / average / max / last of a series (a node's CPU or memory history).
pub(super) fn series(v: &Value) -> Value {
    let xs: Vec<f64> = v.as_array().into_iter().flatten().filter_map(|x| x.as_f64()).collect();
    if xs.is_empty() {
        return Value::Null;
    }
    let r = |x: f64| (x * 10.0).round() / 10.0;
    let avg = xs.iter().sum::<f64>() / xs.len() as f64;
    json!({
        "points": xs.len(),
        "min": r(xs.iter().copied().fold(f64::INFINITY, f64::min)),
        "avg": r(avg),
        "max": r(xs.iter().copied().fold(f64::NEG_INFINITY, f64::max)),
        "last": r(*xs.last().unwrap_or(&0.0)),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_within_the_budget() {
        let items: Vec<Value> = (0..100).map(|i| json!({ "n": i, "text": "x".repeat(200) })).collect();
        let (p, meta) = page(items.clone(), &json!({}), 50, 2_000, "rules");
        assert!(p.len() < 50 && !p.is_empty());
        assert_eq!(meta["next_offset"], json!(p.len()));
        assert!(meta["note"].as_str().unwrap().contains("of 100 rules"));
        // An explicit limit is honoured past the budget; offset continues.
        let (p, meta) = page(items.clone(), &json!({ "offset": 90, "limit": 20 }), 50, 2_000, "rules");
        assert_eq!((p.len(), p[0]["n"].clone()), (10, json!(90)));
        assert!(meta.get("next_offset").is_none());
        let (p, _) = page(items, &json!({ "detail": true }), 5, 10, "rules");
        assert_eq!(p.len(), 100);
        assert_eq!(series(&json!([1.0, 3.0, 2.0]))["avg"], json!(2.0));
        assert_eq!(first(&json!([1, 2, 3]), 2), json!([1, 2, "… 1 more"]));
    }
}

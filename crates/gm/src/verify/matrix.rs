//! A job's matrix, cut to the combinations worth running on this machine.

use std::collections::{BTreeMap, BTreeSet};

use serde_yaml_ng::Value as Y;

use super::Vars;
use super::expr::{runner_os, scalar};

/// Matrix combinations of one job, at most, before copies of one command are merged.
const MAX_COMBOS: usize = 24;

fn os_like(v: &str) -> bool {
    let v = v.to_lowercase();
    ["ubuntu", "macos", "windows", "linux", "darwin"].iter().any(|o| v.contains(o))
}

pub(super) fn os_here(v: &str) -> bool {
    let v = v.to_lowercase();
    match runner_os() {
        "macOS" => v.contains("macos") || v.contains("darwin"),
        "Windows" => v.contains("windows"),
        _ => v.contains("ubuntu") || v.contains("linux"),
    }
}

fn version(v: &str) -> Option<Vec<u64>> {
    let v = v.trim_start_matches(['v', 'V']);
    let parts: Vec<u64> = v.split(['.', '-']).map_while(|p| p.parse().ok()).collect();
    (!parts.is_empty()).then_some(parts)
}

/// Axes where one value is enough: the OS and toolchain versions change the machine, not the
/// commands.
fn pick_one(key: &str, vals: &[Vars]) -> bool {
    let words: Vec<String> = key.to_lowercase().split(['-', '_', '.']).map(str::to_string).collect();
    let named = words.iter().any(|w| {
        [
            "os",
            "python",
            "py",
            "node",
            "go",
            "golang",
            "rust",
            "toolchain",
            "version",
            "versions",
            "runner",
            "platform",
            "java",
            "jdk",
            "ruby",
            "php",
            "dotnet",
            "arch",
            "image",
            "container",
            "ver",
            "msrv",
            "deno",
            "bun",
            "zig",
            "elixir",
            "otp",
            "erlang",
        ]
        .contains(&w.as_str())
    });
    let first = |v: &Vars| v.values().next().cloned().unwrap_or_default();
    named
        || vals.iter().all(|v| {
            let s = first(v);
            os_like(&s) || version(&s).is_some() || ["stable", "beta", "nightly", "latest", "lts"].contains(&s.as_str())
        })
}

/// The value of a pick-one axis to run: this machine's OS; the newest version; `stable`.
fn best(vals: &[Vars]) -> Vars {
    let first = |v: &Vars| v.values().next().cloned().unwrap_or_default();
    if let Some(v) = vals.iter().find(|v| os_here(&first(v))) {
        return v.clone();
    }
    if vals.iter().any(|v| os_like(&first(v)))
        && let Some(v) = vals.iter().find(|v| {
            let s = first(v).to_lowercase();
            s.contains("ubuntu") || s.contains("linux")
        })
    {
        return v.clone();
    }
    if let Some(v) = vals.iter().find(|v| first(v) == "stable") {
        return v.clone();
    }
    if let Some(v) = vals.iter().filter(|v| version(&first(v)).is_some()).max_by_key(|v| version(&first(v))) {
        return v.clone();
    }
    vals[0].clone()
}

/// A matrix value as `key` → value, objects as `key.field`.
fn flatten(key: &str, v: &Y, out: &mut Vars) {
    match v {
        Y::Mapping(m) => {
            for (k, x) in m {
                if let Some(k) = scalar(k) {
                    flatten(&if key.is_empty() { k } else { format!("{key}.{k}") }, x, out);
                }
            }
        }
        Y::Sequence(s) => {
            out.insert(
                key.to_string(),
                serde_json::to_string(&s.iter().filter_map(scalar).collect::<Vec<_>>()).unwrap_or_default(),
            );
        }
        x => {
            if let Some(s) = scalar(x) {
                out.insert(key.to_string(), s);
            }
        }
    }
}

fn one(key: &str, v: &Y) -> Vars {
    let mut out = Vars::new();
    flatten(key, v, &mut out);
    out
}

/// The matrix combinations to run here.
pub(super) fn combos(m: &Y) -> Result<Vec<Vars>, String> {
    if let Some(s) = m.as_str() {
        return Err(format!("its matrix is computed in CI ({})", s.trim()));
    }
    let Some(map) = m.as_mapping() else { return Ok(vec![Vars::new()]) };
    let mut axes: Vec<(String, Vec<Vars>)> = Vec::new();
    for (k, v) in map {
        let k = scalar(k).unwrap_or_default();
        if k == "include" || k == "exclude" {
            continue;
        }
        match v {
            Y::Sequence(s) => axes.push((k.clone(), s.iter().map(|x| one(&k, x)).collect())),
            Y::String(s) if s.contains("${{") => return Err(format!("its matrix is computed in CI ({k})")),
            x => axes.push((k.clone(), vec![one(&k, x)])),
        }
    }
    let one_keys: BTreeSet<String> = axes.iter().filter(|(k, v)| pick_one(k, v)).map(|(k, _)| k.clone()).collect();
    let mut out: Vec<Vars> = vec![Vars::new()];
    for (k, vals) in &axes {
        if vals.is_empty() {
            continue;
        }
        let chosen: Vec<Vars> = if one_keys.contains(k) { vec![best(vals)] } else { vals.clone() };
        out = out
            .iter()
            .flat_map(|c| {
                chosen
                    .iter()
                    .map(move |v| c.iter().chain(v.iter()).map(|(a, b)| (a.clone(), b.clone())).collect::<Vars>())
            })
            .collect();
    }
    if let Some(ex) = map.get("exclude").and_then(Y::as_sequence) {
        let ex: Vec<Vars> = ex.iter().map(|e| one("", e)).collect();
        out.retain(|c| !ex.iter().any(|e| !e.is_empty() && e.iter().all(|(k, v)| c.get(k) == Some(v))));
    }
    let base_keys: BTreeSet<String> = out.first().map(|c| c.keys().cloned().collect()).unwrap_or_default();
    if let Some(inc) = map.get("include").and_then(Y::as_sequence) {
        let mut extra = Vec::new();
        for e in inc.iter().map(|e| one("", e)) {
            // Added to each combination it doesn't change; else a combination of its own.
            let mut added = false;
            if !base_keys.is_empty() {
                for c in out.iter_mut() {
                    if e.iter().all(|(k, v)| !base_keys.contains(k) || c.get(k) == Some(v)) {
                        for (k, v) in &e {
                            c.entry(k.clone()).or_insert_with(|| v.clone());
                        }
                        added = true;
                    }
                }
            }
            if !added {
                extra.push(e);
            }
        }
        if base_keys.is_empty() {
            out.clear();
        }
        out.extend(extra);
    }
    if out.is_empty() {
        return Ok(vec![Vars::new()]);
    }
    // Combinations for an OS this machine can't stand in for: Windows away from Windows, macOS
    // on Linux. Copies for other OSes merge later, by command.
    out.retain(|c| {
        !c.values().any(|v| {
            let v = v.to_lowercase();
            (v.contains("windows") && runner_os() != "Windows") || (v.contains("macos") && runner_os() == "Linux")
        })
    });
    if out.is_empty() {
        return Err("every combination runs on another OS".into());
    }
    // Combinations that differ only in versions: the newest.
    let pick = |k: &str| -> bool {
        one_keys.contains(k)
            || one_keys.iter().any(|o| k.starts_with(&format!("{o}.")))
            || k.split(['-', '_', '.']).any(|w| {
                ["os", "python", "node", "go", "rust", "toolchain", "version", "runner", "platform"]
                    .contains(&w.to_lowercase().as_str())
            })
    };
    let mut groups: BTreeMap<Vec<(String, String)>, Vars> = BTreeMap::new();
    let mut order = Vec::new();
    for c in out {
        let key: Vec<(String, String)> =
            c.iter().filter(|(k, _)| !pick(k)).map(|(k, v)| (k.clone(), v.clone())).collect();
        let rank = |c: &Vars| -> (bool, Vec<Vec<u64>>) {
            (
                c.values().any(|v| os_here(v)),
                c.iter().filter(|(k, _)| pick(k)).map(|(_, v)| version(v).unwrap_or_default()).collect(),
            )
        };
        match groups.get(&key) {
            Some(prev) if rank(prev) >= rank(&c) => {}
            _ => {
                if !groups.contains_key(&key) {
                    order.push(key.clone());
                }
                groups.insert(key, c);
            }
        }
    }
    Ok(order.into_iter().filter_map(|k| groups.remove(&k)).take(MAX_COMBOS).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn y(s: &str) -> Y {
        serde_yaml_ng::from_str(s).unwrap()
    }

    #[test]
    fn matrices_run_once_per_command_on_this_machine() {
        let c =
            combos(&y("{os: [ubuntu-latest, macos-latest, windows-latest], python-version: ['3.9', '3.13', '3.11']}"))
                .unwrap();
        assert_eq!(c.len(), 1);
        assert_eq!(c[0]["python-version"], "3.13");
        assert!(os_here(&c[0]["os"]));
        let c = combos(&y("{features: ['', full], rust: [stable, nightly]}")).unwrap();
        assert_eq!(c.len(), 2);
        assert!(c.iter().all(|c| c["rust"] == "stable"));
        let c = combos(&y(
            "{include: [{os: ubuntu-latest, name: a}, {os: macos-latest, name: a}, {os: windows-latest, name: b}]}",
        ))
        .unwrap();
        assert_eq!(c.len(), 1, "{c:?}");
        let c = combos(&y("{name: [ubuntu-py312, macos-py313, windows-py312, plugins], include: [{name: plugins, os: ubuntu-latest}]}")).unwrap();
        assert_eq!(
            c.iter().map(|c| c["name"].as_str()).collect::<Vec<_>>(),
            if runner_os() == "Linux" {
                vec!["ubuntu-py312", "plugins"]
            } else {
                vec!["ubuntu-py312", "macos-py313", "plugins"]
            }
        );
        assert!(combos(&y("'${{ fromJson(needs.x.outputs.m) }}'")).is_err());
        let c = combos(&y("{python: ['3.12'], include: [{python: '3.12', extra: x}]}")).unwrap();
        assert_eq!(c[0]["extra"], "x");
    }
}

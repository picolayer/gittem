//! Git: when each instruction file last changed, and how many commits landed in what it covers
//! since, cached until HEAD moves.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use crate::git;

/// (root, HEAD) → path → (last change, commits since in its scope). Instructions change rarely,
/// so a reindex doesn't ask git again until HEAD moves.
type AgeCache = HashMap<(String, String), HashMap<String, Option<(u64, u64)>>>;
static AGES: OnceLock<Mutex<AgeCache>> = OnceLock::new();

pub(super) fn ages(root: &Path, files: &[(&str, &str)]) -> HashMap<String, Option<(u64, u64)>> {
    let Some(head) = git::read_trimmed(root, &["rev-parse", "HEAD"]) else { return HashMap::new() };
    let key = (root.display().to_string(), head);
    let cache = AGES.get_or_init(Default::default);
    if let Some(v) = cache.lock().unwrap().get(&key)
        && files.iter().all(|(p, _)| v.contains_key(*p))
    {
        return v.clone();
    }
    let got: Vec<(String, Option<(u64, u64)>)> = std::thread::scope(|s| {
        let hs: Vec<_> = files
            .chunks(files.len().div_ceil(4).max(1))
            .map(|chunk| {
                s.spawn(move || {
                    chunk
                        .iter()
                        .map(|(path, scope)| {
                            let ts = git::read_trimmed(root, &["log", "-1", "--format=%ct", "--", path])
                                .and_then(|t| t.parse::<u64>().ok());
                            let v = ts.and_then(|ts| {
                                let since = format!("--since={ts}");
                                let target = if scope.is_empty() { "." } else { scope };
                                let n = git::read_trimmed(
                                    root,
                                    &["rev-list", "--count", "--no-merges", &since, "HEAD", "--", target],
                                )?
                                .parse::<u64>()
                                .ok()?;
                                Some((ts, n))
                            });
                            (path.to_string(), v)
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    let mut c = cache.lock().unwrap();
    c.retain(|k, _| k.0 != key.0);
    let e = c.entry(key).or_default();
    e.extend(got);
    e.clone()
}

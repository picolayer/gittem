//! What a question names besides code: the deployables it calls by kind ("the invoices
//! Lambda", "the billing worker") and the HTTP routes it gives (`GET /api/users/{id}`), and the
//! files that hold their code.

use std::collections::HashSet;

use super::question::{Mention, Question};
use super::words::{each_word, parts, stem};
use crate::index::{CodeIndex, is_test_path};
use crate::topology::Unit;

/// Name parts that say what a deployable is, not which one.
const GENERIC: &[&str] = &[
    "lambda",
    "function",
    "fn",
    "handler",
    "service",
    "svc",
    "job",
    "worker",
    "app",
    "api",
    "main",
    "index",
    "src",
    "stack",
    "construct",
    "prod",
    "dev",
    "stage",
];

/// A boost for a file, with why.
pub(super) struct Hit {
    pub(super) file: usize,
    pub(super) weight: f32,
    pub(super) why: String,
}

/// The stemmed parts of a deployable's name, without generic ones.
fn name_parts(name: &str) -> Vec<String> {
    let mut out = Vec::new();
    each_word(name, |w| {
        for p in parts(w) {
            let l = p.to_ascii_lowercase();
            if !GENERIC.contains(&l.as_str()) {
                out.push(stem(&l));
            }
        }
    });
    out.sort();
    out.dedup();
    out
}

/// Whether a unit of `kind` is what people call a `said` (lambda, service or job).
fn fits(said: &str, kind: &str) -> bool {
    match said {
        "lambda" => kind == "lambda",
        "service" => matches!(kind, "service" | "web-app" | "lambda"),
        _ => matches!(kind, "job" | "lambda" | "service"),
    }
}

/// How a unit's names fit a mention: how many of the mention's words they hold, and the share
/// of the best name's parts the mention says (1.0: all of them).
fn fit(m: &Mention, u: &Unit) -> (usize, f32) {
    std::iter::once(&u.name)
        .chain(&u.aliases)
        .map(|name| {
            let ps = name_parts(name);
            let said = m.words.iter().filter(|w| ps.contains(w)).count();
            let covered = ps.iter().filter(|p| m.words.contains(p)).count();
            (said, if ps.is_empty() { 0.0 } else { covered as f32 / ps.len() as f32 })
        })
        .fold((0, 0.0), |a, b| if (b.0, b.1) > (a.0, a.1) { b } else { a })
}

/// A lambda's own code: its handler, and the modules the handler imports that little else does.
fn lambda_files(idx: &CodeIndex, handler: usize) -> Vec<usize> {
    let imports = idx.imports();
    let mut targets: Vec<usize> = match imports.get(handler) {
        Some(Some(set)) => set.iter().copied().collect(),
        _ => idx.deps_of(handler).collect(),
    };
    targets.sort_unstable();
    let mut out = vec![handler];
    for d in targets {
        if d == handler || is_test_path(&idx.files[d].path) {
            continue;
        }
        let users = (0..idx.files.len())
            .filter(|&f| {
                f != d
                    && !is_test_path(&idx.files[f].path)
                    && match imports.get(f) {
                        Some(Some(set)) => set.contains(&d),
                        _ => idx.deps_of(f).any(|t| t == d),
                    }
            })
            .take(3)
            .count();
        if users <= 2 {
            out.push(d);
        }
    }
    out
}

/// What the deployables a question names point at: the files to lift, and notes for a mention
/// that fits several.
pub(super) struct Deployables {
    pub(super) hits: Vec<Hit>,
    pub(super) notes: Vec<String>,
}

/// The files of the deployables the question names: a lambda's handler and its own code; the
/// files of a service or job's folder. Several units that fit a mention equally well share its
/// weight, the ones whose code matches the question's words best taking most. `text` is each
/// file's text score, 0 to 1.
pub(super) fn deployables(idx: &CodeIndex, units: &[Unit], q: &Question, text: &[f32]) -> Deployables {
    let mut out = Deployables { hits: Vec::new(), notes: Vec::new() };
    for m in &q.mentions {
        let fits: Vec<((usize, f32), &Unit)> =
            units.iter().filter(|u| fits(m.kind, &u.kind)).map(|u| (fit(m, u), u)).filter(|x| x.0.0 > 0).collect();
        let Some(best) = fits.iter().map(|x| x.0).max_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
        else {
            continue;
        };
        let cands: Vec<&Unit> =
            fits.iter().filter(|x| x.0.0 == best.0 && x.0.1 >= best.1 - 1e-6).map(|x| x.1).collect();
        if cands.len() > 12 {
            continue;
        }
        // Each candidate's files, and how well the best of them matches the question's words.
        let mut sized: Vec<(f32, &Unit, Vec<usize>)> = cands
            .into_iter()
            .filter_map(|u| {
                let files = if u.kind == "lambda" {
                    lambda_files(idx, idx.file_index(&u.root)?)
                } else if !u.root.is_empty() {
                    let dir = format!("{}/", u.root);
                    let files: Vec<usize> =
                        (0..idx.files.len()).filter(|&f| idx.files[f].path.starts_with(&dir)).collect();
                    if files.is_empty() || files.len() > 2000 {
                        return None;
                    }
                    files
                } else {
                    return None;
                };
                let strength = files.iter().map(|&f| text.get(f).copied().unwrap_or(0.0)).fold(0.0, f32::max);
                Some((strength, u, files))
            })
            .collect();
        if sized.is_empty() {
            continue;
        }
        sized.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.name.cmp(&b.1.name)));
        let top = sized[0].0.max(1e-6);
        let full = best.1 >= 1.0 - 1e-6;
        let w = 0.8 * (0.5 + 0.5 * best.1) / (sized.len() as f32).sqrt();
        for (strength, u, files) in &sized {
            let w = w * (strength / top).powi(2);
            let what = format!("{} {}", u.kind, u.name);
            for (k, &f) in files.iter().enumerate() {
                let (weight, why) = if u.kind != "lambda" {
                    (w * 0.5, format!("in {what}"))
                } else if k == 0 {
                    (
                        w,
                        if full && sized.len() == 1 {
                            format!("deploys as {what}")
                        } else {
                            format!("may deploy as {what}")
                        },
                    )
                } else {
                    (w, format!("code of {what}"))
                };
                out.hits.push(Hit { file: f, weight, why });
            }
        }
        if sized.len() > 1 {
            let names: Vec<&str> = sized.iter().take(6).map(|x| x.1.name.as_str()).collect();
            let more = if sized.len() > 6 { format!(" and {} more", sized.len() - 6) } else { String::new() };
            out.notes.push(format!("\u{201c}{}\u{201d} could be the {} {}{more}", m.said, m.kind, names.join(", ")));
        }
    }
    out
}

/// The files that serve the HTTP routes the question gives (FastAPI and ASP.NET routes, as
/// `contracts` reads them).
pub(super) fn routes(idx: &CodeIndex, q: &Question) -> Vec<Hit> {
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (verb, path) in &q.routes {
        let statics: Vec<&str> = path.split('/').filter(|s| !s.is_empty() && *s != "{}").collect();
        let Some(last) = statics.last() else { continue };
        // The end of the route as the code writes it: providers often add a prefix elsewhere.
        let key = if statics.len() >= 2 { format!("{}/{last}", statics[statics.len() - 2]) } else { last.to_string() };
        if key.len() < 4 {
            continue;
        }
        let Ok(re) = regex::RegexBuilder::new(&regex::escape(&key)).case_insensitive(true).build() else { continue };
        for (fi, f) in idx.files.iter().enumerate() {
            if !matches!(f.lang.name(), "python" | "csharp") {
                continue;
            }
            let text = f.text();
            if !re.is_match(&text) {
                continue;
            }
            for p in crate::contracts::providers_in(&f.path, &text) {
                let Some((pverb, ppath)) = p.key.strip_prefix("http:").and_then(|k| k.split_once(' ')) else {
                    continue;
                };
                let same_end = ppath == path
                    || ppath.ends_with(path.as_str()) && ppath.as_bytes()[ppath.len() - path.len()] == b'/'
                    || path.ends_with(ppath) && ppath.matches('/').count() >= 2;
                if same_end && verb.as_deref().is_none_or(|v| v == pverb) && seen.insert((fi, p.key.clone())) {
                    out.push(Hit { file: fi, weight: 0.8, why: format!("serves {pverb} {ppath}") });
                }
            }
        }
    }
    out
}

//! Design-system issues: where an app's components drift from its own system.
//!
//! - **duplicate**: two components with the same name in different files (imports pick one at random).
//! - **merge**: components whose code is mostly the same (shared identifiers), so one could replace
//!   the others, usually with a variant prop.
//! - **family**: many components with the same role (six kinds of `…Button`) in shared folders.
//! - **bypass**: a shared wrapper exists (`AppButton` wraps MUI `Button`) but files still import the
//!   library component directly.
//! - **hardcoded**: components with literal colors instead of tokens/theme.
//! - **inline**: components with inline style objects.
//! - **unused**: shared components nothing imports.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};

use regex::Regex;
use serde::Serialize;

use crate::design::Component;

#[derive(Debug, Clone, Serialize)]
pub struct IssueItem {
    pub name: Option<String>,
    /// Relative to the app.
    pub path: String,
    pub used_by: Option<usize>,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DesignIssue {
    /// duplicate | merge | family | bypass | hardcoded | inline | unused
    pub kind: &'static str,
    /// high | medium | low
    pub severity: &'static str,
    pub title: String,
    pub detail: String,
    pub suggestion: String,
    pub items: Vec<IssueItem>,
    /// Things affected (components, files), when more than the items listed.
    pub count: usize,
}

const KEYWORDS: &[&str] = &[
    "import",
    "from",
    "export",
    "default",
    "const",
    "let",
    "var",
    "function",
    "return",
    "props",
    "React",
    "type",
    "interface",
    "extends",
    "null",
    "undefined",
    "true",
    "false",
    "this",
    "new",
    "else",
    "async",
    "await",
    "children",
    "className",
    "string",
    "number",
    "boolean",
    "void",
    "any",
    "unknown",
    "typeof",
    "keyof",
    "readonly",
    "React.FC",
    "useState",
    "useEffect",
    "useMemo",
    "useCallback",
    "ReactNode",
    "JSX",
    "Element",
];

/// Last PascalCase word: the role (`AppToolbarIconButton` → `Button`).
fn role(name: &str) -> &str {
    let i = name.char_indices().filter(|(_, c)| c.is_ascii_uppercase()).map(|(i, _)| i).next_back().unwrap_or(0);
    &name[i..]
}

/// In the UI kit or a shared folder (core, common, shared, ui, base).
fn in_shared_dir(c: &Component, ui_dir: Option<&str>) -> bool {
    c.kind == "primitive"
        || ui_dir.is_some_and(|u| c.path.starts_with(u))
        || [
            "components/core/",
            "components/common/",
            "components/shared/",
            "components/ui/",
            "components/base/",
            "design-system/",
            "/kit/",
        ]
        .iter()
        .any(|d| c.path.contains(d))
}

fn is_shared(c: &Component, ui_dir: Option<&str>) -> bool {
    in_shared_dir(c, ui_dir) || c.used_by >= 5
}

/// Prefixes that mark a general-purpose wrapper (`AppButton`, `BaseDialog`, `StyledCard`), as
/// opposed to a specialized component (`NoticeAlert`, `HelpTooltip`).
const WRAPPER_WORDS: &[&str] = &[
    "App", "Base", "Custom", "Shared", "Common", "Core", "Ui", "UI", "Styled", "Ds", "DS", "My", "Our", "Default",
    "Themed",
];

fn words(name: &str) -> Vec<&str> {
    let mut starts: Vec<usize> =
        name.char_indices().filter(|(i, c)| *i == 0 || c.is_ascii_uppercase()).map(|(i, _)| i).collect();
    starts.push(name.len());
    starts.windows(2).map(|w| &name[w[0]..w[1]]).collect()
}

struct FileFacts {
    rel: String,
    /// (package, imported name) for named imports from packages (not relative or `@/`).
    lib_imports: Vec<(String, String)>,
    colors: usize,
    inline_styles: usize,
    /// Interned identifiers (component files only), sorted.
    idents: Vec<u32>,
}

pub fn analyze(dir: &Path, components: &[Component], code_files: &[PathBuf], ui_dir: Option<&str>) -> Vec<DesignIssue> {
    let named_re = Regex::new(r#"import\s+(?:type\s+)?(?:\w+\s*,\s*)?\{([^}]*)\}\s*from\s*['"]([^'"]+)['"]"#).unwrap();
    let default_re = Regex::new(r#"import\s+(\w+)\s+from\s*['"]([^'"]+)['"]"#).unwrap();
    let color_re = Regex::new(
        r#"(?:["'`\[\s:(,])(?:#(?:[0-9a-fA-F]{8}|[0-9a-fA-F]{6}|[0-9a-fA-F]{3})\b|rgba?\(\s*\d|hsla?\(\s*\d)"#,
    )
    .unwrap();
    let ident_re = Regex::new(r"[A-Za-z_][A-Za-z0-9_]{2,}").unwrap();
    let component_paths: HashSet<&str> = components.iter().map(|c| c.path.as_str()).collect();
    let keywords: HashSet<&str> = KEYWORDS.iter().copied().collect();
    let rel = |p: &Path| p.strip_prefix(dir).unwrap_or(p).to_string_lossy().replace('\\', "/");
    let files: Vec<&PathBuf> = code_files
        .iter()
        .filter(|p| {
            p.file_name().map(|n| n.to_string_lossy()).is_some_and(|n| {
                !n.contains(".test.") && !n.contains(".spec.") && !n.contains(".stories.") && !n.ends_with(".d.ts")
            })
        })
        .collect();

    // One parallel pass over the code: imports, literal colors, inline styles, identifiers.
    let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(16);
    let chunk = files.len().div_ceil(threads).max(1);
    let raw: Vec<(FileFacts, Vec<String>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = files
            .chunks(chunk)
            .map(|c| {
                let (named_re, default_re, color_re, ident_re, component_paths, keywords, rel) =
                    (&named_re, &default_re, &color_re, &ident_re, &component_paths, &keywords, &rel);
                sc.spawn(move || {
                    c.iter()
                        .filter_map(|p| {
                            let text = std::fs::read_to_string(p).ok()?;
                            let r = rel(p);
                            let mut lib_imports = Vec::new();
                            let external = |spec: &str| {
                                !spec.starts_with('.')
                                    && !spec.starts_with("@/")
                                    && !spec.starts_with("~/")
                                    && !spec.starts_with("#/")
                            };
                            for m in named_re.captures_iter(&text) {
                                if !external(&m[2]) {
                                    continue;
                                }
                                for part in m[1].split(',') {
                                    let n = part
                                        .trim()
                                        .trim_start_matches("type ")
                                        .split(" as ")
                                        .next()
                                        .unwrap_or("")
                                        .trim();
                                    if n.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                                        lib_imports.push((m[2].to_string(), n.to_string()));
                                    }
                                }
                            }
                            for m in default_re.captures_iter(&text) {
                                // `import Button from '@mui/material/Button'`
                                if external(&m[2])
                                    && m[1].chars().next().is_some_and(|c| c.is_ascii_uppercase())
                                    && m[2].rsplit('/').next() == Some(&m[1])
                                {
                                    lib_imports.push((
                                        m[2].rsplit_once('/').map(|(a, _)| a.to_string()).unwrap_or_default(),
                                        m[1].to_string(),
                                    ));
                                }
                            }
                            let is_component = component_paths.contains(r.as_str());
                            let (colors, inline_styles, words) = if is_component {
                                let words: Vec<String> = {
                                    let mut s: Vec<String> = ident_re
                                        .find_iter(&text)
                                        .map(|m| m.as_str())
                                        .filter(|w| !keywords.contains(w))
                                        .map(String::from)
                                        .collect();
                                    s.sort();
                                    s.dedup();
                                    s
                                };
                                (color_re.find_iter(&text).count(), text.matches("style={{").count(), words)
                            } else {
                                (0, 0, Vec::new())
                            };
                            Some((FileFacts { rel: r, lib_imports, colors, inline_styles, idents: Vec::new() }, words))
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    // Intern identifiers.
    let mut ids: HashMap<String, u32> = HashMap::new();
    let mut facts: HashMap<String, FileFacts> = HashMap::new();
    for (mut f, words) in raw {
        let mut v: Vec<u32> = words
            .into_iter()
            .map(|w| {
                let n = ids.len() as u32;
                *ids.entry(w).or_insert(n)
            })
            .collect();
        v.sort_unstable();
        f.idents = v;
        facts.insert(f.rel.clone(), f);
    }

    let item = |c: &Component, note: Option<String>| IssueItem {
        name: Some(c.name.clone()),
        path: c.path.clone(),
        used_by: Some(c.used_by),
        note,
    };
    let mut issues = Vec::new();

    // ---- duplicate names ----
    let shared_count = |v: &[&Component]| v.iter().filter(|c| in_shared_dir(c, ui_dir)).count();
    let mut by_name: BTreeMap<&str, Vec<&Component>> = BTreeMap::new();
    for c in components {
        by_name.entry(c.name.as_str()).or_default().push(c);
    }
    let mut dups: Vec<(&str, Vec<&Component>)> = by_name.into_iter().filter(|(_, v)| v.len() > 1).collect();
    dups.sort_by_key(|(_, v)| std::cmp::Reverse(v.iter().map(|c| c.used_by).sum::<usize>()));
    for (name, mut v) in dups {
        v.sort_by_key(|c| std::cmp::Reverse(c.used_by));
        let keep = v[0];
        issues.push(DesignIssue {
            kind: "duplicate",
            // Two shared ones conflict for real; same-named local pieces of separate features less so.
            severity: if shared_count(&v) >= 1 && v.iter().filter(|c| c.used_by > 0).count() > 1 {
                "high"
            } else if v.iter().filter(|c| c.used_by > 1).count() > 1 {
                "medium"
            } else {
                "low"
            },
            title: format!("{} components named {name}", v.len()),
            detail: format!("The same name in {} files: an import or an agent's search can land on the wrong one, and fixes made to one miss the others.", v.len()),
            suggestion: format!("Keep {} (used by {} files); rename the others if they differ, or point their importers at it and delete them.", keep.path, keep.used_by),
            count: v.len(),
            items: v.iter().map(|c| item(c, None)).collect(),
        });
    }

    // ---- merge candidates: similar code among components with the same role or stem ----
    let jaccard = |a: &[u32], b: &[u32]| -> f32 {
        let (mut i, mut j, mut inter) = (0, 0, 0usize);
        while i < a.len() && j < b.len() {
            match a[i].cmp(&b[j]) {
                std::cmp::Ordering::Less => i += 1,
                std::cmp::Ordering::Greater => j += 1,
                std::cmp::Ordering::Equal => {
                    inter += 1;
                    i += 1;
                    j += 1;
                }
            }
        }
        let union = a.len() + b.len() - inter;
        if union == 0 { 0.0 } else { inter as f32 / union as f32 }
    };
    let comp_idents: Vec<&[u32]> =
        components.iter().map(|c| facts.get(&c.path).map(|f| f.idents.as_slice()).unwrap_or(&[])).collect();
    let mut groups: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, c) in components.iter().enumerate() {
        if comp_idents[i].len() < 12 {
            continue; // too small to compare meaningfully
        }
        let r = role(&c.name);
        groups.entry(format!("r:{r}")).or_default().push(i);
        let stem = &c.name[..c.name.len() - r.len()];
        if stem.len() >= 4 {
            groups.entry(format!("s:{stem}")).or_default().push(i);
        }
    }
    let mut parent: Vec<usize> = (0..components.len()).collect();
    fn find(p: &mut [usize], x: usize) -> usize {
        let mut r = x;
        while p[r] != r {
            r = p[r];
        }
        let mut y = x;
        while p[y] != r {
            let n = p[y];
            p[y] = r;
            y = n;
        }
        r
    }
    let mut best: HashMap<(usize, usize), f32> = HashMap::new();
    for members in groups.values() {
        if members.len() < 2 || members.len() > 600 {
            continue;
        }
        for (k, &a) in members.iter().enumerate() {
            for &b in &members[k + 1..] {
                if components[a].name == components[b].name {
                    continue; // reported as a duplicate
                }
                let s = jaccard(comp_idents[a], comp_idents[b]);
                if s >= 0.6 {
                    let key = (a.min(b), a.max(b));
                    best.insert(key, s);
                    let (ra, rb) = (find(&mut parent, a), find(&mut parent, b));
                    parent[ra] = rb;
                }
            }
        }
    }
    let mut clusters: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut in_pair: HashSet<usize> = HashSet::new();
    for &(a, b) in best.keys() {
        in_pair.insert(a);
        in_pair.insert(b);
    }
    for i in in_pair {
        let r = find(&mut parent, i);
        clusters.entry(r).or_default().push(i);
    }
    let mut merge: Vec<(f32, Vec<usize>)> = clusters
        .into_values()
        .map(|mut v| {
            v.sort_by_key(|&i| std::cmp::Reverse(components[i].used_by));
            let sims: Vec<f32> = best.iter().filter(|((a, _), _)| v.contains(a)).map(|(_, s)| *s).collect();
            (sims.iter().sum::<f32>() / sims.len().max(1) as f32, v)
        })
        .collect();
    merge.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal).then(b.1.len().cmp(&a.1.len())));
    for (sim, v) in merge.into_iter().take(40) {
        let keep = &components[v[0]];
        let names: Vec<&str> = v.iter().map(|&i| components[i].name.as_str()).collect();
        let pct = (sim * 100.0).round() as u32;
        issues.push(DesignIssue {
            kind: "merge",
            severity: if sim >= 0.8 { "high" } else { "medium" },
            title: if names.len() == 2 { format!("{} and {} are {pct}% the same", names[0], names[1]) } else { format!("{} similar components ({pct}% the same)", names.len()) },
            detail: format!("{} share most of their code (identifiers, props, the components they render). Copies drift: a fix or a style change lands in one and not the others.", names.join(", ")),
            suggestion: format!("Merge into {} (used by {} files) and express the differences as props or variants; then repoint the {} other importers.", keep.name, keep.used_by, v[1..].iter().map(|&i| components[i].used_by).sum::<usize>()),
            count: v.len(),
            items: v
                .iter()
                .map(|&i| {
                    let s = if i == v[0] { None } else { best.get(&(i.min(v[0]), i.max(v[0]))).map(|s| format!("{}% like {}", (s * 100.0).round(), keep.name)) };
                    item(&components[i], s)
                })
                .collect(),
        });
    }

    // ---- role families among shared components ----
    let mut fams: BTreeMap<&str, Vec<&Component>> = BTreeMap::new();
    for c in components.iter().filter(|c| in_shared_dir(c, ui_dir)) {
        let r = role(&c.name);
        if r.len() >= 3 && r != c.name {
            fams.entry(r).or_default().push(c);
        }
    }
    let mut fams: Vec<(&str, Vec<&Component>)> = fams.into_iter().filter(|(_, v)| v.len() >= 4).collect();
    fams.sort_by_key(|(_, v)| std::cmp::Reverse(v.len()));
    for (r, mut v) in fams.into_iter().take(12) {
        v.sort_by_key(|c| std::cmp::Reverse(c.used_by));
        issues.push(DesignIssue {
            kind: "family",
            severity: "low",
            title: format!("{} kinds of {r}", v.len()),
            detail: format!("Components in shared folders ending in {r}: {}. Each new one is another API for agents and people to choose from.", v.iter().take(8).map(|c| c.name.as_str()).collect::<Vec<_>>().join(", ")),
            suggestion: format!("Check which differ only in look or one behavior and fold them into {} as variants (size, tone, icon, confirm); keep the ones with real behavior of their own.", v[0].name),
            count: v.len(),
            items: v.iter().map(|c| item(c, None)).collect(),
        });
    }

    // ---- bypass: library component imported directly although a wrapper exists ----
    let mut wrappers: Vec<(&Component, String, String)> = Vec::new(); // (wrapper, package, base)
    for c in components {
        let Some(f) = facts.get(&c.path) else { continue };
        let base = f
            .lib_imports
            .iter()
            .filter(|(_, n)| n.len() >= 3 && c.name.len() > n.len() && c.name.ends_with(n.as_str()))
            .filter(|(_, n)| words(&c.name[..c.name.len() - n.len()]).iter().all(|w| WRAPPER_WORDS.contains(w)))
            .max_by_key(|(_, n)| n.len());
        let Some((pkg, n)) = base else { continue };
        // It must render the base (not just import its type).
        let renders = std::fs::read_to_string(dir.join(&c.path))
            .is_ok_and(|t| t.contains(&format!("<{n}")) || t.contains(&format!("styled({n}")));
        if renders {
            wrappers.push((c, pkg.clone(), n.clone()));
        }
    }
    // The most used wrapper per (package, base).
    let mut by_base: BTreeMap<(String, String), &Component> = BTreeMap::new();
    for (c, pkg, n) in &wrappers {
        let e = by_base.entry((pkg.clone(), n.clone())).or_insert(c);
        if c.used_by > e.used_by {
            *e = c;
        }
    }
    let wrapper_files: HashSet<&str> = wrappers.iter().map(|(c, _, _)| c.path.as_str()).collect();
    let mut bypass: Vec<DesignIssue> = Vec::new();
    for ((pkg, base), w) in by_base {
        if w.used_by < 3 {
            continue; // not established enough to call the direct use a bypass
        }
        let mut direct: Vec<&str> = facts
            .values()
            .filter(|f| !wrapper_files.contains(f.rel.as_str()) && !ui_dir.is_some_and(|u| f.rel.starts_with(u)))
            .filter(|f| {
                f.lib_imports.iter().any(|(p, n)| {
                    *n == base && (p == &pkg || p.starts_with(&format!("{pkg}/")) || pkg.starts_with(&format!("{p}/")))
                })
            })
            .map(|f| f.rel.as_str())
            .collect();
        if direct.is_empty() {
            continue;
        }
        direct.sort();
        let n = direct.len();
        bypass.push(DesignIssue {
            kind: "bypass",
            severity: if n >= 10 { "medium" } else { "low" },
            title: format!("{base} from {pkg} used directly in {n} files"),
            detail: format!("{} wraps {pkg}'s {base} and is used by {} files, but {n} files skip it, so they miss its defaults (styles, behavior, accessibility).", w.name, w.used_by),
            suggestion: format!("Import {} instead of {base} in these files; add a variant to {} if a file needs something it lacks.", w.name, w.name),
            count: n,
            items: direct.iter().take(25).map(|p| IssueItem { name: None, path: p.to_string(), used_by: None, note: None }).collect(),
        });
    }
    bypass.sort_by_key(|i| std::cmp::Reverse(i.count));
    issues.extend(bypass.into_iter().take(15));

    // ---- styles outside the system: literal colors (medium), inline style objects (low) ----
    let mut colors: Vec<(&Component, usize)> =
        components.iter().filter_map(|c| facts.get(&c.path).map(|f| (c, f.colors))).filter(|(_, n)| *n > 0).collect();
    if !colors.is_empty() {
        colors.sort_by_key(|(c, n)| std::cmp::Reverse((*n, c.used_by)));
        let total: usize = colors.iter().map(|(_, n)| n).sum();
        issues.push(DesignIssue {
            kind: "hardcoded",
            severity: "medium",
            title: format!("{} components use literal colors", colors.len()),
            detail: format!("{total} #hex / rgb() / hsl() values in components instead of theme or CSS tokens. They won't follow theme changes or dark mode, and near-duplicates of the brand colors creep in."),
            suggestion: "Replace them with tokens (the theme palette, CSS variables, Tailwind theme colors); add the no-literal-colors check so new ones are caught.".into(),
            count: colors.len(),
            items: colors.iter().take(40).map(|(c, n)| item(c, Some(format!("{n} literal color{}", if *n == 1 { "" } else { "s" })))).collect(),
        });
    }
    let mut inline: Vec<(&Component, usize)> = components
        .iter()
        .filter_map(|c| facts.get(&c.path).map(|f| (c, f.inline_styles)))
        .filter(|(_, n)| *n > 0)
        .collect();
    if !inline.is_empty() {
        inline.sort_by_key(|(c, n)| std::cmp::Reverse((*n, c.used_by)));
        issues.push(DesignIssue {
            kind: "inline",
            severity: "low",
            title: format!("{} components use inline style objects", inline.len()),
            detail: "style={{…}} bypasses the app's styling system (classes, sx, theme). Sometimes needed for computed values (positions, sizes), often a shortcut.".into(),
            suggestion: "Move static values to the styling system; keep inline styles for values computed at runtime.".into(),
            count: inline.len(),
            items: inline.iter().take(40).map(|(c, n)| item(c, Some(format!("{n} inline style{}", if *n == 1 { "" } else { "s" })))).collect(),
        });
    }

    // ---- unused shared components (skip ones a barrel file may re-export: counts can't see through it) ----
    let barrel_exports = |c: &Component| -> bool {
        let p = Path::new(&c.path);
        let (Some(parent), Some(stem)) = (p.parent(), p.file_stem()) else { return false };
        ["index.ts", "index.tsx", "index.js"].iter().any(|b| {
            std::fs::read_to_string(dir.join(parent).join(b)).is_ok_and(|t| t.contains(&*stem.to_string_lossy()))
        })
    };
    let unused: Vec<&Component> = components
        .iter()
        .filter(|c| c.used_by == 0 && c.stories.is_none() && is_shared(c, ui_dir) && !barrel_exports(c))
        .collect();
    if !unused.is_empty() {
        issues.push(DesignIssue {
            kind: "unused",
            severity: "low",
            title: format!("{} shared components aren't imported anywhere", unused.len()),
            detail: "Nothing in the app imports them (checked through relative and @/ imports). Dead components still show up when agents search for something to reuse.".into(),
            suggestion: "Delete them, or use them where a copy was written instead.".into(),
            count: unused.len(),
            items: unused.iter().take(60).map(|c| item(c, None)).collect(),
        });
    }

    let rank = |s: &str| match s {
        "high" => 0,
        "medium" => 1,
        _ => 2,
    };
    issues.sort_by_key(|i| rank(i.severity));
    issues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles() {
        assert_eq!(role("AppToolbarIconButton"), "Button");
        assert_eq!(role("Card"), "Card");
        assert_eq!(role("AppStatCard"), "Card");
        assert_eq!(words("AppPlainButton"), vec!["App", "Plain", "Button"]);
    }
}

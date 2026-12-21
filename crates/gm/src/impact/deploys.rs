//! What a change redeploys (I9): the services, apps, functions and jobs whose code it changes,
//! reaches through the import graph, or builds in through a local dependency (a .NET project
//! reference, a workspace package, a Cargo path dependency), from the topology's deployable units
//! and the files each owns.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use serde::{Deserialize, Serialize};

use super::ImpactReport;
use crate::index::CodeIndex;

/// Files named per deployable, at most.
const FILES: usize = 5;

/// One deployable the change ships.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Deploy {
    pub id: String,
    pub name: String,
    /// service, web-app, lambda, job, …
    pub kind: String,
    /// How it ships: docker, lambda, vercel, …
    pub deploy: Vec<String>,
    /// Its folder, or a lambda's handler.
    pub root: String,
    /// `changed`: the change edits its code or its manifest; `uses`: its code imports what the
    /// change edits, within the depth traced; `includes`: its build includes a local package
    /// the change edits.
    pub why: String,
    /// Its changed files; or its files that reach the change, each with the file that carries the
    /// change to it (`a.py ← lib/b.py`); or the changed files of packages its build includes,
    /// with the package (`lib/b.cs (in lib)`).
    pub files: Vec<String>,
    /// How many there are, past those named.
    pub files_total: usize,
}

/// The deployables `report`'s change redeploys, those it edits first. Test files ship nothing.
pub fn of(root: &Path, idx: &CodeIndex, report: &ImpactReport) -> Vec<Deploy> {
    if report.changed.is_empty() {
        return Vec::new();
    }
    let (units, owner) = crate::topology::owners(root, idx);
    let unit_of = |path: &str| idx.file_index(path).and_then(|i| owner[i]);
    // Unit → (edited, files)
    let mut hit: BTreeMap<usize, (bool, Vec<String>)> = BTreeMap::new();
    for c in report.changed.iter().filter(|c| !c.test) {
        // An indexed file, or a manifest or other file in the unit's folder (a Dockerfile, a
        // template that declares a function).
        let u = unit_of(&c.path).or_else(|| {
            units
                .iter()
                .enumerate()
                .filter(|(_, u)| {
                    u.entry == c.path || (u.kind != "lambda" && !u.root.is_empty() && under(&c.path, &u.root))
                })
                .max_by_key(|(_, u)| u.root.len())
                .map(|(i, _)| i)
        });
        if let Some(u) = u {
            let e = hit.entry(u).or_default();
            e.0 = true;
            e.1.push(c.path.clone());
        }
    }
    for i in report.impacted.iter().filter(|i| !i.test) {
        if let Some(u) = unit_of(&i.path) {
            let e = hit.entry(u).or_default();
            if !e.0 {
                e.1.push(format!("{} \u{2190} {}", i.path, i.from));
            }
        }
    }
    // Local packages each unit's build includes.
    let pkgs = local_packages(root);
    let mut included: BTreeMap<usize, Vec<String>> = BTreeMap::new();
    if !pkgs.is_empty() {
        let changed: Vec<(&str, &str)> = report
            .changed
            .iter()
            .filter(|c| !c.test)
            .filter_map(|c| Some((c.path.as_str(), package_of(&pkgs, &c.path)?)))
            .collect();
        for (u, unit) in units.iter().enumerate() {
            if hit.contains_key(&u) || changed.is_empty() {
                continue;
            }
            let dir = if unit.kind == "lambda" { crate::paths::dir_of(&unit.root) } else { unit.root.as_str() };
            let Some(own) = package_of(&pkgs, &format!("{dir}/x")) else { continue };
            let reach = closure(&pkgs, own);
            let files: Vec<String> = changed
                .iter()
                .filter(|(_, p)| *p != own && reach.contains(p))
                .map(|(f, p)| format!("{f} (in {})", if p.is_empty() { "." } else { p }))
                .collect();
            if !files.is_empty() {
                included.insert(u, files);
            }
        }
    }
    let deploy = |u: usize, why: &str, files: Vec<String>| {
        let unit = &units[u];
        Deploy {
            id: unit.id.clone(),
            name: unit.name.clone(),
            kind: unit.kind.clone(),
            deploy: unit.deploy.clone(),
            root: unit.root.clone(),
            why: why.into(),
            files_total: files.len(),
            files: files.into_iter().take(FILES).collect(),
        }
    };
    let mut out: Vec<Deploy> = hit
        .into_iter()
        .map(|(u, (edited, files))| deploy(u, if edited { "changed" } else { "uses" }, files))
        .chain(included.into_iter().map(|(u, files)| deploy(u, "includes", files)))
        .collect();
    let rank = |w: &str| match w {
        "changed" => 0,
        "uses" => 1,
        _ => 2,
    };
    out.sort_by(|a, b| (rank(&a.why), &a.name).cmp(&(rank(&b.why), &b.name)));
    out
}

/// The repository's own packages, by folder ("" for the root), and the local packages each one's
/// build depends on: .NET `ProjectReference`s, `package.json` dependencies on another package of
/// the repository, Cargo `path` dependencies (also through `workspace = true`).
fn local_packages(root: &Path) -> HashMap<String, Vec<String>> {
    static PROJ_REF: OnceLock<Regex> = OnceLock::new();
    static CARGO_PATH: OnceLock<Regex> = OnceLock::new();
    static CARGO_WS: OnceLock<Regex> = OnceLock::new();
    let re = |c: &'static OnceLock<Regex>, p: &str| c.get_or_init(|| Regex::new(p).expect("deploys regex"));
    let listed =
        crate::git::read(root, &["ls-files", "-z", "--", "*.csproj", "*.fsproj", "*package.json", "*Cargo.toml"])
            .unwrap_or_default();
    let files: Vec<&str> = listed
        .split('\0')
        .filter(|f| {
            let name = f.rsplit('/').next().unwrap_or(f);
            (name.ends_with(".csproj") || name.ends_with(".fsproj") || name == "package.json" || name == "Cargo.toml")
                && !f.split('/').any(|d| d == "node_modules")
        })
        .collect();
    let read = |f: &str| std::fs::read_to_string(root.join(f)).unwrap_or_default();
    let join = |dir: &str, rel: &str| crate::paths::normalize(dir, &rel.replace('\\', "/"));
    let mut out: HashMap<String, Vec<String>> = HashMap::new();
    // npm names and Cargo workspace dependencies, for the second pass.
    let mut npm: HashMap<String, String> = HashMap::new();
    let mut cargo_ws: HashMap<String, String> = HashMap::new();
    let ws_dep = Regex::new(r#"(?m)^\s*([\w-]+)\s*=\s*\{[^}\n]*\bpath\s*=\s*"([^"]+)""#).expect("regex");
    for f in &files {
        let dir = crate::paths::dir_of(f).to_string();
        if f.ends_with("package.json") {
            if let Some(name) = serde_json::from_str::<serde_json::Value>(&read(f))
                .ok()
                .and_then(|v| v["name"].as_str().map(String::from))
            {
                npm.insert(name, dir);
            }
        } else if f.ends_with("Cargo.toml") {
            let t = read(f);
            if let Some(at) = t.find("[workspace.dependencies]") {
                let section = &t[at..];
                let section = &section[..section[1..].find("\n[").map_or(section.len(), |e| e + 1)];
                for c in ws_dep.captures_iter(section) {
                    cargo_ws.insert(c[1].to_string(), join(&dir, &c[2]));
                }
            }
        }
    }
    for f in &files {
        let dir = crate::paths::dir_of(f).to_string();
        let t = read(f);
        let deps: Vec<String> = if f.ends_with("proj") {
            let r = re(&PROJ_REF, r#"<ProjectReference\s+Include\s*=\s*"([^"]+)""#);
            r.captures_iter(&t).map(|c| crate::paths::dir_of(&join(&dir, &c[1])).to_string()).collect()
        } else if f.ends_with("package.json") {
            let v: serde_json::Value = serde_json::from_str(&t).unwrap_or_default();
            ["dependencies", "devDependencies"]
                .iter()
                .filter_map(|k| v[*k].as_object())
                .flat_map(|m| m.keys())
                .filter_map(|n| npm.get(n).cloned())
                .filter(|d| *d != dir)
                .collect()
        } else {
            let path = re(&CARGO_PATH, r#"(?m)^\s*[\w-]+\s*=\s*\{[^}\n]*\bpath\s*=\s*"([^"]+)""#);
            let ws =
                re(&CARGO_WS, r"(?m)^\s*([\w-]+)\s*(?:\.workspace\s*=\s*true|=\s*\{[^}\n]*\bworkspace\s*=\s*true)");
            // Only a crate's own dependency tables, not the workspace's list.
            let own = t.find("[workspace.dependencies]").map_or(t.as_str(), |at| &t[..at]);
            path.captures_iter(own)
                .map(|c| join(&dir, &c[1]))
                .chain(ws.captures_iter(own).filter_map(|c| cargo_ws.get(&c[1]).cloned()))
                .collect()
        };
        out.entry(dir).or_default().extend(deps);
    }
    out
}

/// The package a file belongs to: the deepest package folder above it.
fn package_of<'a>(pkgs: &'a HashMap<String, Vec<String>>, path: &str) -> Option<&'a str> {
    let mut d = crate::paths::dir_of(path);
    loop {
        if let Some((k, _)) = pkgs.get_key_value(d) {
            return Some(k.as_str());
        }
        if d.is_empty() {
            return None;
        }
        d = crate::paths::dir_of(d);
    }
}

/// Every local package `pkg`'s build includes, itself too.
fn closure<'a>(pkgs: &'a HashMap<String, Vec<String>>, pkg: &'a str) -> HashSet<&'a str> {
    let mut seen: HashSet<&str> = HashSet::from([pkg]);
    let mut todo = vec![pkg];
    while let Some(p) = todo.pop() {
        for d in pkgs.get(p).into_iter().flatten() {
            if let Some((k, _)) = pkgs.get_key_value(d.as_str())
                && seen.insert(k.as_str())
            {
                todo.push(k.as_str());
            }
        }
    }
    seen
}

fn under(path: &str, root: &str) -> bool {
    path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/')
}

/// The list as text: one line per deployable, with why.
pub fn render(deploys: &[Deploy]) -> String {
    if deploys.is_empty() {
        return "The change ships in none of the deployables gittem found (services, apps, functions, jobs).".into();
    }
    let mut o =
        vec![format!("The change ships in {} deployable{}:", deploys.len(), if deploys.len() == 1 { "" } else { "s" })];
    for d in deploys {
        let how = if d.deploy.is_empty() { String::new() } else { format!(", {}", d.deploy.join(", ")) };
        let why = match d.why.as_str() {
            "changed" => "changed",
            "uses" => "uses the changed code",
            _ => "its build includes changed packages",
        };
        let more = if d.files_total > d.files.len() {
            format!(" and {} more", d.files_total - d.files.len())
        } else {
            String::new()
        };
        o.push(format!(
            "- {} ({}{how}) at `{}`: {why}: {}{more}",
            d.name,
            d.kind,
            if d.root.is_empty() { "." } else { &d.root },
            d.files.join(", ")
        ));
    }
    o.join("\n")
}

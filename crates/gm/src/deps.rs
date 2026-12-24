//! Dependencies: one inventory of every third-party package a project pins, read from its
//! lockfiles (uv, Cargo, pnpm, npm, NuGet, Go, pinned requirements), with licenses from the
//! locally installed metadata, and optionally enriched from public registries: release dates,
//! latest versions, deprecation and known vulnerabilities (deps.dev and OSV).
//!
//! Privacy: only packages that come from the public registries are ever looked up. Workspace,
//! path, git and private-registry packages (your own code) never leave the machine.
//!
//! The same inventory feeds the license check (`licenses`) and the SBOM (CycloneDX / SPDX).

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::licenses::{self, Class};

mod installed;
mod lockfiles;
mod registry;
mod sbom;

use installed::{cargo_license, go_license, home, npm_license, nuget_license, python_licenses};
use lockfiles::{pep503, purl, read_cargo, read_go, read_npm, read_nuget, read_pnpm, read_requirements, read_uv};
pub use registry::{enrich, system, urlenc};
pub use sbom::{cyclonedx, spdx};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Vuln {
    pub id: String,
    pub aliases: Vec<String>,
    pub summary: Option<String>,
    /// critical | high | moderate | low, when the advisory says.
    pub severity: Option<String>,
    /// First fixed version, when the advisory says.
    pub fixed: Option<String>,
    pub published: Option<String>,
    pub url: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Component {
    /// Package URL, e.g. `pkg:pypi/requests@2.31.0`: the component's id.
    pub purl: String,
    /// pypi | npm | cargo | golang | nuget
    pub ecosystem: &'static str,
    pub name: String,
    pub version: String,
    /// Required by one of the project's own packages (not only through another dependency).
    pub direct: bool,
    /// Only needed for development (dev/test groups, devDependencies).
    pub dev: bool,
    /// From a public registry (looked up online); false for private or unknown sources.
    pub public: bool,
    /// Lockfiles that pin it.
    pub lockfiles: Vec<String>,
    /// What a vulnerability in it exposes: `runtime` (a runtime dependency of a package outside the
    /// prototype folders: it ships), `dev` (only for development), or `prototype` (only pinned in
    /// prototype, example or demo folders).
    pub used_as: &'static str,
    /// Lockfiles where it is only a development dependency, when another lockfile uses it at runtime.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub dev_in: Vec<String>,
    /// Workspace lockfiles outside the prototype folders that pin it only for their prototype
    /// packages.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub prototype_in: Vec<String>,
    /// Names of packages that depend on it (the project's own packages included).
    pub required_by: Vec<String>,
    /// Hash from the lockfile: (algorithm, hex), e.g. ("SHA-256", "ab12…").
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hash: Option<(String, String)>,
    /// SPDX expression.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license: Option<String>,
    pub license_class: Class,
    /// Where the license came from: lockfile, installed, cargo-registry, go-modcache, nuget-cache, registry.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub license_source: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latest_published_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deprecated: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub repo: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub vulns: Vec<Vuln>,
    /// Whether an advisory lookup has answered for it: no `vulns` says nothing until one has.
    /// Written out only when it's false.
    #[serde(skip_serializing_if = "yes")]
    pub advisories_checked: bool,
    /// The same for the registry's facts (`latest`, `deprecated`).
    #[serde(skip)]
    pub registry_checked: bool,
    #[serde(skip)]
    deps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lockfile {
    pub path: String,
    pub ecosystem: &'static str,
    pub packages: usize,
    /// In a prototype, example or demo folder (`deps.prototypes` in gittem.toml).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub prototype: bool,
}

/// `[deps]` in gittem.toml.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Folders (globs, repo-relative) whose packages don't ship: prototypes, examples, demos.
    /// Default: folders named poc, prototype(s), example(s), sample(s), demo(s), sandbox,
    /// playground(s), experiment(s) or spike(s), and names starting with `poc-` or `poc_`.
    pub prototypes: Option<Vec<String>>,
}

#[derive(Deserialize, Default)]
struct ProjectFile {
    #[serde(default)]
    deps: Option<Settings>,
}

pub fn settings(root: &Path) -> Settings {
    let y = crate::config::project(root, "deps");
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.deps).unwrap_or_default()
}

/// Whether a lockfile (repo-relative) sits in a prototype folder: the configured globs match it
/// or one of its folders, else a folder has one of the usual names.
fn is_prototype(lockfile: &str, globs: Option<&globset::GlobSet>) -> bool {
    let dirs: Vec<&str> = lockfile.split('/').collect();
    let dirs = &dirs[..dirs.len().saturating_sub(1)];
    match globs {
        Some(g) => g.is_match(lockfile) || (1..=dirs.len()).any(|n| g.is_match(dirs[..n].join("/"))),
        None => dirs.iter().any(|d| {
            let d = d.to_ascii_lowercase();
            matches!(
                d.as_str(),
                "poc"
                    | "pocs"
                    | "prototype"
                    | "prototypes"
                    | "example"
                    | "examples"
                    | "sample"
                    | "samples"
                    | "demo"
                    | "demos"
                    | "sandbox"
                    | "playground"
                    | "playgrounds"
                    | "experiment"
                    | "experiments"
                    | "spike"
                    | "spikes"
            ) || d.starts_with("poc-")
                || d.starts_with("poc_")
        }),
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Enrichment {
    /// none | done | partial | offline
    pub status: String,
    pub at: Option<u64>,
    pub looked_up: usize,
    pub duration_ms: u64,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inventory {
    pub project: licenses::ProjectLicense,
    pub distribution: String,
    pub lockfiles: Vec<Lockfile>,
    /// Lockfiles found but not read yet (e.g. yarn.lock).
    pub unsupported: Vec<String>,
    pub components: Vec<Component>,
    pub findings: Vec<licenses::Finding>,
    pub summary: Summary,
    pub enrichment: Enrichment,
    pub duration_ms: u64,
}

impl Inventory {
    /// Lockfiles of a kind gittem reads that it couldn't: their packages are missing here.
    pub fn unreadable(&self) -> impl Iterator<Item = &str> {
        self.unsupported.iter().map(String::as_str).filter(|u| u.contains(UNREADABLE))
    }
}

const UNREADABLE: &str = " (unreadable: ";

#[derive(Debug, Clone, Serialize, Default)]
pub struct Summary {
    pub total: usize,
    pub direct: usize,
    pub dev: usize,
    pub by_ecosystem: BTreeMap<&'static str, usize>,
    pub by_license_class: BTreeMap<&'static str, usize>,
    pub license_known: usize,
    pub license_errors: usize,
    pub license_warnings: usize,
    pub vulnerable: usize,
    /// Vulnerable packages by what they expose: runtime, dev, prototype.
    pub vulnerable_used_as: BTreeMap<&'static str, usize>,
    pub vulns: usize,
    pub vulns_by_severity: BTreeMap<String, usize>,
    pub outdated: usize,
    pub deprecated: usize,
    /// Public packages that could be looked up. Private ones never are.
    pub public: usize,
    /// Of those, how many no advisory lookup has answered for: `vulnerable` leaves them out.
    pub advisories_unchecked: usize,
    /// The same for `outdated` and `deprecated`.
    pub registry_unchecked: usize,
}

const LOCKFILES: &[&str] = &[
    "uv.lock",
    "Cargo.lock",
    "pnpm-lock.yaml",
    "package-lock.json",
    "packages.lock.json",
    "go.sum",
    "requirements.txt",
    "requirements.lock",
];
const UNSUPPORTED: &[&str] = &[
    "yarn.lock",
    "poetry.lock",
    "Pipfile.lock",
    "Gemfile.lock",
    "composer.lock",
    "Podfile.lock",
    "pubspec.lock",
    "bun.lockb",
    "gradle.lockfile",
];

fn yes(b: &bool) -> bool {
    *b
}

/// GITTEM_OFFLINE: never look packages up, on the hub and in the commands.
pub fn offline() -> bool {
    std::env::var("GITTEM_OFFLINE").is_ok_and(|v| v == "1" || v.eq_ignore_ascii_case("true"))
}

// ---- inventory ----

fn skip_dir(name: &str) -> bool {
    matches!(
        name,
        "node_modules"
            | ".git"
            | "target"
            | ".venv"
            | "venv"
            | "dist"
            | "build"
            | "__pycache__"
            | ".next"
            | "bin"
            | "obj"
    )
}

/// Read every lockfile under `root` into one inventory (offline). `prev` carries registry facts
/// from an earlier enrichment so they survive a re-scan.
pub fn inventory(root: &Path, prev: Option<&Inventory>) -> anyhow::Result<Inventory> {
    let start = std::time::Instant::now();
    let policy = licenses::load_policy(root)?;
    let prototype_globs = settings(root).prototypes.map(|pats| {
        let mut b = globset::GlobSetBuilder::new();
        for p in pats {
            if let Ok(g) = globset::Glob::new(p.trim_end_matches('/')) {
                b.add(g);
            }
        }
        b.build().unwrap_or_else(|_| globset::GlobSet::empty())
    });
    let mut lockfiles = Vec::new();
    let mut unsupported = Vec::new();
    let mut by_purl: BTreeMap<String, Component> = BTreeMap::new();
    let cargo_src: Vec<PathBuf> = std::fs::read_dir(
        std::env::var_os("CARGO_HOME").map(PathBuf::from).unwrap_or_else(|| home().join(".cargo")).join("registry/src"),
    )
    .map(|r| r.flatten().map(|e| e.path()).collect())
    .unwrap_or_default();

    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .filter_entry(|e| !e.file_name().to_str().map(skip_dir).unwrap_or(false))
        .build();
    for entry in walker.flatten() {
        let fname = entry.file_name().to_string_lossy().to_string();
        let path = entry.path();
        let rel = path.strip_prefix(root).unwrap_or(path).to_string_lossy().to_string();
        if UNSUPPORTED.contains(&fname.as_str()) {
            unsupported.push(rel);
            continue;
        }
        let is_req = fname.starts_with("requirements") && fname.ends_with(".txt");
        if !LOCKFILES.contains(&fname.as_str()) && !is_req {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(path) else { continue };
        let dir = path.parent().unwrap_or(root);
        let (eco, raws) = match fname.as_str() {
            "uv.lock" => ("pypi", read_uv(&text)),
            "Cargo.lock" => ("cargo", read_cargo(&text)),
            "pnpm-lock.yaml" => ("npm", read_pnpm(&text)),
            "package-lock.json" => ("npm", read_npm(&text)),
            "packages.lock.json" => ("nuget", read_nuget(&text)),
            "go.sum" => ("golang", Ok(read_go(&text, std::fs::read_to_string(dir.join("go.mod")).ok().as_deref()))),
            _ => ("pypi", Ok(read_requirements(&text))),
        };
        let raws = match raws {
            Ok(r) => r,
            Err(e) => {
                unsupported.push(format!("{rel}{UNREADABLE}{e})"));
                continue;
            }
        };
        if raws.is_empty() && is_req {
            continue;
        }
        let mut py: HashMap<String, String> = HashMap::new();
        if eco == "pypi" {
            python_licenses(dir, &mut py);
            python_licenses(root, &mut py);
        }
        let prototype = is_prototype(&rel, prototype_globs.as_ref());
        lockfiles.push(Lockfile { path: rel.clone(), ecosystem: eco, packages: raws.len(), prototype });
        let names_here: HashMap<String, String> =
            raws.iter().map(|r| (norm_name(r.eco, &r.name), purl(r.eco, &r.name, &r.version))).collect();
        for r in raws {
            let id = purl(r.eco, &r.name, &r.version);
            let mut lic = r.license.as_deref().and_then(licenses::normalize).map(|l| (l, "lockfile"));
            if lic.is_none() {
                lic = match r.eco {
                    "pypi" => py.get(&format!("{}@{}", pep503(&r.name), r.version)).cloned().map(|l| (l, "installed")),
                    "npm" => npm_license(dir, &r.name, &r.version)
                        .or_else(|| npm_license(root, &r.name, &r.version))
                        .map(|l| (l, "installed")),
                    "cargo" => cargo_license(&cargo_src, &r.name, &r.version).map(|l| (l, "cargo-registry")),
                    "golang" => go_license(&r.name, &r.version).map(|l| (l, "go-modcache")),
                    "nuget" => nuget_license(&r.name, &r.version).map(|l| (l, "nuget-cache")),
                    _ => None,
                };
            }
            let deps: Vec<String> =
                r.deps.iter().filter_map(|d| names_here.get(&norm_name(r.eco, d)).cloned()).collect();
            let c = by_purl.entry(id.clone()).or_insert_with(|| Component {
                purl: id.clone(),
                ecosystem: r.eco,
                name: r.name.clone(),
                version: r.version.clone(),
                direct: false,
                dev: true,
                public: r.public,
                advisories_checked: false,
                registry_checked: false,
                lockfiles: vec![],
                used_as: "prototype",
                dev_in: vec![],
                prototype_in: vec![],
                required_by: vec![],
                hash: r.hash.clone(),
                license: None,
                license_class: Class::Unknown,
                license_source: None,
                published_at: None,
                latest: None,
                latest_published_at: None,
                deprecated: None,
                repo: None,
                vulns: vec![],
                deps: vec![],
            });
            c.direct |= r.direct;
            c.dev &= r.dev;
            c.public |= r.public;
            c.lockfiles.push(rel.clone());
            if r.dev {
                c.dev_in.push(rel.clone());
            }
            // A workspace lockfile at the root also pins what only its prototype packages use.
            let lock_dir = rel.rsplit_once('/').map_or("", |(d, _)| d);
            let only_prototypes = !r.importers.is_empty()
                && r.importers.iter().all(|i| {
                    let folder = [lock_dir, i.trim_start_matches("./")]
                        .iter()
                        .filter(|p| !p.is_empty() && **p != ".")
                        .copied()
                        .collect::<Vec<_>>()
                        .join("/");
                    !folder.is_empty() && is_prototype(&format!("{folder}/package.json"), prototype_globs.as_ref())
                });
            if only_prototypes && !prototype {
                c.prototype_in.push(rel.clone());
            }
            if !prototype && !only_prototypes {
                c.used_as = match (c.used_as, r.dev) {
                    ("runtime", _) | (_, false) => "runtime",
                    _ => "dev",
                };
            }
            if c.license.is_none()
                && let Some((l, src)) = lic
            {
                c.license_class = licenses::classify(&l);
                c.license = Some(l);
                c.license_source = Some(src.into());
            }
            for d in deps {
                if !c.deps.contains(&d) {
                    c.deps.push(d);
                }
            }
            if r.direct && !c.required_by.iter().any(|x| x == "(project)") {
                c.required_by.insert(0, "(project)".into());
            }
        }
    }
    // Reverse edges: who requires what.
    let edges: Vec<(String, String)> =
        by_purl.values().flat_map(|c| c.deps.iter().map(move |d| (d.clone(), c.name.clone()))).collect();
    for (child, parent) in edges {
        if let Some(c) = by_purl.get_mut(&child)
            && !c.required_by.contains(&parent)
        {
            c.required_by.push(parent);
        }
    }
    let mut components: Vec<Component> = by_purl.into_values().collect();
    for c in &mut components {
        // Only worth saying when it differs between lockfiles: `dev` covers the rest.
        if c.dev || c.dev_in.is_empty() {
            c.dev_in.clear();
        }
    }
    let mut enrichment = Enrichment { status: "none".into(), ..Default::default() };
    if let Some(p) = prev {
        let old: HashMap<&str, &Component> = p.components.iter().map(|c| (c.purl.as_str(), c)).collect();
        for c in &mut components {
            if let Some(o) = old.get(c.purl.as_str()) {
                copy_registry_facts(c, o);
            }
        }
        enrichment = p.enrichment.clone();
    }
    let project = licenses::project_license(root, &policy);
    let mut inv = Inventory {
        distribution: policy.distribution.clone().unwrap_or_else(|| "distributed".into()),
        project,
        lockfiles,
        unsupported,
        components,
        findings: vec![],
        summary: Summary::default(),
        enrichment,
        duration_ms: 0,
    };
    inv.recheck(&policy);
    inv.duration_ms = start.elapsed().as_millis() as u64;
    Ok(inv)
}

fn norm_name(eco: &str, n: &str) -> String {
    if eco == "pypi" {
        pep503(n)
    } else if eco == "nuget" {
        n.to_ascii_lowercase()
    } else {
        n.to_string()
    }
}

/// What a registry lookup learned about one component: kept across re-scans and restarts.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Facts {
    pub purl: String,
    pub published_at: Option<String>,
    pub latest: Option<String>,
    pub latest_published_at: Option<String>,
    pub deprecated: Option<String>,
    pub repo: Option<String>,
    #[serde(default)]
    pub vulns: Vec<Vuln>,
    /// Only when the license came from the registry.
    pub license: Option<String>,
    /// Absent in files written before gm kept it: a lookup that finished answered for every package.
    #[serde(default)]
    pub advisories_checked: Option<bool>,
    #[serde(default)]
    pub registry_checked: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct FactsFile {
    pub enrichment: Enrichment,
    pub facts: Vec<Facts>,
}

impl Inventory {
    pub fn facts(&self) -> FactsFile {
        FactsFile {
            enrichment: self.enrichment.clone(),
            facts: self
                .components
                .iter()
                .filter(|c| c.public)
                .map(|c| Facts {
                    purl: c.purl.clone(),
                    published_at: c.published_at.clone(),
                    latest: c.latest.clone(),
                    latest_published_at: c.latest_published_at.clone(),
                    deprecated: c.deprecated.clone(),
                    repo: c.repo.clone(),
                    vulns: c.vulns.clone(),
                    license: c.license.clone().filter(|_| c.license_source.as_deref() == Some("registry")),
                    advisories_checked: Some(c.advisories_checked),
                    registry_checked: Some(c.registry_checked),
                })
                .collect(),
        }
    }

    /// Put registry facts from an earlier lookup back on a fresh scan.
    pub fn apply_facts(&mut self, f: &FactsFile, policy: &licenses::Policy) {
        let by: HashMap<&str, &Facts> = f.facts.iter().map(|x| (x.purl.as_str(), x)).collect();
        for c in &mut self.components {
            if let Some(x) = by.get(c.purl.as_str()) {
                c.published_at = x.published_at.clone();
                c.latest = x.latest.clone();
                c.latest_published_at = x.latest_published_at.clone();
                c.deprecated = x.deprecated.clone();
                c.repo = x.repo.clone();
                c.vulns = x.vulns.clone();
                let done = f.enrichment.status == "done";
                c.advisories_checked = x.advisories_checked.unwrap_or(done);
                c.registry_checked = x.registry_checked.unwrap_or(done);
                if c.license.is_none()
                    && let Some(l) = &x.license
                {
                    c.license_class = licenses::classify(l);
                    c.license = Some(l.clone());
                    c.license_source = Some("registry".into());
                }
            }
        }
        self.enrichment = f.enrichment.clone();
        self.recheck(policy);
    }
}

fn copy_registry_facts(c: &mut Component, o: &Component) {
    c.published_at = o.published_at.clone();
    c.latest = o.latest.clone();
    c.latest_published_at = o.latest_published_at.clone();
    c.deprecated = o.deprecated.clone();
    c.repo = o.repo.clone();
    c.vulns = o.vulns.clone();
    c.advisories_checked = o.advisories_checked;
    c.registry_checked = o.registry_checked;
    if c.license.is_none() && o.license.is_some() {
        c.license = o.license.clone();
        c.license_class = o.license_class;
        c.license_source = o.license_source.clone();
    }
}

impl Inventory {
    /// Re-run the license check and the summary (after a scan or an enrichment).
    pub fn recheck(&mut self, policy: &licenses::Policy) {
        let deps: Vec<licenses::Dep> = self
            .components
            .iter()
            .map(|c| licenses::Dep {
                purl: &c.purl,
                name: &c.name,
                version: &c.version,
                license: c.license.as_deref(),
                dev: c.dev,
            })
            .collect();
        self.findings = licenses::check(&self.project, policy, &deps);
        let mut s = Summary { total: self.components.len(), ..Default::default() };
        for c in &self.components {
            s.direct += c.direct as usize;
            s.dev += c.dev as usize;
            *s.by_ecosystem.entry(c.ecosystem).or_default() += 1;
            s.license_known += c.license.is_some() as usize;
            if !c.vulns.is_empty() {
                s.vulnerable += 1;
                *s.vulnerable_used_as.entry(c.used_as).or_default() += 1;
                s.vulns += c.vulns.len();
                for v in &c.vulns {
                    *s.vulns_by_severity.entry(v.severity.clone().unwrap_or_else(|| "unknown".into())).or_default() +=
                        1;
                }
            }
            s.outdated += c.latest.as_ref().is_some_and(|l| *l != c.version) as usize;
            s.deprecated += c.deprecated.is_some() as usize;
            if c.public {
                s.public += 1;
                s.advisories_unchecked += !c.advisories_checked as usize;
                s.registry_unchecked += !c.registry_checked as usize;
            }
        }
        s.by_license_class = licenses::class_counts(self.components.iter().map(|c| c.license.as_deref()));
        s.license_errors = self.findings.iter().filter(|f| f.severity == "error").count();
        s.license_warnings = self.findings.iter().filter(|f| f.severity == "warning").count();
        self.summary = s;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lockfile under a prototype folder doesn't ship; dev-only pins are dev; the rest is runtime.
    /// `deps.prototypes` replaces the folder names gittem guesses.
    #[test]
    fn pins_say_what_they_expose() {
        let t = std::env::temp_dir().join(format!("gm-deps-use-{}", uuid::Uuid::new_v4().simple()));
        let lock = |deps: &[(&str, &str, bool)]| {
            let mut pkgs = serde_json::json!({ "": { "dependencies": {}, "devDependencies": {} } });
            for (n, v, dev) in deps {
                pkgs[""][if *dev { "devDependencies" } else { "dependencies" }][*n] = serde_json::json!(v);
                pkgs[format!("node_modules/{n}")] = serde_json::json!({ "version": v, "dev": dev, "license": "MIT" });
            }
            serde_json::json!({ "lockfileVersion": 3, "packages": pkgs }).to_string()
        };
        let w = |p: &str, s: &str| {
            let f = t.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, s).unwrap();
        };
        w("web/package-lock.json", &lock(&[("left-pad", "1.0.0", false), ("bundler-x", "2.0.0", true)]));
        w("tools/cli/package-lock.json", &lock(&[("bundler-x", "2.0.0", false)]));
        w("POC/pricing-v2/package-lock.json", &lock(&[("bundler-x", "3.0.0", false), ("chart-y", "1.0.0", false)]));
        w("labs/try-z/package-lock.json", &lock(&[("chart-y", "1.0.0", true)]));
        let inv = inventory(&t, None).unwrap();
        let get = |n: &str, v: &str| inv.components.iter().find(|c| c.name == n && c.version == v).unwrap();
        assert_eq!(get("left-pad", "1.0.0").used_as, "runtime");
        let bx = get("bundler-x", "2.0.0");
        assert_eq!((bx.used_as, bx.dev_in.clone()), ("runtime", vec!["web/package-lock.json".to_string()]));
        assert_eq!(get("bundler-x", "3.0.0").used_as, "prototype");
        // labs/ isn't a prototype folder by name: a dev pin there is dev.
        assert_eq!(get("chart-y", "1.0.0").used_as, "dev");
        assert!(inv.lockfiles.iter().any(|l| l.path == "POC/pricing-v2/package-lock.json" && l.prototype));

        w(".gittem/project.yaml", "deps:\n  prototypes: [labs/*]\n");
        let inv = inventory(&t, None).unwrap();
        let get = |n: &str, v: &str| inv.components.iter().find(|c| c.name == n && c.version == v).unwrap();
        assert_eq!(get("bundler-x", "3.0.0").used_as, "runtime", "set, the setting replaces the guessed names");
        assert_eq!(get("chart-y", "1.0.0").used_as, "runtime");
        w(".gittem/project.yaml", "deps:\n  prototypes: [labs/*, POC]\n");
        let inv = inventory(&t, None).unwrap();
        assert_eq!(inv.components.iter().find(|c| c.name == "chart-y").unwrap().used_as, "prototype");
        std::fs::remove_dir_all(&t).ok();
    }

    /// "No vulnerabilities" and "nobody looked" are told apart, also for a package added since the
    /// last lookup and for facts saved before gm kept that.
    #[test]
    fn packages_nobody_looked_up_are_counted() {
        let t = std::env::temp_dir().join(format!("gm-deps-unlooked-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&t).unwrap();
        let lock = |names: &[&str]| {
            let mut pkgs = serde_json::json!({ "": { "dependencies": {} } });
            for n in names {
                pkgs[""]["dependencies"][*n] = serde_json::json!("1.0.0");
                pkgs[format!("node_modules/{n}")] = serde_json::json!({ "version": "1.0.0", "resolved": format!("https://registry.npmjs.org/{n}/-/{n}-1.0.0.tgz") });
            }
            let text = serde_json::json!({ "lockfileVersion": 3, "packages": pkgs }).to_string();
            std::fs::write(t.join("package-lock.json"), text).unwrap();
            inventory(&t, None).unwrap()
        };
        let unchecked =
            |i: &Inventory| (i.summary.public, i.summary.advisories_unchecked, i.summary.registry_unchecked);
        let policy = licenses::Policy::default();

        let mut inv = lock(&["left-pad", "chart-y"]);
        assert_eq!(unchecked(&inv), (2, 2, 2));
        assert_eq!(serde_json::to_value(&inv.components[0]).unwrap()["advisories_checked"], false);

        // The advisory lookup answered for both, the registry for one.
        inv.enrichment.status = "partial".into();
        inv.components.iter_mut().for_each(|c| c.advisories_checked = true);
        inv.components[0].registry_checked = true;
        inv.recheck(&policy);
        assert_eq!(unchecked(&inv), (2, 0, 1));
        assert!(serde_json::to_value(&inv.components[0]).unwrap().get("advisories_checked").is_none());

        // A package added since then has no answer yet; the others keep theirs.
        let mut facts = inv.facts();
        let mut later = lock(&["left-pad", "chart-y", "color-z"]);
        later.apply_facts(&facts, &policy);
        assert_eq!(unchecked(&later), (3, 1, 2));

        // Saved by an older gm: only a lookup that finished answered for every package.
        for f in &mut facts.facts {
            (f.advisories_checked, f.registry_checked) = (None, None);
        }
        for (status, left) in [("done", 0), ("partial", 2)] {
            facts.enrichment.status = status.into();
            let mut old = lock(&["left-pad", "chart-y"]);
            old.apply_facts(&facts, &policy);
            assert_eq!(unchecked(&old), (2, left, left), "{status}");
        }
        std::fs::remove_dir_all(&t).ok();
    }

    /// A pnpm workspace pins every package's dependencies in the root lockfile: what only its
    /// prototype packages use, directly or not, doesn't ship.
    #[test]
    fn a_workspace_root_lockfile_knows_its_prototype_packages() {
        let t = std::env::temp_dir().join(format!("gm-deps-ws-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&t).unwrap();
        let lock = "lockfileVersion: '9.0'\nimporters:\n  .:\n    devDependencies:\n      lint-q:\n        specifier: ^1\n        version: 1.0.0\n  apps/shop:\n    dependencies:\n      left-pad:\n        specifier: ^1\n        version: 1.0.0\n  examples/demo:\n    dependencies:\n      chart-y:\n        specifier: ^2\n        version: 2.0.0(left-pad@1.0.0)\n      left-pad:\n        specifier: ^1\n        version: 1.0.0\npackages:\n  lint-q@1.0.0:\n    resolution: {integrity: sha512-AAAA}\n  left-pad@1.0.0:\n    resolution: {integrity: sha512-AAAA}\n  chart-y@2.0.0:\n    resolution: {integrity: sha512-AAAA}\n  color-z@3.0.0:\n    resolution: {integrity: sha512-AAAA}\nsnapshots:\n  lint-q@1.0.0: {}\n  left-pad@1.0.0: {}\n  chart-y@2.0.0(left-pad@1.0.0):\n    dependencies:\n      color-z: 3.0.0\n  color-z@3.0.0: {}\n";
        std::fs::write(t.join("pnpm-lock.yaml"), lock).unwrap();
        let inv = inventory(&t, None).unwrap();
        let used = |n: &str| inv.components.iter().find(|c| c.name == n).unwrap().used_as;
        assert_eq!(used("left-pad"), "runtime", "a shipping package uses it too");
        assert_eq!(used("chart-y"), "prototype");
        assert_eq!(used("color-z"), "prototype", "only through a prototype's dependency");
        let chart = inv.components.iter().find(|c| c.name == "chart-y").unwrap();
        assert_eq!(chart.prototype_in, ["pnpm-lock.yaml"]);
        assert_eq!(used("lint-q"), "dev");
        std::fs::remove_dir_all(&t).ok();
    }
}

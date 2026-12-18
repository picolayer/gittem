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
    #[serde(skip)]
    deps: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Lockfile {
    pub path: String,
    pub ecosystem: &'static str,
    pub packages: usize,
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
    pub vulns: usize,
    pub vulns_by_severity: BTreeMap<String, usize>,
    pub outdated: usize,
    pub deprecated: usize,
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
                unsupported.push(format!("{rel} (unreadable: {e})"));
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
        lockfiles.push(Lockfile { path: rel.clone(), ecosystem: eco, packages: raws.len() });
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
                lockfiles: vec![],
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
                s.vulns += c.vulns.len();
                for v in &c.vulns {
                    *s.vulns_by_severity.entry(v.severity.clone().unwrap_or_else(|| "unknown".into())).or_default() +=
                        1;
                }
            }
            s.outdated += c.latest.as_ref().is_some_and(|l| *l != c.version) as usize;
            s.deprecated += c.deprecated.is_some() as usize;
        }
        s.by_license_class = licenses::class_counts(self.components.iter().map(|c| c.license.as_deref()));
        s.license_errors = self.findings.iter().filter(|f| f.severity == "error").count();
        s.license_warnings = self.findings.iter().filter(|f| f.severity == "warning").count();
        self.summary = s;
    }
}

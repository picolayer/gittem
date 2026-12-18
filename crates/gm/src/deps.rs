//! Dependencies: one inventory of every third-party package a project pins, read from its
//! lockfiles (uv, Cargo, pnpm, npm, NuGet, Go, pinned requirements), with licenses from the
//! locally installed metadata, and optionally enriched from public registries: release dates,
//! latest versions, deprecation and known vulnerabilities (deps.dev and OSV).
//!
//! Privacy: only packages that come from the public registries are ever looked up. Workspace,
//! path, git and private-registry packages (your own code) never leave the machine.
//!
//! The same inventory feeds the license check (`licenses`) and the SBOM (CycloneDX / SPDX).

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::licenses::{self, Class};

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

// ---- collect ----

struct Raw {
    eco: &'static str,
    name: String,
    version: String,
    public: bool,
    direct: bool,
    dev: bool,
    hash: Option<(String, String)>,
    license: Option<String>,
    deps: Vec<String>,
}

/// PEP 503 name normalization.
fn pep503(n: &str) -> String {
    let mut out = String::new();
    let mut sep = false;
    for c in n.chars() {
        if c == '-' || c == '_' || c == '.' {
            sep = true;
        } else {
            if sep && !out.is_empty() {
                out.push('-');
            }
            sep = false;
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn purl(eco: &str, name: &str, version: &str) -> String {
    let n = match eco {
        "npm" => name.replacen('@', "%40", 1),
        "pypi" => pep503(name),
        _ => name.to_string(),
    };
    format!("pkg:{eco}/{n}@{version}")
}

fn b64_hex(s: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(s.trim()).ok()?;
    Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn sri_hash(integrity: &str) -> Option<(String, String)> {
    let (alg, b) = integrity.split_once('-')?;
    let alg = match alg {
        "sha512" => "SHA-512",
        "sha256" => "SHA-256",
        "sha1" => "SHA-1",
        _ => return None,
    };
    Some((alg.into(), b64_hex(b)?))
}

fn read_uv(text: &str) -> anyhow::Result<Vec<Raw>> {
    let t: toml::Table = text.parse()?;
    let pkgs = t.get("package").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    let mut local: BTreeSet<String> = BTreeSet::new();
    let mut prod: BTreeSet<String> = BTreeSet::new();
    let mut dev: BTreeSet<String> = BTreeSet::new();
    let names = |v: Option<&toml::Value>| -> Vec<String> {
        v.and_then(|a| a.as_array())
            .map(|a| a.iter().filter_map(|d| d.get("name").and_then(|n| n.as_str()).map(pep503)).collect())
            .unwrap_or_default()
    };
    for p in &pkgs {
        let src = p.get("source");
        let is_local = src.is_some_and(|s| {
            s.get("editable").is_some()
                || s.get("virtual").is_some()
                || s.get("workspace").is_some()
                || s.get("directory").is_some()
                || s.get("path").is_some()
        });
        if is_local {
            local.insert(pep503(p.get("name").and_then(|n| n.as_str()).unwrap_or("")));
            prod.extend(names(p.get("dependencies")));
            if let Some(groups) = p.get("optional-dependencies").and_then(|o| o.as_table()) {
                for g in groups.values() {
                    prod.extend(names(Some(g)));
                }
            }
            if let Some(groups) = p.get("dev-dependencies").and_then(|o| o.as_table()) {
                for g in groups.values() {
                    dev.extend(names(Some(g)));
                }
            }
        }
    }
    let mut out = Vec::new();
    for p in &pkgs {
        let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
        let n = pep503(&name);
        if local.contains(&n) {
            continue;
        }
        let Some(version) = p.get("version").and_then(|v| v.as_str()) else { continue };
        let src = p.get("source");
        let registry = src.and_then(|s| s.get("registry")).and_then(|r| r.as_str());
        let public = registry.is_some_and(|r| r.contains("pypi.org"));
        let hash = p
            .get("sdist")
            .and_then(|s| s.get("hash"))
            .or_else(|| p.get("wheels").and_then(|w| w.as_array()).and_then(|w| w.first()).and_then(|w| w.get("hash")))
            .and_then(|h| h.as_str())
            .and_then(|h| h.strip_prefix("sha256:"))
            .map(|h| ("SHA-256".to_string(), h.to_string()));
        let mut deps = names(p.get("dependencies"));
        if let Some(groups) = p.get("optional-dependencies").and_then(|o| o.as_table()) {
            for g in groups.values() {
                deps.extend(names(Some(g)));
            }
        }
        out.push(Raw {
            eco: "pypi",
            direct: prod.contains(&n) || dev.contains(&n),
            dev: dev.contains(&n) && !prod.contains(&n),
            name,
            version: version.into(),
            public,
            hash,
            license: None,
            deps,
        });
    }
    // Dev-only: reachable from dev roots but not from production roots.
    mark_dev(&mut out, &prod, &dev, pep503);
    Ok(out)
}

/// A package is dev-only when it is reachable from the dev roots and not from the production roots.
fn mark_dev(out: &mut [Raw], prod: &BTreeSet<String>, dev: &BTreeSet<String>, norm: fn(&str) -> String) {
    let idx: HashMap<String, usize> = out.iter().enumerate().map(|(i, r)| (norm(&r.name), i)).collect();
    let reach = |roots: &BTreeSet<String>| -> BTreeSet<usize> {
        let mut seen = BTreeSet::new();
        let mut stack: Vec<usize> = roots.iter().filter_map(|r| idx.get(r).copied()).collect();
        while let Some(i) = stack.pop() {
            if seen.insert(i) {
                stack.extend(out[i].deps.iter().filter_map(|d| idx.get(&norm(d)).copied()));
            }
        }
        seen
    };
    let p = reach(prod);
    let d = reach(dev);
    for (i, r) in out.iter_mut().enumerate() {
        r.dev = d.contains(&i) && !p.contains(&i);
    }
}

fn read_cargo(text: &str) -> anyhow::Result<Vec<Raw>> {
    let t: toml::Table = text.parse()?;
    let pkgs = t.get("package").and_then(|p| p.as_array()).cloned().unwrap_or_default();
    let dep_names = |p: &toml::Value| -> Vec<String> {
        p.get("dependencies")
            .and_then(|d| d.as_array())
            .map(|a| {
                a.iter().filter_map(|d| d.as_str()).map(|d| d.split(' ').next().unwrap_or(d).to_string()).collect()
            })
            .unwrap_or_default()
    };
    let mut direct: BTreeSet<String> = BTreeSet::new();
    for p in pkgs.iter().filter(|p| p.get("source").is_none()) {
        direct.extend(dep_names(p));
    }
    let mut out = Vec::new();
    for p in pkgs.iter().filter(|p| p.get("source").is_some()) {
        let name = p.get("name").and_then(|n| n.as_str()).unwrap_or("").to_string();
        let version = p.get("version").and_then(|v| v.as_str()).unwrap_or("").to_string();
        let source = p.get("source").and_then(|s| s.as_str()).unwrap_or("");
        let public = source.contains("github.com/rust-lang/crates.io-index")
            || source.starts_with("sparse+https://index.crates.io");
        let hash = p.get("checksum").and_then(|c| c.as_str()).map(|c| ("SHA-256".to_string(), c.to_string()));
        out.push(Raw {
            eco: "cargo",
            direct: direct.contains(&name),
            dev: false,
            name,
            version,
            public,
            hash,
            license: None,
            deps: dep_names(p),
        });
    }
    Ok(out)
}

/// pnpm keys: `name@version` (v9), `/name@version` (v6), with peer suffixes `(react@18…)`.
fn pnpm_key(k: &str) -> Option<(String, String)> {
    let k = k.trim_start_matches('/');
    let k = k.split('(').next().unwrap_or(k);
    let at = k[1..].find('@')? + 1;
    Some((k[..at].to_string(), k[at + 1..].to_string()))
}

fn read_pnpm(text: &str) -> anyhow::Result<Vec<Raw>> {
    let v: serde_yaml_ng::Value = serde_yaml_ng::from_str(text)?;
    let mut prod: BTreeSet<String> = BTreeSet::new();
    let mut dev: BTreeSet<String> = BTreeSet::new();
    let mut root_keys: Vec<(String, String, bool)> = Vec::new();
    let importers = v.get("importers").and_then(|i| i.as_mapping()).cloned();
    let roots: Vec<serde_yaml_ng::Value> = match importers {
        Some(m) => m.values().cloned().collect(),
        None => vec![v.clone()],
    };
    for imp in roots {
        for (field, is_dev) in [("dependencies", false), ("optionalDependencies", false), ("devDependencies", true)] {
            if let Some(m) = imp.get(field).and_then(|d| d.as_mapping()) {
                for (name, spec) in m {
                    let name = name.as_str().unwrap_or("").to_string();
                    let ver = spec.get("version").and_then(|x| x.as_str()).or_else(|| spec.as_str()).unwrap_or("");
                    if ver.starts_with("link:") || ver.starts_with("file:") || ver.starts_with("workspace:") {
                        continue;
                    }
                    let ver = ver.split('(').next().unwrap_or(ver).to_string();
                    if is_dev {
                        dev.insert(name.clone())
                    } else {
                        prod.insert(name.clone())
                    };
                    root_keys.push((name, ver, is_dev));
                }
            }
        }
    }
    let graph =
        v.get("snapshots").or_else(|| v.get("packages")).and_then(|p| p.as_mapping()).cloned().unwrap_or_default();
    let mut deps_of: HashMap<String, Vec<String>> = HashMap::new();
    for (k, body) in &graph {
        let Some((n, ver)) = k.as_str().and_then(pnpm_key) else { continue };
        let mut ds = Vec::new();
        for field in ["dependencies", "optionalDependencies"] {
            if let Some(m) = body.get(field).and_then(|d| d.as_mapping()) {
                ds.extend(m.keys().filter_map(|x| x.as_str().map(String::from)));
            }
        }
        deps_of.entry(format!("{n}@{ver}")).or_default().extend(ds);
    }
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(pk) = v.get("packages").and_then(|p| p.as_mapping()) {
        for (k, body) in pk {
            let Some((name, version)) = k.as_str().and_then(pnpm_key) else { continue };
            if !seen.insert(format!("{name}@{version}")) {
                continue;
            }
            let res = body.get("resolution");
            let integrity = res.and_then(|r| r.get("integrity")).and_then(|i| i.as_str());
            let public = integrity.is_some() && res.and_then(|r| r.get("tarball")).is_none();
            let deps = deps_of.get(&format!("{name}@{version}")).cloned().unwrap_or_default();
            out.push(Raw {
                eco: "npm",
                direct: root_keys.iter().any(|(n, v, _)| *n == name && *v == version),
                dev: false,
                name,
                version,
                public,
                hash: integrity.and_then(sri_hash),
                license: None,
                deps,
            });
        }
    }
    mark_dev(&mut out, &prod, &dev, |s| s.to_string());
    Ok(out)
}

fn read_npm(text: &str) -> anyhow::Result<Vec<Raw>> {
    let v: Value = serde_json::from_str(text)?;
    let root = &v["packages"][""];
    let names =
        |o: &Value| -> BTreeSet<String> { o.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default() };
    let mut prod = names(&root["dependencies"]);
    prod.extend(names(&root["optionalDependencies"]));
    let devs = names(&root["devDependencies"]);
    let mut out = Vec::new();
    for (path, p) in v["packages"].as_object().into_iter().flatten() {
        let Some(name) = path.rsplit_once("node_modules/").map(|(_, n)| n.to_string()) else { continue };
        if p["link"] == true {
            continue;
        }
        let Some(version) = p["version"].as_str() else { continue };
        let resolved = p["resolved"].as_str().unwrap_or("");
        let top = path == &format!("node_modules/{name}");
        out.push(Raw {
            eco: "npm",
            direct: top && (prod.contains(&name) || devs.contains(&name)),
            dev: p["dev"] == true,
            public: resolved.starts_with("https://registry.npmjs.org/"),
            hash: p["integrity"].as_str().and_then(sri_hash),
            license: p["license"].as_str().map(String::from),
            deps: names(&p["dependencies"]).into_iter().collect(),
            name,
            version: version.into(),
        });
    }
    Ok(out)
}

fn read_nuget(text: &str) -> anyhow::Result<Vec<Raw>> {
    let v: Value = serde_json::from_str(text)?;
    let mut out: BTreeMap<String, Raw> = BTreeMap::new();
    for (_fw, pkgs) in v["dependencies"].as_object().into_iter().flatten() {
        for (name, p) in pkgs.as_object().into_iter().flatten() {
            let kind = p["type"].as_str().unwrap_or("");
            if kind == "Project" {
                continue;
            }
            let Some(version) = p["resolved"].as_str() else { continue };
            let e = out.entry(format!("{name}@{version}")).or_insert_with(|| Raw {
                eco: "nuget",
                name: name.clone(),
                version: version.into(),
                public: true,
                direct: false,
                dev: false,
                hash: p["contentHash"].as_str().and_then(b64_hex).map(|h| ("SHA-512".into(), h)),
                license: None,
                deps: p["dependencies"].as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default(),
            });
            e.direct |= kind == "Direct";
        }
    }
    Ok(out.into_values().collect())
}

fn read_go(sum: &str, gomod: Option<&str>) -> Vec<Raw> {
    let mut direct = BTreeSet::new();
    if let Some(m) = gomod {
        let mut in_req = false;
        for line in m.lines() {
            let l = line.trim();
            if l.starts_with("require (") {
                in_req = true;
                continue;
            }
            if in_req && l == ")" {
                in_req = false;
                continue;
            }
            let body = if in_req { Some(l) } else { l.strip_prefix("require ") };
            if let Some(b) = body {
                if !b.contains("// indirect") {
                    if let Some(n) = b.split_whitespace().next() {
                        direct.insert(n.to_string());
                    }
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for line in sum.lines() {
        let mut it = line.split_whitespace();
        let (Some(m), Some(v)) = (it.next(), it.next()) else { continue };
        if v.ends_with("/go.mod") || !seen.insert((m.to_string(), v.to_string())) {
            continue;
        }
        out.push(Raw {
            eco: "golang",
            direct: direct.contains(m),
            dev: false,
            name: m.into(),
            version: v.into(),
            public: true,
            hash: None,
            license: None,
            deps: vec![],
        });
    }
    out
}

fn read_requirements(text: &str) -> Vec<Raw> {
    let mut out = Vec::new();
    for line in text.lines() {
        let l = line.split('#').next().unwrap_or("").trim();
        if l.starts_with('-') || l.contains("://") || l.contains(" @ ") {
            continue;
        }
        let l = l.split(';').next().unwrap_or("").trim();
        if let Some((n, v)) = l.split_once("==") {
            let n = n.split('[').next().unwrap_or(n).trim();
            let v = v.split(|c: char| c.is_whitespace() || c == ',').next().unwrap_or("").trim();
            if !n.is_empty() && !v.is_empty() {
                out.push(Raw {
                    eco: "pypi",
                    name: n.into(),
                    version: v.into(),
                    public: true,
                    direct: true,
                    dev: false,
                    hash: None,
                    license: None,
                    deps: vec![],
                });
            }
        }
    }
    out
}

// ---- local license metadata ----

fn python_licenses(dir: &Path, into: &mut HashMap<String, String>) {
    for venv in [".venv", "venv"] {
        let lib = dir.join(venv).join("lib");
        let Ok(pys) = std::fs::read_dir(&lib) else { continue };
        for py in pys.flatten() {
            let sp = py.path().join("site-packages");
            let Ok(entries) = std::fs::read_dir(&sp) else { continue };
            for e in entries.flatten() {
                let f = e.file_name().to_string_lossy().to_string();
                let Some(stem) = f.strip_suffix(".dist-info") else { continue };
                let Some((name, version)) = stem.rsplit_once('-') else { continue };
                let Ok(meta) = std::fs::read_to_string(e.path().join("METADATA")) else { continue };
                if let Some(l) = python_metadata_license(&meta, &e.path()) {
                    into.insert(format!("{}@{version}", pep503(name)), l);
                }
            }
        }
    }
}

fn python_metadata_license(meta: &str, dist_info: &Path) -> Option<String> {
    let header = meta.split("\n\n").next().unwrap_or(meta);
    let field = |k: &str| header.lines().find_map(|l| l.strip_prefix(k)).map(|s| s.trim().to_string());
    if let Some(l) = field("License-Expression:").and_then(|l| licenses::normalize(&l)) {
        return Some(l);
    }
    let classifiers: Vec<String> = header
        .lines()
        .filter_map(|l| l.strip_prefix("Classifier: License :: "))
        .filter_map(|c| licenses::normalize(&format!("License :: {c}")))
        .collect();
    if let Some(l) = field("License:").filter(|l| l.len() < 100).and_then(|l| licenses::normalize(&l)) {
        return Some(l);
    }
    if !classifiers.is_empty() {
        let mut c = classifiers;
        c.dedup();
        return Some(c.join(" OR "));
    }
    // License-File: in the dist-info's licenses/ dir, or a free-text License: field.
    for lf in header.lines().filter_map(|l| l.strip_prefix("License-File:")) {
        let lf = lf.trim();
        for p in [dist_info.join("licenses").join(lf), dist_info.join(lf)] {
            if let Some(l) = std::fs::read_to_string(&p).ok().and_then(|t| licenses::detect_text(&t)) {
                return Some(l);
            }
        }
    }
    field("License:").and_then(|l| licenses::normalize(&l))
}

fn npm_license(dir: &Path, name: &str, version: &str) -> Option<String> {
    let flat = name.replace('/', "+");
    let candidates = [
        dir.join("node_modules").join(name).join("package.json"),
        dir.join("node_modules/.pnpm")
            .join(format!("{flat}@{version}"))
            .join("node_modules")
            .join(name)
            .join("package.json"),
    ];
    for c in candidates {
        let Ok(t) = std::fs::read_to_string(&c) else { continue };
        let Ok(v) = serde_json::from_str::<Value>(&t) else { continue };
        if v["version"].as_str().is_some_and(|x| x != version) {
            continue;
        }
        let l = v["license"]
            .as_str()
            .map(String::from)
            .or_else(|| v["license"]["type"].as_str().map(String::from))
            .or_else(|| {
                v["licenses"]
                    .as_array()
                    .map(|a| a.iter().filter_map(|x| x["type"].as_str()).collect::<Vec<_>>().join(" OR "))
            });
        if let Some(l) = l.and_then(|l| licenses::normalize(&l)) {
            return Some(l);
        }
    }
    None
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

fn cargo_license(registry_src: &[PathBuf], name: &str, version: &str) -> Option<String> {
    for d in registry_src {
        let p = d.join(format!("{name}-{version}")).join("Cargo.toml");
        if let Ok(Ok(t)) = std::fs::read_to_string(&p).map(|s| s.parse::<toml::Table>()) {
            if let Some(l) =
                t.get("package").and_then(|p| p.get("license")).and_then(|l| l.as_str()).and_then(licenses::normalize)
            {
                return Some(l);
            }
        }
    }
    None
}

fn go_license(name: &str, version: &str) -> Option<String> {
    let gopath = std::env::var_os("GOPATH").map(PathBuf::from).unwrap_or_else(|| home().join("go"));
    // Module cache escapes upper-case letters as !lower.
    let esc: String = name
        .chars()
        .map(|c| if c.is_ascii_uppercase() { format!("!{}", c.to_ascii_lowercase()) } else { c.to_string() })
        .collect();
    let dir = gopath.join("pkg/mod").join(format!("{esc}@{version}"));
    for f in ["LICENSE", "LICENSE.md", "LICENSE.txt", "COPYING", "LICENCE"] {
        if let Some(l) = std::fs::read_to_string(dir.join(f)).ok().and_then(|t| licenses::detect_text(&t)) {
            return Some(l);
        }
    }
    None
}

fn nuget_license(name: &str, version: &str) -> Option<String> {
    let lower = name.to_ascii_lowercase();
    let p = home().join(".nuget/packages").join(&lower).join(version).join(format!("{lower}.nuspec"));
    let t = std::fs::read_to_string(p).ok()?;
    let start = t.find("<license type=\"expression\">")? + "<license type=\"expression\">".len();
    let end = t[start..].find("</license>")? + start;
    licenses::normalize(&t[start..end])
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
            if c.license.is_none() {
                if let Some((l, src)) = lic {
                    c.license_class = licenses::classify(&l);
                    c.license = Some(l);
                    c.license_source = Some(src.into());
                }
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
        if let Some(c) = by_purl.get_mut(&child) {
            if !c.required_by.contains(&parent) {
                c.required_by.push(parent);
            }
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
                if c.license.is_none() {
                    if let Some(l) = &x.license {
                        c.license_class = licenses::classify(l);
                        c.license = Some(l.clone());
                        c.license_source = Some("registry".into());
                    }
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

// ---- registry enrichment (deps.dev + OSV) ----

pub fn system(eco: &str) -> &'static str {
    match eco {
        "pypi" => "pypi",
        "npm" => "npm",
        "cargo" => "cargo",
        "golang" => "go",
        "nuget" => "nuget",
        _ => "",
    }
}

fn severity_word(s: &str) -> String {
    match s.to_ascii_lowercase().as_str() {
        "critical" => "critical",
        "high" => "high",
        "moderate" | "medium" => "moderate",
        "low" => "low",
        _ => "unknown",
    }
    .into()
}

/// Look up public components: release date, license, advisories and source repo (deps.dev
/// purlbatch), latest version (deps.dev per package), advisory details (OSV).
pub async fn enrich(inv: &mut Inventory, root: &Path) -> anyhow::Result<()> {
    let start = std::time::Instant::now();
    let http = reqwest::Client::builder()
        .timeout(Duration::from_secs(30))
        .user_agent("gittem (https://gittem.com)")
        .build()?;
    let mut errors = Vec::new();
    let public: Vec<usize> = (0..inv.components.len()).filter(|&i| inv.components[i].public).collect();

    // 1. Version facts, 1000 per batch.
    let mut advisories: HashMap<usize, Vec<String>> = HashMap::new();
    let by_purl: HashMap<String, usize> = public.iter().map(|&i| (inv.components[i].purl.clone(), i)).collect();
    for chunk in public.chunks(1000) {
        let reqs: Vec<Value> = chunk.iter().map(|&i| json!({ "purl": inv.components[i].purl })).collect();
        // The answer comes in pages: repeat the request with the page token until there is none.
        let mut token: Option<String> = None;
        loop {
            let mut body = json!({ "requests": reqs });
            if let Some(t) = &token {
                body["pageToken"] = json!(t);
            }
            let page: Value = match http.post("https://api.deps.dev/v3alpha/purlbatch").json(&body).send().await {
                Ok(r) if r.status().is_success() => r.json().await.unwrap_or(Value::Null),
                Ok(r) => {
                    errors.push(format!("deps.dev: HTTP {}", r.status()));
                    break;
                }
                Err(e) => {
                    errors.push(format!("deps.dev: {e}"));
                    break;
                }
            };
            for resp in page["responses"].as_array().into_iter().flatten() {
                let Some(&i) = resp["request"]["purl"].as_str().and_then(|p| by_purl.get(p)) else { continue };
                let v = &resp["result"]["version"];
                if v.is_null() {
                    continue;
                }
                let c = &mut inv.components[i];
                c.published_at = v["publishedAt"].as_str().map(String::from);
                if v["isDeprecated"] == true {
                    c.deprecated = Some(
                        v["deprecatedReason"].as_str().filter(|s| !s.is_empty()).unwrap_or("deprecated").to_string(),
                    );
                }
                if v["isDefault"] == true {
                    c.latest = Some(c.version.clone());
                    c.latest_published_at = c.published_at.clone();
                }
                c.repo = v["links"]
                    .as_array()
                    .and_then(|l| l.iter().find(|x| x["label"] == "SOURCE_REPO"))
                    .and_then(|x| x["url"].as_str())
                    .map(String::from);
                if c.license.is_none() {
                    let ls: Vec<String> = v["licenses"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|x| x.as_str())
                        .filter(|x| *x != "non-standard")
                        .map(String::from)
                        .collect();
                    if let Some(l) = (!ls.is_empty()).then(|| ls.join(" AND ")).and_then(|l| licenses::normalize(&l)) {
                        c.license_class = licenses::classify(&l);
                        c.license = Some(l);
                        c.license_source = Some("registry".into());
                    }
                }
            }
            token = page["nextPageToken"].as_str().filter(|t| !t.is_empty()).map(String::from);
            if token.is_none() {
                break;
            }
        }
    }

    // 2. Advisories that affect the exact version (OSV; deps.dev's list is broader, e.g. fuzzing
    //    crashes matched on the upstream repo rather than the released package).
    for chunk in public.chunks(1000) {
        let queries: Vec<Value> =
            chunk.iter().map(|&i| json!({ "package": { "purl": inv.components[i].purl } })).collect();
        match http.post("https://api.osv.dev/v1/querybatch").json(&json!({ "queries": queries })).send().await {
            Ok(r) if r.status().is_success() => {
                let body: Value = r.json().await.unwrap_or(Value::Null);
                for (k, res) in body["results"].as_array().into_iter().flatten().enumerate() {
                    let ids: Vec<String> = res["vulns"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|v| v["id"].as_str().map(String::from))
                        .collect();
                    if let (Some(&i), false) = (chunk.get(k), ids.is_empty()) {
                        advisories.insert(i, ids);
                    }
                }
            }
            Ok(r) => errors.push(format!("osv.dev: HTTP {}", r.status())),
            Err(e) => errors.push(format!("osv.dev: {e}")),
        }
    }

    // 3. Latest version per package (concurrent, one request each).
    let pkgs: BTreeMap<(String, String), Vec<usize>> = public
        .iter()
        .filter(|&&i| inv.components[i].latest.is_none() && !system(inv.components[i].ecosystem).is_empty())
        .fold(BTreeMap::new(), |mut m, &i| {
            let c = &inv.components[i];
            m.entry((system(c.ecosystem).to_string(), c.name.clone())).or_insert_with(Vec::new).push(i);
            m
        });
    let keys: Vec<(String, String)> = pkgs.keys().cloned().collect();
    let latest: Vec<Option<(String, Option<String>)>> = futures_util::stream::iter(keys.iter().cloned())
        .map(|(sys, name)| {
            let http = http.clone();
            async move {
                let url = format!("https://api.deps.dev/v3/systems/{sys}/packages/{}", urlenc(&name));
                let v: Value = http.get(url).send().await.ok()?.json().await.ok()?;
                let d = v["versions"].as_array()?.iter().find(|x| x["isDefault"] == true)?.clone();
                Some((d["versionKey"]["version"].as_str()?.to_string(), d["publishedAt"].as_str().map(String::from)))
            }
        })
        .buffered(24)
        .collect()
        .await;
    for (k, l) in keys.iter().zip(latest) {
        if let Some((ver, at)) = l {
            for &i in &pkgs[k] {
                inv.components[i].latest = Some(ver.clone());
                inv.components[i].latest_published_at = at.clone();
            }
        }
    }

    // 4. Advisory details, once per advisory (OSV).
    let ids: BTreeSet<String> = advisories.values().flatten().cloned().collect();
    let details: Vec<(String, Option<Value>)> = futures_util::stream::iter(ids)
        .map(|id| {
            let http = http.clone();
            async move {
                let v = async {
                    http.get(format!("https://api.osv.dev/v1/vulns/{id}")).send().await.ok()?.json::<Value>().await.ok()
                }
                .await;
                (id, v)
            }
        })
        .buffered(24)
        .collect()
        .await;
    let details: HashMap<String, Value> = details.into_iter().filter_map(|(k, v)| v.map(|v| (k, v))).collect();
    for (i, ids) in advisories {
        let c = &mut inv.components[i];
        let mut vulns: Vec<Vuln> = Vec::new();
        // GHSA records carry a severity; PYSEC/RUSTSEC duplicates of them often don't.
        let mut ids = ids;
        ids.sort_by_key(|id| (!id.starts_with("GHSA-"), id.clone()));
        for id in ids {
            let d = details.get(&id);
            let aliases: Vec<String> = d
                .and_then(|d| d["aliases"].as_array())
                .map(|a| a.iter().filter_map(|x| x.as_str().map(String::from)).collect())
                .unwrap_or_default();
            // The same issue is often filed as GHSA and PYSEC: keep one.
            if vulns.iter().any(|v| v.aliases.contains(&id) || aliases.contains(&v.id)) {
                continue;
            }
            let severity = d.and_then(|d| d["database_specific"]["severity"].as_str()).map(severity_word);
            let fixed = d.and_then(|d| fixed_for(d, c.ecosystem, &c.name, &c.version));
            let severity =
                severity.or_else(|| d.and_then(|d| d["database_specific"]["informational"].as_str()).map(String::from));
            vulns.push(Vuln {
                url: if id.starts_with("GHSA-") {
                    format!("https://github.com/advisories/{id}")
                } else {
                    format!("https://osv.dev/vulnerability/{id}")
                },
                summary: d.and_then(|d| {
                    d["summary"].as_str().or_else(|| d["details"].as_str()).map(|s| s.chars().take(240).collect())
                }),
                published: d.and_then(|d| d["published"].as_str().map(String::from)),
                id,
                aliases,
                severity,
                fixed,
            });
        }
        vulns.sort_by_key(|v| match v.severity.as_deref() {
            Some("critical") => 0,
            Some("high") => 1,
            Some("moderate") => 2,
            Some("low") => 3,
            _ => 4,
        });
        c.vulns = vulns;
    }

    inv.enrichment = Enrichment {
        status: if errors.is_empty() { "done".into() } else { "partial".into() },
        at: Some(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
        ),
        looked_up: public.len(),
        duration_ms: start.elapsed().as_millis() as u64,
        errors,
    };
    let policy = licenses::load_policy(root).unwrap_or_default();
    inv.recheck(&policy);
    Ok(())
}

use futures_util::StreamExt;

pub fn urlenc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Compare versions by their numeric parts (1.10.0 > 1.9.2; pre-release text sorts after numbers).
fn cmp_version(a: &str, b: &str) -> std::cmp::Ordering {
    let parts = |s: &str| -> Vec<(u64, String)> {
        s.trim_start_matches('v')
            .split(['.', '-', '+', '_'])
            .map(|p| {
                let n: String = p.chars().take_while(|c| c.is_ascii_digit()).collect();
                (n.parse().unwrap_or(0), p[n.len()..].to_string())
            })
            .collect()
    };
    let (x, y) = (parts(a), parts(b));
    for i in 0..x.len().max(y.len()) {
        let (p, q) = (x.get(i).cloned().unwrap_or_default(), y.get(i).cloned().unwrap_or_default());
        let o = p.0.cmp(&q.0).then_with(|| match (p.1.is_empty(), q.1.is_empty()) {
            (true, false) => std::cmp::Ordering::Greater,
            (false, true) => std::cmp::Ordering::Less,
            _ => p.1.cmp(&q.1),
        });
        if o != std::cmp::Ordering::Equal {
            return o;
        }
    }
    std::cmp::Ordering::Equal
}

/// The fix for the installed version: the `fixed` event of the range it falls in.
fn fixed_for(adv: &Value, eco: &str, name: &str, version: &str) -> Option<String> {
    let mut best: Option<String> = None;
    for a in adv["affected"].as_array()? {
        if norm_name(eco, a["package"]["name"].as_str().unwrap_or("")) != norm_name(eco, name) {
            continue;
        }
        for r in a["ranges"].as_array().into_iter().flatten() {
            let mut introduced: Option<&str> = None;
            for e in r["events"].as_array().into_iter().flatten() {
                if let Some(i) = e["introduced"].as_str() {
                    introduced = Some(i);
                } else if let Some(f) = e["fixed"].as_str() {
                    let lo_ok =
                        introduced.is_none_or(|i| i == "0" || cmp_version(version, i) != std::cmp::Ordering::Less);
                    if lo_ok && cmp_version(version, f) == std::cmp::Ordering::Less {
                        if best.as_deref().is_none_or(|b| cmp_version(f, b) == std::cmp::Ordering::Less) {
                            best = Some(f.to_string());
                        }
                    }
                    introduced = None;
                }
            }
        }
    }
    best
}

// ---- SBOM ----

fn now_rfc3339() -> String {
    let secs = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (days, rem) = (secs / 86400, secs % 86400);
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days as i64 + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + (m <= 2) as i64;
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// True for an expression made only of SPDX ids we know (safe to put in an SBOM as-is).
fn spdx_ok(expr: &str) -> bool {
    let ids = licenses::ids(expr);
    !ids.is_empty() && ids.iter().all(|t| licenses::classify(t) != Class::Unknown && !t.starts_with("LicenseRef-"))
}

pub fn cyclonedx(inv: &Inventory, project: &str) -> Value {
    let comps: Vec<Value> = inv
        .components
        .iter()
        .map(|c| {
            let mut v = json!({ "type": "library", "bom-ref": c.purl, "name": c.name, "version": c.version, "purl": c.purl, "scope": if c.dev { "optional" } else { "required" } });
            if let Some(l) = &c.license {
                v["licenses"] = if l.contains(' ') && spdx_ok(l) { json!([{ "expression": l }]) } else if spdx_ok(l) { json!([{ "license": { "id": l } }]) } else { json!([{ "license": { "name": l } }]) };
            }
            if let Some((alg, h)) = &c.hash {
                v["hashes"] = json!([{ "alg": alg, "content": h }]);
            }
            if let Some(r) = &c.repo {
                v["externalReferences"] = json!([{ "type": "vcs", "url": r }]);
            }
            v
        })
        .collect();
    let direct: Vec<&str> = inv.components.iter().filter(|c| c.direct).map(|c| c.purl.as_str()).collect();
    let mut deps = vec![json!({ "ref": "project", "dependsOn": direct })];
    deps.extend(inv.components.iter().map(|c| json!({ "ref": c.purl, "dependsOn": c.deps })));
    let vulns: Vec<Value> = inv
        .components
        .iter()
        .flat_map(|c| {
            c.vulns.iter().map(move |v| {
                let mut x = json!({ "id": v.id, "source": { "name": if v.id.starts_with("GHSA") { "GitHub Advisories" } else { "OSV" }, "url": v.url }, "affects": [{ "ref": c.purl }] });
                if let Some(s) = &v.severity {
                    x["ratings"] = json!([{ "severity": if s == "moderate" { "medium" } else { s.as_str() } }]);
                }
                if let Some(s) = &v.summary {
                    x["description"] = json!(s);
                }
                x
            })
        })
        .collect();
    let mut root = json!({ "type": "application", "bom-ref": "project", "name": project });
    if let Some(l) = &inv.project.spdx {
        root["licenses"] = json!([{ "expression": l }]);
    }
    let mut bom = json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "serialNumber": format!("urn:uuid:{}", uuid::Uuid::new_v4()),
        "version": 1,
        "metadata": {
            "timestamp": now_rfc3339(),
            "tools": { "components": [{ "type": "application", "name": "gittem", "version": env!("CARGO_PKG_VERSION") }] },
            "component": root,
        },
        "components": comps,
        "dependencies": deps,
    });
    if !vulns.is_empty() {
        bom["vulnerabilities"] = json!(vulns);
    }
    bom
}

pub fn spdx(inv: &Inventory, project: &str) -> Value {
    let id = |i: usize| format!("SPDXRef-Package-{i}");
    let index: HashMap<&str, usize> = inv.components.iter().enumerate().map(|(i, c)| (c.purl.as_str(), i)).collect();
    let pkgs: Vec<Value> = std::iter::once(json!({
        "SPDXID": "SPDXRef-Root", "name": project, "downloadLocation": "NOASSERTION", "filesAnalyzed": false,
        "licenseConcluded": "NOASSERTION",
        "licenseDeclared": inv.project.spdx.as_deref().filter(|l| spdx_ok(l)).unwrap_or("NOASSERTION"),
        "primaryPackagePurpose": "APPLICATION",
    }))
    .chain(inv.components.iter().enumerate().map(|(i, c)| {
        let mut v = json!({
            "SPDXID": id(i), "name": c.name, "versionInfo": c.version, "downloadLocation": "NOASSERTION", "filesAnalyzed": false,
            "licenseConcluded": "NOASSERTION",
            "licenseDeclared": c.license.as_deref().filter(|l| spdx_ok(l)).unwrap_or("NOASSERTION"),
            "externalRefs": [{ "referenceCategory": "PACKAGE-MANAGER", "referenceType": "purl", "referenceLocator": c.purl }],
            "primaryPackagePurpose": "LIBRARY",
        });
        if let Some((alg, h)) = &c.hash {
            v["checksums"] = json!([{ "algorithm": alg.replace('-', ""), "checksumValue": h }]);
        }
        v
    }))
    .collect();
    let mut rels = vec![
        json!({ "spdxElementId": "SPDXRef-DOCUMENT", "relationshipType": "DESCRIBES", "relatedSpdxElement": "SPDXRef-Root" }),
    ];
    for (i, c) in inv.components.iter().enumerate() {
        if c.direct {
            rels.push(json!({ "spdxElementId": "SPDXRef-Root", "relationshipType": if c.dev { "DEV_DEPENDENCY_OF" } else { "DEPENDS_ON" }, "relatedSpdxElement": id(i) }));
        }
        for d in &c.deps {
            if let Some(&j) = index.get(d.as_str()) {
                rels.push(
                    json!({ "spdxElementId": id(i), "relationshipType": "DEPENDS_ON", "relatedSpdxElement": id(j) }),
                );
            }
        }
    }
    // DEV_DEPENDENCY_OF points from the dependency to the package.
    for r in rels.iter_mut() {
        if r["relationshipType"] == "DEV_DEPENDENCY_OF" {
            let (a, b) = (r["spdxElementId"].clone(), r["relatedSpdxElement"].clone());
            r["spdxElementId"] = b;
            r["relatedSpdxElement"] = a;
        }
    }
    json!({
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": format!("{project} dependencies"),
        "documentNamespace": format!("https://gittem.com/spdx/{}/{}", urlenc(project), uuid::Uuid::new_v4()),
        "creationInfo": { "created": now_rfc3339(), "creators": [format!("Tool: gittem-{}", env!("CARGO_PKG_VERSION"))] },
        "packages": pkgs,
        "relationships": rels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_the_fix_for_the_installed_range() {
        let adv = json!({ "affected": [{ "package": { "name": "minimatch" }, "ranges": [{ "events": [
            { "introduced": "0" }, { "fixed": "3.1.3" }, { "introduced": "9.0.0" }, { "fixed": "9.0.10" }, { "introduced": "10.0.0" }, { "fixed": "10.2.7" }, { "introduced": "11.0.0" }, { "fixed": "11.0.8" } ] }] }] });
        assert_eq!(fixed_for(&adv, "npm", "minimatch", "10.2.6").as_deref(), Some("10.2.7"));
        assert_eq!(fixed_for(&adv, "npm", "minimatch", "9.0.9").as_deref(), Some("9.0.10"));
        assert_eq!(fixed_for(&adv, "npm", "minimatch", "11.0.8"), None);
        assert_eq!(cmp_version("1.10.0", "1.9.2"), std::cmp::Ordering::Greater);
        assert_eq!(cmp_version("2.0.0-rc1", "2.0.0"), std::cmp::Ordering::Less);
    }

    #[test]
    fn reads_lockfiles() {
        let uv = r#"
version = 1
[[package]]
name = "app"
version = "0.1.0"
source = { editable = "." }
dependencies = [{ name = "requests" }]
[package.dev-dependencies]
dev = [{ name = "pytest" }]

[[package]]
name = "requests"
version = "2.31.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "urllib3" }]
sdist = { url = "https://x", hash = "sha256:abcd", size = 1 }

[[package]]
name = "urllib3"
version = "2.0.0"
source = { registry = "https://pypi.org/simple" }

[[package]]
name = "pytest"
version = "8.0.0"
source = { registry = "https://pypi.org/simple" }
dependencies = [{ name = "pluggy" }]

[[package]]
name = "pluggy"
version = "1.0.0"
source = { registry = "https://pypi.org/simple" }
"#;
        let r = read_uv(uv).unwrap();
        let get = |n: &str| r.iter().find(|x| x.name == n).unwrap();
        assert_eq!(r.len(), 4);
        assert!(get("requests").direct && !get("requests").dev);
        assert!(!get("urllib3").direct && !get("urllib3").dev);
        assert!(get("pytest").direct && get("pytest").dev);
        assert!(get("pluggy").dev);
        assert_eq!(get("requests").hash.as_ref().unwrap().1, "abcd");

        let pnpm = "lockfileVersion: '9.0'\nimporters:\n  .:\n    dependencies:\n      react:\n        specifier: ^18\n        version: 18.2.0\n    devDependencies:\n      '@types/react':\n        specifier: ^18\n        version: 18.2.1\npackages:\n  react@18.2.0:\n    resolution: {integrity: sha512-AAAA}\n  '@types/react@18.2.1':\n    resolution: {integrity: sha512-AAAA}\n  loose-envify@1.4.0:\n    resolution: {integrity: sha512-AAAA}\nsnapshots:\n  react@18.2.0:\n    dependencies:\n      loose-envify: 1.4.0\n  '@types/react@18.2.1': {}\n  loose-envify@1.4.0: {}\n";
        let r = read_pnpm(pnpm).unwrap();
        let get = |n: &str| r.iter().find(|x| x.name == n).unwrap();
        assert!(get("react").direct && !get("react").dev && get("react").public);
        assert!(get("@types/react").direct && get("@types/react").dev);
        assert!(!get("loose-envify").direct && !get("loose-envify").dev);
        assert_eq!(purl("npm", "@types/react", "18.2.1"), "pkg:npm/%40types/react@18.2.1");
        assert_eq!(purl("pypi", "Foo_Bar", "1"), "pkg:pypi/foo-bar@1");
    }

    #[test]
    fn inventory_checks_licenses_and_writes_sboms() {
        let t = std::env::temp_dir().join(format!("gm-deps-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("node_modules/gpl-thing")).unwrap();
        std::fs::write(t.join("LICENSE"), "MIT License\n\nPermission is hereby granted, free of charge, to any person")
            .unwrap();
        std::fs::write(
            t.join("package-lock.json"),
            r#"{"lockfileVersion":3,"packages":{"":{"dependencies":{"gpl-thing":"^1","ok":"^1"}},
              "node_modules/gpl-thing":{"version":"1.0.0","resolved":"https://registry.npmjs.org/gpl-thing/-/gpl-thing-1.0.0.tgz","integrity":"sha512-AAAA"},
              "node_modules/ok":{"version":"2.0.0","resolved":"https://registry.npmjs.org/ok/-/ok-2.0.0.tgz","license":"MIT"}}}"#,
        )
        .unwrap();
        std::fs::write(
            t.join("node_modules/gpl-thing/package.json"),
            r#"{"name":"gpl-thing","version":"1.0.0","license":"GPL-3.0"}"#,
        )
        .unwrap();
        let inv = inventory(&t, None).unwrap();
        assert_eq!(inv.project.spdx.as_deref(), Some("MIT"));
        assert_eq!(inv.components.len(), 2);
        let gpl = inv.components.iter().find(|c| c.name == "gpl-thing").unwrap();
        assert_eq!(gpl.license.as_deref(), Some("GPL-3.0-only"));
        assert_eq!(gpl.license_source.as_deref(), Some("installed"));
        assert_eq!(inv.findings.len(), 1);
        assert_eq!((inv.findings[0].name.as_str(), inv.findings[0].severity), ("gpl-thing", "error"));
        let cdx = cyclonedx(&inv, "demo");
        assert_eq!(cdx["components"].as_array().unwrap().len(), 2);
        assert_eq!(cdx["dependencies"][0]["dependsOn"].as_array().unwrap().len(), 2);
        let sp = spdx(&inv, "demo");
        assert_eq!(sp["packages"].as_array().unwrap().len(), 3);
        assert!(now_rfc3339().ends_with('Z'));
        let _ = std::fs::remove_dir_all(&t);
    }
}

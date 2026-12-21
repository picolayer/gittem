//! Reading lockfiles (uv, Cargo, pnpm, npm, NuGet, Go, pinned requirements) into raw packages:
//! name, version, whether it comes from a public registry, direct or dev-only, hash and edges.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde_json::Value;

pub(super) struct Raw {
    pub(super) eco: &'static str,
    pub(super) name: String,
    pub(super) version: String,
    pub(super) public: bool,
    pub(super) direct: bool,
    pub(super) dev: bool,
    pub(super) hash: Option<(String, String)>,
    pub(super) license: Option<String>,
    pub(super) deps: Vec<String>,
    /// In a workspace lockfile, the workspace packages (folders from the lockfile's) that depend
    /// on it, directly or not. Empty when the lockfile has one package.
    pub(super) importers: Vec<String>,
}

/// PEP 503 name normalization.
pub(super) fn pep503(n: &str) -> String {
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

pub(super) fn purl(eco: &str, name: &str, version: &str) -> String {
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

pub(super) fn read_uv(text: &str) -> anyhow::Result<Vec<Raw>> {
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
            importers: vec![],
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

pub(super) fn read_cargo(text: &str) -> anyhow::Result<Vec<Raw>> {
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
            importers: vec![],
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

/// The document of a pnpm lockfile that pins the project's packages. With config dependencies pnpm
/// writes a document for those before it.
fn pnpm_document(text: &str) -> anyhow::Result<serde_yaml_ng::Value> {
    use serde::Deserialize;
    let docs = serde_yaml_ng::Deserializer::from_str(text)
        .map(serde_yaml_ng::Value::deserialize)
        .collect::<Result<Vec<_>, _>>()?;
    let pins = |d: &serde_yaml_ng::Value| d.get("packages").is_some() || d.get("snapshots").is_some();
    let at = docs.iter().rposition(pins).or(docs.len().checked_sub(1));
    Ok(at.and_then(|i| docs.into_iter().nth(i)).unwrap_or_default())
}

pub(super) fn read_pnpm(text: &str) -> anyhow::Result<Vec<Raw>> {
    let v = pnpm_document(text)?;
    let mut prod: BTreeSet<String> = BTreeSet::new();
    let mut dev: BTreeSet<String> = BTreeSet::new();
    let mut root_keys: Vec<(String, String, bool)> = Vec::new();
    let importers = v.get("importers").and_then(|i| i.as_mapping()).cloned();
    let roots: Vec<(String, serde_yaml_ng::Value)> = match importers {
        Some(m) => m.iter().map(|(k, v)| (k.as_str().unwrap_or(".").to_string(), v.clone())).collect(),
        None => vec![(".".into(), v.clone())],
    };
    // Each workspace package's own pins, as `name@version`.
    let mut pins: Vec<(String, Vec<String>)> = Vec::new();
    for (folder, imp) in &roots {
        let mut own = Vec::new();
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
                    own.push(format!("{name}@{ver}"));
                    root_keys.push((name, ver, is_dev));
                }
            }
        }
        pins.push((folder.clone(), own));
    }
    let graph =
        v.get("snapshots").or_else(|| v.get("packages")).and_then(|p| p.as_mapping()).cloned().unwrap_or_default();
    let mut deps_of: HashMap<String, Vec<String>> = HashMap::new();
    let mut keys_of: HashMap<String, Vec<String>> = HashMap::new();
    for (k, body) in &graph {
        let Some((n, ver)) = k.as_str().and_then(pnpm_key) else { continue };
        let mut ds = Vec::new();
        for field in ["dependencies", "optionalDependencies"] {
            if let Some(m) = body.get(field).and_then(|d| d.as_mapping()) {
                ds.extend(m.keys().filter_map(|x| x.as_str().map(String::from)));
            }
        }
        deps_of.entry(format!("{n}@{ver}")).or_default().extend(ds);
        let mut keys = Vec::new();
        for field in ["dependencies", "optionalDependencies"] {
            if let Some(m) = body.get(field).and_then(|d| d.as_mapping()) {
                for (d, spec) in m {
                    let (Some(d), Some(spec)) = (d.as_str(), spec.as_str()) else { continue };
                    // `1.4.0`, `1.4.0(react@18.2.0)`, or an alias `npm:other@1.0.0`.
                    let spec = spec.split('(').next().unwrap_or(spec);
                    keys.push(match spec.strip_prefix("npm:") {
                        Some(aliased) => aliased.to_string(),
                        None => format!("{d}@{spec}"),
                    });
                }
            }
        }
        keys_of.entry(format!("{n}@{ver}")).or_default().extend(keys);
    }
    // In a workspace, which packages reach each pin. One package (or none listed) says nothing.
    let mut reached: HashMap<String, Vec<String>> = HashMap::new();
    if pins.len() > 1 {
        for (folder, own) in &pins {
            let mut seen: BTreeSet<&str> = BTreeSet::new();
            let mut stack: Vec<&str> = own.iter().map(String::as_str).collect();
            while let Some(k) = stack.pop() {
                if seen.insert(k) {
                    stack.extend(keys_of.get(k).into_iter().flatten().map(String::as_str));
                }
            }
            for k in seen {
                reached.entry(k.to_string()).or_default().push(folder.clone());
            }
        }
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
            let importers = reached.get(&format!("{name}@{version}")).cloned().unwrap_or_default();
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
                importers,
            });
        }
    }
    mark_dev(&mut out, &prod, &dev, |s| s.to_string());
    Ok(out)
}

pub(super) fn read_npm(text: &str) -> anyhow::Result<Vec<Raw>> {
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
            importers: vec![],
            name,
            version: version.into(),
        });
    }
    Ok(out)
}

pub(super) fn read_nuget(text: &str) -> anyhow::Result<Vec<Raw>> {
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
                importers: vec![],
            });
            e.direct |= kind == "Direct";
        }
    }
    Ok(out.into_values().collect())
}

pub(super) fn read_go(sum: &str, gomod: Option<&str>) -> Vec<Raw> {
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
            if let Some(b) = body
                && !b.contains("// indirect")
                && let Some(n) = b.split_whitespace().next()
            {
                direct.insert(n.to_string());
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
            importers: vec![],
        });
    }
    out
}

pub(super) fn read_requirements(text: &str) -> Vec<Raw> {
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
                    importers: vec![],
                });
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // With config dependencies, the project's document is the second one.
        let two = format!("---\nlockfileVersion: '9.0'\nimporters:\n  .:\n    configDependencies: {{}}\n---\n{pnpm}");
        assert_eq!(read_pnpm(&two).unwrap().len(), r.len());
        assert!(read_pnpm("a: [").is_err());
        let get = |n: &str| r.iter().find(|x| x.name == n).unwrap();
        assert!(get("react").direct && !get("react").dev && get("react").public);
        assert!(get("@types/react").direct && get("@types/react").dev);
        assert!(!get("loose-envify").direct && !get("loose-envify").dev);
        assert_eq!(purl("npm", "@types/react", "18.2.1"), "pkg:npm/%40types/react@18.2.1");
        assert_eq!(purl("pypi", "Foo_Bar", "1"), "pkg:pypi/foo-bar@1");
    }
}

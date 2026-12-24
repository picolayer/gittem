//! Registry enrichment for public packages: release dates, latest versions, deprecation, source
//! repos and licenses from deps.dev, and the advisories that affect the exact version from OSV.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::time::Duration;

use futures_util::StreamExt;
use serde_json::{Value, json};

use super::{Enrichment, Inventory, Vuln, norm_name};
use crate::licenses;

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
    // Packages whose license deps.dev calls "non-standard": their own manifest says which.
    let mut unnamed: Vec<usize> = Vec::new();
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
                Ok(r) if r.status().is_success() => match r.json().await {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("deps.dev: {e}"));
                        break;
                    }
                },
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
                inv.components[i].registry_checked = true;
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
                    } else if v["licenses"].as_array().is_some_and(|a| a.iter().any(|x| x == "non-standard")) {
                        unnamed.push(i);
                    }
                }
            }
            token = page["nextPageToken"].as_str().filter(|t| !t.is_empty()).map(String::from);
            if token.is_none() {
                break;
            }
        }
    }

    // 1b. A license deps.dev can't name (FSL-1.1-MIT, say) is still in the package's own manifest.
    let manifests: Vec<(usize, Option<String>)> = futures_util::stream::iter(unnamed.into_iter().take(200))
        .map(|i| {
            let http = http.clone();
            let (eco, name, version) =
                (inv.components[i].ecosystem, inv.components[i].name.clone(), inv.components[i].version.clone());
            async move { (i, manifest_license(&http, eco, &name, &version).await) }
        })
        .buffered(16)
        .collect()
        .await;
    for (i, l) in manifests {
        if let Some(l) = l {
            let c = &mut inv.components[i];
            c.license_class = licenses::classify(&l);
            c.license = Some(l);
            c.license_source = Some("registry".into());
        }
    }

    // 2. Advisories that affect the exact version (OSV; deps.dev's list is broader, e.g. fuzzing
    //    crashes matched on the upstream repo rather than the released package).
    for chunk in public.chunks(1000) {
        let queries: Vec<Value> =
            chunk.iter().map(|&i| json!({ "package": { "purl": inv.components[i].purl } })).collect();
        match http.post("https://api.osv.dev/v1/querybatch").json(&json!({ "queries": queries })).send().await {
            Ok(r) if r.status().is_success() => {
                let body: Value = match r.json().await {
                    Ok(v) => v,
                    Err(e) => {
                        errors.push(format!("osv.dev: {e}"));
                        continue;
                    }
                };
                for (k, res) in body["results"].as_array().into_iter().flatten().enumerate() {
                    if let Some(&i) = chunk.get(k) {
                        inv.components[i].advisories_checked = true;
                    }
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

/// The license a package's registry manifest declares for one version (npm's `license`, PyPI's
/// `license_expression`, `license` or classifiers).
async fn manifest_license(http: &reqwest::Client, eco: &str, name: &str, version: &str) -> Option<String> {
    let url = match eco {
        "npm" => format!("https://registry.npmjs.org/{}/{}", name.replace('/', "%2F"), urlenc(version)),
        "pypi" => format!("https://pypi.org/pypi/{}/{}/json", urlenc(name), urlenc(version)),
        _ => return None,
    };
    let v: Value = http.get(url).send().await.ok()?.json().await.ok()?;
    match eco {
        "npm" => super::installed::package_json_license(&v),
        _ => {
            let info = &v["info"];
            let field =
                |k: &str| info[k].as_str().filter(|s| !s.is_empty() && s.len() < 100).and_then(licenses::normalize);
            field("license_expression").or_else(|| field("license")).or_else(|| {
                let c: Vec<String> = info["classifiers"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str())
                    .filter(|c| c.starts_with("License :: "))
                    .filter_map(licenses::normalize)
                    .collect();
                (!c.is_empty()).then(|| c.join(" OR "))
            })
        }
    }
}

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
                    if lo_ok
                        && cmp_version(version, f) == std::cmp::Ordering::Less
                        && best.as_deref().is_none_or(|b| cmp_version(f, b) == std::cmp::Ordering::Less)
                    {
                        best = Some(f.to_string());
                    }
                    introduced = None;
                }
            }
        }
    }
    best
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
}

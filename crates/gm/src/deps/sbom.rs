//! SBOMs of the inventory: CycloneDX 1.6 and SPDX 2.3 JSON, with licenses, hashes, the
//! dependency graph and known vulnerabilities.

use std::collections::HashMap;

use serde_json::{Value, json};

use super::{Inventory, urlenc};
use crate::licenses::{self, Class};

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
    if let Some(gap) = gap(inv) {
        bom["compositions"] = json!([{ "aggregate": "incomplete", "assemblies": ["project"] }]);
        bom["metadata"]["properties"] = json!([{ "name": "gittem:not-read", "value": gap }]);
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
    let mut doc = json!({
        "spdxVersion": "SPDX-2.3",
        "dataLicense": "CC0-1.0",
        "SPDXID": "SPDXRef-DOCUMENT",
        "name": format!("{project} dependencies"),
        "documentNamespace": format!("https://gittem.com/spdx/{}/{}", urlenc(project), uuid::Uuid::new_v4()),
        "creationInfo": { "created": now_rfc3339(), "creators": [format!("Tool: gittem-{}", env!("CARGO_PKG_VERSION"))] },
        "packages": pkgs,
        "relationships": rels,
    });
    if let Some(gap) = gap(inv) {
        doc["comment"] = json!(format!("Incomplete: lockfiles not read: {gap}"));
    }
    doc
}

/// The lockfiles whose packages aren't in the document, which has to say so.
fn gap(inv: &Inventory) -> Option<String> {
    (!inv.unsupported.is_empty()).then(|| inv.unsupported.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deps::inventory;

    #[test]
    fn a_lockfile_that_is_not_read_is_in_the_documents() {
        let t = std::env::temp_dir().join(format!("gm-deps-gap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&t).unwrap();
        std::fs::write(t.join("pnpm-lock.yaml"), "a: [").unwrap();
        std::fs::write(t.join("yarn.lock"), "").unwrap();
        let inv = inventory(&t, None).unwrap();
        std::fs::remove_dir_all(&t).unwrap();
        assert_eq!(inv.unreadable().count(), 1, "{:?}", inv.unsupported);
        let cdx = cyclonedx(&inv, "x");
        assert_eq!(cdx["compositions"][0]["aggregate"], "incomplete");
        assert!(cdx["metadata"]["properties"][0]["value"].as_str().unwrap().contains("pnpm-lock.yaml"));
        assert!(spdx(&inv, "x")["comment"].as_str().unwrap().contains("yarn.lock"));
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

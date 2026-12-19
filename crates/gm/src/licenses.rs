//! Licenses: normalize declared licenses to SPDX, classify them, detect a license from its text,
//! and check dependencies against the project's license and policy (`.gittem/licenses.yaml`).
//!
//! This is guidance, not legal advice: it flags combinations that commonly need a lawyer's look
//! (copyleft in a closed or permissive project, network copyleft, non-commercial terms, unknown).

use std::collections::BTreeMap;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// From least to most restrictive. `Unknown` sorts last but is its own case.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Class {
    PublicDomain,
    Permissive,
    /// File- or library-level copyleft: LGPL, MPL, EPL, CDDL.
    WeakCopyleft,
    /// GPL and friends: a distributed combined work must be under the same license.
    StrongCopyleft,
    /// AGPL: offering the software over a network counts as distribution.
    NetworkCopyleft,
    /// Source-available or non-commercial terms (SSPL, BUSL, Elastic, PolyForm, CC-BY-NC).
    Restricted,
    Unknown,
}

impl Class {
    pub fn label(self) -> &'static str {
        match self {
            Class::PublicDomain => "public domain",
            Class::Permissive => "permissive",
            Class::WeakCopyleft => "weak copyleft",
            Class::StrongCopyleft => "strong copyleft",
            Class::NetworkCopyleft => "network copyleft",
            Class::Restricted => "restricted",
            Class::Unknown => "unknown",
        }
    }
}

/// Common spellings → SPDX ids (keys lowercase, punctuation as found in the wild).
const ALIASES: &[(&str, &str)] = &[
    ("mit", "MIT"),
    ("mit license", "MIT"),
    ("the mit license", "MIT"),
    ("expat", "MIT"),
    ("mit-0", "MIT-0"),
    ("apache-2.0", "Apache-2.0"),
    ("apache 2.0", "Apache-2.0"),
    ("apache 2", "Apache-2.0"),
    ("apache2", "Apache-2.0"),
    ("apache-2", "Apache-2.0"),
    ("apache license 2.0", "Apache-2.0"),
    ("apache license, version 2.0", "Apache-2.0"),
    ("apache license version 2.0", "Apache-2.0"),
    ("apache software license", "Apache-2.0"),
    ("asl 2.0", "Apache-2.0"),
    ("apache software license 2.0", "Apache-2.0"),
    ("apache", "Apache-2.0"),
    ("apache license", "Apache-2.0"),
    ("bsd-3-clause", "BSD-3-Clause"),
    ("bsd 3-clause", "BSD-3-Clause"),
    ("bsd-3", "BSD-3-Clause"),
    ("new bsd", "BSD-3-Clause"),
    ("new bsd license", "BSD-3-Clause"),
    ("modified bsd", "BSD-3-Clause"),
    ("3-clause bsd license", "BSD-3-Clause"),
    ("bsd 3-clause license", "BSD-3-Clause"),
    ("bsd license", "BSD-3-Clause"),
    ("bsd", "BSD-3-Clause"),
    ("bsd-2-clause", "BSD-2-Clause"),
    ("bsd 2-clause", "BSD-2-Clause"),
    ("simplified bsd", "BSD-2-Clause"),
    ("freebsd", "BSD-2-Clause"),
    ("0bsd", "0BSD"),
    ("isc", "ISC"),
    ("isc license", "ISC"),
    ("isc license (iscl)", "ISC"),
    ("mpl-2.0", "MPL-2.0"),
    ("mpl 2.0", "MPL-2.0"),
    ("mozilla public license 2.0 (mpl 2.0)", "MPL-2.0"),
    ("mozilla public license 2.0", "MPL-2.0"),
    ("psf", "PSF-2.0"),
    ("psf-2.0", "PSF-2.0"),
    ("psfl", "PSF-2.0"),
    ("python software foundation license", "PSF-2.0"),
    ("python-2.0", "Python-2.0"),
    ("unlicense", "Unlicense"),
    ("the unlicense (unlicense)", "Unlicense"),
    ("cc0-1.0", "CC0-1.0"),
    ("cc0", "CC0-1.0"),
    ("cc0 1.0 universal", "CC0-1.0"),
    ("public domain", "LicenseRef-PublicDomain"),
    ("zlib", "Zlib"),
    ("zlib/libpng", "Zlib"),
    ("bsl-1.0", "BSL-1.0"),
    ("boost software license 1.0 (bsl-1.0)", "BSL-1.0"),
    ("boost", "BSL-1.0"),
    ("wtfpl", "WTFPL"),
    ("unicode-dfs-2016", "Unicode-DFS-2016"),
    ("unicode-3.0", "Unicode-3.0"),
    ("ofl-1.1", "OFL-1.1"),
    ("cc-by-4.0", "CC-BY-4.0"),
    ("cc-by-3.0", "CC-BY-3.0"),
    ("blueoak-1.0.0", "BlueOak-1.0.0"),
    ("artistic-2.0", "Artistic-2.0"),
    ("hpnd", "HPND"),
    ("x11", "X11"),
    ("ncsa", "NCSA"),
    ("postgresql", "PostgreSQL"),
    ("epl-1.0", "EPL-1.0"),
    ("epl-2.0", "EPL-2.0"),
    ("eclipse public license 2.0", "EPL-2.0"),
    ("cddl-1.0", "CDDL-1.0"),
    ("cddl-1.1", "CDDL-1.1"),
    ("ms-pl", "MS-PL"),
    ("ms-rl", "MS-RL"),
    ("eupl-1.2", "EUPL-1.2"),
    ("osl-3.0", "OSL-3.0"),
    ("sspl-1.0", "SSPL-1.0"),
    ("server side public license", "SSPL-1.0"),
    ("busl-1.1", "BUSL-1.1"),
    ("bsl-1.1", "BUSL-1.1"),
    ("fsl-1.1-mit", "FSL-1.1-MIT"),
    ("fsl-1.1-alv2", "FSL-1.1-ALv2"),
    ("fsl-1.1-apache-2.0", "FSL-1.1-ALv2"),
    ("business source license 1.1", "BUSL-1.1"),
    ("elastic-2.0", "Elastic-2.0"),
    ("elastic license 2.0", "Elastic-2.0"),
    ("polyform-noncommercial-1.0.0", "PolyForm-Noncommercial-1.0.0"),
    ("polyform noncommercial license 1.0.0", "PolyForm-Noncommercial-1.0.0"),
    ("polyform-shield-1.0.0", "PolyForm-Shield-1.0.0"),
    ("cc-by-nc-4.0", "CC-BY-NC-4.0"),
    ("cc-by-nc-sa-4.0", "CC-BY-NC-SA-4.0"),
    ("cc-by-sa-4.0", "CC-BY-SA-4.0"),
    ("proprietary", "LicenseRef-Proprietary"),
    ("commercial", "LicenseRef-Proprietary"),
    ("other/proprietary license", "LicenseRef-Proprietary"),
    ("unlicensed", "LicenseRef-Proprietary"),
];

/// One license term → SPDX id, or None if unrecognized.
fn normalize_term(raw: &str) -> Option<String> {
    let t = raw.trim().trim_matches(|c| c == '"' || c == '\'' || c == '(' || c == ')').trim();
    if t.is_empty() {
        return None;
    }
    let l = t.to_ascii_lowercase();
    let l = l
        .strip_prefix("license :: osi approved :: ")
        .or_else(|| l.strip_prefix("license :: "))
        .unwrap_or(&l)
        .to_string();
    let l = l.trim_end_matches(" license").to_string();
    if let Some((_, id)) = ALIASES.iter().find(|(k, _)| *k == l || k.trim_end_matches(" license") == l) {
        return Some((*id).to_string());
    }
    // GNU family: id-style (gpl-3.0-or-later, lgplv2+) and prose (gnu lesser general public license v3).
    let compact: String = l.chars().filter(|c| !c.is_whitespace()).collect();
    let family = if compact.starts_with("agpl") || l.contains("affero") {
        "AGPL"
    } else if compact.starts_with("lgpl") || l.contains("lesser general public") || l.contains("library general public")
    {
        "LGPL"
    } else if compact.starts_with("gpl") || l.contains("general public license") {
        "GPL"
    } else {
        ""
    };
    if !family.is_empty() {
        let ver = if family == "AGPL" || compact.contains('3') {
            "3.0"
        } else if compact.contains("2.1") || compact.contains("v21") {
            "2.1"
        } else if compact.contains('2') {
            if family == "LGPL" { "2.1" } else { "2.0" }
        } else {
            "3.0"
        };
        let later = compact.contains("+")
            || compact.contains("orlater")
            || compact.contains("or-later")
            || l.contains("or later");
        return Some(format!("{family}-{ver}-{}", if later { "or-later" } else { "only" }));
    }
    // Already an SPDX-looking id we don't alias (e.g. "Apache-1.1", "LicenseRef-x").
    if t.len() <= 40
        && t.chars().all(|c| c.is_ascii_alphanumeric() || "-.+".contains(c))
        && (t.chars().any(|c| c.is_ascii_digit() || c == '-') || class_of_id(t) != Class::Unknown)
    {
        return Some(t.to_string());
    }
    None
}

/// A declared license (SPDX expression, free text, or a PyPI classifier) → SPDX expression.
/// Free text that isn't recognized (e.g. a whole license file pasted into metadata) → None.
pub fn normalize(raw: &str) -> Option<String> {
    let raw = raw.trim();
    if raw.is_empty()
        || ["unknown", "none", "noassertion", "see license", "see license file"]
            .contains(&raw.to_ascii_lowercase().as_str())
    {
        return None;
    }
    if raw.len() > 160 || raw.contains('\n') {
        return detect_text(raw);
    }
    // A whole-string alias first ("Apache License, Version 2.0", "zlib/libpng").
    // SPDX operators are upper case; "v2 or later" is prose.
    let spdx_ops = raw.contains(" OR ") || raw.contains(" AND ") || raw.contains(" WITH ") || raw.contains('/');
    if !spdx_ops && let Some(id) = normalize_term(raw) {
        return Some(id);
    }
    // npm's "(MIT OR Apache-2.0)", Cargo's old "MIT/Apache-2.0".
    let r = raw.replace(" / ", " OR ").replace('/', " OR ");
    let e = Expr::parse(&r)?;
    Some(e.render(true))
}

/// SPDX license expression: ids joined by AND / OR, with WITH exceptions and parentheses.
#[derive(Debug, Clone)]
enum Expr {
    Id(String),
    With(Box<Expr>, String),
    And(Vec<Expr>),
    Or(Vec<Expr>),
}

impl Expr {
    fn parse(s: &str) -> Option<Expr> {
        let spaced = s.replace('(', " ( ").replace(')', " ) ");
        let toks: Vec<&str> = spaced.split_whitespace().collect();
        let mut pos = 0;
        let e = Self::or(&toks, &mut pos)?;
        (pos == toks.len()).then_some(e)
    }
    fn or(t: &[&str], p: &mut usize) -> Option<Expr> {
        let mut v = vec![Self::and(t, p)?];
        while t.get(*p).is_some_and(|x| x.eq_ignore_ascii_case("or")) {
            *p += 1;
            v.push(Self::and(t, p)?);
        }
        Some(if v.len() == 1 { v.pop()? } else { Expr::Or(v) })
    }
    fn and(t: &[&str], p: &mut usize) -> Option<Expr> {
        let mut v = vec![Self::with(t, p)?];
        while t.get(*p).is_some_and(|x| x.eq_ignore_ascii_case("and")) {
            *p += 1;
            v.push(Self::with(t, p)?);
        }
        Some(if v.len() == 1 { v.pop()? } else { Expr::And(v) })
    }
    fn with(t: &[&str], p: &mut usize) -> Option<Expr> {
        let a = Self::atom(t, p)?;
        if t.get(*p).is_some_and(|x| x.eq_ignore_ascii_case("with")) {
            *p += 1;
            let exc = t.get(*p)?.to_string();
            *p += 1;
            return Some(Expr::With(Box::new(a), exc));
        }
        Some(a)
    }
    fn atom(t: &[&str], p: &mut usize) -> Option<Expr> {
        let tok = *t.get(*p)?;
        if tok == "(" {
            *p += 1;
            let e = Self::or(t, p)?;
            if t.get(*p) != Some(&")") {
                return None;
            }
            *p += 1;
            return Some(e);
        }
        // An id may be several words ("Apache License 2.0"): take words up to an operator.
        let mut words = Vec::new();
        while let Some(w) = t.get(*p) {
            if ["and", "or", "with"].contains(&w.to_ascii_lowercase().as_str()) || *w == "(" || *w == ")" {
                break;
            }
            words.push(*w);
            *p += 1;
        }
        normalize_term(&words.join(" ")).map(Expr::Id)
    }
    fn render(&self, top: bool) -> String {
        match self {
            Expr::Id(s) => s.clone(),
            Expr::With(e, x) => format!("{} WITH {x}", e.render(false)),
            Expr::And(v) => {
                let s = v.iter().map(|e| e.render(false)).collect::<Vec<_>>().join(" AND ");
                if top { s } else { format!("({s})") }
            }
            Expr::Or(v) => {
                let mut parts: Vec<String> = v.iter().map(|e| e.render(false)).collect();
                parts.dedup();
                let s = parts.join(" OR ");
                if top || parts.len() == 1 { s } else { format!("({s})") }
            }
        }
    }
    fn class(&self) -> Class {
        match self {
            Expr::Id(s) => class_of_id(s),
            Expr::With(e, _) => e.class(),
            Expr::And(v) => v.iter().map(Expr::class).max().unwrap_or(Class::Unknown),
            Expr::Or(v) => v.iter().map(Expr::class).min().unwrap_or(Class::Unknown),
        }
    }
    fn ids(&self, out: &mut Vec<String>) {
        match self {
            Expr::Id(s) => out.push(s.clone()),
            Expr::With(e, _) => e.ids(out),
            Expr::And(v) | Expr::Or(v) => v.iter().for_each(|e| e.ids(out)),
        }
    }
}

/// The license ids in an expression.
pub fn ids(expr: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(e) = Expr::parse(expr) {
        e.ids(&mut out);
    }
    out
}

/// True when every choice of an OR needs only ids from `allowed`.
fn satisfies(expr: &str, allowed: &[String]) -> bool {
    fn go(e: &Expr, a: &[String]) -> bool {
        match e {
            Expr::Id(s) => a.iter().any(|x| x.eq_ignore_ascii_case(s)),
            Expr::With(e, _) => go(e, a),
            Expr::And(v) => v.iter().all(|e| go(e, a)),
            Expr::Or(v) => v.iter().any(|e| go(e, a)),
        }
    }
    Expr::parse(expr).is_some_and(|e| go(&e, allowed))
}

fn class_of_id(id: &str) -> Class {
    let u = id.to_ascii_uppercase();
    let any = |p: &[&str]| p.iter().any(|x| u.starts_with(x));
    if any(&["CC0", "UNLICENSE", "LICENSEREF-PUBLICDOMAIN", "0BSD", "WTFPL", "MIT-0"]) {
        Class::PublicDomain
    } else if any(&["AGPL"]) {
        Class::NetworkCopyleft
    } else if any(&["LGPL", "MPL", "EPL", "CDDL", "CPL", "MS-RL", "CC-BY-SA"]) {
        Class::WeakCopyleft
    } else if any(&["GPL", "EUPL", "OSL", "CECILL"]) {
        Class::StrongCopyleft
    } else if any(&[
        "SSPL",
        "BUSL",
        "FSL-",
        "ELASTIC",
        "POLYFORM",
        "CC-BY-NC",
        "LICENSEREF-PROPRIETARY",
        "COMMONS-CLAUSE",
    ]) {
        Class::Restricted
    } else if any(&[
        "MIT",
        "APACHE",
        "BSD",
        "ISC",
        "CDLA-PERMISSIVE",
        "ZLIB",
        "PSF",
        "PYTHON",
        "BSL-1.0",
        "UNICODE",
        "X11",
        "HPND",
        "ARTISTIC",
        "BLUEOAK",
        "CC-BY-",
        "OFL",
        "NCSA",
        "POSTGRESQL",
        "CURL",
        "MS-PL",
        "OPENSSL",
        "UPL",
        "W3C",
        "AFL",
        "ZPL",
        "BOOST",
    ]) {
        Class::Permissive
    } else {
        Class::Unknown
    }
}

/// The class of an SPDX expression: an OR picks the least restrictive choice, an AND the most.
pub fn classify(expr: &str) -> Class {
    Expr::parse(expr).map(|e| e.class()).unwrap_or(Class::Unknown)
}

/// Recognize a license from its full text (LICENSE files, pasted metadata).
pub fn detect_text(text: &str) -> Option<String> {
    let head: String = text.chars().take(6000).collect();
    let t = head.to_ascii_lowercase().split_whitespace().collect::<Vec<_>>().join(" ");
    let has = |s: &str| t.contains(s);
    Some(
        if has("gnu affero general public license") {
            "AGPL-3.0-only"
        } else if has("gnu lesser general public license") || has("gnu library general public license") {
            if has("version 3") { "LGPL-3.0-only" } else { "LGPL-2.1-only" }
        } else if has("gnu general public license") {
            if has("version 3") { "GPL-3.0-only" } else { "GPL-2.0-only" }
        } else if has("server side public license") {
            "SSPL-1.0"
        } else if has("business source license") {
            "BUSL-1.1"
        } else if has("functional source license") {
            // Source-available for two years, then the "future license" named here.
            if has("apache license") || has("apache 2.0 future license") { "FSL-1.1-ALv2" } else { "FSL-1.1-MIT" }
        } else if has("elastic license 2.0") {
            "Elastic-2.0"
        } else if has("polyform noncommercial") {
            "PolyForm-Noncommercial-1.0.0"
        } else if has("mozilla public license") && has("2.0") {
            "MPL-2.0"
        } else if has("eclipse public license") {
            if has("v 2.0") || has("version 2.0") { "EPL-2.0" } else { "EPL-1.0" }
        } else if has("apache license") && has("version 2.0") {
            "Apache-2.0"
        } else if has("boost software license") {
            "BSL-1.0"
        } else if has("this is free and unencumbered software released into the public domain") {
            "Unlicense"
        } else if has("permission is hereby granted, free of charge") {
            "MIT"
        } else if has("redistribution and use in source and binary forms") {
            if has("neither the name") || has("names of its contributors") { "BSD-3-Clause" } else { "BSD-2-Clause" }
        } else if has("permission to use, copy, modify, and/or distribute this software")
            || has("permission to use, copy, modify, and distribute this software for any purpose with or without fee")
        {
            "ISC"
        } else if has("python software foundation license") {
            "PSF-2.0"
        } else {
            return None;
        }
        .to_string(),
    )
}

// ---- project license ----

#[derive(Debug, Clone, Serialize)]
pub struct ProjectLicense {
    /// SPDX expression, or None when the project declares no license (all rights reserved).
    pub spdx: Option<String>,
    pub class: Class,
    /// Where it was found (a file path, or `.gittem/licenses.yaml`).
    pub source: Option<String>,
}

pub fn project_license(root: &Path, policy: &Policy) -> ProjectLicense {
    let mk = |spdx: String, source: String| ProjectLicense {
        class: classify(&spdx),
        spdx: Some(spdx),
        source: Some(source),
    };
    if let Some(p) = &policy.project
        && let Some(s) = normalize(p)
    {
        return mk(s, ".gittem/licenses.yaml".into());
    }
    for name in
        ["LICENSE", "LICENSE.md", "LICENSE.txt", "LICENCE", "LICENCE.md", "COPYING", "COPYING.md", "LICENSE-MIT"]
    {
        if let Ok(text) = std::fs::read_to_string(root.join(name))
            && let Some(s) = detect_text(&text)
        {
            return mk(s, name.into());
        }
    }
    if let Ok(Ok(t)) = std::fs::read_to_string(root.join("Cargo.toml")).map(|s| s.parse::<toml::Table>()) {
        let lic = t
            .get("package")
            .and_then(|p| p.get("license"))
            .or_else(|| t.get("workspace").and_then(|w| w.get("package")).and_then(|p| p.get("license")));
        if let Some(s) = lic.and_then(|v| v.as_str()).and_then(normalize) {
            return mk(s, "Cargo.toml".into());
        }
    }
    if let Ok(Ok(t)) = std::fs::read_to_string(root.join("pyproject.toml")).map(|s| s.parse::<toml::Table>()) {
        let lic = t.get("project").and_then(|p| p.get("license"));
        let s = lic.and_then(|v| {
            v.as_str().map(String::from).or_else(|| v.get("text").and_then(|x| x.as_str()).map(String::from))
        });
        if let Some(s) = s.as_deref().and_then(normalize) {
            return mk(s, "pyproject.toml".into());
        }
    }
    if let Ok(Ok(v)) =
        std::fs::read_to_string(root.join("package.json")).map(|s| serde_json::from_str::<serde_json::Value>(&s))
        && let Some(s) = v["license"].as_str().and_then(normalize)
    {
        return mk(s, "package.json".into());
    }
    ProjectLicense { spdx: None, class: Class::Restricted, source: None }
}

// ---- policy ----

/// `.gittem/licenses.yaml`
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    /// The project's own license, if no LICENSE file says it.
    pub project: Option<String>,
    /// How the software reaches users: `distributed` (default: shipped binaries, packages,
    /// apps, firmware), `saas` (only run as a service), or `internal` (never leaves the company).
    pub distribution: Option<String>,
    /// If set, only these licenses (SPDX ids) are allowed.
    #[serde(default)]
    pub allow: Vec<String>,
    /// Licenses that are never allowed.
    #[serde(default)]
    pub deny: Vec<String>,
    /// Packages (names or purls) exempt from checks, e.g. after a legal review.
    #[serde(default)]
    pub ignore: Vec<String>,
}

pub fn load_policy(root: &Path) -> anyhow::Result<Policy> {
    let p = root.join(".gittem/licenses.yaml");
    if !p.exists() {
        return Ok(Policy::default());
    }
    serde_yaml_ng::from_str(&std::fs::read_to_string(&p)?).map_err(|e| anyhow::anyhow!(".gittem/licenses.yaml: {e}"))
}

#[derive(Debug, Clone, Serialize)]
pub struct Finding {
    /// error | warning | info
    pub severity: &'static str,
    pub purl: String,
    pub name: String,
    pub version: String,
    pub license: Option<String>,
    pub class: Class,
    pub rule: &'static str,
    pub message: String,
}

pub struct Dep<'a> {
    pub purl: &'a str,
    pub name: &'a str,
    pub version: &'a str,
    pub license: Option<&'a str>,
    pub dev: bool,
}

/// Check dependencies against the project license and the policy.
pub fn check(project: &ProjectLicense, policy: &Policy, deps: &[Dep]) -> Vec<Finding> {
    let dist = policy.distribution.as_deref().unwrap_or("distributed");
    let proj = project.spdx.as_deref().unwrap_or("no declared license (all rights reserved)");
    let proj_gpl = project.class == Class::StrongCopyleft || project.class == Class::NetworkCopyleft;
    let proj_agpl = project.class == Class::NetworkCopyleft;
    let ids_in =
        |expr: &str, list: &[String]| ids(expr).iter().any(|id| list.iter().any(|x| x.eq_ignore_ascii_case(id)));
    let mut out = Vec::new();
    for d in deps {
        if policy.ignore.iter().any(|i| i == d.name || i == d.purl) {
            continue;
        }
        let class = d.license.map(classify).unwrap_or(Class::Unknown);
        let mut push = |severity: &'static str, rule: &'static str, message: String| {
            // Dev-only dependencies don't ship: one step softer.
            let severity = if d.dev && severity == "error" {
                "warning"
            } else if d.dev && severity == "warning" {
                "info"
            } else {
                severity
            };
            out.push(Finding {
                severity,
                purl: d.purl.into(),
                name: d.name.into(),
                version: d.version.into(),
                license: d.license.map(String::from),
                class,
                rule,
                message,
            });
        };
        let lic = d.license.unwrap_or("?");
        if let Some(l) = d.license {
            if ids_in(l, &policy.deny) {
                push("error", "denied", format!("{lic} is on the deny list in .gittem/licenses.yaml"));
                continue;
            }
            if !policy.allow.is_empty() && !satisfies(l, &policy.allow) {
                push("error", "not-allowed", format!("{lic} is not on the allow list in .gittem/licenses.yaml"));
                continue;
            }
        }
        match class {
            Class::Unknown => push(
                "warning",
                "unknown",
                if d.license.is_some() {
                    format!("unrecognized license `{lic}`: review it")
                } else {
                    "no license found: without one you have no right to use or ship it".into()
                },
            ),
            Class::Restricted => push(
                "error",
                "restricted",
                format!(
                    "{lic} has source-available or non-commercial terms: commercial use or offering it as a service may be prohibited"
                ),
            ),
            Class::NetworkCopyleft if !proj_agpl => {
                let sev = if dist == "internal" { "warning" } else { "error" };
                push(
                    sev,
                    "network-copyleft",
                    format!(
                        "{lic}: users interacting with it over a network must be offered the source of the combined work, which conflicts with {proj}"
                    ),
                )
            }
            Class::StrongCopyleft if !proj_gpl => {
                let (sev, why) = match dist {
                    "saas" => (
                        "warning",
                        "fine while only run as a service, but shipping it (apps, binaries, firmware, on-prem) requires releasing the combined work under the same license",
                    ),
                    "internal" => (
                        "info",
                        "fine for internal use; shipping it outside the company requires releasing the combined work under the same license",
                    ),
                    _ => ("error", "a distributed combined work must be released under the same license"),
                };
                push(sev, "strong-copyleft", format!("{lic} in a {proj} project: {why}"))
            }
            Class::WeakCopyleft if !proj_gpl => {
                if lic.to_ascii_uppercase().contains("LGPL") && dist == "distributed" {
                    push(
                        "warning",
                        "weak-copyleft",
                        format!(
                            "{lic}: link it dynamically and let users replace it; modifications to it must be shared"
                        ),
                    )
                } else {
                    push("info", "weak-copyleft", format!("{lic}: changes to its own files must be shared under {lic}"))
                }
            }
            _ => {}
        }
    }
    out.sort_by_key(|f| {
        (
            match f.severity {
                "error" => 0,
                "warning" => 1,
                _ => 2,
            },
            f.name.clone(),
        )
    });
    out
}

/// Count of each class, for summaries.
pub fn class_counts<'a>(licenses: impl Iterator<Item = Option<&'a str>>) -> BTreeMap<&'static str, usize> {
    let mut m = BTreeMap::new();
    for l in licenses {
        *m.entry(l.map(classify).unwrap_or(Class::Unknown).label()).or_default() += 1;
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_common_spellings() {
        assert_eq!(normalize("MIT License").as_deref(), Some("MIT"));
        assert_eq!(normalize("License :: OSI Approved :: Apache Software License").as_deref(), Some("Apache-2.0"));
        assert_eq!(normalize("MIT/Apache-2.0").as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(normalize("(MIT OR Apache-2.0)").as_deref(), Some("MIT OR Apache-2.0"));
        assert_eq!(normalize("GPLv3+").as_deref(), Some("GPL-3.0-or-later"));
        assert_eq!(
            normalize("GNU Lesser General Public License v2 or later (LGPLv2+)").as_deref(),
            Some("LGPL-2.1-or-later")
        );
        assert_eq!(normalize("AGPL-3.0").as_deref(), Some("AGPL-3.0-only"));
        assert_eq!(normalize("BSD").as_deref(), Some("BSD-3-Clause"));
        assert_eq!(normalize("UNKNOWN"), None);
        assert_eq!(normalize("Apache-2.0 AND MIT").as_deref(), Some("Apache-2.0 AND MIT"));
        assert_eq!(
            normalize("CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception").as_deref(),
            Some("CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception")
        );
        assert_eq!(
            normalize("ISC AND (Apache-2.0 OR ISC) AND OpenSSL").as_deref(),
            Some("ISC AND (Apache-2.0 OR ISC) AND OpenSSL")
        );
        assert_eq!(normalize("Apache License, Version 2.0").as_deref(), Some("Apache-2.0"));
        assert_eq!(
            normalize("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT").as_deref(),
            Some("Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT")
        );
    }

    #[test]
    fn classifies_expressions() {
        assert_eq!(classify("MIT OR Apache-2.0"), Class::Permissive);
        assert_eq!(classify("GPL-2.0-only OR MIT"), Class::Permissive);
        assert_eq!(classify("(MIT AND GPL-3.0-only)"), Class::StrongCopyleft);
        assert_eq!(classify("LGPL-3.0-only"), Class::WeakCopyleft);
        assert_eq!(classify("AGPL-3.0-only"), Class::NetworkCopyleft);
        assert_eq!(classify("BUSL-1.1"), Class::Restricted);
        assert_eq!(classify("CC0-1.0"), Class::PublicDomain);
        assert_eq!(classify("Foo-1"), Class::Unknown);
        assert_eq!(classify("ISC AND (Apache-2.0 OR ISC) AND OpenSSL"), Class::Permissive);
        assert_eq!(classify("Apache-2.0 WITH LLVM-exception"), Class::Permissive);
        assert_eq!(classify("MIT AND (LGPL-2.1-only OR BSD-3-Clause)"), Class::Permissive);
        assert!(satisfies("MIT OR GPL-3.0-only", &["MIT".into()]));
        assert!(!satisfies("MIT AND GPL-3.0-only", &["MIT".into()]));
    }

    #[test]
    fn detects_license_texts() {
        assert_eq!(
            detect_text("MIT License\n\nPermission is hereby granted, free of charge, to any person").as_deref(),
            Some("MIT")
        );
        assert_eq!(
            detect_text("GNU GENERAL PUBLIC LICENSE\n Version 3, 29 June 2007").as_deref(),
            Some("GPL-3.0-only")
        );
        assert_eq!(detect_text("Apache License\nVersion 2.0, January 2004").as_deref(), Some("Apache-2.0"));
    }

    #[test]
    fn flags_misuse() {
        let mit = ProjectLicense { spdx: Some("MIT".into()), class: Class::Permissive, source: None };
        let deps = [
            Dep { purl: "pkg:pypi/a@1", name: "a", version: "1", license: Some("GPL-3.0-only"), dev: false },
            Dep { purl: "pkg:pypi/b@1", name: "b", version: "1", license: Some("MIT"), dev: false },
            Dep { purl: "pkg:pypi/c@1", name: "c", version: "1", license: None, dev: false },
            Dep { purl: "pkg:pypi/d@1", name: "d", version: "1", license: Some("GPL-3.0-only"), dev: true },
            Dep { purl: "pkg:npm/e@1", name: "e", version: "1", license: Some("AGPL-3.0-only"), dev: false },
        ];
        let f = check(&mit, &Policy::default(), &deps);
        let by = |n: &str| f.iter().find(|x| x.name == n).map(|x| (x.severity, x.rule));
        assert_eq!(by("a"), Some(("error", "strong-copyleft")));
        assert_eq!(by("b"), None);
        assert_eq!(by("c"), Some(("warning", "unknown")));
        assert_eq!(by("d"), Some(("warning", "strong-copyleft")));
        assert_eq!(by("e"), Some(("error", "network-copyleft")));
        // Run only as a service: GPL is a warning, AGPL still an error.
        let saas = Policy { distribution: Some("saas".into()), ..Default::default() };
        let f = check(&mit, &saas, &deps);
        assert_eq!(f.iter().find(|x| x.name == "a").map(|x| x.severity), Some("warning"));
        assert_eq!(f.iter().find(|x| x.name == "e").map(|x| x.severity), Some("error"));
        // A GPL project may use GPL code.
        let gpl = ProjectLicense { spdx: Some("GPL-3.0-only".into()), class: Class::StrongCopyleft, source: None };
        assert!(check(&gpl, &Policy::default(), &deps).iter().all(|x| x.name != "a"));
    }
}

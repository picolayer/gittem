//! `gm deps` and `gm sbom`: the packages the lockfiles pin, as a report with license and
//! vulnerability checks, or as a software bill of materials.

use std::path::PathBuf;

use crate::deps;

/// How bad an advisory is, worst first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, clap::ValueEnum)]
pub(crate) enum Severity {
    Critical,
    High,
    #[value(alias = "medium")]
    Moderate,
    Low,
}

impl Severity {
    /// None: the advisory doesn't say, or says a word we don't know.
    fn of(v: Option<&str>) -> Option<Severity> {
        clap::ValueEnum::from_str(v?, true).ok()
    }

    /// Whether a gate at this severity stops an advisory of severity `v`. One that doesn't say how
    /// bad it is could be anything.
    fn stops(self, v: Option<&str>) -> bool {
        Severity::of(v).is_none_or(|s| s <= self)
    }
}

/// `gm deps`: the dependency report; with --check, exit 1 on license errors or vulnerabilities.
pub(crate) async fn deps(
    repo: PathBuf,
    offline: bool,
    check: bool,
    fail_on: Option<Severity>,
    json: bool,
) -> anyhow::Result<()> {
    let mut inv = deps::inventory(&repo, None)?;
    if !offline && !deps::offline() {
        deps::enrich(&mut inv, &repo).await?;
    }
    if json {
        println!("{}", serde_json::to_string_pretty(&inv)?);
    } else {
        print!("{}", render_deps(&inv));
    }
    let check = check || fail_on.is_some();
    let mut vuln_fail = false;
    if let Some(at) = fail_on {
        let severities = || inv.components.iter().flat_map(|c| &c.vulns).map(|v| v.severity.as_deref());
        vuln_fail = severities().any(|v| at.stops(v));
        let unknown = severities().filter(|v| Severity::of(*v).is_none()).count();
        if unknown > 0 {
            eprintln!("error: {unknown} advisories don't say how severe they are: they fail every --fail-on");
        }
        // Nothing found because nothing was looked up isn't a pass.
        let (left, of) = (inv.summary.advisories_unchecked, inv.summary.public);
        if left > 0 {
            eprintln!("error: {left} of {of} public packages weren't looked up, so --fail-on can't pass");
            vuln_fail = true;
        }
    }
    let mut unread = false;
    if check {
        for f in inv.unreadable() {
            eprintln!("error: couldn't check {f}");
            unread = true;
        }
    }
    if check && (unread || inv.summary.license_errors > 0 || vuln_fail) {
        std::process::exit(1);
    }
    Ok(())
}

/// `gm sbom`: a software bill of materials, CycloneDX or SPDX.
pub(crate) async fn sbom(repo: PathBuf, format: String, out: Option<PathBuf>, offline: bool) -> anyhow::Result<()> {
    let mut inv = deps::inventory(&repo, None)?;
    if !offline && !deps::offline() {
        deps::enrich(&mut inv, &repo).await?;
    }
    if !inv.unsupported.is_empty() {
        eprintln!("warning: incomplete, not read: {}", inv.unsupported.join(", "));
    }
    let name = std::fs::canonicalize(&repo)?
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".into());
    let doc = match format.as_str() {
        "cyclonedx" | "cdx" => deps::cyclonedx(&inv, &name),
        "spdx" => deps::spdx(&inv, &name),
        f => anyhow::bail!("unknown format `{f}`: use cyclonedx or spdx"),
    };
    let text = serde_json::to_string_pretty(&doc)?;
    match out {
        Some(p) => {
            std::fs::write(&p, text)?;
            eprintln!("wrote {} ({} components)", p.display(), inv.components.len());
        }
        None => println!("{text}"),
    }
    Ok(())
}

fn render_deps(inv: &deps::Inventory) -> String {
    use std::fmt::Write;
    let s = &inv.summary;
    let mut o = String::new();
    let _ = writeln!(
        o,
        "{} packages ({} direct, {} dev-only) from {} lockfile(s) in {} ms",
        s.total,
        s.direct,
        s.dev,
        inv.lockfiles.len(),
        inv.duration_ms
    );
    let _ = writeln!(
        o,
        "  by ecosystem: {}",
        s.by_ecosystem.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        o,
        "  licenses: {} of {} known; {}",
        s.license_known,
        s.total,
        s.by_license_class.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", ")
    );
    let _ = writeln!(
        o,
        "  project license: {} ({}), distribution: {}",
        inv.project.spdx.as_deref().unwrap_or("none declared"),
        inv.project.source.as_deref().unwrap_or("no LICENSE file"),
        inv.distribution
    );
    if inv.enrichment.status != "none" {
        let _ = writeln!(
            o,
            "  online ({} looked up in {} ms): {} vulnerable packages{} ({} advisories: {}), {} outdated, {} deprecated",
            inv.enrichment.looked_up,
            inv.enrichment.duration_ms,
            s.vulnerable,
            if s.vulnerable == 0 {
                String::new()
            } else {
                format!(
                    " [{}]",
                    s.vulnerable_used_as.iter().map(|(k, v)| format!("{v} {k}")).collect::<Vec<_>>().join(", ")
                )
            },
            s.vulns,
            s.vulns_by_severity.iter().map(|(k, v)| format!("{k} {v}")).collect::<Vec<_>>().join(", "),
            s.outdated,
            s.deprecated
        );
        for e in &inv.enrichment.errors {
            let _ = writeln!(o, "  ! {e}");
        }
        if s.advisories_unchecked > 0 {
            let _ = writeln!(
                o,
                "  ! {} of {} public packages not looked up for vulnerabilities",
                s.advisories_unchecked, s.public
            );
        }
    } else if s.public > 0 {
        let _ = writeln!(o, "  offline: not looked up for vulnerabilities, newer versions or deprecation");
    }
    if !inv.unsupported.is_empty() {
        let _ = writeln!(o, "  not read: {}", inv.unsupported.join(", "));
    }
    if !inv.findings.is_empty() {
        let _ = writeln!(o, "\nlicense findings: {} error(s), {} warning(s)", s.license_errors, s.license_warnings);
        for f in inv.findings.iter().filter(|f| f.severity != "info").take(40) {
            let _ = writeln!(o, "  {:<7} {}@{}  {}", f.severity, f.name, f.version, f.message);
        }
    }
    let mut vul: Vec<&deps::Component> = inv.components.iter().filter(|c| !c.vulns.is_empty()).collect();
    vul.sort_by_key(|c| {
        (
            match c.used_as {
                "runtime" => 0,
                "dev" => 1,
                _ => 2,
            },
            c.vulns
                .iter()
                .map(|v| match v.severity.as_deref() {
                    Some("critical") => 0,
                    Some("high") => 1,
                    Some("moderate") => 2,
                    _ => 3,
                })
                .min(),
            c.name.clone(),
        )
    });
    if !vul.is_empty() {
        let _ = writeln!(o, "\nvulnerable:");
        for c in vul.iter().take(30) {
            let fix =
                c.vulns.iter().filter_map(|v| v.fixed.as_deref()).max_by(|a, b| a.len().cmp(&b.len()).then(a.cmp(b)));
            let worst = c
                .vulns
                .iter()
                .filter_map(|v| v.severity.as_deref())
                .min_by_key(|s| match *s {
                    "critical" => 0,
                    "high" => 1,
                    "moderate" | "medium" => 2,
                    _ => 3,
                })
                .unwrap_or("?");
            let by: Vec<&str> = c
                .required_by
                .iter()
                .take(3)
                .map(|r| if r == "(project)" { "its own package" } else { r.as_str() })
                .collect();
            let _ = writeln!(
                o,
                "  {}@{}  {} advisories (worst: {worst}){}  [{}]",
                c.name,
                c.version,
                c.vulns.len(),
                fix.map(|f| format!(", fixed in {f}")).unwrap_or_default(),
                c.used_as,
            );
            let _ = writeln!(
                o,
                "      in {}{}",
                c.lockfiles.join(", "),
                if by.is_empty() { String::new() } else { format!(", required by {}", by.join(", ")) }
            );
        }
    }
    o
}

#[cfg(test)]
mod tests {
    use super::Severity::{self, *};
    use clap::ValueEnum;

    #[test]
    fn a_severity_gate_stops_as_bad_or_worse_and_unknown() {
        for (at, stopped, passed) in [
            (Critical, vec!["critical"], vec!["high", "moderate", "low"]),
            (Moderate, vec!["critical", "HIGH", "medium"], vec!["low"]),
            (Low, vec!["critical", "low"], vec![]),
        ] {
            assert!(stopped.iter().all(|v| at.stops(Some(v))), "{at:?}");
            assert!(!passed.iter().any(|v| at.stops(Some(v))), "{at:?}");
            assert!(at.stops(None) && at.stops(Some("odd")), "{at:?}");
        }
        assert_eq!(<Severity as ValueEnum>::from_str("MEDIUM", true), Ok(Moderate));
        assert!(<Severity as ValueEnum>::from_str("bogus", true).is_err());
    }
}

//! What each agent reads and where they disagree: rules some agents get and others don't, the
//! same rule worded differently, contradicting and repeated rules, pointers, coverage per agent.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use super::readers::{AGENTS, Agent, agent_name};
use super::terms::{Lexicon, Terms};
use super::{AgentCoverage, Finding, Pointer, RuleFile, RuleRef, UnifiedRule};

/// Standing instruction files an agent reads at `scope`, following imports and pointers.
pub(crate) fn effective<'a>(
    files: &'a [RuleFile],
    pointers: &[Pointer],
    agent: &str,
    scope: &str,
) -> Vec<&'a RuleFile> {
    let in_scope = |f: &&RuleFile| f.scope == scope && !f.on_demand && !f.personal;
    let mut set: Vec<&RuleFile> =
        files.iter().filter(in_scope).filter(|f| f.agents.iter().any(|a| a == agent)).collect();
    if agent == "opencode" && !files.iter().any(|f| f.kind == "agents_md" && f.scope == scope) {
        set = files.iter().filter(in_scope).filter(|f| f.kind == "claude_md").collect();
    }
    let mut i = 0;
    while i < set.len() {
        let from = set[i].path.clone();
        for p in pointers.iter().filter(|p| p.from == from) {
            if let Some(t) = files.iter().find(|f| f.path == p.to)
                && !set.iter().any(|f| f.path == t.path)
            {
                set.push(t);
            }
        }
        i += 1;
    }
    set
}

/// Whether an agent reading `set` gets the rule: word for word, or the same rule worded
/// differently (returned, for a drift finding).
fn has_rule(set: &[&RuleFile], norm: &str, lex: &Lexicon) -> (bool, Option<RuleRef>) {
    let rule = lex.of(norm);
    let mut near: Option<RuleRef> = None;
    for f in set {
        for r in &f.rules {
            if r.norm == norm {
                return (true, None);
            }
            if near.is_none() && lex.covers(rule, lex.of(&r.norm)) {
                near = Some(RuleRef { path: f.path.clone(), line: r.line, text: r.text.clone() });
            }
        }
    }
    (near.is_some(), near)
}

pub(super) fn list(items: &[String]) -> String {
    match items.len() {
        0 => String::new(),
        1 => items[0].clone(),
        2 => format!("{} and {}", items[0], items[1]),
        n => format!("{}, and {}", items[..n - 1].join(", "), items[n - 1]),
    }
}

pub(super) fn finding(kind: &str, severity: &str, scope: &str, title: String, detail: String) -> Finding {
    Finding {
        kind: kind.into(),
        severity: severity.into(),
        scope: scope.into(),
        title,
        detail,
        present_in: vec![],
        missing_for: vec![],
        missing_files: vec![],
        rules: vec![],
    }
}

pub(super) fn analyze(
    files: &[RuleFile],
    pointers: &[Pointer],
    aider_configured: bool,
) -> (Vec<AgentCoverage>, Vec<Finding>, Vec<UnifiedRule>) {
    let mut findings = Vec::new();
    let mut unified: Vec<UnifiedRule> = Vec::new();
    let mut missing_count: HashMap<&str, usize> = HashMap::new();
    let lex = Lexicon::new(files.iter().flat_map(|f| f.rules.iter().map(|r| r.norm.as_str())));
    let scopes: BTreeSet<&str> =
        files.iter().filter(|f| !f.on_demand && !f.personal).map(|f| f.scope.as_str()).collect();

    for scope in scopes {
        let sets: Vec<(&str, Vec<&RuleFile>)> = AGENTS
            .iter()
            .map(|a| (a.id, effective(files, pointers, a.id, scope)))
            .filter(|(_, s)| !s.is_empty())
            .collect();
        let disp = if scope.is_empty() { "project root".to_string() } else { format!("{scope}/") };

        // Every distinct rule in this scope, near-duplicates merged.
        let mut seen: Vec<(usize, &Terms)> = Vec::new(); // indexes into `unified` for this scope
        for f in files.iter().filter(|f| f.scope == scope && !f.on_demand && !f.personal) {
            for r in &f.rules {
                let rr = RuleRef { path: f.path.clone(), line: r.line, text: r.text.clone() };
                let terms = lex.of(&r.norm);
                if let Some(&(u, _)) = seen.iter().find(|(_, t)| t.same(terms)) {
                    if !unified[u].sources.iter().any(|s| s.path == rr.path && s.line == rr.line) {
                        unified[u].sources.push(rr);
                    }
                } else {
                    seen.push((unified.len(), terms));
                    unified.push(UnifiedRule {
                        text: r.text.clone(),
                        norm: r.norm.clone(),
                        scope: scope.to_string(),
                        sources: vec![rr],
                        agents: vec![],
                        missing_for: vec![],
                        enforced_by: vec![],
                    });
                }
            }
        }

        // Which agents get each rule; group the gaps by (where it is, which agents lack it).
        #[derive(Default)]
        struct Gap {
            /// The files of the agents that lack the rules.
            missing_files: BTreeSet<String>,
            rules: Vec<RuleRef>,
        }
        let mut gaps: BTreeMap<(Vec<String>, Vec<String>), Gap> = BTreeMap::new();
        let mut drift_seen: HashSet<(String, String)> = HashSet::new();
        for &(u, _) in &seen {
            let mut have = Vec::new();
            let mut lack = Vec::new();
            for (agent, set) in &sets {
                let exact = set.iter().any(|f| f.rules.iter().any(|r| r.norm == unified[u].norm));
                let (any, near) = if exact { (true, None) } else { has_rule(set, &unified[u].norm, &lex) };
                if any {
                    have.push(agent.to_string());
                } else {
                    lack.push(agent.to_string());
                }
                if let Some(n) = near {
                    let first = &unified[u].sources[0];
                    let key = if first.path < n.path {
                        (first.path.clone() + &first.text, n.path.clone() + &n.text)
                    } else {
                        (n.path.clone() + &n.text, first.path.clone() + &first.text)
                    };
                    if first.path != n.path && drift_seen.insert(key) {
                        let mut fd = finding(
                            "drift",
                            "info",
                            scope,
                            format!("Same rule, worded differently in {} and {}", first.path, n.path),
                            "Agents get slightly different instructions. Pick one wording so a change lands everywhere.".into(),
                        );
                        fd.present_in = vec![first.path.clone(), n.path.clone()];
                        fd.rules = vec![first.clone(), n];
                        findings.push(fd);
                    }
                }
            }
            unified[u].agents = have.clone();
            unified[u].missing_for = lack.clone();
            if !have.is_empty() && !lack.is_empty() {
                for a in &lack {
                    *missing_count.entry(AGENTS.iter().find(|x| x.id == a).map(|x| x.id).unwrap_or("")).or_default() +=
                        1;
                }
                let present: BTreeSet<String> = unified[u].sources.iter().map(|s| s.path.clone()).collect();
                let missing_files: BTreeSet<String> = sets
                    .iter()
                    .filter(|(a, _)| lack.iter().any(|l| l == a))
                    .flat_map(|(_, s)| s.iter().filter(|f| !f.is_pointer).map(|f| f.path.clone()))
                    .collect();
                let e = gaps.entry((present.into_iter().collect(), lack)).or_default();
                e.missing_files.extend(missing_files);
                e.rules.push(unified[u].sources[0].clone());
            }
        }
        for ((present, lack), Gap { missing_files, rules }) in gaps {
            let n = rules.len();
            let names: Vec<String> = lack.iter().map(|a| agent_name(a).to_string()).collect();
            let mf: Vec<String> = missing_files.into_iter().collect();
            let mut fd = finding(
                "missing",
                "warning",
                scope,
                format!(
                    "{n} rule{} in {} missing from {}",
                    if n == 1 { "" } else { "s" },
                    list(&present),
                    if mf.is_empty() { list(&names) } else { list(&mf) }
                ),
                format!(
                    "{} {} not get {}. ({})",
                    list(&names),
                    if lack.len() == 1 { "does" } else { "do" },
                    if n == 1 { "this rule" } else { "these rules" },
                    disp
                ),
            );
            fd.present_in = present;
            fd.missing_for = lack;
            fd.missing_files = mf;
            fd.rules = rules;
            findings.push(fd);
        }

        // Conflicts between files read by different agents, and duplicates within a file.
        let scoped: Vec<&RuleFile> = files.iter().filter(|f| f.scope == scope && !f.on_demand && !f.personal).collect();
        let terms: Vec<Vec<&Terms>> =
            scoped.iter().map(|f| f.rules.iter().map(|r| lex.of(&r.norm)).collect()).collect();
        for (i, fa) in scoped.iter().enumerate() {
            for (j, fb) in scoped.iter().enumerate().skip(i) {
                for (ia, ra) in fa.rules.iter().enumerate() {
                    for (ib, rb) in fb.rules.iter().enumerate() {
                        if fa.path == fb.path && ib <= ia {
                            continue;
                        }
                        let (ta, tb) = (terms[i][ia], terms[j][ib]);
                        let conflict = ta.conflicts(tb);
                        if !conflict && !(i == j && ta.repeats(tb)) {
                            continue;
                        }
                        let a = RuleRef { path: fa.path.clone(), line: ra.line, text: ra.text.clone() };
                        let b = RuleRef { path: fb.path.clone(), line: rb.line, text: rb.text.clone() };
                        if conflict {
                            let mut fd = finding(
                                "conflict",
                                "warning",
                                scope,
                                if fa.path == fb.path {
                                    format!("Contradicting rules in {}", fa.path)
                                } else {
                                    format!("{} and {} contradict each other", fa.path, fb.path)
                                },
                                "One file asks for what the other forbids. Agents reading both get mixed signals."
                                    .into(),
                            );
                            fd.present_in = vec![fa.path.clone(), fb.path.clone()];
                            fd.rules = vec![a, b];
                            findings.push(fd);
                        } else {
                            let mut fd = finding(
                                "duplicate",
                                "info",
                                scope,
                                format!("Repeated rule in {}", fa.path),
                                "The same rule appears twice in one file.".into(),
                            );
                            fd.present_in = vec![fa.path.clone()];
                            fd.rules = vec![a, b];
                            findings.push(fd);
                        }
                    }
                }
            }
        }
    }

    for p in pointers {
        let (sev, detail) = match p.kind.as_str() {
            "symlink" => ("info", "Both names resolve to one file, so the agents stay in sync."),
            "import" => ("info", "The file pulls the other in with an @import, so its rules apply too."),
            _ => (
                "warning",
                "The file only points elsewhere. Agents that don't follow the pointer get no rules from it.",
            ),
        };
        let mut fd = finding("pointer", sev, "", format!("{} → {} ({})", p.from, p.to, p.kind), detail.into());
        fd.present_in = vec![p.from.clone(), p.to.clone()];
        findings.push(fd);
    }

    // Coverage per agent.
    let mut agents = Vec::new();
    for Agent { id, name, reads, source, checked } in AGENTS {
        let mut paths: Vec<String> =
            files.iter().filter(|f| f.agents.iter().any(|a| a == id)).map(|f| f.path.clone()).collect();
        let mut note = None;
        if *id == "opencode" {
            let alone = |f: &&RuleFile| {
                f.kind == "claude_md" && !files.iter().any(|g| g.kind == "agents_md" && g.scope == f.scope)
            };
            let fallback: Vec<String> = files.iter().filter(alone).map(|f| f.path.clone()).collect();
            if !fallback.is_empty() {
                note = Some("opencode reads CLAUDE.md in a folder without an AGENTS.md.".to_string());
            }
            paths.extend(fallback);
        }
        if *id == "aider" && paths.iter().any(|p| p.ends_with("CONVENTIONS.md")) && !aider_configured {
            note = Some(
                "CONVENTIONS.md is only loaded with `read: CONVENTIONS.md` in .aider.conf.yml or --read.".to_string(),
            );
        }
        let mut norms: HashSet<&str> = HashSet::new();
        for scope in files.iter().map(|f| f.scope.as_str()).collect::<BTreeSet<_>>() {
            for f in effective(files, pointers, id, scope) {
                norms.extend(f.rules.iter().map(|r| r.norm.as_str()));
            }
        }
        let standing = files.iter().any(|f| paths.contains(&f.path) && !f.on_demand && !f.personal);
        agents.push(AgentCoverage {
            id: id.to_string(),
            name: name.to_string(),
            reads: reads.to_string(),
            source: source.to_string(),
            checked: checked.to_string(),
            files: paths,
            rules: norms.len(),
            missing: missing_count.get(id).copied().unwrap_or(0),
            has_instructions: standing,
            note,
        });
    }
    let covered = agents.iter().filter(|a| a.has_instructions).count();
    let uncovered: Vec<&AgentCoverage> = agents.iter().filter(|a| !a.has_instructions).collect();
    if covered > 0 && !uncovered.is_empty() {
        let names: Vec<String> = uncovered.iter().map(|a| a.name.clone()).collect();
        let mut fd = finding(
            "uncovered",
            "info",
            "",
            format!(
                "{} agent{} get no project instructions",
                uncovered.len(),
                if uncovered.len() == 1 { "" } else { "s" }
            ),
            format!("{} read none of the files in this project.", list(&names)),
        );
        fd.missing_for = uncovered.iter().map(|a| a.id.clone()).collect();
        findings.push(fd);
    }
    let rank = |f: &Finding| {
        (
            match f.kind.as_str() {
                "conflict" => 0,
                "missing" => 1,
                "drift" => 2,
                "pointer" => 3,
                "duplicate" => 4,
                _ => 5,
            },
            f.severity != "warning",
        )
    };
    findings.sort_by_key(|f| rank(f));
    (agents, findings, unified)
}

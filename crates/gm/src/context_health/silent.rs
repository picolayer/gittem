//! Instructions that are there and never reach the agent, which nothing says: a rule limited to
//! paths no file has, a setting its agent doesn't read, an `AGENTS.md` that a `CLAUDE.md` hides.

use std::path::Path;

use globset::{GlobBuilder, GlobSetBuilder};

use super::mentions::ignored;
use super::repo::Repo;
use super::{finding, plural};
use crate::rules::{Finding, PathSetting, Pointer, RuleFile, RuleRef, effective, front_matter, path_setting};

/// Every setting some agent limits a rule file to paths with.
const PATH_KEYS: &[&str] = &["paths", "globs", "applyTo"];

pub(super) fn check(
    root: &Path,
    repo: &Repo,
    texts: &[(&RuleFile, String)],
    files: &[RuleFile],
    pointers: &[Pointer],
) -> Vec<Finding> {
    let mut out = Vec::new();
    for (f, text) in texts {
        if let Some(s) = path_setting(&f.path) {
            out.extend(unread_setting(f, text, &s));
        }
    }
    out.extend(dead_paths(root, repo, texts));
    out.extend(passed_over(files, pointers));
    out
}

/// The line of the front matter that sets `key`, or holds `text`.
fn line_with(content: &str, want: impl Fn(&str) -> bool) -> usize {
    content.lines().position(want).map_or(1, |i| i + 1)
}

fn sets(line: &str, key: &str) -> bool {
    line.trim_start().strip_prefix(key).is_some_and(|r| r.trim_start().starts_with(':'))
}

/// Front matter limits the file to paths in a way its agent doesn't read.
fn unread_setting(f: &RuleFile, text: &str, s: &PathSetting) -> Option<Finding> {
    let front = front_matter(text)?;
    let at = |key: &str| {
        let line = line_with(text, |l| sets(l, key));
        let shown = text.lines().nth(line - 1).unwrap_or_default().trim().to_string();
        vec![RuleRef { path: f.path.clone(), line, text: shown }]
    };
    let own = s.keys[0];
    let v = match front {
        Ok(v) => v,
        // Only Claude Code reads it strictly.
        Err(e) if s.strict => {
            let key = PATH_KEYS
                .iter()
                .find(|k| text.lines().skip(1).take_while(|l| l.trim() != "---").any(|l| sets(l, k)))?;
            return Some(finding(
                "silent",
                "warning",
                &f.scope,
                format!("{}'s front matter isn't valid YAML, so {} ignores it", f.path, s.agent),
                format!(
                    "The rule loads in every session instead of for its paths ({e}). A pattern that starts with `*` needs quotes: `- \"**/*.ts\"`."
                ),
                vec![f.path.clone()],
                at(key),
            ));
        }
        Err(_) => return None,
    };
    if s.keys.iter().any(|k| v.get(*k).is_some()) || v.get("alwaysApply").and_then(|a| a.as_bool()) == Some(true) {
        return None;
    }
    let other = PATH_KEYS.iter().find(|k| v.get(**k).is_some())?;
    Some(finding(
        "silent",
        "warning",
        &f.scope,
        format!("{} sets `{other}`, which {} doesn't read", f.path, s.agent),
        format!(
            "{} limits a rule to paths with `{own}` and ignores other settings without an error, so the paths here have no effect. Rename `{other}` to `{own}`.",
            s.agent
        ),
        vec![f.path.clone()],
        at(other),
    ))
}

/// Rules limited to paths that no file in the repository has.
fn dead_paths(root: &Path, repo: &Repo, texts: &[(&RuleFile, String)]) -> Vec<Finding> {
    // One set for every rule's patterns: each path is matched once.
    let mut set = GlobSetBuilder::new();
    let mut owners: Vec<(usize, String)> = Vec::new();
    let mut invalid: Vec<(usize, String)> = Vec::new();
    for (i, (f, text)) in texts.iter().enumerate() {
        for g in crate::rules::path_globs(&f.path, text) {
            let rel = match g.strip_prefix('/') {
                Some(at_root) => at_root.to_string(),
                None if g.contains('/') => g.clone(),
                None => format!("**/{g}"),
            };
            let base = if f.scope.is_empty() { String::new() } else { format!("{}/", globset::escape(&f.scope)) };
            let full = format!("{base}{}", rel.trim_end_matches('/'));
            match GlobBuilder::new(&full).literal_separator(true).build() {
                Ok(m) => {
                    set.add(m);
                    owners.push((i, g));
                }
                Err(_) => invalid.push((i, g)),
            }
        }
    }
    let Ok(set) = set.build() else { return vec![] };
    let mut alive = vec![false; owners.len()];
    let mut hits = Vec::new();
    for p in &repo.paths {
        set.matches_into(p, &mut hits);
        for h in &hits {
            alive[*h] = true;
        }
    }
    let mut out = Vec::new();
    for (i, (f, text)) in texts.iter().enumerate() {
        let mine = || owners.iter().zip(&alive).filter(|((o, _), _)| *o == i);
        let total = mine().count() + invalid.iter().filter(|(o, _)| *o == i).count();
        let dead: Vec<&String> = mine()
            .filter(|((_, g), alive)| !**alive && !outside_the_scan(root, repo, &f.scope, g))
            .map(|((_, g), _)| g)
            .chain(invalid.iter().filter(|(o, _)| *o == i).map(|(_, g)| g))
            .collect();
        if dead.is_empty() {
            continue;
        }
        let all = dead.len() == total;
        let refs = dead
            .iter()
            .take(super::MAX_REFS)
            .map(|g| RuleRef {
                path: f.path.clone(),
                line: line_with(text, |l| l.contains(g.as_str())),
                text: g.to_string(),
            })
            .collect();
        out.push(finding(
            "silent",
            if all { "warning" } else { "info" },
            &f.scope,
            if all {
                format!("{} never loads: no file matches its paths", f.path)
            } else {
                format!("{} has {} no file matches", f.path, plural(dead.len(), "path", "paths"))
            },
            "The files were moved or removed, or the pattern has a mistake. Update the pattern, or delete it.".into(),
            vec![f.path.clone()],
            refs,
        ));
    }
    out
}

/// Whether a pattern is about files the scan leaves out (ignored by git, generated, dependencies):
/// that it matched none says nothing.
fn outside_the_scan(root: &Path, repo: &Repo, scope: &str, glob: &str) -> bool {
    let g = glob.trim_start_matches('/');
    let full = if scope.is_empty() { g.to_string() } else { format!("{scope}/{g}") };
    let literal = full.split(['*', '?', '[', '{']).next().unwrap_or("");
    let dir = if literal.len() == full.len() { literal } else { literal.rsplit_once('/').map_or("", |(d, _)| d) };
    if !dir.is_empty() && !repo.paths.contains(dir) && root.join(dir).exists() {
        return true;
    }
    let example = full.replace("**/", "").replace("**", "x").replace('*', "x");
    ignored(repo, &example)
}

/// An `AGENTS.md` Claude Code doesn't read, because a `CLAUDE.md` in its folder or above is read
/// instead and doesn't import it. Not reported when the `CLAUDE.md` files say the same.
fn passed_over(files: &[RuleFile], pointers: &[Pointer]) -> Vec<Finding> {
    let mut out = Vec::new();
    for f in files.iter().filter(|f| f.kind == "agents_md" && f.symlink_to.is_none() && !f.rules.is_empty()) {
        if f.agents.iter().any(|a| a == "claude") {
            continue;
        }
        let above = |g: &&RuleFile| crate::rules::hides_agents_md(g, &f.scope);
        let read: Vec<&RuleFile> =
            files.iter().filter(above).flat_map(|g| effective(files, pointers, "claude", &g.scope)).collect();
        if read.iter().any(|g| g.path == f.path) {
            continue;
        }
        let said: Vec<&str> = read.iter().flat_map(|g| g.rules.iter().map(|r| r.norm.as_str())).collect();
        let lost: Vec<RuleRef> = f
            .rules
            .iter()
            .filter(|r| !said.iter().any(|s| crate::rules::same_rule(s, &r.norm)))
            .map(|r| RuleRef { path: f.path.clone(), line: r.line, text: r.text.clone() })
            .collect();
        // The nearest one is the one to add the import to.
        let hiding = files.iter().filter(above).max_by_key(|g| (!g.personal, g.scope.len()));
        let Some(hiding) = hiding.filter(|_| !lost.is_empty()) else { continue };
        let import = if hiding.scope == f.scope { "AGENTS.md" } else { f.path.as_str() };
        let import = if hiding.path.starts_with(".claude/") { format!("../{import}") } else { import.to_string() };
        out.push(finding(
            "silent",
            "warning",
            &f.scope,
            format!("Claude Code doesn't read {}: it reads {} instead", f.path, hiding.path),
            format!(
                "Claude Code reads AGENTS.md only when no CLAUDE.md or CLAUDE.local.md is in its folder or above. {} of its rules are in no file Claude Code reads. Add a line `@{import}` to {}.",
                lost.len(),
                hiding.path
            ),
            vec![f.path.clone(), hiding.path.clone()],
            lost.into_iter().take(super::MAX_REFS).collect(),
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use crate::rules::{Finding, scan};

    fn repo(files: &[(&str, &str)]) -> PathBuf {
        let d = std::env::temp_dir().join(format!("gm-silent-{}", uuid::Uuid::new_v4().simple()));
        for (p, text) in files {
            let p = d.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, text).unwrap();
        }
        d
    }

    fn silent(files: &[(&str, &str)]) -> Vec<Finding> {
        let d = repo(files);
        let r = scan(&d).unwrap();
        std::fs::remove_dir_all(&d).ok();
        r.findings.into_iter().filter(|f| f.kind == "silent").collect()
    }

    #[test]
    fn rules_whose_paths_match_nothing() {
        let got = silent(&[
            (".gitignore", "generated/\n"),
            ("shop/cart/total.py", "x = 1\n"),
            ("web/src/App.tsx", "export {}\n"),
            // Reported: nothing is there.
            (".claude/rules/old.md", "---\npaths:\n  - \"lib/nothing/**\"\n---\n- Keep it small.\n"),
            (".cursor/rules/old.mdc", "---\nglobs: lib/nothing/**/*.ts\nalwaysApply: false\n---\n- Keep it small.\n"),
            (".github/instructions/old.instructions.md", "---\napplyTo: \"lib/nothing/**\"\n---\n- Keep it small.\n"),
            (".claude/rules/half.md", "---\npaths:\n  - \"shop/**/*.py\"\n  - \"shop/till/*.py\"\n---\n- Use cents.\n"),
            // Healthy.
            (".claude/rules/cart.md", "---\npaths: \"shop/cart/**, *.tsx\"\n---\n- Use integers.\n"),
            (".claude/rules/top.md", "---\npaths:\n  - \"/web\"\n---\n- Use the tokens.\n"),
            ("web/.claude/rules/ui.md", "---\npaths:\n  - \"src/*.tsx\"\n---\n- Use the tokens.\n"),
            (".claude/rules/gen.md", "---\npaths:\n  - \"generated/**/*.ts\"\n---\n- Never edit these.\n"),
        ]);
        let mut said: Vec<(&str, &str)> = got.iter().map(|f| (f.title.as_str(), f.severity.as_str())).collect();
        said.sort_unstable();
        assert_eq!(
            said,
            [
                (".claude/rules/half.md has 1 path no file matches", "info"),
                (".claude/rules/old.md never loads: no file matches its paths", "warning"),
                (".cursor/rules/old.mdc never loads: no file matches its paths", "warning"),
                (".github/instructions/old.instructions.md never loads: no file matches its paths", "warning"),
            ]
        );
        let half = got.iter().find(|f| f.title.contains("half")).unwrap();
        assert_eq!((half.rules[0].line, half.rules[0].text.as_str()), (4, "shop/till/*.py"));
    }

    #[test]
    fn settings_the_agent_ignores() {
        let got = silent(&[
            ("web/app.ts", "export {}\n"),
            (".claude/rules/globs.md", "---\nglobs: web/*.ts\n---\n- Use the tokens.\n"),
            (".claude/rules/yaml.md", "---\npaths: **/*.ts\n---\n- Use the tokens.\n"),
            (".cursor/rules/paths.mdc", "---\npaths: web/*.ts\n---\n- Use the tokens.\n"),
            // Healthy: its own setting, none, one for every session, and Cursor's own unquoted form.
            (".claude/rules/ok.md", "---\npaths:\n  - \"**/*.ts\"\n---\n- Use the tokens.\n"),
            (".claude/rules/plain.md", "---\ndescription: Style\n---\n- Use the tokens.\n"),
            (".cursor/rules/ok.mdc", "---\nglobs: **/*.ts\n---\n- Use the tokens.\n"),
            (".cursor/rules/all.mdc", "---\npaths: x\nalwaysApply: true\n---\n- Use the tokens.\n"),
        ]);
        let mut said: Vec<&str> = got.iter().map(|f| f.title.as_str()).collect();
        said.sort_unstable();
        assert_eq!(
            said,
            [
                ".claude/rules/globs.md sets `globs`, which Claude Code doesn't read",
                ".claude/rules/yaml.md's front matter isn't valid YAML, so Claude Code ignores it",
                ".cursor/rules/paths.mdc sets `paths`, which Cursor doesn't read",
            ]
        );
        assert!(got.iter().any(|f| f.detail.ends_with("Rename `globs` to `paths`.")));
    }

    #[test]
    fn an_agents_md_that_claude_code_passes_over() {
        let agents = "# Rules\n- Run `make check` before every commit\n- Never edit applied migrations\n";
        let one = |files: &[(&str, &str)]| silent(files).into_iter().map(|f| (f.title, f.detail)).collect::<Vec<_>>();
        let hidden = one(&[("AGENTS.md", agents), ("CLAUDE.md", "- Never edit applied migrations\n")]);
        assert_eq!(hidden.len(), 1);
        assert_eq!(hidden[0].0, "Claude Code doesn't read AGENTS.md: it reads CLAUDE.md instead");
        assert!(hidden[0].1.contains("1 of its rules") && hidden[0].1.contains("`@AGENTS.md`"), "{}", hidden[0].1);
        // The root's CLAUDE.md hides a folder's AGENTS.md too.
        let nested = one(&[("api/AGENTS.md", agents), ("CLAUDE.md", "- Use pnpm, not npm\n")]);
        assert!(nested[0].1.contains("`@api/AGENTS.md` to CLAUDE.md"), "{}", nested[0].1);
        // Healthy: no CLAUDE.md above it, imported, or the same rules.
        assert!(one(&[("AGENTS.md", agents), ("web/CLAUDE.md", "- Use pnpm, not npm\n")]).is_empty());
        assert!(one(&[("AGENTS.md", agents), ("CLAUDE.md", "@AGENTS.md\n\n- Use pnpm, not npm\n")]).is_empty());
        assert!(one(&[("AGENTS.md", agents), ("CLAUDE.md", agents)]).is_empty());
    }
}

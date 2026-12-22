//! actionlint and zizmor, where they're installed: what they find counts too, each problem once.

use std::path::Path;
use std::process::{Command, Stdio};

use serde_json::Value;

use super::{File, Finding, workflow};

/// The kinds of actionlint's findings that are always a mistake, next to untrusted text. Others go
/// by lists built into it (runner labels, permissions), often older than what GitHub accepts, or
/// name what is only unusual: a matrix value some combinations don't have is empty, not an error.
const ACTIONLINT: &[&str] = &["job-needs", "glob"];

fn output(root: &Path, bin: &str, args: &[&str]) -> Option<String> {
    if !crate::sysdetect::on_path(bin) {
        return None;
    }
    let o = Command::new(bin).args(args).current_dir(root).stdin(Stdio::null()).output().ok()?;
    Some(String::from_utf8_lossy(&o.stdout).into_owned())
}

pub(super) fn add(root: &Path, files: &[File], own: Vec<Finding>, notes: &mut Vec<String>, found: &mut Vec<Finding>) {
    let mut theirs = Vec::new();
    let mut used = Vec::new();
    let mut take = |name: &'static str, got: Option<Option<Vec<Finding>>>| match got {
        None => {}
        Some(None) => {
            notes.push(format!("{name} is installed, but its answer couldn't be read, so its findings are missing"))
        }
        Some(Some(f)) => {
            used.push(name);
            theirs.extend(f);
        }
    };
    let mut args = vec!["-shellcheck=", "-pyflakes=", "-format", "{{json .}}"];
    args.extend(files.iter().map(|f| f.path.as_str()));
    take("actionlint", output(root, "actionlint", &args).map(|t| actionlint(&t)));
    let args = ["--offline", "--no-progress", "--format", "sarif", ".github"];
    take("zizmor", output(root, "zizmor", &args).map(|t| zizmor(&t)));
    theirs.retain(|t| {
        let text = files.iter().find(|f| f.path == t.file).map_or("", |f| f.text.as_str());
        t.rule != "injection" || workflow::goes_into_script(text, t.line, &t.about)
    });
    if !used.is_empty() {
        notes.push(format!("with the findings of {}", used.join(" and ")));
    }
    merge(theirs, own, found);
}

/// Their findings and ours, each problem once. They name the `run:` a script starts at and ours
/// name the line in it, so where both have one, ours stays.
fn merge(theirs: Vec<Finding>, own: Vec<Finding>, found: &mut Vec<Finding>) {
    let same = |t: &Finding, o: &Finding| {
        t.rule == o.rule && t.file == o.file && o.line + 1 >= t.line && (t.about == o.about || o.line <= t.line + 30)
    };
    found.extend(theirs.into_iter().filter(|t| !own.iter().any(|o| same(t, o))));
    found.extend(own);
}

fn actionlint(text: &str) -> Option<Vec<Finding>> {
    let v: Vec<Value> = serde_json::from_str(text.trim()).ok()?;
    let s = |x: &Value, k: &str| x[k].as_str().unwrap_or("").to_string();
    Some(
        v.iter()
            .filter(|x| ACTIONLINT.contains(&x["kind"].as_str().unwrap_or("")) || s(x, "message").contains("untrusted"))
            .map(|x| {
                let (kind, text) = (s(x, "kind"), s(x, "message"));
                let injection = text.contains("untrusted");
                Finding {
                    rule: if injection { "injection".into() } else { format!("actionlint/{kind}") },
                    file: s(x, "filepath"),
                    line: x["line"].as_u64().unwrap_or(0) as usize,
                    about: if injection { text.split('"').nth(1).unwrap_or("").to_string() } else { kind },
                    text: format!("{text} (actionlint)"),
                }
            })
            .collect(),
    )
}

/// zizmor's findings in SARIF, the format it shares with other scanners. Its notes are left out.
fn zizmor(text: &str) -> Option<Vec<Finding>> {
    let v: Value = serde_json::from_str(text.trim()).ok()?;
    let results = v["runs"].as_array()?.iter().flat_map(|r| r["results"].as_array().into_iter().flatten());
    Some(
        results
            .filter(|r| r["level"] != "note")
            .map(|r| {
                let id = r["ruleId"].as_str().unwrap_or("");
                let id = id.strip_prefix("zizmor/").unwrap_or(id);
                let at = &r["locations"][0]["physicalLocation"];
                Finding {
                    rule: if id == "template-injection" { "injection".into() } else { format!("zizmor/{id}") },
                    file: at["artifactLocation"]["uri"].as_str().unwrap_or("").trim_start_matches("./").to_string(),
                    line: at["region"]["startLine"].as_u64().unwrap_or(0) as usize,
                    about: id.to_string(),
                    text: format!("{} (zizmor)", r["message"]["text"].as_str().unwrap_or(id)),
                }
            })
            .collect(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_problem_both_find_is_listed_once() {
        let a = r#"[{"message":"\"github.head_ref\" is potentially untrusted. avoid using it directly in inline scripts","filepath":".github/workflows/a.yml","line":9,"kind":"expression"},
            {"message":"label \"x\" is unknown","filepath":".github/workflows/a.yml","line":3,"kind":"runner-label"}]"#;
        let theirs = actionlint(a).unwrap();
        assert_eq!(theirs.len(), 1);
        assert_eq!((theirs[0].rule.as_str(), theirs[0].about.as_str()), ("injection", "github.head_ref"));
        let z = r#"{"runs":[{"results":[
            {"ruleId":"zizmor/excessive-permissions","level":"warning","message":{"text":"overly broad permissions"},
             "locations":[{"physicalLocation":{"artifactLocation":{"uri":".github/workflows/b.yml"},"region":{"startLine":4}}}]},
            {"ruleId":"zizmor/anonymous-definition","level":"note","message":{"text":"no name"},"locations":[]}]}]}"#;
        let z = zizmor(z).unwrap();
        assert_eq!((z.len(), z[0].rule.as_str(), z[0].line), (1, "zizmor/excessive-permissions", 4));
        assert!(actionlint("could not parse").is_none());
        let ours = |line, about: &str| Finding {
            rule: "injection".into(),
            file: ".github/workflows/a.yml".into(),
            line,
            about: about.into(),
            text: "ours".into(),
        };
        let mut all = Vec::new();
        merge(theirs.clone(), vec![ours(60, "github.head_ref")], &mut all);
        assert_eq!(all.iter().map(|f| f.line).collect::<Vec<_>>(), [60], "the script starts at 9");
        all.clear();
        merge(theirs, vec![ours(3, "github.event.issue.title")], &mut all);
        assert_eq!(all.len(), 2, "another one, before it");
    }
}

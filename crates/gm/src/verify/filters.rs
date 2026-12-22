//! Path filters that jobs and steps compute in CI, worked out here from the changed files:
//! `dorny/paths-filter` and `tj-actions/changed-files`. Their outputs decide which jobs a pull
//! request runs (`if: needs.changes.outputs.api == 'true'`).

use std::path::Path;

use serde_yaml_ng::{Mapping, Value as Y};

use super::Vars;
use super::expr::{Ctx, scalar, subst};

/// A changed file and how: added, modified or deleted.
pub(super) type Change = (String, String);

fn glob(p: &str) -> Option<globset::GlobMatcher> {
    globset::GlobBuilder::new(p).literal_separator(true).build().ok().map(|g| g.compile_matcher())
}

/// The patterns of one dorny filter, each with the change types it's for (empty: any).
fn rules(v: &Y, types: &[String], out: &mut Vec<(String, Vec<String>)>) {
    match v {
        Y::String(s) => out.push((s.clone(), types.to_vec())),
        Y::Sequence(items) => {
            for i in items {
                rules(i, types, out);
            }
        }
        Y::Mapping(m) => {
            for (k, v) in m {
                let ts: Vec<String> =
                    scalar(k).unwrap_or_default().split('|').map(|t| t.trim().to_lowercase()).collect();
                rules(v, &ts, out);
            }
        }
        _ => {}
    }
}

/// Whether a dorny change type covers a file's status.
fn type_ok(types: &[String], status: &str) -> bool {
    // A rename shows here as a delete and an add; copied and unmerged files don't occur.
    types.is_empty()
        || types.iter().any(|t| match t.as_str() {
            "added" => status == "added",
            "deleted" => status == "deleted",
            "modified" | "changed" => status == "modified",
            _ => false,
        })
}

/// `dorny/paths-filter`: each filter's outputs (`<name>`, `<name>_count`) and `changes` (the
/// names that matched, as JSON), from its `filters:` (inline YAML, or a file in the repository).
fn dorny(with: &Mapping, c: &Ctx, root: &Path, changes: &[Change]) -> Option<Vars> {
    let arg = |k: &str| with.get(k).and_then(scalar).map(|v| subst(&v, c).unwrap_or(v));
    let text = arg("filters")?;
    let doc: Y = if text.trim_start().contains('\n') || text.contains(':') {
        serde_yaml_ng::from_str(&text).ok()?
    } else {
        // A path to the filters file.
        serde_yaml_ng::from_str(&std::fs::read_to_string(root.join(text.trim())).ok()?).ok()?
    };
    let every = arg("predicate-quantifier").is_some_and(|q| q.trim() == "every");
    let mut out = Vars::new();
    let mut hit: Vec<String> = Vec::new();
    for (name, v) in doc.as_mapping()? {
        let Some(name) = scalar(name) else { continue };
        let mut rs = Vec::new();
        rules(v, &[], &mut rs);
        let compiled: Vec<(bool, Option<globset::GlobMatcher>, &Vec<String>)> = rs
            .iter()
            .map(|(p, t)| match p.strip_prefix('!') {
                Some(p) => (true, glob(p), t),
                None => (false, glob(p), t),
            })
            .collect();
        let one = |(neg, g, t): &(bool, Option<globset::GlobMatcher>, &Vec<String>), (f, st): &Change| {
            type_ok(t, st) && g.as_ref().is_some_and(|g| g.is_match(f) != *neg)
        };
        let n = changes
            .iter()
            .filter(|ch| {
                if every {
                    !compiled.is_empty() && compiled.iter().all(|r| one(r, ch))
                } else {
                    compiled.iter().any(|r| one(r, ch))
                }
            })
            .count();
        out.insert(name.to_lowercase(), (n > 0).to_string());
        out.insert(format!("{}_count", name.to_lowercase()), n.to_string());
        if n > 0 {
            hit.push(name);
        }
    }
    out.insert("changes".into(), serde_json::to_string(&hit).unwrap_or_default());
    Some(out)
}

/// `tj-actions/changed-files`: `any_changed`, `only_changed`, `all_changed_files` and their
/// `modified` and `deleted` kin, for `files` / `files_ignore`, and per group of `files_yaml`.
fn changed_files(with: &Mapping, c: &Ctx, changes: &[Change]) -> Option<Vars> {
    let arg = |k: &str| with.get(k).and_then(scalar).map(|v| subst(&v, c).unwrap_or(v));
    let list = |s: Option<String>| listed(&s.unwrap_or_default());
    let sep = arg("separator").unwrap_or_else(|| " ".into());
    let mut out = Vars::new();
    let mut group = |prefix: &str, files: Vec<String>, ignore: Vec<String>| {
        let pos: Vec<globset::GlobMatcher> =
            files.iter().filter(|p| !p.starts_with('!')).filter_map(|p| glob(p)).collect();
        let neg: Vec<globset::GlobMatcher> = files
            .iter()
            .filter_map(|p| p.strip_prefix('!'))
            .chain(ignore.iter().map(String::as_str))
            .filter_map(glob)
            .collect();
        // No `files`: every changed file.
        let picked =
            |f: &str| (pos.is_empty() || pos.iter().any(|g| g.is_match(f))) && !neg.iter().any(|g| g.is_match(f));
        let of = |want: &dyn Fn(&str) -> bool| -> Vec<&str> {
            changes.iter().filter(|(f, s)| picked(f) && want(s)).map(|(f, _)| f.as_str()).collect()
        };
        let changed = of(&|s| s != "deleted");
        let modified = of(&|s| s == "modified" || s == "added");
        let deleted = of(&|s| s == "deleted");
        let all_changed = changes.iter().filter(|(_, s)| s != "deleted").count();
        let all_modified = changes.iter().filter(|(_, s)| s == "modified" || s == "added").count();
        for (k, v) in [
            ("any_changed", (!changed.is_empty()).to_string()),
            ("only_changed", (!changed.is_empty() && changed.len() == all_changed).to_string()),
            ("any_modified", (!modified.is_empty()).to_string()),
            ("only_modified", (!modified.is_empty() && modified.len() == all_modified).to_string()),
            ("any_deleted", (!deleted.is_empty()).to_string()),
            ("all_changed_files", changed.join(&sep)),
            ("all_changed_and_modified_files", changed.join(&sep)),
            ("all_modified_files", modified.join(&sep)),
            ("deleted_files", deleted.join(&sep)),
            ("all_changed_files_count", changed.len().to_string()),
            ("all_modified_files_count", modified.len().to_string()),
        ] {
            out.insert(format!("{prefix}{k}"), v);
        }
    };
    if let Some(y) = arg("files_yaml").and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok()) {
        for (k, v) in y.as_mapping()? {
            let Some(k) = scalar(k) else { continue };
            let files: Vec<String> = match v {
                Y::Sequence(s) => s.iter().filter_map(scalar).collect(),
                x => list(scalar(x)),
            };
            group(&format!("{}_", k.to_lowercase()), files, Vec::new());
        }
    }
    group("", list(arg("files")), list(arg("files_ignore")));
    Some(out)
}

/// The outputs of a step that filters the changed files, when it's one gittem knows. Every
/// output it doesn't name is empty, as in CI.
pub(super) fn outputs(uses: &str, with: Option<&Mapping>, c: &Ctx, root: &Path, changes: &[Change]) -> Option<Vars> {
    let name = uses.split('@').next().unwrap_or(uses).to_lowercase();
    let empty = Mapping::new();
    let with = with.unwrap_or(&empty);
    match name.as_str() {
        "dorny/paths-filter" => dorny(with, c, root, changes),
        "tj-actions/changed-files" => changed_files(with, c, changes),
        _ => None,
    }
}

/// The patterns a step's filter lists, each with whether a `!` in front adds files instead of
/// leaving them out. Err when they can't be read here.
pub(super) fn patterns(uses: &str, with: Option<&Mapping>, root: &Path) -> Result<Vec<(String, bool)>, String> {
    let arg = |k: &str| with.and_then(|w| w.get(k)).and_then(scalar);
    let ours = |t: &str| if t.contains("${{") { Err("it's put together by CI".to_string()) } else { Ok(()) };
    let mut out = Vec::new();
    if uses.to_lowercase().starts_with("dorny/") {
        let mut text = arg("filters").ok_or("it has no `filters:`")?;
        ours(&text)?;
        if !text.trim_start().contains('\n') && !text.contains(':') {
            text = std::fs::read_to_string(root.join(text.trim())).map_err(|e| format!("{}: {e}", text.trim()))?;
        }
        let doc: Y = serde_yaml_ng::from_str(&text).map_err(|e| format!("its filters don't parse: {e}"))?;
        let some = arg("predicate-quantifier").is_none_or(|q| q.trim() == "some");
        for v in doc.as_mapping().ok_or("its filters aren't a mapping")?.values() {
            let mut rs = Vec::new();
            rules(v, &[], &mut rs);
            out.extend(rs.into_iter().map(|(p, _)| {
                let adds = some && p.starts_with('!');
                (p, adds)
            }));
        }
        return Ok(out);
    }
    for k in ["files", "files_ignore"] {
        let Some(t) = arg(k) else { continue };
        ours(&t)?;
        out.extend(listed(&t).into_iter().map(|p| (p, false)));
    }
    if let Some(t) = arg("files_yaml") {
        ours(&t)?;
        let doc: Y = serde_yaml_ng::from_str(&t).map_err(|e| format!("its files_yaml doesn't parse: {e}"))?;
        for v in doc.as_mapping().into_iter().flat_map(|m| m.values()) {
            let mut rs = Vec::new();
            rules(v, &[], &mut rs);
            out.extend(rs.into_iter().map(|(p, _)| (p, false)));
        }
    }
    Ok(out)
}

/// A list of patterns written as text: one per line, or with commas.
fn listed(t: &str) -> Vec<String> {
    t.split(['\n', ','])
        .map(|l| l.trim().trim_start_matches("- ").trim().trim_matches(['"', '\'']).to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

/// Whether gittem works out this action's outputs itself.
pub(super) fn known_action(uses: &str) -> bool {
    let name = uses.split('@').next().unwrap_or(uses).to_lowercase();
    matches!(name.as_str(), "dorny/paths-filter" | "tj-actions/changed-files")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verify::yaml as y;

    fn ch(fs: &[(&str, &str)]) -> Vec<Change> {
        fs.iter().map(|(f, s)| (f.to_string(), s.to_string())).collect()
    }

    #[test]
    fn dorny_filters() {
        let (e, k) = (Vars::new(), Vars::new());
        let c = Ctx { matrix: &e, env: &e, inputs: &e, root: Path::new("/r"), known: &k };
        let with = y(
            "filters: |\n  api:\n    - 'api/**'\n  web:\n    - 'web/**'\n    - '*.json'\n  docs:\n    - added|modified: 'docs/**'\n  notweb:\n    - '!web/**'\n",
        );
        let changes = ch(&[("api/a.py", "modified"), ("docs/x.md", "deleted")]);
        let o = outputs("dorny/paths-filter@v3", with.as_mapping(), &c, Path::new("/r"), &changes).unwrap();
        assert_eq!(o["api"], "true");
        assert_eq!(o["api_count"], "1");
        assert_eq!(o["web"], "false");
        assert_eq!(o["docs"], "false", "a deleted file isn't added or modified");
        assert_eq!(o["notweb"], "true", "a negated pattern alone matches everything else");
        assert_eq!(o["changes"], r#"["api","notweb"]"#);
        let every = y("predicate-quantifier: every\nfilters: |\n  py:\n    - '**/*.py'\n    - '!**/test_*.py'\n");
        let changes = ch(&[("src/test_a.py", "modified")]);
        let o = outputs("dorny/paths-filter@v3", every.as_mapping(), &c, Path::new("/r"), &changes).unwrap();
        assert_eq!(o["py"], "false");
    }

    #[test]
    fn changed_files_action() {
        let (e, k) = (Vars::new(), Vars::new());
        let c = Ctx { matrix: &e, env: &e, inputs: &e, root: Path::new("/r"), known: &k };
        let with = y("files: |\n  src/**\n  !src/**/*.md\nfiles_yaml: |\n  docs:\n    - docs/**\n");
        let changes = ch(&[("src/a.rs", "modified"), ("src/README.md", "modified")]);
        let o = outputs("tj-actions/changed-files@v45", with.as_mapping(), &c, Path::new("/r"), &changes).unwrap();
        assert_eq!(o["any_changed"], "true");
        assert_eq!(o["all_changed_files"], "src/a.rs");
        assert_eq!(o["only_changed"], "false");
        assert_eq!(o["docs_any_changed"], "false");
    }
}

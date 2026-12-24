//! `gm config`: which settings files there are, what's wrong with them, and moving the old ones
//! into `gittem.toml`.

use std::path::Path;

use serde_json::{Value, json};
use serde_yaml_ng::Value as Yaml;

use super::convert::{At, Doc, Step, key};
use super::known::sections as all_sections;
use super::{FILE, NESTED, PROJECT, Section, USER, USER_KEYS};

/// The settings files of a checkout and of this machine, for the hub and the command line. Without
/// a checkout, only this machine's.
pub fn view(root: Option<&Path>, home: &Path) -> Value {
    let mut problems = root.map(super::unread).unwrap_or_default();
    let own = root.map_or(Ok(None), |r| super::file(r, None));
    let read =
        |r: Result<Option<String>, String>| r.and_then(|t| t.map_or(Ok(()), |t| super::yaml::<Yaml>(&t).map(|_| ())));
    let mut sections: Vec<String> = Vec::new();
    match &own {
        Ok(Some((name, text))) => match super::parsed(name, text) {
            Ok(t) => sections = all_sections().iter().filter(|k| t.contains_key(**k)).map(|k| k.to_string()).collect(),
            Err(e) => problems.push(e),
        },
        Ok(None) => {}
        Err(e) => problems.push(e.clone()),
    }
    let old: Vec<&str> = root.map(old_files).unwrap_or_default();
    let checkout = root.is_some();
    let root = root.unwrap_or(home);
    for (s, f) in Section::REPO.iter().map(|s| (s, s.old())).filter(|(s, f)| old.contains(f) && **s != Section::Keys) {
        let text = std::fs::read_to_string(root.join(f)).map_err(|e| e.to_string());
        let bad = read(text.map(Some)).err().map(|e| format!("{f}: {e}"));
        problems.extend(bad.filter(|e| !problems.contains(e)));
        // With both, the new one counts.
        if own.is_ok()
            && !matches!(s, Section::Checks)
            && super::section(root, None, *s).is_ok_and(|t| t.is_some_and(|t| t.starts_with(super::MADE)))
        {
            problems.push(format!("{f} isn't read: {FILE} has that section"));
        }
    }
    let mine = super::user_file(home);
    let mut user_problems = Vec::new();
    if let Ok(text) = std::fs::read_to_string(&mine) {
        match super::parsed(USER, &text) {
            Ok(t) => user_problems.extend(super::unknown(&t, USER_KEYS)),
            Err(e) => user_problems.push(e),
        }
    }
    let user_old: Vec<&str> = Section::USER.iter().map(|s| s.old()).filter(|f| home.join(f).exists()).collect();
    let mut v = json!({
        "file": own.as_ref().ok().and_then(|f| f.as_ref().map(|(n, _)| *n)),
        "sections": sections,
        "old": old,
        "problems": problems,
        "user": { "file": mine.display().to_string(), "exists": mine.exists(), "old": user_old, "problems": user_problems },
    });
    v["text"] = text(&v, checkout).into();
    v
}

fn old_files(root: &Path) -> Vec<&'static str> {
    std::iter::once(PROJECT).chain(Section::REPO.iter().map(|s| s.old())).filter(|f| root.join(f).is_file()).collect()
}

fn list(v: &Value) -> String {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).collect::<Vec<_>>().join(", ")
}

fn text(v: &Value, checkout: bool) -> String {
    let mut o = String::new();
    match v["file"].as_str() {
        Some(f) => o.push_str(&format!("The repository's settings: {f} ({})\n", list(&v["sections"]))),
        None if !checkout => {}
        None if v["old"].as_array().is_none_or(Vec::is_empty) && v["problems"].as_array().is_none_or(Vec::is_empty) => {
            o.push_str(&format!("The repository has no settings: they go in {FILE}\n"));
        }
        None => {}
    }
    if v["old"].as_array().is_some_and(|a| !a.is_empty()) {
        o.push_str(&format!(
            "From an older gittem, and still read: {}\n  `gm config migrate` moves them to {FILE}\n",
            list(&v["old"])
        ));
    }
    let u = &v["user"];
    let there = if u["exists"] == true { "" } else { " (not there: the defaults)" };
    o.push_str(&format!("Yours, on this machine: {}{there}\n", u["file"].as_str().unwrap_or("")));
    if u["old"].as_array().is_some_and(|a| !a.is_empty()) {
        o.push_str(&format!("  from an older gittem, and still read: {}\n", list(&u["old"])));
    }
    for p in [&v["problems"], &u["problems"]].into_iter().flat_map(|p| p.as_array().into_iter().flatten()) {
        o.push_str(&format!("problem: {}\n", p.as_str().unwrap_or("")));
    }
    o
}

/// What `migrate` made, or would.
pub struct Moved {
    pub name: String,
    pub text: String,
    pub from: Vec<&'static str>,
}

/// Where the settings of an old file go, by their place in it.
fn place(s: Option<Section>, at: &[Step]) -> Option<At> {
    let [Step::Key(k), rest @ ..] = at else { return None };
    let to = |new: &[&str]| Some(new.iter().map(|k| key(k)).chain(rest.iter().cloned()).collect::<At>());
    let k = k.as_str();
    match s {
        None if k == "version" => None,
        None => to(&[k]),
        Some(Section::Checks) => match k {
            "checks" => to(&["checks"]),
            "base" => to(&["branches", "checks_base"]),
            _ => None,
        },
        Some(Section::Services) => to(&[k]),
        Some(Section::Quarantine) if k == "tests" => to(&["quarantine"]),
        Some(Section::Docs) if k == "docs" => to(&["docs", "files"]),
        Some(Section::Resources) => match k {
            "memory" => to(&["hub", "memory"]),
            "resources" => to(&["resources"]),
            k => to(&["resources", k]),
        },
        Some(s) => to(&[top(s), k]),
    }
}

/// The section that holds what an old file had.
fn top(s: Section) -> &'static str {
    match s {
        Section::Checks => "checks",
        Section::Worktrees => "worktrees",
        Section::Generate => "generate",
        Section::Services => "services",
        Section::Secrets => "secrets",
        Section::Quarantine => "quarantine",
        Section::Ci | Section::Keys => "ci",
        Section::Licenses => "licenses",
        Section::Docs => "docs",
        Section::Changelog => "changelog",
        Section::Resources => "resources",
        Section::BuildCache => "build_cache",
    }
}

fn add(doc: &mut Doc, s: Option<Section>, name: &str, text: &str) -> Result<(), String> {
    if s == Some(Section::Keys) {
        let keys: Vec<Yaml> =
            text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(Yaml::from).collect();
        let ci = doc.root.entry("ci".into()).or_insert_with(|| Yaml::Mapping(Default::default()));
        let Yaml::Mapping(ci) = ci else { return Err(format!("{name}: `ci` isn't a table")) };
        ci.insert("trusted_keys".into(), Yaml::Sequence(keys));
        let said: Vec<String> = text.lines().filter(|l| l.starts_with('#')).map(String::from).collect();
        if !said.is_empty() {
            doc.comments.insert(vec![key("ci"), key("trusted_keys")], said);
        }
        return Ok(());
    }
    let head: At = s.map(|s| vec![key(top(s))]).unwrap_or_default();
    doc.add(text, &head, |at| place(s, at)).map_err(|e| format!("{name}: {e}"))
}

/// What a section says, for comparing: without what's empty, and without `version`.
fn plain(text: &str) -> Result<Yaml, String> {
    fn clean(v: Yaml) -> Yaml {
        match v {
            Yaml::Mapping(m) => {
                Yaml::Mapping(m.into_iter().filter(|(_, v)| !v.is_null()).map(|(k, v)| (k, clean(v))).collect())
            }
            Yaml::Sequence(s) => Yaml::Sequence(s.into_iter().map(clean).collect()),
            v => v,
        }
    }
    let mut v = clean(super::yaml::<Yaml>(text)?);
    if let Yaml::Mapping(m) = &mut v {
        m.remove("version");
    }
    Ok(v)
}

/// Whether the new file says what the old one did.
fn same(t: &toml::Table, s: Option<Section>, old: &str) -> Result<bool, String> {
    let was = plain(old)?;
    let empty = |v: &Yaml| v.is_null() || v.as_mapping().is_some_and(|m| m.is_empty());
    Ok(match s {
        None => was.as_mapping().is_none_or(|m| {
            m.iter().all(|(k, v)| {
                let now = k.as_str().and_then(|k| t.get(k)).map(super::value);
                match (now, v) {
                    // `ci` and `branches` have more in them now.
                    (Some(Yaml::Mapping(now)), Yaml::Mapping(v)) => v.iter().all(|(k, v)| now.get(k) == Some(v)),
                    (now, v) => now.as_ref() == Some(v),
                }
            })
        }),
        Some(Section::Checks) => {
            let now = t.get("checks").map(super::value).unwrap_or(Yaml::Sequence(vec![]));
            let base = t.get("branches").and_then(|b| b.get("checks_base")).map(super::value);
            was.get("checks").is_none_or(|c| *c == now) && was.get("base") == base.as_ref()
        }
        Some(s) => match super::shaped(t, s) {
            Some(now) => plain(&now)? == was,
            None => empty(&was),
        },
    })
}

fn build(old: &[(Option<Section>, &'static str, String)], order: &[&str]) -> Result<String, String> {
    let mut doc = Doc::default();
    for (s, name, text) in old {
        add(&mut doc, *s, name, text)?;
    }
    let text = doc.toml(order)?;
    let t: toml::Table = text.parse().map_err(|e: toml::de::Error| format!("this didn't convert: {}", e.message()))?;
    for (s, name, old) in old.iter().filter(|(s, ..)| *s != Some(Section::Keys)) {
        if !same(&t, *s, old)? {
            return Err(format!(
                "{name} would say something else in {FILE}: move it by hand, and tell us with `gm feedback`"
            ));
        }
    }
    Ok(text)
}

/// Moves a repository's old files into `gittem.toml`. None: there are none.
pub fn migrate(root: &Path, nested: bool, dry_run: bool) -> Result<Option<Moved>, String> {
    let from = old_files(root);
    if from.is_empty() {
        return Ok(None);
    }
    if let Some((name, _)) = super::file(root, None)? {
        return Err(format!(
            "{name} is there already: move what {} still has into it, and delete them",
            from.join(", ")
        ));
    }
    let kind = |f: &str| Section::REPO.iter().copied().find(|s| s.old() == f);
    let old =
        from.iter().map(|f| Ok((kind(f), *f, std::fs::read_to_string(root.join(f)).map_err(|e| format!("{f}: {e}"))?)));
    let text = build(&old.collect::<Result<Vec<_>, String>>()?, &all_sections())?;
    let name = if nested { NESTED } else { FILE };
    if !dry_run {
        super::write(root, name, &text)?;
        for f in &from {
            std::fs::remove_file(root.join(f)).map_err(|e| format!("{f}: {e}"))?;
        }
    }
    Ok(Some(Moved { name: name.into(), text, from }))
}

/// The same for a person's files.
pub fn migrate_user(home: &Path, dry_run: bool) -> Result<Option<Moved>, String> {
    let from: Vec<Section> = Section::USER.into_iter().filter(|s| home.join(s.old()).is_file()).collect();
    if from.is_empty() {
        return Ok(None);
    }
    let path = super::user_file(home);
    if path.exists() {
        // The old ones are read only for the sections the new one lacks.
        return Err(format!(
            "{} and an older {} are both there: move what you need into the first, and delete the other",
            path.display(),
            from[0].old()
        ));
    }
    let old = from.iter().map(|s| {
        Ok((Some(*s), s.old(), std::fs::read_to_string(home.join(s.old())).map_err(|e| format!("{}: {e}", s.old()))?))
    });
    let text = build(&old.collect::<Result<Vec<_>, String>>()?, USER_KEYS)?;
    if !dry_run {
        super::write_user(&path, &text)?;
        for s in &from {
            std::fs::remove_file(home.join(s.old())).map_err(|e| format!("{}: {e}", s.old()))?;
        }
    }
    Ok(Some(Moved { name: path.display().to_string(), text, from: from.iter().map(|s| s.old()).collect() }))
}

/// A policy or another section written as YAML, as TOML to put in the file.
pub fn as_toml(s: Section, yaml: &str) -> Result<String, String> {
    build(&[(Some(s), s.old(), yaml.to_string())], &all_sections())
}

#[derive(clap::Subcommand)]
pub enum Cmd {
    /// Move the settings of an older gittem (.gittem/*.yaml) into gittem.toml, with their comments
    Migrate {
        /// Write .gittem/gittem.toml instead of gittem.toml
        #[arg(long)]
        nested: bool,
        /// Print the file, and change nothing
        #[arg(long)]
        dry_run: bool,
    },
}

pub fn run(root: &Path, cmd: Option<Cmd>, as_json: bool) -> anyhow::Result<i32> {
    let home = crate::sysdetect::gittem_dir();
    let Some(Cmd::Migrate { nested, dry_run }) = cmd else {
        let v = view(Some(root), &home);
        if as_json {
            println!("{}", serde_json::to_string_pretty(&v)?);
        } else {
            print!("{}", v["text"].as_str().unwrap_or(""));
        }
        let bad = |v: &Value| v.as_array().is_some_and(|a| !a.is_empty());
        return Ok(i32::from(bad(&v["problems"]) || bad(&v["user"]["problems"])));
    };
    let fail = |e: String| anyhow::anyhow!("{e}");
    let trusted = super::section(root, None, Section::Secrets)
        .ok()
        .flatten()
        .is_some_and(|t| crate::secrets::is_trusted(root, &t));
    let mut done = Vec::new();
    done.extend(migrate(root, nested, dry_run).map_err(fail)?);
    // A person's own settings aren't an agent's to move.
    if crate::secrets::detect_agent().is_none() {
        done.extend(migrate_user(&home, dry_run).map_err(fail)?);
    }
    for m in &done {
        if dry_run {
            println!("# {}, from {}\n\n{}", m.name, m.from.join(", "), m.text);
        } else {
            println!("✓ {} has what was in {}", m.name, m.from.join(", "));
        }
    }
    match done.is_empty() {
        true => println!("Nothing to move: no settings files of an older gittem here."),
        false if !dry_run && trusted => {
            println!("Agents used this checkout's secrets policy as you trusted it. Run `gm secrets trust` again.")
        }
        false => {}
    }
    Ok(0)
}

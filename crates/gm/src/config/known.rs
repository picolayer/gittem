//! What each section of a repository's settings can hold, to find what nothing reads: a key with a
//! typo, or a value that isn't allowed. The modules that own a section still parse it themselves.
//! `docs/reference/config.md` lists the same keys; a test compares the two.

use serde_yaml_ng::{Mapping, Value};

use super::convert::{Step, key};
use crate::text::{nearest, visible};

/// What a value can be.
pub(super) enum Is {
    /// Whatever it is, somebody else checks it or nobody reads it.
    Any,
    Text,
    Number,
    Switch,
    Texts,
    /// Regular expressions.
    Patterns,
    /// One of these words.
    One(&'static [&'static str]),
    Table(Keys),
    /// A list of tables.
    Tables(Keys),
    /// Names somebody chose, each with a value like this.
    Named(&'static Is),
    /// The tools of a language: one for each job.
    Tools,
}

type Keys = &'static [(&'static str, Is)];

use Is::*;

const OFF: &str = "off";
const STAGES: Is = Named(&Named(&Text));

/// The sections `gittem.toml` has, and `project.yaml` had.
pub(super) const REPO: Keys = &[
    ("name", Any),
    ("default_branch", Any),
    ("origin", Any),
    ("tests", Any),
    ("diagnostics", One(&["on", "off"])),
    ("coverage", One(&["track", "off"])),
    ("tools", Tools),
    (
        "branches",
        Table(&[
            ("default", Text),
            ("keep_current", Texts),
            ("fetch", Switch),
            ("every", Number),
            ("rebase_after_commits", Number),
            ("rebase_after_days", Number),
            ("instructions", Texts),
            ("checks_base", Text),
        ]),
    ),
    (
        "context",
        Table(&[
            ("similar", Switch),
            ("hints", One(&["default", "exact", OFF, "false", "no", "none"])),
            ("messages", One(&["team", "all", OFF, "false", "no", "none"])),
            ("agent_rules", Switch),
        ]),
    ),
    (
        "test",
        Table(&[
            ("commands", Named(&Text)),
            ("python_files", Texts),
            ("infrastructure", Texts),
            ("vendored", Texts),
            ("shortlist", Number),
        ]),
    ),
    ("verify", Table(&[("undecided_jobs", One(&["run", "skip"])), ("side_effects", Patterns), ("services", Switch)])),
    (
        "ready",
        Table(&[
            ("checks", One(&["required", "all"])),
            ("approval", Switch),
            ("threads", One(&["answered", "resolved"])),
            (
                "reviewers",
                Tables(&[
                    ("login", Text),
                    ("base", Texts),
                    ("paths", Texts),
                    ("drafts", Switch),
                    ("within", Text),
                    ("every_push", Switch),
                ]),
            ),
        ]),
    ),
    (
        "ci",
        Table(&[
            ("allow", Tables(&[("rule", Text), ("path", Text), ("about", Text), ("reason", Text)])),
            ("verified_skips", Texts),
            ("full_suite", Texts),
            ("trusted_keys", Texts),
        ]),
    ),
    // The checks have a reader of their own that names every mistake with its line.
    ("checks", Any),
    ("quarantine", Tables(QUARANTINED)),
    (
        "worktrees",
        Table(&[
            ("root", Text),
            ("detect", Switch),
            (
                "steps",
                Tables(&[
                    ("name", Text),
                    ("run", Text),
                    ("dir", Text),
                    ("inputs", Texts),
                    ("outputs", Texts),
                    ("stage", Text),
                    ("always", Switch),
                    ("warm", Text),
                ]),
            ),
            ("skip", Texts),
            ("copy", Texts),
            ("teardown", Texts),
            ("port_stride", Number),
            ("trash_days", Number),
            ("snapshot_days", Number),
            ("snapshot_mb", Number),
            ("store", One(&["image", "dir"])),
            ("setup_new", Switch),
        ]),
    ),
    (
        "services",
        Named(&Table(&[
            ("run", Text),
            ("cwd", Text),
            ("stage", Text),
            ("port", Number),
            ("env", Named(&Text)),
            ("depends_on", Texts),
            ("description", Text),
            ("restart", One(&["on-failure", "always", "no"])),
        ])),
    ),
    (
        "generate",
        Table(&[
            ("detect", Switch),
            ("skip", Texts),
            (
                "generators",
                Tables(&[
                    ("name", Text),
                    ("run", Text),
                    ("dir", Text),
                    ("inputs", Texts),
                    ("outputs", Texts),
                    ("stage", Text),
                ]),
            ),
        ]),
    ),
    (
        "secrets",
        Table(&[
            ("source", Table(&[("kind", Text), ("region", Text), ("profile", Text)])),
            ("stages", Texts),
            ("default_stage", Text),
            ("naming", Table(&[("stage_prefix", Switch), ("shared", Switch)])),
            ("skip_tags", Named(&Text)),
            ("personal", Tables(&[("match", Text), ("as", Text)])),
            ("cross_stage", Named(&Tables(&[("from", Text), ("name", Text), ("as", Text)]))),
            ("values", STAGES),
            (
                "apps",
                Tables(&[
                    ("path", Text),
                    ("strip_prefix", Text),
                    ("take", Texts),
                    ("share", Texts),
                    ("values", STAGES),
                ]),
            ),
            (
                "agents",
                Table(&[
                    ("stages", Texts),
                    ("deny", Texts),
                    ("commands", Texts),
                    ("proxy", Tables(&[("name", Text), ("hosts", Texts), ("url", Switch)])),
                    ("approve", Tables(&[("name", Text), ("every", One(&["session", "run"]))])),
                    (
                        "databases",
                        Tables(&[("url", Text), ("password", Text), ("host", Text), ("port", Text), ("user", Text)]),
                    ),
                ]),
            ),
        ]),
    ),
    ("build_cache", Table(&[("sccache", Switch), ("ccache", Switch)])),
    ("explore", Table(&[("apps", Texts), ("test_infrastructure", Texts)])),
    ("topology", Table(&[("deployables", Tables(&[("name", Text), ("declared", Text), ("entry", Text)]))])),
    ("deps", Table(&[("prototypes", Texts)])),
    (
        "licenses",
        Table(&[
            ("project", Text),
            ("distribution", One(&["distributed", "saas", "internal"])),
            ("allow", Texts),
            ("deny", Texts),
            ("ignore", Texts),
        ]),
    ),
    ("design", Table(&[("primitives", Texts), ("theme", Texts)])),
    ("docs", Table(&[("files", Texts), ("records", Texts)])),
    ("changelog", Table(&[("libraries", Texts), ("applications", Texts)])),
    ("release", Table(&[("files", Texts), ("tag", Text)])),
    ("feedback", Table(&[("tracker", Text)])),
];

const QUARANTINED: Keys = &[("test", Text), ("owner", Text), ("issue", Text), ("since", Text), ("why", Text)];

/// The names of the sections.
pub(super) fn sections() -> Vec<&'static str> {
    REPO.iter().map(|(k, _)| *k).collect()
}

/// Something in a file that nothing reads, or not as it's written.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Problem {
    pub(super) at: Vec<Step>,
    pub(super) what: String,
    /// The section it's about: for a section with a typo, the one it's probably meant to be.
    pub(super) section: Option<String>,
}

/// The problems of a whole file of sections.
pub(super) fn of_file(m: &Mapping) -> Vec<Problem> {
    let mut out = Vec::new();
    for (k, v) in m {
        let k = k.as_str().unwrap_or_default();
        match REPO.iter().find(|(n, _)| *n == k) {
            Some((n, is)) => out.extend(of_section(n, v, is)),
            None => {
                let near = nearest(k, &sections());
                let what = format!("`{}` isn't a section gm knows{}", visible(k), meant(near));
                out.push(Problem { at: vec![key(k)], what, section: near.map(str::to_string) });
            }
        }
    }
    out
}

/// The problems of one section.
fn of_section(name: &str, v: &Value, is: &Is) -> Vec<Problem> {
    let mut found = Vec::new();
    look(v, is, &mut vec![key(name)], name, &mut found);
    found.into_iter().map(|(at, what)| Problem { at, what, section: Some(name.to_string()) }).collect()
}

/// The problems of an old file that held one section, without that section's name in their place.
pub(super) fn of_old(section: &str, m: &Mapping) -> Vec<Problem> {
    let is = |k: &str| REPO.iter().find(|(n, _)| *n == k).map(|(_, is)| is);
    let v = Value::Mapping(
        m.iter()
            .filter(|(k, _)| k.as_str() != Some("version"))
            // Its key had another name.
            .map(|(k, v)| {
                (if section == "docs" && k.as_str() == Some("docs") { "files".into() } else { k.clone() }, v.clone())
            })
            .collect(),
    );
    let found = match section {
        // These files have the section's name, or `tests:`, at their top.
        "services" => {
            let mut found = Vec::new();
            look(&v, &Table(&[("services", Any)]), &mut vec![key("services")], "services", &mut found);
            let own = v.get("services").zip(is("services"));
            let own = own.map(|(v, is)| of_section("services", v, is)).unwrap_or_default();
            return found
                .into_iter()
                .map(|(at, what)| Problem { at: at[1..].to_vec(), what, section: Some("services".into()) })
                .chain(own)
                .collect();
        }
        "quarantine" => {
            let mut found = Vec::new();
            look(&v, &Table(&[("tests", Tables(QUARANTINED))]), &mut vec![key(section)], section, &mut found);
            found.into_iter().map(|(at, what)| Problem { at, what, section: Some(section.to_string()) }).collect()
        }
        _ => is(section).map(|is| of_section(section, &v, is)).unwrap_or_default(),
    };
    let named = |mut p: Problem| {
        p.at.remove(0);
        if let (true, Some(Step::Key(k))) = (section == "docs", p.at.first_mut())
            && k == "files"
        {
            *k = "docs".into();
        }
        p
    };
    found.into_iter().map(named).collect()
}

/// `, did you mean …?`, or which gm doesn't know it: it can be from a newer one.
fn meant(near: Option<&str>) -> String {
    match near {
        Some(n) => format!(", did you mean `{n}`?"),
        None => format!(" (this is gm {})", crate::VERSION),
    }
}

fn look(v: &Value, is: &Is, at: &mut Vec<Step>, name: &str, out: &mut Vec<(Vec<Step>, String)>) {
    // Nothing after the colon: not set.
    if v.is_null() {
        return;
    }
    let mut bad = |takes: String| {
        let said = match v {
            Value::String(s) => format!("`{}`", visible(&s.chars().take(40).collect::<String>())),
            Value::Bool(b) => format!("`{b}`"),
            Value::Number(n) => format!("`{n}`"),
            Value::Sequence(_) => "a list".into(),
            _ => "a table".into(),
        };
        out.push((at.clone(), format!("`{name}` takes {takes}, not {said}")));
    };
    match (is, v) {
        (Any, _) | (Text, Value::String(_)) | (Number, Value::Number(_)) | (Switch, Value::Bool(_)) => {}
        (Text, _) => bad("text".into()),
        (Number, _) => bad("a number".into()),
        (Switch, _) => bad("true or false".into()),
        (Texts, Value::Sequence(l)) if l.iter().all(Value::is_string) => {}
        (Texts | Patterns, Value::Sequence(l)) if !l.iter().all(Value::is_string) => bad("a list of text".into()),
        (Patterns, Value::Sequence(l)) => {
            for (i, p) in l.iter().enumerate() {
                if let Some(e) = p.as_str().and_then(|p| regex::Regex::new(p).err()) {
                    let e = e.to_string();
                    let why = e.lines().last().unwrap_or("").trim_start_matches("error: ");
                    let p = visible(p.as_str().unwrap_or(""));
                    let mut at = at.clone();
                    at.push(Step::Nth(i));
                    out.push((at, format!("`{p}` in `{name}` isn't a regular expression: {why}")));
                }
            }
        }
        (Texts | Patterns, _) => bad("a list".into()),
        (One(words), _) => {
            let said = match v {
                Value::String(s) => s.to_lowercase(),
                Value::Bool(b) => b.to_string(),
                _ => String::new(),
            };
            if !words.contains(&said.as_str()) {
                // `off` has other spellings, for YAML's sake; naming one is enough.
                let named: Vec<String> = words
                    .iter()
                    .filter(|w| !words.contains(&OFF) || !["false", "no", "none"].contains(*w))
                    .map(|w| format!("`{w}`"))
                    .collect();
                bad(named.join(" or "));
            }
        }
        (Named(is), Value::Mapping(m)) => {
            for (k, v) in m {
                let k = k.as_str().unwrap_or_default();
                at.push(key(k));
                look(v, is, at, &format!("{name}.{k}"), out);
                at.pop();
            }
        }
        (Table(keys), Value::Mapping(m)) => table(m, keys, at, name, out),
        (Tables(keys), Value::Sequence(l)) => {
            for (i, v) in l.iter().enumerate() {
                at.push(Step::Nth(i));
                match v {
                    Value::Mapping(m) => table(m, keys, at, name, out),
                    _ => out.push((at.clone(), format!("an entry of `{name}` isn't a table"))),
                }
                at.pop();
            }
        }
        (Tools, Value::Mapping(m)) => tools(m, at, out),
        (Tables(_), _) => bad("a list of tables".into()),
        (Named(_) | Table(_) | Tools, _) => bad("a table".into()),
    }
}

fn table(m: &Mapping, keys: Keys, at: &mut Vec<Step>, name: &str, out: &mut Vec<(Vec<Step>, String)>) {
    for (k, v) in m {
        let k = k.as_str().unwrap_or_default();
        at.push(key(k));
        match keys.iter().find(|(n, _)| *n == k) {
            Some((_, is)) => look(v, is, at, &format!("{name}.{k}"), out),
            None => {
                let near = nearest(k, &keys.iter().map(|(n, _)| *n).collect::<Vec<_>>());
                out.push((at.clone(), format!("`{}` isn't a setting of `{name}`{}", visible(k), meant(near))));
            }
        }
        at.pop();
    }
}

/// `[tools.<language>]`: a tool for each job, or `off`.
fn tools(m: &Mapping, at: &mut Vec<Step>, out: &mut Vec<(Vec<Step>, String)>) {
    use crate::toolchain::{JOBS, TOOLS};
    let mut langs: Vec<&str> = TOOLS.iter().map(|t| t.lang).collect();
    langs.dedup();
    for (lang, jobs) in m {
        let lang = lang.as_str().unwrap_or_default();
        at.push(key(lang));
        if !langs.contains(&lang) {
            let near = nearest(lang, &langs);
            out.push((at.clone(), format!("`{}` isn't a language of `tools`{}", visible(lang), meant(near))));
        }
        for (job, tool) in jobs.as_mapping().into_iter().flatten().filter(|_| langs.contains(&lang)) {
            let (job, tool) = (job.as_str().unwrap_or_default(), tool.as_str().map(str::trim).unwrap_or_default());
            at.push(key(job));
            let known: Vec<&str> = TOOLS.iter().filter(|t| t.lang == lang && t.job == job).map(|t| t.name).collect();
            if !JOBS.contains(&job) {
                let near = nearest(job, JOBS);
                out.push((at.clone(), format!("`{}` isn't a setting of `tools.{lang}`{}", visible(job), meant(near))));
            } else if tool != OFF && !tool.is_empty() && !known.contains(&tool) {
                let takes: Vec<String> = known.iter().chain([&OFF]).map(|t| format!("`{t}`")).collect();
                let what = format!("`tools.{lang}.{job}` takes {}, not `{}`", takes.join(" or "), visible(tool));
                out.push((at.clone(), what));
            }
            at.pop();
        }
        at.pop();
    }
}

/// The line of what's at `at` in a TOML file.
pub(super) fn toml_line(text: &str, at: &[Step]) -> Option<usize> {
    enum Node<'a> {
        Table(&'a dyn toml_edit::TableLike),
        Item(&'a toml_edit::Item),
        Value(&'a toml_edit::Value),
    }
    let doc = toml_edit::Document::parse(text).ok()?;
    let mut node = Node::Item(doc.as_item());
    let mut start = None;
    for step in at {
        let (next, span) = match step {
            Step::Key(k) => {
                let t = match node {
                    Node::Table(t) => t,
                    Node::Item(i) => i.as_table_like()?,
                    Node::Value(v) => v.as_inline_table()?,
                };
                let (key, item) = t.get_key_value(k)?;
                (Node::Item(item), key.span())
            }
            Step::Nth(n) => match node {
                Node::Item(i) => match i.as_array_of_tables() {
                    Some(a) => (Node::Table(a.get(*n)?), a.get(*n)?.span()),
                    None => (Node::Value(i.as_array()?.get(*n)?), i.as_array()?.get(*n)?.span()),
                },
                Node::Value(v) => (Node::Value(v.as_array()?.get(*n)?), v.as_array()?.get(*n)?.span()),
                Node::Table(_) => return None,
            },
        };
        node = next;
        start = span.map(|s| s.start).or(start);
    }
    start.map(|s| text[..s.min(text.len())].matches('\n').count() + 1)
}

/// The line of what's at `at` in a YAML file: the keys on the way there, each after the last.
pub(super) fn yaml_line(text: &str, at: &[Step]) -> Option<usize> {
    let lines: Vec<&str> = text.lines().collect();
    let mut from = 0;
    let mut found = None;
    for step in at {
        if let Step::Key(k) = step {
            let named = |l: &str| {
                let l = l.trim_start().trim_start_matches("- ").trim_start();
                [k.clone(), format!("\"{k}\""), format!("'{k}'")]
                    .iter()
                    .any(|k| l.strip_prefix(k.as_str()).is_some_and(|r| r.trim_start().starts_with(':')))
            };
            // Inside `{ … }` it's on the line of what holds it.
            if let Some(i) = lines.iter().skip(from).position(|l| named(l)) {
                found = Some(from + i + 1);
                from += i;
            }
        }
    }
    found
}

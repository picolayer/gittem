//! mise's tasks: `[tasks]` in its config files, the files `task_config.includes` names, and file
//! tasks (scripts in `mise-tasks/` and its other places).

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use toml::Value;

use super::runners::{Call, Opened, Tasks, Unit, fits, python_shebang, read, upwards, within};

/// Config files of a directory, the one that wins first. `mise.ci.toml` and the like come last:
/// they count only for what no other file defines.
const CONFIGS: [&str; 9] = [
    "mise.local.toml",
    ".mise.local.toml",
    "mise.toml",
    ".mise.toml",
    "mise/config.toml",
    ".mise/config.toml",
    ".config/mise.toml",
    ".config/mise/config.toml",
    ".config/mise/mise.toml",
];
const TASK_DIRS: [&str; 5] = ["mise-tasks", ".mise-tasks", "mise/tasks", ".mise/tasks", ".config/mise/tasks"];

#[derive(Debug, Default)]
struct Mise {
    tasks: Vec<Task>,
}

#[derive(Debug, Default)]
struct Task {
    name: String,
    aliases: Vec<String>,
    file: String,
    body: String,
    python: bool,
    dir: String,
    calls: Vec<Call>,
    unread: Option<String>,
}

/// What `mise …` runs, when it runs a task.
pub(super) fn open(root: &Path, dir: &str, args: &[&str]) -> Opened {
    let mut dir = dir.to_string();
    let mut words: Vec<&str> = Vec::new();
    let mut run = false;
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        if run && !words.is_empty() || !a.starts_with('-') {
            words.push(a);
            if !run && matches!(words[..], ["run" | "r" | "watch" | "w"] | ["tasks" | "task" | "t", "run" | "r"]) {
                run = true;
                words.clear();
            } else if !run && !matches!(words[..], ["tasks" | "task" | "t"]) {
                // `mise ship`: a task by its name, or one of mise's own commands.
                words.extend(it.by_ref());
            }
            continue;
        }
        match a {
            "-C" | "--cd" => dir = within(&dir, it.next().unwrap_or("")),
            "-j" | "--jobs" | "-o" | "--output" | "-s" | "--shell" | "-t" | "--tool" | "--timeout" | "-E" | "--env" => {
                it.next();
            }
            "-n" | "--dry-run" | "-h" | "--help" | "--version" => return Opened::Nothing,
            a => {
                if let Some(d) = a.strip_prefix("--cd=") {
                    dir = within(&dir, d);
                }
            }
        }
    }
    let m = Mise::load(root, &dir);
    if words.is_empty() && run {
        words.push("default");
    }
    let calls: Vec<Call> = words
        .split(|w| *w == ":::")
        .filter_map(|c| {
            let (name, args) = c.split_first()?;
            Some(Call { name: name.to_string(), args: args.iter().map(|a| a.to_string()).collect() })
        })
        .collect();
    match calls.first() {
        // One of mise's own commands, such as `mise install`.
        None => Opened::Nothing,
        Some(c) if !run && m.units(c).is_empty() => Opened::Nothing,
        _ => Opened::Run(Box::new(m), calls),
    }
}

impl Mise {
    /// The tasks a command in `dir` sees: its own directory's first, then those above.
    fn load(root: &Path, dir: &str) -> Self {
        let mut m = Mise::default();
        for home in upwards(dir) {
            let mut names: Vec<String> = CONFIGS.iter().map(|c| c.to_string()).collect();
            let mut more: Vec<String> = Vec::new();
            for (d, pre) in [("", "mise."), ("", ".mise."), (".config/mise/conf.d", "")] {
                for e in std::fs::read_dir(root.join(&home).join(d)).into_iter().flatten().flatten() {
                    let f = e.file_name().to_string_lossy().into_owned();
                    if f.starts_with(pre) && f.ends_with(".toml") && !names.contains(&f) {
                        more.push(within(d, &f));
                    }
                }
            }
            more.sort();
            names.append(&mut more);
            let mut dirs: Option<Vec<String>> = None;
            for f in &names {
                let file = within(&home, f);
                let Some(v) = read(root, &file).and_then(|t| toml::from_str::<Value>(&t).ok()) else { continue };
                let vars = v.get("vars").and_then(Value::as_table).into_iter().flatten();
                let vars: HashMap<String, String> =
                    vars.filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
                if let Some(t) = v.get("tasks").and_then(Value::as_table) {
                    m.table(root, t, &file, &home, &vars);
                }
                if let Some(inc) = v.get("task_config").and_then(|c| c.get("includes")).and_then(Value::as_array) {
                    dirs = Some(inc.iter().filter_map(|x| x.as_str()).map(|x| plain(x, &home, dir)).collect());
                }
            }
            for d in dirs.unwrap_or_else(|| TASK_DIRS.iter().map(|d| within(&home, d)).collect()) {
                if d.ends_with(".toml") {
                    if let Some(Value::Table(t)) = read(root, &d).and_then(|t| toml::from_str::<Value>(&t).ok()) {
                        m.table(root, &t, &d, &home, &HashMap::new());
                    }
                } else {
                    m.scripts(root, &d, &d, &home, 0);
                }
            }
        }
        m
    }

    fn add(&mut self, t: Task) {
        if !self.tasks.iter().any(|x| x.name == t.name) {
            self.tasks.push(t);
        }
    }

    fn table(&mut self, root: &Path, tasks: &toml::Table, file: &str, home: &str, vars: &HashMap<String, String>) {
        for (name, v) in tasks {
            let mut t =
                Task { name: name.clone(), file: file.to_string(), dir: home.to_string(), ..Default::default() };
            let mut lines = Vec::new();
            match v {
                Value::Table(v) => {
                    commands(v.get("run"), &mut lines, &mut t.calls);
                    t.describe(v, home);
                    if let Some(f) = v.get("file").and_then(Value::as_str) {
                        let at = plain(f, home, home);
                        match read(root, &at).filter(|_| !f.contains("://")) {
                            Some(text) => {
                                t.python = f.ends_with(".py") || python_shebang(&text);
                                lines.push(text);
                                t.file = at;
                            }
                            None => t.unread = Some(format!("runs {f}, which isn't in the repository")),
                        }
                    }
                    if v.contains_key("extends") && lines.is_empty() {
                        t.unread = Some("extends a template, which isn't read".into());
                    }
                }
                v => commands(Some(v), &mut lines, &mut t.calls),
            }
            t.body = VARS
                .replace_all(&lines.join("\n"), |c: &regex::Captures| {
                    vars.get(&c[1]).cloned().unwrap_or_else(|| c[0].to_string())
                })
                .into_owned();
            t.python |= python_shebang(&t.body);
            self.add(t);
        }
    }

    /// The scripts in a directory of file tasks: `db/seed.sh` is `db:seed`.
    fn scripts(&mut self, root: &Path, top: &str, dir: &str, home: &str, depth: usize) {
        let mut es: Vec<_> = std::fs::read_dir(root.join(dir)).into_iter().flatten().flatten().collect();
        es.sort_by_key(|e| e.file_name());
        for e in es {
            let at = within(dir, &e.file_name().to_string_lossy());
            if e.path().is_dir() {
                if depth < 4 {
                    self.scripts(root, top, &at, home, depth + 1);
                }
                continue;
            }
            let Some(text) = read(root, &at) else { continue };
            let mut name = at[top.len()..].trim_start_matches('/').replace('/', ":");
            if let Some(n) = name.strip_suffix(":_default") {
                name = n.to_string();
            }
            let mut t = Task {
                python: at.ends_with(".py") || python_shebang(&text),
                dir: home.to_string(),
                ..Default::default()
            };
            // Its settings are in comments: `#MISE depends=["build"]`.
            for c in HEADER.captures_iter(&text) {
                if let Ok(Value::Table(v)) = toml::from_str::<Value>(&c[1]) {
                    t.describe(&v, home);
                }
            }
            t.aliases.extend(name.rsplit_once('.').map(|(n, _)| n.to_string()));
            self.add(Task { name, file: at, body: text, ..t });
        }
    }
}

impl Task {
    /// The settings that say where a task runs, what else it's called and what it needs.
    fn describe(&mut self, v: &toml::Table, home: &str) {
        for k in ["depends", "depends_post"] {
            match v.get(k) {
                Some(Value::String(s)) => self.calls.extend(called(s)),
                Some(Value::Array(a)) => {
                    for d in a {
                        match d {
                            Value::String(s) => self.calls.extend(called(s)),
                            Value::Array(w) => {
                                let w: Vec<&str> = w.iter().filter_map(Value::as_str).collect();
                                self.calls.extend(called(&w.join(" ")));
                            }
                            Value::Table(t) => {
                                self.calls.extend(t.get("task").and_then(Value::as_str).and_then(called))
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        match v.get("alias") {
            Some(Value::String(s)) => self.aliases.push(s.clone()),
            Some(Value::Array(a)) => self.aliases.extend(a.iter().filter_map(Value::as_str).map(str::to_string)),
            _ => {}
        }
        if let Some(d) = v.get("dir").and_then(Value::as_str) {
            self.dir = plain(d, home, home);
        }
    }
}

impl Tasks for Mise {
    fn units(&self, call: &Call) -> Vec<Unit> {
        let named = |n: &String| *n == call.name || call.name.contains('*') && fits(&call.name, n);
        self.tasks
            .iter()
            .filter(|t| named(&t.name) || t.aliases.iter().any(named))
            .map(|t| Unit {
                at: format!("mise run {} ({})", t.name, t.file),
                body: t.body.clone(),
                python: t.python,
                dir: t.dir.clone(),
                calls: t.calls.clone(),
                unread: t.unread.clone(),
            })
            .collect()
    }
}

/// `run`: a command, or a list of commands and tasks.
fn commands(v: Option<&Value>, lines: &mut Vec<String>, calls: &mut Vec<Call>) {
    match v {
        Some(Value::String(s)) => lines.push(s.clone()),
        Some(Value::Array(a)) => a.iter().for_each(|x| commands(Some(x), lines, calls)),
        Some(Value::Table(t)) => {
            calls.extend(t.get("task").and_then(Value::as_str).and_then(called));
            let many = t.get("tasks").and_then(Value::as_array).into_iter().flatten();
            calls.extend(many.filter_map(Value::as_str).filter_map(called));
        }
        _ => {}
    }
}

/// `build --release`: a task with its arguments.
fn called(s: &str) -> Option<Call> {
    let mut w = s.split_whitespace().map(str::to_string);
    Some(Call { name: w.next()?, args: w.collect() })
}

/// A path with mise's names for directories filled in.
fn plain(p: &str, home: &str, cwd: &str) -> String {
    let p = ROOTS.replace_all(p, "");
    match CWD.is_match(&p) {
        true => within(cwd, CWD.replace_all(&p, "").trim_start_matches('/')),
        false => within(home, &p),
    }
}

static ROOTS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*config_root\s*\}\}/?").unwrap());
static CWD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*cwd\s*\}\}").unwrap());
static VARS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*vars\.([\w-]+)\s*\}\}").unwrap());
static HEADER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(?:#|//|::)\s*(?:MISE|\[MISE\])\s+(\S.*)$").unwrap());

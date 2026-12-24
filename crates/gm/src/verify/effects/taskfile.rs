//! A `Taskfile.yml` (go-task): tasks with their commands, dependencies and directories, simple
//! variables, and the Taskfiles it includes.

use std::collections::HashMap;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Value as Y;

use super::super::expr::scalar;
use super::runners::{Call, Opened, Tasks, Unit, file_in, fits, parent, read, upwards, within};

const NAMES: [&str; 8] = [
    "Taskfile.yml",
    "taskfile.yml",
    "Taskfile.yaml",
    "taskfile.yaml",
    "Taskfile.dist.yml",
    "taskfile.dist.yml",
    "Taskfile.dist.yaml",
    "taskfile.dist.yaml",
];

type Vars = HashMap<String, String>;

#[derive(Debug, Default)]
struct Taskfile {
    tasks: Vec<Task>,
    /// What stands for a namespace: another name of an include.
    unread: Vec<(String, String)>,
}

#[derive(Debug, Default, Clone)]
struct Task {
    name: String,
    aliases: Vec<String>,
    file: String,
    body: Vec<String>,
    dir: String,
    calls: Vec<Call>,
    vars: Vars,
}

/// What `task …` runs.
pub(super) fn open(root: &Path, dir: &str, args: &[&str]) -> Opened {
    let mut dir = dir.to_string();
    let mut file = None;
    let mut names: Vec<&str> = Vec::new();
    let mut vars: Vec<String> = Vec::new();
    let mut it = args.iter().copied();
    while let Some(a) = it.next() {
        let (flag, value) = match a.split_once('=') {
            Some((f, v)) if a.starts_with("--") => (f, Some(v)),
            _ => (a, None),
        };
        match flag {
            "--" => {
                vars.push(format!("CLI_ARGS={}", it.by_ref().collect::<Vec<_>>().join(" ")));
            }
            "-d" | "--dir" => dir = within(&dir, value.or_else(|| it.next()).unwrap_or("")),
            "-t" | "--taskfile" => file = value.or_else(|| it.next()),
            "-g" | "--global" => return Opened::Unread("a Taskfile outside the repository".into()),
            "-l" | "--list" | "-a" | "--list-all" | "--summary" | "--status" | "-n" | "--dry" | "-i" | "--init"
            | "-h" | "--help" | "--version" | "--completion" => return Opened::Nothing,
            "-C" | "--concurrency" | "-o" | "--output" | "-I" | "--interval" | "--sort" if value.is_none() => {
                it.next();
            }
            a if a.starts_with('-') => {}
            a if a.contains('=') => vars.push(a.to_string()),
            a => names.push(a),
        }
    }
    let path = match file {
        Some(f) if f.contains("://") => return Opened::Unread(format!("{f} isn't in the repository")),
        Some(f) => taskfile_at(root, &within(&dir, f)),
        None => upwards(&dir).iter().find_map(|d| file_in(root, d, &NAMES, false)),
    };
    let Some(path) = path else { return Opened::Unread("no Taskfile here".into()) };
    let mut t = Taskfile::default();
    if !t.load(root, &path, "", parent(&path), &Vars::new(), 0) {
        return Opened::Unread(format!("can't read {path}"));
    }
    if names.is_empty() {
        names.push("default");
    }
    let calls = names.into_iter().map(|n| Call { name: n.to_string(), args: vars.clone() }).collect();
    Opened::Run(Box::new(t), calls)
}

/// A Taskfile by its path, or the one in the directory it names.
fn taskfile_at(root: &Path, path: &str) -> Option<String> {
    if root.join(path).is_dir() { file_in(root, path, &NAMES, false) } else { Some(path.to_string()) }
}

fn list(v: Option<&Y>) -> impl Iterator<Item = &Y> {
    v.and_then(Y::as_sequence).into_iter().flatten()
}

fn vars_of(v: Option<&Y>, over: &Vars) -> Vars {
    let mut out = over.clone();
    for (k, v) in v.and_then(Y::as_mapping).into_iter().flatten() {
        if let (Some(k), Some(v)) = (scalar(k), scalar(v)) {
            out.insert(k, v);
        }
    }
    out
}

impl Taskfile {
    /// Read `file`, its tasks named with `ns` in front (`docs:`) and run in `home`.
    fn load(&mut self, root: &Path, file: &str, ns: &str, home: &str, over: &Vars, depth: usize) -> bool {
        let Some(doc) = read(root, file).and_then(|t| serde_yaml_ng::from_str::<Y>(&t).ok()) else { return false };
        let vars = vars_of(doc.get("vars"), over);
        for (name, inc) in doc.get("includes").and_then(Y::as_mapping).into_iter().flatten() {
            let Some(name) = scalar(name) else { continue };
            let flat = inc.get("flatten").and_then(Y::as_bool) == Some(true);
            let to = scalar(inc).or_else(|| inc.get("taskfile").and_then(scalar)).unwrap_or_default();
            let home = match inc.get("dir").and_then(scalar) {
                Some(d) => within(home, &fill(&d, &vars)),
                None => home.to_string(),
            };
            let mut spaces = vec![if flat { ns.to_string() } else { format!("{ns}{name}:") }];
            spaces.extend(list(inc.get("aliases")).filter_map(scalar).map(|a| format!("{ns}{a}:")));
            let at = (!to.contains("://") && depth < 4)
                .then(|| taskfile_at(root, &within(parent(file), &fill(&to, &vars))))
                .flatten();
            let given = vars_of(inc.get("vars"), &Vars::new());
            for ns in spaces {
                if !at.as_deref().is_some_and(|f| self.load(root, f, &ns, &home, &given, depth + 1)) {
                    self.unread.push((ns, to.clone()));
                }
            }
        }
        for (name, t) in doc.get("tasks").and_then(Y::as_mapping).into_iter().flatten() {
            let Some(name) = scalar(name) else { continue };
            let mut task = Task {
                name: format!("{ns}{name}"),
                aliases: list(t.get("aliases")).filter_map(scalar).map(|a| format!("{ns}{a}")).collect(),
                file: file.to_string(),
                dir: home.to_string(),
                vars: vars_of(t.get("vars"), &vars),
                ..Default::default()
            };
            if let Some(d) = t.get("dir").and_then(scalar) {
                task.dir = within(home, &fill(&d, &task.vars));
            }
            match t {
                Y::Mapping(_) => {
                    // What decides whether it runs is run too.
                    for c in list(t.get("preconditions")).chain(list(t.get("status"))) {
                        task.body.extend(scalar(c).or_else(|| c.get("sh").and_then(scalar)));
                    }
                    for d in list(t.get("deps")) {
                        task.command(&d.get("task").map_or_else(|| tagged(d), |_| d.clone()), ns);
                    }
                    for k in ["cmds", "cmd"] {
                        match t.get(k) {
                            Some(Y::Sequence(s)) => s.iter().for_each(|c| task.command(c, ns)),
                            Some(c) => task.command(c, ns),
                            None => {}
                        }
                    }
                }
                Y::Sequence(s) => s.iter().for_each(|c| task.command(c, ns)),
                c => task.command(c, ns),
            }
            // An included file doesn't replace a task of the file that includes it.
            self.tasks.retain(|x| x.name != task.name);
            self.tasks.push(task);
        }
        true
    }
}

/// A dependency written as a name, as the mapping it stands for.
fn tagged(d: &Y) -> Y {
    let mut m = serde_yaml_ng::Mapping::new();
    m.insert(Y::from("task"), d.clone());
    Y::Mapping(m)
}

impl Task {
    /// One entry of `cmds`: a command, a task to call, something deferred, or a loop over them.
    fn command(&mut self, c: &Y, ns: &str) {
        if let Some(line) = scalar(c) {
            self.body.push(line);
            return;
        }
        let items: Vec<String> = list(c.get("for")).filter_map(scalar).collect();
        let each: Vec<Option<&String>> = if items.is_empty() { vec![None] } else { items.iter().map(Some).collect() };
        for item in each {
            let mut own = Vars::new();
            own.extend(item.map(|i| ("ITEM".to_string(), i.clone())));
            if let Some(cmd) = c.get("cmd").and_then(scalar) {
                self.body.push(fill(&cmd, &own));
            }
            if let Some(name) = c.get("task").and_then(scalar) {
                let name = fill(&name, &own);
                // `:lint` is a task of the root Taskfile.
                let name = name.strip_prefix(':').map_or_else(|| format!("{ns}{name}"), str::to_string);
                let args = vars_of(c.get("vars"), &Vars::new())
                    .iter()
                    .map(|(k, v)| format!("{k}={}", fill(v, &own)))
                    .collect();
                self.calls.push(Call { name, args });
            }
        }
        if let Some(d) = c.get("defer") {
            self.command(d, ns);
        }
    }
}

impl Tasks for Taskfile {
    fn units(&self, call: &Call) -> Vec<Unit> {
        let is = |t: &&Task| {
            let all = std::iter::once(&t.name).chain(&t.aliases);
            all.into_iter().any(|n| *n == call.name || n.contains('*') && fits(n, &call.name))
        };
        let exact = self.tasks.iter().find(|t| t.name == call.name).or_else(|| self.tasks.iter().find(is));
        let Some(t) = exact else {
            // It's in an included file that couldn't be read.
            let of = self.unread.iter().find(|(ns, _)| call.name.starts_with(ns.as_str()));
            return of
                .map(|(_, from)| Unit {
                    at: format!("task {}", call.name),
                    unread: Some(format!("comes from {from}, which can't be read here")),
                    ..Default::default()
                })
                .into_iter()
                .collect();
        };
        let mut vars = t.vars.clone();
        vars.extend(call.args.iter().filter_map(|a| a.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())));
        vec![Unit {
            at: format!("task {} ({})", t.name, t.file),
            body: fill(&t.body.join("\n"), &vars),
            python: false,
            dir: t.dir.clone(),
            calls: t
                .calls
                .iter()
                .map(|c| Call { name: fill(&c.name, &vars), args: c.args.iter().map(|a| fill(a, &vars)).collect() })
                .collect(),
            unread: None,
        }]
    }
}

/// `{{.NAME}}` replaced by its value, where that's known.
fn fill(s: &str, vars: &Vars) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{\s*\.(\w+)\s*\}\}").unwrap());
    let mut out = s.to_string();
    for _ in 0..3 {
        let next = RE
            .replace_all(&out, |c: &regex::Captures| vars.get(&c[1]).cloned().unwrap_or_else(|| c[0].to_string()))
            .into_owned();
        if next == out {
            break;
        }
        out = next;
    }
    out
}

//! Failures about where a command ran: a script, a project file or a path that is in another
//! folder of the repository.

use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;

use super::{Failure, Hint, re};

/// Folders named in a hint, at most: more than that is no answer.
const MAX_FOLDERS: usize = 4;

/// The scripts of a folder's package.json.
fn scripts(dir: &Path) -> Vec<String> {
    let text = std::fs::read_to_string(dir.join("package.json")).unwrap_or_default();
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    v["scripts"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default()
}

/// A package script that isn't in this folder's package.json: where it is, or what this folder
/// calls it.
pub(super) fn script(f: &Failure) -> Option<Hint> {
    static MISSING: OnceLock<Regex> = OnceLock::new();
    static NONE: OnceLock<Regex> = OnceLock::new();
    let missing = re(
        &MISSING,
        r#"(?:Missing script:|Couldn't find a script named|Script not found|^error Command)\s*["'`]?([\w:.-]+)["'`]?"#,
    );
    let none = re(&NONE, r"Error: no test specified");
    let name = match f.find(missing) {
        Some(c) => c[1].to_string(),
        None if f.find(none).is_some() => "test".into(),
        None => return None,
    };
    let here = f.up().find(|d| d.join("package.json").is_file()).map(|d| (f.rel(d), scripts(d)));
    let stub = |dir: &str| {
        // npm's own placeholder isn't a test command.
        let text = std::fs::read_to_string(f.root.join(dir).join("package.json")).unwrap_or_default();
        name == "test" && text.contains("no test specified")
    };
    let mut there: Vec<String> = f.folders_with("package.json");
    there.retain(|d| {
        Some(d) != here.as_ref().map(|h| &h.0)
            && !d.split('/').any(crate::index::skip_dir)
            && scripts(&f.root.join(d)).contains(&name)
            && !stub(d)
    });
    const WHY: &str = "read from the repository's package.json files";
    // The same purpose under another name, in the folder it ran in.
    let like: Vec<String> = here
        .iter()
        .flat_map(|h| h.1.iter())
        .filter(|s| **s != name && s.split([':', '-', '.']).any(|p| p == name))
        .take(5)
        .map(|s| format!("`{s}`"))
        .collect();
    if !like.is_empty() {
        let at = here.map(|h| h.0).unwrap_or_default();
        let file = Path::new(&at).join("package.json").display().to_string();
        let text = format!("`{file}` has no `{name}` script; it has {}.", like.join(", "));
        return Some(Hint::new("script", &format!("{at}:{name}"), text, WHY));
    }
    if there.is_empty() || there.len() > MAX_FOLDERS {
        return None;
    }
    let pm = super::tools::manager_of(&f.root, &there[0]).map_or("npm", |m| m.0);
    let text = match there.as_slice() {
        [one] => format!("The `{name}` script is in `{one}/package.json`: `{}{pm} run {name}`.", f.cd(one)),
        many => format!(
            "The `{name}` script is in {}, not here: `{}{pm} run {name}` for the first.",
            many.iter().map(|d| format!("`{d}/package.json`")).collect::<Vec<_>>().join(", "),
            f.cd(&many[0])
        ),
    };
    Some(Hint::new("script", &name, text, WHY))
}

/// A tool that found no project file where it ran: the folders that have one.
pub(super) fn manifest(f: &Failure) -> Option<Hint> {
    const SIGNS: &[(&str, &str)] = &[
        (r"could not find `Cargo\.toml`", "Cargo.toml"),
        (r"go\.mod file not found|cannot find main module|go: no modules were found", "go.mod"),
        (
            r"No package\.json (?:was )?found|Couldn't find a package\.json|(?:open|read) .*package\.json",
            "package.json",
        ),
        (r"[Nn]o `?pyproject\.toml`? found|could not find a pyproject\.toml", "pyproject.toml"),
        (r"no makefile found|No rule to make target", "Makefile"),
        (r"[Nn]o justfile found", "justfile"),
        (r"no configuration file provided: not found", "docker-compose.yml"),
    ];
    static RES: OnceLock<Vec<(Regex, &str)>> = OnceLock::new();
    let res = RES.get_or_init(|| SIGNS.iter().map(|(p, n)| (Regex::new(p).unwrap(), *n)).collect());
    let (_, name) = res.iter().find(|(r, _)| f.find(r).is_some())?;
    if f.dir.join(name).is_file() && *name != "Makefile" {
        return None;
    }
    let mut dirs = f.folders_with(name);
    dirs.retain(|d| *d != f.rel(&f.dir) && !d.split('/').any(crate::index::skip_dir));
    if *name == "Makefile" && f.dir.join(name).is_file() {
        // The target is the question: only a Makefile that has it answers.
        static TARGET: OnceLock<Regex> = OnceLock::new();
        let t = f.find(re(&TARGET, r"No rule to make target [`']([\w./-]+)'"))?[1].to_string();
        dirs.retain(|d| {
            let text = std::fs::read_to_string(f.root.join(d).join(name)).unwrap_or_default();
            text.lines().any(|l| l.split(':').next().is_some_and(|x| l.contains(':') && x.split(' ').any(|w| w == t)))
        });
    }
    // The one at the top is the project; the others belong to it.
    if dirs.iter().any(String::is_empty) {
        dirs = vec![String::new()];
    }
    if dirs.is_empty() || dirs.len() > MAX_FOLDERS {
        return None;
    }
    let text = match dirs.as_slice() {
        [one] if one.is_empty() => format!("`{name}` is at the repository's top: run it in `{}`.", f.root.display()),
        [one] => {
            format!("The repository's `{name}` is in `{one}/`: start the command with `{}`.", f.cd(one).trim_end())
        }
        many => format!(
            "The repository's `{name}` files are in {}: run it in one of those.",
            many.iter().map(|d| format!("`{d}/`")).collect::<Vec<_>>().join(", ")
        ),
    };
    Some(Hint::new("folder", name, text, "the command ran in a folder without one"))
}

/// A path the command names that isn't there: where the repository has it.
pub(super) fn path(f: &Failure) -> Option<Hint> {
    static GONE: OnceLock<Vec<Regex>> = OnceLock::new();
    let res = GONE.get_or_init(|| {
        [
            r"(?i)([^\s:'\x22`()]+): no such file or directory",
            r"(?i)no such file or directory: ['\x22`]?([^\s'\x22`]+)",
            r"(?i)cannot (?:access|stat|open) ['\x22`]([^'\x22`]+)['\x22`]",
            r"can't open file '([^']+)'",
            r"file or directory not found: (\S+)",
            r"pathspec '([^']+)' did not match",
            r"ambiguous argument '([^']+)': unknown revision or path",
            r"Cannot find module '(/[^']+)'",
        ]
        .iter()
        .map(|p| Regex::new(p).unwrap())
        .collect()
    });
    let named = f.lines.iter().flat_map(|l| res.iter().filter_map(|r| r.captures(l)).map(|c| c[1].to_string()));
    for said in named.take(20) {
        // Only a path the agent wrote: one a program looks for itself is another matter.
        let words = f.commands.iter().flat_map(|c| c.iter().skip(1));
        let Some(word) = words.into_iter().find(|w| {
            let w = w.split("::").next().unwrap_or(w).trim_start_matches("./");
            !w.is_empty()
                && (w == said.trim_start_matches("./").split("::").next().unwrap_or("")
                    || said.ends_with(&format!("/{w}")))
        }) else {
            continue;
        };
        let asked = word.split("::").next().unwrap_or(word).trim_start_matches("./").trim_end_matches('/');
        if asked.is_empty() || asked.contains(['*', '$']) || f.dir.join(asked).exists() {
            continue;
        }
        if Path::new(asked).is_absolute() && !asked.starts_with(&*f.root.to_string_lossy()) {
            continue;
        }
        let rel = asked.strip_prefix(&*f.root.to_string_lossy()).unwrap_or(asked).trim_start_matches('/');
        const WHY: &str = "the path in the command isn't there from where it ran";
        if f.dir != f.root && f.root.join(rel).exists() {
            let here = f.rel(&f.dir);
            let text = match rel.strip_prefix(&format!("{here}/")) {
                Some(short) => format!("The command ran in `{here}/`, so `{rel}` is `{short}` from there."),
                None => format!(
                    "The command ran in `{here}/`; `{rel}` is relative to the repository's top, `{}`.",
                    f.root.display()
                ),
            };
            return Some(Hint::new("path", rel, text, WHY));
        }
        let Some(name) = rel.rsplit('/').next().filter(|n| n.contains('.') && n.len() > 4) else { continue };
        let found: Vec<String> =
            f.folders_with(name).into_iter().filter(|d| f.root.join(d).join(name).is_file()).collect();
        // A common name (`index.ts`) is in too many places to be the one meant.
        if found.is_empty() || found.len() > 3 {
            continue;
        }
        let at: Vec<String> = found.iter().map(|d| format!("`{}`", Path::new(d).join(name).display())).collect();
        let text = format!("There's no `{rel}`; the repository's `{name}` is at {}.", at.join(", "));
        return Some(Hint::new("path", rel, text, WHY));
    }
    None
}

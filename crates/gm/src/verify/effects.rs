//! Steps with side effects outside the worktree: cloud CLIs, deploys and publishes, secret
//! pulls, stopping processes, pushes. `gm verify` leaves them out unless `--allow-side-effects`
//! is given. A step's own script is read, and so are the repository's scripts, make targets and
//! package scripts it runs, a few levels down.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

/// What a step would do, and where that was read.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Effect {
    /// "calls a cloud CLI", "pulls secrets", …
    pub(super) what: String,
    /// The command that does it.
    pub(super) line: String,
    /// The script, make target or package script it was found in, when not the step's own.
    pub(super) via: Option<String>,
}

impl Effect {
    /// One line: what, the command, where.
    pub(super) fn describe(&self) -> String {
        let line: String = self.line.chars().take(90).collect();
        match &self.via {
            Some(v) => format!("{}: `{line}` in {v}", self.what),
            None => format!("{}: `{line}`", self.what),
        }
    }
}

/// The patterns gittem knows, with what they mean.
static BUILTIN: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    // A command word: at the start, or after a separator, `sudo`, `npx`, `$(`, a pipe…
    const AT: &str = r"(?:^|[\s;&|(`]|\$\()";
    [
        (
            format!(r"{AT}(?:sudo\s+)?(?:aws|gcloud|gsutil|bq|az|eksctl|doctl|heroku|flyctl)(?:\s|$)"),
            "calls a cloud CLI",
        ),
        (format!(r"{AT}(?:npx|pnpm|yarn|bunx|pnpx|npm\s+exec)?\s*(?:--yes\s+|-y\s+)?(?:aws-)?cdk(?:@\S+)?\s+\w"), "calls a cloud CLI"),
        (
            format!(r"{AT}(?:terraform|tofu|terragrunt)\s+(?:-\S+\s+)*(?:apply|destroy|import|plan|init|refresh|state|taint|untaint|output|force-unlock|workspace|login|run-all)\b"),
            "calls a cloud CLI",
        ),
        (format!(r"{AT}pulumi\s+(?:up|destroy|refresh|import|preview|stack|config\s+set)\b"), "calls a cloud CLI"),
        (
            format!(r"{AT}kubectl\s+(?:-\S+\s+)*(?:apply|create|delete|patch|replace|rollout|scale|set|edit|annotate|label|drain|cordon|uncordon|taint|exec|cp|port-forward|run|expose|autoscale|get|describe|logs|wait|top|diff)\b"),
            "talks to a Kubernetes cluster",
        ),
        (
            format!(r"{AT}helm\s+(?:install|upgrade|uninstall|delete|rollback|push|test|status|get|list|ls|history)\b"),
            "talks to a Kubernetes cluster",
        ),
        (format!(r"{AT}(?:vercel|netlify)\s+(?:\S+\s+)*?pull\b"), "pulls secrets"),
        (
            format!(r"{AT}(?:vercel|netlify|firebase|wrangler|serverless|sls|sam|eb|fly|cf)\s+(?:\S+\s+)*?(?:deploy|publish|push|remove|sync|create|terminate)\b"),
            "deploys",
        ),
        // A command named deploy (`deploy.sh`, `./deploy-prod`), or deploy as a target or
        // subcommand (`make deploy`, `npm run deploy:prod`); not a path such as `tests/deploy/`.
        (
            r"(?:^|[;&|(]\s*|\$\(\s*|(?:bash|sh|source)\s+)(?:\S*/)?deploy[\w.-]*(?:\s|$)|(?:^|\s)deploy(?:[:-]\S*)?(?:\s|$)"
                .to_string(),
            "deploys",
        ),
        (
            format!(r"(?:^|\s)--?publish\b|{AT}(?:twine\s+upload|(?:npm|pnpm|yarn|cargo|gem|poetry|uv|bun)\s+publish|dotnet\s+nuget\s+push|nuget\s+push|gem\s+push)\b"),
            "publishes a package",
        ),
        (format!(r"{AT}git\s+(?:-\S+\s+)*push\b"), "pushes to a remote"),
        (
            format!(r"{AT}curl\b[^|;&\n]*\s(?:-X\s*(?:POST|PUT|PATCH|DELETE)|--request\s+(?:POST|PUT|PATCH|DELETE)|-d|--data\S*|-F|--form|-T|--upload-file|--json)\b|{AT}wget\b[^|;&\n]*--(?:post|body)-(?:data|file)\b"),
            SENDS,
        ),
        (
            format!(r"\b(?:env|secrets?|dotenv)[-_:](?:pull|fetch|sync|download)\b|\b(?:pull|fetch|download)[-_](?:env|secrets?|dotenv)\b|\b(?:env|secrets?)\s+(?:pull|download|fetch)\b|{AT}doppler\s+(?:secrets\s+download|run)\b|{AT}op\s+(?:read|inject|run)\b|{AT}vault\s+(?:read|kv\s+get)\b|{AT}infisical\s+(?:export|run)\b|\bdotenv-vault\s+pull\b|\bsecretsmanager\s+get-secret-value\b|\bssm\s+get-parameters?\b|{AT}chamber\s+(?:exec|export|read)\b|{AT}sops\s+(?:-d|--decrypt)\b"),
            "pulls secrets",
        ),
        (
            format!(r"{AT}(?:pkill|killall)\b|{AT}kill\s+(?:-\S+\s+)*(?:\$\(|`)\s*(?:pgrep|pidof|lsof)\b|\bxargs\s+(?:-\S+\s+)*kill\b|{AT}fuser\s+(?:-\S+\s+)*-k\b"),
            "stops processes on this machine",
        ),
    ]
    .into_iter()
    .map(|(p, w)| (Regex::new(&p).unwrap(), w))
    .collect()
});

const SENDS: &str = "sends data to a web service";

/// A request to this machine.
static LOCAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(?:localhost|127\.0\.0\.1|0\.0\.0\.0)\b|\[::1\]").unwrap());

/// The patterns to look for: gittem's, and the project's own (`verify: side_effects:`).
pub(super) struct Patterns {
    own: Vec<(Regex, String)>,
}

impl Patterns {
    pub(super) fn new(extra: &[String]) -> Self {
        let own = extra
            .iter()
            .filter_map(|p| match Regex::new(p) {
                Ok(r) => Some((r, format!("matches `{p}` (side_effects in .gittem/project.yaml)"))),
                Err(e) => {
                    eprintln!("gm verify: side_effects pattern `{p}` in .gittem/project.yaml: {e}");
                    None
                }
            })
            .collect();
        Patterns { own }
    }

    fn line(&self, l: &str) -> Option<String> {
        // A request to this machine goes to a server the step started.
        let local = LOCAL.is_match(l);
        self.own.iter().find(|(r, _)| r.is_match(l)).map(|(_, w)| w.clone()).or_else(|| {
            BUILTIN.iter().find(|(r, w)| !(local && *w == SENDS) && r.is_match(l)).map(|(_, w)| w.to_string())
        })
    }

    /// The first side effect of a step's script run in `dir` (repository-relative).
    pub(super) fn find(&self, script: &str, root: &Path, dir: &str) -> Option<Effect> {
        self.scan(script, root, dir, None, 0)
    }

    fn scan(&self, script: &str, root: &Path, dir: &str, via: Option<&str>, depth: usize) -> Option<Effect> {
        for line in logical_lines(script) {
            if let Some(what) = self.line(&line) {
                return Some(Effect { what, line, via: via.map(str::to_string) });
            }
            if depth >= 3 {
                continue;
            }
            for cmd in line.split(['&', '|', ';']).map(str::trim).filter(|c| !c.is_empty()) {
                let words = words(cmd);
                if let Some(e) = self.follow(&words, root, dir, depth) {
                    return Some(e);
                }
            }
        }
        None
    }

    /// What a command runs from the repository: a make target, a package script, a shell script.
    fn follow(&self, words: &[String], root: &Path, dir: &str, depth: usize) -> Option<Effect> {
        let mut w: &[String] = words;
        // What runs the command: `sudo`, `timeout 900`, `nice -n 5`, `env A=1`, `if !`, …
        loop {
            match w.first().map(String::as_str) {
                Some(a)
                    if is_assignment(a)
                        || matches!(
                            a,
                            "sudo"
                                | "time"
                                | "nohup"
                                | "exec"
                                | "command"
                                | "env"
                                | "then"
                                | "do"
                                | "else"
                                | "if"
                                | "!"
                                | "while"
                                | "until"
                        ) =>
                {
                    w = &w[1..]
                }
                Some("timeout" | "gtimeout" | "nice") => {
                    w = &w[1..];
                    // Its options, then the duration (timeout) or nothing.
                    while w.first().is_some_and(|a| a.starts_with('-')) {
                        let opt = w[0].as_str();
                        w = &w[1..];
                        if matches!(opt, "-n" | "-s" | "-k" | "--signal" | "--kill-after") && !w.is_empty() {
                            w = &w[1..];
                        }
                    }
                    if w.first().is_some_and(|a| a.chars().next().is_some_and(|c| c.is_ascii_digit())) {
                        w = &w[1..];
                    }
                }
                _ => break,
            }
        }
        let w: Vec<&str> = w.iter().map(String::as_str).collect();
        let (first, rest) = w.split_first()?;
        let first = first.trim_start_matches("$(").trim_end_matches(')');
        if matches!(first, "make" | "gmake" | "MAKE") {
            return self.make(rest, root, dir, depth);
        }
        if matches!(first, "npm" | "pnpm" | "yarn" | "bun") {
            let name = match rest {
                ["run" | "run-script", n, ..] => n,
                [n, ..]
                    if !n.starts_with('-') && !matches!(*n, "exec" | "dlx" | "x" | "install" | "i" | "ci" | "add") =>
                {
                    n
                }
                _ => return None,
            };
            let pkg = std::fs::read_to_string(root.join(dir).join("package.json")).ok()?;
            let v: serde_json::Value = serde_json::from_str(&pkg).ok()?;
            let body = v["scripts"][*name].as_str()?;
            let at = format!("the package script `{name}`");
            return self.scan(body, root, dir, Some(&at), depth + 1);
        }
        if let Some(py) = python_file(first, rest, root, dir) {
            let text = std::fs::read_to_string(root.join(&py)).ok().filter(|t| t.len() < 400_000)?;
            let (re, what) = PYTHON.iter().find(|(re, _)| re.is_match(&text))?;
            let line = text.lines().find(|l| re.is_match(l)).unwrap_or("").trim().to_string();
            return Some(Effect { what: what.to_string(), line, via: Some(py.to_string_lossy().into_owned()) });
        }
        let file = match (first, rest) {
            ("bash" | "sh" | "zsh" | "source" | ".", [f, ..]) if !f.starts_with('-') => *f,
            (f, _) if f.ends_with(".sh") || f.starts_with("./") => f,
            _ => return None,
        };
        let rel = Path::new(dir).join(file.trim_start_matches("./"));
        let text = std::fs::read_to_string(root.join(&rel)).ok().filter(|t| t.len() < 200_000)?;
        // It runs where the step runs, not where it's kept.
        self.scan(&text, root, dir, Some(&rel.to_string_lossy()), depth + 1)
    }

    fn make(&self, args: &[&str], root: &Path, dir: &str, depth: usize) -> Option<Effect> {
        let mut dir = dir.to_string();
        let mut file = None;
        let mut targets = Vec::new();
        let mut it = args.iter();
        while let Some(a) = it.next() {
            match *a {
                "-C" | "--directory" => dir = Path::new(&dir).join(it.next()?).to_string_lossy().into_owned(),
                "-f" | "--file" | "--makefile" => file = it.next().map(|f| f.to_string()),
                "-j" | "-l" | "-o" | "-W" | "-I" => {
                    // `-j N`: a number takes the place of the value; `-j` alone runs unlimited.
                    if it.as_slice().first().is_some_and(|n| n.chars().all(|c| c.is_ascii_digit())) {
                        it.next();
                    }
                }
                a if a.starts_with('-') || is_assignment(a) => {}
                t => targets.push(t.to_string()),
            }
        }
        let mk = match file {
            Some(f) => Path::new(&dir).join(f),
            None => {
                // By the names in the directory: a file system that ignores case finds `makefile`
                // for `Makefile`.
                let names: Vec<String> = std::fs::read_dir(root.join(&dir))
                    .ok()?
                    .flatten()
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect();
                let name =
                    ["GNUmakefile", "makefile", "Makefile"].into_iter().find(|f| names.iter().any(|n| n == f))?;
                Path::new(&dir).join(name)
            }
        };
        let text = std::fs::read_to_string(root.join(&mk)).ok()?;
        let rules = Makefile::parse(&text);
        let mut seen = Vec::new();
        let mut todo: Vec<(String, usize)> = targets.into_iter().map(|t| (t, 0)).collect();
        if todo.is_empty() {
            todo.extend(rules.first_target().map(|t| (t, 0)));
        }
        while let Some((t, d)) = todo.pop() {
            if seen.contains(&t) || seen.len() > 40 {
                continue;
            }
            seen.push(t.clone());
            let Some((prereqs, recipe)) = rules.rule(&t) else { continue };
            let at = format!("make {t} ({})", mk.to_string_lossy());
            let body = recipe.join("\n").replace("$(MAKE)", "make").replace("${MAKE}", "make");
            if let Some(e) = self.scan(&body, root, &dir, Some(&at), depth + 1) {
                return Some(e);
            }
            if d < 3 {
                todo.extend(prereqs.into_iter().map(|p| (p, d + 1)));
            }
        }
        None
    }
}

/// What a Python script of the repository does outside it, read from its own source.
static PYTHON: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"\bboto3\.(?:client|resource|Session)\(|\bboto3\.session\.Session\(", "calls a cloud API (boto3)"),
        (
            r"\bfrom google\.cloud import\b|\bimport google\.cloud\b|\bfrom azure\.(?:storage|mgmt|identity)",
            "calls a cloud API",
        ),
        (r"\b(?:requests|httpx|session)\.(?:post|put|patch|delete)\(", "sends data to a web service"),
        (
            r"\bsubprocess\.\w+\(\s*\[\s*.(?:aws|gcloud|az|kubectl|cdk|terraform|pkill|killall).,",
            "calls a cloud CLI or stops processes",
        ),
    ]
    .into_iter()
    .map(|(p, w)| (Regex::new(p).unwrap(), w))
    .collect()
});

/// The repository's Python file a command runs: `python x.py`, `uv run python -m pkg.mod`, …
fn python_file(first: &str, rest: &[&str], root: &Path, dir: &str) -> Option<std::path::PathBuf> {
    let mut w: Vec<&str> = std::iter::once(first).chain(rest.iter().copied()).collect();
    // `uv run`, `poetry run`, `pipenv run`, `pdm run`, `hatch run`, with their options.
    if matches!(w.first(), Some(&("uv" | "poetry" | "pipenv" | "pdm" | "hatch"))) && w.get(1) == Some(&"run") {
        w.drain(..2);
        while w.first().is_some_and(|a| a.starts_with('-')) {
            let a = w.remove(0);
            if matches!(a, "--project" | "--directory" | "--with" | "--python" | "-p" | "--group" | "--extra")
                && !w.is_empty()
            {
                w.remove(0);
            }
        }
    }
    let py = w.first()?;
    if !(py.starts_with("python") || *py == "py") {
        return None;
    }
    let mut args = w[1..].iter().skip_while(|a| a.starts_with('-') && **a != "-m");
    let target = match args.next()? {
        &"-m" => {
            let m = args.next()?.replace('.', "/");
            let dirs = [dir, "", "src"];
            let mut found = dirs.iter().flat_map(|d| {
                [format!("{m}.py"), format!("{m}/__main__.py")].into_iter().map(move |f| Path::new(d).join(f))
            });
            found.find(|p| root.join(p).is_file())?
        }
        f if f.ends_with(".py") => Path::new(dir).join(f.trim_start_matches("./")),
        _ => return None,
    };
    root.join(&target).is_file().then_some(target)
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| {
        !k.is_empty()
            && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            && !k.starts_with(|c: char| c.is_ascii_digit())
    })
}

/// A script's lines as the shell reads them: continuations joined, comments and messages
/// (`echo`, `printf`) out.
fn logical_lines(script: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for l in script.lines() {
        let t = l.trim();
        if let Some(c) = t.strip_suffix('\\') {
            cur.push_str(c);
            cur.push(' ');
            continue;
        }
        cur.push_str(t);
        let line = std::mem::take(&mut cur);
        let line = line.trim_start_matches(['@', '-', '+']).trim().to_string();
        let word = line.split_whitespace().next().unwrap_or("");
        if line.is_empty() || line.starts_with('#') || matches!(word, "echo" | "printf" | "::notice::" | "::warning::")
        {
            continue;
        }
        out.push(line);
    }
    if !cur.trim().is_empty() {
        out.push(cur.trim().to_string());
    }
    out
}

/// A command's words, with quotes taken off (no expansion).
fn words(cmd: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut any = false;
    for c in cmd.chars() {
        match (quote, c) {
            (Some(q), c) if c == q => quote = None,
            (Some(_), c) => cur.push(c),
            (None, '\'' | '"') => {
                quote = Some(c);
                any = true;
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() || any {
                    out.push(std::mem::take(&mut cur));
                }
                any = false;
            }
            (None, c) => cur.push(c),
        }
    }
    if !cur.is_empty() || any {
        out.push(cur);
    }
    out
}

/// The rules of a Makefile, as far as reading them needs: targets, prerequisites (with simple
/// variables filled in) and recipe lines.
struct Makefile {
    rules: Vec<(Vec<String>, Vec<String>, Vec<String>)>,
}

impl Makefile {
    fn parse(text: &str) -> Self {
        let mut vars: std::collections::HashMap<String, String> = Default::default();
        let mut rules: Vec<(Vec<String>, Vec<String>, Vec<String>)> = Vec::new();
        let mut cur: Option<usize> = None;
        let mut joined = String::new();
        for raw in text.lines() {
            if let Some(c) = raw.strip_suffix('\\') {
                joined.push_str(c);
                joined.push(' ');
                continue;
            }
            joined.push_str(raw);
            let line = std::mem::take(&mut joined);
            if let Some(r) = line.strip_prefix('\t') {
                if let Some(i) = cur {
                    rules[i].2.push(r.to_string());
                }
                continue;
            }
            let t = line.split(" #").next().unwrap_or(&line).trim();
            if t.is_empty() || t.starts_with('#') {
                continue;
            }
            cur = None;
            if let Some((k, v)) = assignment(t) {
                let v = expand(&v, &vars);
                match k.1 {
                    "+=" => {
                        let e = vars.entry(k.0).or_default();
                        e.push(' ');
                        e.push_str(&v);
                    }
                    "?=" => {
                        vars.entry(k.0).or_insert(v);
                    }
                    _ => {
                        vars.insert(k.0, v);
                    }
                }
                continue;
            }
            let Some((targets, rest)) = t.split_once(':') else { continue };
            if targets.starts_with('.') || rest.starts_with('=') {
                continue;
            }
            let (prereqs, inline) = match rest.split_once(';') {
                Some((p, r)) => (p, Some(r.trim().to_string())),
                None => (rest, None),
            };
            let prereqs: Vec<String> = expand(prereqs.trim_start_matches(':'), &vars)
                .split_whitespace()
                .filter(|p| *p != "|" && !p.contains('$'))
                .map(str::to_string)
                .collect();
            rules.push((
                targets.split_whitespace().map(str::to_string).collect(),
                prereqs,
                inline.into_iter().collect(),
            ));
            cur = Some(rules.len() - 1);
        }
        Makefile { rules }
    }

    fn first_target(&self) -> Option<String> {
        self.rules.iter().flat_map(|r| r.0.iter()).find(|t| !t.contains('%')).cloned()
    }

    /// The prerequisites and recipe of `target`: its own rule, or a pattern rule (`%`).
    fn rule(&self, target: &str) -> Option<(Vec<String>, Vec<String>)> {
        let exact = self.rules.iter().filter(|r| r.0.iter().any(|t| t == target));
        let mut pre = Vec::new();
        let mut recipe = Vec::new();
        for r in exact {
            pre.extend(r.1.iter().cloned());
            recipe.extend(r.2.iter().cloned());
        }
        if recipe.is_empty() {
            for r in &self.rules {
                for t in r.0.iter().filter(|t| t.contains('%')) {
                    let (a, b) = t.split_once('%').unwrap_or((t, ""));
                    if target.len() >= a.len() + b.len() && target.starts_with(a) && target.ends_with(b) {
                        let stem = &target[a.len()..target.len() - b.len()];
                        pre.extend(r.1.iter().map(|p| p.replace('%', stem)));
                        recipe.extend(r.2.iter().map(|l| l.replace("$*", stem)));
                    }
                }
            }
        }
        (!pre.is_empty() || !recipe.is_empty()).then_some((pre, recipe))
    }
}

/// `NAME = value` (also `:=`, `::=`, `?=`, `+=`): ((name, operator), value).
fn assignment(line: &str) -> Option<((String, &'static str), String)> {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^(?:export\s+|override\s+)?([A-Za-z_][A-Za-z0-9_.-]*)\s*(::=|:=|\?=|\+=|=)\s*(.*)$").unwrap()
    });
    let c = RE.captures(line)?;
    let op = match &c[2] {
        "+=" => "+=",
        "?=" => "?=",
        _ => "=",
    };
    Some(((c[1].to_string(), op), c[3].trim().to_string()))
}

fn expand(s: &str, vars: &std::collections::HashMap<String, String>) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\$[({]([A-Za-z_][A-Za-z0-9_.-]*)[)}]").unwrap());
    let mut out = s.to_string();
    for _ in 0..4 {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn side_effects_in_commands() {
        let p = Patterns::new(&[]);
        let what = |s: &str| p.find(s, Path::new("/nonexistent"), "").map(|e| e.what);
        assert_eq!(what("aws ecr put-lifecycle-policy --repository-name x").as_deref(), Some("calls a cloud CLI"));
        assert_eq!(what("npx cdk@2.100.0 gc --action full").as_deref(), Some("calls a cloud CLI"));
        assert_eq!(what("pnpm cdk diff").as_deref(), Some("calls a cloud CLI"));
        assert_eq!(what("terraform apply -auto-approve").as_deref(), Some("calls a cloud CLI"));
        assert_eq!(what("terraform fmt -check"), None);
        assert_eq!(what("kubectl apply -f k8s/").as_deref(), Some("talks to a Kubernetes cluster"));
        assert_eq!(what("pkill -f \"vite preview\" || true").as_deref(), Some("stops processes on this machine"));
        assert_eq!(what("kill $(lsof -t -i:3000)").as_deref(), Some("stops processes on this machine"));
        assert_eq!(what("server & PID=$!\nkill $PID"), None, "its own background process");
        assert_eq!(what("make secrets-fetch-dev").as_deref(), Some("pulls secrets"));
        assert_eq!(what("uv run app env pull --stage dev").as_deref(), Some("pulls secrets"));
        assert_eq!(what("git push origin HEAD").as_deref(), Some("pushes to a remote"));
        assert_eq!(what("echo \"next: aws deploy\"\nruff check ."), None, "messages aren't commands");
        assert_eq!(what("# aws s3 sync\nruff check ."), None);
        assert_eq!(what("cargo test --workspace"), None);
        assert_eq!(what("pytest tests/aws_test.py"), None);
        assert_eq!(what("ruff check src/deploy/ tests/deploy"), None);
        assert_eq!(what("make deploy").as_deref(), Some("deploys"));
        assert_eq!(what("npm run deploy:prod").as_deref(), Some("deploys"));
        assert_eq!(what("./scripts/deploy.sh staging").as_deref(), Some("deploys"));
        assert_eq!(what("bash scripts/deploy-preview.sh").as_deref(), Some("deploys"));
        assert_eq!(what("make cdk-diff"), None, "a make target named cdk-…, with no Makefile here");
        assert_eq!(what("kubectl kustomize overlays/dev"), None);
        assert_eq!(what("helm lint charts/app"), None);
        assert_eq!(what("vercel pull --yes --environment=preview").as_deref(), Some("pulls secrets"));
        assert_eq!(
            what("curl -fsS -X POST https://hooks.example.com/x -d @body.json").as_deref(),
            Some("sends data to a web service")
        );
        assert_eq!(what("curl -fsS -X POST http://localhost:8080/health"), None, "a server the step started");
        assert_eq!(what("curl -fsSL https://example.com/install.sh -o install.sh"), None);
        let own = Patterns::new(&[r"\binternal-sync\b".to_string()]);
        assert!(own.find("internal-sync --all", Path::new("/x"), "").unwrap().what.contains("side_effects"));
    }

    #[test]
    fn side_effects_through_scripts_and_make() {
        let d = std::env::temp_dir().join(format!("gm-effects-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("scripts/ci")).unwrap();
        std::fs::write(
            d.join("scripts/ci/retention.sh"),
            "#!/bin/sh\nset -e\n# Apply the policy\naws ecr put-lifecycle-policy --repository-name \"$1\"\n",
        )
        .unwrap();
        std::fs::write(d.join("scripts/ci/lint.sh"), "ruff check .\n").unwrap();
        std::fs::write(
            d.join("Makefile"),
            "STAGES = dev\n.PHONY: check diff\ncheck: lint ## lint\n\truff check .\nlint:\n\tbash scripts/ci/lint.sh\ndiff: synth-$(STAGES)\nsynth-%:\n\t$(MAKE) cdk-$*\ncdk-dev:\n\t@npx cdk diff --all\n",
        )
        .unwrap();
        std::fs::write(d.join("package.json"), r#"{"scripts":{"ship":"wrangler deploy","test":"vitest"}}"#).unwrap();
        std::fs::write(
            d.join("scripts/ci/notify.py"),
            "import boto3\n\ndef main():\n    boto3.client(\"sqs\").send_message(QueueUrl=q, MessageBody=b)\n",
        )
        .unwrap();
        std::fs::write(d.join("scripts/ci/scope.py"), "import json, sys\nprint(json.dumps(sys.argv))\n").unwrap();
        let p = Patterns::new(&[]);
        let e = p.find("scripts/ci/retention.sh apply", &d, "").unwrap();
        assert_eq!(e.what, "calls a cloud CLI");
        assert_eq!(e.via.as_deref(), Some("scripts/ci/retention.sh"));
        assert!(p.find("bash scripts/ci/lint.sh", &d, "").is_none());
        assert!(p.find("make -j4 check", &d, "").is_none());
        let e = p.find("if [[ x == y ]]; then\n  timeout 900 make diff || echo slow\nfi", &d, "").unwrap();
        assert!(e.via.as_deref().unwrap().starts_with("make cdk-dev"));
        let e = p.find("make diff", &d, "").unwrap();
        assert_eq!(e.what, "calls a cloud CLI");
        assert!(e.via.unwrap().starts_with("make cdk-dev"));
        assert_eq!(p.find("pnpm ship", &d, "").map(|e| e.what).as_deref(), Some("deploys"));
        assert!(p.find("pnpm test", &d, "").is_none());
        let e = p.find("git diff --name-only | uv run python -m scripts.ci.notify --pr 1", &d, "").unwrap();
        assert_eq!((e.what.as_str(), e.via.as_deref()), ("calls a cloud API (boto3)", Some("scripts/ci/notify.py")));
        assert!(p.find("python3 scripts/ci/scope.py a b", &d, "").is_none());
        let _ = std::fs::remove_dir_all(&d);
    }
}

//! Side effects outside the repository (AS20): what an agent's session created that outlives
//! it, each with the command that undoes it. Pull requests, issues, tags and pushed branches,
//! containers and compose stacks, databases, global installs, deploys, cluster and cloud
//! changes, background processes. They are read from the shell commands the agent's hooks
//! report, and the hub adds its own watches, jobs and worktrees. The stop moment lists what's
//! still there.

mod store;

use std::sync::LazyLock;

use regex::Regex;
use serde::{Deserialize, Serialize};

pub use store::{Entry, Store, Who};

/// Something done outside the repository.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Effect {
    /// pull_request, issue, release, tag, branch, container, compose, database, kept_data,
    /// install, deploy, cluster, cloud, github, background, schedule, worktree, watch or job.
    pub kind: String,
    /// What was created or changed, in a few words.
    pub what: String,
    /// The command that undoes it, when there is one.
    #[serde(default)]
    pub undo: Option<String>,
    /// Where to see it.
    #[serde(default)]
    pub url: Option<String>,
    /// The undo runs in the folder the command ran in.
    #[serde(default)]
    pub here: bool,
}

fn effect(kind: &str, what: String, undo: Option<String>) -> Effect {
    Effect { kind: kind.into(), what, undo, url: None, here: false }
}

/// A word as a shell would read it back.
fn quote(w: &str) -> String {
    if !w.is_empty() && w.chars().all(|c| c.is_ascii_alphanumeric() || "-_./:@=,+%".contains(c)) {
        w.to_string()
    } else {
        format!("'{}'", w.replace('\'', "'\\''"))
    }
}

/// `s` matched literally by an extended regular expression, as `pkill -f` and `pgrep -f` read it.
fn ere_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if "\\.[]()*+?{}|^$".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn line(words: &[&str]) -> String {
    words.iter().map(|w| quote(w)).collect::<Vec<_>>().join(" ")
}

/// The first match of `re` in `text`, group 0.
fn find<'a>(re: &Regex, text: &'a str) -> Option<&'a str> {
    re.find(text).map(|m| m.as_str())
}

static PR_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://\S+/pull/\d+").unwrap());
static ISSUE_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://\S+/issues/\d+").unwrap());
static RELEASE_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://\S+/releases/tag/\S+").unwrap());
static VERCEL_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https://[\w.-]+\.vercel\.app\b").unwrap());
static CONTAINER_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^[0-9a-f]{64}$").unwrap());
/// A GraphQL mutation and its first field: `mutation { addStar(...) }` is `addStar`.
static MUTATION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\bmutation\b[^{]*\{\s*(\w+)").unwrap());
static NEW_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\s*\*\s+\[new (tag|branch)\]\s+\S+\s+->\s+(\S+)").unwrap());
static INSTANCE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#""InstanceId":\s*"(i-[0-9a-f]+)""#).unwrap());
static CREATE_DB: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)\bcreate\s+database\s+(?:if\s+not\s+exists\s+)?"?(\w+)"?"#).unwrap());

/// What a shell command line did outside the repository, read from its words and its output.
pub fn recognize(command: &str, output: &str) -> Vec<Effect> {
    let mut out = Vec::new();
    for c in crate::text::shell_commands(command) {
        let mut words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        // A `case` arm's label: `dnf)  dnf install -y git ;;`.
        if words.len() > 1 && words[0].ends_with(')') && !words[0].contains('(') {
            words.remove(0);
        }
        // `FOO=1 cmd`: assignments first; a flag that keeps test data is an effect of its own.
        let assigned = words.iter().take_while(|w| is_assignment(w)).count();
        for a in &words[..assigned] {
            let (k, v) = a.split_once('=').unwrap_or((a, ""));
            if k.to_ascii_uppercase().contains("KEEP")
                && matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes")
            {
                out.push(effect("kept_data", format!("kept what the run made (`{a}`): drop it when done"), None));
            }
        }
        let plain = without_redirects(&words[assigned..]);
        let mut rest = plain.as_slice();
        let mut background = c.background;
        // Where `xargs` reads the arguments it adds from.
        let mut fed: Option<String> = None;
        // Wrappers that run the command after them.
        while let Some((w, tail)) = rest.split_first() {
            match w.rsplit('/').next().unwrap_or(w) {
                "sudo" | "time" | "exec" | "command" => rest = tail,
                "xargs" => {
                    let (skip, file) = xargs_options(tail);
                    fed = Some(file.map_or("its input".into(), |f| format!("`{f}`")));
                    rest = &tail[skip..];
                }
                // `timeout 300 cmd`, `nice -n 10 cmd`, `retry -t 3 cmd`, `./ci/apt-retry.sh cmd`.
                n if matches!(n, "timeout" | "nice") || n.contains("retry") => {
                    let valued: &[&str] = match n {
                        "timeout" => &["-s", "--signal", "-k", "--kill-after"],
                        "nice" => &["-n", "--adjustment"],
                        _ => &["-t", "--times", "-n", "--tries", "-d", "--delay", "-s", "--sleep"],
                    };
                    let mut i = 0;
                    while let Some(a) = tail.get(i) {
                        if valued.contains(a) {
                            i += 2;
                        } else if a.starts_with('-') || a.chars().next().is_some_and(|c| c.is_ascii_digit()) {
                            i += 1;
                        } else {
                            break;
                        }
                    }
                    rest = &tail[i.min(tail.len())..];
                }
                "nohup" | "setsid" => {
                    background = true;
                    rest = tail;
                }
                "env" => rest = &tail[tail.iter().take_while(|w| is_assignment(w)).count()..],
                "npx" | "bunx" | "pnpx" => rest = &tail[tail.iter().take_while(|w| w.starts_with('-')).count()..],
                _ => break,
            }
        }
        let Some((prog, args)) = rest.split_first() else { continue };
        let prog = prog.rsplit('/').next().unwrap_or(prog);
        let before = out.len();
        one(prog, args, output, &mut out);
        // `xargs -a packages.txt sudo apt install -y`: the names come from the file.
        if let Some(from) = &fed
            && out.len() == before
            && let Some(undo) = package_remover(prog, args.first().copied().unwrap_or(""))
        {
            let undo = from
                .strip_prefix('`')
                .and_then(|f| f.strip_suffix('`'))
                .map(|f| format!("xargs -a {} {undo}", quote(f)));
            out.push(effect("install", format!("installed the packages `xargs` read from {from}"), undo));
        }
        // A long-running program sent to the background, unless it is one of the above.
        if background && out.len() == before && !matches!(prog, "gm" | "gittem" | "sleep" | "wait") {
            // `pkill -f` matches the command line as `ps` shows it (unquoted), as a regex.
            let argv: String = rest.join(" ").chars().take(80).collect();
            out.push(effect(
                "background",
                format!("left running in the background: `{}`", line(rest).chars().take(120).collect::<String>()),
                Some(format!("pkill -f {}", quote(&ere_escape(&argv)))),
            ));
        }
    }
    // A command line's output is all its commands': two pushes read the same new refs.
    let mut unique: Vec<Effect> = Vec::new();
    for e in out {
        if !unique.contains(&e) {
            unique.push(e);
        }
    }
    unique
}

/// The words without redirections (`> log`, `2>&1`, `<in`).
fn without_redirects<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut it = words.iter();
    while let Some(w) = it.next() {
        let digits = w.trim_start_matches(|c: char| c.is_ascii_digit());
        let redirect = digits.starts_with(['>', '<']) || w.starts_with("&>");
        if !redirect {
            out.push(*w);
        } else if matches!(digits.trim_start_matches('&'), ">" | ">>" | "<" | "<<" | "<<<") {
            it.next(); // its file is the next word
        }
    }
    out
}

fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// The arguments that aren't options, skipping the values of the options listed in `valued`.
fn positional<'a>(args: &[&'a str], valued: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if valued.contains(a) {
            it.next();
        } else if !a.starts_with('-') {
            out.push(*a);
        }
    }
    out
}

/// The value of an option, as `--name x` or `--name=x`.
fn option<'a>(args: &[&'a str], names: &[&str]) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, a)| {
        names.iter().find_map(|n| if a == n { args.get(i + 1).copied() } else { a.strip_prefix(&format!("{n}=")) })
    })
}

/// The options to carry into an undo: the same profile, region, namespace or host.
fn carried(args: &[&str], names: &[&str]) -> String {
    names.iter().filter_map(|n| option(args, &[n]).map(|v| format!(" {n} {}", quote(v)))).collect()
}

fn has(args: &[&str], flags: &[&str]) -> bool {
    args.iter().any(|a| flags.contains(a))
}

fn one(prog: &str, a: &[&str], output: &str, out: &mut Vec<Effect>) {
    let sub = |i: usize| a.get(i).copied().unwrap_or("");
    match prog {
        "gh" => match (sub(0), sub(1)) {
            ("pr", "create") => {
                if let Some(url) = find(&PR_URL, output) {
                    let n = url.rsplit('/').next().unwrap_or("");
                    let mut e =
                        effect("pull_request", format!("opened pull request #{n}"), Some(format!("gh pr close {url}")));
                    e.url = Some(url.into());
                    out.push(e);
                }
            }
            ("issue", "create") => {
                if let Some(url) = find(&ISSUE_URL, output) {
                    let n = url.rsplit('/').next().unwrap_or("");
                    let mut e = effect("issue", format!("opened issue #{n}"), Some(format!("gh issue close {url}")));
                    e.url = Some(url.into());
                    out.push(e);
                }
            }
            ("release", "upload") => {
                let p = positional(&a[2..], &["-R", "--repo"]);
                if let Some((tag, files)) = p.split_first() {
                    for f in files {
                        // `file#label` names the asset `file`'s base name.
                        let asset = f.split('#').next().unwrap_or(f).rsplit('/').next().unwrap_or(f);
                        out.push(effect(
                            "release",
                            format!("uploaded `{asset}` to release `{tag}`"),
                            Some(format!(
                                "gh release delete-asset {} {} --yes{}",
                                quote(tag),
                                quote(asset),
                                carried(a, &["--repo"])
                            )),
                        ));
                    }
                }
            }
            ("release", "create") => {
                let tag = positional(
                    &a[2..],
                    &["--target", "-t", "--title", "-n", "--notes", "-F", "--notes-file", "-R", "--repo"],
                );
                if let Some(tag) = tag.first() {
                    let mut e = effect(
                        "release",
                        format!("published release `{tag}`"),
                        Some(format!(
                            "gh release delete {} --cleanup-tag --yes{}",
                            quote(tag),
                            carried(a, &["--repo"])
                        )),
                    );
                    e.url = find(&RELEASE_URL, output).map(String::from);
                    out.push(e);
                }
            }
            ("repo", "create") => {
                if let Some(name) = positional(
                    &a[2..],
                    &[
                        "--description",
                        "-d",
                        "--homepage",
                        "-h",
                        "--source",
                        "-s",
                        "--remote",
                        "-r",
                        "--team",
                        "-t",
                        "--template",
                        "-p",
                        "--gitignore",
                        "-g",
                        "--license",
                        "-l",
                    ],
                )
                .first()
                {
                    out.push(effect(
                        "github",
                        format!("created repository `{name}`"),
                        Some(format!("gh repo delete {} --yes", quote(name))),
                    ));
                }
            }
            ("pr", "merge") => {
                let valued = [
                    "-t",
                    "--subject",
                    "-b",
                    "--body",
                    "-F",
                    "--body-file",
                    "-A",
                    "--author-email",
                    "--match-head-commit",
                ];
                let what = match positional(&a[2..], &valued).first() {
                    Some(pr) => format!("merged pull request {pr}"),
                    None => "merged the branch's pull request".to_string(),
                };
                out.push(effect("github", what, None));
            }
            ("workflow", "run") => {
                let valued = ["-r", "--ref", "-f", "--raw-field", "-F", "--field", "--json"];
                let name = positional(&a[2..], &valued).first().copied().unwrap_or("").to_string();
                out.push(effect("github", format!("started workflow `{name}`"), None));
            }
            ("api", _) => {
                let method = option(a, &["-X", "--method"])
                    .unwrap_or(if has(a, &["-f", "-F", "--field", "--raw-field", "--input"]) { "POST" } else { "GET" });
                if !method.eq_ignore_ascii_case("GET") {
                    let path = positional(
                        &a[1..],
                        &[
                            "-X",
                            "--method",
                            "-f",
                            "-F",
                            "--field",
                            "--raw-field",
                            "-H",
                            "--header",
                            "--input",
                            "-q",
                            "--jq",
                            "-t",
                            "--template",
                            "--hostname",
                            "--cache",
                        ],
                    );
                    let target = path.first().copied().unwrap_or("");
                    if target == "graphql" {
                        // Every GraphQL request is a POST; only a mutation changes anything. A
                        // document read from a file (`-F query=@q.graphql`) can't be seen: a read.
                        let doc: Vec<&str> = a.iter().filter_map(|w| w.strip_prefix("query=")).collect();
                        if let Some(m) = doc.iter().find_map(|d| MUTATION.captures(d)) {
                            out.push(effect("github", format!("changed GitHub: GraphQL mutation `{}`", &m[1]), None));
                        }
                    } else {
                        out.push(effect(
                            "github",
                            format!("changed GitHub: {} `{target}`", method.to_ascii_uppercase()),
                            None,
                        ));
                    }
                }
            }
            _ => {}
        },
        "git" => {
            let Some(i) = a.iter().position(|w| matches!(*w, "push" | "worktree")) else { return };
            match (sub(i), sub(i + 1)) {
                ("push", _) => {
                    let remote =
                        positional(&a[i + 1..], &["-o", "--push-option", "--repo", "--receive-pack", "--exec"])
                            .first()
                            .copied()
                            .unwrap_or("origin");
                    for c in NEW_REF.captures_iter(output) {
                        let (kind, name) = (&c[1], &c[2]);
                        out.push(effect(
                            if kind == "tag" { "tag" } else { "branch" },
                            format!("pushed new {kind} `{name}` to `{remote}`"),
                            Some(format!("git push {} --delete {}", quote(remote), quote(name))),
                        ));
                    }
                }
                ("worktree", "add") => {
                    if let Some(path) = positional(&a[i + 2..], &["-b", "-B", "--reason"]).first() {
                        let mut e = effect(
                            "worktree",
                            format!("added worktree `{path}`"),
                            Some(format!("git worktree remove {}", quote(path))),
                        );
                        e.here = true;
                        out.push(e);
                    }
                }
                _ => {}
            }
        }
        "docker" | "podman" if sub(0) == "compose" => compose(prog, &a[1..], out),
        "docker-compose" => compose(prog, a, out),
        "docker" | "podman" => match sub(0) {
            "run"
                if a.iter()
                    .any(|w| *w == "--detach" || (w.starts_with('-') && !w.starts_with("--") && w.contains('d'))) =>
            {
                let who = option(a, &["--name"])
                    .map(String::from)
                    .or_else(|| find(&CONTAINER_ID, output).map(|id| id[..12].to_string()));
                let image = positional(
                    &a[1..],
                    &[
                        "--name",
                        "-p",
                        "--publish",
                        "-e",
                        "--env",
                        "-v",
                        "--volume",
                        "--network",
                        "--env-file",
                        "-w",
                        "--workdir",
                        "--entrypoint",
                        "-u",
                        "--user",
                        "--platform",
                        "--restart",
                        "-l",
                        "--label",
                        "--mount",
                        "--hostname",
                        "-h",
                    ],
                );
                let image = image.first().copied().unwrap_or("a container");
                out.push(effect(
                    "container",
                    format!(
                        "started container {}`{image}`",
                        who.as_deref().map(|w| format!("`{w}` of ")).unwrap_or_default()
                    ),
                    who.map(|w| format!("{prog} rm -f {}", quote(&w))),
                ));
            }
            "volume" | "network" if sub(1) == "create" => {
                if let Some(name) =
                    positional(&a[2..], &["-d", "--driver", "--label", "-o", "--opt", "--subnet"]).first()
                {
                    out.push(effect(
                        "container",
                        format!("created {} `{name}`", sub(0)),
                        Some(format!("{prog} {} rm {}", sub(0), quote(name))),
                    ));
                }
            }
            _ => {}
        },
        "createdb" => {
            if let Some(db) = positional(
                a,
                &[
                    "-h",
                    "--host",
                    "-p",
                    "--port",
                    "-U",
                    "--username",
                    "-O",
                    "--owner",
                    "-T",
                    "--template",
                    "-E",
                    "--encoding",
                    "-D",
                    "--tablespace",
                    "-l",
                    "--locale",
                ],
            )
            .first()
            {
                let flags = carried(a, &["-h", "-p", "-U"]);
                out.push(effect(
                    "database",
                    format!("created database `{db}`"),
                    Some(format!("dropdb{flags} {}", quote(db))),
                ));
            }
        }
        "psql" => {
            if let Some(sql) = option(a, &["-c", "--command"])
                && let Some(c) = CREATE_DB.captures(sql)
            {
                let flags = carried(a, &["-h", "-p", "-U"]);
                out.push(effect(
                    "database",
                    format!("created database `{}`", &c[1]),
                    Some(format!("dropdb{flags} {}", &c[1])),
                ));
            }
        }
        "npm" | "pnpm" | "bun" if has(a, &["-g", "--global"]) && matches!(sub(0), "i" | "install" | "add") => {
            let undo = match prog {
                "npm" => "npm uninstall -g",
                "pnpm" => "pnpm remove -g",
                _ => "bun remove -g",
            };
            install(&positional(&a[1..], &[]), undo, out);
        }
        "yarn" if sub(0) == "global" && sub(1) == "add" => {
            install(&positional(&a[2..], &[]), "yarn global remove", out)
        }
        "cargo" if sub(0) == "install" => {
            let names = positional(
                &a[1..],
                &[
                    "--path",
                    "--git",
                    "--branch",
                    "--tag",
                    "--rev",
                    "--version",
                    "--features",
                    "-F",
                    "--root",
                    "--target",
                    "--profile",
                    "--index",
                    "--registry",
                    "-j",
                    "--jobs",
                    "--config",
                    "-Z",
                ],
            );
            match (names.is_empty(), option(a, &["--path"])) {
                (true, Some(p)) => out.push(effect(
                    "install",
                    format!("installed the package at `{p}` with cargo"),
                    Some("cargo uninstall <its package name>".into()),
                )),
                _ => install(&names, "cargo uninstall", out),
            }
        }
        "npm" | "pnpm" | "yarn" | "bun" if sub(0) == "publish" && !has(a, &["--dry-run"]) => {
            let tag = option(a, &["--tag"]).map(|t| format!(" with the tag `{t}`")).unwrap_or_default();
            out.push(effect("release", format!("published the package to the registry{tag}"), None));
        }
        // System packages: `sudo` is skipped before this.
        "apt-get" | "apt" | "dnf" | "yum" | "zypper" if sub(0) == "install" => {
            let names: Vec<&str> = positional(&a[1..], &["-o", "-t", "--target-release", "--option"])
                .into_iter()
                .filter(|n| !n.ends_with(".deb") && !n.ends_with(".rpm"))
                .collect();
            let undo = if matches!(prog, "apt-get" | "apt") { "sudo apt-get remove" } else { "sudo dnf remove" };
            install(&names, undo, out)
        }
        "apk" if sub(0) == "add" => install(&positional(&a[1..], &["-X", "--repository", "-t"]), "apk del", out),
        "brew" if matches!(sub(0), "install" | "reinstall") => {
            install(&positional(&a[1..], &[]), "brew uninstall", out)
        }
        "pipx" if sub(0) == "install" => {
            install(&positional(&a[1..], &["--python", "--pip-args", "--index-url"]), "pipx uninstall", out)
        }
        "uv" if sub(0) == "tool" && sub(1) == "install" => {
            install(&positional(&a[2..], &["--with", "--python", "-p", "--from"]), "uv tool uninstall", out)
        }
        "go" if sub(0) == "install" => {
            // One package, by module path (`x/cmd/y@v1`, or the current module's `x/cmd/y`) or
            // local (`./cmd/promtool/.`). A tree (`./...`) names no one binary, and is often a
            // build check.
            for p in positional(&a[1..], &["-tags", "-ldflags", "-gcflags"]).iter().filter(|p| !p.ends_with("...")) {
                let path = p.split('@').next().unwrap_or(p);
                let Some(bin) = path.split('/').rev().find(|s| !s.is_empty() && *s != ".") else { continue };
                if bin == ".." {
                    continue;
                }
                out.push(effect(
                    "install",
                    format!("installed `{p}` with go"),
                    Some(format!("rm \"$(go env GOPATH)/bin/{bin}\"")),
                ));
            }
        }
        "kubectl" => {
            let ns = carried(a, &["-n", "--namespace", "--context"]);
            let valued = [
                "-n",
                "--namespace",
                "--context",
                "-f",
                "--filename",
                "-o",
                "--output",
                "-l",
                "--selector",
                "--kubeconfig",
            ];
            match sub(0) {
                "apply" | "create" if option(a, &["-f", "--filename"]).is_some() => {
                    let f = option(a, &["-f", "--filename"]).unwrap_or("");
                    let mut e = effect(
                        "cluster",
                        format!("applied `{f}` to the cluster"),
                        Some(format!("kubectl delete -f {}{ns}", quote(f))),
                    );
                    e.here = !f.contains("://");
                    out.push(e);
                }
                "create" => {
                    let p = positional(&a[1..], &valued);
                    // `kubectl create secret generic NAME`: a secret's type comes before its name.
                    let p =
                        if p.first() == Some(&"secret") { [&p[..1], p.get(2..).unwrap_or(&[])].concat() } else { p };
                    if let [kind, name, ..] = p.as_slice() {
                        let kind = if *kind == "ns" { "namespace" } else { kind };
                        out.push(effect(
                            "cluster",
                            format!("created {kind} `{name}` in the cluster"),
                            Some(format!("kubectl delete {kind} {}{ns}", quote(name))),
                        ));
                    }
                }
                _ => {}
            }
        }
        "helm" if matches!(sub(0), "install" | "upgrade") && (sub(0) == "install" || has(a, &["--install", "-i"])) => {
            if let Some(r) = positional(
                &a[1..],
                &["-n", "--namespace", "-f", "--values", "--set", "--version", "--kube-context", "--repo", "--timeout"],
            )
            .first()
            {
                out.push(effect(
                    "cluster",
                    format!("installed Helm release `{r}`"),
                    Some(format!(
                        "helm uninstall {}{}",
                        quote(r),
                        carried(a, &["-n", "--namespace", "--kube-context"])
                    )),
                ));
            }
        }
        "kind" if sub(0) == "create" && sub(1) == "cluster" => {
            let name = carried(a, &["--name"]);
            out.push(effect(
                "cluster",
                format!(
                    "created a kind cluster{}",
                    option(a, &["--name"]).map(|n| format!(" `{n}`")).unwrap_or_default()
                ),
                Some(format!("kind delete cluster{name}")),
            ));
        }
        "k3d" if sub(0) == "cluster" && sub(1) == "create" => {
            let name = sub(2);
            out.push(effect(
                "cluster",
                format!("created a k3d cluster `{name}`"),
                Some(format!("k3d cluster delete {}", quote(name))),
            ));
        }
        "minikube" if sub(0) == "start" => {
            out.push(effect("cluster", "started minikube".into(), Some("minikube stop".into())))
        }
        "vercel" | "vc"
            if (matches!(sub(0), "" | "deploy") || sub(0).starts_with('-'))
                && !has(a, &["--version", "-v", "--help", "-h"]) =>
        {
            let prod = has(a, &["--prod", "--production"]);
            let url = find(&VERCEL_URL, output);
            let mut e = effect(
                "deploy",
                format!("deployed to Vercel{}", if prod { " production" } else { " (a preview)" }),
                match (prod, url) {
                    (true, _) => Some("vercel rollback".into()),
                    (false, Some(u)) => Some(format!("vercel remove {u} --yes")),
                    (false, None) => None,
                },
            );
            e.url = url.map(String::from);
            out.push(e);
        }
        "aws" => aws(a, output, out),
        "gcloud" | "az" | "flyctl" | "fly" | "heroku" | "netlify" | "wrangler" | "firebase" | "doctl" => {
            let verb = a.iter().find(|w| {
                matches!(
                    **w,
                    "create"
                        | "deploy"
                        | "delete"
                        | "update"
                        | "set"
                        | "publish"
                        | "apply"
                        | "add"
                        | "remove"
                        | "destroy"
                        | "scale"
                        | "restart"
                )
            });
            if let Some(v) = verb {
                out.push(effect(
                    "cloud",
                    format!(
                        "changed {prog}: `{prog} {}`",
                        a.iter()
                            .take_while(|w| *w != v)
                            .chain(std::iter::once(v))
                            .copied()
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    None,
                ));
            }
        }
        "terraform" | "tofu" | "pulumi" if matches!(sub(0), "apply" | "up" | "destroy" | "import") => {
            out.push(effect("cloud", format!("ran `{prog} {}`: changed infrastructure", sub(0)), None));
        }
        "tmux" if matches!(sub(0), "new" | "new-session") && has(a, &["-d"]) => {
            let name = option(a, &["-s"]);
            out.push(effect(
                "background",
                format!("started a detached tmux session{}", name.map(|n| format!(" `{n}`")).unwrap_or_default()),
                Some(match name {
                    Some(n) => format!("tmux kill-session -t {}", quote(n)),
                    None => "tmux ls  # then tmux kill-session -t <name>".into(),
                }),
            ));
        }
        "screen" if a.iter().any(|w| w.starts_with("-dm")) => {
            let name =
                option(a, &["-S"]).or_else(|| a.iter().find_map(|w| w.strip_prefix("-dmS")).filter(|s| !s.is_empty()));
            out.push(effect(
                "background",
                "started a detached screen session".into(),
                name.map(|n| format!("screen -S {} -X quit", quote(n))),
            ));
        }
        "launchctl" if matches!(sub(0), "load" | "bootstrap") => {
            let what = a.last().copied().unwrap_or("");
            out.push(effect(
                "schedule",
                format!("loaded `{what}` into launchd"),
                Some(format!("launchctl unload {}", quote(what))),
            ));
        }
        "crontab" if !has(a, &["-l", "-e", "-r"]) && !a.is_empty() => {
            out.push(effect(
                "schedule",
                "replaced the crontab".into(),
                Some("crontab -e  # and take out what was added".into()),
            ));
        }
        _ => {}
    }
}

/// Effects that are usually only for the session (a watch, a container, a database) and get in
/// the way when they're left: a stop lists them. The rest (a pull request, a release, a deploy)
/// is what the work was for, and only the ledger keeps them.
pub fn leftover(kind: &str) -> bool {
    matches!(
        kind,
        "watch"
            | "job"
            | "background"
            | "container"
            | "compose"
            | "database"
            | "kept_data"
            | "worktree"
            | "cluster"
            | "schedule"
    )
}

/// Whether a command line could undo something: only then does a hook tell the hub about it.
pub fn may_undo(command: &str) -> bool {
    const VERBS: &[&str] = &[
        "close",
        "delete",
        "--delete",
        "-d",
        "rm",
        "rb",
        "remove",
        "uninstall",
        "down",
        "stop",
        "kill",
        "quit",
        "unload",
        "bootout",
        "terminate-instances",
        "rollback",
        "kill-session",
        "-X",
    ];
    crate::text::shell_commands(command).iter().any(|c| {
        let w: Vec<&str> =
            c.words.iter().map(String::as_str).skip_while(|w| is_assignment(w) || *w == "sudo").collect();
        let prog = w.first().map(|p| p.rsplit('/').next().unwrap_or(p)).unwrap_or("");
        matches!(prog, "pkill" | "kill" | "killall" | "dropdb")
            || (prog == "psql" && command.to_ascii_lowercase().contains("drop database"))
            || w.iter().skip(1).any(|x| VERBS.contains(x))
    })
}

/// Whether `command` runs `undo`: the same program, and every word of the undo that isn't an
/// option in the command, in any order. A pull request's or an issue's URL is also matched by its
/// number.
pub fn undoes(command: &str, undo: &str) -> bool {
    let Some(u) = crate::text::shell_commands(undo).into_iter().next() else { return false };
    let needed: Vec<&str> = u.words.iter().map(String::as_str).filter(|w| !w.starts_with('-')).collect();
    let Some((prog, rest)) = needed.split_first() else { return false };
    crate::text::shell_commands(command).iter().any(|c| {
        let w: Vec<&str> =
            c.words.iter().map(String::as_str).skip_while(|w| is_assignment(w) || *w == "sudo").collect();
        w.first().is_some_and(|p| p.rsplit('/').next() == Some(prog))
            && rest.iter().all(|n| {
                w.iter().any(|x| {
                    x == n
                        || ((n.contains("/pull/") || n.contains("/issues/"))
                            && n.rsplit('/').next().is_some_and(|num| x.trim_start_matches('#') == num))
                })
            })
    })
}

/// How many words of `xargs`'s options come before its command, and the file `-a` reads.
fn xargs_options<'a>(args: &[&'a str]) -> (usize, Option<&'a str>) {
    let valued =
        ["-a", "-d", "-E", "-I", "-L", "-n", "-P", "-s", "--arg-file", "--delimiter", "--max-args", "--max-procs"];
    let (mut i, mut file) = (0, None);
    while let Some(a) = args.get(i) {
        if *a == "--" {
            return (i + 1, file);
        }
        if !a.starts_with('-') {
            break;
        }
        if let Some(f) = a.strip_prefix("--arg-file=") {
            file = Some(f);
        }
        if valued.contains(a) {
            if matches!(*a, "-a" | "--arg-file") {
                file = args.get(i + 1).copied();
            }
            i += 1;
        }
        i += 1;
    }
    (i.min(args.len()), file)
}

/// The command that removes what a system package manager's install added.
fn package_remover(prog: &str, sub: &str) -> Option<&'static str> {
    match (prog, sub) {
        ("apt-get" | "apt", "install") => Some("sudo apt-get remove"),
        ("dnf" | "yum" | "zypper", "install") => Some("sudo dnf remove"),
        ("apk", "add") => Some("apk del"),
        ("brew", "install") => Some("brew uninstall"),
        _ => None,
    }
}

fn install(names: &[&str], undo: &str, out: &mut Vec<Effect>) {
    for n in names {
        out.push(effect("install", format!("installed `{n}` on this machine"), Some(format!("{undo} {}", quote(n)))));
    }
}

fn compose(prog: &str, a: &[&str], out: &mut Vec<Effect>) {
    let Some(up) = a.iter().position(|w| *w == "up") else { return };
    if !has(&a[up..], &["-d", "--detach"])
        && !a[up..].iter().any(|w| w.starts_with('-') && !w.starts_with("--") && w.contains('d'))
    {
        return;
    }
    let base = if prog == "docker-compose" { "docker-compose".to_string() } else { format!("{prog} compose") };
    let args = line(&a[..up]);
    let mut e = effect(
        "compose",
        format!("started compose services{}", if args.is_empty() { String::new() } else { format!(" (`{args}`)") }),
        Some(format!("{base}{} down", if args.is_empty() { String::new() } else { format!(" {args}") })),
    );
    e.here = true;
    out.push(e);
}

fn aws(a: &[&str], output: &str, out: &mut Vec<Effect>) {
    let words = positional(a, &["--profile", "--region", "--output", "--query", "--endpoint-url"]);
    let (svc, op) = (words.first().copied().unwrap_or(""), words.get(1).copied().unwrap_or(""));
    let keep = carried(a, &["--profile", "--region"]);
    let dest = words.last().filter(|_| words.len() > 2);
    let undo = match (svc, op) {
        ("s3", "mb") => words.get(2).map(|b| format!("aws s3 rb {}{keep}", quote(b))),
        ("s3", "cp" | "mv" | "sync") => {
            let all = op == "sync" || has(a, &["--recursive"]);
            // Copied into a folder, the object's name isn't in the command.
            dest.filter(|d| d.starts_with("s3://") && (all || !d.ends_with('/')))
                .map(|d| format!("aws s3 rm {}{}{keep}", quote(d), if all { " --recursive" } else { "" }))
        }
        ("ec2", "run-instances") => {
            let ids: Vec<&str> =
                INSTANCE_ID.captures_iter(output).filter_map(|c| c.get(1)).map(|m| m.as_str()).collect();
            (!ids.is_empty()).then(|| format!("aws ec2 terminate-instances --instance-ids {}{keep}", ids.join(" ")))
        }
        _ => None,
    };
    let changes = matches!((svc, op), ("s3", "mb" | "rb" | "cp" | "mv" | "rm" | "sync"))
        && (op != "cp" && op != "sync" || dest.is_some_and(|w| w.starts_with("s3://")))
        || [
            "create-",
            "put-",
            "run-",
            "start-",
            "stop-",
            "update-",
            "delete-",
            "attach-",
            "detach-",
            "modify-",
            "terminate-",
            "tag-",
            "untag-",
            "register-",
            "deregister-",
            "enable-",
            "disable-",
            "invoke",
            "deploy",
            "publish",
            "send-",
            "set-",
            "add-",
            "remove-",
            "restore-",
            "reboot-",
            "import-",
        ]
        .iter()
        .any(|p| op.starts_with(p));
    if changes {
        out.push(effect("cloud", format!("changed AWS: `aws {svc} {op}`"), undo));
    }
}

#[cfg(test)]
mod tests;

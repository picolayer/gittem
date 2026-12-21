//! System topology: the deployable units in a repository (services, apps, lambdas, jobs, tools,
//! infrastructure from compose files) and how they connect.
//!
//! Units come from what deploys or runs: Dockerfiles (with Elastic Beanstalk `Dockerrun.aws.json`),
//! compose services, web/mobile/desktop app manifests, .NET app projects (`Sdk.Web`, MAUI, `Exe`),
//! and lambda handlers (`def handler(event, context)`, `export const handler`, `ILambdaContext`,
//! `lambda.Start`). Links come from:
//! - **api**: a unit's code (or a library it uses, a few hops away in the index) consumes a
//!   GraphQL field or HTTP route that another unit provides (see `contracts`);
//! - **depends_on** / **env**: compose `depends_on`, and service URLs in compose environments.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::Serialize;

use crate::index::CodeIndex;
use crate::paths::normalize;

mod declared;

/// Dependency hops from a unit's own code when looking for the APIs it calls: its files, the
/// libraries they use, and what those use.
const REACH_DEPTH: usize = 3;
const MAX_VIA: usize = 6;

#[derive(Debug, Clone, Serialize)]
pub struct Unit {
    pub id: String,
    pub name: String,
    /// service, web-app, mobile-app, desktop-app, lambda, job, tool, database, cache, queue, container
    pub kind: String,
    /// python, node, dotnet, go, rust, … (None for infrastructure images)
    pub runtime: Option<String>,
    /// Directory the unit owns ("" = repo root); for a lambda, its handler file.
    pub root: String,
    /// Entry point or manifest the unit was found from.
    pub entry: String,
    /// How it ships: docker, elastic-beanstalk, compose, lambda, vercel, image:<name>
    pub deploy: Vec<String>,
    /// What starts it: a schedule, queue/stream records, events, HTTP.
    pub trigger: Option<String>,
    /// Lambdas sharing a folder, or the compose file of an infrastructure container.
    pub group: Option<String>,
    /// Indexed files the unit owns.
    pub files: usize,
    /// GraphQL fields and HTTP routes it provides.
    pub provides: usize,
    /// Other names it is declared under: a CDK construct id, a function name in a template.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Link {
    pub from: String,
    pub to: String,
    /// api, depends_on, env
    pub kind: String,
    /// How many contracts (api) or references back the link.
    pub count: usize,
    /// Examples: `graphql:things`, `http:POST /api/login/verify (through services/x/client.py)`.
    pub via: Vec<String>,
}

#[derive(Debug, Default, Serialize)]
pub struct Topology {
    pub units: Vec<Unit>,
    pub links: Vec<Link>,
    pub stats: BTreeMap<String, usize>,
    pub duration_ms: u64,
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("topology regex"))
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

fn last_seg(dir: &str, repo: &str) -> String {
    if dir.is_empty() { repo.to_string() } else { dir.rsplit('/').next().unwrap_or(dir).to_string() }
}

fn under(path: &str, root: &str) -> bool {
    root.is_empty() || path == root || (path.starts_with(root) && path.as_bytes().get(root.len()) == Some(&b'/'))
}

fn slug(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

fn is_test(p: &str) -> bool {
    crate::impact::is_test_path(p)
        || p.split('/').any(|d| matches!(d, "tests" | "test" | "__tests__" | "e2e" | "fixtures"))
}

/// Job-like folders: batch work rather than a long-running service.
fn job_like(dir: &str) -> bool {
    dir.split('/').any(|d| matches!(d, "jobs" | "job" | "workers" | "worker" | "cron" | "batch"))
}

struct Found {
    units: Vec<Unit>,
    /// compose service name → unit id, per compose file, for links.
    compose_links: Vec<(String, String, String, String)>,
}

pub fn build(root: &Path, idx: &CodeIndex) -> Topology {
    let start = std::time::Instant::now();
    let Found { units, compose_links } = find_units(root, idx);
    // 2. Ownership: a lambda owns its handler; other units own the files below their folder
    //    (deepest wins). The repo root owns nothing: it would swallow everything.
    ownership_and_links(idx, units, compose_links, start)
}

/// The deployable units alone, without what they own or how they connect: what `explore` needs
/// to find the code of a service, job or lambda named in a question.
pub fn units(root: &Path, idx: &CodeIndex) -> Vec<Unit> {
    find_units(root, idx).units
}

/// The deployable units, and for each indexed file (by index position) the unit that owns it: a
/// lambda its handler, other units the files below their folder (the deepest one).
pub fn owners(root: &Path, idx: &CodeIndex) -> (Vec<Unit>, Vec<Option<usize>>) {
    let units = units(root, idx);
    let owner = owner_of(idx, &units);
    (units, owner)
}

/// Units with a folder of their own, deepest first: the first one a path is under owns it.
fn dir_units(units: &[Unit]) -> Vec<(usize, &str)> {
    let mut d: Vec<(usize, &str)> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.kind != "lambda" && !u.root.is_empty())
        .map(|(i, u)| (i, u.root.as_str()))
        .collect();
    d.sort_by_key(|(_, r)| std::cmp::Reverse(r.len()));
    d
}

fn owner_of(idx: &CodeIndex, units: &[Unit]) -> Vec<Option<usize>> {
    let lambda_at: HashMap<&str, usize> = units
        .iter()
        .enumerate()
        .filter(|(_, u)| u.kind == "lambda" && u.files == 1)
        .map(|(i, u)| (u.root.as_str(), i))
        .collect();
    let dir_units = dir_units(units);
    idx.files
        .iter()
        .map(|f| {
            lambda_at
                .get(f.path.as_str())
                .copied()
                .or_else(|| dir_units.iter().find(|(_, r)| under(&f.path, r)).map(|(u, _)| *u))
        })
        .collect()
}

fn find_units(root: &Path, idx: &CodeIndex) -> Found {
    let repo = root
        .canonicalize()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "repo".into());

    // 1. Manifests and deploy files.
    let mut manifests: Vec<String> = Vec::new();
    let mut walker = ignore::WalkBuilder::new(root);
    walker
        .hidden(false)
        .filter_entry(|e| !e.file_name().to_str().is_some_and(crate::index::skip_dir) && e.file_name() != ".git");
    for e in walker.build().flatten() {
        if !e.file_type().is_some_and(|t| t.is_file()) {
            continue;
        }
        let name = e.file_name().to_string_lossy();
        let interesting = name == "Dockerfile"
            || name == "Dockerrun.aws.json"
            || name == "package.json"
            || name == "vercel.json"
            || name.ends_with(".csproj")
            || declared::is_declaration(&name)
            || ((name.starts_with("docker-compose") || name.starts_with("compose"))
                && (name.ends_with(".yml") || name.ends_with(".yaml")));
        if interesting {
            let rel = e.path().strip_prefix(root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/");
            manifests.push(rel);
        }
    }
    manifests.sort();
    let has = |dir: &str, file: &str| {
        manifests.iter().any(|m| m == &if dir.is_empty() { file.to_string() } else { format!("{dir}/{file}") })
    };

    let mut found = Found { units: Vec::new(), compose_links: Vec::new() };
    let mut ids: BTreeSet<String> = BTreeSet::new();
    let mut add = |found: &mut Found, mut u: Unit| -> String {
        let base = u.id.clone();
        let mut n = 2;
        while ids.contains(&u.id) {
            u.id = format!("{base}-{n}");
            n += 1;
        }
        ids.insert(u.id.clone());
        let id = u.id.clone();
        found.units.push(u);
        id
    };

    // Dockerized services and jobs.
    let mut by_root: HashMap<String, String> = HashMap::new();
    for m in manifests.iter().filter(|m| m.ends_with("Dockerfile")) {
        let dir = parent(m).to_string();
        let mut deploy = vec!["docker".to_string()];
        if has(&dir, "Dockerrun.aws.json") {
            deploy.push("elastic-beanstalk".into());
        }
        let name = last_seg(&dir, &repo);
        let kind = if job_like(&dir) { "job" } else { "service" };
        let id = add(
            &mut found,
            Unit {
                id: slug(&name),
                name,
                kind: kind.into(),
                runtime: None,
                root: dir.clone(),
                entry: m.clone(),
                deploy,
                trigger: None,
                group: None,
                files: 0,
                provides: 0,
                aliases: Vec::new(),
            },
        );
        by_root.insert(dir, id);
    }

    // Apps from package.json (merged into a Dockerized unit in the same folder).
    for m in manifests.iter().filter(|m| m.ends_with("package.json")) {
        let dir = parent(m).to_string();
        let Ok(text) = std::fs::read_to_string(root.join(m)) else { continue };
        let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else { continue };
        if v.get("workspaces").is_some() || (dir.is_empty() && has("", "pnpm-workspace.yaml")) {
            continue;
        }
        let dep = |n: &str| ["dependencies", "devDependencies"].iter().any(|k| v[k].get(n).is_some());
        let scripts = &v["scripts"];
        let runnable = ["dev", "start", "build", "serve"].iter().any(|s| scripts.get(s).is_some());
        let kind = if dep("expo") || dep("react-native") {
            "mobile-app"
        } else if dep("electron") {
            "desktop-app"
        } else if [
            "next",
            "vite",
            "react-scripts",
            "@remix-run/react",
            "nuxt",
            "@sveltejs/kit",
            "astro",
            "gatsby",
            "@angular/core",
        ]
        .iter()
        .any(|d| dep(d))
        {
            "web-app"
        } else if ["express", "fastify", "koa", "@nestjs/core", "hono"].iter().any(|d| dep(d)) {
            "service"
        } else {
            continue;
        };
        if !runnable {
            continue;
        }
        let mut deploy = Vec::new();
        if has(&dir, "vercel.json") || dep("next") && kind == "web-app" {
            deploy.push("vercel".to_string());
        }
        if let Some(id) = by_root.get(&dir) {
            if let Some(u) = found.units.iter_mut().find(|u| &u.id == id) {
                u.runtime = Some("node".into());
                if kind != "service" {
                    u.kind = kind.into();
                }
                u.deploy.extend(deploy);
            }
            continue;
        }
        let name = v["name"]
            .as_str()
            .map(|n| n.rsplit('/').next().unwrap_or(n).to_string())
            .unwrap_or_else(|| last_seg(&dir, &repo));
        let id = add(
            &mut found,
            Unit {
                id: slug(&name),
                name,
                kind: kind.into(),
                runtime: Some("node".into()),
                root: dir.clone(),
                entry: m.clone(),
                deploy,
                trigger: None,
                group: None,
                files: 0,
                provides: 0,
                aliases: Vec::new(),
            },
        );
        by_root.insert(dir, id);
    }

    // .NET app projects: APIs, MAUI apps, executables (a project inside a Dockerized folder is
    // that service's entry, not a unit of its own).
    for m in manifests.iter().filter(|m| m.ends_with(".csproj")) {
        let Ok(text) = std::fs::read_to_string(root.join(m)) else { continue };
        let dir = parent(m).to_string();
        let name = m.rsplit('/').next().unwrap_or(m).trim_end_matches(".csproj").to_string();
        static EXE: OnceLock<Regex> = OnceLock::new();
        let exe = re(&EXE, r"<OutputType[^>]*>\s*(?:Win)?Exe\s*</OutputType>").is_match(&text);
        let test = text.contains("Microsoft.NET.Test.Sdk") || name.ends_with("Tests") || name.ends_with(".Tests");
        if test {
            continue;
        }
        let kind = if text.contains("Sdk=\"Microsoft.NET.Sdk.Web\"") {
            "service"
        } else if exe && dir.split('/').any(|d| matches!(d, "tools" | "tool" | "scripts" | "bench" | "benchmarks")) {
            "tool"
        } else if text.contains("<UseMaui>true</UseMaui>") && exe {
            "mobile-app"
        } else if text.contains("Amazon.Lambda") {
            "lambda"
        } else if exe {
            "tool"
        } else {
            continue;
        };
        if let Some((_, id)) =
            by_root.iter().filter(|(r, _)| !r.is_empty() && under(&dir, r)).max_by_key(|(r, _)| r.len())
        {
            if let Some(u) = found.units.iter_mut().find(|u| &u.id == id) {
                u.runtime = Some("dotnet".into());
                if u.entry.ends_with("Dockerfile") {
                    u.entry = m.clone();
                }
            }
            continue;
        }
        let id = add(
            &mut found,
            Unit {
                id: slug(&name),
                name,
                kind: kind.into(),
                runtime: Some("dotnet".into()),
                root: dir.clone(),
                entry: m.clone(),
                deploy: if kind == "lambda" { vec!["lambda".into()] } else { vec![] },
                trigger: None,
                group: None,
                files: 0,
                provides: 0,
                aliases: Vec::new(),
            },
        );
        by_root.insert(dir, id);
    }

    // Compose: services built from a folder map to that folder's unit; image-only services are
    // infrastructure.
    for m in manifests.iter().filter(|m| m.ends_with(".yml") || m.ends_with(".yaml")) {
        let Ok(text) = std::fs::read_to_string(root.join(m)) else { continue };
        let Ok(doc) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(&text) else { continue };
        let Some(services) = doc.get("services").and_then(|s| s.as_mapping()) else { continue };
        let base = parent(m).to_string();
        let mut names: HashMap<String, String> = HashMap::new();
        for (k, svc) in services {
            let Some(sname) = k.as_str() else { continue };
            let build = svc.get("build").and_then(|b| {
                b.as_str().map(String::from).or_else(|| b.get("context").and_then(|c| c.as_str()).map(String::from))
            });
            let image = svc.get("image").and_then(|i| i.as_str()).unwrap_or("");
            let id = if let Some(ctx) = build {
                let dir = normalize(&base, &ctx);
                match by_root.get(&dir) {
                    Some(id) => {
                        if let Some(u) = found.units.iter_mut().find(|u| &u.id == id)
                            && !u.deploy.iter().any(|d| d == "compose")
                        {
                            u.deploy.push("compose".into());
                        }
                        id.clone()
                    }
                    None => continue,
                }
            } else if !image.is_empty() {
                let img =
                    image.rsplit('/').next().unwrap_or(image).split(':').next().unwrap_or(image).to_ascii_lowercase();
                let kind = if [
                    "postgres",
                    "timescaledb",
                    "mysql",
                    "mariadb",
                    "mongo",
                    "mssql",
                    "clickhouse",
                    "cockroach",
                    "dynamodb-local",
                ]
                .iter()
                .any(|d| img.contains(d))
                {
                    "database"
                } else if ["redis", "memcached", "valkey", "dragonfly"].iter().any(|d| img.contains(d)) {
                    "cache"
                } else if ["rabbitmq", "kafka", "nats", "elasticmq", "localstack", "redpanda", "pulsar", "activemq"]
                    .iter()
                    .any(|d| img.contains(d))
                {
                    "queue"
                } else {
                    "container"
                };
                add(
                    &mut found,
                    Unit {
                        id: slug(&format!("{sname}-{}", last_seg(&base, &repo))),
                        name: sname.to_string(),
                        kind: kind.into(),
                        runtime: None,
                        root: String::new(),
                        entry: m.clone(),
                        deploy: vec![format!("image:{image}")],
                        trigger: None,
                        group: Some(m.clone()),
                        files: 0,
                        provides: 0,
                        aliases: Vec::new(),
                    },
                )
            } else {
                continue;
            };
            names.insert(sname.to_string(), id);
        }
        for (k, svc) in services {
            let Some(sname) = k.as_str() else { continue };
            let Some(from) = names.get(sname) else { continue };
            let deps: Vec<String> = match svc.get("depends_on") {
                Some(serde_yaml_ng::Value::Sequence(s)) => {
                    s.iter().filter_map(|x| x.as_str().map(String::from)).collect()
                }
                Some(serde_yaml_ng::Value::Mapping(mm)) => {
                    mm.keys().filter_map(|x| x.as_str().map(String::from)).collect()
                }
                _ => vec![],
            };
            for d in deps {
                if let Some(to) = names.get(&d) {
                    found.compose_links.push((
                        from.clone(),
                        to.clone(),
                        "depends_on".into(),
                        format!("{m}: {sname} depends_on {d}"),
                    ));
                }
            }
            let env_text =
                svc.get("environment").map(|e| serde_yaml_ng::to_string(e).unwrap_or_default()).unwrap_or_default();
            for (other, to) in &names {
                if other != sname
                    && to != from
                    && (env_text.contains(&format!("://{other}:"))
                        || env_text.contains(&format!("@{other}:"))
                        || env_text.contains(&format!("://{other}/")))
                {
                    found.compose_links.push((
                        from.clone(),
                        to.clone(),
                        "env".into(),
                        format!("{m}: {sname} environment names {other}"),
                    ));
                }
            }
        }
    }

    // Lambda handlers in indexed code.
    static PY: OnceLock<Regex> = OnceLock::new();
    static JS: OnceLock<Regex> = OnceLock::new();
    let py = re(&PY, r"(?m)^(?:async\s+)?def\s+(?:lambda_)?handler\s*\(\s*event\b");
    let js = re(
        &JS,
        r"(?m)^export\s+(?:const\s+handler\s*[:=]|(?:async\s+)?function\s+handler\s*\(\s*event)|^exports\.handler\s*=|^module\.exports\.handler\s*=",
    );
    let mut lambda_files: Vec<(String, &str)> = Vec::new();
    for f in &idx.files {
        if is_test(&f.path) {
            continue;
        }
        let hit = match f.lang.name() {
            "python" => py.is_match(&f.content),
            "typescript" | "javascript" => js.is_match(&f.content),
            "go" => f.content.contains("lambda.Start("),
            "csharp" => f.content.contains("ILambdaContext"),
            _ => false,
        };
        if hit {
            lambda_files.push((f.path.clone(), &f.content));
        }
    }
    let configs: Vec<&String> = idx.files.iter().map(|f| &f.path).filter(|p| p.contains("config")).collect();
    static SCHED: OnceLock<Regex> = OnceLock::new();
    let sched = re(&SCHED, r#"(?i)(?:schedule(?:_expression)?|cron|rate)\s*[=:]\s*["']([^"']+)["']"#);
    for (path, content) in &lambda_files {
        let file = path.rsplit('/').next().unwrap_or(path);
        let stem = file.rsplit_once('.').map(|(s, _)| s).unwrap_or(file);
        let dir = parent(path);
        // A generic file or folder name says nothing: use the nearest folder that does.
        let generic = |s: &str| {
            matches!(
                s,
                "index"
                    | "handler"
                    | "handlers"
                    | "main"
                    | "app"
                    | "src"
                    | "lambda"
                    | "lambdas"
                    | "lambda_function"
                    | "function"
                    | "functions"
                    | "api"
                    | "service"
            )
        };
        let name = if generic(stem) {
            dir.split('/').rev().find(|d| !generic(d)).map(String::from).unwrap_or_else(|| last_seg(dir, &repo))
        } else {
            stem.to_string()
        };
        // Trigger: a config file named after the lambda, else what the handler reads from `event`.
        let mut trigger = None;
        let cfg_name = format!("{stem}_config.");
        let cfg_name2 = format!("{stem}.");
        if let Some(cfg) = configs.iter().find(|c| {
            let f = c.rsplit('/').next().unwrap_or(c);
            f.starts_with(&cfg_name) || (f.starts_with(&cfg_name2) && c.as_str() != path.as_str())
        }) && let Some(f) = idx.files.iter().find(|f| &f.path == *cfg)
            && let Some(c) = sched.captures(&f.content)
        {
            trigger = Some(format!("schedule {}", &c[1]));
        }
        if trigger.is_none() {
            trigger =
                if content.contains("\"Records\"") || content.contains("'Records'") || content.contains(".Records") {
                    Some("records (queue / stream / bucket events)".into())
                } else if content.contains("detail-type") || content.contains("\"detail\"") {
                    Some("events".into())
                } else if content.contains("httpMethod")
                    || content.contains("requestContext")
                    || content.contains("rawPath")
                {
                    Some("http".into())
                } else {
                    None
                };
        }
        let runtime = match path.rsplit('.').next() {
            Some("py") => "python",
            Some("ts" | "js") => "node",
            Some("go") => "go",
            Some("cs") => "dotnet",
            _ => "",
        };
        add(
            &mut found,
            Unit {
                id: slug(&format!("lambda-{name}")),
                name,
                kind: "lambda".into(),
                runtime: (!runtime.is_empty()).then(|| runtime.to_string()),
                root: path.clone(),
                entry: path.clone(),
                deploy: vec!["lambda".into()],
                trigger,
                group: Some(dir.to_string()),
                files: 1,
                provides: 0,
                aliases: Vec::new(),
            },
        );
    }

    // Functions declared in infrastructure code: a name for a handler found above, or a lambda
    // whose handler the patterns above don't match.
    let settings = declared::settings(root);
    for d in declared::find(root, idx, &manifests, &settings) {
        if let Some(u) = found.units.iter_mut().find(|u| u.kind == "lambda" && u.root == d.handler) {
            for n in d.names {
                if n != u.name && !u.aliases.contains(&n) {
                    u.aliases.push(n);
                }
            }
            continue;
        }
        let file = d.handler.rsplit('/').next().unwrap_or(&d.handler);
        let runtime = match file.rsplit('.').next() {
            Some("py") => Some("python"),
            Some("ts" | "js" | "mjs" | "cjs") => Some("node"),
            Some("go") => Some("go"),
            Some("cs") => Some("dotnet"),
            _ => None,
        };
        let mut names = d.names.into_iter();
        let name = names.next().unwrap_or_default();
        add(
            &mut found,
            Unit {
                id: slug(&format!("lambda-{name}")),
                name,
                kind: "lambda".into(),
                runtime: runtime.map(String::from),
                root: d.handler.clone(),
                entry: d.handler.clone(),
                deploy: vec!["lambda".into()],
                trigger: None,
                group: Some(d.from),
                files: 1,
                provides: 0,
                aliases: names.collect(),
            },
        );
    }
    found
}

fn ownership_and_links(
    idx: &CodeIndex,
    mut units: Vec<Unit>,
    compose_links: Vec<(String, String, String, String)>,
    start: std::time::Instant,
) -> Topology {
    let n = idx.files.len();
    let owner = owner_of(idx, &units);
    let mut owned: Vec<Vec<usize>> = vec![Vec::new(); units.len()];
    for (fi, o) in owner.iter().enumerate() {
        if let Some(u) = o {
            owned[*u].push(fi);
        }
    }
    for (u, files) in owned.iter().enumerate() {
        if units[u].kind != "lambda" {
            units[u].files = files.len();
        }
        if units[u].runtime.is_none() && !files.is_empty() {
            let mut langs: HashMap<&str, usize> = HashMap::new();
            for &f in files {
                *langs.entry(idx.files[f].lang.name()).or_default() += 1;
            }
            units[u].runtime = langs.into_iter().max_by_key(|(_, c)| *c).map(|(l, _)| match l {
                "typescript" | "tsx" | "javascript" => "node".to_string(),
                "csharp" => "dotnet".to_string(),
                x => x.to_string(),
            });
        }
    }

    // 3. API links through contracts.
    let contracts = idx.contracts();
    let mut provider_units: HashMap<&str, BTreeSet<usize>> = HashMap::new();
    for (path, ps) in &contracts.providers {
        let Some(fi) = idx.file_index(path) else { continue };
        let Some(u) = owner[fi] else { continue };
        for p in ps {
            provider_units.entry(p.key.as_str()).or_default().insert(u);
        }
        units[u].provides += ps.len();
    }
    // Consumer file → contract keys it consumes (code only: documents are linked through the
    // code generated from them, and also count for their own unit).
    let mut consumes: HashMap<usize, Vec<&str>> = HashMap::new();
    let mut doc_owner: Vec<(&str, &str)> = Vec::new();
    for (key, files) in &contracts.consumers {
        for f in files.keys() {
            if is_test(f) {
                continue;
            }
            match idx.file_index(f) {
                Some(fi) => consumes.entry(fi).or_default().push(key.as_str()),
                None => doc_owner.push((f.as_str(), key.as_str())),
            }
        }
    }
    let mut api: BTreeMap<(usize, usize), (BTreeSet<String>, BTreeSet<String>)> = BTreeMap::new();
    let mut import_lines: HashMap<usize, Option<String>> = HashMap::new();
    let mut seen: Vec<u32> = vec![0; n];
    let mut stamp = 0u32;
    for (u, files) in owned.iter().enumerate() {
        if files.is_empty() {
            continue;
        }
        stamp += 1;
        let mut frontier: Vec<usize> = files.iter().copied().filter(|&f| !is_test(&idx.files[f].path)).collect();
        for &f in &frontier {
            seen[f] = stamp;
        }
        for depth in 0..=REACH_DEPTH {
            let mut next = Vec::new();
            for &f in &frontier {
                if let Some(keys) = consumes.get(&f) {
                    for key in keys {
                        for &p in provider_units.get(key).into_iter().flatten() {
                            if p != u {
                                let e = api.entry((u, p)).or_default();
                                e.0.insert(key.to_string());
                                if owner[f] != Some(u) && e.1.len() < 3 {
                                    e.1.insert(idx.files[f].path.clone());
                                }
                            }
                        }
                    }
                }
                if depth < REACH_DEPTH {
                    let imports = import_lines
                        .entry(f)
                        .or_insert_with(|| import_text(&idx.files[f].content, idx.files[f].lang.name()));
                    for &d in idx.deps_of(f) {
                        // Don't walk into another unit's own code (that is that unit, not a
                        // library), and only follow modules the file imports: a shared name is
                        // not a dependency.
                        if seen[d] != stamp
                            && (owner[d].is_none() || owner[d] == Some(u))
                            && !is_test(&idx.files[d].path)
                            && imported(imports.as_deref(), &idx.files[d].path)
                        {
                            seen[d] = stamp;
                            next.push(d);
                        }
                    }
                }
            }
            frontier = next;
        }
    }
    // Operation documents (not indexed code) count for the unit that owns their folder.
    let dir_units = dir_units(&units);
    for (doc, key) in doc_owner {
        let Some(u) = dir_units.iter().find(|(_, r)| under(doc, r)).map(|(u, _)| *u) else { continue };
        for &p in provider_units.get(key).into_iter().flatten() {
            if p != u {
                api.entry((u, p)).or_default().0.insert(key.to_string());
            }
        }
    }

    let mut links: Vec<Link> = api
        .into_iter()
        .map(|((from, to), (keys, through))| {
            let mut via: Vec<String> = keys.iter().take(MAX_VIA).cloned().collect();
            if !through.is_empty() {
                via.push(format!("through {}", through.into_iter().collect::<Vec<_>>().join(", ")));
            }
            Link { from: units[from].id.clone(), to: units[to].id.clone(), kind: "api".into(), count: keys.len(), via }
        })
        .collect();
    let mut compose: BTreeMap<(String, String, String), Vec<String>> = BTreeMap::new();
    for (from, to, kind, why) in compose_links {
        compose.entry((from, to, kind)).or_default().push(why);
    }
    for ((from, to, kind), why) in compose {
        links.push(Link { from, to, kind, count: why.len(), via: why.into_iter().take(MAX_VIA).collect() });
    }
    links.sort_by(|a, b| b.count.cmp(&a.count).then(a.from.cmp(&b.from)));

    units.sort_by(|a, b| {
        kind_rank(&a.kind).cmp(&kind_rank(&b.kind)).then(a.group.cmp(&b.group)).then(a.name.cmp(&b.name))
    });
    let mut stats: BTreeMap<String, usize> = BTreeMap::new();
    for u in &units {
        *stats.entry(u.kind.clone()).or_default() += 1;
    }
    stats.insert("links".into(), links.len());
    Topology { units, links, stats, duration_ms: start.elapsed().as_millis() as u64 }
}

/// Import statements of a file, for languages that import by module path (None: don't filter).
fn import_text(content: &str, lang: &str) -> Option<String> {
    match lang {
        "python" => Some(
            content
                .lines()
                .filter(|l| {
                    let t = l.trim_start();
                    t.starts_with("import ") || t.starts_with("from ")
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        "typescript" | "tsx" | "javascript" => Some(
            content
                .lines()
                .filter(|l| {
                    l.contains("import ") || l.contains("require(") || l.contains("from \"") || l.contains("from '")
                })
                .collect::<Vec<_>>()
                .join("\n"),
        ),
        _ => None,
    }
}

/// Whether `imports` names the module at `path` (its file stem, or its folder for an index file).
fn imported(imports: Option<&str>, path: &str) -> bool {
    let Some(imports) = imports else { return true };
    let file = path.rsplit('/').next().unwrap_or(path);
    let stem = file.split('.').next().unwrap_or(file);
    let name =
        if matches!(stem, "__init__" | "index" | "mod") { parent(path).rsplit('/').next().unwrap_or("") } else { stem };
    !name.is_empty() && imports.contains(name)
}

fn kind_rank(k: &str) -> u8 {
    match k {
        "web-app" | "mobile-app" | "desktop-app" => 0,
        "service" => 1,
        "job" => 2,
        "lambda" => 3,
        "database" | "cache" | "queue" => 4,
        "container" => 5,
        _ => 6,
    }
}

/// `base/./ctx/../x` → normalized relative path.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_units_and_links() {
        let t = std::env::temp_dir().join(format!("gm-topo-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        w("api/Dockerfile", "FROM python:3.12\n");
        w("api/Dockerrun.aws.json", "{}\n");
        w(
            "api/schema.py",
            "import strawberry\n\n@strawberry.type\nclass Query:\n    @strawberry.field\n    def order_total(self) -> int:\n        return 1\n",
        );
        w("web/package.json", r#"{"name":"@acme/dashboard","scripts":{"dev":"vite"},"devDependencies":{"vite":"6"}}"#);
        w("web/src/ops.graphql", "query orderTotal { orderTotal }\n");
        w("web/src/use.ts", "import { useOrderTotalQuery } from './gen'\nexport const x = useOrderTotalQuery()\n");
        w(
            "lambdas/send_digest.py",
            "from libs.client import read_total\n\ndef handler(event, context):\n    return read_total()\n",
        );
        w("lambdas/config/send_digest_config.py", "config = Config(schedule=\"rate(5 minutes)\")\n");
        w("libs/client.py", "QUERY = \"\"\"query { orderTotal }\"\"\"\n\ndef read_total():\n    return post(QUERY)\n");
        w(
            "docker-compose.yml",
            "services:\n  api:\n    build: ./api\n    depends_on: [db]\n    environment:\n      DATABASE_URL: postgres://u:p@db:5432/x\n  db:\n    image: postgres:17\n",
        );
        let idx = CodeIndex::build(&t).unwrap();
        let topo = build(&t, &idx);
        let kind = |name: &str| topo.units.iter().find(|u| u.name == name).map(|u| u.kind.as_str());
        assert_eq!(kind("api"), Some("service"));
        assert_eq!(kind("dashboard"), Some("web-app"));
        assert_eq!(kind("send_digest"), Some("lambda"));
        assert_eq!(kind("db"), Some("database"));
        let api = topo.units.iter().find(|u| u.name == "api").unwrap();
        assert!(
            api.deploy.contains(&"elastic-beanstalk".to_string()) && api.deploy.contains(&"compose".to_string()),
            "{:?}",
            api.deploy
        );
        assert_eq!(api.provides, 1);
        let lambda = topo.units.iter().find(|u| u.name == "send_digest").unwrap();
        assert_eq!(lambda.trigger.as_deref(), Some("schedule rate(5 minutes)"));
        let has = |from: &str, to: &str, kind: &str| {
            topo.links.iter().any(|l| l.from == from && l.to == to && l.kind == kind)
        };
        assert!(has("dashboard", "api", "api"), "{:#?}", topo.links);
        assert!(has("lambda-send-digest", "api", "api"), "{:#?}", topo.links);
        assert!(
            topo.links.iter().any(|l| l.from == "api" && l.kind == "depends_on" && l.to.starts_with("db-")),
            "{:#?}",
            topo.links
        );
        assert!(topo.links.iter().any(|l| l.from == "api" && l.kind == "env"), "{:#?}", topo.links);
        let _ = std::fs::remove_dir_all(&t);
    }
}

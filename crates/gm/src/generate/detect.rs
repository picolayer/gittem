//! Generators recognized from their own configuration files. Each reads the file that says what it
//! reads and writes; when that isn't in the file, the generator is listed with why gittem can't
//! run it, and `.gittem/generate.yaml` can declare it.

use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_yaml_ng::Value as Y;

use super::{Files, Generator, join, join_pattern};

/// Vendored code, and projects that exist to be tests' data.
fn not_ours(path: &str) -> bool {
    path.split('/').any(|p| {
        matches!(
            p,
            "node_modules"
                | "vendor"
                | "third_party"
                | "third-party"
                | "testdata"
                | "test-fixtures"
                | "fixtures"
                | "__fixtures__"
                | "__tests__"
                | "tests"
                | "test"
                | "examples"
                | "templates"
        )
    })
}

struct At<'a> {
    root: &'a Path,
    files: &'a Files,
    path: &'a str,
    dir: &'a str,
}

impl At<'_> {
    fn text(&self) -> Option<String> {
        std::fs::read_to_string(self.root.join(self.path)).ok()
    }

    fn yaml(&self) -> Option<Y> {
        serde_yaml_ng::from_str(&self.text()?).ok()
    }

    /// `tool`, or `tool folder` for one that isn't at the root.
    fn named(&self, tool: &str) -> String {
        if self.dir.is_empty() { tool.to_string() } else { format!("{tool} {}", self.dir) }
    }

    fn generator(&self, name: String, run: String, inputs: &[String], outputs: &[String]) -> Generator {
        let at = |ps: &[String]| ps.iter().filter_map(|p| join_pattern(self.dir, p)).collect::<Vec<_>>();
        Generator {
            name,
            run,
            dir: self.dir.to_string(),
            inputs: at(inputs),
            outputs: at(outputs),
            stage: None,
            from: self.path.to_string(),
            cannot: None,
        }
    }

    fn cannot(&self, name: String, run: String, why: &str) -> Generator {
        Generator { cannot: Some(why.to_string()), ..self.generator(name, run, &[], &[]) }
    }

    /// The nearest `package.json` at or above this file, and its text.
    fn package(&self) -> Option<(String, serde_json::Value)> {
        let mut dir = self.dir;
        loop {
            let p = if dir.is_empty() { "package.json".to_string() } else { format!("{dir}/package.json") };
            if self.files.ids.contains_key(&p) {
                let text = std::fs::read_to_string(self.root.join(&p)).ok()?;
                return Some((dir.to_string(), serde_json::from_str(&text).ok()?));
            }
            if dir.is_empty() {
                return None;
            }
            dir = dir.rsplit_once('/').map_or("", |(d, _)| d);
        }
    }
}

pub(super) fn detect(root: &Path, files: &Files) -> Vec<Generator> {
    let mut out: Vec<Generator> = Vec::new();
    for path in files.paths() {
        let (dir, name) = path.rsplit_once('/').unwrap_or(("", path));
        if not_ours(dir) {
            continue;
        }
        let at = At { root, files, path, dir };
        match name {
            "buf.gen.yaml" | "buf.gen.yml" => out.extend(buf(&at)),
            "sqlc.yaml" | "sqlc.yml" | "sqlc.json" => out.extend(sqlc(&at)),
            "openapitools.json" => out.extend(openapi_tools(&at)),
            "package.json" => out.extend(openapi_typescript(&at)),
            "Makefile" | "justfile" | "Justfile" | "pyproject.toml" | "Taskfile.yml" => out.extend(sqlacodegen(&at)),
            _ if CODEGEN.is_match(name) => out.extend(graphql(&at)),
            _ if name.ends_with(".prisma") => out.extend(prisma(&at)),
            _ => {}
        }
    }
    // Two configurations in one folder: the file tells them apart.
    for i in 1..out.len() {
        if out[..i].iter().any(|g| g.name == out[i].name) {
            out[i].name = format!("{} ({})", out[i].name, out[i].from.rsplit('/').next().unwrap_or_default());
        }
    }
    out
}

static CODEGEN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(graphql[.-])?codegen\.(ya?ml|ts|js|mjs|cjs|mts|cts)$").expect("a valid pattern"));

fn strings(v: Option<&Y>) -> Vec<String> {
    match v {
        Some(Y::String(s)) => vec![s.clone()],
        Some(Y::Sequence(a)) => a.iter().filter_map(|x| x.as_str().map(String::from)).collect(),
        _ => vec![],
    }
}

fn is_url(s: &str) -> bool {
    s.contains("://") || s.contains("${")
}

const FROM_URL: &str = "it reads its schema from a running service, not from a file; to generate from a file, declare it in `.gittem/generate.yaml`";
const NO_OUTPUTS: &str = "its outputs couldn't be read from its configuration; declare it in `.gittem/generate.yaml`";

fn buf(at: &At) -> Option<Generator> {
    let y = at.yaml()?;
    let outs: Vec<String> =
        y.get("plugins")?.as_sequence()?.iter().filter_map(|p| p.get("out")?.as_str().map(String::from)).collect();
    let mut from: Vec<String> = y
        .get("inputs")
        .and_then(Y::as_sequence)
        .into_iter()
        .flatten()
        .filter_map(|i| i.get("directory")?.as_str().map(String::from))
        .collect();
    if from.is_empty() {
        from.push(".".into());
    }
    let mut inputs: Vec<String> = from.iter().map(|d| format!("{d}/**/*.proto")).collect();
    inputs.extend(["buf.yaml", "buf.lock", "buf.work.yaml"].map(String::from));
    let (name, run) = (at.named("buf"), "buf generate".to_string());
    if outs.is_empty() {
        return Some(at.cannot(name, run, NO_OUTPUTS));
    }
    Some(at.generator(name, run, &inputs, &outs))
}

fn sqlc(at: &At) -> Option<Generator> {
    let y = at.yaml()?;
    let (mut inputs, mut outs) = (Vec::new(), Vec::new());
    // Version 1 has `packages` with a path each, version 2 `sql` with outputs per language.
    for p in y.get("packages").and_then(Y::as_sequence).into_iter().flatten() {
        inputs.extend(strings(p.get("schema")));
        inputs.extend(strings(p.get("queries")));
        outs.extend(strings(p.get("path")));
    }
    for s in y.get("sql").and_then(Y::as_sequence).into_iter().flatten() {
        inputs.extend(strings(s.get("schema")));
        inputs.extend(strings(s.get("queries")));
        for g in s.get("gen").and_then(Y::as_mapping).into_iter().flat_map(|m| m.values()) {
            outs.extend(strings(g.get("out")));
        }
        for g in s.get("codegen").and_then(Y::as_sequence).into_iter().flatten() {
            outs.extend(strings(g.get("out")));
        }
    }
    let (name, run) = (at.named("sqlc"), "sqlc generate".to_string());
    if outs.is_empty() || inputs.is_empty() {
        return Some(at.cannot(name, run, NO_OUTPUTS));
    }
    Some(at.generator(name, run, &inputs, &outs))
}

fn graphql(at: &At) -> Option<Generator> {
    let (_, package) = at.package()?;
    let uses = |k: &str| package.get(k).and_then(|d| d.get("@graphql-codegen/cli")).is_some();
    if !uses("devDependencies") && !uses("dependencies") {
        return None;
    }
    let file = at.path.rsplit('/').next().unwrap_or(at.path);
    let (name, run) = (at.named("graphql-codegen"), format!("graphql-codegen --config {file}"));
    let (schema, documents, outs) = if file.ends_with(".yml") || file.ends_with(".yaml") {
        let y = at.yaml()?;
        let outs = y.get("generates").and_then(Y::as_mapping).into_iter().flat_map(|m| m.keys());
        let outs = outs.filter_map(|k| k.as_str().map(String::from)).collect();
        (strings(y.get("schema")), strings(y.get("documents")), outs)
    } else {
        script_config(&at.text()?)
    };
    if schema.iter().any(|s| is_url(s)) {
        return Some(at.cannot(name, run, FROM_URL));
    }
    if outs.is_empty() || schema.is_empty() {
        return Some(at.cannot(name, run, NO_OUTPUTS));
    }
    let inputs: Vec<String> = schema.into_iter().chain(documents).collect();
    Some(at.generator(name, run, &inputs, &outs))
}

static STRING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"["'`]([^"'`\n]+)["'`]"#).expect("a valid pattern"));
static OUTPUT_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"["'`]([^"'`\n]+)["'`]\s*:\s*\{"#).expect("a valid pattern"));

/// `schema`, `documents` and the keys of `generates` in a configuration written as code, when
/// they are written out.
fn script_config(text: &str) -> (Vec<String>, Vec<String>, Vec<String>) {
    let value = |key: &str| -> Vec<String> {
        let Some(at) = text.find(&format!("{key}:")) else { return vec![] };
        let rest = text[at + key.len() + 1..].trim_start();
        let end = if rest.starts_with('[') { rest.find(']') } else { rest.find([',', '\n']) };
        let part = &rest[..end.unwrap_or(rest.len())];
        if part.contains("process.env") {
            return vec!["${env}".into()];
        }
        STRING.captures_iter(part).map(|c| c[1].to_string()).collect()
    };
    let outs = text.find("generates:").map(|i| &text[i..]).unwrap_or_default();
    // A file or a folder; a plugin's own options have no path for a key.
    let outs = OUTPUT_KEY.captures_iter(outs).map(|c| c[1].to_string()).filter(|k| k.contains(['/', '.'])).collect();
    (value("schema"), value("documents"), outs)
}

fn openapi_tools(at: &At) -> Vec<Generator> {
    let v: serde_json::Value = at.text().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut out = Vec::new();
    for (key, g) in v["generator-cli"]["generators"].as_object().into_iter().flatten() {
        let run = format!("openapi-generator-cli generate --generator-key {key}");
        let name = at.named(&format!("openapi-generator {key}"));
        let spec = g["inputSpec"].as_str().or(g["glob"].as_str()).unwrap_or_default().replace("#{cwd}/", "");
        let to = g["output"].as_str().unwrap_or_default().replace("#{cwd}/", "");
        out.push(if is_url(&spec) {
            at.cannot(name, run, FROM_URL)
        } else if spec.is_empty() || to.is_empty() || to.contains("#{") {
            at.cannot(name, run, NO_OUTPUTS)
        } else {
            at.generator(name, run, &[spec], &[to])
        });
    }
    out
}

/// `openapi-typescript api.yaml -o src/api.ts` in a package's scripts.
fn openapi_typescript(at: &At) -> Vec<Generator> {
    let v: serde_json::Value = at.text().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let mut out = Vec::new();
    for (script, cmd) in v["scripts"].as_object().into_iter().flatten() {
        let Some(cmd) = cmd.as_str() else { continue };
        let words: Vec<&str> = cmd.split_whitespace().map(|w| w.trim_matches(['"', '\''])).collect();
        let Some(i) = words.iter().position(|w| *w == "openapi-typescript") else { continue };
        let args: Vec<&str> =
            words[i + 1..].iter().take_while(|w| !matches!(**w, "&&" | "||" | ";" | "|")).copied().collect();
        let to = args.iter().enumerate().find_map(|(n, a)| match *a {
            "-o" | "--output" => args.get(n + 1).copied(),
            a => a.strip_prefix("--output="),
        });
        let from = args.iter().find(|a| !a.starts_with('-') && Some(**a) != to);
        let name = at.named(&format!("openapi-typescript {script}"));
        out.push(match (from, to) {
            (Some(f), _) if is_url(f) || f.contains('$') => at.cannot(name, cmd.into(), FROM_URL),
            (Some(f), Some(t)) => at.generator(name, cmd.into(), &[f.to_string()], &[t.to_string()]),
            _ => at.cannot(name, cmd.into(), NO_OUTPUTS),
        });
    }
    out
}

static PRISMA_OUT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?ms)^generator\s+\w+\s*\{[^}]*?^\s*output\s*=\s*"([^"]+)""#).expect("a valid pattern")
});

/// A Prisma schema whose client is written into the repository. Without `output` it goes to
/// node_modules, where installing puts it.
fn prisma(at: &At) -> Option<Generator> {
    let outs: Vec<String> = PRISMA_OUT.captures_iter(&at.text()?).filter_map(|c| join(at.dir, &c[1])).collect();
    if outs.is_empty() || outs.iter().any(|o| o.contains("node_modules")) {
        return None;
    }
    let (package, _) = at.package()?;
    // The schema can be a folder of files; the generator block is in one of them.
    let folder = at
        .files
        .paths()
        .any(|p| p != at.path && p.ends_with(".prisma") && p.rsplit_once('/').map_or("", |(d, _)| d) == at.dir);
    let schema = if folder { at.dir } else { at.path };
    let rel = if package.is_empty() { schema } else { schema.strip_prefix(&format!("{package}/"))? };
    let name = if package.is_empty() { "prisma".to_string() } else { format!("prisma {package}") };
    Some(Generator {
        dir: package.clone(),
        inputs: vec![if folder { format!("{}/*.prisma", at.dir) } else { at.path.to_string() }],
        outputs: outs,
        ..at.generator(name, format!("prisma generate --schema {rel}"), &[], &[])
    })
}

/// SQLAlchemy models written by sqlacodegen, which reads a live database.
fn sqlacodegen(at: &At) -> Option<Generator> {
    let text = at.text()?;
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| l.contains("sqlacodegen ") && !l.starts_with('#') && (l.contains("://") || l.contains('$')))?;
    let why = "it reads a running database; declare it in `.gittem/generate.yaml`, with the migrations as its inputs and a `stage` if it needs a password";
    Some(at.cannot(at.named("sqlacodegen"), line.trim_start_matches('@').to_string(), why))
}

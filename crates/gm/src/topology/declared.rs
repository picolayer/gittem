//! Functions declared in infrastructure code, and the files that hold their handlers:
//! `serverless.yml`, SAM and CloudFormation templates, CDK stacks (TypeScript and Python),
//! Terraform, and `topology.deployables` in `.gittem/project.yaml` for layouts none of these
//! describe.

use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::Deserialize;

use crate::index::CodeIndex;
use crate::paths::normalize;

/// A function some file declares, with the indexed file that holds its handler.
#[derive(Debug, Clone, PartialEq)]
pub struct Declared {
    /// The names it goes by: the construct or resource id, the function name.
    pub names: Vec<String>,
    pub handler: String,
    /// The file that declares it.
    pub from: String,
}

/// `topology:` in .gittem/project.yaml: where a repository declares what it deploys, when
/// gittem can't read it from Dockerfiles, compose files, serverless.yml, templates or CDK code.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Settings {
    pub deployables: Vec<Deployable>,
}

/// One deployable by name, or a family of them, one per declaring file.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Deployable {
    /// Its name, as people say it (`billing-worker`).
    pub name: Option<String>,
    /// Files that each declare one deployable, as a glob (`infra/functions/*.yaml`); the part
    /// the `*` matches in the file name is the deployable's name.
    pub declared: Option<String>,
    /// The file that holds its code; `{name}` stands for the declared name.
    pub entry: String,
}

pub fn settings(root: &Path) -> Settings {
    #[derive(Deserialize, Default)]
    struct ProjectFile {
        #[serde(default)]
        topology: Option<Settings>,
    }
    let y = std::fs::read_to_string(root.join(".gittem/project.yaml")).unwrap_or_default();
    serde_yaml_ng::from_str::<ProjectFile>(&y).ok().and_then(|f| f.topology).unwrap_or_default()
}

fn re(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).expect("declared regex"))
}

fn parent(p: &str) -> &str {
    p.rsplit_once('/').map(|(d, _)| d).unwrap_or("")
}

/// Whether a file name declares functions: serverless.yml, a template, Terraform.
pub(super) fn is_declaration(name: &str) -> bool {
    matches!(name, "serverless.yml" | "serverless.yaml" | "template.yaml" | "template.yml" | "template.json")
        || name.ends_with(".template.yaml")
        || name.ends_with(".template.yml")
        || name.ends_with(".template.json")
        || name.ends_with(".tf")
}

/// Every declared function whose handler is an indexed file. `manifests` are the declaration
/// files the topology walk found (see `is_declaration`).
pub fn find(root: &Path, idx: &CodeIndex, manifests: &[String], settings: &Settings) -> Vec<Declared> {
    let files: Vec<&str> = idx.files.iter().map(|f| f.path.as_str()).collect();
    let r = Resolver::new(&files);
    let mut out = Vec::new();
    for m in manifests {
        let file = m.rsplit('/').next().unwrap_or(m);
        if !is_declaration(file) {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(root.join(m)) else { continue };
        if file.ends_with(".tf") {
            terraform(&r, m, &text, &mut out);
        } else if file.starts_with("serverless.") {
            serverless(&r, m, &text, &mut out);
        } else {
            template(&r, m, &text, &mut out);
        }
    }
    let cdk_files = uses_cdk(idx);
    for path in cdk_files.iter().filter_map(|v| v.as_array()).flatten().filter_map(|p| p.as_str()) {
        if let Some(text) = idx.file_content(path) {
            cdk(&r, path, &text, &mut out);
        }
    }
    configured(&r, root, &files, settings, &mut out);
    out
}

/// The files that name the CDK. Looked up once per index: it takes reading every file.
fn uses_cdk(idx: &CodeIndex) -> Option<std::sync::Arc<serde_json::Value>> {
    idx.derived("uses-cdk", || {
        let scripts = idx.files.iter().filter(|f| matches!(f.lang.name(), "typescript" | "javascript" | "python"));
        let names_it = |text: &str| ["aws-cdk-lib", "aws_cdk", "aws-cdk/"].iter().any(|m| text.contains(m));
        Some(scripts.filter(|f| names_it(&f.text())).map(|f| f.path.as_str()).collect())
    })
}

/// Finds the indexed file a handler string names.
struct Resolver<'a> {
    files: &'a [&'a str],
    by_path: HashMap<&'a str, ()>,
}

const EXTS: &[&str] = &[".py", ".ts", ".js", ".mjs", ".cjs", ".go", ".cs"];

impl<'a> Resolver<'a> {
    fn new(files: &'a [&'a str]) -> Resolver<'a> {
        Resolver { files, by_path: files.iter().map(|f| (*f, ())).collect() }
    }

    /// The file at `path` (relative to the repository, maybe without its extension or a folder
    /// with an index file), else the one file ending with it, the one nearest `near` when several do.
    fn file(&self, path: &str, near: &str) -> Option<String> {
        let path = path.trim_start_matches("./").trim_end_matches('/');
        if path.is_empty() {
            return None;
        }
        let mut forms: Vec<String> = vec![path.to_string()];
        let has_ext = EXTS.iter().any(|e| path.ends_with(e)) || path.ends_with(".tsx") || path.ends_with(".jsx");
        if !has_ext {
            forms.extend(EXTS.iter().map(|e| format!("{path}{e}")));
            forms.extend(
                ["index.ts", "index.js", "__init__.py", "main.py", "handler.py", "app.py", "main.go"]
                    .iter()
                    .map(|i| format!("{path}/{i}")),
            );
        }
        for f in &forms {
            if self.by_path.contains_key(f.as_str()) {
                return Some(f.clone());
            }
        }
        // Paths from build scripts are often relative to another folder (`../lambdas/x.ts`):
        // the files that end with what is left.
        let tail = path.trim_start_matches("../").trim_start_matches("./");
        for f in &forms {
            let f = f.trim_start_matches("../");
            let tail_form = if f.starts_with(tail) { f.to_string() } else { continue };
            let suffix = format!("/{tail_form}");
            let hits: Vec<&&str> = self.files.iter().filter(|p| p.ends_with(&suffix) || **p == tail_form).collect();
            if let Some(best) = hits.iter().max_by_key(|p| common_prefix(p, near)) {
                return Some(best.to_string());
            }
        }
        None
    }

    /// The file a `module.function` handler names, under `dir`.
    fn handler(&self, dir: &str, handler: &str, near: &str) -> Option<String> {
        let module = handler.rsplit_once('.').map(|(m, _)| m).unwrap_or(handler);
        // `app.handlers.invoices` (Python) is a path; `src/invoices` already is one.
        let module = if module.contains('/') { module.to_string() } else { module.replace('.', "/") };
        self.file(&normalize(dir, &module), near)
    }
}

fn common_prefix(a: &str, b: &str) -> usize {
    a.split('/').zip(b.split('/')).take_while(|(x, y)| x == y).count()
}

fn push(out: &mut Vec<Declared>, names: Vec<String>, handler: Option<String>, from: &str) {
    let mut names: Vec<String> = names.into_iter().filter(|n| !n.is_empty()).collect();
    names.dedup();
    if let Some(handler) = handler
        && !names.is_empty()
    {
        out.push(Declared { names, handler, from: from.to_string() });
    }
}

/// serverless.yml: `functions: { invoices: { handler: src/invoices.handler } }`.
fn serverless(r: &Resolver, path: &str, text: &str, out: &mut Vec<Declared>) {
    let Ok(doc) = serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text) else { return };
    let Some(fns) = doc.get("functions").and_then(|f| f.as_mapping()) else { return };
    let dir = parent(path);
    for (k, v) in fns {
        let Some(name) = k.as_str() else { continue };
        let Some(h) = v.get("handler").and_then(|h| h.as_str()) else { continue };
        let mut names = vec![name.to_string()];
        if let Some(n) = v.get("name").and_then(|n| n.as_str()) {
            names.push(n.to_string());
        }
        push(out, names, r.handler(dir, h, path), path);
    }
}

/// SAM and CloudFormation: `AWS::Serverless::Function` and `AWS::Lambda::Function` resources,
/// their `Handler` under their `CodeUri`.
fn template(r: &Resolver, path: &str, text: &str, out: &mut Vec<Declared>) {
    let doc = if path.ends_with(".json") {
        serde_json::from_str::<serde_json::Value>(text).ok().and_then(|v| serde_yaml_ng::to_value(v).ok())
    } else {
        serde_yaml_ng::from_str::<serde_yaml_ng::Value>(text).ok()
    };
    let Some(doc) = doc else { return };
    let Some(res) = doc.get("Resources").and_then(|r| r.as_mapping()) else { return };
    let dir = parent(path);
    let global_uri = doc
        .get("Globals")
        .and_then(|g| g.get("Function"))
        .and_then(|f| f.get("CodeUri"))
        .and_then(|c| c.as_str())
        .unwrap_or("");
    for (k, v) in res {
        let Some(id) = k.as_str() else { continue };
        let ty = v.get("Type").and_then(|t| t.as_str()).unwrap_or("");
        if !matches!(ty, "AWS::Serverless::Function" | "AWS::Lambda::Function") {
            continue;
        }
        let props = v.get("Properties");
        let get = |key: &str| props.and_then(|p| p.get(key)).and_then(|x| x.as_str());
        let Some(h) = get("Handler") else { continue };
        let uri = get("CodeUri").unwrap_or(global_uri);
        let mut names = vec![id.to_string()];
        if let Some(n) = get("FunctionName") {
            names.push(n.to_string());
        }
        push(out, names, r.handler(&normalize(dir, uri), h, path), path);
    }
}

/// Terraform: `resource "aws_lambda_function" "invoices" { function_name = …, handler = … }`.
fn terraform(r: &Resolver, path: &str, text: &str, out: &mut Vec<Declared>) {
    static RES: OnceLock<Regex> = OnceLock::new();
    static ATTR: OnceLock<Regex> = OnceLock::new();
    let res = re(&RES, r#"resource\s+"aws_lambda_function"\s+"([\w-]+)"\s*\{"#);
    let attr = re(&ATTR, r#"(?m)^\s*(function_name|handler|source_dir|filename|source_file)\s*=\s*"([^"$]+)""#);
    let dir = parent(path);
    for m in res.captures_iter(text) {
        let start = m.get(0).map_or(0, |x| x.end());
        let block = block_after(text, start - 1, '{', '}');
        let mut names = vec![m[1].to_string()];
        let (mut handler, mut src) = (None, String::new());
        for a in attr.captures_iter(block) {
            match &a[1] {
                "function_name" => names.push(a[2].to_string()),
                "handler" => handler = Some(a[2].to_string()),
                "source_dir" => src = a[2].to_string(),
                _ => {
                    if src.is_empty() {
                        src = parent(&a[2]).to_string();
                    }
                }
            }
        }
        let Some(h) = handler else { continue };
        let found = r.handler(&normalize(dir, &src), &h, path).or_else(|| r.handler("", &h, path));
        push(out, names, found, path);
    }
}

/// CDK: `new Function(this, 'Invoices', { handler, code: Code.fromAsset(dir) })`,
/// `new NodejsFunction(this, 'Invoices', { entry })`, `PythonFunction(self, "Invoices", entry=…, index=…)`.
fn cdk(r: &Resolver, path: &str, text: &str, out: &mut Vec<Declared>) {
    static CALL: OnceLock<Regex> = OnceLock::new();
    static PROP: OnceLock<Regex> = OnceLock::new();
    let call = re(
        &CALL,
        r#"\b(Function|NodejsFunction|PythonFunction|GoFunction|DockerImageFunction)\s*\(\s*(?:this|self|scope)\s*,\s*['"]([^'"]+)['"]"#,
    );
    let prop = re(
        &PROP,
        r#"\b(handler|entry|index|functionName|function_name|fromAsset|from_asset|fromDockerBuild|from_docker_build)\b\s*[:=(]\s*(?:[^'"\n,)]*[,(]\s*)?['"]([^'"]+)['"]"#,
    );
    let dir = parent(path);
    for m in call.captures_iter(text) {
        let open = m.get(0).map_or(0, |x| x.start()) + m[0].find('(').unwrap_or(0);
        let block = block_after(text, open, '(', ')');
        let mut names = vec![m[2].to_string()];
        let (mut handler, mut entry, mut index, mut asset) = (None, None, None, None);
        for p in prop.captures_iter(block) {
            let v = p[2].to_string();
            match &p[1] {
                "handler" => handler = Some(v),
                "entry" => entry = Some(v),
                "index" => index = Some(v),
                "functionName" | "function_name" => names.push(v),
                _ => asset = Some(v),
            }
        }
        let found = match (&m[1], entry, asset) {
            (_, Some(e), _) => {
                let e = match &index {
                    Some(i) => format!("{}/{i}", e.trim_end_matches('/')),
                    None => e,
                };
                r.file(&normalize(dir, &e), path).or_else(|| r.file(&e, path))
            }
            (_, None, Some(a)) => {
                let h = handler.unwrap_or_else(|| "index.handler".into());
                r.handler(&normalize(dir, &a), &h, path).or_else(|| r.handler(&a, &h, path))
            }
            _ => None,
        };
        push(out, names, found, path);
    }
}

/// The text between the bracket at `open` and its match (at most 4,000 bytes).
fn block_after(text: &str, open: usize, o: char, c: char) -> &str {
    let mut depth = 0;
    let rest = &text[open..];
    for (i, ch) in rest.char_indices() {
        if ch == o {
            depth += 1;
        } else if ch == c {
            depth -= 1;
            if depth == 0 {
                return &rest[..i];
            }
        }
        if i > 4000 {
            return &rest[..i];
        }
    }
    rest
}

/// `deployables:` from the project settings.
fn configured(r: &Resolver, root: &Path, files: &[&str], s: &Settings, out: &mut Vec<Declared>) {
    for d in &s.deployables {
        if let Some(name) = &d.name {
            push(out, vec![name.clone()], r.file(&d.entry.replace("{name}", name), ""), ".gittem/project.yaml");
            continue;
        }
        let Some(glob) = &d.declared else { continue };
        let Ok(g) = globset::Glob::new(glob) else { continue };
        let m = g.compile_matcher();
        let pat = glob.rsplit('/').next().unwrap_or(glob);
        let (pre, post) = pat.split_once('*').unwrap_or((pat, ""));
        let post = post.trim_start_matches('*');
        // Declaring files needn't be code: walk the folder the glob starts in.
        let base = glob.split(['*', '?', '[', '{']).next().unwrap_or("");
        let base = if base.ends_with('/') { base.trim_end_matches('/') } else { parent(base) };
        let mut found: Vec<String> = files.iter().filter(|f| m.is_match(f)).map(|f| f.to_string()).collect();
        if let Ok(rd) = walk(root, base) {
            found.extend(rd.into_iter().filter(|f| m.is_match(f)));
        }
        found.sort();
        found.dedup();
        for f in found {
            let file = f.rsplit('/').next().unwrap_or(&f);
            let Some(name) = file.strip_prefix(pre).and_then(|x| x.strip_suffix(post)) else { continue };
            if name.is_empty() {
                continue;
            }
            push(out, vec![name.to_string()], r.file(&d.entry.replace("{name}", name), &f), &f);
        }
    }
}

/// Files under `dir`, relative to the repository, respecting .gitignore.
fn walk(root: &Path, dir: &str) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    for e in ignore::WalkBuilder::new(root.join(dir)).build().flatten() {
        if e.file_type().is_some_and(|t| t.is_file()) {
            out.push(e.path().strip_prefix(root).unwrap_or(e.path()).to_string_lossy().replace('\\', "/"));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use crate::index::CodeIndex;

    #[test]
    fn reads_functions_from_serverless_templates_cdk_terraform_and_settings() {
        let t = std::env::temp_dir().join(format!("gm-declared-{}", uuid::Uuid::new_v4()));
        let w = |p: &str, s: &str| {
            let p = t.join(p);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, s).unwrap();
        };
        // Handlers the code patterns don't recognise, so only the declarations find them.
        w("mail/serverless.yml", "service: mail\nfunctions:\n  sendDigest:\n    handler: src/digest.run\n");
        w("mail/src/digest.py", "def run(evt, ctx):\n    return evt\n");
        w(
            "sam/template.yaml",
            "AWSTemplateFormatVersion: '2010-09-09'\nTransform: AWS::Serverless-2016-10-31\nResources:\n  ResizeFunction:\n    Type: AWS::Serverless::Function\n    Properties:\n      CodeUri: resize/\n      Handler: app.resize\n      FunctionName: !Sub '${AWS::StackName}-resize'\n",
        );
        w("sam/resize/app.py", "def resize(evt, ctx):\n    return evt\n");
        w(
            "infra/lib/stack.ts",
            "import { NodejsFunction } from 'aws-cdk-lib/aws-lambda-nodejs';\nexport class Jobs extends Stack {\n  constructor() {\n    new NodejsFunction(this, 'Cleanup', {\n      entry: path.join(__dirname, '../../workers/cleanup.ts'),\n      functionName: 'nightly-cleanup',\n    });\n  }\n}\n",
        );
        w("workers/cleanup.ts", "export async function main(evt: unknown) { return evt; }\n");
        w(
            "infra/stack.py",
            "from aws_cdk import aws_lambda as _lambda\n\nclass S:\n    def __init__(self):\n        _lambda.Function(self, \"Thumbnails\", handler=\"thumbs.make\", code=_lambda.Code.from_asset(\"media\"))\n",
        );
        w("media/thumbs.py", "def make(evt, ctx):\n    return evt\n");
        w(
            "tf/main.tf",
            "resource \"aws_lambda_function\" \"audit\" {\n  function_name = \"audit-log\"\n  handler       = \"audit.record\"\n  source_dir    = \"../audit\"\n}\n",
        );
        w("audit/audit.py", "def record(evt, ctx):\n    return evt\n");
        w("ops/functions/rollup_config.py", "SCHEDULE = 'rate(1 hour)'\n");
        w("ops/rollup.py", "def go(evt, ctx):\n    return evt\n");
        w(
            ".gittem/project.yaml",
            "topology:\n  deployables:\n    - declared: ops/functions/*_config.py\n      entry: ops/{name}.py\n    - name: billing-worker\n      entry: billing/worker.py\n",
        );
        w("billing/worker.py", "def loop():\n    pass\n");
        let idx = CodeIndex::build(&t).unwrap();
        let units = crate::topology::build(&t, &idx).units;
        let find = |name: &str| units.iter().find(|u| u.name == name || u.aliases.iter().any(|a| a == name));
        let root = |name: &str| find(name).map(|u| u.root.as_str());
        assert_eq!(root("sendDigest"), Some("mail/src/digest.py"), "{units:#?}");
        assert_eq!(root("ResizeFunction"), Some("sam/resize/app.py"));
        assert_eq!(root("Cleanup"), Some("workers/cleanup.ts"));
        assert_eq!(root("nightly-cleanup"), Some("workers/cleanup.ts"));
        assert_eq!(root("Thumbnails"), Some("media/thumbs.py"));
        assert_eq!(root("audit-log"), Some("audit/audit.py"));
        assert_eq!(root("rollup"), Some("ops/rollup.py"));
        assert_eq!(root("billing-worker"), Some("billing/worker.py"));
        assert!(
            units.iter().filter(|u| u.root.ends_with(".py") || u.root.ends_with(".ts")).all(|u| u.kind == "lambda")
        );
        let _ = std::fs::remove_dir_all(&t);
    }
}

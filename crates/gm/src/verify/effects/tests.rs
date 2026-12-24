//! Side effects found in a step's script, and in what it runs from the repository.

use super::*;

#[test]
fn side_effects_in_commands() {
    let p = Patterns::new(&[]);
    let what = |s: &str| p.find(s, Path::new("/nonexistent"), "").0.map(|e| e.what);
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
    assert!(own.find("internal-sync --all", Path::new("/x"), "").0.unwrap().what.contains("side_effects"));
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
    let e = p.find("scripts/ci/retention.sh apply", &d, "").0.unwrap();
    assert_eq!(e.what, "calls a cloud CLI");
    assert_eq!(e.via.as_deref(), Some("scripts/ci/retention.sh"));
    assert!(p.find("bash scripts/ci/lint.sh", &d, "").0.is_none());
    assert!(p.find("make -j4 check", &d, "").0.is_none());
    let e = p.find("if [[ x == y ]]; then\n  timeout 900 make diff || echo slow\nfi", &d, "").0.unwrap();
    assert!(e.via.as_deref().unwrap().starts_with("make cdk-dev"));
    let e = p.find("make diff", &d, "").0.unwrap();
    assert_eq!(e.what, "calls a cloud CLI");
    assert!(e.via.unwrap().starts_with("make cdk-dev"));
    assert_eq!(p.find("pnpm ship", &d, "").0.map(|e| e.what).as_deref(), Some("deploys"));
    assert!(p.find("pnpm test", &d, "").0.is_none());
    let e = p.find("git diff --name-only | uv run python -m scripts.ci.notify --pr 1", &d, "").0.unwrap();
    assert_eq!((e.what.as_str(), e.via.as_deref()), ("calls a cloud API (boto3)", Some("scripts/ci/notify.py")));
    assert!(p.find("python3 scripts/ci/scope.py a b", &d, "").0.is_none());
    let _ = std::fs::remove_dir_all(&d);
}

/// Files of an invented repository, removed when the test ends.
struct Files(std::path::PathBuf);

impl Files {
    fn new(files: &[(&str, &str)]) -> Self {
        let d = std::env::temp_dir().join(format!("gm-effects-{}", uuid::Uuid::new_v4().simple()));
        for (p, text) in files {
            std::fs::create_dir_all(d.join(p).parent().unwrap()).unwrap();
            std::fs::write(d.join(p), text).unwrap();
        }
        Files(d)
    }

    /// `Ok(where it was found)` for a side effect, `Err(what wasn't checked)` without one.
    fn look(&self, script: &str) -> Result<String, Vec<String>> {
        let (e, unread) = Patterns::new(&[]).find(script, &self.0, "");
        match e {
            Some(e) => Ok(e.via.unwrap_or_default()),
            None => Err(unread.tasks.into_iter().chain(unread.runners).collect()),
        }
    }

    fn found(&self, script: &str, at: &str) {
        assert_eq!(self.look(script), Ok(at.to_string()), "{script}");
    }

    fn clean(&self, script: &str) {
        assert_eq!(self.look(script), Err(vec![]), "{script}");
    }

    fn unread(&self, script: &str, why: &str) {
        let got = self.look(script).expect_err(script);
        assert!(got.iter().any(|w| w.contains(why)), "{script}: {got:?}");
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn recipes_of_a_justfile() {
    let f = Files::new(&[
        (
            "justfile",
            r#"# A bookshop
import 'ci/extra.just'
mod docs
set shell := ["bash", "-c"]
tool := "wrangler"
alias s := ship

default: lint

lint *files='.':
    ruff check {{files}}

[doc('Put it live')]
[confirm]
@ship env='prod': (build env) && tell
    {{tool}} deploy --env {{env}}

build target:
    echo building {{target}}
release: lint ship
run cmd:
    {{cmd}} --help
_push where: \
  lint
    git push {{where}}
all: (_push "origin")
[working-directory: 'web']
site:
    ./publish.sh
py:
    #!/usr/bin/env python3
    import boto3
    boto3.client("s3").upload_file("a", "b", "c")
tell:
    echo done
"#,
        ),
        ("ci/extra.just", "smoke:\n    pytest smoke\nsecrets:\n    vault read shop/key\n"),
        ("docs/mod.just", "build:\n    mkdocs build\nup: build\n    aws s3 sync site s3://books\n"),
        ("web/publish.sh", "npm publish\n"),
        ("web/index.html", ""),
    ]);
    f.found("just ship", "just ship (justfile)");
    f.found("just s", "just ship (justfile)");
    f.found("just --set tool wrangler ship staging", "just ship (justfile)");
    f.found("sudo just -f justfile build web ship", "just ship (justfile)");
    f.found("just release", "just ship (justfile)");
    f.found("just all", "just _push (justfile)");
    f.found("just py", "just py (justfile)");
    f.found("just site", "web/publish.sh");
    f.found("just secrets", "just secrets (ci/extra.just)");
    f.found("just docs up", "just docs::up (docs/mod.just)");
    f.found("just docs::up", "just docs::up (docs/mod.just)");
    f.found("cd web && just run 'aws s3 ls'", "just run (justfile)");
    f.found("uv run just ship", "just ship (justfile)");
    for ok in [
        "just",
        "just lint src",
        "just build web",
        "just smoke",
        "just docs build",
        "just --list",
        "just --fmt --check",
    ] {
        f.clean(ok);
    }
    f.unread("just missing", "no `missing` in the files `just` reads");
    f.unread("just $WHAT", "no `$WHAT`");
    Files::new(&[("README.md", "")]).unread("just ship", "no justfile here");
}

#[test]
fn tasks_of_mise() {
    let f = Files::new(&[
        (
            "mise.toml",
            r#"
[tools]
ruff = "latest"
[vars]
bucket = "s3://books"
[tasks]
lint = "ruff check ."
quick = ["ruff check .", "wrangler deploy"]
[tasks.ship]
alias = "s"
run = "wrangler deploy"
[tasks.sync]
run = "rclone copy site {{vars.bucket}}"
[tasks.release]
depends = ["lint", "ship --fast"]
[tasks.chain]
run = [{ task = "lint" }, { tasks = ["db:seed"] }]
[tasks.after]
run = "true"
depends_post = ["ship"]
[tasks.all]
depends = ["db:*"]
[tasks.script]
file = "scripts/up.py"
[tasks.far]
file = "https://example.com/x.sh"
[tasks.web]
dir = "{{config_root}}/web"
run = "./up.sh"
"#,
        ),
        ("mise-tasks/db/seed.sh", "#!/bin/sh\n#MISE depends=[\"lint\"]\npsql -f seed.sql\naws s3 cp a s3://books\n"),
        ("mise-tasks/check", "#!/usr/bin/env bash\n# [MISE] depends=[\"lint\"]\nruff format --check\n"),
        ("mise-tasks/notify", "#!/usr/bin/env python3\n#MISE description=\"x\"\nrequests.post(url)\n"),
        ("mise-tasks/up", "#!/bin/sh\n#MISE depends=[\"ship\"]\ntrue\n"),
        ("scripts/up.py", "import boto3\nboto3.client(\"s3\")\n"),
        ("web/up.sh", "netlify deploy\n"),
        ("web/mise.toml", "[tasks]\nlint = \"vercel deploy\"\n"),
        (".config/mise/conf.d/more.toml", "[tasks.extra]\nrun = \"npm publish\"\n"),
    ]);
    f.found("mise run ship", "mise run ship (mise.toml)");
    f.found("mise r s", "mise run ship (mise.toml)");
    f.found("mise ship", "mise run ship (mise.toml)");
    f.found("mise tasks run -j 2 ship", "mise run ship (mise.toml)");
    f.found("mise run lint ::: ship", "mise run ship (mise.toml)");
    f.found("mise run quick", "mise run quick (mise.toml)");
    f.found("mise run release", "mise run ship (mise.toml)");
    f.found("mise run chain", "mise run db:seed.sh (mise-tasks/db/seed.sh)");
    f.found("mise run all", "mise run db:seed.sh (mise-tasks/db/seed.sh)");
    f.found("mise run after", "mise run ship (mise.toml)");
    f.found("mise run up", "mise run ship (mise.toml)");
    f.found("mise run script", "mise run script (scripts/up.py)");
    f.found("mise run notify", "mise run notify (mise-tasks/notify)");
    f.found("mise run web", "web/up.sh");
    f.found("mise run extra", "mise run extra (.config/mise/conf.d/more.toml)");
    f.found("mise -C web run lint", "mise run lint (web/mise.toml)");
    f.found("mise exec -- mise run ship", "mise run ship (mise.toml)");
    f.found("mise x node@22 -- aws s3 ls", "");
    for ok in ["mise run lint", "mise run check", "mise run sync", "mise install", "mise exec -- ruff check ."] {
        f.clean(ok);
    }
    f.unread("mise run nothing", "no `nothing`");
    f.unread("mise run far", "isn't in the repository");
}

#[test]
fn tasks_of_a_taskfile() {
    let f = Files::new(&[
        (
            "Taskfile.yml",
            r#"
version: '3'
includes:
  docs: ./docs
  far: https://example.com/Taskfile.yml
  web: { taskfile: web/tasks.yml, dir: web, aliases: [w] }
vars:
  TOOL: wrangler
  NOW: { sh: date }
tasks:
  default: { deps: [lint] }
  lint: ruff check .
  ship:
    desc: Put it live
    aliases: [s]
    cmds:
      - task: lint
      - cmd: '{{.TOOL}} deploy {{.CLI_ARGS}}'
        silent: true
  release: { deps: [lint, { task: ship }] }
  later: { cmds: [true, { defer: { task: ship } }] }
  each:
    cmds:
      - for: [lint, ship]
        task: '{{.ITEM}}'
  run: { cmds: ['{{.CMD}}'] }
  call: { cmds: [{ task: run, vars: { CMD: aws s3 ls } }] }
  'up-*': { cmds: [npm publish] }
  dynamic: { cmds: [{ task: 'x-{{.WHO}}' }] }
"#,
        ),
        (
            "docs/Taskfile.yaml",
            "version: '3'\ntasks:\n  build: mkdocs build\n  up: [{task: build}, aws s3 sync a b]\n  root: [{task: ':ship'}]\n",
        ),
        ("web/tasks.yml", "tasks:\n  up: ./up.sh\n  lint: eslint .\n"),
        ("web/up.sh", "netlify deploy\n"),
    ]);
    f.found("task ship", "task ship (Taskfile.yml)");
    f.found("task lint s", "task ship (Taskfile.yml)");
    f.found("task release", "task ship (Taskfile.yml)");
    f.found("task later", "task ship (Taskfile.yml)");
    f.found("task each", "task ship (Taskfile.yml)");
    f.found("task call", "task run (Taskfile.yml)");
    f.found("task run CMD='aws s3 ls'", "task run (Taskfile.yml)");
    f.found("task up-now", "task up-* (Taskfile.yml)");
    f.found("task docs:up", "task docs:up (docs/Taskfile.yaml)");
    f.found("task docs:root", "task ship (Taskfile.yml)");
    f.found("task web:up", "web/up.sh");
    f.found("task w:up", "web/up.sh");
    f.found("cd web && task ship -- --dry", "task ship (Taskfile.yml)");
    f.found("task -t docs up", "task up (docs/Taskfile.yaml)");
    for ok in ["task", "task lint", "task docs:build", "task web:lint", "task --list", "task run CMD='ruff check'"] {
        f.clean(ok);
    }
    f.unread("task missing", "no `missing`");
    f.unread("task far:build", "comes from https://example.com/Taskfile.yml");
    f.unread("task dynamic", "no `x-{{.WHO}}`");
}

#[test]
fn what_cannot_be_read_is_named() {
    let f = Files::new(&[("Makefile", "include more.mk\nall: main.o\n\tcc main.o\n")]);
    f.unread("rake ship", "gittem doesn't read what `rake ship` runs");
    f.unread("cargo xtask dist", "`cargo xtask dist`");
    f.unread("make ship", "`make ship`: no rule for it in Makefile");
    f.clean("make test-flags= all");
    f.clean("make");
    f.clean("cargo build");
    // Two recipes that call each other through the shell end somewhere, and it's said where.
    let f = Files::new(&[("justfile", "a:\n    just b\nb:\n    just a\n")]);
    f.unread("just a", "too many levels down");
}

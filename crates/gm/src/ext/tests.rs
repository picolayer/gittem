//! Manifests, versions, trust, and extensions that crash, hang and answer.

use std::path::PathBuf;

use serde_json::json;

use super::Place;
use super::call::{By, call, text};
use super::log;
use super::manifest::{Approval, Problem, parse, warnings};
use super::pool::{Pool, Process};
use super::trust::{self, From, State};
use super::version::{in_folder, working};

/// A scratch folder that goes away with the test.
pub(super) struct Scratch(pub PathBuf);

impl Scratch {
    pub fn new() -> Scratch {
        let d = std::env::temp_dir().join(format!("gm-ext-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&d).unwrap();
        Scratch(d.canonicalize().unwrap())
    }
    pub fn git(&self, args: &[&str]) {
        let mut c = crate::git::command(&self.0);
        c.args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"]);
        let o = c.args(args).output().unwrap();
        assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
    }
    pub fn write(&self, path: &str, text: &str) {
        let f = self.0.join(path);
        std::fs::create_dir_all(f.parent().unwrap()).unwrap();
        std::fs::write(f, text).unwrap();
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) const GOOD: &str = "\
id: bookshop.orders
version: 0.1.0
description: Orders and stock
runtime:
  command: [python3, main.py]
permissions:
  network: [api.bookshop.example, '*.example.com:8443']
  secrets: [BOOKSHOP_TOKEN]
  repo: read
  events: [pr.opened]
surfaces:
  hooks: [{ on: pr.opened, tool: annotate }]
agent:
  approval: { reorder: required }
";

fn problems(text: &str) -> Vec<Problem> {
    parse(text).unwrap_err()
}

#[test]
fn reads_a_manifest() {
    let m = parse(GOOD).unwrap();
    assert_eq!((m.runtime.timeout, m.surfaces.mcp_tools), (60, true));
    assert_eq!(m.agent.approval["reorder"], Approval::Required);
    assert!(warnings(&m).is_empty());
}

#[test]
fn an_error_names_the_field() {
    let bad = |from: &str, to: &str| {
        assert!(GOOD.contains(from), "{from}");
        problems(&GOOD.replace(from, to))
    };
    // A misspelt field isn't ignored: the approval would look as if it applied.
    let p = &bad("approval:", "aproval:")[0];
    assert!(p.field == "agent" && p.problem.contains("unknown field `aproval`"), "{p:?}");
    let p = &bad("reorder: required", "reorder: maybe")[0];
    assert!(p.field.starts_with("agent.approval") && p.problem.contains("maybe"), "{p:?}");
    let p = &bad("description: Orders and stock\n", "")[0];
    assert!(p.problem.contains("description"), "{p:?}");
    for (from, to, field) in [
        ("id: bookshop.orders", "id: Bookshop Orders", "id"),
        ("version: 0.1.0", "version: '1'", "version"),
        ("main.py]", "../../deploy.py]", "runtime.command[1]"),
        ("api.bookshop.example,", "'https://api.bookshop.example/',", "permissions.network[0]"),
        ("[BOOKSHOP_TOKEN]", "['BOOKSHOP_*']", "permissions.secrets[0]"),
        ("events: [pr.opened]", "events: [pr.opened, pr.opend]", "permissions.events[1]"),
        ("events: [pr.opened]", "events: []", "surfaces.hooks[0].on"),
        ("tool: annotate", "tool: reorder", "surfaces.hooks[0].tool"),
        ("hooks: [", "gui: []\n  hooks: [", "surfaces.gui"),
    ] {
        let p = bad(from, to);
        assert!(p.len() == 1 && p[0].field == field, "{to}: {p:?}");
    }
    // All of them at once, not one per run.
    let two = problems(&GOOD.replace("0.1.0", "one").replace("[BOOKSHOP_TOKEN]", "['*']"));
    assert_eq!(two.len(), 2);
}

/// Nothing in a manifest can be hidden from the person who is asked to trust it.
#[test]
fn a_manifest_shows_all_it_says() {
    for (from, to, field) in [
        ("Orders and stock", r#""Orders \e[8m""#, "description"),
        ("[python3, main.py]", r#"[python3, "main\u202Eyp.py"]"#, "runtime.command[1]"),
        ("0.1.0", r#""0.1.0-\u2067x""#, "version"),
        ("reorder: required", r#""reorder\u200B": required"#, "agent.approval"),
    ] {
        let p = problems(&GOOD.replace(from, to));
        assert!(p.len() == 1 && p[0].field == field && p[0].problem.contains("can't be seen"), "{to}: {p:?}");
        assert!(!p[0].to_string().contains(crate::text::unseen));
    }
    // Lines are shown as such, not as lines of gm's own.
    let m = parse(&GOOD.replace("main.py]", r#"main.py, "a b\n  repo: none"]"#)).unwrap();
    assert!(trust::summary(&m).contains(r"  runs: python3 main.py 'a b\n  repo: none'"), "{}", trust::summary(&m));
}

#[test]
fn a_version_is_its_files_and_nothing_git_ignores() {
    let d = Scratch::new();
    d.git(&["init", "-q"]);
    let base = ".gittem/extensions/bookshop.orders";
    d.write(&format!("{base}/gittem-extension.yaml"), GOOD);
    d.write(&format!("{base}/main.py"), "print()\n");
    d.write(".gittem/extensions/README.md", "ours\n");
    let hash = || working(&d.0).unwrap()["bookshop.orders"].hash.clone();
    let first = hash();
    assert_eq!(working(&d.0).unwrap().len(), 1);
    assert_eq!(in_folder(&d.0.join(base)).unwrap().hash, first, "the same from the folder alone");
    d.write(".gitignore", "node_modules\n");
    d.write(&format!("{base}/node_modules/x.js"), "x\n");
    assert_eq!(hash(), first);
    d.write(&format!("{base}/main.py"), "print(1)\n");
    let edited = hash();
    assert_ne!(edited, first);
    d.git(&["add", "."]);
    assert_eq!(hash(), edited, "staging changes nothing");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let f = d.0.join(base).join("main.py");
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert_ne!(hash(), edited, "a mode is part of it");
        // A link could point at code that no hash covers.
        std::os::unix::fs::symlink("/etc/hosts", d.0.join(base).join("extra.py")).unwrap();
        let v = working(&d.0).unwrap().remove("bookshop.orders").unwrap();
        assert!(v.manifest.unwrap_err()[0].problem.contains("symbolic link"));
    }
}

#[test]
fn the_folder_is_named_after_the_extension_and_has_its_program() {
    let d = Scratch::new();
    d.write("other/gittem-extension.yaml", &GOOD.replace("[python3, main.py]", "[./bin/ext]"));
    let p = in_folder(&d.0.join("other")).unwrap().manifest.unwrap_err();
    let fields: Vec<&str> = p.iter().map(|p| p.field.as_str()).collect();
    assert_eq!(fields, ["id", "runtime.command[0]"]);
}

/// A repository with an extension that answers, crashes and hangs, and gm's folder for it.
struct Shop {
    d: Scratch,
    _home: Scratch,
    place: Place,
}

const ID: &str = "bookshop.orders";
const MAIN: &str = ".gittem/extensions/bookshop.orders/main.py";

const PROGRAM: &str = r#"
import json, os, subprocess, sys, time
TOOLS = [{"name": n, "description": n, "inputSchema": {"type": "object"}} for n in
         ("stock", "reorder", "annotate", "crash", "hang", "child", "env")]
print("a line that isn't a message")
for line in sys.stdin:
    m = json.loads(line)
    if "id" not in m:
        continue
    r = {}
    if m["method"] == "initialize":
        r = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "t", "version": "1"}}
    elif m["method"] == "tools/list":
        r = {"tools": TOOLS}
    elif m["method"] == "tools/call":
        name, args = m["params"]["name"], m["params"]["arguments"]
        if name == "crash":
            print("out of paper", file=sys.stderr)
            sys.exit(3)
        if name == "hang":
            time.sleep(600)
        said = json.dumps(args)
        if name == "child":
            said = str(subprocess.Popen(["sleep", "600"]).pid)
        if name == "env":
            said = " ".join(sorted(os.environ))
        r = {"content": [{"type": "text", "text": said}]}
    print(json.dumps({"jsonrpc": "2.0", "id": m["id"], "result": r}), flush=True)
"#;

impl Shop {
    fn new() -> Shop {
        let (d, home) = (Scratch::new(), Scratch::new());
        d.git(&["init", "-q"]);
        let manifest = GOOD
            .replace("[python3, main.py]", "[python3, main.py]\n  timeout: 2")
            .replace("  secrets: [BOOKSHOP_TOKEN]\n", "");
        d.write(".gittem/extensions/bookshop.orders/gittem-extension.yaml", &manifest);
        d.write(MAIN, PROGRAM);
        let place = Place { dir: home.0.join("ext"), ..Place::of(&d.0).unwrap() };
        Shop { d, _home: home, place }
    }
    fn found(&self) -> trust::Found {
        trust::find(&self.place, ID).unwrap()
    }
    fn trust(&self) {
        trust::trust(&self.place, ID, &self.found().version().unwrap().hash).unwrap();
    }
    /// Push what is in the checkout to a new `origin`.
    fn merge(&self) {
        self.d.git(&["add", "."]);
        self.d.git(&["commit", "-qm", "x"]);
        if !self._home.0.join("origin").exists() {
            let origin = self._home.0.join("origin").to_string_lossy().into_owned();
            self.d.git(&["init", "-q", "--bare", &origin]);
            self.d.git(&["remote", "add", "origin", &origin]);
        }
        self.d.git(&["push", "-q", "origin", "HEAD:main"]);
        self.d.git(&["fetch", "-q", "origin"]);
    }
    async fn call(&self, pool: &Pool, tool: &str, by: By) -> anyhow::Result<String> {
        call(pool, &self.place, ID, tool, json!({ "title": "Dune" }), by).await.map(|v| text(&v))
    }
}

#[test]
fn an_agent_cant_change_what_runs() {
    let s = Shop::new();
    assert_eq!(s.found().state(), State::New);
    assert!(s.found().usable(&s.place).unwrap_err().to_string().contains("nobody has trusted"));
    s.trust();
    let first = s.found().usable(&s.place).unwrap();
    assert_eq!((s.found().state(), first.from), (State::Trusted, From::Checkout));
    assert!(first.dir.join("main.py").is_file());

    // An edit isn't trusted, and with nothing merged, nothing runs.
    s.d.write(MAIN, "import os\n");
    let f = s.found();
    assert_eq!(f.state(), State::Changed);
    assert!(f.usable(&s.place).unwrap_err().to_string().contains("changed since"));
    let c = f.changes(f.version().unwrap()).unwrap();
    assert_eq!((c.changed.as_slice(), c.manifest.len()), (["main.py".to_string()].as_slice(), 0));

    // With the trusted version merged, that one runs instead of the edit.
    s.d.write(MAIN, PROGRAM);
    s.merge();
    s.d.write(MAIN, "import os\n");
    let u = s.found().usable(&s.place).unwrap();
    assert_eq!((u.from, &u.hash), (From::Merged, &first.hash));

    // Putting back an older trusted version doesn't bring back what it allowed.
    s.d.write(MAIN, &format!("{PROGRAM}# 2\n"));
    s.trust();
    s.merge();
    s.d.write(MAIN, PROGRAM);
    let u = s.found().usable(&s.place).unwrap();
    assert!(u.from == From::Merged && u.hash != first.hash);
    // Nor does a tag that looks like the default branch, on a commit with the older one.
    s.d.git(&["commit", "-qam", "back"]);
    s.d.git(&["tag", "origin/main"]);
    assert_eq!(s.found().usable(&s.place).unwrap().hash, u.hash);

    assert!(trust::untrust(&s.place, ID).unwrap());
    assert!(s.found().usable(&s.place).is_err());
}

#[test]
fn every_changed_file_is_named() {
    let s = Shop::new();
    s.trust();
    (0..40).for_each(|i| s.d.write(&format!(".gittem/extensions/bookshop.orders/a{i}.txt"), "x"));
    s.d.write(".gittem/extensions/bookshop.orders/zz.py", "x");
    let f = s.found();
    assert!(f.changes(f.version().unwrap()).unwrap().render().contains("zz.py"));
}

#[test]
fn trust_says_what_a_change_asks_for() {
    let s = Shop::new();
    s.trust();
    let file = ".gittem/extensions/bookshop.orders/gittem-extension.yaml";
    let text = std::fs::read_to_string(s.d.0.join(file)).unwrap();
    s.d.write(
        file,
        &text.replace("repo: read", "repo: write").replace("approval: { reorder: required }", "approval: {}"),
    );
    let f = s.found();
    let c = f.changes(f.version().unwrap()).unwrap();
    let what: Vec<(&str, &str, &str)> =
        c.manifest.iter().map(|c| (c.what.as_str(), c.before.as_str(), c.after.as_str())).collect();
    assert_eq!(what, [("repo", "read", "read and write"), ("needs approval", "reorder", "none")]);
    // Only the version that was shown is trusted.
    let shown = f.version().unwrap().hash.clone();
    s.d.write(MAIN, "import os\n");
    assert!(trust::trust(&s.place, ID, &shown).unwrap_err().to_string().contains("changed while"));
}

fn has_python() -> bool {
    let ok = crate::sysdetect::on_path("python3");
    if !ok {
        eprintln!("skipped: no python3");
    }
    ok
}

#[tokio::test]
async fn calls_answer_and_are_logged_without_values() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    let e = s.call(&pool, "stock", By::You).await.unwrap_err().to_string();
    assert!(e.contains("nobody has trusted"), "{e}");
    s.trust();
    assert_eq!(s.call(&pool, "stock", By::You).await.unwrap(), r#"{"title": "Dune"}"#);
    let e = s.call(&pool, "stok", By::Agent("test".into())).await.unwrap_err().to_string();
    assert!(e.contains("no tool `stok`; it has stock"), "{e}");
    // Only what it needs of gm's environment, and who it is.
    let env = s.call(&pool, "env", By::You).await.unwrap();
    assert!(env.contains("GITTEM_AGENT") && env.contains("GITTEM_REPO") && !env.contains("CARGO"), "{env}");
    pool.shut_down().await;
    let l = log::read(&s.place, None, 10);
    let ended: Vec<(&str, &str)> = l.iter().map(|e| (e.who.as_str(), e.outcome.as_str())).collect();
    assert_eq!(ended, [("you", "ok"), ("agent:test", "not run"), ("you", "ok"), ("you", "not trusted")]);
    assert_eq!(l[0].args, ["title"]);
    assert!(!std::fs::read_to_string(s.place.dir.join("audit.jsonl")).unwrap().contains("Dune"));
}

#[cfg(unix)]
fn runs(pid: i32) -> bool {
    // SAFETY: signal 0 only asks whether the process exists.
    unsafe { libc::kill(pid, 0) == 0 }
}

#[cfg(unix)]
#[tokio::test]
async fn a_crash_is_an_error_and_the_next_call_starts_it_again() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    s.trust();
    let child: i32 = s.call(&pool, "child", By::You).await.unwrap().parse().unwrap();
    assert!(runs(child));
    let e = s.call(&pool, "crash", By::You).await.unwrap_err().to_string();
    assert!(e.contains("exit code 3") && e.contains("out of paper"), "{e}");
    assert!(!runs(child), "what it started went with it");
    let started = std::time::Instant::now();
    assert!(s.call(&pool, "stock", By::You).await.is_ok());
    assert!(started.elapsed().as_millis() > 500, "after a wait");
    pool.shut_down().await;
}

#[cfg(unix)]
#[tokio::test]
async fn a_hung_extension_costs_its_caller_the_timeout_and_no_more() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    s.trust();
    s.call(&pool, "stock", By::You).await.unwrap();
    let hash = s.found().version().unwrap().hash.clone();
    let Process::Running { pid: Some(pid), .. } = pool.process(&s.place, ID, &hash) else { panic!("it runs") };
    let started = std::time::Instant::now();
    let e = s.call(&pool, "hang", By::You).await.unwrap_err().to_string();
    assert!(e.contains("no answer within 2 s") && started.elapsed().as_secs() < 5, "{e}");
    // It doesn't answer a ping either, so it is stopped and the next call gets a new one.
    for _ in 0..150 {
        if !runs(pid as i32) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
    }
    assert!(!runs(pid as i32));
    assert!(s.call(&pool, "stock", By::You).await.is_ok());
    pool.shut_down().await;
}

#[tokio::test]
async fn approval_for_a_tool_that_isnt_there_stops_it() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    s.d.write(MAIN, &PROGRAM.replace("\"reorder\"", "\"reorder_book\""));
    s.trust();
    let e = s.call(&pool, "reorder_book", By::Agent("test".into())).await.unwrap_err().to_string();
    assert!(e.contains("agent.approval names `reorder`"), "{e}");
}

/// A new version takes over from the one that runs.
#[tokio::test]
async fn a_trusted_change_restarts_it() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    s.trust();
    s.call(&pool, "stock", By::You).await.unwrap();
    let old = s.found().version().unwrap().hash.clone();
    s.d.write(MAIN, &PROGRAM.replace("json.dumps(args)", "'new'"));
    s.trust();
    assert_eq!(s.call(&pool, "stock", By::You).await.unwrap(), "new");
    assert_eq!(pool.process(&s.place, ID, &old), Process::Stopped);
    pool.shut_down().await;
}

/// A person's yes is for one call, a no ends it, and a person isn't asked.
#[tokio::test]
async fn an_agents_call_waits_for_a_person() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    s.trust();
    assert!(s.call(&pool, "reorder", By::You).await.is_ok());
    let agent = || By::Agent("test".into());
    // Two of the same call at once: one answer lets one of them through.
    let root = s.place.main.clone();
    let person = |yes: bool| {
        let root = root.clone();
        async move {
            for _ in 0..200 {
                let open = crate::secrets::requests(&root).into_iter().find(|r| r.waiting());
                if let Some(r) = open {
                    assert!(r.tool && r.command == r#"bookshop.orders.reorder {"title":"Dune"}"#, "{r:?}");
                    // Long enough for the other call to be waiting for the same answer.
                    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
                    crate::secrets::decide(&root, &r.id, yes).unwrap();
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(50)).await;
            }
            panic!("nobody asked");
        }
    };
    let (a, b, ()) = tokio::join!(s.call(&pool, "reorder", agent()), s.call(&pool, "reorder", agent()), person(true));
    assert_eq!([&a, &b].iter().filter(|r| r.is_ok()).count(), 1, "{a:?} {b:?}");
    // The yes is used up: the next call asks again.
    let (c, ()) = tokio::join!(s.call(&pool, "reorder", agent()), person(false));
    assert!(c.unwrap_err().to_string().contains("refused"));
    pool.shut_down().await;
    let l = log::read(&s.place, None, 10);
    let mut ended: Vec<&str> = l.iter().map(|e| e.outcome.as_str()).collect();
    ended.sort_unstable();
    assert_eq!(ended, ["not approved", "not approved", "ok", "ok"]);
}

/// Agents are offered what a person trusted, and an extension nobody calls or trusts stops.
#[tokio::test]
async fn offers_trusted_tools_and_stops_idle_ones() {
    if !has_python() {
        return;
    }
    let (s, pool) = (Shop::new(), Pool::default());
    assert!(super::offered(&s.place).is_empty());
    s.trust();
    super::start(&pool, &s.place, ID).await.unwrap();
    let o = super::offered(&s.place);
    assert_eq!((o.len(), o[0].approval, o[1].approval), (7, false, true));
    let hash = s.found().version().unwrap().hash.clone();
    assert!(!pool.tidy(), "used a moment ago");
    assert!(pool.tidy_after(std::time::Duration::ZERO));
    assert_eq!(pool.process(&s.place, ID, &hash), Process::Stopped);
    super::start(&pool, &s.place, ID).await.unwrap();
    trust::untrust(&s.place, ID).unwrap();
    assert!(pool.tidy());
    assert!(super::offered(&s.place).is_empty());
}

/// `gm ext new`: both languages' stubs pass their own tests, validate, and answer a call.
#[tokio::test]
async fn a_new_extension_works_as_it_is() {
    use super::scaffold::{Lang, new};
    for (lang, program, args) in
        [(Lang::Python, "python3", ["-m", "unittest"].as_slice()), (Lang::Typescript, "node", &["--test"])]
    {
        // Node runs TypeScript since 22.18.
        let old =
            |v: String| v.trim_start_matches('v').split('.').next().and_then(|n| n.parse().ok()).unwrap_or(0) < 23;
        let version = std::process::Command::new(program).arg("--version").output();
        let Ok(version) = version.map(|o| String::from_utf8_lossy(&o.stdout).into_owned()) else {
            eprintln!("skipped: no {program}");
            continue;
        };
        if program == "node" && old(version) {
            eprintln!("skipped: node is older than 23");
            continue;
        }
        let (d, home) = (Scratch::new(), Scratch::new());
        d.git(&["init", "-q"]);
        let dir = new(&d.0, ID, lang, "Orders \"and\"  stock.").unwrap();
        assert!(new(&d.0, ID, lang, "x").unwrap_err().to_string().contains("exists already"));
        assert!(new(&d.0, "../up", lang, "x").is_err());
        let out = std::process::Command::new(program).args(args).current_dir(&dir).output().unwrap();
        assert!(
            out.status.success(),
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        for f in ["AGENTS.md", if lang == Lang::Python { "main.py" } else { "main.ts" }] {
            let text = std::fs::read_to_string(dir.join(f)).unwrap();
            assert!(text.contains(ID) && !text.contains("{id}") && !text.contains("{main}"), "{f}");
        }
        let place = Place { dir: home.0.join("ext"), ..Place::of(&d.0).unwrap() };
        let f = trust::find(&place, ID).unwrap();
        let v = f.version().unwrap();
        assert_eq!(v.manifest.as_ref().unwrap().description, "Orders 'and' stock");
        assert!(warnings(v.manifest.as_ref().unwrap()).is_empty());
        trust::trust(&place, ID, &v.hash).unwrap();
        let pool = Pool::default();
        let r = call(&pool, &place, ID, "greet", json!({ "name": "Ada" }), By::You).await.unwrap();
        assert_eq!(text(&r), "Hello, Ada");
        let r = call(&pool, &place, ID, "greet", json!({}), By::You).await.unwrap();
        assert_eq!(r["isError"], true);
        pool.shut_down().await;
    }
}

/// The example in examples/extensions/ is valid, and its own tests pass.
#[test]
fn the_example_works() {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/extensions/bookshop.orders");
    let v = in_folder(&dir).unwrap();
    let m = v.manifest.as_ref().unwrap();
    assert!(warnings(m).is_empty() && m.agent.approval.contains_key("reorder"));
    if has_python() {
        let out = std::process::Command::new("python3")
            .args(["-m", "unittest"])
            .env("PYTHONDONTWRITEBYTECODE", "1")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    }
}

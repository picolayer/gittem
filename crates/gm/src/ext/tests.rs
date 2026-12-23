use std::path::PathBuf;

use super::manifest::{Approval, Problem, parse, warnings};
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

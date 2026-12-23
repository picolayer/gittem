//! Tests for the checks engine: every rule kind, YAML errors, change mode.

use super::*;
use std::path::PathBuf;
use std::process::Command;

pub(super) struct Repo(pub(super) PathBuf);
impl Repo {
    pub(super) fn new(name: &str) -> Repo {
        let p = std::env::temp_dir().join(format!("gm-checks-{name}-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(&p).unwrap();
        Repo(p.canonicalize().unwrap())
    }
    pub(super) fn write(&self, rel: &str, s: &str) -> &Self {
        let p = self.0.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, s).unwrap();
        self
    }
    fn git(&self, args: &[&str]) {
        let ok = Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(&self.0)
            .args(["-c", "user.email=t@t", "-c", "user.name=t", "-c", "commit.gpgsign=false"])
            .args(args)
            .output()
            .unwrap();
        assert!(ok.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&ok.stderr));
    }
    pub(super) fn run(&self, mode: Mode, base: Option<&str>) -> CheckReport {
        run(&self.0, mode, base).unwrap()
    }
}
impl Drop for Repo {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

pub(super) fn one(r: &CheckReport, id: &str) -> CheckResult {
    r.checks.iter().find(|c| c.def.id == id).unwrap_or_else(|| panic!("no check {id}: {:?}", r.parse_errors)).clone()
}

#[test]
fn forbid_pattern_with_except_and_allow() {
    let r = Repo::new("fp");
    r.write(".gittem/checks.yaml", "version: 1\nchecks:\n  - id: no-console\n    kind: forbid_pattern\n    pattern: 'console\\.log'\n    paths: 'src/**/*.{ts,tsx}'\n    except: ['**/*.test.ts']\n")
        .write("src/a.ts", "const x = 1\nconsole.log(x)\n")
        .write("src/a.test.ts", "console.log(1)\n")
        .write("src/b.tsx", "// gittem-allow: no-console\nconsole.log(2)\n")
        .write("other/c.ts", "console.log(3)\n");
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "no-console");
    assert_eq!(c.status, "fail");
    assert_eq!(c.violation_count, 1);
    assert_eq!((c.violations[0].path.as_str(), c.violations[0].line), ("src/a.ts", Some(2)));
    assert_eq!(c.violations[0].excerpt.as_deref(), Some("console.log(x)"));
    assert_eq!(rep.ok, Some(false));
}

#[test]
fn require_pattern_header() {
    let r = Repo::new("rp");
    r.write(".gittem/checks.yaml", "checks:\n  - id: header\n    kind: require_pattern\n    pattern: '^// SPDX-License-Identifier'\n    within_lines: 2\n    paths: '*.rs'\n    severity: warn\n")
        .write("a.rs", "// SPDX-License-Identifier: MIT\nfn a() {}\n")
        .write("x/b.rs", "fn b() {}\n// SPDX-License-Identifier: MIT\n// late\n")
        .write("x/c.rs", "\n\n\n// SPDX-License-Identifier: MIT\n");
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "header");
    assert_eq!(c.violation_count, 1, "{:?}", c.violations);
    assert_eq!(c.violations[0].path, "x/c.rs");
    assert_eq!(rep.ok, Some(true), "warn severity does not fail");
    assert_eq!(rep.summary.warnings, 1);
}

#[test]
fn forbid_import_boundaries() {
    let r = Repo::new("fi");
    r.write(
        ".gittem/checks.yaml",
        r#"checks:
  - id: ui-no-pages
    kind: forbid_import
    paths: 'web/src/components/**'
    modules: ['web/src/pages', 'lodash']
    aliases: { '@/': 'web/src/' }
  - id: core-no-hub
    kind: forbid_import
    paths: 'crates/core/**'
    modules: ['crate::hub', 'web/**']
"#,
    )
    .write("web/src/components/a.tsx", "import { X } from \"@/pages/x\"\nimport y from '../lib/y'\nimport {\n  z,\n} from '../pages/z'\nconst l = require('lodash/fp')\nimport ok from 'lodash-es'\n")
    .write("crates/core/src/lib.rs", "use crate::hubs::X;\nuse crate::hub::{a, b};\n// use crate::hub::c;\nconst S: &str = include_str!(\"../../../web/dist/index.html\");\n")
    .write("crates/core/src/x.py", "from ..hub import a\n");
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "ui-no-pages");
    let got: Vec<_> = c.violations.iter().map(|v| (v.line.unwrap(), v.message.clone())).collect();
    assert_eq!(got.len(), 3, "{got:?}");
    assert_eq!(got[0].0, 1);
    assert_eq!(got[1].0, 5);
    assert_eq!(got[2].0, 6);
    let c = one(&rep, "core-no-hub");
    let lines: Vec<_> = c.violations.iter().map(|v| v.line.unwrap()).collect();
    assert_eq!(lines, vec![2, 4]);
}

#[test]
fn import_extraction_per_language() {
    let py = imports("pkg/mod/a.py", "import os, sys.path\nfrom . import b\nfrom ..core.db import x\n");
    assert_eq!(py.iter().map(|i| i.spec.as_str()).collect::<Vec<_>>(), vec!["os", "sys.path", ".", "..core.db"]);
    assert_eq!(py[3].resolved.as_deref(), Some("pkg/core/db"));
    let go = imports("a/main.go", "package main\nimport \"fmt\"\nimport (\n  \"os\"\n  h \"example.com/x/hub\"\n)\n");
    assert_eq!(go.iter().map(|i| i.spec.as_str()).collect::<Vec<_>>(), vec!["fmt", "os", "example.com/x/hub"]);
    let rs = imports("src/a.rs", "pub(crate) use super::x;\nuse ::std::fmt;\nextern crate serde;\n");
    assert_eq!(rs.iter().map(|i| i.spec.as_str()).collect::<Vec<_>>(), vec!["super::x", "std::fmt", "serde"]);
    assert_eq!(join_norm("a/b", "../../../c"), "../c");
}

#[test]
fn forbid_import_sees_grouped_and_imported_names() {
    let r = Repo::new("grouped");
    r.write(
        ".gittem/checks.yaml",
        "checks:\n  - id: no-hub\n    kind: forbid_import\n    paths: 'core/**'\n    modules: ['crate::hub']\n  - id: no-db\n    kind: forbid_import\n    paths: 'api/app/views.py'\n    modules: ['app.db', 'api/app/db']\n",
    )
    .write("core/src/a.rs", "use crate::{\n    // the hub\n    hub::state,\n    util,\n};\n")
    .write("core/src/b.rs", "use crate::{hub::{state, api}, util};\nuse crate::hubs;\n")
    .write("core/src/c.rs", "use crate::{util, hub as h};\n#[cfg(test)] use crate::hub::*;\n")
    .write("core/src/d.rs", "use crate::{\n    util::{self, hub},\n    // gittem-allow: no-hub\n    hub,\n};\nuse std::fmt;\n")
    .write("api/app/db.py", "session = 1\n")
    .write(
        "api/app/views.py",
        "from . import db\nfrom .db import (\n    session,\n    other,\n)\nfrom app import (\n    util,\n    db as database,\n)\nimport os as o, app.db\nfrom app import dbx\nfrom . import *\n",
    );
    let rep = r.run(Mode::Tree, None);
    let at = |id: &str| {
        one(&rep, id).violations.iter().map(|v| format!("{}:{}", v.path, v.line.unwrap())).collect::<Vec<_>>()
    };
    assert_eq!(at("no-hub"), ["core/src/a.rs:3", "core/src/b.rs:1", "core/src/c.rs:1", "core/src/c.rs:2"]);
    let views: Vec<String> = [1, 2, 8, 10].iter().map(|l| format!("api/app/views.py:{l}")).collect();
    assert_eq!(at("no-db"), views);
    assert!(one(&rep, "no-hub").violations[0].message.contains("imports `crate::hub::state`"));
}

#[test]
fn require_file_and_forbid_file() {
    let r = Repo::new("rf");
    r.write(".gittem/checks.yaml", "checks:\n  - id: readme\n    kind: require_file\n    dirs: 'packages/*'\n    file: [README.md, README]\n  - id: no-npm-lock\n    kind: forbid_file\n    paths: [package-lock.json, '.env']\n  - id: has-license\n    kind: require_file\n    dirs: '.'\n    file: 'LICENSE*'\n")
        .write("packages/a/README.md", "a")
        .write("packages/b/index.ts", "b")
        .write("packages/c/README", "c")
        .write("web/package-lock.json", "{}")
        .write("LICENSE-MIT", "mit");
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "readme");
    assert_eq!(c.violations.iter().map(|v| v.path.as_str()).collect::<Vec<_>>(), vec!["packages/b/"]);
    let c = one(&rep, "no-npm-lock");
    assert_eq!(c.violations.iter().map(|v| v.path.as_str()).collect::<Vec<_>>(), vec!["web/package-lock.json"]);
    let c = one(&rep, "has-license");
    assert_eq!((c.files_checked, c.violation_count), (1, 0));
}

#[test]
fn max_lines() {
    let r = Repo::new("ml");
    r.write(".gittem/checks.yaml", "checks:\n  - id: short\n    kind: max_lines\n    max: 3\n    paths: '**/*.rs'\n")
        .write("a.rs", "1\n2\n3\n")
        .write("b/c.rs", "1\n2\n3\n4\n5\n");
    let c = one(&r.run(Mode::Tree, None), "short");
    assert_eq!(c.violation_count, 1);
    assert_eq!(c.violations[0].message, "5 lines (max 3)");
    assert_eq!(c.violations[0].line, Some(4));
}

#[test]
fn yaml_errors_have_lines() {
    let cfg = parse(
        "checks:\n  - id: a\n    kind: forbid_pattern\n    pattern: '('\n  - id: b\n    kind: nope\n  - id: c\n    kind: max_lines\n    colour: red\n    max: 3\n  - id: a\n    kind: max_lines\n    max: 1\n  - id: d\n    kind: max_lines\n",
    );
    let got: Vec<_> = cfg.errors.iter().map(|e| (e.line, e.check.clone().unwrap_or_default())).collect();
    assert_eq!(
        got,
        vec![
            (Some(4), "a".into()),
            (Some(6), "b".into()),
            (Some(9), "c".into()),
            (Some(11), "a".into()),
            (Some(14), "d".into())
        ],
        "{:#?}",
        cfg.errors
    );
    assert!(cfg.errors[0].message.contains("bad pattern"));
    assert!(cfg.errors[2].message.contains("colour"));
    assert!(cfg.checks.is_empty());

    let bad = parse("checks:\n  - id: a\n   kind: x\n");
    assert_eq!(bad.errors.len(), 1);
    assert_eq!(bad.errors[0].line, Some(3));
    assert!(parse("").errors.is_empty());
    assert!(!parse("version: 2\nchecks: []\n").errors.is_empty());
}

#[test]
fn change_mode_and_immutable() {
    let r = Repo::new("diff");
    r.write(
        ".gittem/checks.yaml",
        "checks:\n  - id: no-todo\n    kind: forbid_pattern\n    pattern: TODO\n  - id: migrations\n    kind: immutable\n    paths: 'migrations/**'\n  - id: lint\n    kind: command\n    run: cargo clippy\n",
    )
    .write("old.txt", "TODO old\n")
    .write("migrations/001.sql", "create table a;\n")
    .write("migrations/002.sql", "create table b;\n");
    r.git(&["init", "-q", "-b", "main"]);

    // No commits: everything is part of the change; immutable has no base.
    let rep = r.run(Mode::Change, None);
    assert_eq!(rep.mode, Mode::Change);
    assert_eq!(one(&rep, "no-todo").violation_count, 1);
    assert_eq!(one(&rep, "migrations").status, "skipped");
    assert_eq!(one(&rep, "lint").status, "planned");

    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    r.git(&["checkout", "-q", "-b", "feature"]);
    r.write("new.txt", "TODO new\n")
        .write("migrations/001.sql", "create table a2;\n")
        .write("migrations/003.sql", "x\n");
    r.git(&["add", "new.txt"]);
    r.git(&["commit", "-q", "-m", "feature"]);
    r.write("untracked.txt", "TODO untracked\n");
    std::fs::remove_file(r.0.join("migrations/002.sql")).unwrap();

    let rep = r.run(Mode::Change, None);
    assert_eq!(rep.base.base.as_deref(), Some("main"));
    let ch = rep.changed_files.clone().unwrap();
    assert!(
        ch.contains(&"new.txt".to_string())
            && ch.contains(&"untracked.txt".to_string())
            && !ch.contains(&"old.txt".to_string()),
        "{ch:?}"
    );
    let todo = one(&rep, "no-todo");
    assert_eq!(todo.violations.iter().map(|v| v.path.as_str()).collect::<Vec<_>>(), vec!["new.txt", "untracked.txt"]);
    let m = one(&rep, "migrations");
    let got: Vec<_> = m.violations.iter().map(|v| (v.path.as_str(), v.line)).collect();
    assert_eq!(got, vec![("migrations/001.sql", Some(1)), ("migrations/002.sql", None)]);
    assert_eq!(rep.ok, Some(false));

    // Whole tree finds the old TODO too.
    let rep = r.run(Mode::Tree, None);
    assert_eq!(one(&rep, "no-todo").violation_count, 3);

    // Unknown base: falls back to the whole tree and says so.
    let rep = r.run(Mode::Change, Some("does-not-exist"));
    assert_eq!(rep.mode, Mode::Tree);
    assert!(rep.base.note.as_deref().unwrap_or("").contains("not found"));
}

#[test]
fn not_git_change_mode_falls_back() {
    let r = Repo::new("nogit");
    r.write(".gittem/checks.yaml", "checks:\n  - id: x\n    kind: forbid_file\n    paths: '*.bak'\n")
        .write("a.bak", "");
    let rep = r.run(Mode::Change, None);
    assert_eq!(rep.mode, Mode::Tree);
    assert_eq!(one(&rep, "x").violation_count, 1);
}

#[test]
fn missing_config_is_no_pass() {
    let r = Repo::new("none");
    let rep = r.run(Mode::Tree, None);
    assert!(!rep.config_found && rep.ok.is_none() && rep.checks.is_empty());
    assert!(!rep.base.git);
    crate::git::run(&r.0, &["init", "-q"]).unwrap();
    assert!(r.run(Mode::Change, None).base.git);
}

#[test]
fn commit_messages_of_a_change() {
    let r = Repo::new("cm");
    r.write(".gittem/checks.yaml", "version: 1\nbase: main\nchecks:\n  - id: conventional-commits\n    kind: commit_message\n    types: [feat, fix, docs]\n");
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-qm", "Initial import"]);
    r.git(&["checkout", "-qb", "work"]);
    for m in ["feat(cli): add x", "Merge branch 'main' into work", "chore: tidy", "fixed things"] {
        r.git(&["commit", "-q", "--allow-empty", "-m", m]);
    }
    let c = one(&r.run(Mode::Change, None), "conventional-commits");
    assert_eq!((c.status.as_str(), c.files_checked, c.violation_count), ("fail", 3, 2), "{c:?}");
    assert!(
        c.violations[0].message.contains("`chore` isn't one of the types")
            && c.violations[1].excerpt.as_deref() == Some("fixed things"),
        "{:?}",
        c.violations
    );
    // The whole tree has no commits to check; the commit before the base isn't checked either.
    assert_eq!(one(&r.run(Mode::Tree, None), "conventional-commits").status, "skipped");
    // The message being committed (the commit-msg hook).
    let cfg = load(&r.0);
    assert!(check_message(&cfg, "docs: say how\n\n# Please enter the commit message\n").is_empty());
    let p = check_message(&cfg, "Update docs\n");
    assert_eq!((p.len(), p[0].0.as_str(), p[0].1.as_str()), (1, "conventional-commits", "error"));
    assert!(
        parse("version: 1\nchecks:\n  - id: x\n    kind: commit_message\n    convention: gitmoji\n").errors[0]
            .message
            .contains("not known")
    );
}

const NO_PRINT: &str =
    "checks:\n  - id: no-print\n    kind: forbid_pattern\n    pattern: 'print\\('\n    paths: 'src/**'\n";

/// A rule with old violations can be an `error` at once: only new ones fail, and counts go down.
#[test]
fn known_violations_only_shrink() {
    let r = Repo::new("known");
    r.write(".gittem/checks.yaml", NO_PRINT)
        .write("src/a.py", "print(1)\nprint(2)\n")
        .write("src/b.py", "print(1)\n")
        .write("src/c.py", "x = 1\n");
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    assert_eq!(one(&r.run(Mode::Tree, None), "no-print").violation_count, 3);
    let said = known::record(&r.0, "no-print", false).unwrap();
    assert!(said.starts_with("3 known violations of `no-print` in 2 files"), "{said}");
    let c = one(&r.run(Mode::Tree, None), "no-print");
    assert_eq!((c.status.as_str(), c.known), ("pass", Some(3)));
    // An unrelated edit of an old file passes, in the change too.
    r.write("src/a.py", "print(1)\nprint(2)\ny = 2\n");
    assert_eq!(one(&r.run(Mode::Change, None), "no-print").status, "pass");
    // One more fails, with every one in that file: a count can't tell which is new.
    r.write("src/a.py", "print(1)\nprint(2)\nprint(3)\n");
    let c = one(&r.run(Mode::Change, None), "no-print");
    assert_eq!((c.status.as_str(), c.violation_count), ("fail", 3));
    assert!(c.violations[0].message.ends_with("(3 in this file, 2 known)"), "{}", c.violations[0].message);
    // --shrink never raises.
    known::record(&r.0, "no-print", true).unwrap();
    assert_eq!(one(&r.run(Mode::Change, None), "no-print").status, "fail");
    // One fewer fails until the count is lowered, and so does a file that is gone.
    r.write("src/a.py", "print(1)\n");
    std::fs::remove_file(r.0.join("src/b.py")).unwrap();
    let c = one(&r.run(Mode::Change, None), "no-print");
    let said: Vec<&str> = c.violations.iter().map(|v| v.message.as_str()).collect();
    assert_eq!(said.len(), 2, "{said:?}");
    assert!(said[0].starts_with("1 left here, and 2 are recorded: run `gm check --record no-print --shrink`"));
    assert!(said[1].starts_with("this file is gone"));
    known::record(&r.0, "no-print", true).unwrap();
    let c = one(&r.run(Mode::Tree, None), "no-print");
    assert_eq!((c.status.as_str(), c.known), ("pass", Some(1)));
    // The last one gone, the file goes too.
    r.write("src/a.py", "x = 1\n");
    known::record(&r.0, "no-print", true).unwrap();
    assert!(!r.0.join(known::path("no-print")).exists());
    r.write(&known::path("no-print"), "one src/a.py\n").write(&known::path("gone"), "1 src/a.py\n");
    let rep = r.run(Mode::Tree, None);
    assert_eq!(one(&rep, "no-print").violations[0].line, Some(1), "a line that can't be read");
    assert_eq!(rep.notes.len(), 1, "{:?}", rep.notes);
}

#[test]
fn rules_that_check_nothing_say_so() {
    let r = Repo::new("idle");
    r.write(
        ".gittem/checks.yaml",
        "checks:\n  - id: typo\n    kind: forbid_pattern\n    pattern: 'x'\n    paths: 'srcs/**'\n  - id: half\n    kind: max_lines\n    max: 9\n    paths: ['src/**', 'lib/**']\n    except: ['src/gen/**']\n  - id: no-print\n    kind: forbid_pattern\n    pattern: 'print\\('\n    paths: 'src/**'\n  - id: no-lock\n    kind: forbid_file\n    paths: yarn.lock\n",
    )
    .write("src/a.py", "print(1)  # gittem-allow: no-print, for the demo and all\n\n# gittem-allow: no-print\nx = 1\n");
    let rep = r.run(Mode::Tree, None);
    assert_eq!(one(&rep, "typo").idle, ["no file matches its `paths`: it checks nothing"]);
    assert_eq!(one(&rep, "half").idle.len(), 2);
    let c = one(&rep, "no-print");
    assert_eq!((c.status.as_str(), c.idle.len()), ("pass", 1), "{:?}", c.idle);
    assert!(c.idle[0].starts_with("src/a.py:3: `gittem-allow: no-print` isn't needed"));
    assert!(one(&rep, "no-lock").idle.is_empty(), "matching nothing is what it is for");
    assert!(render(&rep).contains("it checks nothing"));
}

#[test]
fn a_rule_is_run_on_its_own_examples() {
    let r = Repo::new("examples");
    let with = |examples: &str| {
        format!("{NO_PRINT}    code_only: true\n    paths: 'src/**/*.py'\n{examples}").replacen(
            "    paths: 'src/**'\n",
            "",
            1,
        )
    };
    r.write("src/a.py", "x = 1\n");
    r.write(".gittem/checks.yaml", &with("    valid: ['log(x)', '# print(x)']\n    invalid: 'print(x)'\n"));
    let rep = r.run(Mode::Change, None);
    assert_eq!((one(&rep, "no-print").status.as_str(), rep.parse_errors.len()), ("pass", 0));
    r.write(".gittem/checks.yaml", &with("    severity: warn\n    valid: ['print(x)']\n    invalid: ['log(x)']\n"));
    let rep = r.run(Mode::Change, None);
    let c = one(&rep, "no-print");
    assert_eq!((c.violation_count, rep.summary.warnings, rep.ok), (2, 1, Some(true)), "its own severity");
    assert_eq!(c.violations[0].message, "the rule misses its own `invalid` example");
    r.write(".gittem/checks.yaml", "checks:\n  - id: c\n    kind: command\n    run: make\n    valid: x\n");
    assert!(r.run(Mode::Change, None).parse_errors[0].message.contains("no examples to run"));
}

#[test]
fn a_rule_that_cant_run_fails_once_at_its_severity() {
    let r = Repo::new("cantrun");
    r.write(
        ".gittem/checks.yaml",
        "base: origin/gone\nchecks:\n  - id: frozen\n    kind: immutable\n    paths: 'db/**'\n",
    )
    .write("db/1.sql", "");
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    let rep = r.run(Mode::Tree, None);
    let c = one(&rep, "frozen");
    assert_eq!((c.status.as_str(), rep.ok), ("fail", Some(false)));
    assert_eq!(c.note.as_deref(), Some("couldn't run: base `origin/gone` not found"));
}

#[test]
fn drafts_say_what_breaks_them_today() {
    let r = Repo::new("drafts");
    r.write("CLAUDE.md", "- No `console.log` in `src/`\n- Use pnpm, not npm\n").write("src/a.ts", "console.log(1)\n");
    let mut drafts = crate::rules::scan(&r.0).unwrap().suggested_checks;
    assert!(drafts.iter().all(|d| d.today.is_none()));
    suggest::measure(&r.0, &mut drafts);
    let found: Vec<(usize, &str)> =
        drafts.iter().map(|d| d.today.as_ref().unwrap()).map(|t| (t.violations, t.advice.as_str())).collect();
    assert!(found.iter().any(|(n, a)| *n == 1 && a.starts_with("Few enough")), "{found:?}");
    assert!(found.iter().any(|(n, a)| *n == 0 && a.contains("is safe")), "{found:?}");
}

const TOGETHER: &str = "checks:
  - id: rollback
    kind: change_together
    when: { added: 'migrations/*.sql' }
    require: 'migrations/rollback/{name}'
  - id: client
    kind: change_together
    when: { any: schema.graphql }
    require: 'clients/**'
  - id: billing
    kind: change_together
    when: { any: 'src/pricing/**' }
    require_section: Billing impact
    severity: warn
  - id: command-page
    kind: change_together
    when: { added: 'commands/*.py', deleted: 'commands/*.py' }
    require: 'docs/reference/{stem}.md'
";

/// What a change comes with: the rule fires on what happened to a file, and only then.
#[test]
fn a_change_brings_along_what_its_rules_ask() {
    let r = Repo::new("together");
    r.write(".gittem/checks.yaml", TOGETHER)
        .write("migrations/001.sql", "create table a (id int);\n-- one\n-- two\n")
        .write("schema.graphql", "type Query { a: Int }\n")
        .write("src/pricing/plan.py", "price = 1\n")
        .write("commands/old.py", "def run(): pass\n")
        .write("docs/reference/old.md", "# old\n")
        .write("drafts/002.sql", "create table b (id int);\n-- three\n-- four\n");
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    r.git(&["checkout", "-q", "-b", "work"]);
    let states = |body: Option<&str>| {
        let rep = run_with(&r.0, Mode::Change, None, body).unwrap();
        rep.checks.iter().map(|c| c.status.clone()).collect::<Vec<_>>()
    };
    let quiet = vec!["pass"; 4];
    r.write("README.md", "hello\n");
    assert_eq!(states(None), quiet, "nothing triggers");
    // Edited or renamed in place, a migration isn't new; moved in from elsewhere, it is.
    r.write("migrations/001.sql", "create table a (id int);\n-- one\n-- two\n-- three\n");
    r.git(&["mv", "migrations/001.sql", "migrations/001_a.sql"]);
    assert_eq!(states(None), quiet);
    r.git(&["mv", "drafts/002.sql", "migrations/002.sql"]);
    let rep = r.run(Mode::Change, None);
    let v = &one(&rep, "rollback").violations;
    assert_eq!(v.len(), 1, "{v:?}");
    assert_eq!(
        (v[0].path.as_str(), v[0].message.as_str()),
        ("migrations/002.sql", "changed without a change to `migrations/rollback/002.sql`")
    );
    // An exception needs a reason.
    r.write("migrations/002.sql", "-- gittem-allow: rollback\ncreate table b (id int);\n-- three\n-- four\n");
    assert!(one(&r.run(Mode::Change, None), "rollback").violations[0].message.contains("gives no reason"));
    r.write(
        "migrations/002.sql",
        "-- gittem-allow: rollback it only adds a table\ncreate table b (id int);\n-- three\n",
    );
    assert_eq!(states(None), quiet);
    r.write("migrations/003.sql", "drop table a;\n");
    assert_eq!(states(None)[0], "fail");
    r.write("migrations/rollback/003.sql", "create table a (id int);\n");
    assert_eq!(states(None), quiet);
    // A pattern: any one file it matches.
    r.write("schema.graphql", "type Query { a: Int b: Int }\n");
    assert_eq!(states(None)[1], "fail");
    r.write("clients/ts/index.ts", "export {}\n");
    assert_eq!(states(None), quiet);
    // A section is open until there is a pull request to read.
    r.write("src/pricing/plan.py", "price = 2\n");
    assert_eq!(states(None)[2], "open");
    assert_eq!(states(Some("## Billing impact\n\n<!-- say it here -->\n\n## Tests\nran them\n"))[2], "fail");
    assert_eq!(states(Some("Intro\n\n### billing impact:\nPlans cost twice as much.\n")), quiet);
    // Deleting a command takes its page along; a new one brings one.
    std::fs::remove_file(r.0.join("commands/old.py")).unwrap();
    assert_eq!(states(None)[3], "fail");
    std::fs::remove_file(r.0.join("docs/reference/old.md")).unwrap();
    assert_eq!(states(None)[3], "pass");
    r.write("commands/new.py", "def go(): return 1\n");
    assert_eq!(one(&r.run(Mode::Change, None), "command-page").violations[0].path, "commands/new.py");
    assert_eq!(one(&r.run(Mode::Tree, None), "rollback").status, "skipped");
}

/// A file moved by hand, not yet known to git, is a rename too.
#[test]
fn an_uncommitted_move_is_a_rename() {
    let r = Repo::new("moved");
    r.write(".gittem/checks.yaml", TOGETHER).write("migrations/001.sql", "create table a (id int);\n");
    r.git(&["init", "-q", "-b", "main"]);
    r.git(&["add", "-A"]);
    r.git(&["commit", "-q", "-m", "init"]);
    std::fs::rename(r.0.join("migrations/001.sql"), r.0.join("migrations/001_users.sql")).unwrap();
    assert_eq!(one(&r.run(Mode::Change, None), "rollback").status, "pass");
}

#[test]
fn change_together_mistakes_have_messages() {
    let bad = |rest: &str| {
        let c = parse(&format!("checks:\n  - id: x\n    kind: change_together\n{rest}"));
        c.errors.first().map(|e| e.message.clone()).unwrap_or_default()
    };
    assert!(bad("    require: a\n").contains("needs `when`"));
    assert!(bad("    when: { renamed: a }\n    require: b\n").contains("isn't added, modified, deleted or any"));
    assert!(bad("    when: { any: a }\n").contains("needs `require` or `require_section`"));
    assert_eq!(bad("    when: { any: 'src/{a,b}/**' }\n    require: ['{dir}/{stem}.test.ts', docs/]\n"), "");
}

#[test]
fn prose_about_what_goes_together_is_drafted() {
    let d = |t: &str, paths| together::draft(t, "", paths, Some("AGENTS.md:4"));
    for (text, paths, when, need) in [
        ("When you change `schema.graphql`, regenerate `clients/`", None, "any: 'schema.graphql'", "'clients/**'"),
        (
            "If you add a file under `migrations/`, also add `migrations/rollback/`",
            None,
            "added: 'migrations/**'",
            "rollback",
        ),
        (
            "Update `docs/api.md` too",
            Some("src/api/**/*.{ts,tsx}, src/routes/**"),
            "['src/api/**/*.{ts,tsx}', 'src/routes/**']",
            "docs/api.md",
        ),
    ] {
        let y = d(text, paths).unwrap_or_else(|| panic!("no draft for {text}")).yaml;
        assert!(y.contains(when) && y.contains(need), "{y}");
        let cfg = parse(&format!("checks:\n{}", y.lines().map(|l| format!("  {l}\n")).collect::<String>()));
        assert!(cfg.errors.is_empty(), "{y}\n{:?}", cfg.errors);
    }
    assert!(d("Update `docs/api.md` too", None).is_none(), "nothing says when");
    assert!(d("When you change `useState`, update the tests", None).is_none());
}

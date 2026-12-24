//! Tests that span the changelog: a change's diff, check, entries and release in a scratch
//! repository; versions, and entries read back from their text.

use super::entries::{parse_entry, render_entry};
use super::release::{current_version, next_version, release};
use super::*;
use std::path::Path;
use std::process::Command;

fn g(dir: &Path, args: &[&str]) {
    let o = Command::new(crate::sysdetect::git())
        .arg("-C")
        .arg(dir)
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "init.defaultBranch=main",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap();
    assert!(o.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&o.stderr));
}

/// A project that has released before it had a changelog goes on from there.
#[test]
fn the_next_version_follows_the_tag_or_the_manifest() {
    let t = std::env::temp_dir().join(format!("gm-version-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(t.join(".gittem/changes")).unwrap();
    g(&t, &["init", "-q"]);
    std::fs::write(t.join(".gittem/changes/x.md"), "---\ntype: changed\nbreaking: true\n---\nIt takes a rate.\n")
        .unwrap();
    let next = || release(&t, None, true).unwrap().version;
    assert_eq!(next(), "0.1.0");
    std::fs::write(t.join("package.json"), "{\"version\": \"2.3.4\"}\n").unwrap();
    assert_eq!(next(), "3.0.0");
    g(&t, &["add", "."]);
    g(&t, &["commit", "-qm", "base"]);
    g(&t, &["tag", "v1.0.0"]);
    assert_eq!(next(), "2.0.0");
    std::fs::write(t.join(".gittem/project.yaml"), "release:\n  tag: app@{version}\n").unwrap();
    g(&t, &["tag", "app@4.1.0"]);
    assert_eq!(next(), "5.0.0");
    std::fs::write(t.join("CHANGELOG.md"), "# Changelog\n\n## [6.0.0] - 2026-01-01\n").unwrap();
    assert_eq!(next(), "7.0.0");
    std::fs::remove_dir_all(&t).unwrap();
}

#[test]
fn diff_entries_check_and_release() {
    let t = std::env::temp_dir().join(format!("gm-changelog-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&t);
    std::fs::create_dir_all(t.join("src")).unwrap();
    g(&t, &["init", "-q"]);
    std::fs::write(t.join("src/lib.rs"), "pub fn keep(a: u32) {}\npub fn gone() {}\nfn private() {}\n").unwrap();
    std::fs::write(t.join("src/api.py"), "router = APIRouter()\n\n@router.get(\"/items\")\ndef items():\n    pass\n")
        .unwrap();
    std::fs::write(t.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    std::fs::write(t.join("pyproject.toml"), "[project]\nname = \"x\"\n").unwrap();
    std::fs::write(t.join("src/main.rs"), "pub fn run() {}\n").unwrap();
    std::fs::create_dir_all(t.join("web")).unwrap();
    std::fs::write(t.join("web/package.json"), "{\"private\": true}\n").unwrap();
    std::fs::write(t.join("web/app.ts"), "export function old() {}\n").unwrap();
    g(&t, &["add", "."]);
    g(&t, &["commit", "-qm", "base"]);
    g(&t, &["checkout", "-qb", "feat/new-thing"]);
    // A body-only change, a changed signature, a removal, an addition, a new route, a migration.
    std::fs::write(
        t.join("src/lib.rs"),
        "pub fn keep(a: u32, b: bool) {}\nfn private() { let _ = 1; }\npub fn fresh() {}\n",
    )
    .unwrap();
    std::fs::write(t.join("src/api.py"), "router = APIRouter()\n\n@router.get(\"/items\")\ndef items():\n    pass\n\n@router.post(\"/items\")\ndef create():\n    pass\n").unwrap();
    std::fs::create_dir_all(t.join("db/migrations")).unwrap();
    std::fs::write(t.join("db/migrations/0002_add.sql"), "alter table x add y int;\n").unwrap();
    // In applications (a binary target, a private package) exports aren't an API.
    std::fs::write(t.join("src/main.rs"), "pub fn start() {}\n").unwrap();
    std::fs::write(t.join("web/app.ts"), "export function renamed() {}\n").unwrap();
    let d = diff(&t, Some("main"), None).unwrap();
    let got: Vec<(&str, &str, &str)> = d.items.iter().map(|i| (i.change, i.kind, i.name.as_str())).collect();
    assert!(got.contains(&("changed", "api", "keep")), "{got:?}");
    assert!(got.contains(&("removed", "api", "gone")), "{got:?}");
    assert!(got.contains(&("added", "api", "fresh")), "{got:?}");
    assert!(got.contains(&("added", "api", "create")), "{got:?}");
    assert!(got.contains(&("added", "migration", "db/migrations/0002_add.sql")), "{got:?}");
    assert!(!got.iter().any(|g| ["private", "run", "start", "old", "renamed"].contains(&g.2)), "{got:?}");
    assert!(got.iter().any(|g| g.0 == "added" && g.1 == "route" && g.2.contains("POST")), "{got:?}");
    assert!(!got.iter().any(|g| g.1 == "route" && g.2.contains("GET")), "an unchanged route isn't listed: {got:?}");
    assert_eq!(d.bump, Bump::Major);

    // No entry: the check fails and offers a draft.
    let c = check(&t, &d);
    assert!(!c.ok && c.draft.is_some(), "{c:?}");
    // An entry that doesn't say it breaks anything: still not enough.
    add(
        &t,
        &Entry { id: String::new(), kind: "added".into(), breaking: None, scope: None, text: "New things.".into() },
    )
    .unwrap();
    let c = check(&t, &d);
    assert!(!c.ok && c.problems[0].contains("can break callers"), "{c:?}");
    add(
        &t,
        &Entry {
            id: String::new(),
            kind: "changed".into(),
            breaking: Some(true),
            scope: Some("core".into()),
            text: "`keep` takes a flag; `gone` is gone.".into(),
        },
    )
    .unwrap();
    let c = check(&t, &d);
    assert!(c.ok, "{c:?}");
    assert!(t.join(DIR).join("feat-new-thing-2.md").is_file());

    // Release: 0.x, breaking → 0.1.0 from nothing, then 0.2.0.
    let r = release(&t, None, false).unwrap();
    assert_eq!(r.version, "0.1.0");
    let log = std::fs::read_to_string(t.join(FILE)).unwrap();
    assert!(log.contains("## [Unreleased]\n\n## [0.1.0] - "), "{log}");
    assert!(
        log.contains("### Added\n\n- New things.\n")
            && log.contains("### Changed\n\n- **Breaking:** **core:** `keep` takes a flag"),
        "{log}"
    );
    assert!(entries(&t).0.is_empty());
    add(&t, &Entry { id: "fix".into(), kind: "fixed".into(), breaking: None, scope: None, text: "A fix.".into() })
        .unwrap();
    let r = release(&t, None, false).unwrap();
    assert_eq!(r.version, "0.1.1");
    let log = std::fs::read_to_string(t.join(FILE)).unwrap();
    assert!(log.find("## [0.1.1]").unwrap() < log.find("## [0.1.0]").unwrap(), "{log}");
    let _ = std::fs::remove_dir_all(&t);
}

#[test]
fn versions() {
    assert_eq!(next_version((1, 2, 3), Bump::Major), (2, 0, 0));
    assert_eq!(next_version((0, 4, 1), Bump::Major), (0, 5, 0));
    assert_eq!(next_version((1, 2, 3), Bump::Minor), (1, 3, 0));
    assert_eq!(next_version((1, 2, 3), Bump::Patch), (1, 2, 4));
    assert_eq!(
        current_version("# Changelog\n\n## [Unreleased]\n\n## [1.4.0] - 2026-01-01\n## [1.3.0]\n"),
        Some((1, 4, 0))
    );
    assert!(parse_entry("x", "---\ntype: nope\n---\nhi\n").is_err());
    let typo = parse_entry("x", "---\ntype: fixed\nbraking: true\n---\nhi\n").unwrap_err();
    assert!(format!("{typo:#}").contains("unknown field `braking`"), "{typo:#}");
    let e = parse_entry("x", "---\ntype: fixed\nscope: web\n---\nA fix.\n").unwrap();
    assert_eq!((e.kind.as_str(), e.scope.as_deref(), e.text.as_str()), ("fixed", Some("web"), "A fix."));
    assert_eq!(parse_entry("x", &render_entry(&e)).unwrap(), e);
    // Someone looked: a signature changed, callers keep working.
    let e = parse_entry("y", "---\ntype: changed\nbreaking: false\n---\nAn optional flag.\n").unwrap();
    assert_eq!((e.breaking, e.bump()), (Some(false), Bump::Minor));
}

/// Members of a public type are part of the surface: what the type's own line doesn't show.
#[test]
fn members_of_public_types_count() {
    let t = std::env::temp_dir().join(format!("gm-members-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(t.join("src")).unwrap();
    g(&t, &["init", "-q"]);
    std::fs::write(t.join("Cargo.toml"), "[package]\nname = \"x\"\n").unwrap();
    std::fs::write(t.join("package.json"), "{\"name\": \"x\"}\n").unwrap();
    let lib = "pub trait Taxable {\n    fn tax(&self) -> u64;\n}\npub struct Item {\n    pub name: String,\n    pub price: u64,\n    id: u64,\n}\n";
    std::fs::write(t.join("src/lib.rs"), lib).unwrap();
    std::fs::write(t.join("src/cart.ts"), "export interface Cart {\n  id: string\n}\n").unwrap();
    g(&t, &["add", "."]);
    g(&t, &["commit", "-qm", "base"]);
    g(&t, &["checkout", "-qb", "feat/x"]);
    let found = || {
        let d = diff(&t, Some("main"), None).unwrap();
        d.items.iter().map(|i| format!("{} {} {}", i.bump.name(), i.change, i.name)).collect::<Vec<_>>()
    };
    std::fs::write(
        t.join("src/lib.rs"),
        lib.replace("&self)", "&self, rate: u64)").replace("    pub price: u64,\n", ""),
    )
    .unwrap();
    std::fs::write(
        t.join("src/cart.ts"),
        "export interface Cart {\n  id: string\n  note?: string\n  total: number\n}\n",
    )
    .unwrap();
    assert_eq!(
        found(),
        ["major added Cart.total", "major removed Item.price", "major changed Taxable.tax", "minor added Cart.note"]
    );
    // The trait went: its methods aren't listed one by one.
    std::fs::write(t.join("src/lib.rs"), &lib[lib.find("pub struct").unwrap()..]).unwrap();
    std::fs::write(t.join("src/cart.ts"), "export interface Cart {\n  id: string\n}\n").unwrap();
    assert_eq!(found(), ["major removed Taxable"]);
    std::fs::remove_dir_all(&t).unwrap();
}

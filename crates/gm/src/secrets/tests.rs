//! Tests that span the secrets module: the reviewed policy, placing names, redacting output and
//! apps' own sets.

use std::process::{Command, Stdio};

use super::env::scope;
use super::redact::Redactor;
use super::store::{Item, open, seal};
use super::sync::{Place, Read, fill, names_other_stage, place, plan};
use super::*;

/// Agents read the policy as merged on origin, whether or not the clone knows origin/HEAD
/// (with it, the default branch comes back as `origin/main`).
#[test]
fn reviewed_policy_is_origins() {
    let base = std::env::temp_dir().join(format!("gm-reviewed-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let (origin, work) = (base.join("origin.git"), base.join("work"));
    std::fs::create_dir_all(&work).unwrap();
    let sh = |dir: &Path, args: &[&str]| {
        let ok = Command::new(crate::sysdetect::git())
            .arg("-C")
            .arg(dir)
            .args(["-c", "user.name=t", "-c", "user.email=t@t", "-c", "init.defaultBranch=main"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .unwrap()
            .success();
        assert!(ok, "git {args:?}");
    };
    sh(&base, &["init", "-q", "--bare", origin.to_str().unwrap()]);
    sh(&work, &["init", "-q"]);
    std::fs::create_dir_all(work.join(".gittem")).unwrap();
    std::fs::write(work.join(".gittem/secrets.yaml"), "stages: [development]\n").unwrap();
    sh(&work, &["add", "."]);
    sh(&work, &["commit", "-qm", "policy"]);
    // Only local so far: not reviewed.
    assert!(reviewed_policy(&work).unwrap().is_none());
    sh(&work, &["remote", "add", "origin", origin.to_str().unwrap()]);
    sh(&work, &["push", "-q", "origin", "main"]);
    sh(&work, &["fetch", "-q", "origin"]);
    assert_eq!(reviewed_policy(&work).unwrap().map(|(_, r)| r).as_deref(), Some("origin/main"));
    sh(&work, &["remote", "set-head", "origin", "main"]);
    assert_eq!(reviewed_policy(&work).unwrap().map(|(_, r)| r).as_deref(), Some("origin/main"));

    // An agent's own branch, pushed and not reviewed, isn't taken for it: not because the
    // checkout calls it the default branch, nor by a tag or a local branch named like origin's.
    let merged = reviewed_policy(&work).unwrap();
    sh(&work, &["checkout", "-qb", "mine"]);
    std::fs::write(work.join(".gittem/secrets.yaml"), "stages: [production]\n").unwrap();
    std::fs::write(work.join(".gittem/project.yaml"), "branches: { default: mine }\n").unwrap();
    sh(&work, &["add", "."]);
    sh(&work, &["commit", "-qm", "more for me"]);
    sh(&work, &["push", "-q", "origin", "mine"]);
    assert_eq!(reviewed_policy(&work).unwrap(), merged);
    sh(&work, &["tag", "origin/main"]);
    assert_eq!(reviewed_policy(&work).unwrap(), merged);
    sh(&work, &["tag", "-d", "origin/main"]);
    sh(&work, &["branch", "origin/main"]);
    assert_eq!(reviewed_policy(&work).unwrap(), merged);
    // The setting counts once it is merged.
    sh(&work, &["push", "-q", "origin", "mine:main"]);
    assert_eq!(
        reviewed_policy(&work).unwrap().unwrap(),
        ("stages: [production]\n".to_string(), "origin/mine".to_string())
    );
    let _ = std::fs::remove_dir_all(&base);
}

fn policy() -> Policy {
    serde_yaml_ng::from_str(
        r#"
stages: [development, test, production]
skip_tags: { PullScope: ci-only }
personal:
  - match: '^{STAGE}_DB_(?P<cluster>ADMIN|METRICS)_(?P<field>USERNAME|PASSWORD)_(?P<user>[A-Za-z0-9_-]+)$'
    as: 'DB_{cluster}_EMPLOYEE_{field}'
apps:
  - path: web
    strip_prefix: WEB_
    share: [API_KEY]
agents:
  deny: ['PAYMENTS_*']
"#,
    )
    .unwrap()
}

#[test]
fn placing_names() {
    let p = policy();
    let none = BTreeMap::new();
    let me = Some("ana_example_com");
    let keep = |n: &str| match place(&p, "development", n, &none, me, false) {
        Place::Keep { name, kind, alias } => format!("{name}|{kind}|{}", alias.unwrap_or_default()),
        Place::Skip(w) => format!("skip:{w}"),
    };
    assert_eq!(keep("DEVELOPMENT_API_KEY"), "API_KEY|stage|");
    assert_eq!(keep("SENTRY_ORG"), "SENTRY_ORG|shared|");
    assert_eq!(keep("PRODUCTION_API_KEY"), "skip:other stage");
    // Only a prefix makes a name a stage's.
    assert_eq!(keep("STRIPE_PRODUCTION_KEY"), "STRIPE_PRODUCTION_KEY|shared|");
    assert_eq!(keep("NONPRODUCTION_TOKEN"), "NONPRODUCTION_TOKEN|shared|");
    let look = |n: &str| names_other_stage(&p, "development", n);
    assert!(look("STRIPE_PRODUCTION_KEY") && look("DB_URL_PRODUCTION"));
    assert!(!look("NONPRODUCTION_TOKEN") && !look("MY_DEVELOPMENT_KEY"));
    assert_eq!(keep("lambda/config"), "skip:name");
    assert_eq!(
        keep("DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com"),
        "DB_ADMIN_PASSWORD_ANA_EXAMPLE_COM|personal|DB_ADMIN_EMPLOYEE_PASSWORD"
    );
    assert_eq!(keep("DEVELOPMENT_DB_ADMIN_PASSWORD_bob_example_com"), "skip:someone else's");
    assert_eq!(
        keep("DEVELOPMENT_DB_METRICS_USERNAME_ana-example_com"),
        "DB_METRICS_USERNAME_ANA-EXAMPLE_COM|personal|DB_METRICS_EMPLOYEE_USERNAME"
    );
    let ci_only: BTreeMap<String, String> = [("PullScope".to_string(), "ci-only".to_string())].into();
    assert_eq!(place(&p, "development", "DEVELOPMENT_MIGRATE_PW", &ci_only, me, false), Place::Skip("ci-only"));
    assert!(matches!(place(&p, "development", "DEVELOPMENT_MIGRATE_PW", &ci_only, me, true), Place::Keep { .. }));
    // No caller identity: nobody's personal secrets.
    assert_eq!(
        place(&p, "development", "DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com", &none, None, false),
        Place::Skip("someone else's")
    );
}

#[test]
fn redacting() {
    let mut items = BTreeMap::new();
    let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
    items.insert("TOKEN".into(), it("tok_1234567890"));
    items.insert("TOKEN_LONG".into(), it("tok_1234567890_extra"));
    items.insert("PORT".into(), it("5432"));
    items.insert("KEY".into(), it("-----BEGIN KEY-----\nAAAABBBBCCCCDDDD\n-----END KEY-----"));
    let r = Redactor::new(&items);
    let redact = |s: &str| String::from_utf8(r.take(&mut s.as_bytes().to_vec(), true)).unwrap();
    assert_eq!(
        redact("a tok_1234567890 b tok_1234567890_extra c 5432"),
        "a [secret:TOKEN] b [secret:TOKEN_LONG] c 5432"
    );
    assert_eq!(redact("line AAAABBBBCCCCDDDD\n"), "line [secret:KEY]\n");
    assert_eq!(redact("Basic dG9rXzEyMzQ1Njc4OTA="), "Basic [secret:TOKEN]=");
    // The first line of a key is every key's.
    assert_eq!(redact("-----BEGIN KEY-----"), "-----BEGIN KEY-----");

    // Any bytes come through as they were, however the output is split into reads.
    struct Reads(Vec<u8>, usize);
    impl std::io::Read for Reads {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(self.0.len()).min(b.len());
            b[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }
    let mut raw = b"\xff\xfe\x80bin\0 tok_tok_1234567890_ex\r tok_1234567890_extra\n".to_vec();
    raw.extend(b"-----BEGIN KEY-----\nAAAABBBBCCCCDDDD\n-----END KEY----- tok_12");
    let mut want = b"\xff\xfe\x80bin\0 tok_[secret:TOKEN]_ex\r [secret:TOKEN_LONG]\n".to_vec();
    want.extend(b"[secret:KEY] tok_12");
    for size in 1..raw.len() + 1 {
        let mut out = Vec::new();
        r.pipe(Reads(raw.clone(), size), &mut out);
        assert_eq!(out.escape_ascii().to_string(), want.escape_ascii().to_string(), "reads of {size}");
    }
    // What can't be the start of a value is written at once, newline or not.
    let mut pending = b"50%\rtok_1".to_vec();
    assert_eq!((r.take(&mut pending, false), pending), (b"50%\r".to_vec(), b"tok_1".to_vec()));
}

#[test]
fn apps_split_and_sealing() {
    let p = policy();
    let mut items = BTreeMap::new();
    let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
    items.insert("WEB_PUBLIC_URL".to_string(), it("u"));
    items.insert("API_KEY".to_string(), it("k"));
    items.insert("DB_URL".to_string(), it("d"));
    let (rootset, app) = scope(items.clone(), &p, "development", "");
    assert_eq!(app, None);
    assert_eq!(rootset.keys().cloned().collect::<Vec<_>>(), vec!["API_KEY", "DB_URL"]);
    let (web, app) = scope(items.clone(), &p, "development", "web/src");
    assert_eq!(app.as_deref(), Some("web"));
    assert_eq!(web.keys().cloned().collect::<Vec<_>>(), vec!["API_KEY", "PUBLIC_URL"]);
    let key = [7u8; 32];
    let blob = seal(&key, "development", b"DB_URL=secret-value").unwrap();
    assert!(!String::from_utf8_lossy(&blob).contains("secret-value"));
    assert_eq!(open(&key, "development", &blob).unwrap(), b"DB_URL=secret-value");
    assert!(open(&key, "production", &blob).is_none(), "a stage's file can't be passed off as another's");
    assert!(open(&[8u8; 32], "development", &blob).is_none());
}

/// However its path is written, an app's folder gets its set.
#[test]
fn an_apps_path_can_be_written_in_any_way() {
    let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
    let items: BTreeMap<String, Item> = [("WEB_KEY".to_string(), it("w")), ("DSN".to_string(), it("d"))].into();
    let policy = |path: &str| format!("apps: [{{ path: '{path}', strip_prefix: WEB_ }}]");
    for path in ["apps/web", "./apps/web", "apps/web/", "apps//web", "/apps/./web/", " apps/web"] {
        let p = Policy::parse(&policy(path)).unwrap();
        let names = |rel: &str| scope(items.clone(), &p, "development", rel).0.into_keys().collect::<Vec<_>>();
        assert_eq!((names("apps/web/src"), names("")), (vec!["KEY".to_string()], vec!["DSN".to_string()]), "{path}");
        assert_eq!(names("apps/website"), ["DSN"], "{path}");
    }
    let root = std::env::temp_dir().join(format!("gm-apps-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".gittem")).unwrap();
    std::fs::create_dir_all(root.join("apps/web")).unwrap();
    for (path, missing) in [("./apps/web/", 0), ("web", 1), (".", 1)] {
        std::fs::write(root.join(".gittem/secrets.yaml"), policy(path)).unwrap();
        let said = super::missing_apps(&root);
        assert_eq!(said.len(), missing, "{path}: {said:?}");
        assert!(said.iter().all(|w| w.contains(&format!("`{path}` isn't a folder")) && w.contains("`WEB_*`")));
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// `name` as a sync of development stores it.
fn synced(name: &str, value: &str) -> Item {
    Item { value: value.into(), from: format!("DEVELOPMENT_{name}"), kind: "stage".into() }
}

/// A denied secret stays withheld inside the app that sees it under a shorter name.
#[test]
fn denied_names_are_withheld_under_any_name() {
    let mut p = policy();
    p.apps[0] = super::App {
        path: "web".into(),
        strip_prefix: Some("WEB_".into()),
        share: vec!["API_KEY".into()],
        ..Default::default()
    };
    let items: BTreeMap<String, Item> =
        ["WEB_ADMIN_TOKEN", "WEB_URL", "API_KEY"].map(|n| (n.to_string(), synced(n, n))).into_iter().collect();
    let names = |p: &Policy, agent: bool| {
        let g = env::given(items.clone(), p, "development", "web", agent.then_some(&Default::default()));
        (g.items.into_keys().collect::<Vec<_>>(), g.withheld)
    };
    // By the stored name, by the name in the app, and one the root shares.
    for deny in ["WEB_ADMIN_*", "ADMIN_TOKEN"] {
        p.agents.deny = vec![deny.into()];
        assert_eq!(names(&p, true), (vec!["API_KEY".to_string(), "URL".into()], 1), "{deny}");
        assert!(p.withheld("WEB_ADMIN_TOKEN") && !p.withheld("WEB_URL"));
    }
    p.agents.deny = vec!["API_KEY".into()];
    assert_eq!(names(&p, true), (vec!["ADMIN_TOKEN".to_string(), "URL".into()], 1));
    assert_eq!(names(&p, false).0.len(), 3, "a person gets them all");
}

#[test]
fn what_needs_approval_is_held_back_under_every_name() {
    let p: Policy =
        serde_yaml_ng::from_str("agents:\n  approve:\n    - { name: 'PAY_*' }\n    - { name: PAY_LIVE, every: run }\n")
            .unwrap();
    let all: BTreeMap<String, Item> =
        [("PAY_LIVE", "live-value-1"), ("PAY_TEST", "test-value-1"), ("COPY", "live-value-1"), ("OTHER", "x")]
            .map(|(k, v)| (k.to_string(), synced(k, v)))
            .into();
    let g = env::given(all.clone(), &p, "development", "", Some(&Default::default()));
    assert_eq!(g.items.keys().collect::<Vec<_>>(), ["OTHER"]);
    let waiting: Vec<(&str, Every)> = g.waiting.iter().map(|(n, e)| (n.as_str(), *e)).collect();
    assert_eq!(waiting, [("COPY", Every::Run), ("PAY_LIVE", Every::Run), ("PAY_TEST", Every::Session)]);
    let g = env::given(all.clone(), &p, "development", "", Some(&["PAY_TEST".to_string()].into()));
    assert_eq!(g.items.keys().collect::<Vec<_>>(), ["OTHER", "PAY_TEST"]);
    // People aren't asked.
    assert_eq!(env::given(all, &p, "development", "", None).items.len(), 4);
}

/// `gm run --only`: the names asked for and nothing else, or why not.
#[test]
fn a_command_can_be_given_only_some_secrets() {
    let items: BTreeMap<String, Item> =
        [("API_KEY", "key-1"), ("MAIL_KEY", "key-2"), ("PAYMENTS_KEY", "key-3"), ("ASK_KEY", "key-4")]
            .map(|(k, v)| (k.to_string(), synced(k, v)))
            .into();
    let p = Policy {
        agents: serde_yaml_ng::from_str("{deny: ['PAYMENTS_*'], approve: [{name: ASK_KEY}]}").unwrap(),
        ..policy()
    };
    let nobody = std::collections::BTreeSet::new();
    let run = |only: &[&str]| {
        let mut set = super::env::given(items.clone(), &p, "development", "", Some(&nobody));
        let only: Vec<String> = only.iter().map(|s| s.to_string()).collect();
        super::env::narrow(&mut set, &only, "development").map(|()| set.items.into_keys().collect::<Vec<_>>())
    };
    assert_eq!(run(&[]).unwrap(), ["API_KEY", "MAIL_KEY"]);
    assert_eq!(run(&["MAIL_KEY"]).unwrap(), ["MAIL_KEY"]);
    let why = |only: &[&str]| run(only).unwrap_err().to_string();
    assert!(why(&["MAIL_KEY", "PAYMENTS_KEY"]).contains("withheld"));
    assert!(why(&["NO_SUCH"]).contains("no NO_SUCH"));
    assert!(why(&["ASK_KEY"]).contains("approval"));
}

#[test]
fn a_command_with_a_secret_stays_out_of_the_compile_cache() {
    let set = |kinds: &[&str]| -> std::collections::BTreeMap<String, Item> {
        let item = |k: &str| Item { value: "v".into(), from: "x".into(), kind: k.into() };
        kinds.iter().map(|k| (k.to_uppercase(), item(k))).collect()
    };
    assert!(env::no_secrets(&set(&[]), &[], &[]) && env::no_secrets(&set(&["value"]), &[], &[]));
    for kind in ["stage", "shared", "personal", "cross", "local"] {
        assert!(!env::no_secrets(&set(&["value", kind]), &[], &[]), "{kind}");
    }
}

/// The store is shared by every checkout. One synced under a policy nobody reviewed (an agent's
/// worktree) can hold a secret under a harmless name.
#[test]
fn a_store_filled_under_another_policy_gives_agents_nothing_more() {
    let mut p = policy();
    p.stages.push("staging".into());
    p.cross_stage =
        serde_yaml_ng::from_str("development: [{ from: staging, name: METRICS_HOST, as: METRICS_HOST_2 }]").unwrap();
    let from = |from: &str, kind: &str| Item { value: "v".into(), from: from.into(), kind: kind.into() };
    let items: BTreeMap<String, Item> = [
        ("API_KEY", from("DEVELOPMENT_API_KEY", "stage")),
        ("SENTRY_ORG", from("SENTRY_ORG", "shared")),
        ("METRICS_HOST_2", from("STAGING_METRICS_HOST", "cross")),
        ("DB_ADMIN_EMPLOYEE_PASSWORD", from("DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com", "personal")),
        ("LOCAL", from("local", "local")),
        ("PORT", from("policy", "value")),
        // Production under another name, a denied one renamed, one that only looks shared, and
        // someone else's.
        ("COLOR", from("PRODUCTION_API_KEY", "cross")),
        ("SHAPE", from("DEVELOPMENT_PAYMENTS_KEY", "cross")),
        ("PRODUCTION_API_KEY", from("PRODUCTION_API_KEY", "shared")),
        ("DB_ADMIN_PASSWORD_BOB_EXAMPLE_COM", from("DEVELOPMENT_DB_ADMIN_PASSWORD_bob_example_com", "stage")),
    ]
    .map(|(k, i)| (k.to_string(), i))
    .into();
    let g = env::given(items.clone(), &p, "development", "", Some(&Default::default()));
    let names: Vec<&str> = g.items.keys().map(String::as_str).collect();
    assert_eq!(names, ["API_KEY", "DB_ADMIN_EMPLOYEE_PASSWORD", "LOCAL", "METRICS_HOST_2", "PORT", "SENTRY_ORG"]);
    assert!(g.notes.len() == 1 && g.notes[0].contains("COLOR") && g.notes[0].contains("gm secrets sync"));
    assert_eq!(env::given(items, &p, "development", "", None).items.len(), 10, "a person gets what is stored");
}

/// A rule that can't apply is an error, not ignored.
#[test]
fn a_policy_with_a_broken_rule_is_refused() {
    let why = |t: &str| format!("{:#}", Policy::parse(t).unwrap_err());
    assert!(why("agents: { denied: ['ADMIN_*'] }").contains("unknown field `denied`"));
    for rule in [
        "deny: ['ADMIN_[*']",
        "commands: ['make {a']",
        "approve: [{ name: 'PAY_[*' }]",
        "proxy: [{ name: 'PAY_[*', hosts: [a.example] }]",
        "databases: [{ url: 'PAY_[*' }]",
    ] {
        let key = rule.split(':').next().unwrap();
        assert!(why(&format!("agents: {{ {rule} }}")).contains(&format!("agents.{key}")), "{rule}");
    }
    assert!(why("personal: [{ match: '^{STAGE}_(' }]").contains("personal"));
}

fn listed(names: &[&str]) -> Vec<(String, BTreeMap<String, String>)> {
    names.iter().map(|n| (n.to_string(), BTreeMap::new())).collect()
}

/// `API_KEY` for every stage and `DEVELOPMENT_API_KEY` beside it: the stage's own is used,
/// whichever the source lists first.
#[test]
fn the_more_specific_secret_wins_in_any_order() {
    let mut p = policy();
    p.cross_stage = serde_yaml_ng::from_str("development: [{ from: test, name: HOST, as: API_KEY }]").unwrap();
    let mut names = vec![
        "API_KEY",
        "DEVELOPMENT_API_KEY",
        "TEST_HOST",
        "DB_ADMIN_EMPLOYEE_PASSWORD",
        "DEVELOPMENT_DB_ADMIN_PASSWORD_ana_example_com",
    ];
    for _ in 0..names.len() {
        names.rotate_left(1);
        for order in [names.clone(), names.iter().rev().copied().collect()] {
            let plan = plan(&p, "development", &listed(&order), Some("ana_example_com"), false);
            assert_eq!(plan.keep["API_KEY"].from, "DEVELOPMENT_API_KEY", "{order:?}");
            assert_eq!(plan.keep["DB_ADMIN_EMPLOYEE_PASSWORD"].kind, "personal", "{order:?}");
            let hidden: Vec<&str> = plan.hidden.iter().map(|h| h.instead_of.as_str()).collect();
            assert_eq!(hidden, ["API_KEY", "TEST_HOST", "DB_ADMIN_EMPLOYEE_PASSWORD"], "{order:?}");
        }
    }
    let alone = plan(&p, "production", &listed(&names), None, false);
    assert_eq!((alone.keep["API_KEY"].from.as_str(), alone.hidden.len()), ("API_KEY", 0));
}

/// A sync that can't read a secret leaves the value it had, with its date.
#[test]
fn a_failed_read_keeps_the_working_copy() {
    let p = policy();
    let old: BTreeMap<String, Item> = [
        ("API_KEY", synced("API_KEY", "old-1")),
        ("MAIL_KEY", synced("MAIL_KEY", "old-2")),
        ("GONE", synced("GONE", "old-3")),
        ("EMPTY", synced("EMPTY", "old-4")),
        ("MINE", Item { value: "m".into(), from: "local".into(), kind: "local".into() }),
    ]
    .map(|(k, i)| (k.to_string(), i))
    .into();
    let names = ["DEVELOPMENT_API_KEY", "API_KEY", "DEVELOPMENT_MAIL_KEY", "DEVELOPMENT_NEW_KEY", "DEVELOPMENT_EMPTY"];
    let plan = plan(&p, "development", &listed(&names), None, false);
    let failed = || Read::Failed("throttled".into());
    let read = [
        ("DEVELOPMENT_API_KEY", failed()),
        ("DEVELOPMENT_MAIL_KEY", Read::Value("new-2".into())),
        ("DEVELOPMENT_NEW_KEY", failed()),
        ("DEVELOPMENT_EMPTY", Read::NoText),
    ]
    .map(|(k, r)| (k.to_string(), r))
    .into();
    let mut last = super::store::Meta { synced_at: Some(5), ..Default::default() };
    let new = fill(&plan, &read, old.clone(), &last, None);
    let values: Vec<(&str, &str)> = new.items.iter().map(|(k, i)| (k.as_str(), i.value.as_str())).collect();
    // GONE isn't listed any more. API_KEY isn't the shared one, which could be another account's.
    assert_eq!(values, [("API_KEY", "old-1"), ("MAIL_KEY", "new-2"), ("MINE", "m")]);
    assert_eq!(new.failed.keys().collect::<Vec<_>>(), ["DEVELOPMENT_API_KEY", "DEVELOPMENT_NEW_KEY"]);
    assert_eq!(new.kept, [("DEVELOPMENT_API_KEY".to_string(), Some(5))].into());
    assert!(new.no_text.contains("DEVELOPMENT_EMPTY"));
    // After a second failure it still has the date it was read.
    (last.synced_at, last.kept) = (Some(9), new.kept);
    let again = fill(&plan, &read, new.items, &last, None);
    assert_eq!(again.kept, [("DEVELOPMENT_API_KEY".to_string(), Some(5))].into());
    assert_eq!(again.items["API_KEY"].value, "old-1");
}

/// The same value inside a URL or JSON is written differently there.
#[test]
fn an_encoded_copy_is_protected_too() {
    let p = Policy::parse(
        "agents:\n  proxy: [{ name: PAY_KEY, hosts: [api.pay.example] }]\n  approve: [{ name: ASK_KEY }]\n",
    )
    .unwrap();
    let all: BTreeMap<String, Item> = [
        ("PAY_KEY", "pay/key+12=="),
        ("PAY_URL", "https://x:pay%2Fkey%2B12%3D%3D@api.pay.example"),
        ("PAY_JSON", r#"{"key":"pay\/key+12=="}"#),
        ("ASK_KEY", "ask/key+34=="),
        ("ASK_URL", "https://x:ask%2fkey%2b34==@api.ask.example"),
    ]
    .map(|(k, v)| (k.to_string(), synced(k, v)))
    .into();
    let g = env::given(all, &p, "development", "", Some(&Default::default()));
    assert_eq!(g.waiting.keys().collect::<Vec<_>>(), ["ASK_KEY", "ASK_URL"]);
    let ph = &g.protected[0].placeholder;
    assert_eq!(g.items["PAY_URL"].value, format!("https://x:{ph}@api.pay.example"));
    assert_eq!(g.items["PAY_JSON"].value, format!(r#"{{"key":"{ph}"}}"#));
}

/// Who approves a command sees where its arguments begin and end, and no value.
#[test]
fn a_command_is_shown_as_typed() {
    let r = Redactor::new(&[("KEY".to_string(), synced("KEY", "wine dark; sea-41"))].into());
    let shown = |c: &[&str]| env::without(&c.iter().map(|s| s.to_string()).collect::<Vec<_>>(), &|t| r.text(t));
    assert_eq!(shown(&["sh", "-c", "make test"]), "sh -c 'make test'");
    assert_ne!(shown(&["sh", "-c", "make test"]), shown(&["sh", "-c", "make", "test"]));
    assert_eq!(shown(&["login", "wine dark; sea-41"]), "login '[secret:KEY]'");
    assert_eq!(shown(&["login", "wine", "dark;", "sea-41"]), "login [secret:KEY]");
}

/// Agents are refused a policy with a key gm doesn't know; people keep it, with a warning.
#[test]
fn a_misspelt_section_stops_agents_only() {
    let text = "stages: [development]\nagent:\n  deny: ['PAY_*']\nversion: 1\n";
    assert!(Policy::parse(text).is_ok());
    let why = Policy::parse_for_agents(text).unwrap_err().to_string();
    assert!(why.contains("`agent`, which gm doesn't know, did you mean `agents`?"), "{why}");
    assert!(why.contains("the key `version`, which gm doesn't know") && why.matches("did you mean").count() == 1);
    assert_eq!(Policy::unknown_keys("\"a\\u202e\": 1").len(), 1);
    assert!(!Policy::unknown_keys("\"a\\u202e\": 1")[0].contains('\u{202e}'));
    // Every key the reference lists is known.
    let all = "source: {}\nstages: []\ndefault_stage: a\nnaming: {}\nskip_tags: {}\npersonal: []\n\
               cross_stage: {}\nvalues: {}\napps: []\nagents: {}\n";
    assert_eq!(Policy::unknown_keys(all), Vec::<String>::new());
    assert!(Policy::parse_for_agents(all).is_ok() && Policy::unknown_keys("").is_empty());

    let root = std::env::temp_dir().join(format!("gm-misspelt-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".gittem")).unwrap();
    std::fs::write(root.join(".gittem/secrets.yaml"), text).unwrap();
    assert!(super::load_policy(&root, false).is_ok());
    assert_eq!(super::policy_warnings(&root).len(), 2);
    let _ = std::fs::remove_dir_all(&root);
}

/// The page shows agents' access by the policy they use, whatever the checkout's own says.
#[test]
fn the_page_shows_what_agents_really_get() {
    let read = |t: &str| Policy::parse(t).unwrap();
    let used = read("stages: [development]\nagents: { deny: ['PAY_*'], approve: [{ name: ASK }] }");
    let here = read("stages: [development, production]\nagents: { stages: [development, production] }");
    let name = |from: &str| super::store::NameMeta { from: from.into(), kind: "stage".into() };
    let meta = super::store::Meta {
        names: [("PAY_KEY", "DEVELOPMENT_PAY_KEY"), ("ASK", "DEVELOPMENT_ASK"), ("MAPS", "PRODUCTION_MAPS")]
            .map(|(n, f)| (n.to_string(), name(f)))
            .into(),
        ..Default::default()
    };
    let gets = |stage: &str, p: Option<&Policy>| {
        let v = super::view::stage(stage, Some(&meta), p);
        let names = v["names"].as_array().unwrap().iter().filter(|n| n["agents"] == true);
        (v["agents"] == true, names.map(|n| format!("{} {}", n["name"], n["approval"])).collect::<Vec<_>>())
    };
    // MAPS is another stage's, stored under a policy that isn't the one agents use.
    assert_eq!(gets("development", Some(&used)), (true, vec!["\"ASK\" \"session\"".to_string()]));
    assert_eq!(gets("production", Some(&used)), (false, vec![]));
    // A plain value from the policy comes as it is, so the page names no rule for it. `deny` holds.
    let p = read(
        "values: { development: { PAY_URL: u, ASK: a, FREE: f, NO: n } }\nagents: { deny: ['NO'], approve: [{ name: 'PAY_*' }, { name: NO }], \
         proxy: [{ name: ASK, hosts: [api.pay.example] }], databases: [{ url: PAY_URL }] }",
    );
    let plain = super::store::NameMeta { from: "policy".into(), kind: "value".into() };
    let names = ["ASK", "NO", "PAY_URL"].map(|n| (n.to_string(), plain.clone())).into();
    let v = super::view::stage("development", Some(&super::store::Meta { names, ..Default::default() }), Some(&p));
    let shown = |i: usize| {
        let n = &v["names"][i];
        (n["agents"] == true, n["proxy"].as_array().unwrap().len(), n["database"] == true, n["approval"].is_null())
    };
    assert_eq!(
        [shown(0), shown(1), shown(2)],
        [(true, 0, false, true), (false, 0, false, true), (true, 0, false, true)]
    );
    assert_eq!(p.plain_despite_rules("development"), ["ASK", "PAY_URL"], "said at a sync");
    assert_eq!(gets("development", None), (false, vec![]));
    assert_eq!(super::view::differs(&here, &used), ["stages", "agents"]);
    assert!(super::view::differs(&used, &used).is_empty());

    // With the working copy changed, trusted by nobody and merged nowhere: agents get nothing.
    let root = std::env::temp_dir().join(format!("gm-view-{}", std::process::id()));
    std::fs::create_dir_all(root.join(".gittem")).unwrap();
    std::fs::write(root.join(".gittem/secrets.yaml"), "stages: [development]\nagent: {}\n").unwrap();
    let v = super::view(&root);
    assert_eq!((&v["configured"], &v["agents"], &v["agent_policy"]), (&true.into(), &().into(), &().into()));
    assert!(v["agent_policy_error"].as_str().unwrap().contains("reviewed policy"));
    assert_eq!(v["policy_warnings"].as_array().unwrap().len(), 1);
    std::fs::write(root.join(".gittem/secrets.yaml"), "agents: { denied: [] }").unwrap();
    let v = super::view(&root);
    assert!(v["configured"] == false && v["policy_error"].as_str().unwrap().contains("denied"));
    let _ = std::fs::remove_dir_all(&root);
}

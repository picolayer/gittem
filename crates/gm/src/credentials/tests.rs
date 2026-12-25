//! Tests for what counts as a credential in a change. The credentials are put together here, so
//! that no scanner takes this file for a leak.

use std::path::PathBuf;

use super::*;
use crate::checks::{CheckReport, Mode};

/// Text a random generator could have made, the same on each run.
fn made(n: usize, from: &str) -> String {
    let from: Vec<char> = from.chars().collect();
    let mut x = 0x2545_f491_4f6c_dd1du64;
    (0..n)
        .map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            from[(x >> 20) as usize % from.len()]
        })
        .collect()
}

const ALNUM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
const UPPER: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
const HEX: &str = "0123456789abcdef";
const LETTERS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

fn token() -> String {
    format!("ghp{}{}", "_", made(36, ALNUM))
}

fn whats(path: &str, text: &str) -> Vec<String> {
    formats::scan(path, text).into_iter().map(|h| h.what).collect()
}

#[test]
fn each_format_is_found_and_its_stand_in_is_not() {
    let a = |n| made(n, ALNUM);
    let cases: Vec<(&str, &str, String)> = vec![
        ("an AWS access key", "AKIA", made(16, UPPER)),
        ("a temporary AWS access key", "ASIA", made(16, UPPER)),
        ("a GitHub token", "ghp_", a(36)),
        ("a GitHub token", "github_pat_", format!("{}_{}", a(22), made(59, LETTERS))),
        ("a GitLab token", "glpat-", a(20)),
        ("a Slack token", "xoxb-", format!("{}-{}", made(12, "0123456789"), a(24))),
        ("a Slack webhook", "hooks.slack.com/services/", format!("T{}/B{}/{}", made(8, UPPER), made(8, UPPER), a(24))),
        ("a live Stripe key", "sk_live_", a(24)),
        ("a Google API key", "AIza", a(35)),
        ("a Google OAuth secret", "GOCSPX-", a(28)),
        ("an Anthropic key", "sk-ant-", format!("api03-{}", a(90))),
        ("an OpenAI key", "sk-", format!("{}T3Blbk{}{}", a(20), "FJ", a(20))),
        ("an npm token", "npm_", a(36)),
        ("a PyPI token", "pypi-", format!("AgEIcHlwaS5vcmc{}", a(60))),
        ("a crates.io token", "cio", a(32)),
        ("a SendGrid key", "SG.", format!("{}.{}", a(22), a(43))),
        ("a Telegram bot token", "", format!("{}:AA{}", made(9, "123456789"), a(33))),
        ("a DigitalOcean token", "dop_v1_", made(64, HEX)),
        ("a Hugging Face token", "hf_", made(34, LETTERS)),
        ("a Linear key", "lin_api_", a(40)),
        ("a Shopify token", "shpat_", made(32, HEX)),
        ("a Vault token", "hvs.", a(90)),
        ("a Databricks token", "dapi", made(32, HEX)),
        ("a Grafana token", "glsa_", format!("{}_{}", a(32), made(8, HEX))),
        ("a Sentry token", "sntryu_", made(64, HEX)),
        ("an Azure storage key", "AccountKey=", format!("{}==", a(86))),
        ("an age key", "AGE-SECRET-KEY-", format!("1{}", made(58, UPPER))),
        ("a signed token (JWT)", "eyJ", format!("{}.eyJ{}.{}", a(20), a(30), a(43))),
    ];
    for (what, start, rest) in cases {
        let line = |rest: &str| format!("client = connect(\"{start}{rest}\")\n");
        assert_eq!(whats("app.py", &line(&rest)), [what], "{what}");
        // The same shape, as documentation writes it.
        let doc: String = rest.chars().map(|c| if c.is_ascii_alphanumeric() { 'x' } else { c }).collect();
        assert!(whats("app.py", &line(&doc)).is_empty(), "{what}: {doc}");
    }
    assert!(whats("a.py", "key = \"AKIAIOSFODNN7EXAMPLE\"\n").is_empty());
}

#[test]
fn private_keys_and_addresses() {
    let head = |k: &str| format!("-----BEGIN {k}PRIVATE {}-----", "KEY");
    let body = made(64, ALNUM);
    assert_eq!(whats("id", &format!("{}\n{body}\n{body}\n", head("RSA "))), ["a private key"]);
    assert_eq!(whats("a.json", &format!("\"k\": \"{}\\n{body}\\n\"\n", head(""))), ["a private key"]);
    assert!(whats("a.py", &format!("if text.startswith('{}'):\n    return parse(text)\n", head(""))).is_empty());
    assert!(whats("id", &format!("{}\n{body}\n", head("ENCRYPTED "))).is_empty());

    let at = |pw: &str, host: &str| format!("url = \"postgres://shop{}{pw}@{host}/shop\"\n", ":");
    assert_eq!(whats("a.py", &at("tR4verse-moss", "db.bookshop.io")), ["an address with its password"]);
    for (pw, host) in [
        ("password", "db.bookshop.io"),
        ("${DB_PASS}", "db.bookshop.io"),
        ("tR4verse-moss", "localhost"),
        ("tR4verse-moss", "10.0.0.4"),
        ("tR4verse-moss", "db.example.com"),
        ("tR4verse-moss", "db"),
    ] {
        assert!(whats("a.py", &at(pw, host)).is_empty(), "{pw} {host}");
    }
}

#[test]
fn random_text_given_to_a_name() {
    let v = made(32, ALNUM);
    let found = |path: &str, line: String| !whats(path, &line).is_empty();
    assert!(found("a.py", format!("API_TOKEN = \"{v}\"")));
    assert!(found("a.json", format!("  \"clientSecret\": \"{v}\",")));
    assert!(found(".env", format!("export SHOP_PASSWORD={v}")));
    assert!(found("a.yml", format!("  api-key: {v}  # shop")));
    // Not a value: code, ids, hashes, names, and what is public.
    for (path, line) in [
        ("a.py", format!("TOKEN_URL = \"{v}\"")),
        ("a.py", format!("checksum = \"{v}\"")),
        ("a.py", "api_key = os.environ[\"SHOP_API_KEY_2024\"]".into()),
        ("a.py", "token = \"7c9e6679-7425-40de-944b-e07fc1f90ae7\"".into()),
        ("a.py", "password = \"correct-horse-battery-staple\"".into()),
        ("a.ts", "const tokenKey = \"auth.session.accessToken.v2\"".into()),
        ("a.ts", format!("publicKey: \"{v}\"")),
        ("a.py", format!("token = {v}")),
        ("a.yml", "secret: ${{ secrets.SHOP_TOKEN_2 }}".into()),
        ("package-lock.json", format!("\"token\": \"{v}\"")),
    ] {
        assert!(!found(path, line.clone()), "{path}: {line}");
    }
}

#[test]
fn where_made_up_ones_live() {
    for p in
        ["tests/a.py", "spec/a.rb", "t/unit/a.py", "docs_src/a.py", "dev-docs/a.js", "README.md", "a/fixtures/k.pem"]
    {
        assert!(formats::pretend(p), "{p}");
    }
    for p in ["src/a.py", "docker/compose.yml", "integration/a.ts", ".env.production", "special/a.rb"] {
        assert!(!formats::pretend(p), "{p}");
    }
}

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

impl Repo {
    fn new(name: &str) -> Repo {
        let dir = std::env::temp_dir().join(format!("gm-credentials-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let r = Repo(dir.canonicalize().unwrap());
        r.git(&["init", "-q", "-b", "main"]);
        r.git(&["config", "user.email", "t@example.com"]);
        r.git(&["config", "user.name", "T"]);
        r.git(&["config", "commit.gpgsign", "false"]);
        r.write("a.py", "x = 1\n");
        r.commit("feat: start");
        r.git(&["checkout", "-q", "-b", "work"]);
        r
    }
    fn git(&self, args: &[&str]) {
        git::run(&self.0, args).unwrap();
    }
    fn write(&self, path: &str, text: &str) {
        let p = self.0.join(path);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }
    fn commit(&self, message: &str) {
        self.git(&["add", "-A"]);
        self.git(&["commit", "-q", "-m", message]);
    }
    fn check(&self) -> CheckReport {
        crate::checks::run(&self.0, Mode::Change, Some("main")).unwrap()
    }
    /// The one credential the check reports.
    fn only(&self) -> (String, Option<usize>, String) {
        let r = self.check();
        assert_eq!((r.checks.len(), r.checks[0].violation_count, r.ok), (1, 1, Some(false)), "{:?}", r.checks);
        let v = &r.checks[0].violations[0];
        (v.path.clone(), v.line, v.message.clone())
    }
}

#[test]
fn a_change_is_checked_and_the_value_stays_out_of_the_report() {
    let r = Repo::new("change");
    assert!(r.check().checks.is_empty());
    let t = token();
    r.write("a.py", &format!("x = 1\n\nTOKEN = \"{t}\"\n"));
    let (path, line, said) = r.only();
    assert_eq!((path.as_str(), line), ("a.py", Some(3)));
    assert_eq!(said, "a GitHub token, starting `ghp_`");
    let text = serde_json::to_string(&r.check()).unwrap() + &crate::checks::render(&r.check());
    assert!(!text.contains(&t) && !text.contains(&t[4..12]));
    assert_eq!(of_edit(&r.0, "main", &["a.py".into()]).len(), 1);

    // Said to be made up, on the line or above it.
    r.write("a.py", &format!("x = 1\n# gittem-allow: credentials made up for the docs\nTOKEN = \"{t}\"\n"));
    assert!(r.check().checks.is_empty() && of_edit(&r.0, "main", &["a.py".into()]).is_empty());
    // In a file git doesn't track yet, and in one gitleaks was told about.
    r.write("a.py", "x = 1\n");
    r.write("b/new.py", &format!("T = \"{t}\"\n"));
    assert_eq!(r.only().0, "b/new.py");
    r.write(".gitleaks.toml", "[allowlist]\npaths = ['''^b/''']\n");
    assert!(r.check().checks.is_empty());
}

#[test]
fn a_line_that_only_moved_is_not_new() {
    let r = Repo::new("moved");
    r.git(&["checkout", "-q", "main"]);
    r.write("a.py", &format!("T = \"{}\"\n", token()));
    r.commit("feat: old");
    r.git(&["checkout", "-q", "-B", "work"]);
    r.write("a.py", "x = 1\n");
    r.write("b.py", &format!("if x:\n    T = \"{}\"\n", token()));
    r.git(&["add", "-A"]);
    assert!(r.check().checks.is_empty(), "{:?}", r.check().checks);
}

#[test]
fn what_a_later_commit_took_out_is_still_in_the_history() {
    let r = Repo::new("history");
    r.write("a.py", &format!("T = \"{}\"\n", token()));
    r.commit("feat: token");
    assert!(r.only().2.contains("take it out of that commit before you push"));
    r.write("a.py", "x = 2\n");
    r.commit("fix: no token");
    let (path, line, said) = r.only();
    assert_eq!((path.as_str(), line), ("a.py", None));
    assert!(said.contains("squash them before you push"), "{said}");

    let head = git::read_trimmed(&r.0, &["rev-parse", "HEAD"]).unwrap();
    assert!(pushed(&r.0, "main", &head).is_empty());
    r.git(&["update-ref", "refs/remotes/origin/work", "HEAD"]);
    let p = pushed(&r.0, "main", &head);
    assert_eq!((p.len(), p[0].pushed.as_deref()), (1, Some("origin/work")));
    // Nothing in the repository undoes it now: it is said, and holds nothing up.
    let rep = r.check();
    assert_eq!((rep.checks[0].status.as_str(), rep.ok), ("pass", None));
    assert!(rep.checks[0].note.as_ref().unwrap().contains("revoke it"), "{:?}", rep.checks[0].note);
    // Still in the files: that can be fixed, and fails.
    r.write("a.py", &format!("T = \"{}\"\n", token()));
    assert!(r.only().2.contains("already on `origin/work`"));
}

#[test]
fn an_entry_sets_it_and_guesses_only_warn() {
    let r = Repo::new("entry");
    let v = made(32, ALNUM);
    r.write("a.py", &format!("API_TOKEN = \"{v}\"\n"));
    let rep = r.check();
    assert_eq!((rep.summary.warnings, rep.ok), (1, None));
    // Made-up ones belong in tests, unless their format is known.
    r.write("a.py", "x = 1\n");
    r.write("tests/test_a.py", &format!("API_TOKEN = \"{v}\"\n"));
    assert!(r.check().checks.is_empty());
    r.write("tests/test_a.py", &format!("T = \"{}\"\n", token()));
    assert_eq!(r.only().0, "tests/test_a.py");

    let entry = |more: &str| {
        format!("[[checks]]\nid = \"no-keys\"\ndescription = \"No keys\"\nkind = \"credentials\"\n{more}\n")
    };
    r.write("gittem.toml", &entry("severity = \"warn\""));
    let rep = r.check();
    assert_eq!((rep.checks[0].def.id.as_str(), rep.summary.warnings, rep.ok), ("no-keys", 1, Some(true)));
    for more in ["enabled = false", "except = [\"tests/**\"]"] {
        r.write("gittem.toml", &entry(more));
        assert_eq!(r.check().summary.failed, 0, "{more}");
    }
}

#[test]
fn diffs_are_read_by_their_counts() {
    let out = "\0c1\n\ndiff --git a/a b/a\n--- a/a\n+++ b/a\n@@ -3 +3,2 @@ x\n-- old\n+++ b/no\n+new\n\\ No newline at end of file\n\0c2\n\ndiff --git a/b b/b\n--- a/b\n+++ /dev/null\n@@ -1 +0,0 @@\n-gone\n";
    let (files, gone) = added(out);
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].path.as_str(), files[0].text.as_str(), &files[0].at[..]),
        ("a", "++ b/no\nnew\n", &[3, 4][..])
    );
    assert!(gone.contains(&(Some("c1".into()), "- old".into())) && gone.contains(&(Some("c2".into()), "gone".into())));
}

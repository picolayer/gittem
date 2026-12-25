//! What a credential looks like: the formats of known services, private keys, addresses with a
//! password, and random-looking text given to a name like `token`. And what only looks like one:
//! the example keys of documentation, placeholders, ids and hashes.

use std::sync::LazyLock;

use regex::Regex;

/// A credential in a text.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// 1-based.
    pub line: usize,
    /// "a GitHub token"
    pub what: String,
    pub value: String,
    /// Known by its format, not guessed from a name.
    pub sure: bool,
}

pub(super) const PRIVATE_KEY_NAME: &str = "a private key";

struct Format {
    what: &'static str,
    /// Text every such credential has, looked for first.
    has: &'static str,
    re: Regex,
    sure: bool,
}

static FORMATS: LazyLock<Vec<Format>> = LazyLock::new(|| {
    let f = |what, has, re: &str, sure| Format { what, has, re: Regex::new(re).unwrap(), sure };
    vec![
        f("an AWS access key", "AKIA", r"\b(AKIA[A-Z2-7]{16})\b", true),
        f("a temporary AWS access key", "ASIA", r"\b(ASIA[A-Z2-7]{16})\b", true),
        f("a GitHub token", "gh", r"\b(gh[pousr]_[A-Za-z0-9]{36,251})\b", true),
        f("a GitHub token", "github_pat_", r"\b(github_pat_[A-Za-z0-9]{22}_[A-Za-z0-9]{59})\b", true),
        f("a GitLab token", "glpat-", r"\b(glpat-[A-Za-z0-9_-]{20,300})", true),
        f("a Slack token", "xox", r"\b(xox[abeoprs]-[A-Za-z0-9-]*[0-9]{6,}-[A-Za-z0-9-]{10,250})\b", true),
        f(
            "a Slack webhook",
            "hooks.slack.com",
            r"(hooks\.slack\.com/(?:services|workflows|triggers)/T[A-Z0-9]{6,}/[A-Z0-9]{6,}/[A-Za-z0-9]{16,})",
            true,
        ),
        f("a live Stripe key", "k_live_", r"\b([sr]k_live_[A-Za-z0-9]{20,250})\b", true),
        // In a web app or a phone app it is public by design; what it may call is set at Google.
        f("a Google API key", "AIza", r"\b(AIza[A-Za-z0-9_-]{35})(?:[^A-Za-z0-9_-]|$)", false),
        f("a Google OAuth secret", "GOCSPX-", r"\b(GOCSPX-[A-Za-z0-9_-]{28})", true),
        f("an Anthropic key", "sk-ant-", r"\b(sk-ant-[a-z]+[0-9]{2}-[A-Za-z0-9_-]{60,200})", true),
        f("an OpenAI key", "T3BlbkFJ", r"\b(sk-[A-Za-z0-9_-]{16,120}T3BlbkFJ[A-Za-z0-9_-]{16,120})", true),
        f("an npm token", "npm_", r"\b(npm_[A-Za-z0-9]{36})\b", true),
        f("a PyPI token", "pypi-", r"\b(pypi-AgEIcHlwaS5vcmc[A-Za-z0-9_-]{50,1000})", true),
        f("a crates.io token", "cio", r"\b(cio[A-Za-z0-9]{32})\b", true),
        f("a SendGrid key", "SG.", r"\b(SG\.[A-Za-z0-9_-]{22}\.[A-Za-z0-9_-]{43})", true),
        f("a Telegram bot token", ":AA", r"\b([0-9]{8,10}:AA[A-Za-z0-9_-]{33})(?:[^A-Za-z0-9_-]|$)", true),
        f("a DigitalOcean token", "_v1_", r"\b(do[opr]_v1_[a-f0-9]{64})\b", true),
        f("a Hugging Face token", "hf_", r"\b(hf_[A-Za-z]{34})\b", true),
        f("a Linear key", "lin_api_", r"\b(lin_api_[A-Za-z0-9]{40})\b", true),
        f("a Shopify token", "shp", r"\b(shp(?:at|ca|pa|ss)_[a-fA-F0-9]{32})\b", true),
        f("a Vault token", "hv", r"\b(hv[sb]\.[A-Za-z0-9_-]{24,300})", true),
        f("a Databricks token", "dapi", r"\b(dapi[a-f0-9]{32})\b", true),
        f("a Grafana token", "glsa_", r"\b(glsa_[A-Za-z0-9]{32}_[a-f0-9]{8})\b", true),
        f("a Sentry token", "sntry", r"\b(sntry[su]_[A-Za-z0-9+/=_-]{60,500})", true),
        f("an Azure storage key", "AccountKey=", r"AccountKey=([A-Za-z0-9+/]{86}==)", true),
        f("an age key", "AGE-SECRET-KEY-", r"\b(AGE-SECRET-KEY-1[A-Z0-9]{58})\b", true),
        f(
            "a signed token (JWT)",
            "eyJ",
            r"\b(eyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{20,})",
            false,
        ),
    ]
});

static FIRST: LazyLock<aho_corasick::AhoCorasick> = LazyLock::new(|| {
    let has = FORMATS.iter().map(|f| f.has).chain(["PRIVATE KEY", "://"]);
    aho_corasick::AhoCorasick::new(has).unwrap()
});

/// A name that holds a credential, with what it is given: `api_token = "…"`, `"password": "…"`.
/// What follows the word may only say which one it is: `token_url` and `secret_name` aren't one.
const NAMED: &str = r#"(?i)([a-z0-9_.-]*(?:passwd|password|secret|token|api_?-?key|private_?-?key|access_?-?key|credentials?)(?:[_-]?(?:key|value|prod|production|live|staging|dev|default|[0-9]))*)["'\]]*\s*(?::=|=>|=|:)\s*"#;
static QUOTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"{NAMED}(?:[bru]|new\s+String\()?["'`]([^"'`\s]{{16,200}})["'`]"#)).unwrap()
});
/// In settings files, without quotes.
static PLAIN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(r#"^\s*(?:export\s+|-\s+)?["']?{NAMED}([^"'`\s#]{{16,200}})\s*(?:#.*)?$"#)).unwrap()
});
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"\b[a-z][a-z0-9+.-]*://([^\s:/@"'`<>]*):([^\s@/"'`<>{}$()\[\]]{3,200})@([A-Za-z0-9.-]+)"#).unwrap()
});
static PRIVATE_KEY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"-----BEGIN ((?:[A-Z0-9]+ )*)PRIVATE KEY(?: BLOCK)?-----").unwrap());
static UUID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$").unwrap());

/// Bits per character.
pub(super) fn entropy(s: &str) -> f64 {
    let mut n = [0usize; 256];
    s.bytes().for_each(|b| n[b as usize] += 1);
    let len = s.len().max(1) as f64;
    n.iter().filter(|c| **c > 0).map(|c| *c as f64 / len).map(|p| -p * p.log2()).sum()
}

/// Whether the longest run that counts up (`12345`, `abcde`) or repeats (`aaaaa`) is `n` long. An
/// interleaved run counts too: `a1b2c3d4`.
fn runs(s: &str, n: usize) -> bool {
    let run = |b: &[u8]| {
        let (mut up, mut same) = (1, 1);
        b.windows(2).any(|w| {
            up = if w[1] == w[0].wrapping_add(1) || (w[0], w[1]) == (b'9', b'0') { up + 1 } else { 1 };
            same = if w[1] == w[0] { same + 1 } else { 1 };
            up >= n || same >= n
        })
    };
    let low = s.to_ascii_lowercase();
    let only = |keep: fn(&u8) -> bool| low.bytes().filter(keep).collect::<Vec<u8>>();
    let mixed = || {
        let changes = low.as_bytes().windows(2).filter(|w| w[0].is_ascii_digit() != w[1].is_ascii_digit()).count();
        changes * 2 >= low.len() && (run(&only(u8::is_ascii_digit)) || run(&only(u8::is_ascii_alphabetic)))
    };
    run(low.as_bytes()) || mixed()
}

/// How the key of Azure's storage emulator starts, the same on every machine.
const AZURITE: &str = "Eby8vdM02xNOcqFlqUwJPLlm";

/// Whether text in the place of a credential says that it isn't one.
fn stand_in(v: &str) -> bool {
    const WORDS: &[&str] = &[
        "example",
        "sample",
        "placeholder",
        "change",
        "your",
        "fake",
        "dummy",
        "test",
        "xxxx",
        "redact",
        "notreal",
        "not-a",
        "not_a",
        "foobar",
        "deadbeef",
        "secret",
        "password",
        "insert",
        "replace",
        "invalid",
        "mock",
        "demo",
        "todo",
        "qwerty",
        "lorem",
        "....",
        "****",
    ];
    let low = v.to_ascii_lowercase();
    WORDS.iter().any(|w| low.contains(w)) || runs(v, 6) || v.starts_with(AZURITE)
}

/// Whether a value was made by a random generator, as far as text can show: letters and digits
/// mixed throughout, few repeats, and no id or stand-in.
pub fn random(v: &str) -> bool {
    let body = v.trim_end_matches('=');
    let ok = |b: u8| b.is_ascii_alphanumeric() || b"+/=_~.!@#%^&*-".contains(&b);
    if body.len() < 16 || !v.bytes().all(ok) || UUID.is_match(v) || stand_in(v) {
        return false;
    }
    let digit = |b: &u8| b.is_ascii_digit();
    if body.bytes().all(|b| b.is_ascii_hexdigit()) {
        return body.len() >= 32 && entropy(body) >= 3.0 && body.bytes().any(|b| b.is_ascii_alphabetic());
    }
    let class = |b: u8| {
        if b.is_ascii_digit() {
            0
        } else {
            1 + u8::from(b.is_ascii_uppercase()) + 2 * u8::from(!b.is_ascii_alphanumeric())
        }
    };
    let b = body.as_bytes();
    let changes = b.windows(2).filter(|w| class(w[0]) != class(w[1])).count();
    let digits = b.windows(2).filter(|w| digit(&w[0]) != digit(&w[1])).count();
    entropy(body) >= if body.len() < 20 { 3.3 } else { 3.6 } && changes * 4 >= b.len() && digits >= 2
}

/// A host that isn't one's own machine, a private network or documentation.
fn far(host: &str) -> bool {
    let h = host.to_ascii_lowercase();
    let last = h.rsplit('.').next().unwrap_or("");
    let numbers = h.split('.').all(|p| p.parse::<u8>().is_ok());
    let private = ["10.", "127.", "192.168.", "169.254.", "172.", "0."].iter().any(|p| h.starts_with(p));
    let named = h.split(['.', '-']).any(|l| {
        matches!(
            l,
            "example"
                | "host"
                | "hostname"
                | "domain"
                | "server"
                | "localhost"
                | "proxy"
                | "test"
                | "foo"
                | "bar"
                | "some"
                | "company"
                | "acme"
                | "mycompany"
                | "site"
        )
    });
    h.contains('.')
        && !named
        && !(numbers && private)
        && !matches!(last, "local" | "internal" | "invalid" | "localhost" | "test" | "lan" | "docker" | "svc" | "")
}

fn address(user: &str, pass: &str, host: &str) -> bool {
    const PLAIN: &[&str] = &[
        "pass",
        "passwd",
        "pwd",
        "pw",
        "token",
        "admin",
        "root",
        "user",
        "guest",
        "postgres",
        "key",
        "hunter2",
        "abc",
        "123",
        "foo",
        "bar",
        "baz",
        "x-oauth-basic",
    ];
    let low = pass.to_ascii_lowercase();
    let stands = stand_in(pass)
        || PLAIN.iter().any(|p| low == *p)
        || low == user.to_ascii_lowercase()
        || pass.contains(['%', '*', '\\', '|']) && !pass.contains("%2") && !pass.contains("%3") && !pass.contains("%4");
    // `http://proxy:8080@…` and `git://host:port@…` have a port there.
    !stands && !pass.bytes().all(|b| b.is_ascii_digit()) && pass.len() >= 6 && far(host)
}

/// The start of a private key after its first line: the same line (`\n` written out) or the next.
fn key_body(lines: &[&str], i: usize, after: &str) -> Option<String> {
    let part = |l: &str| {
        let l = l.trim().trim_matches(['"', '\'', '`', '+', ',', '\\']).trim();
        l.replace("\\r", "").replace("\\n", "")
    };
    let mut body = part(after);
    for l in lines.iter().skip(i + 1).take(8) {
        if body.contains("-----END") || body.len() > 160 {
            break;
        }
        body.push_str(&part(l));
    }
    let body = body.split("-----END").next()?.to_string();
    // An encrypted key is of no use without its password.
    if body.contains("ENCRYPTED") {
        return None;
    }
    let body: String = body.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '=')).collect();
    let real = body.len() >= 60 && entropy(&body) >= 4.0 && !["xxxx", "....", "****"].iter().any(|w| body.contains(w));
    real.then(|| body.chars().take(60).collect())
}

/// Files that hold hashes of everything.
fn hashes(file: &str) -> bool {
    let f = file.to_ascii_lowercase();
    f.ends_with(".lock")
        || f.ends_with(".sum")
        || f.ends_with(".map")
        || f.contains(".min.")
        || matches!(
            f.as_str(),
            "package-lock.json" | "pnpm-lock.yaml" | "npm-shrinkwrap.json" | "deno.lock" | "packages.lock.json"
        )
}

fn settings(file: &str) -> bool {
    let f = file.to_ascii_lowercase();
    f.starts_with(".env")
        || f.starts_with(".npmrc")
        || f.starts_with(".pypirc")
        || [".env", ".yml", ".yaml", ".properties", ".ini", ".cfg", ".conf", ".tfvars", ".sh"]
            .iter()
            .any(|e| f.ends_with(e))
}

/// The credentials in a file's text, in order, one per value and line.
pub fn scan(path: &str, text: &str) -> Vec<Hit> {
    let file = path.rsplit('/').next().unwrap_or(path);
    let named = !hashes(file);
    let settings = settings(file);
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<Hit> = Vec::new();
    for (i, line) in lines.iter().enumerate() {
        let mut add = |what: &str, value: &str, sure: bool| {
            if !out.iter().any(|h| h.line == i + 1 && (h.value.contains(value) || value.contains(&h.value))) {
                out.push(Hit { line: i + 1, what: what.into(), value: value.into(), sure });
            }
        };
        let mut found = [false; 64];
        FIRST.find_overlapping_iter(line).for_each(|m| found[m.pattern().as_usize()] = true);
        for (f, _) in FORMATS.iter().zip(found).filter(|(_, on)| *on) {
            for c in f.re.captures_iter(line) {
                let v = &c[1];
                // The part after what they all start with.
                let own = v.strip_prefix(f.has).unwrap_or(v);
                if !stand_in(own) && entropy(own) >= 2.8 {
                    add(f.what, v, f.sure);
                }
            }
        }
        if found[FORMATS.len()]
            && let Some(m) = PRIVATE_KEY.captures(line)
            && !m[1].contains("ENCRYPTED")
            && let Some(body) = key_body(&lines, i, &line[m.get(0).unwrap().end()..])
        {
            add(PRIVATE_KEY_NAME, &body, true);
        }
        if found[FORMATS.len() + 1] {
            for c in ADDRESS.captures_iter(line).filter(|c| address(&c[1], &c[2], &c[3])) {
                add("an address with its password", &c[2], random(&c[2]));
            }
        }
        if !named || line.len() > 2000 || !line.contains(['=', ':']) {
            continue;
        }
        let quoted = QUOTED.captures_iter(line).collect::<Vec<_>>();
        let plain = if settings && quoted.is_empty() { PLAIN.captures(line) } else { None };
        for c in quoted.into_iter().chain(plain) {
            let (name, value) = (&c[1], &c[2]);
            let low = name.to_ascii_lowercase();
            // Given out on purpose, or no credential by its name.
            if ["public", "publishable", "csrf", "cancel", "next", "page", "continuation"]
                .iter()
                .any(|w| low.contains(w))
            {
                continue;
            }
            if random(value) {
                add(&format!("a random value given to `{}`", name.trim_matches(['.', '-'])), value, false);
            }
        }
    }
    out
}

/// Whether a file is where made-up credentials live: tests, their data, examples and documents.
pub fn pretend(path: &str) -> bool {
    let low = path.to_ascii_lowercase();
    let mut parts = low.split('/').rev();
    let file = parts.next().unwrap_or("");
    crate::impact::is_test_path(path)
        || file.starts_with("test")
        || [".md", ".mdx", ".rst", ".adoc", ".txt", ".snap"].iter().any(|e| file.ends_with(e))
        || parts.any(|d| {
            let named = [
                "example",
                "examples",
                "sample",
                "samples",
                "demo",
                "demos",
                "fixture",
                "fixtures",
                "mocks",
                "__mocks__",
                "spec",
                "specs",
                "e2e",
                "t",
            ];
            named.contains(&d) || d.contains("test") || d == "doc" || d.starts_with("docs") || d.ends_with("docs")
        })
}

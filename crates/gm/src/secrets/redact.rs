//! Replacing secret values in text with `[secret:NAME]`: as they are, and in the forms they turn
//! up in by accident (base64, hex, URLs, JSON), however the text is split into reads.
//!
//! This keeps values out of transcripts and logs. It doesn't stop a program that means to show
//! one, which can always write it in a form of its own.

use std::collections::BTreeMap;
use std::io::{Read, Write};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE};

use super::store::Item;

/// A shorter value would match ordinary text.
const SHORTEST: usize = 6;
/// And a shorter one than this in another encoding: the encoded piece would be too short.
const SHORTEST_ENCODED: usize = 8;

pub struct Redactor {
    ac: Option<aho_corasick::AhoCorasick>,
    /// (what to find, the secret's name), sorted by what to find.
    pats: Vec<(Vec<u8>, String)>,
    longest: usize,
}

impl Redactor {
    pub fn new(items: &BTreeMap<String, Item>) -> Self {
        let mut pats: Vec<(Vec<u8>, String)> = Vec::new();
        for (name, i) in items.iter().filter(|(_, i)| i.kind != "value") {
            let v = i.value.trim();
            let mut all = parts(v);
            // A protected value is hidden however ordinary it is: nothing else shows it.
            if i.kind == "proxy" && v.len() >= SHORTEST && !all.iter().any(|p| p == v) {
                all.push(v.into());
            }
            for v in all {
                forms(&v, &mut |f| pats.push((f, name.clone())));
            }
        }
        // By name last, so that which of two secrets with one value is named doesn't change.
        pats.sort();
        pats.dedup_by(|a, b| a.0 == b.0);
        let ac = (!pats.is_empty())
            .then(|| {
                aho_corasick::AhoCorasick::builder()
                    .match_kind(aho_corasick::MatchKind::LeftmostLongest)
                    .build(pats.iter().map(|p| &p.0))
                    .ok()
            })
            .flatten();
        let longest = pats.iter().map(|p| p.0.len()).max().unwrap_or(0);
        Redactor { ac, pats, longest }
    }

    /// Whether `rest` is the start of something to find, and more of it could come.
    fn could_grow(&self, rest: &[u8]) -> bool {
        let at = self.pats.partition_point(|(p, _)| p.as_slice() <= rest);
        self.pats.get(at).is_some_and(|(p, _)| p.starts_with(rest))
    }

    /// Take what can be written from `pending`, values replaced and every other byte as it was. A
    /// tail that could be the start of a value stays there, unless this is the `end`.
    pub fn take(&self, pending: &mut Vec<u8>, end: bool) -> Vec<u8> {
        let Some(ac) = &self.ac else { return std::mem::take(pending) };
        let from = if end { pending.len() } else { pending.len().saturating_sub(self.longest) };
        let mut open = (from..pending.len()).filter(|at| self.could_grow(&pending[*at..]));
        let mut hold = open.next().unwrap_or(pending.len());
        let mut out = Vec::with_capacity(pending.len());
        let mut last = 0;
        for m in ac.find_iter(pending.as_slice()) {
            // One that starts at or after the hold could still turn out longer, or be another.
            if m.start() >= hold {
                break;
            }
            out.extend_from_slice(&pending[last..m.start()]);
            out.extend_from_slice(format!("[secret:{}]", self.pats[m.pattern().as_usize()].1).as_bytes());
            last = m.end();
            while hold < last {
                hold = open.next().unwrap_or(pending.len());
            }
        }
        out.extend_from_slice(&pending[last..hold]);
        pending.drain(..hold);
        out
    }

    /// The first secret whose value is in `t`, by name, with the text it was found as.
    pub fn find<'a>(&'a self, t: &str) -> Option<(&'a str, String)> {
        let m = self.ac.as_ref()?.find(t)?;
        Some((&self.pats[m.pattern().as_usize()].1, t.get(m.range())?.to_string()))
    }

    pub fn text(&self, t: &str) -> String {
        String::from_utf8_lossy(&self.take(&mut t.as_bytes().to_vec(), true)).into_owned()
    }

    /// Copy `r` to `w` as it comes, redacted.
    pub(super) fn pipe<R: Read, W: Write>(&self, mut r: R, mut w: W) {
        let mut chunk = vec![0; 64 << 10];
        let mut pending = Vec::new();
        loop {
            let n = match r.read(&mut chunk) {
                Ok(n) => n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => 0,
            };
            pending.extend_from_slice(&chunk[..n]);
            let out = self.take(&mut pending, n == 0);
            if !out.is_empty() {
                // A reader that went away doesn't stop the command: keep draining its output.
                let _ = w.write_all(&out);
                let _ = w.flush();
            }
            if n == 0 {
                break;
            }
        }
    }
}

/// Whether `v` is worth hiding: long enough, and not something found in any output.
fn telling(v: &str) -> bool {
    if v.len() < SHORTEST {
        return false;
    }
    let low = v.to_lowercase();
    let common = [
        "localhost",
        "127.0.0.1",
        "0.0.0.0",
        "host.docker.internal",
        "postgres",
        "postgresql",
        "mysql",
        "redis",
        "mongodb",
        "rabbitmq",
        "password",
        "secret",
        "changeme",
        "example",
        "default",
        "public",
        "private",
        "enabled",
        "disabled",
        "development",
        "staging",
        "production",
        "testing",
        "sandbox",
        "preview",
        "username",
        "application/json",
    ];
    if common.contains(&low.as_str()) {
        return false;
    }
    // A region (`eu-west-1`), an address on this machine without a user, a short number.
    let region = || {
        let p: Vec<&str> = low.split('-').collect();
        let letters = |w: &&str| w.bytes().all(|c| c.is_ascii_lowercase());
        let number = |w: &str| w.len() == 1 && w.as_bytes()[0].is_ascii_digit();
        p.len() >= 3 && p[0].len() == 2 && p[..p.len() - 1].iter().all(letters) && number(p[p.len() - 1])
    };
    let here = || {
        let rest = low.split_once("://").map_or(low.as_str(), |(_, r)| r);
        let host = rest.split(['/', ':']).next().unwrap_or("");
        ["localhost", "127.0.0.1", "0.0.0.0"].contains(&host) && !rest.contains(['@', '?'])
    };
    !(region() || here() || (v.len() < 8 && v.bytes().all(|c| c.is_ascii_digit())))
}

/// The value, and what a program takes out of it: the lines of a key, the password in a URL, the
/// fields of a JSON secret.
fn parts(v: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut add = |s: &str| {
        // A URL can have a placeholder for its password, which is no secret.
        let stand_in = s != v && s.starts_with(super::protect::PLACEHOLDER);
        if telling(s) && !stand_in && !out.iter().any(|o| o == s) {
            out.push(s.to_string());
        }
    };
    add(v);
    if let Some((_, rest)) = v.split_once("://")
        && let Some((who, _)) = rest.split('/').next().and_then(|a| a.rsplit_once('@'))
        && let Some((_, pw)) = who.split_once(':')
    {
        add(pw);
        add(&unpercent(pw));
    }
    if v.starts_with('{')
        && let Ok(j) = serde_json::from_str::<serde_json::Value>(v)
    {
        fields(&j, false, &mut |s| {
            add(s);
            lines(s, &mut add);
        });
    } else {
        lines(v, &mut add);
    }
    out
}

/// The lines of a value of several. The first and last of a key are the same in every key.
fn lines(v: &str, add: &mut dyn FnMut(&str)) {
    if v.contains('\n') {
        let own = |l: &&str| l.len() >= SHORTEST_ENCODED && !l.starts_with("-----");
        v.lines().map(str::trim).filter(own).for_each(add);
    }
}

/// The strings in a JSON secret that are secrets themselves, going by their name.
fn fields(j: &serde_json::Value, secret: bool, add: &mut dyn FnMut(&str)) {
    match j {
        serde_json::Value::Object(m) => {
            for (k, v) in m {
                let k = k.to_lowercase();
                let named = ["pass", "pwd", "secret", "token", "key", "credential", "private", "auth"];
                let open = ["public", "uri", "url", "key_id", "keyid"];
                fields(v, named.iter().any(|n| k.contains(n)) && !open.iter().any(|n| k.contains(n)), add);
            }
        }
        serde_json::Value::Array(a) => a.iter().for_each(|v| fields(v, secret, add)),
        serde_json::Value::String(s) if secret => add(s),
        _ => {}
    }
}

fn unpercent(v: &str) -> String {
    let b = v.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| v.get(i + 1..i + 3)).flatten().and_then(|h| u8::from_str_radix(h, 16).ok());
        out.push(hex.unwrap_or(b[i]));
        i += if hex.is_some() { 3 } else { 1 };
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// `v` and the encodings of it to look for.
fn forms(v: &str, add: &mut dyn FnMut(Vec<u8>)) {
    add(v.into());
    if let Ok(j) = serde_json::to_string(v)
        && j.len() > v.len() + 2
    {
        add(j[1..j.len() - 1].into());
    }
    if v.len() < SHORTEST_ENCODED {
        return;
    }
    for upper in [true, false] {
        for space in ["%20", "+"] {
            let u = percent(v, upper, space);
            if u != v {
                add(u.into());
            }
        }
    }
    let hex = crate::text::hex(v.as_bytes());
    add(hex.to_uppercase().into());
    add(hex.into());
    for engine in [&STANDARD, &URL_SAFE] {
        base64_forms(engine, v.as_bytes(), add);
    }
}

fn percent(v: &str, upper: bool, space: &str) -> String {
    let one = |c: u8| match c {
        b' ' => space.to_string(),
        c if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) => (c as char).to_string(),
        c if upper => format!("%{c:02X}"),
        c => format!("%{c:02x}"),
    };
    v.bytes().map(one).collect()
}

/// `v` in base64 wherever it starts in what is encoded: three bytes become four characters, so
/// it looks different after one or two others. Only the characters `v` alone decides are used.
fn base64_forms(engine: &impl Engine, v: &[u8], add: &mut dyn FnMut(Vec<u8>)) {
    for before in 0..3 {
        let mut all = vec![0; before];
        all.extend_from_slice(v);
        let text = engine.encode(&all).into_bytes();
        // The first characters mix in what is before, the last one what comes after.
        let start = [0, 2, 3][before];
        let end = all.len() * 8 / 6;
        add(text[start..end].to_vec());
        let whole = text.iter().rposition(|c| *c != b'=').map_or(0, |i| i + 1);
        if whole > end {
            add(text[start..whole].to_vec());
        }
        // `base64` and PEM break lines at 76 and 64 characters.
        for width in [76, 64] {
            if before == 0 && whole > width {
                text[..whole].chunks(width).filter(|l| l.len() >= 8).for_each(|l| add(l.to_vec()));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn redactor(items: &[(&str, &str)]) -> Redactor {
        let it = |v: &str| Item { value: v.into(), from: "x".into(), kind: "stage".into() };
        Redactor::new(&items.iter().map(|(k, v)| (k.to_string(), it(v))).collect())
    }

    struct Reads(Vec<u8>, usize);
    impl Read for Reads {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let n = self.1.min(self.0.len()).min(b.len());
            b[..n].copy_from_slice(&self.0[..n]);
            self.0.drain(..n);
            Ok(n)
        }
    }

    const VALUE: &str = "Zq7/wR t+9&xLm=2";

    /// Every encoding, at every alignment, however the output is split into reads.
    #[test]
    fn encoded_values_are_found_across_reads() {
        let r = redactor(&[("API_KEY", VALUE)]);
        assert_eq!(r.find(&format!("k = '{VALUE}'")), Some(("API_KEY", VALUE.to_string())));
        assert_eq!(r.find("k = 'API_KEY'"), None);
        let hex = crate::text::hex(VALUE.as_bytes());
        let mut forms = vec![
            VALUE.to_string(),
            hex.to_uppercase(),
            hex,
            "Zq7%2FwR%20t%2B9%26xLm%3D2".into(),
            "Zq7%2fwR+t%2b9%26xLm%3d2".into(),
        ];
        for before in ["", "a", "ab", "user:"] {
            for after in ["", "z", "zz", "zzz"] {
                forms.push(STANDARD.encode(format!("{before}{VALUE}{after}")));
                forms.push(URL_SAFE.encode(format!("{before}{VALUE}{after}")));
            }
        }
        for f in forms {
            let text = format!("got {f} there\n").into_bytes();
            let whole = r.text(std::str::from_utf8(&text).unwrap());
            assert!(whole.contains("[secret:API_KEY]"), "{f}: {whole}");
            // What is left of it says next to nothing: the ends that mix with other text.
            let left = whole.replace("[secret:API_KEY]", "");
            assert!(left.len() <= "got  there\n".len() + 12, "{f}: {whole}");
            for size in 1..text.len() {
                let mut out = Vec::new();
                r.pipe(Reads(text.clone(), size), &mut out);
                assert_eq!(String::from_utf8_lossy(&out), whole, "reads of {size}");
            }
        }
    }

    #[test]
    fn base64_broken_into_lines() {
        let long: String = (0..150).map(|i| char::from(b'!' + (i * 7 % 90) as u8)).collect();
        let r = redactor(&[("BLOB", &long)]);
        for width in [64, 76] {
            let b = STANDARD.encode(&long);
            let lines: Vec<&str> = b.as_bytes().chunks(width).map(|c| std::str::from_utf8(c).unwrap()).collect();
            let out = r.text(&lines.join("\n"));
            assert_eq!(out.matches("[secret:BLOB]").count(), lines.len(), "{out}");
        }
    }

    #[test]
    fn parts_a_program_takes_out() {
        let json = r#"{"username":"bookshop_app","password":"p4ss\"w0rd-long","type":"service_account","private_key":"-----BEGIN X-----\nQUJDREVGR0hJSktM\n-----END X-----\n"}"#;
        let r = redactor(&[("DB", json), ("DATABASE_URL", "postgres://app:s3cr%2Ft-pw@db.example:5432/shop")]);
        assert_eq!(r.text("pw=p4ss\"w0rd-long user=bookshop_app"), "pw=[secret:DB] user=bookshop_app");
        assert_eq!(r.text(r#"{"p":"p4ss\"w0rd-long"}"#), r#"{"p":"[secret:DB]"}"#);
        assert_eq!(r.text("QUJDREVGR0hJSktM\n-----END X-----"), "[secret:DB]\n-----END X-----");
        assert_eq!(r.text("\"type\": \"service_account\""), "\"type\": \"service_account\"");
        assert_eq!(
            r.text("s3cr/t-pw s3cr%2Ft-pw app db.example"),
            "[secret:DATABASE_URL] [secret:DATABASE_URL] app db.example"
        );
    }

    #[test]
    fn short_and_common_values_are_left_alone() {
        let plain = [
            ("PORT", "5432"),
            ("DB_USER", "postgres"),
            ("DB_PASSWORD", "password"),
            ("REGION", "eu-west-1"),
            ("STAGE", "development"),
            ("URL", "http://localhost:3000/api"),
            ("DEBUG", "true"),
            ("PIN", "123456"),
        ];
        let r = redactor(&plain);
        let text = plain.map(|(k, v)| format!("{k}={v}")).join("\n");
        assert_eq!(r.text(&text), text);
        // A user and password make a local URL worth hiding.
        let r = redactor(&[("URL", "postgres://app:hunter2222@localhost/shop")]);
        assert_eq!(r.text("postgres://app:hunter2222@localhost/shop hunter2222"), "[secret:URL] [secret:URL]");
    }

    /// Hundreds of secrets don't slow a log down: each read only looks at the end of what came.
    #[test]
    fn many_secrets_are_quick() {
        let all: Vec<(String, String)> =
            (0..400).map(|i| (format!("KEY_{i}"), format!("{:032x}{i:08}", i * 7919))).collect();
        let r = redactor(&all.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect::<Vec<_>>());
        let line = b"2026-01-02 12:00:00 GET /books/42 200 1f3a in 3 ms\n".to_vec();
        let start = std::time::Instant::now();
        let mut pending = Vec::new();
        for _ in 0..2_000 {
            pending.extend_from_slice(&line);
            r.take(&mut pending, false);
        }
        assert!(start.elapsed().as_secs() < 5, "{:?}", start.elapsed());
    }
}

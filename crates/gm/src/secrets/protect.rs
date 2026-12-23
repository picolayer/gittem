//! Placeholders for secrets under `agents.proxy`: which variables get one, where the value may
//! go, and putting it into a request.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;

use super::Policy;
use super::store::Item;

/// How every placeholder starts.
pub(super) const PLACEHOLDER: &str = "gmsecret";

/// A secret a command has only a placeholder for.
#[derive(Clone)]
pub(super) struct Protected {
    pub name: String,
    pub placeholder: String,
    pub to: Vec<Target>,
    value: String,
}

/// A host the value may go to, as the policy lists it.
#[derive(Clone, PartialEq)]
pub(super) struct Target {
    pub host: String,
    /// Whether the value may also go into the URL.
    pub url: bool,
}

/// Headers that aren't credentials, and that servers keep or show.
const NOT_CREDENTIALS: [&str; 6] = ["host", "user-agent", "referer", "origin", "from", "cookie"];

/// Put placeholders into `given` for the secrets the policy sends through the proxy. `all` holds
/// what the agent may use under the names it is stored as. A value is replaced wherever it turns
/// up, so a copy under another name, or a URL with the key in it, doesn't give it away.
pub(super) fn protect(p: &Policy, all: &BTreeMap<String, Item>, given: &mut BTreeMap<String, Item>) -> Vec<Protected> {
    let mut found: Vec<Protected> = Vec::new();
    for (name, i) in given.iter().chain(all) {
        let rules = p.proxied(name);
        if rules.is_empty() || i.kind == "value" || i.value.is_empty() {
            continue;
        }
        let at = found.iter().position(|s| s.value == i.value).unwrap_or_else(|| {
            let placeholder = format!("{PLACEHOLDER}{}", uuid::Uuid::new_v4().simple());
            found.push(Protected { name: name.clone(), placeholder, to: Vec::new(), value: i.value.clone() });
            found.len() - 1
        });
        for r in rules {
            for h in &r.hosts {
                let t = Target { host: h.to_lowercase(), url: r.url };
                if !found[at].to.contains(&t) {
                    found[at].to.push(t);
                }
            }
        }
    }
    // Longest first, so a value containing another is replaced whole.
    found.sort_by_key(|s| std::cmp::Reverse(s.value.len()));
    let mut used = vec![false; found.len()];
    for i in given.values_mut() {
        for (s, used) in found.iter().zip(&mut used) {
            // A short value would match ordinary text inside others.
            if i.value == s.value || (s.value.len() >= 8 && i.value.contains(&s.value)) {
                i.value = i.value.replace(&s.value, &s.placeholder);
                *used = true;
            }
        }
    }
    let mut used = used.into_iter();
    found.retain(|_| used.next() == Some(true));
    found
}

impl Protected {
    /// A database's password, which goes to no host over HTTPS.
    pub fn password(name: &str, value: &str) -> Protected {
        let placeholder = format!("{PLACEHOLDER}{}", uuid::Uuid::new_v4().simple());
        Protected { name: name.into(), placeholder, to: Vec::new(), value: value.into() }
    }
    pub fn value(&self) -> &str {
        &self.value
    }
    pub fn item(&self) -> Item {
        Item { value: self.value.clone(), from: "proxy".into(), kind: "proxy".into() }
    }
    pub fn hosts(&self) -> String {
        let mut h: Vec<&str> = self.to.iter().map(|t| t.host.as_str()).collect();
        h.dedup();
        h.join(", ")
    }
    /// The targets `host:port` matches.
    pub fn target(&self, host: &str, port: u16) -> Option<Target> {
        let mut hits = self.to.iter().filter(|t| matches(&t.host, host, port));
        let first = hits.next()?;
        Some(Target { host: host.into(), url: first.url || hits.any(|t| t.url) })
    }

    /// `value` of the header `name` with the placeholder replaced, if it is there as a credential:
    /// anywhere in `Authorization` (Basic included), or as the whole value of another header.
    pub fn in_header(&self, name: &str, value: &[u8]) -> Option<Vec<u8>> {
        let text = std::str::from_utf8(value).ok()?;
        if name == "authorization" {
            if let Some((scheme, b)) = text.split_once(' ')
                && scheme.eq_ignore_ascii_case("basic")
            {
                let plain = String::from_utf8(STANDARD.decode(b.trim()).ok()?).ok()?;
                let real = plain.contains(&self.placeholder).then(|| plain.replace(&self.placeholder, &self.value))?;
                return Some(format!("{scheme} {}", STANDARD.encode(real)).into_bytes());
            }
            return text.contains(&self.placeholder).then(|| text.replace(&self.placeholder, &self.value).into_bytes());
        }
        (text.trim() == self.placeholder && !NOT_CREDENTIALS.contains(&name)).then(|| self.value.clone().into_bytes())
    }

    /// The path and query with the placeholder replaced, percent-encoded.
    pub fn in_url(&self, url: &str) -> Option<String> {
        url.contains(&self.placeholder).then(|| url.replace(&self.placeholder, &percent(&self.value)))
    }
}

fn percent(v: &str) -> String {
    v.bytes()
        .map(|c| {
            if c.is_ascii_alphanumeric() || b"-_.~".contains(&c) {
                (c as char).to_string()
            } else {
                format!("%{c:02X}")
            }
        })
        .collect()
}

/// `api.example.com`, `*.example.com` (its subdomains) or either with `:port`; 443 without one.
fn matches(pattern: &str, host: &str, port: u16) -> bool {
    let (name, p) = split_port(pattern);
    let host = host.trim_end_matches('.');
    p == port
        && match name.strip_prefix("*.") {
            Some(base) => host.strip_suffix(base).is_some_and(|h| h.len() > 1 && h.ends_with('.')),
            None => host == name,
        }
}

fn split_port(pattern: &str) -> (&str, u16) {
    pattern.rsplit_once(':').and_then(|(n, p)| Some((n, p.parse().ok()?))).unwrap_or((pattern, 443))
}

/// The DNS name a listed host is under, or why it can't be listed: an address has no name to
/// check a certificate against, and `*` or `*.com` would let the value go anywhere.
pub(super) fn dns_name(pattern: &str) -> Result<&str, String> {
    let (name, _) = split_port(pattern);
    let base = name.strip_prefix("*.").unwrap_or(name);
    let ok = !base.is_empty()
        && base.split('.').all(|l| !l.is_empty() && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-'))
        && base.parse::<std::net::IpAddr>().is_err()
        && (base == name || base.contains('.'));
    if ok {
        Ok(base)
    } else {
        Err(format!("`{pattern}` isn't a host agents.proxy can list: write api.example.com or *.example.com"))
    }
}

//! Which env file a script writes at a place in it, and the folder that file is in.

use std::collections::BTreeSet;

use super::script::Script;
use super::text::{Lang, Lit, close, rx};

pub(super) const ENV_FILE: &str = r"((?:[\w.{}@-]*/)*)\.env(?:\.[\w{}-]+)*\b";

impl Script {
    /// The env file written at `at`, as a path template.
    pub(super) fn file_path(&self, at: usize) -> Option<String> {
        let files = self.files();
        let line = |p: usize| {
            (self.t[..p].rfind('\n').map_or(0, |i| i + 1), self.t[p..].find('\n').map_or(self.t.len(), |i| p + i))
        };
        let (from, to) = line(at);
        let on = |a: usize, b: usize| files.iter().find(|f| (a..b).contains(&f.0)).map(|f| f.1.clone());
        if self.lang == Lang::Shell {
            // `> file` on the line, a here-document into it, or a block that goes to it.
            let redirect = rx(r#">{1,2}\s*["']?([\w./{}@-]+)"#);
            let to_file =
                |l: &str| redirect.captures_iter(l).map(|c| c[1].to_string()).find(|p| !p.starts_with("/dev"));
            if let Some(f) = to_file(&self.t[from..to]) {
                return Some(f);
            }
            for c in rx(r#"(?m)^.*<<-?\s*["']?(\w+)["']?.*$"#).captures_iter(&self.t) {
                let m = c.get(0).unwrap();
                let end = rx(&format!(r"(?m)^\s*{}\s*$", &c[1]))
                    .find_at(&self.t, m.end())
                    .map_or(self.t.len(), |e| e.start());
                if (m.end()..end).contains(&at) {
                    return to_file(m.as_str());
                }
            }
            let line_end = |p: usize| self.t[p..].find('\n').map_or(self.t.len(), |i| p + i);
            let opening = rx(r"(?m)^\s*([({])\s*$");
            let block = opening.captures_iter(&self.t).filter_map(|c| {
                let open = c.get(1)?.start();
                close(&self.t, open).filter(|end| open < at && at < *end)
            });
            if let Some(f) = block.min().and_then(|end| to_file(&self.t[end..line_end(end)])) {
                return Some(f);
            }
            // The `done` of the loop it is in.
            let mut depth = 0;
            for l in self.t[to..].lines() {
                let l = l.trim_start();
                if rx(r"^(for|while|until)\b").is_match(l) {
                    depth += 1;
                } else if rx(r"^done\b").is_match(l) {
                    if depth == 0 {
                        return to_file(l);
                    }
                    depth -= 1;
                }
            }
            return None;
        }
        if let Some(f) = on(from, to) {
            return Some(f);
        }
        if self.lang == Lang::Python {
            // `with open(file) as f:` around it.
            let indent = |l: &str| l.len() - l.trim_start().len();
            let mine = indent(&self.t[from..to]);
            for c in rx(r"(?m)^([ \t]*)with\s[^\n]*\n").captures_iter(&self.t) {
                let m = c.get(0).unwrap();
                if c[1].len() < mine
                    && m.end() <= at
                    && self.dedent(m.end(), c[1].len()) > at
                    && let Some(f) = on(m.start(), m.end())
                {
                    return Some(f);
                }
            }
        }
        // In the arguments of a call that names the file, or in a variable that such a call takes.
        let call = rx(r"\b[\w.]+(\()");
        let calls: Vec<(usize, usize)> = call
            .captures_iter(&self.t)
            .filter_map(|c| Some((c.get(0)?.start(), close(&self.t, c.get(1)?.start())?)))
            .collect();
        // The innermost call first.
        let mut around: Vec<_> = calls.iter().filter(|(a, b)| *a <= at && at < *b).collect();
        around.sort_by_key(|(a, b)| b - a);
        if let Some(f) = around.into_iter().find_map(|(a, b)| on(*a, *b)) {
            return Some(f);
        }
        let mut holders: Vec<String> = Vec::new();
        for c in rx(r"\b([A-Za-z_]\w*)\s*(?::[^=\n]+)?=\s*(?:await\s+)?[\w.]*([\[({])").captures_iter(&self.t) {
            let o = c.get(2).unwrap().start();
            if o < at && close(&self.t, o).is_some_and(|e| e > at) {
                holders.push(c[1].to_string());
            }
        }
        for c in
            rx(r"\b([A-Za-z_]\w*)(?:\[|\.(?:append|push|write|update|set|extend)\()").captures_iter(&self.t[from..to])
        {
            holders.push(c[1].to_string());
        }
        for h in holders {
            let word = rx(&format!(r"\b{}\b", regex::escape(&h)));
            let mut uses = calls.iter().filter(|(a, b)| word.is_match(&self.t[*a..*b])).map(|(a, _)| line(*a));
            if let Some(f) = uses.find_map(|(a, b)| on(a, b)) {
                return Some(f);
            }
        }
        None
    }

    /// Every env file the script names, directly or through a variable.
    fn files(&self) -> Vec<(usize, String)> {
        let mut out: Vec<(usize, String)> = Vec::new();
        let own = |t: &str, m: &regex::Match| {
            !t[..m.start()]
                .chars()
                .next_back()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | ')' | ']' | '.'))
        };
        let file = rx(ENV_FILE);
        for m in file.find_iter(&self.t).filter(|m| own(&self.t, m)) {
            out.push((m.start(), m.as_str().to_string()));
        }
        for (at, name, v) in &self.strings {
            if file.find(v).is_some_and(|m| own(v, &m) && m.end() == v.len()) {
                for m in rx(&format!(r"\b{}\b", regex::escape(name))).find_iter(&self.t).filter(|m| m.start() > *at) {
                    out.push((m.start(), v.clone()));
                }
            }
        }
        // `for path, names in FILES.items()`: the loop's variable is the file.
        for l in &self.loops {
            let Some(lit) = self.literal(&l.over, l.at).or_else(|| Lit::parse(&l.over)) else { continue };
            let rows = lit.rows(l.pairs);
            for (i, v) in l.vars.iter().enumerate() {
                let one = |r: &Vec<Lit>| r.get(i).and_then(|x| x.field("")).is_some_and(|x| file.is_match(&x));
                if !rows.is_empty() && rows.iter().all(one) {
                    for m in rx(&format!(r"\b{}\b", regex::escape(v))).find_iter(&self.t).filter(|m| m.start() > l.at) {
                        out.push((m.start(), format!("{{{v}}}")));
                    }
                }
            }
        }
        out.sort();
        out
    }

    /// The file, when the script writes to one folder only.
    pub(super) fn only_file(&self) -> Option<String> {
        let files = self.files();
        let folders: BTreeSet<Option<String>> = files.iter().map(|f| folder(&self.resolve(&f.1, f.0, &[]))).collect();
        (folders.len() == 1).then(|| files[0].1.clone())
    }
}

/// The folder of an env file, from the repository's root; `None` when a variable decides it.
pub(super) fn folder(path: &str) -> Option<String> {
    // The root under any name: `$ROOT/web/.env`, `{__dirname}/../web/.env`.
    let p = rx(r"^\{\w+\}/").replace(path, "").into_owned();
    let mut p = p.as_str();
    while let Some(rest) = p.strip_prefix("./").or_else(|| p.strip_prefix("../")) {
        p = rest;
    }
    let dir = p.rsplit_once('/').map_or("", |(d, _)| d);
    let unknown = dir.contains('{') || (p.starts_with('{') && p.ends_with('}'));
    (!unknown && !dir.starts_with('/')).then(|| dir.to_string())
}

//! Which workflows a pull request with this change starts: their `on:` events, branch filters
//! and path filters.

use serde_yaml_ng::Value as Y;

use super::expr::scalar;

/// A pattern in GitHub's own syntax for branches and paths. `**` crosses folders wherever it
/// stands (`**.js` is every .js file), and `?` and `+` repeat the character before them.
pub(super) fn glob(p: &str) -> Option<regex::Regex> {
    let mut re = String::from("^");
    let mut rest = p;
    while let Some(c) = rest.chars().next() {
        let mut n = c.len_utf8();
        match c {
            '*' if rest.starts_with("**/") => {
                re.push_str("(?:.*/)?");
                n = 3;
            }
            '*' if rest.starts_with("**") => {
                re.push_str(".*");
                n = 2;
            }
            '*' => re.push_str("[^/]*"),
            '?' | '+' if re.len() > 1 => re.push(c),
            '[' => {
                let end = rest.find(']')?;
                re.push_str(&rest[..=end]);
                n = end + 1;
            }
            '\\' => {
                let next = rest[1..].chars().next()?;
                re.push_str(&regex::escape(&next.to_string()));
                n += next.len_utf8();
            }
            _ => re.push_str(&regex::escape(&c.to_string())),
        }
        rest = &rest[n..];
    }
    re.push('$');
    regex::Regex::new(&re).ok()
}

/// Whether `file` passes a list of patterns, `!` excluding: the last matching pattern decides.
fn matches(patterns: &[String], file: &str) -> bool {
    let mut hit = false;
    for p in patterns {
        let (neg, p) = match p.strip_prefix('!') {
            Some(p) => (true, p),
            None => (false, p.as_str()),
        };
        if glob(p).is_some_and(|g| g.is_match(file)) {
            hit = !neg;
        }
    }
    hit
}

pub(super) fn strings(v: Option<&Y>) -> Option<Vec<String>> {
    match v? {
        Y::Sequence(s) => Some(s.iter().filter_map(scalar).collect()),
        x => scalar(x).map(|s| vec![s]),
    }
}

/// Ok when a pull request with these changed files starts the workflow; Err with why not.
/// Whether a branch filter (`branches` / `branches-ignore`) lets `branch` through.
fn branch_ok(c: Option<&Y>, branch: &str) -> bool {
    let pat = |p: &str| glob(p).is_some_and(|g| g.is_match(branch));
    if let Some(b) = strings(c.and_then(|c| c.get("branches"))) {
        return matches_with(&b, pat);
    }
    if let Some(b) = strings(c.and_then(|c| c.get("branches-ignore"))) {
        return !b.iter().any(|p| pat(p));
    }
    true
}

fn matches_with(patterns: &[String], pat: impl Fn(&str) -> bool) -> bool {
    let mut hit = false;
    for p in patterns {
        match p.strip_prefix('!') {
            Some(p) if pat(p) => hit = false,
            None if pat(p) => hit = true,
            _ => {}
        }
    }
    hit
}

/// Ok when a pull request from `branch` into `base` with these changed files starts the
/// workflow; Err with why not.
pub(super) fn started(on: Option<&Y>, changed: &[String], branch: &str, base: &str) -> Result<(), String> {
    let Some(on) = on else { return Err("it has no `on:`".into()) };
    let names: Vec<String> = match on {
        Y::Mapping(m) => m.keys().filter_map(scalar).collect(),
        x => strings(Some(x)).unwrap_or_default(),
    };
    let cfg = |k: &str| on.as_mapping().and_then(|m| m.get(k));
    let paths = |c: Option<&Y>| -> Result<(), String> {
        if let Some(p) = strings(c.and_then(|c| c.get("paths")))
            && !changed.iter().any(|f| matches(&p, f))
        {
            return Err(format!("no changed file is in its paths ({})", p.join(", ")));
        }
        if let Some(p) = strings(c.and_then(|c| c.get("paths-ignore")))
            && changed.iter().all(|f| p.iter().any(|x| glob(x).is_some_and(|g| g.is_match(f))))
        {
            return Err(format!("every changed file is in its paths-ignore ({})", p.join(", ")));
        }
        Ok(())
    };
    let mut why = None;
    for k in ["pull_request", "pull_request_target"] {
        if names.iter().any(|n| n == k) {
            let c = cfg(k);
            // By default a pull request's run starts when it's opened, pushed to or reopened.
            if let Some(t) = strings(c.and_then(|c| c.get("types")))
                && !t.iter().any(|x| matches!(x.as_str(), "opened" | "synchronize" | "reopened"))
            {
                why = Some(format!("runs when a pull request is {}", t.join(", ")));
                continue;
            }
            if !branch_ok(c, base) {
                why = Some(format!("runs on pull requests into other branches than {base}"));
                continue;
            }
            return paths(c);
        }
    }
    if names.iter().any(|n| n == "push") {
        let c = cfg("push");
        let tags_only = c.is_some_and(|c| {
            c.get("tags").is_some() && c.get("branches").is_none() && c.get("branches-ignore").is_none()
        });
        if tags_only {
            return Err("runs on tags".into());
        }
        if !branch_ok(c, branch) {
            return Err(format!(
                "runs on pushes to {}",
                strings(c.and_then(|c| c.get("branches"))).unwrap_or_default().join(", ")
            ));
        }
        return paths(c);
    }
    if let Some(w) = why {
        return Err(w);
    }
    Err(format!(
        "runs on {}",
        if names.is_empty() { "nothing a pull request starts".to_string() } else { names.join(", ") }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::verify::yaml as y;

    #[test]
    fn triggers_and_paths() {
        let changed = vec!["src/a.py".to_string(), "docs/x.md".to_string()];
        let on = |s: &str| started(Some(&y(s)), &changed, "fix-1", "main");
        assert!(on("pull_request").is_ok());
        assert!(on("[push, pull_request]").is_ok());
        assert!(on("push").is_ok());
        assert!(on("{push: {branches: [main]}}").is_err());
        assert!(on("{push: {branches: ['**']}}").is_ok());
        assert!(on("{push: {tags: ['v*']}}").is_err());
        assert!(on("{pull_request: {paths: ['src/**']}}").is_ok());
        assert!(on("{pull_request: {paths: ['rust/**']}}").is_err());
        assert!(on("{pull_request: {paths: ['src/**', '!src/*.py']}}").is_err());
        assert!(on("{pull_request: {paths: ['**.py']}}").is_ok(), "`**` crosses folders wherever it stands");
        assert!(on("{pull_request: {paths: ['*.py']}}").is_err());
        assert!(on("{pull_request: {paths: ['**/*.pyi?']}}").is_ok(), "`?` makes the i optional");
        assert!(on("{pull_request: {paths: ['/src/**']}}").is_err());
        assert!(on("{pull_request: {paths-ignore: ['docs/**']}}").is_ok());
        assert!(
            started(
                Some(&y("{pull_request: {paths-ignore: ['docs/**', '**.md']}}")),
                &["docs/x.md".to_string()],
                "fix-1",
                "main"
            )
            .is_err()
        );
        assert!(on("{push: {branches: [main, 'v[0-9]*']}}").is_err());
        assert!(on("{push: {branches-ignore: [main]}}").is_ok());
        assert!(on("{pull_request: {types: [labeled]}}").is_err());
        assert!(on("{pull_request: {types: [opened, synchronize, labeled]}}").is_ok());
        assert!(on("{pull_request: {branches: [release]}}").is_err());
        assert!(on("{schedule: [{cron: '0 0 * * *'}]}").is_err());
    }
}

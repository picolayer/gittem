//! Whether a command line is known to run a test: its runner, the files, packages and ids it names,
//! and its name filters. A filter that can't be read, or an option that runs nothing, is a no: the
//! answer is for what is said before a run, where a guess is worse than nothing.

use std::path::{Component, Path};

use regex::Regex;

use super::{Flaky, js_files};

/// `root` is the top of the code the tests run in, and `cwd` the folder in it they run from.
pub fn selects(cmd: &str, root: &Path, cwd: &str, test: &Flaky) -> bool {
    crate::text::steps(cmd).iter().any(|c| {
        let words: Vec<&str> = c.words.iter().map(String::as_str).collect();
        let words = crate::text::peel(&words, c.background).rest;
        let Some(w) = crate::context_cli::test_runner(&words) else { return false };
        const NOTHING: &[&str] = &[
            "--version",
            "-V",
            "-VV",
            "--help",
            "-h",
            "--collect-only",
            "--co",
            "--list",
            "-list",
            "--no-run",
            "--fixtures",
        ];
        if w.iter().any(|a| NOTHING.contains(a)) {
            return false;
        }
        match w[0].rsplit('/').next().unwrap_or(w[0]) {
            "pytest" | "py.test" => pytest(&w[1..], cwd, &test.id),
            "go" => go(w, root, cwd, &test.id),
            "cargo" => cargo(w, cwd, &test.id),
            "vitest" | "jest" | "npm" | "pnpm" | "yarn" | "bun" => js(w, cwd, test),
            _ => false,
        }
    })
}

/// `web/./src/../a` as `web/a`, from `cwd`.
fn path(cwd: &str, p: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for c in Path::new(cwd).join(p).components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    out.join("/")
}

fn within(file: &str, dir: &str) -> bool {
    dir.is_empty() || file.strip_prefix(dir).is_some_and(|r| r.is_empty() || r.starts_with('/'))
}

/// An option's name and value: `-k x`, `-kx`, `--opt x`, `--opt=x`. `i` moves past the value.
fn option<'a>(w: &[&'a str], i: &mut usize, valued: &[&str]) -> (&'a str, Option<&'a str>) {
    let a = w[*i];
    if let Some((k, v)) = a.split_once('=').filter(|(k, _)| k.starts_with('-')) {
        return (k, Some(v));
    }
    if valued.contains(&a) {
        *i += 1;
        return (a, w.get(*i).copied());
    }
    // `-ktest_log`
    if !a.starts_with("--") && a.len() > 2 && a.is_char_boundary(2) && valued.contains(&&a[..2]) {
        return (&a[..2], Some(&a[2..]));
    }
    (a, None)
}

fn pytest(w: &[&str], cwd: &str, id: &str) -> bool {
    const VALUED: &[&str] = &[
        "-k",
        "-m",
        "-p",
        "-c",
        "-o",
        "-n",
        "-W",
        "-r",
        "--rootdir",
        "--tb",
        "--junitxml",
        "--junit-xml",
        "--cov",
        "--cov-report",
        "--cov-config",
        "--durations",
        "--timeout",
        "--basetemp",
        "--confcutdir",
        "--dist",
        "--maxfail",
        "--log-level",
        "--log-cli-level",
        "--color",
        "--import-mode",
        "--ignore",
        "--ignore-glob",
        "--deselect",
        "--reruns",
        "--capture",
        "--show-capture",
        "--numprocesses",
        "--verbosity",
    ];
    let Some((file, _)) = id.split_once("::").filter(|(f, _)| f.ends_with(".py")) else { return false };
    // One case of a parametrized test, or all of them: `test_log` runs `test_log[a]`.
    let covers = |sel: &str, id: &str| {
        id.strip_prefix(sel).is_some_and(|r| r.is_empty() || r.starts_with("::") || r.starts_with('['))
    };
    let picked = |s: &str| {
        let (f, rest) = s.split_once("::").map_or((s, None), |(f, r)| (f, Some(r)));
        let f = path(cwd, f);
        match rest {
            Some(r) => {
                let sel = format!("{f}::{r}");
                covers(&sel, id) || (sel.contains('[') && covers(id, &sel))
            }
            None => within(file, &f),
        }
    };
    let mut named: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < w.len() {
        let (k, v) = option(w, &mut i, VALUED);
        i += 1;
        match k {
            "-k" => {
                let name = id.rsplit_once('/').map_or(id, |(_, n)| n).to_lowercase();
                if !v.and_then(|v| keyword(v, &name)).unwrap_or(false) {
                    return false;
                }
            }
            "-m" | "--lf" | "--last-failed" | "--sw" | "--stepwise" | "--ignore-glob" | "--pyargs" => return false,
            "--deselect" | "--ignore" if v.is_none_or(picked) => return false,
            _ if k.starts_with('-') => {}
            _ => named.push(k),
        }
    }
    if named.is_empty() { within(file, cwd) } else { named.into_iter().any(picked) }
}

/// Whether pytest's `-k` expression matches a name in lower case. None: it can't be read.
fn keyword(expr: &str, name: &str) -> Option<bool> {
    let spaced = expr.replace('(', " ( ").replace(')', " ) ").to_lowercase();
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut at = 0;
    let v = either(&words, &mut at, name)?;
    return (at == words.len()).then_some(v);

    fn either(w: &[&str], at: &mut usize, name: &str) -> Option<bool> {
        let mut v = both(w, at, name)?;
        while w.get(*at) == Some(&"or") {
            *at += 1;
            v |= both(w, at, name)?;
        }
        Some(v)
    }
    fn both(w: &[&str], at: &mut usize, name: &str) -> Option<bool> {
        let mut v = one(w, at, name)?;
        while w.get(*at) == Some(&"and") {
            *at += 1;
            v &= one(w, at, name)?;
        }
        Some(v)
    }
    fn one(w: &[&str], at: &mut usize, name: &str) -> Option<bool> {
        let word = *w.get(*at)?;
        *at += 1;
        match word {
            "not" => Some(!one(w, at, name)?),
            "(" => {
                let v = either(w, at, name)?;
                *at += 1;
                (w.get(*at - 1) == Some(&")")).then_some(v)
            }
            ")" | "and" | "or" => None,
            _ => Some(name.contains(word)),
        }
    }
}

/// `example.com/shop/cart.TestAdd`: its package and its name.
fn go(w: &[&str], root: &Path, cwd: &str, id: &str) -> bool {
    const VALUED: &[&str] = &[
        "-run",
        "-skip",
        "-count",
        "-timeout",
        "-p",
        "-parallel",
        "-tags",
        "-coverprofile",
        "-covermode",
        "-coverpkg",
        "-cpu",
        "-bench",
        "-benchtime",
        "-o",
        "-exec",
        "-C",
        "-mod",
        "-shuffle",
        "-ldflags",
        "-gcflags",
        "-vet",
    ];
    if id.contains("::") || id.contains(" > ") {
        return false;
    }
    let slash = id.rfind('/').map_or(0, |i| i + 1);
    let Some((pkg, name)) = id[slash..].split_once('.').and_then(|_| id.rsplit_once('.')) else { return false };
    let (mut cwd, mut packages) = (cwd.to_string(), Vec::new());
    let w = after_test(w);
    let mut i = 0;
    while i < w.len() {
        let (k, v) = option(&w, &mut i, VALUED);
        i += 1;
        // A pattern's first part is for the test, the others for its subtests.
        let matches = |v: Option<&str>| {
            let first = v?.split('/').next()?;
            Regex::new(first).ok().map(|r| r.is_match(name))
        };
        match k {
            "-run" | "--run" if matches(v) != Some(true) => return false,
            "-skip" | "--skip" if v.is_none_or(|v| !v.contains('/')) && matches(v) != Some(false) => return false,
            "-C" => cwd = path(&cwd, v.unwrap_or("")),
            "-args" | "--args" => break,
            _ if k.starts_with('-') => {}
            _ => packages.push(k),
        }
    }
    // The folder of the module whose path the package starts with.
    let mut module = Some(Path::new(&cwd));
    let dir = loop {
        let Some(d) = module else { return false };
        let text = std::fs::read_to_string(root.join(d).join("go.mod")).unwrap_or_default();
        if let Some(m) = text.lines().find_map(|l| l.trim().strip_prefix("module ")) {
            let Some(rest) = pkg.strip_prefix(m.trim()) else { return false };
            break path(&d.to_string_lossy(), rest.trim_start_matches('/'));
        }
        module = d.parent();
    };
    let picks = |p: &&str| {
        let (p, below) = match p.strip_suffix("...") {
            Some(p) => (p.trim_end_matches('/'), true),
            None => (*p, false),
        };
        let (of, at) = if p.starts_with('.') { (dir.as_str(), path(&cwd, p)) } else { (pkg, p.to_string()) };
        of == at || below && within(of, &at)
    };
    if packages.is_empty() { dir == cwd } else { packages.iter().any(picks) }
}

/// `gm::text::tests::reads`: the binary its tests are in, and its path there.
fn cargo(w: &[&str], cwd: &str, id: &str) -> bool {
    const VALUED: &[&str] = &[
        "-p",
        "--package",
        "--manifest-path",
        "-F",
        "--features",
        "--test",
        "--bin",
        "--bench",
        "--example",
        "--target",
        "--profile",
        "-j",
        "--jobs",
        "--exclude",
        "--color",
        "--target-dir",
        "--message-format",
        "-E",
        "--config",
        "-Z",
        "--test-threads",
        "--retries",
        "--skip",
        "--partition",
    ];
    let Some((bin, name)) = id.split_once("::").filter(|(f, _)| !f.ends_with(".py")) else { return false };
    let is_bin = |v: Option<&str>| v.is_some_and(|v| v.replace('-', "_") == bin.replace('-', "_"));
    let (mut filters, mut exact, mut theirs) = (Vec::new(), false, false);
    // Packages and binaries asked for: a package's own binary has its name.
    let (mut packages, mut bins) = (Vec::new(), Vec::new());
    let w = after_test(w);
    let mut i = 0;
    while i < w.len() {
        let (k, v) = option(&w, &mut i, VALUED);
        i += 1;
        match k {
            "--" => theirs = true,
            "--exact" => exact = true,
            "--ignored" | "-E" | "--doc" | "--bench" | "--example" | "--partition" | "--manifest-path" => return false,
            "--skip" if v.is_none_or(|v| name.contains(v)) => return false,
            "--exclude" if is_bin(v) => return false,
            "-p" | "--package" => packages.push(is_bin(v)),
            "--test" | "--bin" => bins.push(is_bin(v)),
            _ if k.starts_with(['-', '+']) => {}
            _ if theirs || filters.is_empty() => filters.push(k),
            _ => {}
        }
    }
    let asked = [&bins, &packages].into_iter().find(|x| !x.is_empty()).map(|x| x.contains(&true));
    let named = |f: &&str| if exact { name == *f } else { name.contains(*f) };
    match asked {
        Some(false) => false,
        _ if !filters.is_empty() => filters.iter().any(named),
        Some(true) => true,
        // In a package's folder, only that one.
        None => cwd.is_empty() || is_bin(cwd.rsplit('/').next()),
    }
}

/// The arguments of `go test`, `cargo test` and `cargo nextest run`, without the subcommand.
fn after_test<'a>(w: &[&'a str]) -> Vec<&'a str> {
    let at = w.iter().position(|a| matches!(*a, "test" | "nextest" | "t")).unwrap_or(0);
    let run = usize::from(w[at] == "nextest" && w.get(at + 1) == Some(&"run"));
    w[1..at.max(1)].iter().chain(&w[at + 1 + run..]).copied().collect()
}

fn js(w: &[&str], cwd: &str, test: &Flaky) -> bool {
    let Some(file) = test.file().filter(|f| !f.ends_with(".py")) else { return false };
    // A package's script gets what follows `--`, or its name for those that need none.
    let runner = matches!(w[0].rsplit('/').next(), Some("vitest" | "jest"));
    let args: Vec<&str> = if runner {
        w[1..].to_vec()
    } else {
        let at =
            w.iter().position(|a| *a == "--").or_else(|| w.iter().position(|a| a.starts_with("test") || *a == "t"));
        w[at.map_or(w.len(), |i| i + 1)..].to_vec()
    };
    if args.first() == Some(&"list") || args.contains(&"--changed") || args.contains(&"--onlyChanged") {
        return false;
    }
    let mut i = 0;
    while i < args.len() {
        let (k, v) = option(&args, &mut i, &["-t", "--testNamePattern", "--exclude"]);
        i += 1;
        match k {
            "-t" | "--testNamePattern" => {
                let name = test.id.split(" > ").skip(1).collect::<Vec<_>>().join(" ");
                if !v.and_then(|v| Regex::new(v).ok()).is_some_and(|r| r.is_match(&name)) {
                    return false;
                }
            }
            "--exclude" => return false,
            _ => {}
        }
    }
    within(file, cwd) && js_files(&args).is_none_or(|sel| sel.iter().any(|s| file.contains(s.trim_start_matches("./"))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(cmd: &str, cwd: &str, id: &str) -> bool {
        let root = std::env::temp_dir().join(format!("gm-selects-{}", uuid::Uuid::new_v4().simple()));
        std::fs::create_dir_all(root.join("svc")).unwrap();
        std::fs::write(root.join("svc/go.mod"), "module example.com/shop\n\ngo 1.24\n").unwrap();
        let test = Flaky { id: id.into(), fails: 1, passes: 1, last_fail: 0, last_pass: 0 };
        let out = selects(cmd, &root, cwd, &test);
        std::fs::remove_dir_all(&root).unwrap();
        out
    }

    #[test]
    fn a_pytest_command_runs_what_it_selects() {
        let id = "tests/test_plants.py::test_log";
        for yes in [
            "pytest",
            "uv run pytest -x -q",
            "pytest tests/test_plants.py::test_log",
            "pytest 'tests/test_plants.py::test_log[a]'",
            "python3 -m pytest ./tests --tb short",
            "pytest -k log",
            "pytest -k 'log and not sow'",
            "pytest --maxfail=1 tests/test_plants.py",
        ] {
            assert!(runs(yes, "", id), "{yes}");
        }
        for no in [
            "pytest tests/test_plants.py::test_sow",
            "pytest tests/test_plants.py::test_logs",
            "pytest -k other",
            "pytest -k 'sow and not log'",
            "pytest -k 'log and ('",
            "pytest -m slow",
            "pytest --collect-only -q",
            "pytest --version",
            "pytest --help",
            "pytest tests/other_test.py",
            "pytest --deselect tests/test_plants.py::test_log",
            "pytest --ignore=tests",
            "pytest --lf",
            "go test ./...",
            "cargo test",
        ] {
            assert!(!runs(no, "", id), "{no}");
        }
        assert!(runs("pytest test_plants.py", "tests", id) && !runs("pytest", "web", id));
        // Every case, and one of them.
        let case = "tests/test_plants.py::TestBeds::test_log[a]";
        assert!(runs("pytest tests/test_plants.py::TestBeds::test_log", "", case));
        assert!(!runs("pytest tests/test_plants.py::TestBeds::test_log[b]", "", case));
    }

    #[test]
    fn a_go_command_runs_its_packages_and_names() {
        let id = "example.com/shop/cart.TestAdd";
        for yes in ["go test ./...", "go test ./cart", "go test -run TestA ./cart/...", "go test example.com/shop/cart"]
        {
            assert!(runs(yes, "svc", id), "{yes}");
        }
        assert!(runs("cd svc && go test ./... -run '^TestAdd$/empty'", "svc", id));
        for no in [
            "go test",
            "go test ./tax",
            "go test -run TestTax ./...",
            "go test -skip TestAdd ./...",
            "go test -list . ./...",
        ] {
            assert!(!runs(no, "svc", id), "{no}");
        }
        assert!(runs("go test", "svc/cart", id) && !runs("go test ./...", "", id));
    }

    #[test]
    fn a_cargo_command_runs_its_package_and_filter() {
        let id = "shop::cart::tests::adds";
        for yes in [
            "cargo test",
            "cargo test -p shop",
            "cargo test adds",
            "cargo test -p shop --bin shop -- cart:: tax::",
            "cargo nextest run adds",
        ] {
            assert!(runs(yes, "", id), "{yes}");
        }
        for no in [
            "cargo test -p tax",
            "cargo test tax",
            "cargo test --test api",
            "cargo test -- --exact adds",
            "cargo test -- --skip cart",
            "cargo test -- --list",
            "cargo test --no-run",
            "cargo nextest run -E 'test(adds)'",
        ] {
            assert!(!runs(no, "", id), "{no}");
        }
    }

    #[test]
    fn a_js_command_runs_its_files_and_names() {
        let id = "web/src/plant.test.ts > label > says how many leaves";
        for yes in [
            "npx vitest run",
            "npx vitest run src/plant",
            "pnpm test",
            "npx jest -t 'label says'",
            "npm test -- src/plant",
        ] {
            assert!(runs(yes, "web", id), "{yes}");
        }
        for no in [
            "npx vitest run src/bed",
            "npx jest -t sow",
            "npm test -- -t sow",
            "npx vitest --version",
            "npx vitest list",
        ] {
            assert!(!runs(no, "web", id), "{no}");
        }
        assert!(!runs("npx vitest run", "api", id));
    }
}

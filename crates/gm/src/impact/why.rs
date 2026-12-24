//! Explaining a selection: each test's reason chain (changed symbol → user → test), the most
//! relevant tests first with a command that runs just them, and what the selection costs.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use serde::Serialize;

use super::commands::{Packages, Planned, commands_for};
use super::hunks::prose_lines;
use super::reach::{Owner, owner_of};
use super::{ChangedFile, Link, rules};
use crate::index::CodeIndex;

/// The most relevant tests, with a command that runs just them.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Shortlist {
    pub tests: Vec<ShortTest>,
    /// Runs the shortlist (one command per runner).
    pub commands: Vec<String>,
    /// Selected test files left out of it.
    pub more: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShortTest {
    pub path: String,
    /// pytest node ids, when only some of the file's tests use the change.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub ids: Vec<String>,
    pub why: String,
}

/// What the selection costs to run, beside the whole suite: test files, and test cases counted
/// in them (`def test_…`, `it(…)`, `[Fact]`, `func Test…`, `#[test]`).
#[derive(Debug, Clone, Default, Serialize)]
pub struct Estimate {
    pub files: usize,
    pub tests: usize,
    pub suite_files: usize,
    pub suite_tests: usize,
    /// Share of the suite's test cases, in percent.
    pub percent: f64,
    /// About how long the selection takes, in seconds: its tests at the time per test of the runs
    /// gittem recorded here. None before any run said how long it took.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// What that rests on: `from 12 recorded runs, 40 ms per test`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seconds_from: Option<String>,
}

fn ident(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$')
}

/// A test's reason chain, from the changed file to it: `a.py:compute → b.py:checkout → test_b.py`.
pub(super) fn chain(links: &HashMap<String, Link>, changed: &BTreeSet<&str>, path: &str) -> String {
    let mut hops: Vec<&Link> = Vec::new();
    let mut cur = path;
    let mut seen: BTreeSet<&str> = BTreeSet::from([path]);
    while let Some(l) = links.get(cur) {
        hops.push(l);
        if changed.contains(l.from.as_str()) || !seen.insert(l.from.as_str()) || hops.len() > 12 {
            break;
        }
        cur = &l.from;
    }
    if hops.is_empty() {
        return String::new();
    }
    // Each hop: the file, and what the next one uses of it. A name reads `file:name`, a contract
    // `file (graphql:x …)`; a mention or a test's name describes the next file instead.
    let mut out = String::new();
    let mut note: Option<&str> = None;
    for l in hops.iter().rev() {
        if !out.is_empty() {
            out.push_str(" → ");
        }
        out.push_str(&l.from);
        if let Some(n) = note.take() {
            out.push_str(&format!(" ({n})"));
        }
        if ident(&l.uses) {
            out.push_str(&format!(":{}", l.uses));
        } else if l.uses.starts_with("graphql:") || l.uses.starts_with("http:") || l.uses.starts_with("generated") {
            out.push_str(&format!(" ({})", l.uses));
        } else {
            note = Some(&l.uses);
        }
    }
    out.push_str(&format!(" → {path}"));
    if let Some(n) = note {
        out.push_str(&format!(" ({n})"));
    }
    out
}

/// The names in a contract consumer that use the contract (`how`, as `Contracts::impacted_by`
/// gives it): the innermost symbols around each line naming the operation or route; `*` (the
/// whole file) when one is module-level code or the file isn't indexed.
pub(super) fn consumer_names(idx: &CodeIndex, user: &str, how: &str) -> BTreeSet<String> {
    let all = || BTreeSet::from(["*".to_string()]);
    let Some(content) = idx.file_content(user) else { return all() };
    let mut anchors: Vec<(String, bool)> = Vec::new();
    if let Some(rest) = how.strip_prefix("graphql:") {
        let field: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        anchors.push((field, true));
        if let Some(i) = rest.find("(uses ") {
            let generated: String =
                rest[i + 6..].chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
            anchors.push((generated, true));
        }
    } else if let Some(rest) = how.strip_prefix("http:") {
        let path = rest.split_whitespace().nth(1).unwrap_or("");
        let pre =
            path[..path.find(['{', ':', '<']).unwrap_or(path.len())].trim_end_matches('/').trim_start_matches('/');
        anchors.push((pre.to_string(), false));
    } else {
        return all();
    }
    anchors.retain(|(a, _)| a.len() >= 3);
    if anchors.is_empty() {
        return all();
    }
    let text: Vec<&str> = content.lines().collect();
    let prose = prose_lines(user, &text);
    let imports = import_lines(&text);
    let syms = idx.symbols_in(user);
    let word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    let mut names = BTreeSet::new();
    for (i, line) in text.iter().enumerate() {
        let l = i + 1;
        if prose.get(l).copied().unwrap_or(false) || imports[i] {
            continue;
        }
        // A whole name, or the start of a generated one (`OrderStatus` in
        // `OrderStatusDocument`, `useOrderStatusQuery`).
        let found = anchors.iter().any(|(a, whole)| {
            line.match_indices(a.as_str()).any(|(at, _)| {
                let b = line.as_bytes();
                let after = |n: usize, p: &str| at >= n && &line[at - n..at] == p && (at == n || !word(b[at - n - 1]));
                let starts = at == 0 || !word(b[at - 1]) || after(3, "use") || after(1, "I");
                let ends = b.get(at + a.len()).is_none_or(|&c| !word(c) || c.is_ascii_uppercase());
                !*whole || (starts && ends)
            })
        });
        if !found {
            continue;
        }
        match owner_of(user, &syms, &text, l) {
            Owner::Sym(i) => {
                names.insert(syms[i].name.to_string());
            }
            // A string spanning lines belongs to the symbol it starts in; otherwise the whole file.
            Owner::Module | Owner::Nothing => return all(),
        }
    }
    if names.is_empty() { all() } else { names }
}

/// The lines of import statements (`import { A,\n  B } from "x"`, `from x import (\n a,\n)`):
/// naming something there isn't using it.
fn import_lines(text: &[&str]) -> Vec<bool> {
    let mut out = vec![false; text.len()];
    let mut open = false;
    for (i, line) in text.iter().enumerate() {
        let t = line.trim_start();
        let starts =
            t.starts_with("import ") || t.starts_with("import{") || (t.starts_with("from ") && t.contains(" import"));
        if starts || open {
            out[i] = true;
            // Still open: a brace or parenthesis not yet closed.
            let opened = open || t.ends_with('{') || t.ends_with('(') || t.ends_with(',');
            open = opened && !(t.contains('}') || t.contains(')') || t.ends_with(';'));
        }
    }
    out
}

/// A module's name for matching tests named after it: lowercase, without `_`, `-` and `.`
/// (`pricing_rules.py`, `PricingRules.cs` → `pricingrules`). None for generic names.
pub(super) fn stem_key(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    let stem = file.split('.').next()?;
    let k: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    (k.len() >= 5 && !super::mentions::GENERIC_STEMS.contains(&stem.to_ascii_lowercase().as_str())).then_some(k)
}

/// The same for a changed file, which a test may be named after with fewer letters, and by its
/// folder: `mark/__init__.py` → `mark` (`test_mark.py`).
fn changed_key(path: &str) -> Option<String> {
    let (dir, file) = path.rsplit_once('/').unwrap_or(("", path));
    let stem = file.split('.').next()?;
    let stem = if matches!(stem, "__init__" | "index" | "mod") { dir.rsplit('/').next()? } else { stem };
    let k: String = stem.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_lowercase();
    (k.len() >= 4 && !super::mentions::GENERIC_STEMS.contains(&stem.to_ascii_lowercase().as_str())).then_some(k)
}

/// What a test could be named after: the changed code and the code the change reaches, by
/// [`stem_key`]. Of several with one name, the closest to the change.
pub(super) fn stems(changed: &[ChangedFile], links: &HashMap<String, Link>) -> BTreeMap<String, String> {
    let changed = changed
        .iter()
        .filter(|c| {
            !c.test && c.status != "deleted" && crate::index::Lang::from_path(std::path::Path::new(&c.path)).is_some()
        })
        .filter_map(|c| Some((changed_key(&c.path)?, c.path.clone())));
    let mut linked: Vec<(usize, &String)> =
        links.iter().filter(|(p, _)| !super::is_test_path(p)).map(|(p, l)| (l.depth, p)).collect();
    linked.sort_by(|a, b| b.cmp(a));
    // The last one of a name stays.
    linked.into_iter().filter_map(|(_, p)| Some((stem_key(p)?, p.clone()))).chain(changed).collect()
}

/// The module a test file is named after (`test_pricing_rules.py`, `PricingRulesTests.cs`,
/// `pricing-rules.test.ts` → `pricingrules`).
pub(super) fn test_stem_key(path: &str) -> Option<String> {
    let file = path.rsplit('/').next()?;
    let stem = file.split('.').next()?;
    let lower = stem.to_ascii_lowercase();
    let core = lower
        .strip_prefix("test_")
        .or_else(|| lower.strip_suffix("_test"))
        .or_else(|| lower.strip_suffix("tests"))
        .or_else(|| lower.strip_suffix("test"))
        .or_else(|| lower.strip_suffix("spec"))
        .unwrap_or(if file.contains(".test.") || file.contains(".spec.") { &lower } else { "" });
    let k: String = core.chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    (k.len() >= 4).then_some(k)
}

/// The selected runnable tests, most relevant first: changed tests, then by how directly the
/// change reaches them, tests named after a changed symbol or file before others, and tests
/// reached by name before tests reached through a mention.
pub(super) fn rank(
    run: &BTreeSet<String>,
    links: &HashMap<String, Link>,
    changed: &[ChangedFile],
    changed_paths: &BTreeSet<&str>,
) -> Vec<String> {
    let keys: Vec<String> = changed
        .iter()
        .filter(|c| !c.test)
        .flat_map(|c| {
            c.symbols
                .iter()
                .map(|s| s.name.to_ascii_lowercase().replace('_', ""))
                .chain(stem_key(&c.path))
                .collect::<Vec<_>>()
        })
        .filter(|k| k.len() >= 5)
        .collect();
    let mut v: Vec<((bool, bool, bool, usize), String)> = run
        .iter()
        .map(|t| {
            let depth = if changed_paths.contains(t.as_str()) { 0 } else { links.get(t).map(|l| l.depth).unwrap_or(9) };
            let flat = t.to_ascii_lowercase().replace(['_', '-'], "");
            let file = flat.rsplit('/').next().unwrap_or(&flat).to_string();
            let named = keys.iter().any(|k| file.contains(k.as_str()));
            let weak = links.get(t).is_some_and(|l| l.uses.starts_with("mentions"));
            // Changed tests, then tests named after a changed symbol or module, then the closest.
            ((depth != 0, !named, weak, depth), t.clone())
        })
        .collect();
    v.sort();
    v.into_iter().map(|x| x.1).collect()
}

/// pytest node ids for the tests in `path` that use what reached it, when only some do: the
/// test functions (or `Test…` classes) around each use. None when a fixture, a helper or
/// module-level code uses it, or it isn't a name.
fn node_ids(idx: &CodeIndex, path: &str, uses: &str) -> Option<Vec<String>> {
    if !path.ends_with(".py") || !ident(uses) {
        return None;
    }
    let content = idx.file_content(path)?;
    let text: Vec<&str> = content.lines().collect();
    let syms = idx.symbols_in(path);
    let mut ids: BTreeSet<String> = BTreeSet::new();
    for l in idx.occurrence_lines(path, uses) {
        match owner_of(path, &syms, &text, l) {
            Owner::Sym(i) => {
                let s = syms[i];
                match (s.container, s.kind) {
                    (None, "function") if s.name.starts_with("test") => ids.insert(format!("{path}::{}", s.name)),
                    (Some(c), "method") if s.name.starts_with("test") && c.starts_with("Test") => {
                        ids.insert(format!("{path}::{c}::{}", s.name))
                    }
                    (None, "class") if s.name.starts_with("Test") => ids.insert(format!("{path}::{}", s.name)),
                    _ => return None,
                };
            }
            Owner::Nothing => {}
            Owner::Module => return None,
        }
    }
    // Every test in the file: the file itself.
    let every = syms.iter().all(|s| match (s.container, s.kind) {
        (None, "function") if s.name.starts_with("test") => ids.contains(&format!("{path}::{}", s.name)),
        (Some(c), "method") if s.name.starts_with("test") && c.starts_with("Test") => {
            ids.contains(&format!("{path}::{c}::{}", s.name)) || ids.contains(&format!("{path}::{c}"))
        }
        _ => true,
    });
    (!ids.is_empty() && !every).then(|| ids.into_iter().collect())
}

/// The first `n` of the ranked tests, with commands that run just them (pytest by node id where
/// only some of a file's tests use the change).
#[expect(clippy::too_many_arguments, reason = "the parts of one report, passed once")]
pub(super) fn shortlist(
    idx: &CodeIndex,
    ranked: &[String],
    links: &HashMap<String, Link>,
    reasons: &BTreeMap<String, String>,
    plan: &[Planned],
    packages: &[super::Package],
    pk: &mut Packages,
    settings: &rules::Settings,
    n: usize,
) -> Shortlist {
    let picked: Vec<&String> = ranked.iter().take(n).collect();
    let mut tests: Vec<ShortTest> = Vec::new();
    for t in &picked {
        let ids = links.get(*t).and_then(|l| node_ids(idx, t, &l.uses)).unwrap_or_default();
        tests.push(ShortTest { path: t.to_string(), ids, why: reasons.get(*t).cloned().unwrap_or_default() });
    }
    let set: BTreeSet<String> = picked.iter().map(|t| t.to_string()).collect();
    let mut commands: Vec<String> = commands_for(&set, packages, pk, &settings.commands, &|_| String::new())
        .into_iter()
        .filter(|p| !p.tests.is_empty())
        .map(|p| {
            if p.command.starts_with("pytest ") {
                let args: Vec<String> = tests
                    .iter()
                    .filter(|s| p.tests.contains(&s.path))
                    .flat_map(|s| if s.ids.is_empty() { vec![s.path.clone()] } else { s.ids.clone() })
                    .map(|a| super::shell_quote(&a))
                    .collect();
                format!("pytest {}", args.join(" "))
            } else {
                p.command
            }
        })
        .collect();
    if commands.is_empty() && !picked.is_empty() {
        commands = plan.iter().filter(|p| p.tests.iter().any(|t| set.contains(t))).map(|p| p.command.clone()).collect();
    }
    Shortlist { tests, commands, more: ranked.len().saturating_sub(picked.len()) }
}

/// Test cases in one file, by the usual markers of each language.
fn cases(path: &str, content: &str) -> usize {
    let ext = path.rsplit('.').next().unwrap_or("");
    content
        .lines()
        .filter(|l| {
            let t = l.trim_start();
            match ext {
                "py" => t.starts_with("def test") || t.starts_with("async def test"),
                "cs" => ["[Fact", "[Theory", "[Test]", "[TestMethod", "[TestCase"].iter().any(|m| t.starts_with(m)),
                "go" => t.starts_with("func Test"),
                "rs" => t.starts_with("#[test]") || t.starts_with("#[tokio::test"),
                _ => {
                    ["it(", "test(", "it.each", "test.each", "it.only(", "test.only("].iter().any(|m| t.starts_with(m))
                }
            }
        })
        .count()
        .max(1)
}

/// The selection's size beside the whole suite.
pub(super) fn estimate(
    idx: &CodeIndex,
    run: &BTreeSet<String>,
    full: bool,
    runnable: &dyn Fn(&str) -> bool,
) -> Estimate {
    let mut e = Estimate::default();
    for f in idx.files.iter().filter(|f| runnable(&f.path)) {
        let n = cases(&f.path, &f.text());
        e.suite_files += 1;
        e.suite_tests += n;
        if full || run.contains(&f.path) {
            e.files += 1;
            e.tests += n;
        }
    }
    e.percent = if e.suite_tests == 0 { 0.0 } else { (1000.0 * e.tests as f64 / e.suite_tests as f64).round() / 10.0 };
    e
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn of_files_with_one_name_the_closest_gives_the_test_its_reason() {
        let l = |depth| Link { depth, from: "shop/order.py".into(), uses: "Order".into() };
        let links = ["a/price.py", "b/price.py", "c/price.py", "d/price.py"].into_iter().zip([3, 1, 1, 2]);
        let links: HashMap<String, Link> = links.map(|(p, d)| (p.to_string(), l(d))).collect();
        assert_eq!(stems(&[], &links)["price"], "b/price.py");
    }

    #[test]
    fn import_statements_name_without_using() {
        let ts = "import {\n  OrderStatusDocument,\n  Other,\n} from './gql';\nimport x from 'y';\nconst q = OrderStatusDocument;\n";
        let t: Vec<&str> = ts.lines().collect();
        assert_eq!(import_lines(&t), vec![true, true, true, true, true, false]);
        let py = "from a.ops import (\n    STATUS,\n)\nimport os\n\nX = STATUS\n";
        let t: Vec<&str> = py.lines().collect();
        assert_eq!(import_lines(&t), vec![true, true, true, true, false, false]);
    }

    #[test]
    fn chains_read_from_the_change_to_the_test() {
        let mut links: HashMap<String, Link> = HashMap::new();
        let l = |d: usize, from: &str, uses: &str| Link { depth: d, from: from.into(), uses: uses.into() };
        links.insert("tests/ops.py".into(), l(1, "api/schema.py", "graphql:orderStatus (embedded OrderStatus)"));
        links.insert("tests/test_status.py".into(), l(2, "tests/ops.py", "STATUS_QUERY"));
        links.insert("tests/test_rollup.py".into(), l(1, "scripts/rollup.py", "is named after it"));
        let changed = BTreeSet::from(["api/schema.py", "scripts/rollup.py"]);
        assert_eq!(
            chain(&links, &changed, "tests/test_status.py"),
            "api/schema.py (graphql:orderStatus (embedded OrderStatus)) → tests/ops.py:STATUS_QUERY → tests/test_status.py"
        );
        assert_eq!(
            chain(&links, &changed, "tests/test_rollup.py"),
            "scripts/rollup.py → tests/test_rollup.py (is named after it)"
        );
    }

    #[test]
    fn test_names_match_their_modules() {
        assert_eq!(stem_key("src/pricing_rules.py").as_deref(), Some("pricingrules"));
        assert_eq!(changed_key("src/pricing/mark/__init__.py").as_deref(), Some("mark"));
        assert_eq!(stem_key("src/utils.py"), None);
        for t in [
            "tests/test_pricing_rules.py",
            "x/PricingRulesTests.cs",
            "web/pricing-rules.test.ts",
            "a/pricing_rules_test.py",
        ] {
            assert_eq!(test_stem_key(t).as_deref(), Some("pricingrules"), "{t}");
        }
    }
}

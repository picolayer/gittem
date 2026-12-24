//! Import statements, read from a file's lines: what each binds, under which name, and whether it
//! hands it on (a barrel's `export … from`, `pub use`). The index knows which names a file uses,
//! not where it got them.

use std::collections::BTreeSet;

use super::hunks::prose_lines;
use crate::imports::module_of;
use crate::paths::{dir_of, normalize};

/// One name a statement brings in.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Bind {
    /// What this file calls it (what others import it as, for an `export … from`); `*` for every
    /// name of the module.
    pub local: String,
    /// Its name in the module; `default`; `*` for the module itself, or for every name.
    pub name: String,
}

#[derive(Debug, Clone)]
pub(super) struct Statement {
    /// Its lines, 1-based.
    pub lines: (usize, usize),
    /// The module as written; empty for `export { a, b }`, which names the file's own.
    pub module: String,
    pub binds: Vec<Bind>,
    /// Other files get the names from here: `export … from`, `pub use`.
    pub export: bool,
    /// Only types (`import type`, `if TYPE_CHECKING:`): it changes nothing that runs.
    pub types: bool,
    /// An assignment (`const a = require("b")`): module-level code as well as an import.
    pub code: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Py,
    Js,
    Rust,
    Go,
}

fn kind_of(path: &str) -> Option<Kind> {
    Some(match path.rsplit('.').next()? {
        "py" | "pyi" => Kind::Py,
        "ts" | "tsx" | "js" | "jsx" | "mjs" | "cjs" | "mts" | "cts" => Kind::Js,
        "rs" => Kind::Rust,
        "go" => Kind::Go,
        _ => return None,
    })
}

pub(super) fn is_js(path: &str) -> bool {
    kind_of(path) == Some(Kind::Js)
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// A line without its trailing comment.
fn code(kind: Kind, line: &str) -> &str {
    let mark = if kind == Kind::Py { "#" } else { "//" };
    match line.find(mark) {
        // `"https://…"` in a Go import, `'#/x'` in a JS one: a string, not a comment.
        Some(i) if line[..i].matches(['"', '\'']).count().is_multiple_of(2) => line[..i].trim(),
        _ => line.trim(),
    }
}

/// Whether an import statement starts on this line.
fn starts(kind: Kind, line: &str) -> bool {
    let t = line.trim();
    match kind {
        Kind::Py => t.starts_with("import ") || (t.starts_with("from ") && t.contains(" import")),
        Kind::Js => {
            ["import ", "import{", "import\"", "import'", "import*"].iter().any(|k| t.starts_with(k))
                || ["export {", "export{", "export *", "export type {", "export type *"]
                    .iter()
                    .any(|k| t.starts_with(k))
        }
        Kind::Rust => {
            let t = t.strip_prefix("pub").map_or(t, |r| {
                let r = r.trim_start();
                r.strip_prefix('(').and_then(|r| r.split_once(')')).map_or(r, |(_, r)| r).trim_start()
            });
            t.starts_with("use ")
        }
        Kind::Go => t.starts_with("import ") || t == "import(" || t.starts_with("import\""),
    }
}

/// The last line (0-based) of the statement that starts on line `from`.
fn end(kind: Kind, text: &[&str], from: usize) -> usize {
    let mut depth = 0i32;
    let mut all = String::new();
    for (i, line) in text.iter().enumerate().skip(from).take(400) {
        let t = code(kind, line);
        depth += t.matches(['(', '{']).count() as i32 - t.matches([')', '}']).count() as i32;
        all.push_str(t);
        all.push(' ');
        let done = match kind {
            Kind::Rust => t.ends_with(';'),
            Kind::Go => depth <= 0,
            Kind::Py => depth <= 0 && !t.ends_with('\\'),
            // `export { a }` ends at its brace unless a `from` follows it.
            Kind::Js => {
                let next = text.get(i + 1).map(|n| n.trim()).unwrap_or("");
                depth <= 0 && (t.ends_with(';') || all.contains(['"', '\'']) || !next.starts_with("from "))
            }
        };
        if done {
            return i;
        }
    }
    from
}

/// Whether line `l` (1-based) is in an import statement. Looks up from the line, over lines that
/// could be part of one: names, commas and braces.
pub(super) fn in_import(path: &str, text: &[&str], l: usize) -> bool {
    let Some(kind) = kind_of(path) else {
        return text.get(l.wrapping_sub(1)).is_some_and(|t| t.trim_start().starts_with("import "));
    };
    for i in (l.saturating_sub(400)..l).rev() {
        let Some(line) = text.get(i) else { return false };
        if starts(kind, line) {
            return end(kind, text, i) + 1 >= l;
        }
        let t = code(kind, line);
        if !t.chars().all(|c| word(c) || " ,*{}():;./\\\"'@-~#".contains(c)) || t.ends_with('(') {
            return false;
        }
    }
    false
}

/// The import statements at the top level of a file (in Python, also inside `try` and `if`).
pub(super) fn statements(path: &str, text: &[&str]) -> Vec<Statement> {
    let Some(kind) = kind_of(path) else { return vec![] };
    let prose = prose_lines(path, text);
    let mut out = Vec::new();
    // Python: whether the last unindented line opened a function or class, and the indent of an
    // `if TYPE_CHECKING:` around here.
    let (mut inside, mut types_at) = (false, None::<usize>);
    let mut i = 0;
    while i < text.len() {
        let (line, at) = (text[i], i);
        i += 1;
        if prose[at + 1] {
            continue;
        }
        let indent = line.len() - line.trim_start().len();
        if indent == 0 && !line.starts_with([')', ']', '}']) {
            inside = ["def ", "class ", "async def ", "@"].iter().any(|k| line.starts_with(k));
        }
        if types_at.is_some_and(|x| indent <= x) {
            types_at = None;
        }
        if kind == Kind::Py && line.trim().starts_with("if ") && line.contains("TYPE_CHECKING:") {
            types_at = Some(indent);
        }
        if indent > 0 && (kind != Kind::Py || inside) {
            continue;
        }
        if !starts(kind, line) {
            if kind == Kind::Js {
                out.extend(assigned(line, at + 1));
            }
            continue;
        }
        let last = end(kind, text, at);
        let mut all = String::new();
        for l in &text[at..=last] {
            all.push_str(code(kind, l).trim_end_matches('\\'));
            all.push(if kind == Kind::Go { '\n' } else { ' ' });
        }
        i = last + 1;
        let lines = (at + 1, last + 1);
        match kind {
            Kind::Py => python(&all, lines, types_at.is_some(), &mut out),
            Kind::Js => out.extend(script(&all, lines)),
            Kind::Rust => rust(&all, lines, &mut out),
            Kind::Go => go(&all, lines, &mut out),
        }
    }
    out
}

/// `a as b` → (b, a); `a` → (a, a).
fn renamed(item: &str) -> Option<Bind> {
    let item = item.trim();
    let (name, local) = item.split_once(" as ").unwrap_or((item, item));
    let (name, local) = (name.trim().trim_matches(['"', '\'']), local.trim().trim_matches(['"', '\'']));
    (!name.is_empty()).then(|| Bind { local: local.into(), name: name.into() })
}

fn python(all: &str, lines: (usize, usize), types: bool, out: &mut Vec<Statement>) {
    let st = |module: &str, binds| Statement { lines, module: module.into(), binds, export: false, types, code: false };
    let t = all.trim().trim_end_matches(';');
    if let Some((module, names)) = t.strip_prefix("from ").and_then(|r| r.split_once(" import")) {
        let names = names.trim().trim_start_matches('(').trim_end_matches(')');
        out.push(st(module.trim(), names.split(',').filter_map(renamed).collect()));
    } else if let Some(modules) = t.strip_prefix("import ") {
        for m in modules.split(',').filter_map(renamed) {
            // `import a.b` binds `a`; `import a.b as c` binds `c`.
            let local = if m.local == m.name { m.name.split('.').next().unwrap_or("").to_string() } else { m.local };
            out.push(st(&m.name, vec![Bind { local, name: "*".into() }]));
        }
    }
}

fn quoted(s: &str) -> Option<&str> {
    let end = s.rfind(['"', '\''])?;
    let start = s[..end].rfind(s[end..].chars().next()?)?;
    Some(&s[start + 1..end])
}

fn script(all: &str, lines: (usize, usize)) -> Option<Statement> {
    let t = all.trim();
    let export = t.starts_with("export");
    let rest = t.strip_prefix("export").or_else(|| t.strip_prefix("import"))?.trim_start();
    let types = rest.strip_prefix("type").is_some_and(|r| {
        let r = r.trim_start();
        !r.starts_with(',') && !r.starts_with("from ") || r.starts_with(['{', '*'])
    });
    let rest = if types { rest[4..].trim_start() } else { rest };
    let clause = match rest.rfind(" from ").or_else(|| rest.rfind("}from")).or_else(|| rest.rfind(" from\"")) {
        Some(i) => &rest[..i + 1],
        None if export => rest,
        // `import "x"`; `import a = require("b")`.
        None => rest.split_once('=').map_or("", |(a, _)| a),
    };
    let module = quoted(&rest[clause.len()..]).unwrap_or("").to_string();
    let mut binds = Vec::new();
    let (before, inner) = match (clause.find('{'), clause.rfind('}')) {
        (Some(a), Some(b)) if a < b => (&clause[..a], &clause[a + 1..b]),
        _ => (clause, ""),
    };
    for x in before.split(',').map(str::trim).filter(|x| !x.is_empty()) {
        if x == "*" {
            binds.push(Bind { local: "*".into(), name: "*".into() });
        } else if let Some(ns) = x.strip_prefix('*') {
            let ns = ns.trim().trim_start_matches("as ").trim();
            binds.push(Bind { local: ns.into(), name: "*".into() });
        } else if x.chars().all(word) {
            binds.push(Bind { local: x.into(), name: "default".into() });
        }
    }
    binds.extend(inner.split(',').filter(|x| !x.trim().starts_with("type ")).filter_map(renamed));
    let types = types || (binds.is_empty() && !inner.trim().is_empty());
    Some(Statement { lines, module, binds, export, types, code: false })
}

/// `const a = require("b")`, `const { a, b: c } = require("d")`, `const A = lazy(() => import("./a"))`.
fn assigned(line: &str, l: usize) -> Option<Statement> {
    let call = line.find("require(").or_else(|| line.find("import("))?;
    let lazy = line[call..].starts_with("import(");
    let t = line.trim_start_matches("export ").trim_start();
    let left = ["const ", "let ", "var "].iter().find_map(|k| t.strip_prefix(k))?.split('=').next()?.trim();
    let after = &line[call..];
    let open = after.find(['"', '\''])?;
    let quote = after[open..].chars().next()?;
    let module = after[open + 1..].split(quote).next()?.to_string();
    let binds = match left.strip_prefix('{') {
        Some(inner) => {
            let items = inner.trim_end_matches('}').split(',');
            items
                .filter_map(|x| renamed(&x.replacen(':', " as ", 1)))
                .map(|b| Bind { local: b.local.trim().into(), ..b })
        }
        .collect(),
        None => {
            let local: String = left.chars().take_while(|&c| word(c)).collect();
            // CommonJS has one export: the module and its default are the same.
            let mut v = vec![Bind { local: local.clone(), name: "default".into() }];
            if !lazy {
                v.push(Bind { local, name: "*".into() });
            }
            v
        }
    };
    Some(Statement { lines: (l, l), module, binds, export: false, types: false, code: true })
}

fn rust(all: &str, lines: (usize, usize), out: &mut Vec<Statement>) {
    let export = all.trim_start().starts_with("pub");
    let Some((_, paths)) = all.split_once("use ") else { return };
    for (path, alias) in crate::imports::use_names(paths.trim().trim_end_matches(';')) {
        let (module, name) = path.rsplit_once("::").unwrap_or(("", &path));
        // `a::{self}` is `a` itself.
        let (module, name) =
            if name == "self" { module.rsplit_once("::").unwrap_or(("", module)) } else { (module, name) };
        let local = alias.unwrap_or_else(|| name.to_string());
        let binds = vec![Bind { local, name: name.to_string() }];
        out.push(Statement { lines, module: module.into(), binds, export, types: false, code: false });
    }
}

fn go(all: &str, lines: (usize, usize), out: &mut Vec<Statement>) {
    for l in all.trim_start_matches("import").lines() {
        let Some(module) = quoted(l) else { continue };
        let alias = l.split('"').next().unwrap_or("").trim_matches(['(', ' ', '\t']);
        let last =
            module.rsplit('/').find(|s| !(s.starts_with('v') && s[1..].parse::<u32>().is_ok())).unwrap_or(module);
        let local = if alias.is_empty() { last } else { alias };
        let binds = vec![Bind { local: local.into(), name: "*".into() }];
        out.push(Statement { lines, module: module.into(), binds, export: false, types: false, code: false });
    }
}

/// Whether `module`, as a file `from` writes it, can be the file `target`. `package` is the name
/// and folder of the npm package `target` is in.
pub(super) fn is_module(from: &str, module: &str, target: &str, package: Option<(&str, &str)>) -> bool {
    let whole = module_of(target);
    let tail_of = |tail: &str| whole == tail || whole.ends_with(&format!("/{tail}"));
    match kind_of(from) {
        Some(Kind::Py) => {
            let dots = module.chars().take_while(|&c| c == '.').count();
            let rest = module[dots..].replace('.', "/");
            if dots == 0 {
                return !rest.is_empty() && tail_of(&rest);
            }
            let up = (1..dots).fold(dir_of(from), |d, _| dir_of(d));
            normalize(up, &rest) == whole
        }
        Some(Kind::Js) => {
            if module.starts_with('.') {
                return module_of(&normalize(dir_of(from), module)) == whole;
            }
            if let Some((name, dir)) = package
                && let Some(rest) = module.strip_prefix(name)
                && (rest.is_empty() || rest.starts_with('/'))
            {
                let inner = whole.strip_prefix(dir).unwrap_or(&whole).trim_start_matches('/');
                let inner = inner.strip_prefix("src").filter(|r| r.is_empty() || r.starts_with('/')).unwrap_or(inner);
                let inner = inner.trim_start_matches('/');
                let rest = module_of(rest.trim_start_matches('/'));
                return inner == rest || (inner == "index" && rest.is_empty());
            }
            // `@/x`, `~/x` and `#/x` are an app's own root; other bare words are packages.
            let alias = ["@/", "~/", "#/", "~", "/"].iter().find_map(|p| module.strip_prefix(p));
            let rest = module_of(alias.unwrap_or(module));
            (alias.is_some() || rest.contains('/')) && !rest.is_empty() && tail_of(rest.trim_start_matches('/'))
        }
        _ => false,
    }
}

/// The names a file's default export is made of: `export default slugOf`, `export default
/// function slugOf`, `export { slugOf as default }`, `module.exports = slugOf`, and what it wraps
/// (`export default memo(Button)`).
pub(super) fn default_export(path: &str, text: &[&str]) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if !is_js(path) {
        return out;
    }
    let words = |s: &str| -> Vec<String> {
        s.split(|c: char| !word(c)).filter(|w| !w.is_empty()).map(str::to_string).collect()
    };
    for l in text {
        let rest = l.strip_prefix("export default ").or_else(|| {
            let r = l.strip_prefix("module.exports")?.trim_start().strip_prefix('=')?;
            (!r.starts_with('=')).then_some(r)
        });
        if let Some(rest) = rest {
            let w = words(rest);
            // A declaration: its name only.
            match w.iter().position(|x| matches!(x.as_str(), "function" | "class")) {
                Some(i) if i <= 2 => out.extend(w.get(i + 1).cloned()),
                _ => out.extend(w),
            }
        } else if l.starts_with("export") && l.contains(" as default") {
            let before = l.split(" as default").next().unwrap_or("");
            out.extend(words(before).pop());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn binds(path: &str, src: &str) -> Vec<String> {
        let text: Vec<&str> = src.lines().collect();
        let mut out = Vec::new();
        for s in statements(path, &text) {
            let how = if s.export { "export " } else { "" };
            let what: Vec<String> = s.binds.iter().map(|b| format!("{}={}", b.local, b.name)).collect();
            let types = if s.types { " (types)" } else { "" };
            out.push(format!("{how}{} {}{types}", s.module, what.join(",")));
        }
        out
    }

    #[test]
    fn reads_what_each_import_binds() {
        assert_eq!(
            binds(
                "a.py",
                "import os.path, json as j\nfrom .vat import (\n    vat,  # the rate\n    low as lower,\n)\nif TYPE_CHECKING:\n    from x import T\ntry:\n    from fast import *\nexcept ImportError:\n    pass\ndef f():\n    from late import g\n"
            ),
            ["os.path os=*", "json j=*", ".vat vat=vat,lower=low", "x T=T (types)", "fast *=*"]
        );
        assert_eq!(
            binds(
                "a.ts",
                "import React, { useMemo as memo, type FC } from \"react\";\nimport * as api from './api'\nimport type { T } from \"./t\";\nimport \"./setup\";\nexport {\n  a,\n  default as Big,\n} from \"./big\";\nexport * from \"./all\";\nexport { own };\nconst { x, y: z } = require(\"./old\");\nconst Page = lazy(() => import(\"./page\"));\n"
            ),
            [
                "react React=default,memo=useMemo",
                "./api api=*",
                "./t T=T (types)",
                "./setup ",
                "export ./big a=a,Big=default",
                "export ./all *=*",
                "export  own=own",
                "./old x=x,z=y",
                "./page Page=default"
            ]
        );
        assert_eq!(
            binds("a.rs", "use crate::vat::{self, rate as r};\npub use cart::*;\n"),
            ["crate vat=vat", "crate::vat r=rate", "export cart *=*"]
        );
        assert_eq!(
            binds("a.go", "import (\n\t\"shop/vat/v2\"\n\tm \"shop/mail\"\n)\n"),
            ["shop/vat/v2 vat=*", "shop/mail m=*"]
        );
    }

    #[test]
    fn a_trailing_comma_is_an_import_only_inside_one() {
        let py = "from shop import (\n    vat,\n    rate,\n)\n\nPRICES.update(\n    apple=1,\n    pear,\n)\nNAMES = [\n    \"a\",\n]\n";
        let text: Vec<&str> = py.lines().collect();
        let got: Vec<usize> = (1..=text.len()).filter(|&l| in_import("a.py", &text, l)).collect();
        assert_eq!(got, [1, 2, 3, 4]);
        let ts = "import {\n  a,\n  b,\n} from \"./x\";\nregister(\n  a,\n);\n";
        let text: Vec<&str> = ts.lines().collect();
        let got: Vec<usize> = (1..=text.len()).filter(|&l| in_import("a.ts", &text, l)).collect();
        assert_eq!(got, [1, 2, 3, 4]);
    }

    #[test]
    fn knows_which_file_a_module_is() {
        assert!(is_module("shop/a.py", ".vat", "shop/vat.py", None));
        assert!(is_module("tests/t.py", "shop.vat", "src/shop/vat.py", None));
        assert!(!is_module("tests/t.py", "shop.vat", "src/shop/vat_v2.py", None));
        assert!(is_module("src/a.ts", "./lib/slug.js", "src/lib/slug.ts", None));
        assert!(!is_module("src/a.ts", "./slug", "src/lib/slug.ts", None));
        assert!(is_module("app/a.ts", "@/lib/slug", "src/lib/slug.ts", None));
        let core = Some(("@shop/core", "packages/core"));
        assert!(is_module("app/a.ts", "@shop/core", "packages/core/src/index.ts", core));
        assert!(!is_module("app/a.ts", "@shop/core", "packages/core/src/vat.ts", core));
        assert!(is_module("app/a.ts", "@shop/core/vat", "packages/core/src/vat.ts", core));
    }

    #[test]
    fn a_default_export_is_made_of_these_names() {
        let of = |s: &str| default_export("a.tsx", &s.lines().collect::<Vec<_>>()).into_iter().collect::<Vec<_>>();
        assert_eq!(of("export default function slugOf(s: string) {\n"), ["slugOf"]);
        assert_eq!(of("export default slugOf;\n"), ["slugOf"]);
        assert_eq!(of("export default memo(Button);\n"), ["Button", "memo"]);
        assert_eq!(of("export { slugOf as default };\n"), ["slugOf"]);
        assert_eq!(of("module.exports = slugOf\n"), ["slugOf"]);
    }
}

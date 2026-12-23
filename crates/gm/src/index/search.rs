//! Symbol search and references: name matching, the overview shown before anything is typed,
//! a symbol's detail, and the uses of its name.

use std::collections::{BTreeSet, HashMap, HashSet};

use super::{CodeIndex, Lang, Reference, Sym, SymId, Symbol, SymbolDetail, enclosing, enclosing_name, is_test_path};

/// How many symbols, from the most depended-on files, the overview picks from.
const OVERVIEW_FROM: usize = 1_000;

impl CodeIndex {
    pub fn search(&self, q: &str, limit: usize) -> Vec<Symbol> {
        self.search_in(q, limit, true)
    }

    /// Symbol search; `tests: false` leaves out symbols defined in test files.
    pub fn search_in(&self, q: &str, limit: usize, tests: bool) -> Vec<Symbol> {
        let q = q.trim().to_lowercase();
        if q.is_empty() {
            return self.overview(limit);
        }
        let mut scored: Vec<(usize, (bool, bool, u32), usize)> = Vec::new(); // (match score, rank, idx)
        for (i, n) in self.lower.iter().enumerate() {
            let score = if q.is_empty() || n == q.as_str() {
                0
            } else if n.starts_with(&q) {
                1
            } else if n.contains(&q) {
                2
            } else if is_subsequence(&q, n) {
                3
            } else {
                continue;
            };
            if !tests && is_test_path(self.sym(i).path) {
                continue;
            }
            // Without a query, a short generic name (`id`, `str`, `row`) is not what anyone browses for.
            let score = if q.is_empty() && n.len() < 4 { 1 } else { score };
            scored.push((score, self.rank[i], i));
        }
        scored.sort();
        scored.into_iter().take(limit).map(|(_, _, i)| self.sym(i).to_symbol()).collect()
    }

    /// What to show before anything is typed: the top-level types and functions the most other
    /// files use (the codebase's core API), not test code, not one-word helpers.
    fn overview(&self, limit: usize) -> Vec<Symbol> {
        const KINDS: &[&str] = &["class", "interface", "struct", "enum", "trait", "type", "record", "function"];
        let mut picked: Vec<usize> = (0..self.sym_at.len())
            .filter(|&i| {
                let s = self.sym(i);
                s.container.is_none()
                    && KINDS.contains(&s.kind)
                    && s.name.len() >= 4
                    && !self.rank[i].0
                    && !s.name.starts_with('_')
            })
            .collect();
        // Who imports each file, where its language's imports resolve: a file that merely has
        // the same word (`push`, `format`) isn't a user. Else who uses a name it defines.
        let imports = self.imports();
        let mut importers: HashMap<usize, HashSet<usize>> = HashMap::new();
        for (from, to) in imports.iter().enumerate().filter_map(|(i, x)| Some((i, x.as_ref()?))) {
            for &t in to {
                importers.entry(t).or_default().insert(from);
            }
        }
        let barrel = |f: usize| {
            let name = self.files[f].path.rsplit('/').next().unwrap_or("");
            name == "__init__.py" || name.starts_with("index.")
        };
        let users: Vec<Vec<usize>> = (0..self.files.len())
            .map(|f| {
                if imports.get(f).is_none_or(|x| x.is_none()) {
                    return self.links.rdeps.of(f).iter().map(|&g| g as usize).collect();
                }
                let direct = importers.get(&f).cloned().unwrap_or_default();
                // What a package file passes on is used by the files that import that one.
                let through = direct.iter().filter(|&&b| barrel(b)).filter_map(|b| importers.get(b)).flatten().copied();
                let all: HashSet<usize> = direct.iter().copied().chain(through).filter(|&g| g != f).collect();
                all.into_iter().filter(|&g| !is_test_path(&self.files[g].path)).collect()
            })
            .collect();
        let file = |i: usize| self.by_path.get(self.sym(i).path).copied();
        let fan_in = |i: usize| file(i).map_or(0, |f| users[f].len());
        picked.sort_by_cached_key(|&i| (std::cmp::Reverse(fan_in(i)), self.rank[i], i));
        // Of the files most others use, the symbols most of those name. A name that is as common
        // in files that don't import this one (`text`, `parse`) is a word, not a use: it counts
        // for the share that do.
        picked.truncate(OVERVIEW_FROM.max(limit));
        let uses = |i: usize| match (file(i), self.files_with_name(self.sym(i).name)) {
            (Some(f), Some(named)) => {
                let n = users[f].iter().filter(|&&g| named.contains(&(g as u32))).count();
                n * n * n / (named.len() * named.len()).max(1)
            }
            _ => 0,
        };
        picked.sort_by_cached_key(|&i| (std::cmp::Reverse(uses(i)), std::cmp::Reverse(fan_in(i)), self.rank[i], i));
        // A few per file, so the overview spans the core instead of listing one big module.
        let mut per_file: HashMap<&str, usize> = HashMap::new();
        picked
            .into_iter()
            .filter(|&i| {
                let n = per_file.entry(self.sym(i).path).or_insert(0);
                *n += 1;
                *n <= 3
            })
            .take(limit)
            .map(|i| self.sym(i).to_symbol())
            .collect()
    }

    pub fn symbol_by_id(&self, id: &str) -> Option<usize> {
        let id = SymId::parse(id)?;
        let at = |s: u32| {
            let (f, l) = self.sym_at[s as usize];
            self.files[f as usize].syms.id(l as usize)
        };
        // The last of equal ones, though 48 bits rarely make any.
        let end = self.by_id.partition_point(|&s| at(s) <= id);
        self.by_id[..end].last().filter(|&&s| at(s) == id).map(|&s| s as usize)
    }

    pub fn symbol_detail(&self, idx: usize) -> SymbolDetail {
        let sym = self.sym(idx);
        let mut impacted: BTreeSet<String> =
            self.uses_of(sym.name).map(|(f, _)| self.files[f as usize].path.clone()).collect();
        impacted.remove(sym.path);
        let references = self.references(idx, 200, true).0;
        SymbolDetail {
            symbol: sym.to_symbol(),
            total_references: self.links.ref_counts[idx] as usize,
            references,
            impacted_files: impacted.into_iter().collect(),
        }
    }

    /// The packages that re-export a Python name defined in file `def`: each `__init__.py` from
    /// the definition's folder up that names it, whether it imports it (also under
    /// `if TYPE_CHECKING:`), lists it in `__all__` or maps it lazily for a PEP 562 `__getattr__`
    /// (`{"Name": ".module"}`). A file importing one of these packages reaches the definition.
    pub(crate) fn python_reexporters(&self, def: usize, name: &str) -> std::collections::HashSet<usize> {
        let mut out = std::collections::HashSet::new();
        let Ok(word) = regex::Regex::new(&format!(r"\b{}\b", regex::escape(name))) else { return out };
        let mut dir = self.files[def].path.rsplit_once('/').map(|(d, _)| d.to_string());
        loop {
            let init = match &dir {
                Some(d) => format!("{d}/__init__.py"),
                None => "__init__.py".to_string(),
            };
            if let Some(&i) = self.by_path.get(&init)
                && i != def
                && word.is_match(&self.files[i].text())
            {
                out.insert(i);
            }
            match dir {
                Some(d) => dir = d.rsplit_once('/').map(|(p, _)| p.to_string()),
                None => break,
            }
        }
        out
    }

    /// The TypeScript and JavaScript files that hand on `name` from the file `def`, directly or
    /// through one another: `export { name } from`, `export * from`, or an import and an
    /// `export { name }`. A file importing one of these (a barrel) reaches the definition.
    fn script_reexporters(&self, def: usize, name: &str) -> std::collections::HashSet<usize> {
        let mut out = std::collections::HashSet::new();
        let n = regex::escape(name);
        let Ok(hands_on) = regex::Regex::new(&format!(
            r"\bexport\s*(?:type\s*)?(?:\*\s*from\b|\{{[^{{}}]*(?:^|[^\w$]){n}(?:[^\w$][^{{}}]*)?\}})"
        )) else {
            return out;
        };
        let imports = self.imports();
        let mut from = std::collections::HashSet::from([def]);
        while !from.is_empty() {
            let next: std::collections::HashSet<usize> = (0..self.files.len())
                .filter(|i| *i != def && !out.contains(i))
                .filter(|&i| {
                    imports.get(i).and_then(Option::as_ref).is_some_and(|set| !set.is_disjoint(&from))
                        && hands_on.is_match(&self.files[i].text())
                })
                .collect();
            out.extend(&next);
            from = next;
        }
        out
    }

    /// Uses of a symbol's name, each with the symbol it sits in, files that import the
    /// definition's file first. Other definitions of the same name are left out.
    /// Returns (references, how many there are in all, how many of those are unlinked).
    pub fn references(&self, idx: usize, limit: usize, unlinked: bool) -> (Vec<Reference>, usize, usize) {
        let sym = self.sym(idx);
        let def_file = self.by_path.get(sym.path).copied();
        let imports = self.imports();
        let mut all: Vec<Reference> = Vec::new();
        let (mut total, mut unlinked_n) = (0, 0);
        let Some(name) = self.names.find(sym.name) else { return (all, 0, 0) };
        let family = def_file.map(|d| self.files[d].lang.family());
        // A Rust item without `pub` is seen only in its module and the modules under it:
        // `hub/procs.rs` → files in `hub/procs/`; `hub/mod.rs` or a crate root → its folder.
        let private_rust = def_file.is_some_and(|d| self.files[d].lang == Lang::Rust)
            && sym.container.is_none()
            && !sym.sig.unwrap_or("pub").trim_start().starts_with("pub");
        let module_dir = {
            let p = sym.path;
            let file = p.rsplit('/').next().unwrap_or(p);
            let dir = p.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
            if matches!(file, "mod.rs" | "lib.rs" | "main.rs") {
                format!("{dir}/")
            } else {
                format!("{}/", p.trim_end_matches(".rs"))
            }
        };
        // From another module, a top-level Rust item is reached by its module's path: `procs::key`,
        // `procs::{key, …}` or `procs::*` (in a `use` or not); a module under it may say
        // `super::key` (not `super::*`: in a file's own `mod tests`, that is the file itself), and
        // any module `crate::` for a crate root's items. A bare `key` in a file that names the
        // module only for other items is another thing with the same name.
        let rust_path =
            (def_file.is_some_and(|d| self.files[d].lang == Lang::Rust) && sym.container.is_none()).then(|| {
                let p = sym.path;
                let mut parts: Vec<&str> = p.split('/').collect();
                let file = parts.pop().unwrap_or("");
                let module = match file.trim_end_matches(".rs") {
                    "lib" | "main" => "crate".to_string(),
                    "mod" => parts.last().copied().unwrap_or("crate").to_string(),
                    s => s.to_string(),
                };
                let name = regex::escape(sym.name);
                let m = regex::escape(&module);
                let path = regex::Regex::new(&format!(
                    r"\b{m}\s*::\s*(?:{name}\b|\*|\{{[^{{}}]*(?:\b{name}\b|\*)[^{{}}]*\}})"
                ))
                .ok();
                let up =
                    regex::Regex::new(&format!(r"\bsuper\s*::\s*(?:{name}\b|\{{[^{{}}]*\b{name}\b[^{{}}]*\}})")).ok();
                (path, up)
            });
        let reexporters = match def_file {
            Some(d) if self.files[d].lang == Lang::Python && sym.container.is_none() => {
                self.python_reexporters(d, sym.name)
            }
            Some(d)
                if matches!(self.files[d].lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript)
                    && sym.container.is_none() =>
            {
                self.script_reexporters(d, sym.name)
            }
            _ => Default::default(),
        };
        for (fi, _) in self.links.uses.of(name) {
            // A Rust file never uses a TypeScript constant: the same name in another language
            // family is a coincidence.
            if family.is_some_and(|f| self.files[fi as usize].lang.family() != f) {
                continue;
            }
            let p = &self.files[fi as usize];
            let syms: Vec<Sym> = self.symbols_of(fi as usize).collect();
            let mut linked = match (imports.get(fi as usize), def_file) {
                (Some(Some(set)), Some(d)) => Some(
                    fi as usize == d
                        || set.contains(&d)
                        || reexporters.contains(&(fi as usize))
                        || set.iter().any(|x| reexporters.contains(x)),
                ),
                _ => None,
            };
            if private_rust && Some(fi as usize) != def_file && !self.files[fi as usize].path.starts_with(&module_dir) {
                linked = Some(false);
            }
            if let Some((Some(path), Some(up))) = &rust_path
                && Some(fi as usize) != def_file
                && linked != Some(false)
            {
                let child = self.files[fi as usize].path.starts_with(&module_dir);
                let text = p.text();
                linked = Some(path.is_match(&text) || child && up.is_match(&text));
            }
            // A file with its own top-level definition of the name uses that one.
            if sym.container.is_none()
                && Some(fi as usize) != def_file
                && syms.iter().any(|s| s.name == sym.name && s.container.is_none())
            {
                linked = Some(false);
            }
            for (line, col) in p.uses.of(name) {
                let (line, col) = (line as usize, col as usize);
                // Definitions of this name (this one, or another with the same name) aren't uses.
                if syms.iter().any(|s| s.line == line && s.name == sym.name) {
                    continue;
                }
                total += 1;
                if linked == Some(false) {
                    unlinked_n += 1;
                    if !unlinked {
                        continue;
                    }
                }
                if all.len() >= 4 * limit.max(50) {
                    continue;
                }
                all.push(Reference {
                    path: p.path.clone(),
                    line,
                    col,
                    snippet: String::new(),
                    in_symbol: None,
                    in_id: None,
                    linked,
                });
            }
        }
        // Linked first, then unknown, then unlinked; same file as the definition first.
        all.sort_by_key(|r| {
            (
                match r.linked {
                    Some(true) => 0,
                    None => 1,
                    Some(false) => 2,
                },
                r.path != sym.path,
                r.path.clone(),
                r.line,
            )
        });
        all.truncate(limit);
        // Read only the files whose lines are shown. A file's lines are next to each other.
        for of_file in all.chunk_by_mut(|a, b| a.path == b.path) {
            let Some(&f) = self.by_path.get(&of_file[0].path) else { continue };
            let text = self.files[f].text();
            let lines: Vec<&str> = text.lines().collect();
            let syms: Vec<Sym> = self.symbols_of(f).collect();
            for r in of_file {
                r.snippet = lines.get(r.line - 1).copied().unwrap_or("").trim().to_string();
                if let Some(s) = enclosing(&syms, r.line) {
                    r.in_symbol = enclosing_name(&syms, r.line);
                    r.in_id = Some(s.id.to_string());
                }
            }
        }
        (all, total, unlinked_n)
    }
}

fn is_subsequence(q: &str, s: &str) -> bool {
    let mut it = s.chars();
    q.chars().all(|c| it.any(|x| x == c))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Before anything is typed, what most files use comes first, not what a file defines first.
    #[test]
    fn the_overview_starts_with_what_is_used_most() {
        let t = std::env::temp_dir().join(format!("gm-overview-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(t.join("src")).unwrap();
        let write = |p: &str, s: &str| std::fs::write(t.join(p), s).unwrap();
        write(
            "src/money.ts",
            "export function abbreviate() {}\nexport function parseMoney() {}\nexport function formatPrice() {}\n",
        );
        for (f, name) in [("a", "formatPrice"), ("b", "formatPrice"), ("c", "parseMoney"), ("d", "formatPrice")] {
            write(&format!("src/{f}.ts"), &format!("import {{ {name} }} from \"./money\";\n{name}();\n"));
        }
        let idx = CodeIndex::build(&t).unwrap();
        let names: Vec<String> = idx.search("", 3).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["formatPrice", "parseMoney", "abbreviate"]);
        std::fs::remove_dir_all(&t).unwrap();
    }

    #[test]
    fn references_follow_barrels() {
        let t = std::env::temp_dir().join(format!("gm-barrel-{}", uuid::Uuid::new_v4()));
        for (p, s) in [
            ("src/lib/money.ts", "export function formatPrice(cents: number) {\n  return cents;\n}\n"),
            (
                "src/lib/index.ts",
                "export {\n  formatPrice,\n} from \"./money\";\nexport { formatDate } from \"./dates\";\n",
            ),
            ("src/lib/dates.ts", "export function formatDate() {\n  return 1;\n}\n"),
            ("src/all.ts", "export * from \"./lib\";\n"),
            ("src/app/barrel.ts", "import { formatPrice } from \"../lib\";\nexport const a = formatPrice(1);\n"),
            ("src/app/twice.ts", "import { formatPrice } from \"../all\";\nexport const b = formatPrice(2);\n"),
            // Another module's function of the same name.
            ("src/app/other.ts", "import { formatPrice } from \"./own\";\nexport const c = formatPrice(3);\n"),
            ("src/app/own.ts", "export const formatPrice = (n: number) => n;\n"),
        ] {
            std::fs::create_dir_all(t.join(p).parent().unwrap()).unwrap();
            std::fs::write(t.join(p), s).unwrap();
        }
        let idx = CodeIndex::build(&t).unwrap();
        std::fs::remove_dir_all(&t).unwrap();
        let id = idx.symbols_in("src/lib/money.ts")[0].id.to_string();
        let (refs, _, unlinked) = idx.references(idx.symbol_by_id(&id).unwrap(), 50, false);
        let files: std::collections::BTreeSet<&str> = refs.iter().map(|r| r.path.as_str()).collect();
        assert_eq!(
            files.into_iter().collect::<Vec<_>>(),
            ["src/app/barrel.ts", "src/app/twice.ts", "src/lib/index.ts"],
            "{refs:?}"
        );
        assert_eq!(unlinked, 2);
    }
}

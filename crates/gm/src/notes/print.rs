//! Fingerprints of code: the tokens of a symbol, block, file or folder without comments,
//! docstrings, whitespace or its own name, hashed, with a minhash sketch to tell how alike two
//! versions are; and the syntax tree lookups behind them.

use std::collections::BTreeSet;

use tree_sitter::{Node, Parser, Point, Tree};

use super::Step;
use crate::index::{Lang, Symbol};

/// Minhashes in a sketch.
const SKETCH: usize = 32;

/// Kinds of syntax node a block anchor can name, as `for`, `if`, `while`… (the grammar's kind
/// without `_statement` or `_expression`).
const BLOCKS: &[&str] = &[
    "for",
    "for_in",
    "foreach",
    "while",
    "do",
    "loop",
    "if",
    "try",
    "with",
    "match",
    "switch",
    "expression_switch",
    "type_switch",
    "select",
    "closure",
    "lambda",
    "arrow_function",
    "using",
    "lock",
];

pub(super) fn short(kind: &str) -> &str {
    kind.strip_suffix("_statement").or_else(|| kind.strip_suffix("_expression")).unwrap_or(kind)
}

pub(super) fn is_block(n: &Node) -> bool {
    n.is_named() && BLOCKS.contains(&short(n.kind()))
}

/// A string standing alone as the first statement of a module, class or function: a docstring.
fn is_docstring(n: &Node) -> bool {
    if n.kind() != "expression_statement" {
        return false;
    }
    let mut c = n.walk();
    let kids: Vec<Node> = n.named_children(&mut c).collect();
    if kids.len() != 1 || !matches!(kids[0].kind(), "string" | "concatenated_string") {
        return false;
    }
    let Some(p) = n.parent() else { return false };
    let mut c = p.walk();
    let first = p.named_children(&mut c).find(|k| !k.kind().contains("comment"));
    first.is_some_and(|f| f.id() == n.id()) && matches!(p.kind(), "block" | "module")
}

/// The node's tokens, without comments and docstrings; `name` (a byte range) reads as `_`.
fn tokens<'a>(n: Node, src: &'a str, name: Option<std::ops::Range<usize>>, out: &mut Vec<&'a str>) {
    let mut stack = vec![n];
    while let Some(n) = stack.pop() {
        if n.kind().contains("comment") || is_docstring(&n) {
            continue;
        }
        if name.as_ref().is_some_and(|r| *r == n.byte_range()) {
            out.push("_");
            continue;
        }
        if n.child_count() == 0 {
            let t = src.get(n.byte_range()).unwrap_or("").trim();
            if !t.is_empty() {
                out.push(t);
            }
            continue;
        }
        let mut c = n.walk();
        let kids: Vec<Node> = n.children(&mut c).collect();
        stack.extend(kids.into_iter().rev());
    }
}

fn hash64(s: &[u8]) -> u64 {
    // FNV-1a, then a finalizer.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    mix(h)
}

fn mix(mut x: u64) -> u64 {
    x ^= x >> 30;
    x = x.wrapping_mul(0xbf58476d1ce4e5b9);
    x ^= x >> 27;
    x = x.wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Print {
    pub fingerprint: String,
    pub sketch: String,
}

pub(super) fn print_of(toks: &[&str]) -> Print {
    let joined = toks.join("\u{1f}");
    let fingerprint = blake3::hash(joined.as_bytes()).to_hex()[..16].to_string();
    let shingles: Vec<u64> = if toks.len() < 3 {
        toks.iter().map(|t| hash64(t.as_bytes())).collect()
    } else {
        toks.windows(3).map(|w| hash64(w.join("\u{1f}").as_bytes())).collect()
    };
    let mut sketch = String::with_capacity(SKETCH * 4);
    for i in 0..SKETCH as u64 {
        let seed = mix(i.wrapping_add(0x9e3779b97f4a7c15));
        let m = shingles.iter().map(|h| mix(h ^ seed)).min().unwrap_or(0);
        sketch.push_str(&format!("{:04x}", m & 0xffff));
    }
    Print { fingerprint, sketch }
}

/// Share of matching minhashes, 0 to 1.
pub fn similarity(a: &str, b: &str) -> f32 {
    if a.len() != b.len() || a.is_empty() {
        return 0.0;
    }
    let n = a.len() / 4;
    let same = (0..n).filter(|i| a[i * 4..i * 4 + 4] == b[i * 4..i * 4 + 4]).count();
    same as f32 / n as f32
}

pub(super) fn print_text(text: &str) -> Print {
    let toks: Vec<&str> = text.split_whitespace().collect();
    print_of(&toks)
}

/// A file parsed with tree-sitter, for fingerprints.
pub(super) struct Tsx {
    pub(super) src: String,
    pub(super) tree: Tree,
    pub(super) syms: Vec<Symbol>,
}

pub(super) fn parse(lang: Lang, path: &str, src: String) -> Option<Tsx> {
    let mut p = Parser::new();
    p.set_language(&lang.language()).ok()?;
    let tree = p.parse(&src, None)?;
    let syms = crate::index::parse_source(lang, path, &src).map(|f| f.syms).unwrap_or_default();
    Some(Tsx { src, tree, syms })
}

impl Tsx {
    /// The syntax node of a symbol: the smallest one spanning its lines.
    pub(super) fn node(&self, s: &Symbol) -> Option<Node<'_>> {
        let lines: Vec<&str> = self.src.split('\n').collect();
        let (a, b) = (s.line.checked_sub(1)?, s.end_line.checked_sub(1)?);
        let first = lines.get(a)?;
        let last = lines.get(b)?;
        let col = first.len() - first.trim_start().len();
        let end = last.trim_end().len();
        let n = self
            .tree
            .root_node()
            .named_descendant_for_point_range(Point { row: a, column: col }, Point { row: b, column: end })?;
        // Decorators are part of what a function is and does.
        Some(match n.parent() {
            Some(p) if p.kind() == "decorated_definition" => p,
            _ => n,
        })
    }

    fn name_range(&self, n: Node) -> Option<std::ops::Range<usize>> {
        // `export function f`, `@decorator def f`: the name is on the declaration inside.
        n.child_by_field_name("name")
            .or_else(|| {
                ["declaration", "definition"]
                    .iter()
                    .find_map(|f| n.child_by_field_name(f).and_then(|d| d.child_by_field_name("name")))
            })
            .map(|x| x.byte_range())
    }

    pub(super) fn print(&self, n: Node, skip_name: bool) -> Print {
        let mut t = Vec::new();
        tokens(n, &self.src, if skip_name { self.name_range(n) } else { None }, &mut t);
        print_of(&t)
    }

    pub(super) fn sym(&self, qual: &str) -> Option<&Symbol> {
        let (name, container) = match qual.rsplit_once('.') {
            Some((c, n)) => (n, Some(c.rsplit('.').next().unwrap_or(c))),
            None => (qual, None),
        };
        self.syms
            .iter()
            .find(|s| s.name == name && s.container.as_deref() == container)
            .or_else(|| if container.is_none() { self.syms.iter().find(|s| s.name == name) } else { None })
    }

    /// The public surface of the file, or of one class in it.
    pub(super) fn surface(&self, class: Option<&str>) -> Print {
        let mut rows: BTreeSet<String> = BTreeSet::new();
        for s in self.syms.iter().filter(|s| crate::changelog::is_public(s, &self.syms)) {
            if let Some(c) = class
                && s.name != c
                && s.container.as_deref() != Some(c)
            {
                continue;
            }
            let row = format!(
                "{} {} {}",
                s.kind,
                s.qualified(),
                s.sig.as_deref().unwrap_or(&s.name).split_whitespace().collect::<Vec<_>>().join(" ")
            );
            // A class's own name isn't part of what a note on it watches: renaming it moves the note.
            rows.insert(match class {
                Some(c) => mask(&row, c),
                None => row,
            });
        }
        let joined: Vec<&str> = rows.iter().map(String::as_str).collect();
        print_of(&joined)
    }
}

/// `text` with the identifier `name` replaced by `_` wherever it stands as a whole word.
fn mask(text: &str, name: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let word = |c: char| c.is_alphanumeric() || c == '_';
    while let Some(i) = rest.find(name) {
        let before = rest[..i].chars().next_back();
        let after = rest[i + name.len()..].chars().next();
        out.push_str(&rest[..i]);
        if before.is_some_and(word) || after.is_some_and(word) {
            out.push_str(name);
        } else {
            out.push('_');
        }
        rest = &rest[i + name.len()..];
    }
    out.push_str(rest);
    out
}

/// Descendants of `n` of this block kind (any block kind for `None`), in order, not counting ones
/// inside another of the same kind below `n`.
pub(super) fn blocks_in<'t>(n: Node<'t>, kind: Option<&str>) -> Vec<Node<'t>> {
    let mut out = Vec::new();
    let mut stack: Vec<Node> = {
        let mut c = n.walk();
        n.children(&mut c).collect::<Vec<_>>().into_iter().rev().collect()
    };
    while let Some(x) = stack.pop() {
        let hit = match kind {
            Some(k) => x.is_named() && short(x.kind()) == k,
            None => is_block(&x),
        };
        if hit {
            out.push(x);
            if kind.is_some() {
                continue;
            }
        }
        let mut c = x.walk();
        let kids: Vec<Node> = x.children(&mut c).collect();
        stack.extend(kids.into_iter().rev());
    }
    out
}

pub(super) fn select<'t>(n: Node<'t>, steps: &[Step]) -> Option<Node<'t>> {
    let mut cur = n;
    for st in steps {
        cur = *blocks_in(cur, Some(&st.kind)).get(st.index)?;
    }
    Some(cur)
}

/// The steps from `top` down to `target`, through every block between them.
pub(super) fn steps_to(top: Node, target: Node) -> Vec<Step> {
    let mut chain = Vec::new();
    let mut cur = Some(target);
    while let Some(x) = cur {
        if x.id() == top.id() {
            break;
        }
        if is_block(&x) {
            chain.push(x);
        }
        cur = x.parent();
    }
    chain.reverse();
    let mut steps = Vec::new();
    let mut ctx = top;
    for b in chain {
        let k = short(b.kind()).to_string();
        let index = blocks_in(ctx, Some(&k)).iter().position(|x| x.id() == b.id()).unwrap_or(0);
        steps.push(Step { kind: k, index });
        ctx = b;
    }
    steps
}

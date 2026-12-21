//! The members a one-line declaration doesn't show: a trait's items, a struct's public fields, an
//! enum's variants, the members of an exported TypeScript interface, object type or enum.

use std::collections::BTreeMap;

use tree_sitter::{Node, Parser};

use crate::index::Lang;

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Member {
    /// Its tokens, without comments and trailing commas: what tells two versions apart.
    tokens: String,
    /// Its text on one line.
    pub shown: String,
    /// Adding it breaks code that worked: implementors, exhaustive matches, literals.
    pub adding_breaks: bool,
}

impl Member {
    pub fn same(&self, other: &Member) -> bool {
        self.tokens == other.tokens
    }
}

/// (container, member) → the member.
pub(super) type Members = BTreeMap<(String, String), Member>;

pub(super) fn members(lang: Lang, text: &str) -> Members {
    let mut out = Members::new();
    let walk: fn(Node, &str, &mut Members) = match lang.name() {
        "rust" => rust,
        "typescript" | "tsx" => typescript,
        _ => return out,
    };
    let mut p = Parser::new();
    if p.set_language(&lang.language()).is_ok()
        && let Some(tree) = p.parse(text, None)
    {
        walk(tree.root_node(), text, &mut out);
    }
    out
}

fn children(n: Node) -> Vec<Node> {
    n.named_children(&mut n.walk()).collect()
}

fn field<'a>(n: Node, name: &str, src: &'a str) -> Option<&'a str> {
    n.child_by_field_name(name).map(|c| &src[c.byte_range()])
}

fn tokens(n: Node, end: usize, src: &str, out: &mut Vec<String>) {
    if n.start_byte() >= end || n.kind().contains("comment") {
        return;
    }
    // A string's contents aren't tokens of their own in every grammar: take it whole.
    if n.child_count() == 0 || n.kind().contains("string") {
        let t = &src[n.byte_range()];
        if matches!(t, "}" | ")" | "]" | ">") && out.last().is_some_and(|l| l == "," || l == ";") {
            out.pop();
        }
        out.push(t.to_string());
        return;
    }
    for c in n.children(&mut n.walk()) {
        tokens(c, end, src, out);
    }
}

/// `n` as a member, up to its body if it has one.
fn member(n: Node, src: &str, adding_breaks: bool) -> Member {
    let end =
        n.child_by_field_name("body").filter(|_| n.kind() == "function_item").map_or(n.end_byte(), |b| b.start_byte());
    let mut t = Vec::new();
    tokens(n, end, src, &mut t);
    let shown = src[n.start_byte()..end].split_whitespace().collect::<Vec<_>>().join(" ");
    Member { tokens: t.join(" "), shown: shown.trim_end_matches([';', ',']).to_string(), adding_breaks }
}

fn add(out: &mut Members, container: &str, name: &str, m: Member) {
    out.entry((container.to_string(), name.to_string()))
        // Overloads: one member, all its declarations.
        .and_modify(|e| {
            e.tokens = format!("{} ; {}", e.tokens, m.tokens);
            e.shown = format!("{}; {}", e.shown, m.shown);
        })
        .or_insert(m);
}

/// `pub`, and not `pub(crate)` or the like.
fn is_pub(n: Node, src: &str) -> bool {
    children(n).iter().any(|c| c.kind() == "visibility_modifier" && &src[c.byte_range()] == "pub")
}

fn rust(n: Node, src: &str, out: &mut Members) {
    let mut open_ended = false;
    for c in children(n) {
        match c.kind() {
            "attribute_item" => {
                open_ended |= src[c.byte_range()].contains("non_exhaustive");
                continue;
            }
            "line_comment" | "block_comment" => continue,
            "mod_item" => {
                if let Some(b) = c.child_by_field_name("body") {
                    rust(b, src, out);
                }
            }
            "trait_item" | "struct_item" | "enum_item" if is_pub(c, src) => {
                if let (Some(name), Some(body)) = (field(c, "name", src), c.child_by_field_name("body")) {
                    let fields = children(body);
                    let literal = !open_ended
                        && fields.iter().filter(|f| f.kind() == "field_declaration").all(|f| is_pub(*f, src));
                    for m in fields {
                        let breaks = match m.kind() {
                            "function_signature_item" | "associated_type" => true,
                            "function_item" => false,
                            "const_item" => m.child_by_field_name("value").is_none(),
                            "field_declaration" if is_pub(m, src) => literal,
                            "enum_variant" => !open_ended,
                            _ => continue,
                        };
                        if let Some(x) = field(m, "name", src) {
                            add(out, name, x, member(m, src, breaks));
                        }
                    }
                }
            }
            _ => {}
        }
        open_ended = false;
    }
}

fn typescript(root: Node, src: &str, out: &mut Members) {
    for e in children(root).into_iter().filter(|c| c.kind() == "export_statement") {
        for d in children(e) {
            let d = if d.kind() == "ambient_declaration" { d.named_child(0).unwrap_or(d) } else { d };
            let body = match d.kind() {
                "interface_declaration" | "enum_declaration" => d.child_by_field_name("body"),
                "type_alias_declaration" => d.child_by_field_name("value").filter(|v| v.kind() == "object_type"),
                _ => None,
            };
            let (Some(name), Some(body)) = (field(d, "name", src), body) else { continue };
            for m in children(body) {
                let (member_name, breaks) = match m.kind() {
                    "property_signature" | "method_signature" => {
                        let optional = m.children(&mut m.walk()).any(|t| t.kind() == "?");
                        (field(m, "name", src).unwrap_or("?"), !optional)
                    }
                    "call_signature" => ("()", true),
                    "construct_signature" => ("new", true),
                    "index_signature" => ("[index]", true),
                    "enum_assignment" => (field(m, "name", src).unwrap_or("?"), false),
                    "property_identifier" | "string" => (&src[m.byte_range()], false),
                    _ => continue,
                };
                add(out, name, member_name, member(m, src, breaks));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn of(path: &str, src: &str) -> Vec<(String, bool)> {
        members(Lang::from_path(std::path::Path::new(path)).unwrap(), src)
            .into_iter()
            .map(|((c, n), m)| (format!("{c}.{n}: {}", m.shown), m.adding_breaks))
            .collect()
    }

    #[test]
    fn rust_members() {
        let src = "pub trait Taxable {\n    const RATE: u64 = 1;\n    type Out;\n    fn tax(&self) -> u64;\n    fn free(&self) -> bool { false }\n}\ntrait Hidden { fn h(&self); }\npub struct Item {\n    /// Its name.\n    pub name: String,\n    pub(crate) id: u64,\n}\npub struct Point { pub x: i32 }\npub enum Size { S, M { cm: u32 } }\n#[non_exhaustive]\n#[derive(Debug)]\npub enum Color { Red }\n";
        let want = [
            ("Color.Red: Red", false),
            ("Item.name: pub name: String", false),
            ("Point.x: pub x: i32", true),
            ("Size.M: M { cm: u32 }", true),
            ("Size.S: S", true),
            ("Taxable.Out: type Out", true),
            ("Taxable.RATE: const RATE: u64 = 1", false),
            ("Taxable.free: fn free(&self) -> bool", false),
            ("Taxable.tax: fn tax(&self) -> u64", true),
        ];
        assert_eq!(of("a.rs", src), want.map(|(s, b)| (s.to_string(), b)));
    }

    #[test]
    fn typescript_members() {
        let src = "export interface Cart {\n  id: string\n  note?: string\n  add(x: number): void\n  add(x: string): void\n}\ninterface Hidden { a: string }\nexport enum Size { S, M = 'm' }\nexport type Row = { cells: number[] }\nexport type Id = string\n";
        let want = [
            ("Cart.add: add(x: number): void; add(x: string): void", true),
            ("Cart.id: id: string", true),
            ("Cart.note: note?: string", false),
            ("Row.cells: cells: number[]", true),
            ("Size.M: M = 'm'", false),
            ("Size.S: S", false),
        ];
        assert_eq!(of("a.ts", src), want.map(|(s, b)| (s.to_string(), b)));
    }

    /// Reformatting and comments aren't changes.
    #[test]
    fn layout_is_not_a_change() {
        let get = |s: &str| members(Lang::Rust, s).into_values().next().unwrap();
        let a = get("pub enum E { A { x: u32, y: u32 } }");
        assert!(a.same(&get("pub enum E {\n    A {\n        // why\n        x: u32,\n        y: u32,\n    },\n}\n")));
        assert!(!a.same(&get("pub enum E { A { x: u64, y: u32 } }")));
    }
}

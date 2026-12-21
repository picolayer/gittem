//! Parsing one file with tree-sitter: its symbols, with their signatures and first doc lines,
//! and every identifier occurrence.

use std::collections::HashMap;

use tree_sitter::{Node, Parser};

use super::{FileParse, Lang, Symbol};

pub(super) fn parse_with(parser: &mut Parser, lang: Lang, rel: &str, content: &str) -> Option<FileParse> {
    let tree = parser.parse(content, None)?;
    let mut syms = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut name_ix: HashMap<String, u32> = HashMap::new();
    let mut occ = Vec::new();
    extract(lang, tree.root_node(), None, content, rel, &mut syms, &mut |name, line, col| {
        let n = match name_ix.get(name) {
            Some(&n) => n,
            None => {
                let n = names.len() as u32;
                names.push(name.to_string());
                name_ix.insert(name.to_string(), n);
                n
            }
        };
        occ.push((n, line as u32, col as u32));
    });
    assign_ids(&mut syms);
    Some(FileParse { syms, names, occ })
}

fn text<'a>(n: Node, src: &'a str) -> &'a str {
    n.utf8_text(src.as_bytes()).unwrap_or("")
}

/// Map a node kind to a symbol kind for the given language.
fn def_kind(lang: Lang, kind: &str) -> Option<&'static str> {
    Some(match (lang, kind) {
        (Lang::Rust, "function_item" | "function_signature_item") => "function",
        (Lang::Rust, "struct_item") => "struct",
        (Lang::Rust, "enum_item") => "enum",
        (Lang::Rust, "trait_item") => "trait",
        (Lang::Rust, "type_item") => "type",
        (Lang::Rust, "const_item" | "static_item") => "const",
        (Lang::Rust, "mod_item") => "module",
        (Lang::Rust, "macro_definition") => "macro",
        (Lang::Python, "function_definition") => "function",
        (Lang::Python, "class_definition") => "class",
        (
            Lang::TypeScript | Lang::Tsx | Lang::JavaScript,
            "function_declaration" | "generator_function_declaration",
        ) => "function",
        (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "class_declaration") => "class",
        (Lang::TypeScript | Lang::Tsx, "abstract_class_declaration") => "class",
        (Lang::TypeScript | Lang::Tsx | Lang::JavaScript, "method_definition") => "method",
        (Lang::TypeScript | Lang::Tsx, "interface_declaration") => "interface",
        (Lang::TypeScript | Lang::Tsx, "type_alias_declaration") => "type",
        (Lang::TypeScript | Lang::Tsx, "enum_declaration") => "enum",
        (Lang::Go, "function_declaration") => "function",
        (Lang::Go, "method_declaration") => "method",
        (Lang::Go, "type_spec") => "type",
        (Lang::CSharp, "class_declaration") => "class",
        (Lang::CSharp, "struct_declaration") => "struct",
        (Lang::CSharp, "interface_declaration") => "interface",
        (Lang::CSharp, "enum_declaration") => "enum",
        (Lang::CSharp, "record_declaration" | "record_struct_declaration") => "record",
        (Lang::CSharp, "method_declaration" | "local_function_statement") => "method",
        (Lang::CSharp, "constructor_declaration") => "constructor",
        (Lang::CSharp, "property_declaration") => "property",
        (Lang::CSharp, "delegate_declaration") => "type",
        (Lang::CSharp, "event_declaration") => "event",
        (Lang::Java, "class_declaration") => "class",
        (Lang::Java, "interface_declaration" | "annotation_type_declaration") => "interface",
        (Lang::Java, "enum_declaration") => "enum",
        (Lang::Java, "record_declaration") => "record",
        (Lang::Java, "method_declaration") => "method",
        (Lang::Java, "constructor_declaration") => "constructor",
        (Lang::Kotlin, "function_declaration") => "function",
        (Lang::Kotlin, "class_declaration" | "object_declaration") => "class",
        (Lang::Kotlin, "type_alias") => "type",
        (Lang::Ruby, "module") => "module",
        (Lang::Ruby, "class") => "class",
        (Lang::Ruby, "method") => "function",
        (Lang::Ruby, "singleton_method") => "method",
        (Lang::Php, "class_declaration") => "class",
        (Lang::Php, "interface_declaration") => "interface",
        (Lang::Php, "trait_declaration") => "trait",
        (Lang::Php, "enum_declaration") => "enum",
        (Lang::Php, "method_declaration") => "method",
        (Lang::Php, "function_definition") => "function",
        (Lang::C, "function_definition") => "function",
        (Lang::C, "struct_specifier" | "union_specifier") => "struct",
        (Lang::C, "enum_specifier") => "enum",
        (Lang::C, "type_definition") => "type",
        (Lang::C, "preproc_def") => "const",
        (Lang::C, "preproc_function_def") => "macro",
        _ => return None,
    })
}

pub(crate) fn is_ident(kind: &str) -> bool {
    matches!(
        kind,
        "identifier"
            | "type_identifier"
            | "field_identifier"
            | "property_identifier"
            | "shorthand_property_identifier"
            | "constant"
            // PHP's names (`$` is outside them).
            | "name"
    )
}

/// A C declarator's name, past pointers, arrays and parameter lists: `*make(int n)` is `make`.
fn c_name(mut n: Node) -> Option<Node> {
    for _ in 0..8 {
        if matches!(n.kind(), "identifier" | "type_identifier" | "field_identifier") {
            return Some(n);
        }
        n = n.child_by_field_name("declarator")?;
    }
    None
}

/// The first named child of `kind`.
fn child_of_kind<'t>(n: Node<'t>, kind: &str) -> Option<Node<'t>> {
    let mut c = n.walk();
    n.named_children(&mut c).find(|x| x.kind() == kind)
}

/// Stable ids: same path, container, name and kind (plus ordinal for duplicates) → same id.
pub(super) fn assign_ids(syms: &mut [Symbol]) {
    let mut seen: HashMap<String, usize> = HashMap::new();
    for s in syms {
        let key = format!("{}\0{}\0{}\0{}", s.path, s.container.as_deref().unwrap_or(""), s.name, s.kind);
        let n = seen.entry(key.clone()).or_default();
        let h = blake3::hash(format!("{key}\0{n}").as_bytes());
        *n += 1;
        s.id = format!("s{}", &h.to_hex()[..12]);
    }
}

/// A declaration's header without its body, collapsed onto one line, and the first line of its
/// doc comment (or Python docstring).
fn describe(lang: Lang, node: Node, src: &str) -> (Option<String>, Option<String>) {
    // `const f = () => {}`: the body is the function's; `export`/declaration keywords come from parents.
    let mut outer = node;
    let mut body = node.child_by_field_name("body").or_else(|| node.child_by_field_name("accessors"));
    if lang == Lang::Kotlin {
        // Its grammar names no body: the braces, or a property's long value and accessors.
        body = ["class_body", "enum_class_body", "function_body"].iter().find_map(|k| child_of_kind(node, k));
        if node.kind() == "property_declaration" {
            let long = node.end_byte() - node.start_byte() > 80 || text(node, src).contains('\n');
            body = ["getter", "setter"].iter().find_map(|k| child_of_kind(node, k));
            body = child_of_kind(node, "=").filter(|_| long).or(body);
        }
    }
    if node.kind() == "variable_declarator" || node.kind() == "assignment" || node.kind().ends_with("field_definition")
    {
        if let Some(v) = node.child_by_field_name("value").or_else(|| node.child_by_field_name("right")) {
            let f = js_unwrap(v);
            body = f.child_by_field_name("body");
            if body.is_none() && (v.end_byte() - v.start_byte() > 80 || text(v, src).contains('\n')) {
                body = Some(v);
            }
        }
        if let Some(p) = node.parent().filter(|p| matches!(p.kind(), "lexical_declaration" | "variable_declaration")) {
            outer = p;
        }
    }
    if let Some(p) = outer.parent().filter(|p| p.kind() == "export_statement") {
        outer = p;
    }
    let start = if outer.id() != node.id() { outer.start_byte() } else { node.start_byte() };
    let mut end = body.map(|b| b.start_byte()).unwrap_or(node.end_byte()).max(start);
    // A comment between the header and the body isn't part of the signature.
    let mut cur = node.walk();
    for ch in node.children(&mut cur) {
        if ch.kind().contains("comment") && ch.start_byte() > start && ch.start_byte() < end {
            end = ch.start_byte();
        }
    }
    let mut sig = String::with_capacity(end - start);
    for w in src[start..end].split_whitespace() {
        if !sig.is_empty() {
            sig.push(' ');
        }
        sig.push_str(w);
        if sig.len() > 300 {
            break;
        }
    }
    let mut sig = sig.as_str();
    for end in ["{", "=>", ":", "="] {
        sig = sig.trim_end().strip_suffix(end).unwrap_or(sig);
    }
    let sig = sig.trim_end();
    let sig = cap(sig, 240);

    let mut doc = None;
    if lang == Lang::Python {
        // Docstring: the body's first statement, when it is a string.
        if let Some(first) = body.and_then(|b| b.named_child(0)).filter(|n| n.kind() == "expression_statement")
            && let Some(s) = first.named_child(0).filter(|n| n.kind() == "string")
        {
            doc = first_doc_line(
                text(s, src).trim_matches(|c| c == '"' || c == '\'' || c == 'r' || c == 'b' || c == 'f'),
            );
        }
    }
    if doc.is_none() {
        // Comments right above the declaration (past attributes and decorators).
        let mut at = if outer.parent().is_some_and(|p| p.kind() == "decorated_definition") {
            outer.parent().unwrap()
        } else {
            outer
        };
        let mut lines: Vec<&str> = Vec::new();
        let mut expect_row = at.start_position().row;
        while let Some(prev) = at.prev_sibling() {
            let k = prev.kind();
            if prev.end_position().row + 1 < expect_row {
                break;
            }
            if k.contains("comment") {
                lines.insert(0, text(prev, src));
            } else if !matches!(k, "attribute_item" | "attribute_list" | "decorator") {
                break;
            }
            expect_row = prev.start_position().row;
            at = prev;
        }
        doc = first_doc_line(&lines.join("\n"));
    }
    (Some(sig).filter(|s| !s.is_empty()), doc)
}

/// The doc comment's first sentence (or first line, when it doesn't end within 160 bytes).
fn first_doc_line(raw: &str) -> Option<String> {
    let mut acc = String::new();
    for line in raw.lines() {
        let Some(l) = doc_text(line) else {
            if acc.is_empty() {
                continue;
            }
            break;
        };
        if !acc.is_empty() {
            acc.push(' ');
        }
        acc.push_str(&l);
        if acc.ends_with('.') || acc.ends_with(':') || acc.len() >= 160 {
            break;
        }
    }
    Some(cap(acc.trim(), 160)).filter(|s| !s.is_empty())
}

fn doc_text(line: &str) -> Option<String> {
    {
        let mut l = line.trim();
        for m in ["///", "//!", "/**", "/*", "*/", "//", "#", "*"] {
            l = l.trim_start_matches(m).trim();
        }
        l = l.trim_end_matches("*/").trim();
        // C# XML doc tags.
        let mut plain = String::new();
        let mut in_tag = false;
        for c in l.chars() {
            match c {
                '<' => in_tag = true,
                '>' if in_tag => in_tag = false,
                _ if !in_tag => plain.push(c),
                _ => {}
            }
        }
        let plain = plain.trim();
        if plain.chars().any(|c| c.is_alphanumeric()) {
            return Some(plain.to_string());
        }
    }
    None
}

/// The expression inside `(x)`, `x as T`, `x satisfies T`, `x!` and `<T>x`.
fn js_unwrap(mut v: Node) -> Node {
    while matches!(
        v.kind(),
        "parenthesized_expression"
            | "as_expression"
            | "satisfies_expression"
            | "non_null_expression"
            | "type_assertion"
    ) {
        let Some(inner) = v.named_child(0) else { break };
        v = inner;
    }
    v
}

fn js_is_fn(kind: &str) -> bool {
    matches!(kind, "arrow_function" | "function_expression" | "function" | "generator_function")
}

/// The declaration `node` belongs to, when that declaration sits at the top of the file
/// (directly, or inside an `export`). `decls` are the declaration kinds; `roots` the file's.
fn module_level<'a>(node: Node<'a>, decls: &[&str], roots: &[&str]) -> Option<Node<'a>> {
    let mut decl = node.parent()?;
    if decl.kind().ends_with("_spec_list") {
        decl = decl.parent()?; // Go: `var ( … )`
    }
    let decl = Some(decl).filter(|p| decls.contains(&p.kind()))?;
    let mut up = decl.parent()?;
    if up.kind() == "export_statement" {
        up = up.parent()?;
    }
    roots.contains(&up.kind()).then_some(decl)
}

fn cap(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut cut = n - 1;
    while !s.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &s[..cut])
}

/// The items inside a Rust macro's braces (`cfg_rt! { pub fn f() {} }`), which the grammar keeps
/// as tokens: the inside parsed as Rust where it is in the file, so lines and columns are the
/// file's. None unless the macro is at item level and its inside parses, without errors, into
/// at least one item (not `select! { … }` or `html! { … }`).
fn macro_items(node: Node, src: &str) -> Option<tree_sitter::Tree> {
    if !node.parent().is_some_and(|p| matches!(p.kind(), "source_file" | "declaration_list")) {
        return None;
    }
    let mut cur = node.walk();
    let tt = node.children(&mut cur).find(|c| c.kind() == "token_tree")?;
    if !text(tt, src).starts_with('{') || !text(tt, src).ends_with('}') || tt.end_byte() - tt.start_byte() < 4 {
        return None;
    }
    let (sp, ep) = (tt.start_position(), tt.end_position());
    let range = tree_sitter::Range {
        start_byte: tt.start_byte() + 1,
        end_byte: tt.end_byte() - 1,
        start_point: tree_sitter::Point { row: sp.row, column: sp.column + 1 },
        end_point: tree_sitter::Point { row: ep.row, column: ep.column.saturating_sub(1) },
    };
    let mut p = Parser::new();
    p.set_language(&Lang::Rust.language()).ok()?;
    p.set_included_ranges(&[range]).ok()?;
    let tree = p.parse(src, None)?;
    let ok = {
        let root = tree.root_node();
        let mut cur = root.walk();
        !root.has_error() && root.named_children(&mut cur).any(|c| def_kind(Lang::Rust, c.kind()).is_some())
    };
    ok.then_some(tree)
}

fn extract(
    lang: Lang,
    root: Node,
    container: Option<String>,
    src: &str,
    rel: &str,
    symbols: &mut Vec<Symbol>,
    occ: &mut dyn FnMut(&str, usize, usize),
) {
    // Iterative DFS carrying the enclosing container name.
    let mut stack: Vec<(Node, Option<String>)> = vec![(root, container)];
    while let Some((node, container)) = stack.pop() {
        let kind = node.kind();
        let mut child_container = container.clone();

        // A Rust macro whose braces hold items: those items, and the macro's name as a use.
        if lang == Lang::Rust
            && kind == "macro_invocation"
            && let Some(inner) = macro_items(node, src)
        {
            extract(lang, inner.root_node(), container.clone(), src, rel, symbols, &mut *occ);
            let mut cursor = node.walk();
            let children: Vec<Node> = node.children(&mut cursor).filter(|c| c.kind() != "token_tree").collect();
            for c in children.into_iter().rev() {
                stack.push((c, container.clone()));
            }
            continue;
        }

        if is_ident(kind) {
            let name = text(node, src);
            if name.len() >= 2 {
                let p = node.start_position();
                occ(name, p.row + 1, p.column + 1);
            }
        }

        // Rust impl blocks: container for methods.
        if lang == Lang::Rust
            && kind == "impl_item"
            && let Some(t) = node.child_by_field_name("type")
        {
            child_container = Some(text(t, src).to_string());
        }

        let mut sym_kind = def_kind(lang, kind);
        let mut name_node = node.child_by_field_name("name");

        if matches!(lang, Lang::TypeScript | Lang::Tsx | Lang::JavaScript) {
            match kind {
                // `const foo = () => {}`, also behind `as`, `satisfies` or parentheses; other
                // declarations only at module scope, as constants.
                "variable_declarator" if name_node.is_some_and(|n| n.kind() == "identifier") => {
                    if node.child_by_field_name("value").map(js_unwrap).is_some_and(|v| js_is_fn(v.kind())) {
                        sym_kind = Some("function");
                    } else if let Some(decl) =
                        module_level(node, &["lexical_declaration", "variable_declaration"], &["program"])
                    {
                        sym_kind = Some(if text(decl, src).starts_with("const") { "const" } else { "variable" });
                    }
                }
                // `return function createApp() {}`: a named function expression (a declarator's
                // value is the declarator's symbol).
                "function_expression" if node.parent().is_none_or(|p| p.kind() != "variable_declarator") => {
                    sym_kind = Some("function")
                }
                // Class fields holding a function: `handle = () => {}`.
                "public_field_definition" | "field_definition"
                    if node.child_by_field_name("value").map(js_unwrap).is_some_and(|v| js_is_fn(v.kind())) =>
                {
                    sym_kind = Some("method");
                    name_node = name_node
                        .or_else(|| node.child_by_field_name("property"))
                        .filter(|n| n.kind() == "property_identifier" || n.kind() == "private_property_identifier");
                }
                _ => {}
            }
        }
        // Module constants: `TIMEOUT = 30` in Python, `const`/`var` at package level in Go.
        if lang == Lang::Python && kind == "assignment" {
            let left = node.child_by_field_name("left").filter(|l| l.kind() == "identifier");
            if let (Some(l), Some(_)) = (left, module_level(node, &["expression_statement"], &["module"])) {
                let n = text(l, src);
                if !n.starts_with("__") {
                    sym_kind = Some(
                        if n.len() > 1 && n.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_') {
                            "const"
                        } else {
                            "variable"
                        },
                    );
                    name_node = Some(l);
                }
            }
        }
        if lang == Lang::Go
            && matches!(kind, "const_spec" | "var_spec")
            && module_level(node, &["const_declaration", "var_declaration"], &["source_file"]).is_some()
        {
            sym_kind = Some(if kind == "const_spec" { "const" } else { "variable" });
        }
        if lang == Lang::Go
            && kind == "method_declaration"
            && let Some(recv) = node.child_by_field_name("receiver")
        {
            let r = text(recv, src);
            let ty = r.trim_matches(|c| c == '(' || c == ')').split_whitespace().last().unwrap_or("");
            child_container = Some(ty.trim_start_matches('*').to_string());
        }
        if lang == Lang::Python && kind == "decorated_definition" {
            sym_kind = None;
            name_node = None;
        }
        match (lang, kind) {
            // `static final` fields are constants.
            (Lang::Java, "variable_declarator") => {
                let field = node.parent().filter(|p| p.kind() == "field_declaration");
                let mods = field.and_then(|f| child_of_kind(f, "modifiers")).map(|m| text(m, src)).unwrap_or("");
                if mods.contains("static") && mods.contains("final") {
                    sym_kind = Some("const");
                }
            }
            (Lang::Kotlin, "class_declaration") => {
                let mut c = node.walk();
                if node.children(&mut c).any(|x| x.kind() == "interface") {
                    sym_kind = Some("interface");
                } else if child_of_kind(node, "modifiers").is_some_and(|m| text(m, src).contains("enum")) {
                    sym_kind = Some("enum");
                }
                name_node = name_node.or_else(|| child_of_kind(node, "identifier"));
            }
            (Lang::Kotlin, "object_declaration" | "type_alias" | "function_declaration") => {
                name_node = name_node.or_else(|| child_of_kind(node, "identifier"));
            }
            // Properties, not a function's locals: `const val MAX = 3`, `val answer = 42`.
            (Lang::Kotlin, "property_declaration")
                if node
                    .parent()
                    .is_some_and(|p| matches!(p.kind(), "source_file" | "class_body" | "enum_class_body")) =>
            {
                let decl = child_of_kind(node, "variable_declaration").and_then(|v| child_of_kind(v, "identifier"));
                if let Some(n) = decl {
                    let t = text(node, src);
                    let constant = t.starts_with("const ") || t.contains(" const ");
                    let member = node.parent().is_some_and(|p| p.kind() != "source_file");
                    sym_kind = Some(if constant {
                        "const"
                    } else if member {
                        "property"
                    } else if t.trim_start().starts_with("val ") {
                        "const"
                    } else {
                        "variable"
                    });
                    name_node = Some(n);
                }
            }
            // `MAX = 3` in a class, a module or at the top.
            (Lang::Ruby, "assignment") => {
                let left = node.child_by_field_name("left").filter(|l| l.kind() == "constant");
                let scope = node.parent().filter(|p| matches!(p.kind(), "program" | "body_statement"));
                if let (Some(l), Some(_)) = (left, scope) {
                    sym_kind = Some("const");
                    name_node = Some(l);
                }
            }
            (Lang::Php, "const_element") => {
                sym_kind = Some("const");
                name_node = child_of_kind(node, "name");
            }
            (Lang::C, "function_definition" | "type_definition") => {
                name_node = node.child_by_field_name("declarator").and_then(c_name);
            }
            // A struct, union or enum with a body; `struct shop *s` only uses it.
            (Lang::C, "struct_specifier" | "union_specifier" | "enum_specifier")
                if node.child_by_field_name("body").is_none() =>
            {
                sym_kind = None;
            }
            _ => {}
        }

        if let (Some(k), Some(nn)) = (sym_kind, name_node) {
            let name = text(nn, src).to_string();
            if !name.is_empty() {
                let k = if k == "function" && (container.is_some() || lang == Lang::Go && kind == "method_declaration")
                {
                    "method"
                } else {
                    k
                };
                let (sig, doc) = describe(lang, node, src);
                symbols.push(Symbol {
                    sig,
                    doc,
                    id: String::new(),
                    name: name.clone(),
                    kind: k.to_string(),
                    lang: lang.name().to_string(),
                    path: rel.to_string(),
                    line: node.start_position().row + 1,
                    end_line: node.end_position().row + 1,
                    container: if lang == Lang::Go && kind == "method_declaration" {
                        child_container.clone()
                    } else {
                        container
                    },
                });
                if matches!(k, "class" | "struct" | "trait" | "interface" | "enum" | "record")
                    || (lang == Lang::Ruby && k == "module")
                {
                    child_container = Some(name);
                }
            }
        }

        let mut cursor = node.walk();
        let children: Vec<Node> = node.children(&mut cursor).collect();
        for c in children.into_iter().rev() {
            stack.push((c, child_container.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::index::parse_source;

    #[test]
    fn signatures_and_docs() {
        let get = |lang, src: &str, name: &str| {
            let p = parse_source(lang, "f", src).unwrap();
            let s = p.syms.into_iter().find(|s| s.name == name).unwrap();
            (s.sig.unwrap_or_default(), s.doc.unwrap_or_default())
        };
        assert_eq!(
            get(
                Lang::Rust,
                "/// Adds two.\n#[inline]\npub fn add(a: u32, b: u32) -> Result<u32> {\n    Ok(a + b)\n}\n",
                "add"
            ),
            ("pub fn add(a: u32, b: u32) -> Result<u32>".into(), "Adds two.".into())
        );
        assert_eq!(
            get(
                Lang::Python,
                "@cache\ndef run(self,\n        start, end) -> Rollup:\n    \"\"\"Roll up readings.\n\n    More.\"\"\"\n    pass\n",
                "run"
            ),
            ("def run(self, start, end) -> Rollup".into(), "Roll up readings.".into())
        );
        assert_eq!(
            get(
                Lang::TypeScript,
                "/** Groups rows. */\nexport const toRow = (g: Group): Row => {\n  return g\n}\n",
                "toRow"
            ),
            ("export const toRow = (g: Group): Row".into(), "Groups rows.".into())
        );
        assert_eq!(
            get(
                Lang::CSharp,
                "class A {\n  /// <summary>\n  /// Gets the history.\n  /// </summary>\n  [HttpGet]\n  public async Task<List<X>> GetHistory(int id)\n  {\n  }\n}\n",
                "GetHistory"
            ),
            ("[HttpGet] public async Task<List<X>> GetHistory(int id)".into(), "Gets the history.".into())
        );
    }

    #[test]
    fn functions_behind_casts_and_module_constants() {
        let kinds = |lang, src: &str| {
            let p = parse_source(lang, "f", src).unwrap();
            p.syms.into_iter().map(|s| (s.name, s.kind, s.container, s.sig.unwrap_or_default())).collect::<Vec<_>>()
        };
        let ts = kinds(
            Lang::TypeScript,
            "export const createApp = ((...args) => {\n  return 1\n}) as CreateAppFunction<Element>\n\
             export function createAppAPI(render) {\n  return function createApp(root) {\n    return root\n  }\n}\n\
             export const MAX_DEPTH = 5\nconst { a, b } = obj\nlet counter = 0\n\
             export const routes = [\n  { path: '/', name: 'home' },\n]\n\
             class Store {\n  handle = () => {}\n  size = 3\n}\n\
             function f() {\n  const local = 1\n  return local\n}\n",
        );
        let has = |name: &str, kind: &str| ts.iter().any(|s| s.0 == name && s.1 == kind);
        assert_eq!(ts.iter().filter(|s| s.0 == "createApp").count(), 2, "{ts:?}");
        assert!(has("createApp", "function") && has("createAppAPI", "function"), "{ts:?}");
        assert!(has("MAX_DEPTH", "const") && has("counter", "variable") && has("routes", "const"), "{ts:?}");
        assert!(has("handle", "method"), "{ts:?}");
        for not in ["local", "size", "a", "{ a, b }"] {
            assert!(!ts.iter().any(|s| s.0 == not), "{not} in {ts:?}");
        }
        // A long value isn't part of the signature.
        let routes = ts.iter().find(|s| s.0 == "routes").unwrap();
        assert_eq!(routes.3, "export const routes");
        assert_eq!(ts.iter().find(|s| s.0 == "MAX_DEPTH").unwrap().3, "export const MAX_DEPTH = 5");

        let py = kinds(
            Lang::Python,
            "DEFAULT_TIMEOUT = 30\nlogger = get_logger()\n__all__ = ['x']\na, b = 1, 2\nclass A:\n    size = 3\ndef f():\n    x = 1\n",
        );
        assert!(py.iter().any(|s| s.0 == "DEFAULT_TIMEOUT" && s.1 == "const"), "{py:?}");
        assert!(py.iter().any(|s| s.0 == "logger" && s.1 == "variable"), "{py:?}");
        for not in ["__all__", "size", "x", "a"] {
            assert!(!py.iter().any(|s| s.0 == not), "{not} in {py:?}");
        }
        let go = kinds(
            Lang::Go,
            "package p\nconst MaxRetries = 3\nvar (\n  ErrGone = errors.New(\"gone\")\n)\nfunc f() {\n  const local = 1\n}\n",
        );
        assert!(
            go.iter().any(|s| s.0 == "MaxRetries" && s.1 == "const")
                && go.iter().any(|s| s.0 == "ErrGone" && s.1 == "variable"),
            "{go:?}"
        );
        assert!(!go.iter().any(|s| s.0 == "local"), "{go:?}");
    }

    #[test]
    fn rust_items_inside_a_macro_braces() {
        let src = "macro_rules! cfg_rt { ($($i:item)*) => { $($i)* } }\n\
                   cfg_rt! {\n\
                   \x20   /// Spawns a task.\n\
                   \x20   pub fn spawn_task(x: u32) -> u32 { helper(x) }\n\
                   \x20   pub struct Runtime { n: u32 }\n\
                   }\n\
                   impl Runtime {\n\
                   \x20   cfg_rt! {\n\
                   \x20       pub fn block_on(&self) {}\n\
                   \x20   }\n\
                   }\n\
                   fn helper(x: u32) -> u32 { x }\n\
                   fn not_items() { tokio::select! { _ = a => {} } }\n\
                   other! { 1, 2 }\n";
        let p = parse_source(Lang::Rust, "f.rs", src).unwrap();
        let syms: Vec<(&str, &str, Option<&str>, usize)> =
            p.syms.iter().map(|s| (s.name.as_str(), s.kind.as_str(), s.container.as_deref(), s.line)).collect();
        assert!(syms.contains(&("spawn_task", "function", None, 4)), "{syms:?}");
        assert!(syms.contains(&("Runtime", "struct", None, 5)), "{syms:?}");
        assert!(syms.contains(&("block_on", "method", Some("Runtime"), 9)), "{syms:?}");
        assert!(syms.contains(&("helper", "function", None, 12)), "{syms:?}");
        let spawn = p.syms.iter().find(|s| s.name == "spawn_task").unwrap();
        assert_eq!(spawn.doc.as_deref(), Some("Spawns a task."));
        assert_eq!(spawn.sig.as_deref(), Some("pub fn spawn_task(x: u32) -> u32"));
        // The call inside the braces is a use, at its place in the file, counted once.
        let h = p.names.iter().position(|n| n == "helper").unwrap() as u32;
        let uses: Vec<(u32, u32)> = p.occ.iter().filter(|o| o.0 == h).map(|o| (o.1, o.2)).collect();
        assert_eq!(uses, vec![(4, 40), (12, 4)], "{uses:?}");
        assert_eq!(p.syms.len(), 6, "a macro whose braces aren't items adds nothing: {syms:?}");
    }

    #[test]
    fn kotlin_signatures_are_headers() {
        let src = "class Ledger(val n: Int) : Base() {\n    private val amounts = mutableListOf<Long>()\n    val total: Long\n        get() = amounts.sum()\n    fun record(amount: Long) { amounts.add(amount) }\n    fun balance(): Long = amounts.sum()\n}\n\nfun main() {\n    val l = Ledger(1)\n    println(l.balance())\n}\n";
        let p = parse_source(Lang::Kotlin, "Ledger.kt", src).unwrap();
        let sigs: Vec<(&str, &str)> =
            p.syms.iter().map(|s| (s.name.as_str(), s.sig.as_deref().unwrap_or(""))).collect();
        assert_eq!(
            sigs,
            [
                ("Ledger", "class Ledger(val n: Int) : Base()"),
                ("amounts", "private val amounts = mutableListOf<Long>()"),
                ("total", "val total: Long"),
                ("record", "fun record(amount: Long)"),
                ("balance", "fun balance(): Long"),
                ("main", "fun main()"),
            ]
        );
    }

    /// Java, Kotlin, Ruby, PHP and C: their definitions, with containers, and nothing for a mere use.
    #[test]
    fn definitions_in_more_languages() {
        let syms = |lang: Lang, src: &str| -> Vec<(String, String, Option<String>)> {
            let p = parse_source(lang, "f", src).unwrap();
            p.syms.into_iter().map(|s| (s.name, s.kind, s.container)).collect()
        };
        let has = |v: &[(String, String, Option<String>)], name: &str, kind: &str, container: Option<&str>| {
            v.iter().any(|s| s.0 == name && s.1 == kind && s.2.as_deref() == container)
        };
        let samples = [
            (
                Lang::Java,
                "package a;\n/** Docs. */\npublic class Shop extends Base implements Api {\n  public static final int MAX = 3;\n  private int count;\n  public Shop(int n) { this.count = n; }\n  @Override\n  public List<Item> list(String q) { return find(q); }\n  interface Inner { void go(); }\n  enum Color { RED }\n  record Pt(int x) {}\n}\n",
            ),
            (
                Lang::Kotlin,
                "package a\n\nclass Shop(val n: Int) : Base() {\n    fun list(q: String): List<Item> = find(q)\n    companion object {\n        const val MAX = 3\n    }\n}\n\ninterface Api {\n    fun go()\n}\n\nobject Registry {\n    fun get() = 1\n}\n\nfun topLevel(x: Int): Int {\n    return x\n}\n\nval answer = 42\n\nenum class Color { RED }\n\ndata class Pt(val x: Int)\n\ntypealias Name = String\n",
            ),
            (
                Lang::Ruby,
                "module Shop\n  # Docs.\n  class Cart < Base\n    MAX = 3\n    def total(items)\n      sum(items)\n    end\n    def self.build\n    end\n  end\nend\ndef helper; end\n",
            ),
            (
                Lang::Php,
                "<?php\nnamespace App;\n/** Docs. */\nclass Shop extends Base implements Api {\n  const MAX = 3;\n  public function list(string $q): array { return $this->find($q); }\n  public static function make() {}\n}\ninterface Api { public function go(); }\ntrait T { function t() {} }\nenum Color { case Red; }\nfunction helper($x) { return $x; }\n",
            ),
            (
                Lang::C,
                "#define MAX 3\n/* Docs. */\nstruct shop { int n; };\ntypedef struct shop shop_t;\nenum color { RED };\nstatic int helper(int x) { return x; }\nint total(const shop_t *s, int k) { return helper(s->n) + k; }\nint decl_only(int);\nunion u { int a; };\n",
            ),
        ];
        let [java, kotlin, ruby, php, c] = samples.map(|(l, src)| syms(l, src));
        for (n, k, ct) in [
            ("Shop", "class", None),
            ("MAX", "const", Some("Shop")),
            ("Shop", "constructor", Some("Shop")),
            ("list", "method", Some("Shop")),
            ("Inner", "interface", Some("Shop")),
            ("go", "method", Some("Inner")),
            ("Color", "enum", Some("Shop")),
            ("Pt", "record", Some("Shop")),
        ] {
            assert!(has(&java, n, k, ct), "{n} {k} in {java:?}");
        }
        assert!(!java.iter().any(|s| s.0 == "count"), "a plain field: {java:?}");
        for (n, k, ct) in [
            ("Shop", "class", None),
            ("list", "method", Some("Shop")),
            ("Api", "interface", None),
            ("Registry", "class", None),
            ("get", "method", Some("Registry")),
            ("topLevel", "function", None),
            ("answer", "const", None),
            // Of a companion object, named as Kotlin code names it: `Shop.MAX`.
            ("MAX", "const", Some("Shop")),
            ("Color", "enum", None),
            ("Pt", "class", None),
            ("Name", "type", None),
        ] {
            assert!(has(&kotlin, n, k, ct), "{n} {k} in {kotlin:?}");
        }
        for (n, k, ct) in [
            ("Shop", "module", None),
            ("Cart", "class", Some("Shop")),
            ("MAX", "const", Some("Cart")),
            ("total", "method", Some("Cart")),
            ("build", "method", Some("Cart")),
            ("helper", "function", None),
        ] {
            assert!(has(&ruby, n, k, ct), "{n} {k} in {ruby:?}");
        }
        for (n, k, ct) in [
            ("Shop", "class", None),
            ("MAX", "const", Some("Shop")),
            ("list", "method", Some("Shop")),
            ("make", "method", Some("Shop")),
            ("Api", "interface", None),
            ("T", "trait", None),
            ("Color", "enum", None),
            ("helper", "function", None),
        ] {
            assert!(has(&php, n, k, ct), "{n} {k} in {php:?}");
        }
        for (n, k) in [
            ("MAX", "const"),
            ("shop", "struct"),
            ("shop_t", "type"),
            ("color", "enum"),
            ("helper", "function"),
            ("total", "function"),
            ("u", "struct"),
        ] {
            assert!(has(&c, n, k, None), "{n} {k} in {c:?}");
        }
        assert_eq!(c.iter().filter(|s| s.0 == "shop").count(), 1, "`struct shop` in a typedef only uses it: {c:?}");
        assert!(!c.iter().any(|s| s.0 == "decl_only"), "a prototype isn't the definition: {c:?}");
        // Uses are read too: a C call, a PHP method call.
        let p = parse_source(Lang::C, "f.c", "int a(void) { return helper(1); }\n").unwrap();
        assert!(p.names.iter().any(|n| n == "helper"));
        let p = parse_source(Lang::Php, "f.php", "<?php\nfunction a() { return $this->find(1); }\n").unwrap();
        assert!(p.names.iter().any(|n| n == "find"));
    }
}

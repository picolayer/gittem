//! Reading a component file: the PascalCase components it exports and the variant groups of
//! its `cva(...)` calls.

use std::collections::BTreeSet;

use super::VariantGroup;

/// Exported PascalCase components: `export function X`, `export const X =`, `export default
/// function X`, and names in `export { X, Y }` that are declared as functions or consts here.
pub(super) fn exported_components(text: &str) -> Vec<String> {
    let pascal = |s: &str| {
        s.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && s.chars().any(|c| c.is_ascii_lowercase())
            && s.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    };
    let ident = |s: &str| s.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).next().unwrap_or("").to_string();
    let mut out: Vec<String> = Vec::new();
    let mut declared: BTreeSet<String> = BTreeSet::new();
    for line in text.lines() {
        let l = line.trim_start();
        for pre in ["export default function ", "export function ", "export const ", "function ", "const "] {
            if let Some(rest) = l.strip_prefix(pre) {
                let n = ident(rest);
                if pascal(&n) {
                    declared.insert(n.clone());
                    if pre.starts_with("export") && !out.contains(&n) {
                        out.push(n);
                    }
                }
                break;
            }
        }
    }
    for line in text.lines() {
        if let Some(n) = line.trim().strip_prefix("export default ") {
            let n = ident(n);
            if declared.contains(&n) && !out.contains(&n) {
                out.insert(0, n);
            }
        }
    }
    let mut rest = text;
    while let Some(i) = rest.find("export {") {
        let after = &rest[i + 8..];
        let Some(end) = after.find('}') else { break };
        for part in after[..end].split(',') {
            let n = ident(part.trim().split(" as ").last().unwrap_or("").trim());
            let src = ident(part.trim());
            if pascal(&n) && declared.contains(&src) && !out.contains(&n) {
                out.push(n);
            }
        }
        rest = &after[end..];
    }
    // Context providers and type-only names aren't components to preview.
    out.retain(|n| {
        !n.ends_with("Context") && !n.ends_with("Props") && !n.ends_with("Provider") || n == "TooltipProvider"
    });
    out
}

/// Variant groups of `cva(base, { variants: { group: { option: … } }, defaultVariants: { … } })`.
pub fn cva_variants(text: &str) -> Vec<VariantGroup> {
    let mut groups: Vec<VariantGroup> = Vec::new();
    let mut from = 0;
    while let Some(i) = text[from..].find("cva(").map(|i| i + from) {
        from = i + 4;
        let Some(v) = text[i..].find("variants:").map(|v| v + i) else { break };
        if let Some(obj) = object_after(text, v + "variants:".len()) {
            for (g, body) in keys(obj) {
                let options: Vec<String> =
                    body.map(|b| keys(b).into_iter().map(|(k, _)| k).collect()).unwrap_or_default();
                if !options.is_empty() && !groups.iter().any(|x| x.name == g) {
                    groups.push(VariantGroup { name: g, options, default: None });
                }
            }
        }
        if let Some(d) = text[i..].find("defaultVariants:").map(|d| d + i)
            && let Some(obj) = object_after(text, d + "defaultVariants:".len())
        {
            for line in obj.split([',', '\n']) {
                if let Some((k, val)) = line.split_once(':') {
                    let k = k.trim().trim_matches(['"', '\'']);
                    let val = val.trim().trim_matches(['"', '\'', ' ']);
                    if let Some(g) = groups.iter_mut().find(|g| g.name == k) {
                        g.default = Some(val.to_string());
                    }
                }
            }
        }
    }
    groups
}

/// The `{ … }` that starts at or after `from` (string-aware), without the braces.
fn object_after(text: &str, from: usize) -> Option<&str> {
    let start = text[from..].find('{')? + from;
    let b = text.as_bytes();
    let (mut depth, mut quote) = (0i32, None::<u8>);
    for (k, &c) in b.iter().enumerate().skip(start) {
        match quote {
            Some(q) if c == q && b[k - 1] != b'\\' => quote = None,
            Some(_) => {}
            None => match c {
                b'"' | b'\'' | b'`' => quote = Some(c),
                b'{' => depth += 1,
                b'}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(&text[start + 1..k]);
                    }
                }
                _ => {}
            },
        }
    }
    None
}

/// Top-level keys of an object body, with the nested object body when the value is one.
fn keys(body: &str) -> Vec<(String, Option<&str>)> {
    let b = body.as_bytes();
    let mut out = Vec::new();
    let (mut depth, mut quote) = (0i32, None::<u8>);
    let mut key_start = Some(0usize);
    let mut k = 0;
    while k < b.len() {
        let c = b[k];
        match quote {
            Some(q) => {
                if c == q && b[k - 1] != b'\\' {
                    quote = None;
                }
            }
            None => match c {
                b'"' | b'\'' | b'`' => quote = Some(c),
                b'{' | b'[' | b'(' => depth += 1,
                b'}' | b']' | b')' => depth -= 1,
                b',' if depth == 0 => key_start = Some(k + 1),
                b':' if depth == 0 => {
                    if let Some(s) = key_start.take() {
                        let key = body[s..k].trim().trim_matches(['"', '\'']).to_string();
                        if !key.is_empty() && !key.starts_with("//") {
                            let nested = body[k + 1..]
                                .trim_start()
                                .starts_with('{')
                                .then(|| object_after(body, k + 1))
                                .flatten();
                            out.push((key.lines().last().unwrap_or("").trim().to_string(), nested));
                        }
                    }
                }
                _ => {}
            },
        }
        k += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_cva_variants() {
        let src = r#"const buttonVariants = cva("inline-flex [&_svg]:size-4", {
    variants: {
      variant: { default: "bg-primary", outline: "border {x}", "icon-xs": 'a' },
      size: {
        default: "h-8",
        sm: "h-7",
      },
    },
    defaultVariants: { variant: "default", size: "sm" },
  })
function Button() {}
function ButtonGroup() {}
export { Button, ButtonGroup, buttonVariants }"#;
        let g = cva_variants(src);
        assert_eq!(g.len(), 2);
        assert_eq!(g[0].name, "variant");
        assert_eq!(g[0].options, vec!["default", "outline", "icon-xs"]);
        assert_eq!(g[1].options, vec!["default", "sm"]);
        assert_eq!(g[1].default.as_deref(), Some("sm"));
        assert_eq!(exported_components(src), vec!["Button", "ButtonGroup"]);
    }
}

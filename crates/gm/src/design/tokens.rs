//! Design tokens: custom properties in CSS (`:root`, `.dark`, `@theme`) and W3C token files
//! (`$value`, `$type`), each sorted into a kind (color, radius, font, shadow, spacing).

use serde_json::Value;

use super::Token;

fn token_kind(name: &str, value: &str) -> &'static str {
    let n = name.to_ascii_lowercase();
    let v = value.trim().to_ascii_lowercase();
    if n.contains("radius") {
        "radius"
    } else if n.contains("font") && !n.contains("weight") && !n.contains("size") {
        "font"
    } else if n.contains("shadow") {
        "shadow"
    } else if n.starts_with("--spacing") || n.contains("space") {
        "spacing"
    } else if v.starts_with('#') || v.starts_with("rgb") || v.starts_with("hsl") || v.starts_with("oklch") || v.starts_with("oklab") || v.starts_with("lab(") || v.starts_with("color-mix") || n.starts_with("--color-") || v.starts_with("var(--color")
        // shadcn v3 style "222.2 84% 4.9%"
        || (v.split_whitespace().count() == 3 && v.split_whitespace().all(|p| p.trim_end_matches('%').parse::<f32>().is_ok()))
    {
        "color"
    } else {
        "other"
    }
}

/// Custom properties in `:root`, `.dark` and `@theme` blocks.
pub(super) fn css_tokens(css: &str, source: &str, out: &mut Vec<Token>) {
    let mut i = 0;
    let b = css.as_bytes();
    while let Some(open) = css[i..].find('{').map(|o| o + i) {
        let selector = css[..open].rsplit(['}', ';']).next().unwrap_or("").trim().to_string();
        // Find the matching close brace.
        let mut depth = 0;
        let mut close = open;
        for (k, &c) in b.iter().enumerate().skip(open) {
            if c == b'{' {
                depth += 1;
            } else if c == b'}' {
                depth -= 1;
                if depth == 0 {
                    close = k;
                    break;
                }
            }
        }
        if close == open {
            break;
        }
        let sel = selector.split("*/").last().unwrap_or(&selector).trim();
        let mode = if sel == ":root" || sel.starts_with("@theme") || sel == "html" || sel == ":host" {
            Some(false)
        } else if sel == ".dark"
            || sel == "[data-theme=\"dark\"]"
            || sel == ":root.dark"
            || sel == ".dark:root"
            || sel == "html.dark"
        {
            Some(true)
        } else {
            None
        };
        if let Some(dark) = mode {
            for decl in css[open + 1..close].split(';') {
                let decl = decl.split("*/").last().unwrap_or(decl).trim();
                let Some((name, value)) = decl.split_once(':') else { continue };
                let name = name.trim();
                if !name.starts_with("--") || name.contains('*') {
                    continue;
                }
                let value = value.trim().to_string();
                let kind = token_kind(name, &value);
                match out.iter_mut().find(|t| t.name == name) {
                    Some(t) if dark => t.dark = Some(value),
                    Some(_) => {}
                    None => out.push(Token {
                        name: name.to_string(),
                        kind,
                        light: (!dark).then(|| value.clone()),
                        dark: dark.then_some(value),
                        source: source.to_string(),
                    }),
                }
            }
            i = close + 1;
        } else {
            // Descend into other blocks (e.g. @layer base { :root { … } }).
            i = open + 1;
        }
    }
}

/// W3C design tokens: objects with `$value` (and `$type`).
pub(super) fn w3c_tokens(v: &Value, path: &str, source: &str, out: &mut Vec<Token>) {
    let Some(obj) = v.as_object() else { return };
    if let Some(val) = obj.get("$value").or_else(|| obj.get("value")) {
        let value = match val {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        };
        let kind = match obj.get("$type").or_else(|| obj.get("type")).and_then(|t| t.as_str()) {
            Some("color") => "color",
            Some("dimension") if path.contains("radius") => "radius",
            Some("dimension") | Some("spacing") => "spacing",
            Some("fontFamily") => "font",
            Some("shadow") => "shadow",
            _ => token_kind(path, &value),
        };
        out.push(Token { name: path.to_string(), kind, light: Some(value), dark: None, source: source.to_string() });
        return;
    }
    for (k, child) in obj {
        if k.starts_with('$') {
            continue;
        }
        let p = if path.is_empty() { k.clone() } else { format!("{path}.{k}") };
        w3c_tokens(child, &p, source, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_css_tokens() {
        let css = "@import \"tailwindcss\";\n@theme inline {\n  --color-primary: var(--primary);\n  --radius-lg: var(--radius);\n  --font-sans: 'Geist Variable', sans-serif;\n}\n:root {\n  --primary: oklch(0.2 0 0);\n  --radius: 0.625rem;\n}\n.dark {\n  --primary: oklch(0.9 0 0);\n}\n@layer base { * { @apply border-border; } }";
        let mut t = Vec::new();
        css_tokens(css, "index.css", &mut t);
        let get = |n: &str| t.iter().find(|x| x.name == n).unwrap();
        assert_eq!(get("--primary").kind, "color");
        assert_eq!(get("--primary").light.as_deref(), Some("oklch(0.2 0 0)"));
        assert_eq!(get("--primary").dark.as_deref(), Some("oklch(0.9 0 0)"));
        assert_eq!(get("--radius-lg").kind, "radius");
        assert_eq!(get("--font-sans").kind, "font");
        assert_eq!(get("--color-primary").kind, "color");
    }
}

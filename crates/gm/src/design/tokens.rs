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
            Some("dimension" | "spacing") => "spacing",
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

/// Whether a literal is a color: `#1976d2`, `rgb(…)`, `hsl(…)`, `oklch(…)`.
fn is_color(v: &str) -> bool {
    let v = v.trim().to_ascii_lowercase();
    v.strip_prefix('#').is_some_and(|h| matches!(h.len(), 3 | 4 | 6 | 8) && h.chars().all(|c| c.is_ascii_hexdigit()))
        || ["rgb(", "rgba(", "hsl(", "hsla(", "oklch(", "oklab("].iter().any(|p| v.starts_with(p))
}

#[derive(Debug, PartialEq)]
enum Tok {
    Word(String),
    Str(String),
    Num(String),
    Punct(char),
}

/// Identifiers, string and number literals and punctuation of JS/TS source, comments left out.
/// A template literal with `${…}` in it isn't a value: it comes out as punctuation.
fn lex(src: &str) -> Vec<Tok> {
    let b: Vec<char> = src.chars().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c == '/' && b.get(i + 1) == Some(&'/') {
            while i < b.len() && b[i] != '\n' {
                i += 1;
            }
        } else if c == '/' && b.get(i + 1) == Some(&'*') {
            i += 2;
            while i + 1 < b.len() && !(b[i] == '*' && b[i + 1] == '/') {
                i += 1;
            }
            i += 2;
        } else if matches!(c, '"' | '\'' | '`') {
            let mut j = i + 1;
            let mut s = String::new();
            let mut templated = false;
            while j < b.len() && b[j] != c {
                if b[j] == '\\' {
                    j += 1;
                } else if c == '`' && b[j] == '$' && b.get(j + 1) == Some(&'{') {
                    templated = true;
                }
                if let Some(&ch) = b.get(j) {
                    s.push(ch);
                }
                j += 1;
            }
            out.push(if templated { Tok::Punct('`') } else { Tok::Str(s) });
            i = j + 1;
        } else if c.is_ascii_alphabetic() || c == '_' || c == '$' {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '_' || b[j] == '$') {
                j += 1;
            }
            out.push(Tok::Word(b[i..j].iter().collect()));
            i = j;
        } else if c.is_ascii_digit() {
            let mut j = i;
            while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == '.') {
                j += 1;
            }
            out.push(Tok::Num(b[i..j].iter().collect()));
            i = j;
        } else {
            if !c.is_whitespace() {
                out.push(Tok::Punct(c));
            }
            i += 1;
        }
    }
    out
}

/// Which mode a condition picks: `mode === 'dark'`, `isDark` → dark; `'light'` → light.
fn mode_of(toks: &[&Tok]) -> Option<bool> {
    toks.iter().find_map(|t| match t {
        Tok::Word(w) | Tok::Str(w) => {
            let l = w.to_ascii_lowercase();
            if l.contains("dark") {
                Some(true)
            } else if l.contains("light") {
                Some(false)
            } else {
                None
            }
        }
        _ => None,
    })
}

/// Tokens a theme module (MUI's `createTheme`, Chakra's `extendTheme`, a Tailwind config, a map of
/// brand colors) writes as literal values: colors, radii, font families and spacing, named by
/// their path (`palette.primary.main`, `BRAND.navy`). A dark-mode branch (`mode === 'dark' ? a : b`,
/// `...(isDark && {…})`, a `dark:` key) gives the dark value of the same name. Component style
/// overrides (`styleOverrides`, `&:hover`) aren't tokens.
pub(super) fn theme_tokens(src: &str, source: &str, out: &mut Vec<Token>, max: usize) {
    let t = lex(src);
    // (name, mode) per open brace.
    let mut stack: Vec<(String, Option<bool>)> = Vec::new();
    let mut key: Option<String> = None;
    // Tokens since the last `,`, `{` or `}`: the condition of a ternary or a `&&` spread.
    let mut since: Vec<&Tok> = Vec::new();
    // In a ternary: the mode its first branch picks, and whether we're past its `:`.
    let mut ternary: Option<(Option<bool>, bool)> = None;
    let mode_word = |s: &str| match s.to_ascii_lowercase().replace(['_', '-'], "").as_str() {
        "dark" | "darkmode" | "darkpalette" | "darktheme" => Some(true),
        "light" | "lightmode" | "lightpalette" | "lighttheme" => Some(false),
        _ => None,
    };
    let at = |j: usize| t.get(j);
    let mut i = 0;
    while i < t.len() && out.len() < max {
        let tok = &t[i];
        let prev = i.checked_sub(1).and_then(|j| t.get(j));
        match tok {
            Tok::Punct(',' | ';') => {
                key = None;
                ternary = None;
                since.clear();
            }
            Tok::Punct('{') => {
                let mode = match ternary {
                    Some((m, else_branch)) => m.map(|d| d != else_branch),
                    None if since.iter().any(|x| **x == Tok::Punct('&')) => mode_of(&since),
                    None => None,
                };
                // `palette: {`, `BRAND = {`, a branch of a ternary: the braces carry the name; a call's
                // argument (`createTheme({`) or a function body doesn't.
                let named = matches!(prev, Some(Tok::Punct(':' | '=' | '?' | '&')));
                let name = key.take().filter(|_| named).unwrap_or_default();
                stack.push((name, mode));
                ternary = None;
                since.clear();
            }
            Tok::Punct('}') => {
                stack.pop();
                key = None;
                ternary = None;
                since.clear();
            }
            // `const BRAND: Record<string, string> = {`: the name, past any type annotation.
            Tok::Word(w) if matches!(w.as_str(), "const" | "let" | "var") => {
                if let Some(Tok::Word(name)) = at(i + 1) {
                    let eq = (i + 2..(i + 40).min(t.len())).find(|&j| {
                        t[j] == Tok::Punct('=')
                            && !matches!(at(j + 1), Some(Tok::Punct('=' | '>')))
                            && !matches!(at(j - 1), Some(Tok::Punct('=' | '!' | '<' | '>')))
                    });
                    if let Some(j) = eq {
                        key = Some(name.clone());
                        ternary = None;
                        since.clear();
                        i = j + 1;
                        continue;
                    }
                }
            }
            Tok::Word(k) | Tok::Str(k)
                if at(i + 1) == Some(&Tok::Punct(':')) && matches!(prev, None | Some(Tok::Punct('{' | ','))) =>
            {
                key = Some(k.clone());
                ternary = None;
                since.clear();
                i += 2;
                continue;
            }
            Tok::Punct('?') if !matches!(at(i + 1), Some(Tok::Punct('.' | '?'))) && key.is_some() => {
                ternary = Some((mode_of(&since), false));
            }
            Tok::Punct(':') if ternary.is_some() => {
                if let Some((_, e)) = ternary.as_mut() {
                    *e = true;
                }
            }
            Tok::Str(v) | Tok::Num(v)
                if key.is_some()
                    && matches!(prev, Some(Tok::Punct(':' | '?' | '=')))
                    && (matches!(at(i + 1), Some(Tok::Punct(',' | '}' | ';' | ')')) | None)
                        || (at(i + 1) == Some(&Tok::Punct(':')) && ternary.is_some_and(|(_, e)| !e))) =>
            {
                let k = key.as_deref().unwrap_or_default();
                let number = matches!(tok, Tok::Num(_));
                let lk = k.to_ascii_lowercase();
                let kind = if !number && is_color(v) {
                    Some("color")
                } else if lk.contains("radius") {
                    Some("radius")
                } else if lk == "fontfamily" && !number {
                    Some("font")
                } else if lk == "spacing" {
                    Some("spacing")
                } else if lk.contains("shadow") && !number {
                    Some("shadow")
                } else {
                    None
                };
                let segs = stack.iter().map(|(n, _)| n.as_str()).chain([k]).filter(|n| !n.is_empty());
                let override_ = segs.clone().any(|n| {
                    n == "styleOverrides"
                        || n == "variants"
                        || n == "sx"
                        || !n.starts_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$')
                });
                if let Some(kind) = kind.filter(|_| !override_) {
                    let mut dark = stack.iter().any(|(_, m)| *m == Some(true));
                    if let Some((Some(m), e)) = ternary {
                        dark |= m != e;
                    }
                    let mut path: Vec<&str> = Vec::new();
                    for seg in segs {
                        match mode_word(seg) {
                            Some(d) => dark |= d,
                            None => path.push(seg),
                        }
                    }
                    let name = path.join(".");
                    let value = v.clone();
                    match out.iter_mut().find(|x| x.name == name) {
                        Some(x) if dark => {
                            x.dark.get_or_insert(value);
                        }
                        Some(x) => {
                            x.light.get_or_insert(value);
                        }
                        None => out.push(Token {
                            name,
                            kind,
                            light: (!dark).then(|| value.clone()),
                            dark: dark.then_some(value),
                            source: source.to_string(),
                        }),
                    }
                }
            }
            _ => {}
        }
        since.push(tok);
        i += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_theme_modules() {
        let src = r##"
import { createTheme } from '@mui/material/styles';
// brand colors
export const BRAND = { navy: '#0b1f3a', sky: `rgb(80, 160, 240)`, label: `${x}px` };
export const theme = createTheme({
  shape: { borderRadius: 8 },
  spacing: 4,
  typography: { fontFamily: '"Inter", sans-serif', fontSize: 14 },
  palette: {
    secondary: { main: mode === 'dark' ? '#ffb74d' : '#ffa726' },
    ...(mode === 'dark' && { background: { paper: '#191919' } }),
    ...(mode === 'light' && { background: { paper: '#ffffff' } }),
  },
  colorSchemes: {
    light: { palette: { primary: { main: "#1976d2" }, background: { default: '#fff' } } },
    dark: { palette: { primary: { main: "#90caf9" } } },
  },
  components: { MuiButton: { styleOverrides: { root: { textTransform: 'none', '&:hover': { color: '#123456' } } } } },
});
"##;
        let mut t = Vec::new();
        theme_tokens(src, "src/theme/theme.ts", &mut t, 100);
        let get = |n: &str| t.iter().find(|x| x.name == n).unwrap_or_else(|| panic!("{n} in {t:?}"));
        assert_eq!(get("BRAND.navy").light.as_deref(), Some("#0b1f3a"));
        assert_eq!(get("BRAND.sky").kind, "color");
        assert_eq!(get("shape.borderRadius").kind, "radius");
        assert_eq!(get("spacing").light.as_deref(), Some("4"));
        assert_eq!(get("typography.fontFamily").kind, "font");
        let primary = get("colorSchemes.palette.primary.main");
        assert_eq!((primary.light.as_deref(), primary.dark.as_deref()), (Some("#1976d2"), Some("#90caf9")));
        let secondary = get("palette.secondary.main");
        assert_eq!((secondary.light.as_deref(), secondary.dark.as_deref()), (Some("#ffa726"), Some("#ffb74d")));
        let paper = get("palette.background.paper");
        assert_eq!((paper.light.as_deref(), paper.dark.as_deref()), (Some("#ffffff"), Some("#191919")));
        assert!(!t.iter().any(|x| x.name.contains("label") || x.name.contains("textTransform")), "{t:?}");
        assert!(!t.iter().any(|x| x.name.contains('#')), "{t:?}");
    }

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

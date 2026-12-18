//! Blanking out comments by file type, so a `forbid_pattern` check with `code_only` looks at
//! code alone.

/// The code of each line with comments blanked out, by file type: C-style (`//`, `/* */`, JSX
/// `{/* */}`), `#` (Python, shell, YAML, TOML, Ruby) and `<!-- -->` (HTML, Markdown, Vue/Svelte
/// templates). String literals are kept, so `"#fff"` still matches; `//` inside a string is not a comment.
pub(crate) fn strip_comments(lines: &[&str], path: &str) -> Vec<String> {
    let ext = path.rsplit('.').next().unwrap_or("").to_ascii_lowercase();
    let hash = matches!(
        ext.as_str(),
        "py" | "sh"
            | "bash"
            | "zsh"
            | "yaml"
            | "yml"
            | "toml"
            | "rb"
            | "pl"
            | "r"
            | "cfg"
            | "ini"
            | "dockerfile"
            | "mk"
    ) || path.ends_with("Makefile")
        || path.ends_with("Dockerfile");
    let html = matches!(ext.as_str(), "html" | "htm" | "md" | "mdx" | "vue" | "svelte" | "xml" | "svg");
    let cstyle = !hash;
    let mut out = Vec::with_capacity(lines.len());
    let mut in_block = false; // inside /* */
    let mut in_html = false; // inside <!-- -->
    for l in lines {
        let b = l.as_bytes();
        let mut o = String::with_capacity(l.len());
        let mut quote: Option<u8> = None;
        let mut k = 0;
        while k < b.len() {
            let c = b[k];
            let rest = &l[k..];
            if in_block {
                if rest.starts_with("*/") {
                    in_block = false;
                    k += 2;
                } else {
                    k += rest.chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if in_html {
                if rest.starts_with("-->") {
                    in_html = false;
                    k += 3;
                } else {
                    k += rest.chars().next().map_or(1, char::len_utf8);
                }
                continue;
            }
            if let Some(q) = quote {
                let ch = rest.chars().next().unwrap_or(' ');
                o.push(ch);
                k += ch.len_utf8();
                if c == b'\\' && k < b.len() {
                    let next = l[k..].chars().next().unwrap_or(' ');
                    o.push(next);
                    k += next.len_utf8();
                    continue;
                }
                if c == q {
                    quote = None;
                }
                continue;
            }
            if c == b'"' || c == b'\'' || c == b'`' {
                quote = Some(c);
                o.push(c as char);
                k += 1;
                continue;
            }
            if cstyle && rest.starts_with("//") {
                break;
            }
            if cstyle && rest.starts_with("/*") {
                in_block = true;
                k += 2;
                continue;
            }
            if hash && c == b'#' {
                break;
            }
            if html && rest.starts_with("<!--") {
                in_html = true;
                k += 4;
                continue;
            }
            // Keep multi-byte characters intact.
            let ch = rest.chars().next().unwrap_or(' ');
            o.push(ch);
            k += ch.len_utf8();
        }
        // Template literals span lines; an unclosed ' or " ends at the line.
        out.push(o);
    }
    out
}

#[cfg(test)]
mod strip_tests {
    use super::strip_comments;

    #[test]
    fn strips_comments_keeps_strings() {
        let src = [
            "const a = \"#fff\" // was #000",
            "/** PR #150 and `#e53935` */",
            "/* start",
            "   #1976d2 inside */ const b = 'x'",
            "const url = \"https://x.dev/#abc\"",
            "{/* JSX #123 */}<p>ok</p>",
            "/* — é #abc */ const c = \"é—\\\"#0f0\" // ünï #fff",
        ];
        let out = strip_comments(&src, "a.tsx");
        assert_eq!(out[0].trim_end(), "const a = \"#fff\"");
        assert_eq!(out[1].trim(), "");
        assert_eq!(out[2].trim(), "const b = 'x'".replace("const b = 'x'", "").as_str());
        assert_eq!(out[3].trim(), "const b = 'x'");
        assert!(out[4].contains("https://x.dev/#abc"));
        assert_eq!(out[5], "{}<p>ok</p>");
        assert_eq!(out[6].trim(), "const c = \"é—\\\"#0f0\"");
        let py = strip_comments(&["x = '#fff'  # red"], "a.py");
        assert_eq!(py[0].trim_end(), "x = '#fff'");
    }
}

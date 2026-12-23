//! The words of a report: made safe to keep and to show, and compared with another's.

use std::collections::BTreeSet;

/// Characters that move the cursor, hide text or change its direction.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}')
}

/// One line without control or invisible characters, tokens hidden, `max` characters at most.
pub fn clean(s: &str, max: usize) -> String {
    let seen: String =
        s.chars().filter_map(|c| if c.is_whitespace() { Some(' ') } else { (!unseen(c)).then_some(c) }).collect();
    let line = seen.split_whitespace().map(hide_token).collect::<Vec<_>>().join(" ");
    if line.chars().count() <= max { line } else { line.chars().take(max - 1).chain(['…']).collect() }
}

const HIDDEN: &str = "[secret]";

/// A word without the credentials it holds, by what they look like. The values gittem knows are
/// taken out before this by the secrets store.
fn hide_token(word: &str) -> String {
    const STARTS: &[&str] = &[
        "sk-",
        "sk_",
        "pk_",
        "rk_",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "glpat-",
        "xoxa-",
        "xoxb-",
        "xoxp-",
        "xoxs-",
        "AKIA",
        "ASIA",
        "AIza",
        "eyJ",
        "gt_",
    ];
    let inside = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.');
    let mut out = String::with_capacity(word.len());
    let mut rest = word;
    while !rest.is_empty() {
        let n = rest.find(|c: char| !inside(c)).unwrap_or(rest.len());
        let (piece, after) = rest.split_at(n);
        let known = piece.len() >= 16
            && piece.bytes().any(|b| b.is_ascii_digit())
            && STARTS.iter().any(|s| piece.starts_with(s));
        let named = out.trim_end_matches(['"', '\'']).strip_suffix(['=', ':']).is_some_and(|name| {
            let name = name.trim_end_matches(['"', '\'']).to_ascii_lowercase();
            ["password", "passwd", "secret", "token", "api_key", "apikey", "api-key"].iter().any(|k| name.ends_with(k))
        });
        out.push_str(if known || (named && piece.len() >= 6) { HIDDEN } else { piece });
        let next = after.find(inside).unwrap_or(after.len());
        out.push_str(&after[..next]);
        rest = &after[next..];
    }
    // `scheme://user:password@host`
    if let Some((scheme, after)) = out.split_once("://")
        && let Some((user, host)) = after.split('/').next().unwrap_or("").rsplit_once('@')
        && user.contains(':')
    {
        let path = &after[user.len() + 1 + host.len()..];
        return format!("{scheme}://{HIDDEN}@{host}{path}");
    }
    out
}

/// The words that carry a sentence.
fn telling(s: &str) -> BTreeSet<String> {
    const FILLER: &[&str] =
        &["the", "and", "that", "this", "was", "for", "with", "but", "its", "are", "has", "not", "you", "gittem"];
    s.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2 && !FILLER.contains(w))
        .map(|w| if w.len() > 4 { w.trim_end_matches('s') } else { w }.to_string())
        .collect()
}

/// Whether two reports say the same thing, in about the same words.
pub fn same(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let (a, b) = (telling(a), telling(b));
    let shared = a.intersection(&b).count();
    let (small, all) = (a.len().min(b.len()), a.union(&b).count());
    // A few words in common are a subject; most of the shorter one's are the same report.
    shared >= 4 && shared * 10 >= small * 6 && shared * 10 >= all * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_agents_write_is_one_plain_line() {
        assert_eq!(clean("  a\n\tb\u{1b}[31mred\u{7} \u{202e}x\u{200b}y ", 100), "a b[31mred xy");
        let long = clean(&"word ".repeat(200), 50);
        assert_eq!((long.chars().count(), long.ends_with('…')), (50, true));
    }

    #[test]
    fn tokens_are_hidden_and_names_are_not() {
        let hidden = |s: &str| clean(s, 500);
        let gh = format!("ghp_{}", "a1B2c3D4e5F6g7H8");
        assert_eq!(hidden(&format!("sent ({gh}) twice")), "sent ([secret]) twice");
        assert_eq!(
            hidden("API_TOKEN=hunter22 and password:\"hunter22\""),
            "API_TOKEN=[secret] and password:\"[secret]\""
        );
        assert_eq!(hidden("postgres://shop:hunter22@db.example/orders"), "postgres://[secret]@db.example/orders");
        for same in ["test_flush_retries_3_times_then_gives_up", "see https://gittem.com/docs", "token: none", "a@b.c"]
        {
            assert_eq!(hidden(same), same);
        }
    }

    #[test]
    fn the_same_report_in_other_words() {
        assert!(same(
            "The hook said my own failing test fails on the base too",
            "hook says my failing test also fails on the base, it doesn't"
        ));
        assert!(!same(
            "gm tool needs a hub token for local tools",
            "gm tool should list its arguments for local tools"
        ));
        assert!(!same("wrong", "wrong branch"));
    }
}

//! Finding a secret's value inside another variable: as it is, percent-encoded as in a URL, or
//! escaped as in JSON. Which characters an encoder escapes differs, so each may or may not be.

/// A shorter value would match ordinary text inside others.
const SHORTEST: usize = 8;

/// Whether `text` is `value` or has a copy of it inside.
pub(super) fn holds(text: &str, value: &str) -> bool {
    text == value || find(text, value, 0).is_some()
}

/// `text` with every copy of `value` replaced, or None when it has none.
pub(super) fn replace(text: &str, value: &str, with: &str) -> Option<String> {
    if text == value {
        return Some(with.into());
    }
    let (mut out, mut from) = (String::new(), 0);
    while let Some((start, end)) = find(text, value, from) {
        out.push_str(&text[from..start]);
        out.push_str(with);
        from = end;
    }
    (from > 0).then(|| out + &text[from..])
}

fn find(text: &str, value: &str, from: usize) -> Option<(usize, usize)> {
    if value.len() < SHORTEST {
        return None;
    }
    let t = text.as_bytes();
    (from..t.len()).filter(|at| text.is_char_boundary(*at)).find_map(|at| {
        let len = [raw, percent, json].iter().find_map(|next| length(&t[at..], value.as_bytes(), *next))?;
        Some((at, at + len))
    })
}

/// One character as written: the bytes it stands for, how many of them, and its length.
type Next = fn(&[u8]) -> Option<([u8; 4], usize, usize)>;

/// How much of the start of `t` is `value`, read with `next`.
fn length(t: &[u8], value: &[u8], next: Next) -> Option<usize> {
    let (mut at, mut seen) = (0, 0);
    while seen < value.len() {
        let (bytes, n, len) = next(&t[at..])?;
        if !value[seen..].starts_with(&bytes[..n]) {
            return None;
        }
        (at, seen) = (at + len, seen + n);
    }
    Some(at)
}

fn raw(t: &[u8]) -> Option<([u8; 4], usize, usize)> {
    Some(([*t.first()?, 0, 0, 0], 1, 1))
}

fn hex(t: &[u8]) -> Option<u32> {
    let digits = t.iter().all(u8::is_ascii_hexdigit).then_some(t)?;
    u32::from_str_radix(std::str::from_utf8(digits).ok()?, 16).ok()
}

fn percent(t: &[u8]) -> Option<([u8; 4], usize, usize)> {
    match t.get(1..3).filter(|_| t[0] == b'%').and_then(hex) {
        Some(b) => Some(([b as u8, 0, 0, 0], 1, 3)),
        None => raw(t),
    }
}

fn json(t: &[u8]) -> Option<([u8; 4], usize, usize)> {
    if t.first() != Some(&b'\\') {
        return raw(t);
    }
    let c = match t.get(1)? {
        b'n' => b'\n',
        b'r' => b'\r',
        b't' => b'\t',
        b'b' => 8,
        b'f' => 12,
        b'u' => {
            let mut bytes = [0; 4];
            let n = char::from_u32(hex(t.get(2..6)?)?)?.encode_utf8(&mut bytes).len();
            return Some((bytes, n, 6));
        }
        c => *c,
    };
    Some(([c, 0, 0, 0], 1, 2))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_copy_is_found_however_it_is_escaped() {
        let v = "p@ss/w\u{f6}rd\n+4%2";
        for (text, want) in [
            (format!("a {v} b {v}"), "a X b X"),
            ("https://u:p%40ss%2Fw%C3%B6rd%0A%2B4%252@h/x".into(), "https://u:X@h/x"),
            // Lower case, and only what this encoder escapes.
            ("https://u:p%40ss/w%c3%b6rd%0a+4%252@h/x".into(), "https://u:X@h/x"),
            (r#"{"k":"p@ss\/w\u00f6rd\n+4%2"}"#.into(), r#"{"k":"X"}"#),
            (format!("{{\"k\":{}}}", serde_json::to_string(v).unwrap()), r#"{"k":"X"}"#),
        ] {
            assert!(holds(&text, v), "{text}");
            assert_eq!(replace(&text, v, "X").as_deref(), Some(want));
        }
        assert_eq!(replace("p@ss/word", v, "X"), None);
        assert_eq!(replace("%", v, "X"), None);
        // A short value counts as a whole variable only.
        assert!(holds("5432", "5432") && !holds("port 5432", "5432"));
    }
}

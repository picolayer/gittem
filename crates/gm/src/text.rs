//! Small text encodings and formats shared across gm.

/// Lowercase hex of `bytes`.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// `s` percent-encoded for a URL path or query, keeping `/`.
pub fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-_.~/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// A duration for people: `4.2 s`, or `3m07s` from a minute on.
pub fn secs(s: f64) -> String {
    if s < 60.0 { format!("{s:.1} s") } else { format!("{}m{:02}s", (s / 60.0) as u64, (s % 60.0) as u64) }
}

/// A hash for telling texts apart within this process. It may change between builds, so it is
/// never stored.
pub fn hash(s: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// One simple command of a command line.
#[derive(Debug, Clone, PartialEq)]
pub struct ShellCommand {
    pub words: Vec<String>,
    /// It reads the command before it through a pipe: `make | grep error`.
    pub piped: bool,
    /// It was sent to the background with a lone `&`.
    pub background: bool,
}

/// A command line's simple commands, split at unquoted `|`, `;`, `&` and newlines, with quotes and
/// backslashes as a POSIX shell reads them. `$(…)` and redirections aren't interpreted.
pub fn shell_commands(line: &str) -> Vec<ShellCommand> {
    let (mut out, mut cmd, mut word) = (Vec::<ShellCommand>::new(), Vec::new(), None::<String>);
    let (mut piped, mut prev) = (false, '\0');
    let mut it = line.chars().peekable();
    while let Some(c) = it.next() {
        match c {
            '\'' => {
                let w = word.get_or_insert_with(String::new);
                for d in it.by_ref() {
                    if d == '\'' {
                        break;
                    }
                    w.push(d);
                }
            }
            '"' => {
                let w = word.get_or_insert_with(String::new);
                while let Some(d) = it.next() {
                    match d {
                        '"' => break,
                        '\\' => {
                            if let Some(e) = it.next() {
                                if !matches!(e, '"' | '\\' | '$' | '`') {
                                    w.push('\\');
                                }
                                w.push(e);
                            }
                        }
                        _ => w.push(d),
                    }
                }
            }
            '\\' => {
                if let Some(e) = it.next() {
                    word.get_or_insert_with(String::new).push(e);
                }
            }
            // `2>&1`, `>&2` and `&>log` redirect; they don't end a command.
            '&' if matches!(prev, '>' | '<') || it.peek() == Some(&'>') => word.get_or_insert_with(String::new).push(c),
            '|' | ';' | '&' | '\n' => {
                cmd.extend(word.take());
                // A lone `&` ends a command that runs in the background; `&&` and `|&` don't.
                let background = c == '&' && prev != '&' && prev != '|' && it.peek() != Some(&'&');
                if !cmd.is_empty() {
                    out.push(ShellCommand { words: std::mem::take(&mut cmd), piped, background });
                } else if background && let Some(last) = out.last_mut() {
                    last.background = true;
                }
                // A lone `|` (or `|&`) pipes; `||` runs the next command on its own.
                if !(c == '&' && prev == '|') {
                    piped = c == '|' && prev != '|' && it.peek() != Some(&'|');
                }
            }
            c if c.is_whitespace() => cmd.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
        prev = c;
    }
    cmd.extend(word.take());
    if !cmd.is_empty() {
        out.push(ShellCommand { words: cmd, piped, background: false });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_formats() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
        assert_eq!(urlencode("a b/c?d=é"), "a%20b/c%3Fd%3D%C3%A9");
        assert_eq!(secs(4.24), "4.2 s");
        assert_eq!(secs(187.0), "3m07s");
        assert_eq!(hash("a"), hash("a"));
    }
}

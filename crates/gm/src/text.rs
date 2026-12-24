//! Small text encodings and formats shared across gm.

mod expand;

pub use expand::{OUTPUT, VAR, expanded, steps};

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

/// A character nobody sees, or that changes how the text around it is shown: control characters
/// (a terminal obeys them), the marks that turn the direction of text around, and spaces of no
/// width.
pub fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
            | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{feff}' | '\u{ffa0}' | '\u{fff9}'..='\u{fffb}'
            | '\u{e0000}'..='\u{e007f}')
}

/// Text from somebody else, for a person who decides by it: what can't be seen is written out,
/// like `\u{202e}` or `\n`, so it is one line and nothing in it is hidden or moved.
pub fn visible(s: &str) -> String {
    s.chars().map(|c| if unseen(c) { c.escape_default().to_string() } else { c.to_string() }).collect()
}

/// [`visible`], with the lines and tabs of a script left as they are.
pub fn visible_lines(s: &str) -> String {
    let one = |c: char| if unseen(c) && !matches!(c, '\n' | '\t') { visible(&c.to_string()) } else { c.to_string() };
    s.chars().map(one).collect()
}

/// A command as a shell would read it back, so `sh -c 'a b'` and `sh -c a b` look different.
pub fn command_line(words: &[String]) -> String {
    let quote = |w: &String| if w.is_empty() { "''".into() } else { crate::impact::shell_quote(w) };
    words.iter().map(quote).collect::<Vec<_>>().join(" ")
}

/// The word of `known` that `word` is probably a typo of, if one is close.
pub fn nearest<'a>(word: &str, known: &[&'a str]) -> Option<&'a str> {
    let plain = |s: &str| s.to_lowercase().replace(['-', ' '], "_").chars().take(64).collect::<Vec<char>>();
    let w = plain(word);
    let edits = |k: &str| {
        let k = plain(k);
        let mut row: Vec<usize> = (0..=k.len()).collect();
        for (i, a) in w.iter().enumerate() {
            let mut diagonal = std::mem::replace(&mut row[0], i + 1);
            for (j, b) in k.iter().enumerate() {
                let change = diagonal + usize::from(a != b);
                diagonal = row[j + 1];
                row[j + 1] = change.min(diagonal + 1).min(row[j] + 1);
            }
        }
        row[k.len()]
    };
    let near = known.iter().map(|k| (edits(k), *k)).min_by_key(|(n, _)| *n);
    near.filter(|(n, k)| *n <= 1 + k.len() / 4).map(|(_, k)| k)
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
    pub joined: Joined,
    /// The subshells it's in, outermost first, each by the number of its first command.
    pub subshells: Vec<usize>,
    /// It ran inside the command after it, in a `$(…)` (read by [`expanded`] only).
    pub inner: bool,
}

/// How a command follows the one before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joined {
    /// Whatever that one did: the first command, or after `;`, `&`, `|` or a newline.
    Then,
    /// `&&`: only when it succeeded.
    And,
    /// `||`: only when it failed.
    Or,
}

/// A command line's simple commands, split at unquoted `|`, `;`, `&` and newlines, with quotes and
/// backslashes as a POSIX shell reads them, and `#` comments and here-document bodies left out.
/// `$(…)` and other redirections aren't interpreted.
pub fn shell_commands(line: &str) -> Vec<ShellCommand> {
    let (mut out, mut cmd, mut word) = (Vec::<ShellCommand>::new(), Vec::new(), None::<String>);
    let (mut piped, mut prev, mut joined) = (false, '\0', Joined::Then);
    // Open parentheses: a subshell's holds the number of its first command, `$(` and the like None.
    let mut parens: Vec<Option<usize>> = Vec::new();
    // The first command of the subshell that just closed: a `&` after it is for all of them.
    let mut group: Option<usize> = None;
    // Here-documents opened on this line, read after its newline: (delimiter, tabs stripped).
    let mut heredocs: Vec<(String, bool)> = Vec::new();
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
            // `<<EOF`, `<<'EOF'`, `<<-EOF`: the body that follows the line is text, not commands.
            // `<<<` is a here-string, read as a word.
            '<' if it.peek() == Some(&'<') => {
                it.next();
                if it.peek() == Some(&'<') {
                    it.next();
                    continue;
                }
                let tabs = it.next_if_eq(&'-').is_some();
                while it.next_if(|d| *d == ' ' || *d == '\t').is_some() {}
                let mut delim = String::new();
                while let Some(d) = it.next_if(|d| !d.is_whitespace() && !"|;&<>()".contains(*d)) {
                    if !matches!(d, '\'' | '"' | '\\') {
                        delim.push(d);
                    }
                }
                if !delim.is_empty() {
                    heredocs.push((delim, tabs));
                }
                cmd.extend(word.take());
            }
            // A `#` that starts a word starts a comment, to the end of the line: `npm ci  # deps`.
            '#' if word.is_none() => {
                while it.peek().is_some_and(|d| *d != '\n') {
                    it.next();
                }
            }
            // `2>&1`, `>&2` and `&>log` redirect; they don't end a command.
            '&' if matches!(prev, '>' | '<') || it.peek() == Some(&'>') => word.get_or_insert_with(String::new).push(c),
            '(' if word.is_none() && cmd.is_empty() => parens.push(Some(out.len())),
            '(' => {
                parens.push(None);
                word.get_or_insert_with(String::new).push(c);
            }
            // The end of a subshell; any other `)` (`$(…)`, a `case` label) is part of its word.
            ')' if parens.last().copied().flatten().is_some() => {
                cmd.extend(word.take());
                if !cmd.is_empty() {
                    let subshells = parens.iter().flatten().copied().collect();
                    let words = std::mem::take(&mut cmd);
                    out.push(ShellCommand { words, piped, background: false, joined, subshells, inner: false });
                }
                group = parens.pop().flatten();
            }
            ')' if parens.pop().is_some() => word.get_or_insert_with(String::new).push(c),
            '|' | ';' | '&' | '\n' => {
                cmd.extend(word.take());
                // What follows a subshell can only be its redirections: `(npm run dev) >log &`.
                let group = group.take();
                if group.is_some() {
                    cmd.clear();
                }
                // A lone `&` ends a command that runs in the background; `&&` and `|&` don't.
                let blank = cmd.is_empty() && group.is_none();
                let background = c == '&' && prev != '&' && prev != '|' && it.peek() != Some(&'&');
                if !cmd.is_empty() {
                    let subshells = parens.iter().flatten().copied().collect();
                    out.push(ShellCommand {
                        words: std::mem::take(&mut cmd),
                        piped,
                        background,
                        joined,
                        subshells,
                        inner: false,
                    });
                } else if background {
                    let first = group.unwrap_or(out.len().saturating_sub(1));
                    out[first..].iter_mut().for_each(|c| c.background = true);
                }
                // A lone `|` (or `|&`) pipes; `||` runs the next command on its own.
                if !(c == '&' && prev == '|') {
                    piped = c == '|' && prev != '|' && it.peek() != Some(&'|');
                }
                joined = match (prev, c) {
                    ('&', '&') => Joined::And,
                    ('|', '|') => Joined::Or,
                    // A line may break after `&&` and `||`.
                    (_, '\n') if blank => joined,
                    _ => Joined::Then,
                };
                if c == '\n' {
                    for (delim, tabs) in std::mem::take(&mut heredocs) {
                        loop {
                            let body: String = std::iter::from_fn(|| it.next_if(|d| *d != '\n')).collect();
                            let ended = it.next().is_none();
                            let l = body.trim_end_matches('\r');
                            if (if tabs { l.trim_start_matches('\t') } else { l }) == delim || ended {
                                break;
                            }
                        }
                    }
                }
            }
            c if c.is_whitespace() => cmd.extend(word.take()),
            c => word.get_or_insert_with(String::new).push(c),
        }
        prev = c;
    }
    cmd.extend(word.take());
    if !cmd.is_empty() && group.is_none() {
        let subshells = parens.iter().flatten().copied().collect();
        out.push(ShellCommand { words: cmd, piped, background: false, joined, subshells, inner: false });
    }
    out
}

/// A simple command with what runs it peeled off: a `case` arm's label, `FOO=1` assignments,
/// redirections, and wrappers that run the command after them (`sudo`, `time`, `env A=1`,
/// `timeout 60`, `nice -n 5`, retry scripts, `xargs`, `nohup`, `npx`).
#[derive(Debug, Default, PartialEq)]
pub struct Peeled<'a> {
    pub assigned: Vec<&'a str>,
    /// The program and its arguments.
    pub rest: Vec<&'a str>,
    /// Sent to the background: a lone `&`, `nohup` or `setsid`.
    pub background: bool,
    /// Run by `xargs`: the file it reads the arguments it adds from (`-a`), None for its input.
    pub fed: Option<Option<&'a str>>,
}

pub fn peel<'a>(words: &[&'a str], background: bool) -> Peeled<'a> {
    let mut words = words;
    // Shell keywords before the command: `until docker exec db true; do sleep 1; done`, `if ! docker ps`.
    while words.len() > 1 && matches!(words[0], "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{")
    {
        words = &words[1..];
    }
    // A `case` arm's label: `dnf)  dnf install -y git ;;`.
    if words.len() > 1 && words[0].ends_with(')') && !words[0].contains('(') {
        words = &words[1..];
    }
    let assigned = words.iter().take_while(|w| is_assignment(w)).count();
    let plain = without_redirects(&words[assigned..]);
    let mut rest = plain.as_slice();
    let (mut background, mut fed) = (background, None);
    while let Some((w, tail)) = rest.split_first() {
        match w.rsplit('/').next().unwrap_or(w) {
            "sudo" | "time" | "exec" | "command" => rest = tail,
            "xargs" => {
                let (skip, file) = xargs_options(tail);
                fed = Some(file);
                rest = &tail[skip..];
            }
            // `timeout 300 cmd`, `nice -n 10 cmd`, `retry -t 3 cmd`, `./ci/apt-retry.sh cmd`.
            n if matches!(n, "timeout" | "nice") || n.contains("retry") => {
                rest = &tail[wrapper_options(n, tail)..];
            }
            "nohup" | "setsid" => {
                background = true;
                rest = tail;
            }
            "env" => rest = &tail[tail.iter().take_while(|w| is_assignment(w)).count()..],
            "npx" | "bunx" | "pnpx" => rest = &tail[tail.iter().take_while(|w| w.starts_with('-')).count()..],
            _ => break,
        }
    }
    Peeled { assigned: words[..assigned].to_vec(), rest: rest.to_vec(), background, fed }
}

/// How many words of `timeout`, `nice` or a retry script come before the command it runs.
pub fn wrapper_options(name: &str, tail: &[&str]) -> usize {
    let valued: &[&str] = match name {
        "timeout" => &["-s", "--signal", "-k", "--kill-after"],
        "nice" => &["-n", "--adjustment"],
        _ => &["-t", "--times", "-n", "--tries", "-d", "--delay", "-s", "--sleep"],
    };
    let mut i = 0;
    while let Some(a) = tail.get(i) {
        if valued.contains(a) {
            i += 2;
        } else if a.starts_with('-') || a.chars().next().is_some_and(|c| c.is_ascii_digit()) {
            i += 1;
        } else {
            break;
        }
    }
    i.min(tail.len())
}

/// The words without redirections (`> log`, `2>&1`, `<in`).
pub fn without_redirects<'a>(words: &[&'a str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut it = words.iter();
    while let Some(w) = it.next() {
        let digits = w.trim_start_matches(|c: char| c.is_ascii_digit());
        let redirect = digits.starts_with(['>', '<']) || w.starts_with("&>");
        if !redirect {
            out.push(*w);
        } else if matches!(digits.trim_start_matches('&'), ">" | ">>" | "<" | "<<" | "<<<") {
            it.next(); // its file is the next word
        }
    }
    out
}

pub fn is_assignment(w: &str) -> bool {
    w.split_once('=').is_some_and(|(k, _)| !k.is_empty() && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// How many words of `xargs`'s options come before its command, and the file `-a` reads.
pub fn xargs_options<'a>(args: &[&'a str]) -> (usize, Option<&'a str>) {
    let valued =
        ["-a", "-d", "-E", "-I", "-L", "-n", "-P", "-s", "--arg-file", "--delimiter", "--max-args", "--max-procs"];
    let (mut i, mut file) = (0, None);
    while let Some(a) = args.get(i) {
        if *a == "--" {
            return (i + 1, file);
        }
        if !a.starts_with('-') {
            break;
        }
        if let Some(f) = a.strip_prefix("--arg-file=") {
            file = Some(f);
        }
        if valued.contains(a) {
            if matches!(*a, "-a" | "--arg-file") {
                file = args.get(i + 1).copied();
            }
            i += 1;
        }
        i += 1;
    }
    (i.min(args.len()), file)
}

/// Whether a YAML file sets the switch `key: value` on a line of its own, read without parsing
/// the file, so a mistake elsewhere in it doesn't turn the switch off. Spaces don't matter, and
/// neither does a comment after the value (`diagnostics: off  # slow in this repo`).
pub fn yaml_switch(yaml: &str, key: &str, value: &str) -> bool {
    let want = format!("{key}:{value}");
    yaml.lines().any(|l| {
        let code = l.split_once(" #").or_else(|| l.split_once("\t#")).map_or(l, |(c, _)| c);
        code.split_whitespace().collect::<String>() == want
    })
}

/// `12,345`.
pub fn thousands(n: u64) -> String {
    let d = n.to_string();
    let mut out = String::with_capacity(d.len() + d.len() / 3);
    for (i, c) in d.chars().enumerate() {
        if i > 0 && (d.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_a_switch_with_a_comment_after_it() {
        let y = "version: 1\ndiagnostics: off  # slow here\ncoverage:track\n# coverage: off\n";
        assert!(yaml_switch(y, "diagnostics", "off"));
        assert!(yaml_switch(y, "coverage", "track"));
        assert!(!yaml_switch(y, "coverage", "off"), "a commented-out line isn't a setting");
        assert!(!yaml_switch("diagnostics: offline\n", "diagnostics", "off"));
    }

    #[test]
    fn what_cant_be_seen_is_written_out() {
        let trick = "make\u{202e}tset\u{2066} \x1b[2Aok\rno\u{200b}\u{e0041}\nnext\tcaf\u{e9} \u{5d0}";
        assert_eq!(
            visible(trick),
            "make\\u{202e}tset\\u{2066} \\u{1b}[2Aok\\rno\\u{200b}\\u{e0041}\\nnext\\tcaf\u{e9} \u{5d0}"
        );
        assert_eq!(visible_lines("a\r\nb\tc"), "a\\r\nb\tc");
        let words = ["sh", "-c", "echo a; b", ""].map(String::from);
        assert_eq!(command_line(&words), "sh -c 'echo a; b' ''");
    }

    #[test]
    fn encodes_and_formats() {
        assert_eq!(hex(&[0, 15, 255]), "000fff");
        assert_eq!(urlencode("a b/c?d=é"), "a%20b/c%3Fd%3D%C3%A9");
        assert_eq!(secs(4.24), "4.2 s");
        assert_eq!(secs(187.0), "3m07s");
        assert_eq!(hash("a"), hash("a"));
    }

    #[test]
    fn comments_are_not_arguments() {
        let words = |l: &str| shell_commands(l).into_iter().map(|c| c.words.join(" ")).collect::<Vec<_>>();
        assert_eq!(words("uv tool install ruff@latest  # Install Ruff globally."), ["uv tool install ruff@latest"]);
        assert_eq!(words("# just a comment\nnpm ci"), ["npm ci"]);
        // Not a comment: inside a word, or quoted.
        assert_eq!(words("curl https://x.dev/a#frag 'b # c'"), ["curl https://x.dev/a#frag b # c"]);
    }

    #[test]
    fn a_typo_finds_the_word_it_was() {
        let known = ["source", "stages", "default_stage", "personal", "agents", "apps"];
        for (typo, word) in [("agent", "agents"), ("Default-Stage", "default_stage"), ("persnal", "personal")] {
            assert_eq!(nearest(typo, &known), Some(word));
        }
        assert_eq!((nearest("version", &known), nearest("", &known), nearest("x", &[])), (None, None, None));
    }

    #[test]
    fn here_documents_are_text() {
        let cmds = shell_commands("python3 - <<'EOF'\nlet v = f(&mut d) & g();\nEOF\nnpm ci &");
        let words: Vec<_> = cmds.iter().map(|c| (c.words.join(" "), c.background)).collect();
        assert_eq!(words, [("python3 -".to_string(), false), ("npm ci".to_string(), true)]);
        // `<<-` strips the body's leading tabs, a body left open runs to the end, and `<<<` is a
        // here-string.
        assert_eq!(shell_commands("cat <<-END | wc -l\n\tx & y\n\tEND\nls").len(), 3);
        assert_eq!(shell_commands("cat <<EOF\na & b").len(), 1);
        // A subshell's parentheses aren't its commands', and a `&` after it is for all of them.
        let read = |l: &str| {
            let cmds = shell_commands(l).into_iter();
            cmds.map(|c| format!("{}{}", c.words.join(" "), if c.background { " &" } else { "" })).collect::<Vec<_>>()
        };
        assert_eq!(read("ls; (cd web && npm run dev) >log 2>&1 & wait"), ["ls", "cd web &", "npm run dev &", "wait"]);
        assert_eq!(read("(make | tail -3)\nls &"), ["make", "tail -3", "ls &"]);
        assert_eq!(read("echo $(date) a(b) & x"), ["echo $(date) a(b) &", "x"]);
        assert_eq!(read("dnf) dnf install -y git ;;"), ["dnf) dnf install -y git"]);
        let how = |l: &str| shell_commands(l).into_iter().map(|c| (c.joined, c.subshells)).collect::<Vec<_>>();
        use Joined::{And, Or, Then};
        assert_eq!(how("a && b || c; d"), [(Then, vec![]), (And, vec![]), (Or, vec![]), (Then, vec![])]);
        assert_eq!(how("a &&\n b\nc | d"), [(Then, vec![]), (And, vec![]), (Then, vec![]), (Then, vec![])]);
        assert_eq!(
            how("a && (b; (c) && d) && e"),
            [(Then, vec![]), (And, vec![1]), (Then, vec![1, 2]), (And, vec![1]), (And, vec![])]
        );
        assert_eq!(shell_commands("grep x <<< \"a & b\"")[0].words, ["grep", "x", "a & b"]);
    }
}

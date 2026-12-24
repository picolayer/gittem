//! A command line as the commands it runs: the ones inside `$(…)` and backticks too, a `for` over
//! written-out words once for each word, and the variables the line sets itself filled in. A value
//! only a shell can work out stays as it's written.

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use super::{ShellCommand, is_assignment, shell_commands};

/// `$NAME`, `${NAME}`, `${NAME:-x}` or `$1`.
pub static VAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$(?:\{([A-Za-z_]\w*)([^}]*)\}|([A-Za-z_]\w*|\d+))").unwrap());

/// What stands for a command's output in the words of the command that uses it.
pub const OUTPUT: &str = "$(…)";
/// Marks where one was while the line is split, with its number.
const MARK: char = '\u{1}';
/// Commands read from one line, at most: loops in loops multiply.
const MOST: usize = 200;

/// The commands a command line runs, in order, with the ones inside others before them.
pub fn expanded(line: &str) -> Vec<ShellCommand> {
    let mut out = Vec::new();
    run(line, &mut HashMap::new(), Some(0), &mut out);
    out
}

/// The commands the shell itself goes through: [`expanded`] without the ones inside others, which
/// run in shells of their own.
pub fn steps(line: &str) -> Vec<ShellCommand> {
    let mut out = Vec::new();
    run(line, &mut HashMap::new(), None, &mut out);
    out
}

/// `depth`: how deep inside other commands this is; None leaves the inner ones out.
fn run(line: &str, known: &mut HashMap<String, String>, depth: Option<usize>, out: &mut Vec<ShellCommand>) {
    let mut inner = Vec::new();
    let chars: Vec<char> = line.chars().filter(|c| *c != MARK).collect();
    let plain = Scan { c: &chars, i: 0 }.outer(None, &mut inner);
    commands(&shell_commands(&plain), &inner, known, depth, out);
}

fn commands(
    all: &[ShellCommand],
    inner: &[String],
    known: &mut HashMap<String, String>,
    depth: Option<usize>,
    out: &mut Vec<ShellCommand>,
) {
    let mut i = 0;
    while let Some(c) = all.get(i) {
        i += 1;
        if out.len() >= MOST {
            return;
        }
        let mut c = c.clone();
        // What a command inside prints is worked out first.
        for w in &c.words {
            for n in w.split(MARK).skip(1).step_by(2).filter_map(|n| n.parse::<usize>().ok()) {
                if let (Some(cmd), Some(d)) = (inner.get(n), depth.filter(|d| *d < 5)) {
                    let first = out.len();
                    run(cmd, &mut known.clone(), Some(d + 1), out);
                    out.iter_mut().skip(first).for_each(|c| c.inner = true);
                }
            }
        }
        for w in &mut c.words {
            if w.contains(MARK) {
                *w = w.split(MARK).enumerate().map(|(n, part)| if n % 2 == 0 { part } else { OUTPUT }).collect();
            }
            if w.contains('$') && !known.is_empty() {
                *w = fill(w, known);
            }
        }
        if let Some((name, words)) = literal_loop(&c)
            && let Some(len) = body(&all[i..])
        {
            let within = &all[i..i + len];
            for w in words {
                known.insert(name.clone(), w);
                let first = out.len();
                commands(within, inner, known, depth, out);
                for c in out.iter_mut().skip(first).filter(|c| c.words.len() > 1 && c.words[0] == "do") {
                    c.words.remove(0);
                }
            }
            i += len + 1;
            continue;
        }
        // `do N=9`, `then N=9`.
        let words: Vec<&str> = c.words.iter().map(String::as_str).skip_while(|w| keyword(w)).collect();
        let set = match words.split_first() {
            Some((&("export" | "local" | "readonly" | "declare"), rest)) => rest,
            Some((&"for", rest)) => {
                if let Some(name) = rest.first() {
                    known.remove(*name);
                }
                &[]
            }
            _ => &words[..],
        };
        if set.iter().all(|w| is_assignment(w)) {
            for (k, v) in set.iter().filter_map(|w| w.split_once('=')) {
                if v.contains(['$', '`']) {
                    known.remove(k);
                } else {
                    known.insert(k.into(), v.into());
                }
            }
        }
        out.push(c);
    }
}

fn keyword(w: &str) -> bool {
    matches!(w, "if" | "then" | "else" | "elif" | "while" | "until" | "do" | "!" | "{")
}

fn fill(w: &str, known: &HashMap<String, String>) -> String {
    VAR.replace_all(w, |m: &Captures| {
        let plain = m.get(2).is_none_or(|rest| rest.as_str().is_empty());
        let name = m.get(1).or_else(|| m.get(3)).map_or("", |n| n.as_str());
        known.get(name).filter(|_| plain).cloned().unwrap_or_else(|| m[0].to_string())
    })
    .into_owned()
}

/// The variable and the words of `for n in a b c`, when all of them are written out.
fn literal_loop(c: &ShellCommand) -> Option<(String, Vec<String>)> {
    let words: Vec<&String> = c.words.iter().skip_while(|w| keyword(w)).collect();
    let [first, name, of, list @ ..] = words.as_slice() else { return None };
    if *first != "for" || *of != "in" {
        return None;
    }
    let list: Vec<String> = list.iter().flat_map(|w| w.split_whitespace()).map(String::from).collect();
    let literal = |w: &String| !w.contains(['$', '`', '*', '?', '[', '{']);
    (!list.is_empty() && list.len() <= 50 && list.iter().all(literal)).then(|| (name.to_string(), list))
}

/// How many commands come before the `done` that ends a loop's body.
fn body(rest: &[ShellCommand]) -> Option<usize> {
    let mut open = 0;
    for (i, c) in rest.iter().enumerate() {
        let word = c.words.iter().map(String::as_str).find(|w| !keyword(w) || matches!(*w, "while" | "until"));
        match word {
            Some("for" | "while" | "until" | "select") => open += 1,
            Some("done") if open == 0 => return Some(i),
            Some("done") => open -= 1,
            _ => {}
        }
    }
    None
}

/// Reads a command line for the commands inside it, minding quotes, comments and here-documents.
struct Scan<'a> {
    c: &'a [char],
    i: usize,
}

impl Scan<'_> {
    fn at(&self, n: usize) -> Option<char> {
        self.c.get(self.i + n).copied()
    }

    /// The text up to `end` (or all of it), with each command inside it taken out into `inner`
    /// and marked.
    fn outer(&mut self, end: Option<char>, inner: &mut Vec<String>) -> String {
        let mut out = String::new();
        let (mut quoted, mut depth) = (false, 0usize);
        let mut heredocs: Vec<(String, bool)> = Vec::new();
        while let Some(c) = self.at(0) {
            if !quoted {
                match c {
                    _ if Some(c) == end && depth == 0 => return out,
                    '(' => depth += 1,
                    ')' => depth = depth.saturating_sub(1),
                    '\'' => {
                        self.copy_past('\'', &mut out);
                        continue;
                    }
                    '#' if out.chars().next_back().is_none_or(|p| p.is_whitespace() || p == ';') => {
                        while self.at(0).is_some_and(|d| d != '\n') {
                            self.i += 1;
                        }
                        continue;
                    }
                    '<' if self.at(1) == Some('<') && self.at(2) != Some('<') => {
                        heredocs.extend(self.delimiter(&mut out));
                        continue;
                    }
                    '\n' if !heredocs.is_empty() => {
                        out.push(c);
                        self.i += 1;
                        for h in heredocs.drain(..) {
                            self.document(&h, &mut out);
                        }
                        continue;
                    }
                    _ => {}
                }
            }
            match c {
                '"' => quoted = !quoted,
                '\\' => {
                    out.push(c);
                    out.extend(self.at(1));
                    self.i += 2;
                    continue;
                }
                // `$((1 + 2))` is a sum, not a command.
                '$' if self.at(1) == Some('(') && self.at(2) == Some('(') => {
                    self.i += 3;
                    let sum = self.outer(Some(')'), &mut Vec::new());
                    out.push_str(&format!("$(({sum}"));
                    continue;
                }
                '$' if self.at(1) == Some('(') => {
                    self.i += 2;
                    let from = self.i;
                    self.outer(Some(')'), &mut Vec::new());
                    self.take(from, inner, &mut out);
                    continue;
                }
                '`' if end != Some('`') || quoted => {
                    self.i += 1;
                    let from = self.i;
                    while self.at(0).is_some_and(|d| d != '`') {
                        self.i += if self.at(0) == Some('\\') { 2 } else { 1 };
                    }
                    self.take(from, inner, &mut out);
                    continue;
                }
                _ => {}
            }
            out.push(c);
            self.i += 1;
        }
        out
    }

    /// The command from `from` to here, and past its closing character.
    fn take(&mut self, from: usize, inner: &mut Vec<String>, out: &mut String) {
        let to = self.i.min(self.c.len());
        out.push_str(&format!("{MARK}{}{MARK}", inner.len()));
        inner.push(self.c[from.min(to)..to].iter().collect());
        self.i = to + 1;
    }

    fn copy_past(&mut self, close: char, out: &mut String) {
        out.extend(self.at(0));
        self.i += 1;
        while let Some(d) = self.at(0) {
            out.push(d);
            self.i += 1;
            if d == close {
                return;
            }
        }
    }

    /// `<<EOF`, `<<'EOF'` or `<<-EOF`, copied: the delimiter, and whether tabs before it count.
    fn delimiter(&mut self, out: &mut String) -> Option<(String, bool)> {
        out.push_str("<<");
        self.i += 2;
        let tabs = self.at(0) == Some('-');
        let mut name = String::new();
        while let Some(d) = self
            .at(0)
            .filter(|d| matches!(d, ' ' | '\t') && name.is_empty() || !d.is_whitespace() && !"|;&<>()".contains(*d))
        {
            out.push(d);
            self.i += 1;
            if !matches!(d, '\'' | '"' | '\\' | ' ' | '\t') && !(d == '-' && name.is_empty()) {
                name.push(d);
            }
        }
        (!name.is_empty()).then_some((name, tabs))
    }

    /// A here-document's lines, copied with the one that ends it.
    fn document(&mut self, (name, tabs): &(String, bool), out: &mut String) {
        while self.i < self.c.len() {
            let line: String = self.c[self.i..].iter().take_while(|d| **d != '\n').collect();
            self.i += line.chars().count() + 1;
            out.push_str(&line);
            out.push('\n');
            if (if *tabs { line.trim_start_matches('\t') } else { &line }) == name {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(cmd: &str) -> Vec<String> {
        expanded(cmd).iter().map(|c| c.words.join(" ")).collect()
    }

    #[test]
    fn reads_the_commands_inside_others() {
        assert_eq!(lines("url=$(mint new a); echo \"$url\""), ["mint new a", "url=$(…)", "echo $url"]);
        assert_eq!(
            lines("N=$(mint new a | grep -o \"[0-9]*$\"); echo \"n: $N\""),
            ["mint new a", "grep -o [0-9]*$", "N=$(…)", "echo n: $N"]
        );
        assert_eq!(lines("echo \"at `date +%s`\" 'not $(this)'"), ["date +%s", "echo at $(…) not $(this)"]);
        assert_eq!(lines("a $(b \"$(c ')')\" d)"), ["c )", "b $(…) d", "a $(…)"]);
        assert_eq!(lines("echo $((1 + 2)) # $(rm x)"), ["echo $((1 + 2))"]);
        assert_eq!(lines("X=9; Y=$(show $X); mint $X $Y"), ["X=9", "show 9", "Y=$(…)", "mint 9 $Y"]);
    }

    #[test]
    fn a_message_in_a_here_document_isnt_commands() {
        let cmd =
            "git commit -m \"$(cat <<'EOF'\nfix: don't stop; (see `gh issue create`)\nEOF\n)\" && gh pr create --fill";
        assert_eq!(lines(cmd), ["cat", "git commit -m $(…)", "gh pr create --fill"]);
        assert_eq!(lines("cat <<EOF > a\nit's $(gone)\nEOF\nmake b"), ["cat > a", "make b"]);
    }

    #[test]
    fn runs_a_loop_over_written_out_words() {
        assert_eq!(
            lines("for n in a b; do mint -b x/$n dir/$n; done; echo $n"),
            ["mint -b x/a dir/a", "mint -b x/b dir/b", "echo b"]
        );
        assert_eq!(lines("L='a b'; for n in $L; do mint $n; done"), ["L=a b", "mint a", "mint b"]);
        assert_eq!(
            lines("for a in 1 2; do for b in x y; do mint $a$b; done; done"),
            ["mint 1x", "mint 1y", "mint 2x", "mint 2y"]
        );
        // One only a shell can work out is read once, as it's written.
        for list in ["$(ls)", "*.md", "$DIRS", "{1..3}"] {
            let l = lines(&format!("for n in {list}; do mint $n; done"));
            assert!(l.contains(&"do mint $n".to_string()), "{l:?}");
        }
        assert_eq!(lines("n=1; for n in $X; do mint $n; done"), ["n=1", "for n in $X", "do mint $n", "done"]);
        assert!(lines(&"for a in 1 2 3 4 5 6 7 8 9; do ".repeat(6)).len() <= MOST);
    }
}

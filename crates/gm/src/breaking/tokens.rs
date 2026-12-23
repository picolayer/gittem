//! The words and marks of a GraphQL or protobuf file, with their lines: comments left out, strings
//! as one token.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok<'a> {
    Word(&'a str),
    Text(&'a str),
    Mark(char),
}

#[derive(Clone, Copy, PartialEq)]
pub enum Lang {
    Graphql,
    Proto,
}

pub fn tokens(text: &str, lang: Lang) -> Vec<(Tok<'_>, usize)> {
    let b = text.as_bytes();
    let (mut i, mut line, mut out) = (0, 1, Vec::new());
    let end = |from: usize, mark: &str| text[from..].find(mark).map_or(b.len(), |e| from + e);
    while i < b.len() {
        let c = b[i];
        let (start, at) = (i, line);
        let tok = match c {
            b'\n' => {
                line += 1;
                i += 1;
                continue;
            }
            b'#' if lang == Lang::Graphql => {
                i = end(i, "\n");
                continue;
            }
            b'/' if lang == Lang::Proto && b.get(i + 1) == Some(&b'/') => {
                i = end(i, "\n");
                continue;
            }
            b'/' if lang == Lang::Proto && b.get(i + 1) == Some(&b'*') => {
                i = (end(i + 2, "*/") + 2).min(b.len());
                line += text[start..i].matches('\n').count();
                continue;
            }
            b'"' if lang == Lang::Graphql && text[i..].starts_with("\"\"\"") => {
                let mut e = end(i + 3, "\"\"\"");
                while e < b.len() && b[e - 1] == b'\\' {
                    e = end(e + 3, "\"\"\"");
                }
                i = (e + 3).min(b.len());
                line += text[start..i].matches('\n').count();
                Tok::Text("")
            }
            b'"' | b'\'' => {
                i += 1;
                while i < b.len() && b[i] != c && b[i] != b'\n' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
                // An escape can end inside a character: only whole ones are kept.
                let inner = text.get(start + 1..i.min(b.len())).unwrap_or("");
                i = (i + 1).min(b.len());
                while !text.is_char_boundary(i) {
                    i += 1;
                }
                Tok::Text(inner)
            }
            c if c.is_ascii_alphanumeric()
                || c == b'_'
                // `.library.v1.Loan`, from the root of all packages.
                || lang == Lang::Proto && c == b'.' && b.get(i + 1).is_some_and(u8::is_ascii_alphabetic) =>
            {
                // A protobuf type is one word with its package, a float with its point.
                while i < b.len()
                    && (b[i].is_ascii_alphanumeric() || b[i] == b'_' || lang == Lang::Proto && b[i] == b'.')
                {
                    i += 1;
                }
                Tok::Word(&text[start..i])
            }
            c if c.is_ascii_whitespace() || c == b',' && lang == Lang::Graphql || !c.is_ascii() => {
                i += 1;
                continue;
            }
            c => {
                i += 1;
                Tok::Mark(c as char)
            }
        };
        out.push((tok, at));
    }
    out
}

/// A place in the tokens.
pub struct Cursor<'a> {
    pub toks: Vec<(Tok<'a>, usize)>,
    pub i: usize,
}

impl<'a> Cursor<'a> {
    pub fn new(text: &'a str, lang: Lang) -> Cursor<'a> {
        Cursor { toks: tokens(text, lang), i: 0 }
    }
    pub fn peek(&self) -> Option<&Tok<'a>> {
        self.toks.get(self.i).map(|t| &t.0)
    }
    pub fn line(&self) -> usize {
        self.toks.get(self.i).map_or(0, |t| t.1)
    }
    pub fn is(&self, c: char) -> bool {
        self.peek() == Some(&Tok::Mark(c))
    }
    /// Step over `c` when it's next.
    pub fn eat(&mut self, c: char) -> bool {
        let yes = self.is(c);
        self.i += usize::from(yes);
        yes
    }
    pub fn eat_word(&mut self, w: &str) -> bool {
        let yes = self.peek() == Some(&Tok::Word(w));
        self.i += usize::from(yes);
        yes
    }
    pub fn word(&mut self) -> Option<&'a str> {
        match self.peek() {
            Some(Tok::Word(w)) => {
                let w = *w;
                self.i += 1;
                Some(w)
            }
            _ => None,
        }
    }
    /// Step over a group in brackets, when one opens here.
    pub fn skip_group(&mut self) {
        let mut depth = 0;
        while let Some(t) = self.peek() {
            match t {
                Tok::Mark('{' | '(' | '[') => depth += 1,
                Tok::Mark('}' | ')' | ']') => depth -= 1,
                _ => {}
            }
            if depth == 0 {
                self.i += usize::from(matches!(t, Tok::Mark('}' | ')' | ']')));
                return;
            }
            self.i += 1;
        }
    }
    /// Step past the next `;`, over any groups before it.
    pub fn skip_statement(&mut self) {
        while let Some(t) = self.peek() {
            match t {
                Tok::Mark(';') => {
                    self.i += 1;
                    return;
                }
                Tok::Mark('{' | '(' | '[') => self.skip_group(),
                Tok::Mark('}') => return,
                _ => self.i += 1,
            }
        }
    }
}

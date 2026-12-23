//! Reading a question or an issue for search: its weighted terms, and the file paths, dotted
//! names and identifiers it names, without issue-template boilerplate.

use std::collections::{BTreeMap, HashSet};

use super::words::{each_word, fnv, is_stop, parts, stem};

pub(super) struct QTerm {
    pub(super) id: u32,
    pub(super) text: String,
    pub(super) weight: f32,
}

/// What the question says, read for search.
pub(super) struct Question {
    pub(super) terms: Vec<QTerm>,
    /// File paths it mentions (`django/db/models/query.py`, `query.py`).
    pub(super) paths: Vec<String>,
    /// Dotted names (`django.db.models.query.QuerySet`, `Model.save`), as parts.
    pub(super) dotted: Vec<Vec<String>>,
    /// Identifiers written as code: backticked, CamelCase, snake_case, or in a code block.
    pub(super) idents: Vec<String>,
    /// Whether it asks how the tests run (their fixtures, conftest files, database, session)
    /// rather than about the code they test.
    pub(super) about_test_runs: bool,
    /// HTTP routes it names: (`GET`, `/orders/{}/lines`), normalized like contract keys.
    pub(super) routes: Vec<(Option<String>, String)>,
    /// Deployables it names by kind: "the invoices Lambda", "the billing worker".
    pub(super) mentions: Vec<Mention>,
}

/// A deployable named by its kind and the words beside it.
#[derive(Debug)]
pub(super) struct Mention {
    /// lambda, service or job.
    pub(super) kind: &'static str,
    /// The stemmed words beside the kind word.
    pub(super) words: Vec<String>,
    /// The words as the question has them: "invoices Lambda".
    pub(super) said: String,
}

/// The kind of deployable a word names.
fn kind_word(w: &str) -> Option<&'static str> {
    Some(match w {
        "lambda" | "lambdas" => "lambda",
        "service" | "services" | "microservice" | "microservices" | "server" => "service",
        "job" | "jobs" | "worker" | "workers" | "cron" | "cronjob" | "consumer" | "consumers" | "daemon" => "job",
        _ => return None,
    })
}

/// "the invoices Lambda", "the Lambda `send_invoices`", "billing-worker service": the kind word
/// with up to three words before it, or a name written as code right after it.
fn mentions(text: &str) -> Vec<Mention> {
    // Words with whether a sentence or clause ends after them.
    let mut toks: Vec<(String, bool)> = Vec::new();
    for raw in text.split_whitespace() {
        let ends = raw.ends_with(['.', ',', ';', ':', '!', '?', ')']);
        let w = raw.trim_matches(|c: char| !c.is_alphanumeric() && c != '_' && c != '-');
        if !w.is_empty() {
            toks.push((w.to_string(), ends));
        }
    }
    let mut out: Vec<Mention> = Vec::new();
    for (i, (w, _)) in toks.iter().enumerate() {
        let Some(kind) = kind_word(&w.to_ascii_lowercase()) else { continue };
        let mut words = Vec::new();
        let (mut first, mut last) = (i, i);
        let mut add = |w: &str| {
            each_word(w, |x| {
                for p in parts(x) {
                    let l = p.to_ascii_lowercase();
                    if !is_stop(&l) && kind_word(&l).is_none() {
                        words.push(stem(&l));
                    }
                }
            })
        };
        for j in (i.saturating_sub(3)..i).rev() {
            let (b, ends) = &toks[j];
            let l = b.to_ascii_lowercase();
            if *ends || is_stop(&l) || kind_word(&l).is_some() {
                break;
            }
            add(b);
            first = j;
        }
        if let Some((a, _)) = toks.get(i + 1).filter(|_| !toks[i].1)
            && (a.contains('_') || a.contains('-') || looks_like_code(a))
        {
            add(a);
            last = i + 1;
        }
        if !words.is_empty() {
            let said = toks[first..=last].iter().map(|t| t.0.as_str()).collect::<Vec<_>>().join(" ");
            let m = Mention { kind, words, said };
            if !out.iter().any(|o: &Mention| o.kind == m.kind && o.words == m.words) {
                out.push(m);
            }
        }
    }
    out
}

/// HTTP routes: `GET /api/users/{id}`, or a bare `/api/…` path.
fn routes(text: &str) -> Vec<(Option<String>, String)> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(
            r"(?:\b(GET|POST|PUT|PATCH|DELETE|HEAD|OPTIONS)\s+|(?:^|[\s(`'\x22]))(/[A-Za-z0-9_\-{}:.<>/]*[A-Za-z0-9_}>])",
        )
        .expect("route regex")
    });
    let mut out: Vec<(Option<String>, String)> = Vec::new();
    for c in re.captures_iter(text) {
        let verb = c.get(1).map(|m| m.as_str().to_string());
        let path = &c[2];
        let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
        if CODE_EXT.contains(&ext) || (verb.is_none() && !path.starts_with("/api/")) || path.split('/').count() < 2 {
            continue;
        }
        let r = (verb, crate::contracts::norm_path(path));
        if !out.contains(&r) {
            out.push(r);
        }
    }
    out
}

/// A question about how tests run names their machinery (`conftest`, a fixture, teardown) or
/// says "test" next to a word for it: test runs, the test database, the test session.
fn about_test_runs(text: &str) -> bool {
    let mut words: Vec<String> = Vec::new();
    each_word(text, |w| {
        for p in parts(w) {
            words.push(stem(&p.to_ascii_lowercase()));
        }
    });
    let is = |w: &str, list: &[&str]| list.iter().any(|x| stem(x) == w);
    let machinery = ["conftest", "fixture", "teardown", "xdist"];
    let after_test = [
        "run",
        "runs",
        "runner",
        "session",
        "suite",
        "database",
        "db",
        "setup",
        "helper",
        "harness",
        "isolation",
        "environment",
        "env",
        "collection",
        "seed",
        "guard",
    ];
    let test = stem("test");
    words.iter().any(|w| is(w, &machinery)) || words.windows(2).any(|p| p[0] == test && is(&p[1], &after_test))
}

const CODE_EXT: &[&str] = &[
    "py", "pyi", "rs", "go", "ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs", "cs", "java", "kt", "rb", "php",
    "c", "h", "cc", "cpp", "hpp", "swift",
];

fn looks_like_code(w: &str) -> bool {
    let b = w.as_bytes();
    w.contains('_') && w.len() > 2
        || b.windows(2).any(|p| p[0].is_ascii_lowercase() && p[1].is_ascii_uppercase())
        || (b[0].is_ascii_uppercase()
            && b[1..].iter().any(|c| c.is_ascii_uppercase())
            && b.iter().any(|c| c.is_ascii_lowercase()))
}

/// The question without the parts of an issue template that are the same for every issue and
/// name the wrong code: checklists ("- [x] I have tried `npm run clear`") and the sections for
/// versions, environment, prerequisites, debug output and screenshots.
fn strip_template(text: &str) -> String {
    let heading = |line: &str| -> Option<String> {
        let t = line.trim();
        let h = if t.starts_with('#') {
            t.trim_start_matches('#')
        } else if t.len() > 4 && t.starts_with("**") && t.ends_with("**") {
            &t[2..t.len() - 2]
        } else {
            return None;
        };
        Some(h.chars().filter(|c| c.is_alphanumeric() || c.is_whitespace()).collect::<String>().trim().to_lowercase())
    };
    let boilerplate = |h: &str| {
        h.contains("version")
            || h.contains("environment")
            || h.contains("system info")
            || h == "configuration"
            || h == "platform"
            || h.contains("prerequisite")
            || h.contains("contributing guideline")
            || h.contains("code of conduct")
            || h.contains("checklist")
            || h == "validations"
            || h.contains("debug output")
            || h.contains("screenshot")
            || h.contains("would you like to work on")
            || h.starts_with("how are you using")
    };
    let mut out = String::with_capacity(text.len());
    let (mut skip, mut in_block) = (false, false);
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            in_block = !in_block;
        }
        if !in_block && let Some(h) = heading(line) {
            skip = boilerplate(&h);
        }
        let t = line.trim_start();
        let checkbox = ["- [ ]", "- [x]", "- [X]", "* [ ]", "* [x]", "* [X]"].iter().any(|c| t.starts_with(c));
        if skip || (checkbox && !in_block) {
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// A stack frame or a compiler location: worth reading as code even inside program output.
fn frame_line(t: &str) -> bool {
    t.starts_with("File \"")
        || t.starts_with("at ")
        || [".py:", ".go:", ".rs:", ".ts:", ".tsx:", ".js:", ".cs:"].iter().any(|e| t.contains(e))
}

/// The question without web addresses, whose host, organisation and repository names match code
/// by chance. A link to a file in a repository (`…/blob/<ref>/src/app.py#L12`) keeps its path.
fn strip_urls(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(i) = rest.find("http://").into_iter().chain(rest.find("https://")).min() {
        out.push_str(&rest[..i]);
        let after = &rest[i..];
        let end = after
            .find(|c: char| c.is_whitespace() || matches!(c, ')' | '>' | ']' | '"' | '\'' | '`' | '<'))
            .unwrap_or(after.len());
        let url = after[..end].split(['#', '?']).next().unwrap_or("");
        let segs: Vec<&str> = url.split('/').collect();
        if let Some(k) = segs.iter().position(|s| matches!(*s, "blob" | "tree" | "src" | "raw"))
            && segs.len() > k + 2
        {
            out.push_str(&segs[k + 2..].join("/"));
        }
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}

pub(super) fn read_question(text: &str) -> Question {
    let stripped = strip_urls(&strip_template(text));
    let text = stripped.as_str();
    // Spans written as code: `backticks`, ``` blocks ```, and indented or traceback lines.
    // A block that is a terminal session or program output reads as prose, but its stack frames
    // are code.
    let mut code = String::new();
    // Text outside fenced blocks, for `inline code`.
    let mut outside = String::new();
    let (mut in_block, mut transcript, mut first) = (false, false, false);
    for line in text.lines() {
        let t = line.trim_start();
        if t.starts_with("```") {
            in_block = !in_block;
            let info = t.trim_start_matches('`').trim().to_ascii_lowercase();
            transcript = in_block
                && matches!(
                    info.as_str(),
                    "console"
                        | "shell-session"
                        | "sh-session"
                        | "text"
                        | "txt"
                        | "log"
                        | "output"
                        | "plaintext"
                        | "terminal"
                );
            first = in_block;
            continue;
        }
        if in_block && first && !t.is_empty() {
            first = false;
            if t.starts_with("$ ") || t.starts_with("% ") || t.starts_with("> ") || t.starts_with("PS ") {
                transcript = true;
            }
        }
        if !in_block {
            outside.push_str(line);
            outside.push('\n');
        }
        if in_block && transcript {
            if frame_line(t) {
                code.push_str(line);
                code.push('\n');
            }
            continue;
        }
        if in_block
            || line.starts_with("    ")
            || line.starts_with('\t')
            || t.starts_with("File \"")
            || t.starts_with(">>>")
        {
            code.push_str(line);
            code.push('\n');
        }
    }
    // Outside fenced blocks only: paired up, a fence's backticks would take in the whole block.
    let mut rest = outside.as_str();
    while let Some(a) = rest.find('`') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('`') else { break };
        code.push_str(&after[..b]);
        code.push('\n');
        rest = &after[b + 1..];
    }

    // term → (weight, mentions, the word as written)
    let mut weights: BTreeMap<u32, (f32, u32, String)> = BTreeMap::new();
    let mut add = |t: &str, w: f32, shown: &str| {
        let e = weights.entry(fnv(t)).or_insert((0.0, 0, shown.to_string()));
        e.0 = e.0.max(w);
        e.1 += 1;
    };
    let mut words = |text: &str, code: bool| {
        each_word(text, |w| {
            let codey = code || looks_like_code(w);
            let ps = parts(w);
            if ps.len() > 1 {
                let whole: String = w.chars().filter(|c| *c != '_').collect::<String>().to_ascii_lowercase();
                if whole.len() >= 3 {
                    add(&stem(&whole), if codey { 3.0 } else { 2.0 }, w);
                }
            }
            for p in ps {
                if p.len() < 2 || p.bytes().all(|c| c.is_ascii_digit()) {
                    continue;
                }
                let l = p.to_ascii_lowercase();
                if is_stop(&l) {
                    continue;
                }
                add(&stem(&l), if codey { 1.5 } else { 1.0 }, &l);
            }
        })
    };
    words(text, false);
    words(&code, true);
    let terms = weights
        .into_iter()
        .map(|(id, (w, n, text))| QTerm { id, text, weight: w * (1.0 + (n as f32).ln() * 0.5) })
        .collect();

    // Paths, dotted names and identifiers, in order of first mention.
    let mut paths: Vec<String> = Vec::new();
    let mut dotted: Vec<Vec<String>> = Vec::new();
    let mut idents: Vec<String> = Vec::new();
    let b = text.as_bytes();
    let mut i = 0;
    while i < b.len() {
        let c = b[i];
        if c.is_ascii_alphanumeric() || c == b'_' || c == b'/' || c == b'.' || c == b'-' {
            let s = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || matches!(b[i], b'_' | b'/' | b'.' | b'-')) {
                i += 1;
            }
            let tok = text[s..i].trim_matches(|c: char| c == '.' || c == '-' || c == '/');
            if tok.is_empty() {
                continue;
            }
            let ext = tok.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
            if tok.contains('.') && CODE_EXT.contains(&ext) && !tok.contains("..") {
                let p = tok.trim_start_matches("./").to_string();
                if !paths.contains(&p) {
                    paths.push(p);
                }
            } else if !tok.contains('/') && tok.contains('.') {
                let ps: Vec<String> = tok.split('.').filter(|p| !p.is_empty()).map(str::to_string).collect();
                if ps.len() >= 2
                    && ps.iter().all(|p| p.as_bytes()[0].is_ascii_alphabetic() || p.starts_with('_'))
                    && !dotted.contains(&ps)
                {
                    dotted.push(ps);
                }
            }
        } else {
            i += 1;
        }
    }
    let mut seen: HashSet<String> = HashSet::new();
    each_word(&code, |w| {
        if w.len() >= 3 && !is_stop(&w.to_ascii_lowercase()) && seen.insert(w.to_string()) {
            idents.push(w.to_string());
        }
    });
    each_word(text, |w| {
        if looks_like_code(w) && seen.insert(w.to_string()) {
            idents.push(w.to_string());
        }
    });
    for d in &dotted {
        for p in d {
            if p.len() >= 3 && seen.insert(p.clone()) {
                idents.push(p.clone());
            }
        }
    }
    Question {
        terms,
        paths,
        dotted,
        idents,
        about_test_runs: about_test_runs(text),
        routes: routes(text),
        mentions: mentions(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terminal_output_is_prose_but_its_frames_are_code() {
        let q = read_question(
            "Apply fails\n```\n% terraform apply\nnull_resource.main: Destroying...\n  at internal/terraform/eval.go:42\n```\n```go\nfunc removedBlock() {}\n```\n",
        );
        let w = |t: &str| q.terms.iter().find(|x| x.text.eq_ignore_ascii_case(t)).map(|x| x.weight).unwrap_or(0.0);
        assert!(w("destroying") > 0.0 && w("destroying") < 1.5, "output words count as prose: {}", w("destroying"));
        assert!(w("removedblock") >= 3.0, "a go block is code");
        assert!(q.paths.iter().any(|p| p.ends_with("eval.go")), "{:?}", q.paths);
    }

    #[test]
    fn strips_issue_template_boilerplate() {
        let issue = "### Prerequisites\n- [X] I have tried the `npm run clear` command.\n### Description\nImages next to `file.md` break.\n```\n### not a heading in code\n```\n### Configuration\n| version | 0.93.1 |\n### Terraform Configuration Files\nremoved { from = x }\n";
        let s = strip_template(issue);
        assert!(!s.contains("npm run clear") && !s.contains("0.93.1"), "{s}");
        assert!(
            s.contains("Images next to") && s.contains("not a heading in code") && s.contains("removed { from"),
            "{s}"
        );
    }

    #[test]
    fn reads_deployables_and_routes_it_names() {
        let q = read_question(
            "When the invoice emails Lambda fails, the job `nightly_export` retries. The gateway GET /Billing/{id}/lines answers 500; /api/health too.",
        );
        let m =
            |kind: &str| q.mentions.iter().filter(|m| m.kind == kind).map(|m| m.words.join(" ")).collect::<Vec<_>>();
        assert_eq!(m("lambda"), vec![format!("{} {}", stem("emails"), stem("invoice"))]);
        assert_eq!(m("job"), vec!["nightly export".to_string()]);
        assert_eq!(
            q.routes,
            vec![(Some("GET".to_string()), "/billing/{}/lines".to_string()), (None, "/api/health".to_string())]
        );
        assert!(read_question("see src/app/views.py and /usr/lib/x").routes.is_empty());
    }

    #[test]
    fn tells_questions_about_how_tests_run() {
        assert!(about_test_runs("Local test runs write to the shared database"));
        assert!(about_test_runs("The `db_session` fixture leaks rows between tests"));
        assert!(about_test_runs("tests/api/conftest.py builds its own settings"));
        assert!(!about_test_runs("Login answers 401 instead of 403, with a test that pins it"));
        assert!(!about_test_runs("The export job runs twice; add a test"));
    }

    #[test]
    fn web_addresses_are_not_words_but_file_links_keep_their_path() {
        let s = strip_urls(
            "Found under https://github.com/acme-corp/widgets/issues/12 (see https://example.com/x?y=1).\nIn https://github.com/acme-corp/widgets/blob/main/src/app/views.py#L40 it fails",
        );
        assert!(!s.contains("acme") && !s.contains("example") && !s.contains("issues"), "{s}");
        assert!(s.contains("Found under  (see ).") && s.contains("In src/app/views.py it fails"), "{s}");
        let q = read_question("Broken since https://git.example.org/team/repo/src/branch/main/lib/parse.py");
        assert!(q.paths.iter().any(|p| p == "main/lib/parse.py" || p == "lib/parse.py"), "{:?}", q.paths);
    }

    #[test]
    fn reads_a_question() {
        let q = read_question(
            "`QuerySet.bulk_create()` ignores batch_size.\n\nTraceback:\n  File \"/usr/lib/python3/site-packages/django/db/models/query.py\", line 12, in bulk_create\n",
        );
        assert!(q.paths.iter().any(|p| p.ends_with("django/db/models/query.py")), "{:?}", q.paths);
        assert!(q.dotted.iter().any(|d| d == &["QuerySet", "bulk_create"]), "{:?}", q.dotted);
        assert!(q.idents.iter().any(|i| i == "bulk_create"));
        assert!(
            q.terms.iter().any(|t| t.text == "QuerySet"),
            "{:?}",
            q.terms.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
    }
}

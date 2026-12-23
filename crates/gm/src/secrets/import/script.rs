//! What a script does with secrets, read off its text: which secret ends up in which variable of
//! which file. Shell, Python and JavaScript, by the shapes such scripts take (a call per secret, a
//! loop over a list or a mapping, a function of the script's own); what doesn't fit is reported by
//! line, never guessed. The script is never run.

use std::collections::{BTreeMap, BTreeSet};

use super::files::{ENV_FILE, folder};
use super::text::{Lang, Lit, close, normalize, rx, split, uncomment};
use super::{Found, Give, is_env_name, literal_value, stage_words};

/// `{v}` in a template.
const HOLE: &str = r"\{([\w.#]+)\}";
/// A word of a shell command, which can be quoted in parts.
const WORD: &str = r#"(?:"[^"\n]*"|'[^'\n]*'|[\w.{}/-]+)+"#;
/// A string or a name handed to a call.
const ARG: &str = r#"(?:[frb]{0,2}"[^"\n]*"|[frb]{0,2}'[^'\n]*'|`[^`\n]*`|[\w.{}/-]+)"#;

/// A loop: the variables it binds, what it goes over, and from where on.
pub(super) struct Loop {
    pub at: usize,
    pub vars: Vec<String>,
    pub over: String,
    pub pairs: bool,
}

/// A read of a secret, by the template of its name.
#[derive(Clone)]
struct Read {
    at: usize,
    secret: String,
    /// The variable and file, when the function called writes them itself.
    env: Option<String>,
    file: Option<String>,
}

/// A function of the script that reads a secret named by its arguments, written `{#0}`, `{#1}`.
struct Wrapper {
    name: String,
    params: Vec<String>,
    body: (usize, usize),
    secret: String,
    env: Option<String>,
    file: Option<String>,
}

pub(super) struct Script {
    pub lang: Lang,
    pub t: String,
    stage: BTreeSet<String>,
    /// Variables with a string of their own, in order.
    pub strings: Vec<(usize, String, String)>,
    lits: Vec<(usize, String, Lit)>,
    pub loops: Vec<Loop>,
}

pub(super) fn read(lang: Lang, text: &str) -> Found {
    let clean = uncomment(lang, text);
    let mut found = Found::default();
    let mut s = Script {
        lang,
        t: normalize(lang, &clean),
        stage: BTreeSet::new(),
        strings: Vec::new(),
        lits: Vec::new(),
        loops: Vec::new(),
    };
    s.stage_variables();
    s.collect();
    s.loops_over_variables();
    (found.stages, found.default_stage) = s.stages(&clean);
    s.source(&mut found);
    let functions = s.functions();
    let mut wrappers: Vec<Wrapper> = Vec::new();
    // Twice: a function may read through another one.
    for _ in 0..2 {
        wrappers = s.wrappers(&functions, &wrappers);
    }
    let inside = |at: usize| wrappers.iter().any(|w| (w.body.0..w.body.1).contains(&at));
    let mut reads: Vec<Read> = s.primitive_reads();
    reads.extend(s.calls(&wrappers));
    reads.retain(|r| !inside(r.at));
    reads.sort_by_key(|r| r.at);
    for r in &reads {
        s.give(r, &mut found);
    }
    s.plain_values(&mut found);
    found.notes.dedup();
    found
}

impl Script {
    fn line(&self, at: usize) -> usize {
        self.t[..at].bytes().filter(|b| *b == b'\n').count() + 1
    }

    /// The names of variables that hold the stage: by name, or set from one that does.
    fn stage_variables(&mut self) {
        let named = rx(r"(?i)\b((?:app|deploy|target)?_?(?:stage|env|environment)(?:_?name)?)\b");
        self.stage = named.captures_iter(&self.t).map(|c| c[1].to_string()).collect();
        // Names that are the process environment, not a stage.
        self.stage.retain(|s| !(s == "env" && self.t.contains(".env.")) || self.t.contains("{env}"));
        let set = rx(r#"(?m)\b([A-Za-z_]\w*)\s*=\s*([^\n;]+)"#);
        let words = stage_words();
        for c in set.captures_iter(&self.t).collect::<Vec<_>>() {
            let (name, value) = (&c[1], c[2].trim());
            let bare = value.trim_matches(['"', '\'', '`']).trim_matches(['{', '}']);
            let head = bare.split('.').next().unwrap_or("");
            let from_stage = self.stage.contains(bare)
                || (self.stage.contains(head) && rx(r"^\w+(\.\w+\(\))+$").is_match(bare))
                || (rx(r"\btr\b").is_match(value) && rx(HOLE).captures_iter(value).any(|h| self.stage.contains(&h[1])));
            if from_stage || words.iter().any(|w| w.to_uppercase() == bare) {
                self.stage.insert(name.to_string());
            }
        }
    }

    /// `for env, secret in …`: a variable's name there, not the stage.
    fn loops_over_variables(&mut self) {
        let words = stage_words();
        for l in &self.loops {
            let list = self.lits.iter().find(|(_, n, _)| *n == l.over).map(|x| x.2.clone());
            let list = list
                .or_else(|| if self.lang == Lang::Shell { Some(self::words(&l.over)) } else { Lit::parse(&l.over) });
            let first = list.and_then(|x| x.rows(false).into_iter().next()).and_then(|r| r.first()?.field(""));
            let stages = first.is_some_and(|f| words.contains(&f.to_lowercase().as_str()));
            if !stages {
                for v in &l.vars {
                    self.stage.remove(v.trim_end_matches('@'));
                }
            }
        }
    }

    fn stages(&self, clean: &str) -> (Vec<String>, Option<String>) {
        let words = stage_words().join("|");
        let about = rx(r"(?i)\b\w*(stages?|env|envs|environments?|choices|case)\b");
        let word = rx(&format!(r#"(^|[\s"'`(\[|,=:-])({words}|{})($|[\s"'`)\]|,;}}])"#, words.to_uppercase()));
        let label = rx(&format!(r"^\s*(?:{words})(?:\s*\|\s*(?:{words}))*\)"));
        let mut all: Vec<String> = Vec::new();
        let mut default = None;
        let fallback = rx(&format!(
            r#"(?::-|default\s*=\s*["']|\belse\s+["']|\bor\s+["']|\|\|\s*["'`]|\?\?\s*["'`]|get\([^)\n]*,\s*["'])({words})\b"#
        ));
        for l in clean.lines() {
            if !(about.is_match(l) || label.is_match(l)) {
                continue;
            }
            // `test "$x"` and `[ … ]` in a shell are a command, not a stage.
            let l = if self.lang == Lang::Shell { rx(r"\btest\s+[^\s]*[$-]").replace_all(l, " ") } else { l.into() };
            if default.is_none() {
                default = fallback.captures(&l).map(|c| c[1].to_string());
            }
            let mut from = 0;
            while let Some(c) = word.captures_at(&l, from) {
                let m = c.get(2).unwrap();
                from = m.end();
                all.push(m.as_str().to_string());
            }
        }
        // `dev) PREFIX=DEVELOPMENT`: the secrets' names use the long one.
        let upper: Vec<String> = all.iter().filter(|w| w.chars().all(|c| c.is_uppercase())).cloned().collect();
        let mut out: Vec<String> = Vec::new();
        for w in if upper.is_empty() { all } else { upper } {
            let w = w.to_lowercase();
            if !out.contains(&w) {
                out.push(w);
            }
        }
        let known = |d: &String| out.contains(d) || out.iter().any(|s| s.starts_with(d.as_str()));
        let default = default.filter(known).map(|d| out.iter().find(|s| s.starts_with(&d)).cloned().unwrap_or(d));
        (out, default)
    }

    /// Strings, lists and mappings the script names, and its loops.
    fn collect(&mut self) {
        let name = r"(?m)(?:^|[\s;(])([A-Za-z_]\w*)(?:\s*:\s*[^=\n]+?)?";
        let string = rx(&format!(r#"{name}\s*=\s*[frb]{{0,2}}("[^"\n]*"|'[^'\n]*'|`[^`\n]*`)[ \t]*(?:[;,)\n]|$)"#));
        for c in string.captures_iter(&self.t) {
            let v = c[2][1..c[2].len() - 1].to_string();
            let at = c.get(1).unwrap().start();
            // `NAMES="A B C"`, for `for n in $NAMES`.
            let words: Vec<Lit> = v.split_whitespace().map(|w| Lit::Str(w.into())).collect();
            if self.lang == Lang::Shell && words.len() > 1 {
                self.lits.push((at, c[1].to_string(), Lit::List(words)));
            }
            self.strings.push((at, c[1].to_string(), v));
        }
        if self.lang == Lang::Shell {
            for c in rx(r"(?m)(?:^|[\s;])([A-Za-z_]\w*)=([\w./{}@-]+)").captures_iter(&self.t) {
                self.strings.push((c.get(1).unwrap().start(), c[1].to_string(), c[2].to_string()));
            }
        }
        self.strings.sort_by_key(|s| s.0);
        let open = rx(&format!(r"{name}\s*=\s*(?:new\s+(?:Map|Set)\()?([\[({{])"));
        for c in open.captures_iter(&self.t) {
            let at = c.get(2).unwrap().start();
            let Some(end) = close(&self.t, at) else { continue };
            let lit = match self.lang {
                Lang::Shell => Some(words(&self.t[at + 1..end])),
                _ => Lit::parse(&self.t[at..=end]),
            };
            if let Some(l) = lit {
                self.lits.push((at, c[1].to_string(), l));
            }
        }
        let mut loops = Vec::new();
        let mut add = |at: usize, vars: &str, over: &str| {
            let vars: Vec<String> = split(vars.trim_matches(['(', ')', '[', ']', ' ']))
                .into_iter()
                .map(|v| v.trim_matches(['(', ')', '[', ']', ' ']).to_string())
                .collect();
            let entries = rx(r"^(?:Object\.entries\(\s*([\w.]+)\s*\)|([\w.]+)\.(?:items|entries)\(\))$");
            let keys = rx(r"^(?:Object\.keys\(\s*([\w.]+)\s*\)|([\w.]+)\.keys\(\)|(?:list|sorted)\(([\w.]+)\))$");
            let over = over.trim();
            let of = |r: &regex::Regex| {
                r.captures(over).and_then(|c| (1..c.len()).find_map(|i| c.get(i))).map(|m| m.as_str().to_string())
            };
            let pairs = vars.len() > 1;
            loops.push(Loop {
                at,
                vars,
                over: of(&entries).or_else(|| of(&keys)).unwrap_or_else(|| over.to_string()),
                pairs,
            });
        };
        match self.lang {
            Lang::Shell => {
                for c in rx(r"\bfor\s+(\w+)\s+in\s+([^;\n]+)").captures_iter(&self.t) {
                    add(c.get(0).unwrap().end(), &c[1], &c[2]);
                }
            }
            Lang::Python => {
                for c in rx(r"\bfor\s+([\w, ()]+?)\s+in\s+([\w.]+(?:\(\w*\))?|[\[(])").captures_iter(&self.t) {
                    let m = c.get(2).unwrap();
                    let over = match close(&self.t, m.start()).filter(|_| matches!(m.as_str(), "[" | "(")) {
                        Some(end) => &self.t[m.start()..=end],
                        None => m.as_str(),
                    };
                    // A comprehension uses its variable before the `for`: from the bracket on.
                    let line = self.t[..c.get(0).unwrap().start()].rfind('\n').map_or(0, |i| i + 1);
                    let alone = self.t[line..c.get(0).unwrap().start()].trim().is_empty();
                    let at = if alone { m.end() } else { self.opened_before(c.get(0).unwrap().start()) };
                    add(at, &c[1], over);
                }
            }
            Lang::Js => {
                let of = rx(r"\bfor\s*(?:await\s*)?\(\s*(?:const|let|var)\s+([^=;\n]+?)\s+of\s+");
                for c in of.captures_iter(&self.t) {
                    let (start, from) =
                        (self.t[..c.get(0).unwrap().end()].rfind("for").unwrap(), c.get(0).unwrap().end());
                    let Some(end) = self.t[start..].find('(').and_then(|o| close(&self.t, start + o)) else { continue };
                    add(end, &c[1], self.t.get(from..end).unwrap_or(""));
                }
                let each = rx(
                    r"([\w.]+|Object\.\w+\(\s*[\w.]+\s*\)|\])\s*\.(?:map|forEach|flatMap)\(\s*(?:async\s*)?(\(?\s*\[?[\w, {}]+\]?\s*\)?)\s*=>",
                );
                for c in each.captures_iter(&self.t) {
                    let m = c.get(1).unwrap();
                    let over = match m.as_str() {
                        "]" => self.opening_of(m.start()).map_or("", |o| &self.t[o..m.end()]),
                        o => o,
                    };
                    // `({ env, secret }) =>` names fields.
                    let vars = c[2].replace(['{', '}'], "");
                    let fields = c[2].contains('{');
                    if fields {
                        for v in split(vars.trim_matches(['(', ')', ' '])) {
                            add(c.get(0).unwrap().end(), &format!("{v}@"), over);
                        }
                    } else {
                        add(c.get(0).unwrap().end(), &vars, over);
                    }
                }
            }
        }
        self.loops = loops;
    }

    /// The bracket a position is inside of, or the start of its line.
    fn opened_before(&self, at: usize) -> usize {
        let from = at.saturating_sub(2_000);
        let from = (from..at).find(|i| self.t.is_char_boundary(*i)).unwrap_or(at);
        let inner = self.t[from..at].char_indices().rev().map(|(i, c)| (from + i, c));
        inner
            .filter(|(_, c)| matches!(c, '(' | '[' | '{'))
            .find(|(i, _)| close(&self.t, *i).is_some_and(|e| e >= at))
            .map_or(at, |(i, _)| i)
    }

    fn opening_of(&self, closing: usize) -> Option<usize> {
        self.t[..closing]
            .char_indices()
            .rev()
            .filter(|(_, c)| *c == '[')
            .map(|(i, _)| i)
            .find(|i| close(&self.t, *i) == Some(closing))
    }

    fn source(&self, found: &mut Found) {
        let t = &self.t;
        let one = |r: &str| {
            let v: BTreeSet<String> = rx(r).captures_iter(t).map(|c| c[1].to_string()).collect();
            v
        };
        let regions = one(r"\b((?:us|eu|ap|sa|ca|me|af|il|mx)-(?:gov-)?[a-z]+-\d)\b");
        match regions.len() {
            0 => found.notes.push("the AWS region: set source.region, or AWS_REGION where you sync".into()),
            1 => found.region = regions.into_iter().next(),
            _ => found.notes.push(format!(
                "which AWS region: it names {}, and gm syncs from one",
                regions.into_iter().collect::<Vec<_>>().join(", ")
            )),
        }
        let profiles = one(
            r#"(?:--profile[ =]+|profile_name\s*=\s*|\bprofile\s*:\s*|AWS_PROFILE["'\]]*\s*[=:]\s*)["']?([\w.@-]+)"#,
        );
        if profiles.len() == 1 {
            found.profile = profiles.into_iter().next();
        } else if profiles.len() > 1 {
            found.notes.push("which AWS profile: it uses several, and gm syncs with one".into());
        }
        let aws = rx(r"(?i)secrets-?manager|get-secret-value|get_secret_value").is_match(t);
        let others = [
            ("1Password", r"\bop\s+(?:read|item|inject)\b|op://"),
            ("Vault", r"\bvault\s+(?:kv|read)\b|\bhvac\b|node-vault"),
            ("Google Secret Manager", r"\bgcloud\s+secrets\b|secretmanager"),
            ("Azure Key Vault", r"\baz\s+keyvault\b|SecretClient"),
            ("Doppler", r"\bdoppler\s"),
            ("Infisical", r"\binfisical\b"),
            ("AWS Parameter Store", r"(?i)\bssm\b.*get-parameter|get_parameter|GetParameter"),
        ];
        for (name, r) in others {
            if rx(r).is_match(t) {
                found.notes.push(format!("{name}: gm syncs only from AWS Secrets Manager for now"));
            }
        }
        if !aws {
            found.notes.push("where it reads secrets: no AWS Secrets Manager call found".into());
        }
        if rx(r"list-secrets|list_secrets|ListSecrets|batch.get.secret|BatchGetSecret|SecretIdList").is_match(t) {
            found.notes.push(
                "the secrets it finds by listing them: gm syncs every secret your account can list, by the naming rules. Compare with `gm secrets sync --dry-run`".into(),
            );
            if rx(r"\bTags?\b|tag-key").is_match(t) {
                found.notes.push("its use of tags: skip_tags leaves out secrets with a tag, outside CI".into());
            }
        }
        let cut = one(r#"(?:removeprefix|startswith|startsWith|replace)\(\s*["']([A-Z][A-Z0-9_]*_)["']"#);
        for p in cut.iter().chain(&one(r"\{\w+#([A-Z][A-Z0-9_]*_)\}")) {
            found.notes.push(format!(
                "what it does with names starting {p}: if they belong to one folder, that is apps.strip_prefix"
            ));
        }
        if self.lang == Lang::Shell && rx(r"(?m)(?:^|[;&(]\s*)\s*cd\s+[^\s]").is_match(t) && rx(ENV_FILE).is_match(t) {
            found.notes.push("which folder it is in when it writes: it uses `cd`, so check the apps below".into());
        }
    }

    // ------------------------------------------------------------ reads

    fn primitive_reads(&self) -> Vec<Read> {
        let mut v = Vec::new();
        for r in [
            format!(r#"--secret-id(?:[ =]+|["']\s*,\s*)({})"#, if self.lang == Lang::Shell { WORD } else { ARG }),
            format!(r#"\bSecretId["']?\s*[:=]\s*({ARG})"#),
            format!(r#"\b(?:get_secret_string|getSecretString|getSecretValue)\(\s*({ARG})"#),
        ] {
            for c in rx(&r).captures_iter(&self.t) {
                v.push(Read {
                    at: c.get(0).unwrap().start(),
                    secret: template(self.lang, &c[1]),
                    env: None,
                    file: None,
                });
            }
        }
        // `{ SecretId }`: a variable of that name.
        for m in rx(r"\{\s*SecretId\s*[,}]").find_iter(&self.t) {
            v.push(Read { at: m.start(), secret: "{SecretId}".into(), env: None, file: None });
        }
        v
    }

    /// The script's functions: name, parameters, body.
    fn functions(&self) -> Vec<(String, Vec<String>, (usize, usize))> {
        let mut out = Vec::new();
        let t = &self.t;
        match self.lang {
            Lang::Shell => {
                for c in rx(r"(?m)^[ \t]*(?:function\s+)?([\w-]+)\s*(?:\(\))?\s*\{").captures_iter(t) {
                    let m = c.get(0).unwrap();
                    if let Some(end) = close(t, m.end() - 1).or_else(|| t[m.end()..].find("\n}").map(|i| m.end() + i)) {
                        out.push((c[1].to_string(), (1..10).map(|i| i.to_string()).collect(), (m.end(), end)));
                    }
                }
            }
            Lang::Python => {
                for c in rx(r"(?m)^([ \t]*)(?:async\s+)?def\s+(\w+)(\()").captures_iter(t) {
                    let open = c.get(3).unwrap().start();
                    let Some(end) = close(t, open) else { continue };
                    let body = t[end..].find('\n').map_or(t.len(), |i| end + i + 1);
                    out.push((c[2].to_string(), params(&t[open + 1..end]), (body, self.dedent(body, c[1].len()))));
                }
            }
            Lang::Js => {
                let def = rx(
                    r"(?:\bfunction\s+(\w+)\s*(\()|\b(?:const|let|var)\s+(\w+)\s*=\s*(?:async\s*)?(?:function\s*)?(?:(\()|(\w+)\s*=>))",
                );
                for c in def.captures_iter(t) {
                    let name = c.get(1).or_else(|| c.get(3)).unwrap().as_str().to_string();
                    let (ps, after) = match (c.get(2).or_else(|| c.get(4)), c.get(5)) {
                        (Some(o), _) => match close(t, o.start()) {
                            Some(end) => (params(&t[o.end()..end]), end + 1),
                            None => continue,
                        },
                        (_, Some(p)) => (vec![p.as_str().to_string()], c.get(0).unwrap().end()),
                        _ => continue,
                    };
                    let rest = &t[after..];
                    let head = rx(r"^(?:\s*:\s*[\w<>\[\]| ]+)?\s*(?:=>)?\s*(\{)?").captures(rest).unwrap();
                    if c.get(1).is_none() && c.get(5).is_none() && !head[0].contains("=>") && !c[0].contains("function")
                    {
                        continue;
                    }
                    let start = after + head[0].len();
                    let end = match head.get(1) {
                        Some(b) => close(t, after + b.start()).unwrap_or(t.len()),
                        None => t[start..].find([';', '\n']).map_or(t.len(), |i| start + i),
                    };
                    out.push((name, ps, (start, end)));
                }
            }
        }
        out
    }

    /// Where the block that starts at `from` ends: the first line indented no more than `indent`.
    pub(super) fn dedent(&self, from: usize, indent: usize) -> usize {
        let mut at = from;
        for l in self.t[from..].split_inclusive('\n') {
            if !l.trim().is_empty() && l.len() - l.trim_start().len() <= indent {
                break;
            }
            at += l.len();
        }
        at
    }

    fn wrappers(&self, functions: &[(String, Vec<String>, (usize, usize))], known: &[Wrapper]) -> Vec<Wrapper> {
        let mut out: Vec<Wrapper> = Vec::new();
        for (name, params, body) in functions {
            let mut reads = self.primitive_reads();
            reads.extend(self.calls(known));
            for r in reads.into_iter().filter(|r| (body.0..body.1).contains(&r.at)) {
                let number = |t: &str| {
                    rx(HOLE)
                        .replace_all(t, |c: &regex::Captures| match params.iter().position(|p| *p == c[1]) {
                            Some(i) => format!("{{#{i}}}"),
                            None => c[0].to_string(),
                        })
                        .into_owned()
                };
                let resolve = |t: &str, at: usize| number(&self.resolve(t, at, params));
                let secret = resolve(&r.secret, r.at);
                if !secret.contains("{#") {
                    continue;
                }
                let own = self
                    .targets(&r)
                    .into_iter()
                    .map(|(e, at)| (resolve(&e, at), at))
                    .find(|(e, _)| e.contains("{#") || r.env.is_some());
                let file = own.as_ref().and_then(|(_, at)| self.file_path(*at)).map(|f| resolve(&f, r.at));
                out.push(Wrapper {
                    name: name.clone(),
                    params: params.clone(),
                    body: *body,
                    secret,
                    env: own.map(|o| o.0),
                    file: file.or_else(|| r.file.clone()),
                });
                break;
            }
        }
        out
    }

    /// Calls of the script's own reading functions.
    fn calls(&self, wrappers: &[Wrapper]) -> Vec<Read> {
        let mut out = Vec::new();
        for w in wrappers {
            let name = regex::escape(&w.name);
            let mut found: Vec<(usize, Vec<String>)> = Vec::new();
            if self.lang == Lang::Shell {
                let call = rx(&format!(r"(?m)(?:^|[\s;&|(`])({name})[ \t]+([^\n;|)&>]+)"));
                for c in call.captures_iter(&self.t) {
                    let args = rx(WORD).find_iter(&c[2]).map(|m| template(self.lang, m.as_str())).collect();
                    found.push((c.get(1).unwrap().start(), args));
                }
            } else {
                for c in rx(&format!(r"\b({name})\(")).captures_iter(&self.t) {
                    let (at, open) = (c.get(1).unwrap().start(), c.get(0).unwrap().end() - 1);
                    let before = self.t[..at].trim_end();
                    if before.ends_with("def") || before.ends_with("function") {
                        continue;
                    }
                    let Some(end) = close(&self.t, open) else { continue };
                    let mut args = vec![String::new(); w.params.len()];
                    for (i, a) in split(&self.t[open + 1..end]).into_iter().enumerate() {
                        let named = rx(r"^(\w+)\s*=\s*([^=].*)$").captures(a);
                        let (i, a) = match &named {
                            Some(c) => {
                                (w.params.iter().position(|p| *p == c[1]).unwrap_or(i), c.get(2).unwrap().as_str())
                            }
                            None => (i, a),
                        };
                        if let Some(slot) = args.get_mut(i) {
                            *slot = template(self.lang, a);
                        }
                    }
                    found.push((at, args));
                }
                // `NAMES.map(get)`
                for c in rx(&format!(r"([\w.]+)\.map\(\s*({name})\s*\)")).captures_iter(&self.t) {
                    found.push((c.get(2).unwrap().start(), vec![format!("{{{}@}}", &c[1])]));
                }
            }
            for (at, args) in found {
                let fill = |t: &str| {
                    let f = rx(r"\{#(\d+)\}").replace_all(t, |c: &regex::Captures| {
                        c[1].parse::<usize>().ok().and_then(|i| args.get(i)).cloned().unwrap_or_default()
                    });
                    f.into_owned()
                };
                let secret = fill(&w.secret);
                out.push(Read { at, secret, env: w.env.as_deref().map(fill), file: w.file.as_deref().map(fill) });
            }
        }
        out
    }

    /// `t` with the variables that hold one string replaced by it, as far as that is known at `at`.
    pub(super) fn resolve(&self, t: &str, at: usize, keep: &[String]) -> String {
        let mut t = t.to_string();
        for _ in 0..4 {
            let next = rx(HOLE)
                .replace_all(&t, |c: &regex::Captures| {
                    let v = &c[1];
                    if self.stage.contains(v) || v == "STAGE" {
                        return "{STAGE}".into();
                    }
                    if keep.iter().any(|k| k == v) || self.binding(v, at).is_some() {
                        return c[0].to_string();
                    }
                    let set = self.strings.iter().rev().find(|(p, n, _)| n == v && *p < at);
                    set.filter(|(_, _, s)| !s.contains(&c[0])).map_or(c[0].to_string(), |(_, _, s)| s.clone())
                })
                .into_owned();
            if next == t {
                break;
            }
            t = next;
        }
        t
    }

    // ------------------------------------------------------------ where a value goes

    /// The variables a read ends up in, as templates, and where each is written.
    fn targets(&self, r: &Read) -> Vec<(String, usize)> {
        if let Some(e) = &r.env {
            return vec![(e.clone(), r.at)];
        }
        let Some((key, at)) = self.assigned(r.at) else { return Vec::new() };
        if key.contains('{') || (is_env_name(&key) && self.lang != Lang::Shell) {
            return vec![(key, at)];
        }
        // Held in a variable first: every place it is written under a name.
        let k = regex::escape(&key);
        let uses = rx(&format!(r#"(\{{[\w.]+\}}|[A-Za-z_][\w.]*|\[\w+\])["'`\]]*\s*[:=]\s*["'`]?\{{?{k}\b"#));
        let mut out: Vec<(String, usize)> = Vec::new();
        for c in uses.captures_iter(&self.t).filter(|c| c.get(0).unwrap().start() > r.at) {
            let (name, at) = (self.key(&c[1], c.get(1).unwrap().start()), c.get(1).unwrap().start());
            if (is_env_name(&name) || name.contains('{')) && !out.iter().any(|o| o.0 == name) {
                out.push((name, at));
            }
        }
        if out.is_empty() && is_env_name(&key) {
            out.push((key, at));
        }
        out
    }

    /// A key as a template: a loop's variable without quotes stands for its value.
    fn key(&self, k: &str, at: usize) -> String {
        let k = k.trim_matches(['[', ']']);
        let last = k.rsplit('.').next().unwrap_or(k);
        if k.contains('{') {
            k.to_string()
        } else if is_env_name(last) {
            last.to_string()
        } else if self.binding(k.split('.').next().unwrap_or(k), at).is_some() {
            format!("{{{k}}}")
        } else {
            k.to_string()
        }
    }

    /// The name whose value the expression around `at` is: back over calls and quotes to `=` or `:`.
    fn assigned(&self, at: usize) -> Option<(String, usize)> {
        let t = &self.t;
        let mut i = at;
        while i > 0 {
            let c = t[..i].chars().next_back()?;
            i -= c.len_utf8();
            match c {
                ',' | ';' => return None,
                '\n' => {
                    if !t[..i].trim_end().ends_with(['(', '{', '[', '\\', ':', '=']) {
                        return None;
                    }
                }
                '=' | ':' => {
                    let (before, after) = (t[..i].chars().next_back(), t[i + 1..].chars().next());
                    if c == '=' && (matches!(before, Some('=' | '!' | '<' | '>')) || matches!(after, Some('=' | '>'))) {
                        return None;
                    }
                    let from = (i.saturating_sub(160)..i).find(|k| t.is_char_boundary(*k)).unwrap_or(i);
                    let mut head = t[from..i].to_string();
                    if c == '=' {
                        head = rx(r"(\w)\s*:\s*[\w<>\[\]|. ]+$").replace(&head, "$1").into_owned();
                    }
                    let name =
                        rx(r#"(?:\[\s*(["'`]?)([\w.{}]+)["'`]?\s*\]|["'`]?([\w.{}-]+)["'`]?)\s*$"#).captures(&head)?;
                    let start = from + name.get(0)?.start();
                    if let Some(k) = name.get(2) {
                        let bare = name[1].is_empty() && !k.as_str().contains('{');
                        return Some((if bare { format!("{{{}}}", k.as_str()) } else { k.as_str().into() }, start));
                    }
                    let k = &name[3];
                    // An option of the command (`--region=x`), or the brace of an f-string.
                    if k.starts_with('-') {
                        continue;
                    }
                    let k = k.trim_start_matches(|c: char| c == '{' && !k.contains('}'));
                    return Some((self.key(k, at), start));
                }
                _ => {}
            }
        }
        None
    }

    // ------------------------------------------------------------ loops

    fn binding(&self, var: &str, at: usize) -> Option<(&Loop, usize)> {
        let var = var.split('.').next().unwrap_or(var);
        let is = |v: &String| v.trim_end_matches('@') == var;
        self.loops.iter().rev().filter(|l| l.at <= at).find_map(|l| Some((l, l.vars.iter().position(is)?)))
    }

    /// Every way the variables of `templates` can be bound at `at`; variables it can't are left.
    fn bind(&self, templates: &[&str], at: usize) -> Vec<BTreeMap<String, Lit>> {
        let mut all: Vec<BTreeMap<String, Lit>> = vec![BTreeMap::new()];
        let hole = rx(r"\{([\w.@]+)\}");
        for t in templates {
            for c in hole.captures_iter(t) {
                self.extend(&mut all, &c[1], at, 0);
            }
        }
        all
    }

    fn extend(&self, all: &mut Vec<BTreeMap<String, Lit>>, var: &str, at: usize, depth: usize) {
        let name = var.split('.').next().unwrap_or(var).to_string();
        if depth > 4 || all.iter().any(|m| m.contains_key(&name)) {
            return;
        }
        // `NAMES.map(get)`: each of the list.
        if let Some(list) = name.strip_suffix('@') {
            let rows = self.literal(list, at).map(|l| l.rows(false)).unwrap_or_default();
            *all = all
                .iter()
                .flat_map(|m| rows.iter().filter_map(|r| Some((r.first()?.clone(), m.clone()))))
                .map(|(v, mut m)| {
                    m.insert(name.clone(), v);
                    m
                })
                .collect();
            return;
        }
        let Some((l, _)) = self.binding(&name, at) else { return };
        let over = l.over.trim().trim_matches(['"', '{', '}']);
        let ident = rx(r"^[\w.]+$").is_match(over);
        if ident && self.binding(over, l.at.saturating_sub(1)).is_some() {
            self.extend(all, over, l.at.saturating_sub(1), depth + 1);
        }
        let mut out = Vec::new();
        for m in all.iter() {
            let lit = match m.get(over) {
                Some(l) => Some(l.clone()),
                None if ident => self.literal(over, l.at),
                None if self.lang == Lang::Shell => Some(words(&l.over)),
                None => Lit::parse(&l.over),
            };
            for row in lit.map(|x| x.rows(l.pairs)).unwrap_or_default() {
                let mut m = m.clone();
                for (i, v) in l.vars.iter().enumerate() {
                    // `{ env, secret }` takes the field of that name.
                    let value = match v.strip_suffix('@') {
                        Some(f) => row.first().and_then(|r| r.field(f)).map(Lit::Str),
                        None => row.get(i).cloned(),
                    };
                    if let Some(x) = value {
                        m.insert(v.trim_end_matches('@').to_string(), x);
                    }
                }
                out.push(m);
            }
        }
        if !out.is_empty() {
            *all = out;
        }
    }

    pub(super) fn literal(&self, name: &str, at: usize) -> Option<Lit> {
        self.lits.iter().rev().find(|(p, n, _)| n == name && *p < at).map(|l| l.2.clone())
    }

    fn give(&self, r: &Read, found: &mut Found) {
        let line = self.line(r.at);
        let secret = self.resolve(&r.secret, r.at, &[]);
        let targets = self.targets(r);
        if targets.is_empty() {
            found.notes.push(format!("line {line}: which variable the secret it reads there goes to"));
            return;
        }
        for (env, at) in targets {
            let env = self.resolve(&env, at, &[]);
            let file = r.file.clone().or_else(|| self.file_path(at)).map(|f| self.resolve(&f, at, &[]));
            let file = file.or_else(|| {
                let only = self.only_file()?;
                found.notes.push(format!("line {line}: which file it goes to; taken to be the only one, {only}"));
                Some(only)
            });
            let mut missed = false;
            for m in self.bind(&[&secret, &env, file.as_deref().unwrap_or("")], at.max(r.at)) {
                let fill = |t: &str| {
                    rx(r"\{([\w@]+)(?:\.(\w+))?\}")
                        .replace_all(t, |c: &regex::Captures| {
                            let v = m.get(&c[1]).and_then(|l| l.field(c.get(2).map_or("", |f| f.as_str())));
                            v.unwrap_or_else(|| c[0].to_string())
                        })
                        .into_owned()
                };
                let (secret, env) = (fill(&secret), fill(&env));
                if !is_env_name(&env) {
                    missed = true;
                    continue;
                }
                let folder = file.as_deref().and_then(|f| folder(&fill(f)));
                if folder.is_none() && self.lang != Lang::Shell {
                    found.notes.push(format!("line {line}: which file {env} goes to"));
                } else if folder.is_none() {
                    found.notes.push(format!("line {line}: which folder's file {env} goes to"));
                }
                found.gives.push(Give { env, secret, folder: folder.unwrap_or_default(), line });
            }
            if missed {
                found.notes.push(format!("line {line}: the names of the variables it writes there"));
            }
        }
    }

    /// Variables written with a value of their own in the script. Only values that can't be a
    /// secret (a local URL, a port, true or false) are repeated; the others are named.
    fn plain_values(&self, found: &mut Found) {
        let set = rx(r#"(?m)["'`]?\b([A-Z][A-Z0-9_]*)["'`]?\s*[=:]\s*["'`]?([^\s"'`,;{}\\$]+)"#);
        for c in set.captures_iter(&self.t) {
            let at = c.get(1).unwrap().start();
            let line = self.line(at);
            let Some(file) = self.file_path(at) else { continue };
            let env = c[1].to_string();
            if found.gives.iter().any(|g| g.env == env)
                || (self.lang != Lang::Shell && self.strings.iter().any(|s| s.0 == at))
            {
                continue;
            }
            let folder = folder(&self.resolve(&file, at, &[])).unwrap_or_default();
            match literal_value(&c[2]) {
                Some(v) => found.values.push((folder, env, v)),
                None if rx(r"^[a-z_]\w*[\[(.]?").is_match(&c[2]) && self.lang != Lang::Shell => {}
                None => found.notes.push(format!(
                    "line {line}: {env} has a value written in the script: if it isn't a secret, add it under `values`"
                )),
            }
        }
    }
}

/// Words of a shell list.
fn words(t: &str) -> Lit {
    let w = t.split_whitespace().map(|w| w.trim_matches(['"', '\''])).filter(|w| !w.is_empty() && !w.contains('$'));
    Lit::List(w.map(|w| Lit::Str(w.into())).collect())
}

/// An argument as a template: a string's text, or `{name}`.
fn template(lang: Lang, arg: &str) -> String {
    let a = arg.trim();
    if lang == Lang::Shell {
        return a.replace(['"', '\''], "");
    }
    let quoted = rx(r#"^[frb]{0,2}["'`](.*)["'`]$"#).captures(a).map(|c| c[1].to_string());
    match quoted {
        Some(q) => q,
        None if a.contains('{') => a.to_string(),
        None if rx(r"^[\w.]+$").is_match(a) => format!("{{{a}}}"),
        None => "{?}".into(),
    }
}

fn params(t: &str) -> Vec<String> {
    let name = |p: &str| p.split([':', '=']).next().unwrap_or(p).trim_matches(['*', '.', ' ', '{', '}']).to_string();
    split(t).into_iter().map(name).collect()
}

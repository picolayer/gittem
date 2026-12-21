//! Ruby routes: Sinatra's `get '/x' do`, and Rails' `config/routes.rb` (verbs, `namespace` and
//! `scope` blocks, `resources` and `resource` with their standard actions, nested resources,
//! `member` and `collection`).

use std::sync::OnceLock;

use regex::Regex;

use super::push;
use crate::contracts::{Provider, re};

pub(in crate::contracts) fn ruby(path: &str, text: &str, out: &mut Vec<Provider>) {
    let file = path.rsplit('/').next().unwrap_or(path);
    if path.ends_with("config/routes.rb") || path.contains("config/routes/") {
        rails(path, text, out);
    } else if text.contains("sinatra") || text.contains("Sinatra::") {
        sinatra(path, text, out);
    } else if file == "routes.rb" && text.contains(".routes.draw") {
        rails(path, text, out);
    }
}

fn sinatra(path: &str, text: &str, out: &mut Vec<Provider>) {
    static VERB: OnceLock<Regex> = OnceLock::new();
    let verb =
        re(&VERB, r#"^\s*(get|post|put|patch|delete|options|head)\s*\(?\s*['"](/[^'"]*)['"][^\n]*(?:\bdo\b|\{)"#);
    for (i, l) in text.lines().enumerate() {
        if let Some(c) = verb.captures(l) {
            push(out, path, &c[1].to_ascii_uppercase(), &c[2], None, i + 1);
        }
    }
}

/// One open `do … end` block of a routes file: the path prefix inside it, and for `resources`
/// the prefix of its members (`/photos/{}`), which nested resources and `member` use.
struct Block {
    prefix: String,
    member: Option<String>,
}

const ACTIONS: [(&str, &str, &str); 8] = [
    ("index", "GET", ""),
    ("create", "POST", ""),
    ("new", "GET", "/new"),
    ("show", "GET", "/{id}"),
    ("edit", "GET", "/{id}/edit"),
    ("update", "PATCH", "/{id}"),
    ("update", "PUT", "/{id}"),
    ("destroy", "DELETE", "/{id}"),
];

/// The actions an `only:` / `except:` list keeps.
fn kept(line: &str, singular: bool) -> Vec<&'static str> {
    static LIST: OnceLock<Regex> = OnceLock::new();
    let list = re(&LIST, r"\b(only|except):\s*(\[[^\]]*\]|:\w+|%i\[[^\]]*\])");
    let all: Vec<&str> = ["index", "create", "new", "show", "edit", "update", "destroy"]
        .into_iter()
        .filter(|a| !(singular && *a == "index"))
        .collect();
    let Some(c) = list.captures(line) else { return all };
    let named: Vec<String> = c[2]
        .split(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
        .filter(|s| !s.is_empty() && *s != "i")
        .map(String::from)
        .collect();
    if &c[1] == "only" {
        all.into_iter().filter(|a| named.iter().any(|n| n == a)).collect()
    } else {
        all.into_iter().filter(|a| !named.iter().any(|n| n == a)).collect()
    }
}

fn rails(path: &str, text: &str, out: &mut Vec<Provider>) {
    static NS: OnceLock<Regex> = OnceLock::new();
    static SCOPE: OnceLock<Regex> = OnceLock::new();
    static RES: OnceLock<Regex> = OnceLock::new();
    static VERB: OnceLock<Regex> = OnceLock::new();
    static TO: OnceLock<Regex> = OnceLock::new();
    let ns = re(&NS, r"^\s*namespace\s+:?['\x22]?(\w+)");
    let scope = re(&SCOPE, r#"^\s*scope\s*\(?\s*(?:path:\s*)?['"]([^'"]*)['"]"#);
    let res = re(&RES, r"^\s*(resources|resource)\s+:(\w+)");
    let verb = re(&VERB, r#"^\s*(get|post|put|patch|delete|match)\s*\(?\s*(?:['"]([^'"]*)['"]|:(\w+))"#);
    let to = re(&TO, r#"(?:to:\s*|=>\s*)['"]([\w/]+#\w+)['"]"#);
    let mut stack: Vec<Block> = Vec::new();
    let opens = |l: &str| {
        let code = l.split(" #").next().unwrap_or(l).trim_end();
        code.ends_with(" do") || code.contains(" do |")
    };
    let here = |stack: &[Block]| stack.last().map(|b| b.prefix.clone()).unwrap_or_default();
    for (i, l) in text.lines().enumerate() {
        let t = l.trim();
        if t.starts_with('#') {
            continue;
        }
        if t == "end" || t.starts_with("end ") || t.starts_with("end.") {
            stack.pop();
            continue;
        }
        let cur = here(&stack);
        let member_of = stack.last().and_then(|b| b.member.clone());
        if let Some(c) = res.captures(l) {
            let singular = &c[1] == "resource";
            // Nested resources sit under their parent's member path.
            let base = member_of.clone().unwrap_or(cur.clone());
            let coll = format!("{}/{}", base.trim_end_matches('/'), &c[2]);
            for a in kept(l, singular) {
                for (name, method, sub) in ACTIONS.iter().filter(|(n, _, _)| *n == a) {
                    let sub = if singular { sub.replace("/{id}", "") } else { sub.to_string() };
                    push(out, path, method, &format!("{coll}{sub}"), Some(format!("{}#{name}", &c[2])), i + 1);
                }
            }
            if opens(l) {
                let member = if singular { coll.clone() } else { format!("{coll}/{{id}}") };
                stack.push(Block { prefix: coll, member: Some(member) });
            }
            continue;
        }
        if let Some(c) = verb.captures(l) {
            let sub = c.get(2).or(c.get(3)).map_or("", |m| m.as_str());
            let method = if &c[1] == "match" { "ANY".to_string() } else { c[1].to_ascii_uppercase() };
            let symbol = to.captures(l).map(|x| x[1].to_string());
            push(
                out,
                path,
                &method,
                &format!("{}/{}", cur.trim_end_matches('/'), sub.trim_start_matches('/')),
                symbol,
                i + 1,
            );
            if opens(l) {
                stack.push(Block { prefix: cur, member: None });
            }
            continue;
        }
        if !opens(l) {
            continue;
        }
        let block = if let Some(c) = ns.captures(l) {
            Block { prefix: format!("{}/{}", cur.trim_end_matches('/'), &c[1]), member: None }
        } else if let Some(c) = scope.captures(l) {
            Block { prefix: format!("{}/{}", cur.trim_end_matches('/'), c[1].trim_matches('/')), member: None }
        } else if t.starts_with("member") {
            Block { prefix: member_of.unwrap_or(cur), member: None }
        } else if t.starts_with("collection") {
            Block { prefix: cur, member: None }
        } else {
            // `draw do`, `constraints … do`, `concern … do`: no path of their own.
            Block { prefix: cur, member: member_of }
        };
        stack.push(block);
    }
}

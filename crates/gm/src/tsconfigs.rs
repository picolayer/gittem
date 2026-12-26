//! Which configs `tsc` checks in a folder. A `tsconfig.json` may list no files and only refer to
//! others (`tsconfig.app.json` and `tsconfig.node.json`, as Vite's templates do): checked by
//! itself, it finds nothing wrong with anything.

use std::path::{Component, Path, PathBuf};

use serde_json::Value;

const MAIN: &str = "tsconfig.json";
/// More than this many is a repository of packages, each with a folder of its own to check.
const MOST: usize = 8;

/// The configs to check in `dir`, relative to it. Empty: its `tsconfig.json` only refers to
/// packages that are checked in their own folders.
pub fn of(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut seen = vec![PathBuf::from(MAIN)];
    let mut at = 0;
    while at < seen.len() && out.len() < MOST {
        let rel = seen[at].clone();
        at += 1;
        let refs = read(&dir.join(&rel)).as_ref().and_then(refers_only);
        let Some(refs) = refs else {
            out.push(rel.to_string_lossy().into_owned());
            continue;
        };
        for r in refs {
            let mut to = tidy(&rel.parent().unwrap_or(Path::new("")).join(r));
            if dir.join(&to).is_dir() {
                if dir.join(&to).join("package.json").is_file() {
                    continue;
                }
                to = to.join(MAIN);
            }
            if !seen.contains(&to) && dir.join(&to).is_file() {
                seen.push(to);
            }
        }
    }
    out
}

fn read(path: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).or_else(|_| serde_json::from_str(&crate::rules::strip_jsonc(&text))).ok()
}

/// What a config that has no files of its own refers to.
fn refers_only(c: &Value) -> Option<Vec<String>> {
    let none = |k: &str| c[k].as_array().is_some_and(Vec::is_empty);
    if !none("files") || !(c["include"].is_null() || none("include")) {
        return None;
    }
    let refs: Vec<String> =
        c["references"].as_array()?.iter().filter_map(|r| r["path"].as_str().map(String::from)).collect();
    (!refs.is_empty()).then_some(refs)
}

/// Without `.` and `a/..`.
fn tidy(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_a_config_that_only_refers_to_others() {
        let t = std::env::temp_dir().join(format!("gm-tsconfigs-{}", uuid::Uuid::new_v4().simple()));
        for d in ["e2e", "packages/cart", "lib"] {
            std::fs::create_dir_all(t.join(d)).unwrap();
        }
        let write = |f: &str, text: &str| std::fs::write(t.join(f), text).unwrap();
        assert_eq!(of(&t), [MAIN], "no config at all: tsc says so");
        write(MAIN, r#"{ "include": ["src"], "references": [{ "path": "./lib" }] }"#);
        assert_eq!(of(&t), [MAIN], "it has files of its own");
        write(
            MAIN,
            r#"{ // for the editor
              "files": [],
              "references": [{ "path": "./tsconfig.app.json" }, { "path": "e2e" }, { "path": "packages/cart" }, { "path": "./gone.json" }, { "path": "lib/tsconfig.all.json" }],
            }"#,
        );
        write("tsconfig.app.json", r#"{ "include": ["src"] }"#);
        write("e2e/tsconfig.json", "{}");
        write(
            "lib/tsconfig.all.json",
            r#"{ "files": [], "references": [{ "path": "../tsconfig.app.json" }, { "path": "./tsconfig.json" }] }"#,
        );
        write("lib/tsconfig.json", "{}");
        write("packages/cart/tsconfig.json", "{}");
        write("packages/cart/package.json", "{}");
        assert_eq!(of(&t), ["tsconfig.app.json", "e2e/tsconfig.json", "lib/tsconfig.json"]);
        write(MAIN, r#"{ "files": [], "references": [{ "path": "packages/cart" }] }"#);
        assert!(of(&t).is_empty(), "the package is checked by itself");
        std::fs::remove_dir_all(&t).unwrap();
    }
}

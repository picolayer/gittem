//! Suppression comments: reading them (`# type: ignore[code]`, `# noqa`, `eslint-disable`,
//! `#[allow]`, …), and whether the project's own checkers read them: the type checker, linter and
//! formatter `gm tools` resolves per folder decide whether `# ty: ignore` or `biome-ignore` does
//! anything.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use regex::Regex;

use super::{re, under};
use crate::index::Lang;

/// The suppression a line holds (an attribute or pragma) or its comment does, and the rules it names.
pub(super) fn suppression(raw_line: &str, comment: Option<&str>) -> Option<(String, Vec<String>)> {
    static ESLINT: OnceLock<Regex> = OnceLock::new();
    static NOQA: OnceLock<Regex> = OnceLock::new();
    static TYPEIGN: OnceLock<Regex> = OnceLock::new();
    static PYLINT: OnceLock<Regex> = OnceLock::new();
    static ALLOW: OnceLock<Regex> = OnceLock::new();
    static PRAGMA: OnceLock<Regex> = OnceLock::new();
    static NOLINT: OnceLock<Regex> = OnceLock::new();
    let split = |s: &str| {
        s.split([',', ' '])
            .map(|x| x.trim())
            .filter(|x| !x.is_empty() && !x.starts_with("--"))
            .map(String::from)
            .take(8)
            .collect::<Vec<_>>()
    };
    // Attributes and pragmas live outside comments.
    let t = raw_line.trim_start();
    if let Some(c) = re(&ALLOW, r"^#!?\[allow\(([^)]*)\)\]").captures(t) {
        return Some(("#[allow]".into(), split(&c[1])));
    }
    if let Some(c) = re(&PRAGMA, r"^#pragma warning disable\s*(.*)").captures(t) {
        return Some(("#pragma warning disable".into(), split(c[1].split("//").next().unwrap_or(""))));
    }
    let c = comment?;
    if let Some(m) = re(&ESLINT, r"^eslint-disable(?:-next-line|-line)?\b\s*([^*]*)").captures(c) {
        return Some(("eslint-disable".into(), split(m[1].split("--").next().unwrap_or(""))));
    }
    for (pat, kind) in [
        ("@ts-ignore", "@ts-ignore"),
        ("@ts-expect-error", "@ts-expect-error"),
        ("@ts-nocheck", "@ts-nocheck"),
        ("biome-ignore", "biome-ignore"),
        ("istanbul ignore", "istanbul ignore"),
        ("c8 ignore", "c8 ignore"),
        ("prettier-ignore", "prettier-ignore"),
        ("ReSharper disable", "ReSharper disable"),
    ] {
        if let Some(rest) = c.strip_prefix(pat) {
            let rest = rest.trim();
            let rules = if kind == "biome-ignore" || kind == "ReSharper disable" {
                split(rest.split(':').next().unwrap_or(""))
            } else {
                vec![]
            };
            return Some((kind.into(), rules));
        }
    }
    if let Some(m) = re(&TYPEIGN, r"\btype:\s*ignore(?:\[([^\]]*)\])?").captures(c) {
        return Some(("type: ignore".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    if let Some(m) = re(&NOQA, r"(?i)\bnoqa\b(?::\s*([\w, ]+))?").captures(c) {
        return Some(("noqa".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    if let Some(m) = re(&PYLINT, r"\b(pylint|pyright|mypy|ty):\s*(?:disable=|ignore\[?)([\w,\- ]*)").captures(c) {
        return Some((format!("{}: ignore", &m[1]), split(&m[2])));
    }
    if c.starts_with("nosec") || c.starts_with("#nosec") {
        return Some(("nosec".into(), vec![]));
    }
    if c.starts_with("pragma: no cover") {
        return Some(("pragma: no cover".into(), vec![]));
    }
    if let Some(m) = re(&NOLINT, r"^nolint(?::([\w,]+))?").captures(c) {
        return Some(("nolint".into(), m.get(1).map(|x| split(x.as_str())).unwrap_or_default()));
    }
    None
}

/// The project's own checkers, which decide whether a suppression comment does anything: under
/// ty a mypy-coded `# type: ignore[arg-type]` is an ordinary comment.
pub struct Checkers {
    /// (language, job, tool, repo-relative folders it runs in).
    tools: Vec<(String, String, &'static str, Vec<String>)>,
    /// Folders whose ty settings turn off reading `type: ignore` (respect-type-ignore-comments).
    ty_skips_type_ignore: Vec<String>,
}

impl Checkers {
    /// The checkers `gm tools` resolves for the project at `root`.
    pub fn of(root: &std::path::Path, languages: &BTreeMap<String, usize>) -> Checkers {
        let tc = crate::toolchain::resolve(root, languages);
        let tools: Vec<(String, String, &'static str, Vec<String>)> = tc
            .tools
            .into_iter()
            .filter(|t| matches!(t.job.as_str(), "typecheck" | "lint" | "format"))
            .map(|t| (t.lang, t.job, t.tool, t.units))
            .collect();
        let ty_skips_type_ignore = tools
            .iter()
            .filter(|t| t.2 == "ty")
            .flat_map(|t| t.3.iter())
            .filter(|u| {
                ["pyproject.toml", "ty.toml"].iter().any(|f| {
                    std::fs::read_to_string(root.join(u.as_str()).join(f)).is_ok_and(|t| {
                        t.lines().any(|l| {
                            let l: String =
                                l.split('#').next().unwrap_or("").chars().filter(|c| !c.is_whitespace()).collect();
                            l == "respect-type-ignore-comments=false"
                        })
                    })
                })
            })
            .cloned()
            .collect();
        Checkers { tools, ty_skips_type_ignore }
    }

    /// The tool doing `job` for a file in `lang`: the one whose folder holds it most closely.
    pub(super) fn tool(&self, lang: &str, job: &str, path: &str) -> Option<&'static str> {
        self.tools
            .iter()
            .filter(|(l, j, ..)| l == lang && j == job)
            .filter_map(|(_, _, tool, units)| {
                units.iter().filter(|u| under(path, u)).map(|u| u.len()).max().map(|depth| (depth, *tool))
            })
            .max_by_key(|(depth, _)| *depth)
            .map(|(_, t)| t)
    }

    /// "python typecheck: ty", for the report.
    pub(super) fn names(&self) -> Vec<String> {
        let mut v: Vec<String> = self.tools.iter().map(|(l, j, t, _)| format!("{l} {j}: {t}")).collect();
        v.sort();
        v.dedup();
        v
    }

    /// Why a suppression does nothing for its file's checker, when it doesn't.
    pub(super) fn inert(&self, kind: &str, rules: &[String], path: &str) -> Option<String> {
        let lang = Lang::from_path(std::path::Path::new(path)).map(|l| crate::toolchain::lang_of_index(l.name()))?;
        match (lang, kind) {
            ("python", "type: ignore" | "ty: ignore" | "pyright: ignore") => {
                let checker = self.tool("python", "typecheck", path)?;
                match (checker, kind) {
                    ("ty", "type: ignore") if !rules.is_empty() => Some(
                        "ty, the project's type checker here, doesn't read a `type: ignore` with codes (they are mypy's rule names): write `# ty: ignore[<rule>]`".into(),
                    ),
                    ("ty", "type: ignore") if self.ty_skips_type_ignore.iter().any(|u| under(path, u)) => Some(
                        "ty is set not to read `type: ignore` here (respect-type-ignore-comments = false): write `# ty: ignore[<rule>]`".into(),
                    ),
                    ("mypy" | "pyright", "ty: ignore") | ("ty" | "mypy", "pyright: ignore") => Some(format!(
                        "{checker}, the project's type checker here, doesn't read `{kind}`: write {}",
                        match checker {
                            "ty" => "`# ty: ignore[<rule>]`",
                            "pyright" => "`# pyright: ignore[<rule>]`",
                            _ => "`# type: ignore[<code>]`",
                        }
                    )),
                    _ => None,
                }
            }
            ("typescript", "eslint-disable") => match self.tool("typescript", "lint", path)? {
                "biome" => Some(
                    "biome, the project's linter here, doesn't read `eslint-disable`: write `// biome-ignore lint/<group>/<rule>: <why>`".into(),
                ),
                _ => None,
            },
            ("typescript", "biome-ignore") => {
                let lint = self.tool("typescript", "lint", path);
                let format = self.tool("typescript", "format", path);
                (lint.is_some_and(|l| l != "biome") && format.is_none_or(|f| f != "biome-format")).then(|| {
                    format!(
                        "{}, the project's linter here, doesn't read `biome-ignore`: write `// eslint-disable-next-line <rule>`",
                        lint.unwrap_or("")
                    )
                })
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::*;
    use super::suppression;

    #[test]
    fn suppressions() {
        assert_eq!(
            suppression(
                "// eslint-disable-next-line no-console, react/no-danger",
                Some("eslint-disable-next-line no-console, react/no-danger")
            )
            .unwrap()
            .1,
            vec!["no-console", "react/no-danger"]
        );
        assert_eq!(
            suppression("x = 1  # type: ignore[attr-defined]", Some("type: ignore[attr-defined]")).unwrap().0,
            "type: ignore"
        );
        assert_eq!(
            suppression("#[allow(dead_code)]", None).unwrap(),
            ("#[allow]".into(), vec!["dead_code".to_string()])
        );
        assert_eq!(suppression("y()  # noqa: E501", Some("noqa: E501")).unwrap().1, vec!["E501"]);
        assert_eq!(
            suppression("f(x)  # ty: ignore[invalid-argument-type]", Some("ty: ignore[invalid-argument-type]"))
                .unwrap(),
            ("ty: ignore".into(), vec!["invalid-argument-type".to_string()])
        );
    }

    fn repo(files: &[(&str, &str)]) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("gm-comments-{}", uuid::Uuid::new_v4().simple()));
        for (p, body) in files {
            let f = d.join(p);
            std::fs::create_dir_all(f.parent().unwrap()).unwrap();
            std::fs::write(f, body).unwrap();
        }
        d
    }

    /// Totals count only the folder asked about, and a suppression the project's checker doesn't
    /// read is reported as doing nothing: under ty, mypy's coded `type: ignore[...]`.
    #[test]
    fn scoped_to_a_folder_and_judged_by_the_project_checker() {
        let d = repo(&[
            ("pyproject.toml", "[project]\nname = \"x\"\n\n[tool.ty.rules]\n"),
            (
                "pkg/a.py",
                "def f(x: int) -> int:\n    return x\n\nf('a')  # type: ignore[arg-type]\nf('b')  # type: ignore\nf('c')  # ty: ignore[invalid-argument-type]\n# TODO: one\n",
            ),
            ("other/b.py", "import os  # noqa: F401\n# TODO: two\n# FIXME: three\n"),
        ]);
        let idx = CodeIndex::build(&d).unwrap();
        let all = analyze(&idx);
        assert_eq!(all.suppressions_total, 4);
        assert_eq!(all.marker_counts.values().sum::<usize>(), 3);
        let pkg = analyze_under(&idx, "pkg/");
        assert_eq!(pkg.path, "pkg");
        assert_eq!(pkg.files, 1);
        assert_eq!(pkg.suppressions_total, 3);
        assert_eq!(pkg.marker_counts.values().sum::<usize>(), 1);
        assert_eq!(pkg.suppressions_inert, 1);
        assert!(pkg.checkers.iter().any(|c| c == "python typecheck: ty"), "{:?}", pkg.checkers);
        let inert: Vec<&Suppression> = pkg.suppressions.iter().filter(|s| s.inert.is_some()).collect();
        assert_eq!(inert.len(), 1);
        assert_eq!(inert[0].line, 4);
        assert!(inert[0].inert.as_deref().unwrap().contains("ty: ignore"));
        assert_eq!(pkg.suppressions[0].line, 4, "what does nothing comes first");
        // A file is a scope too.
        assert_eq!(analyze_under(&idx, "other/b.py").suppressions_total, 1);
        std::fs::remove_dir_all(&d).ok();
    }

    /// Under mypy the same comments read the other way round: `ty: ignore` does nothing.
    #[test]
    fn mypy_projects_ignore_ty_comments() {
        let d = repo(&[
            ("pyproject.toml", "[project]\nname = \"x\"\n\n[tool.mypy]\nstrict = true\n"),
            ("a.py", "x: int = 'a'  # type: ignore[assignment]\ny: int = 'b'  # ty: ignore[invalid-assignment]\n"),
        ]);
        let idx = CodeIndex::build(&d).unwrap();
        let r = analyze(&idx);
        assert_eq!(r.suppressions_inert, 1);
        assert_eq!(r.suppressions[0].kind, "ty: ignore");
        assert!(r.suppressions[0].inert.as_deref().unwrap().starts_with("mypy"));
        std::fs::remove_dir_all(&d).ok();
    }
}

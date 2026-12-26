//! Type-check and lint diagnostics from the project's own tools (see `toolchain`), in one shape,
//! and which of them a change introduced.
//!
//! A diagnostic's fingerprint is its tool, code, file, message and the text of its line (not the
//! line number), so code moving up or down doesn't make old problems look new. "New" is the
//! multiset difference against the same tools' run on the base commit.

use std::collections::HashMap;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::background::How;
use crate::git;
use crate::toolchain::{Output, Resolved, ToolDef};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Diag {
    pub tool: String,
    /// Repo-relative.
    pub path: String,
    pub line: usize,
    #[serde(default)]
    pub col: usize,
    /// error | warning
    pub severity: String,
    #[serde(default)]
    pub code: String,
    pub message: String,
    /// The source line, trimmed (part of the fingerprint).
    #[serde(default)]
    pub text: String,
}

impl Diag {
    pub fn fingerprint(&self) -> String {
        // Digits vary (counts, positions); long quoted types vary in how a checker abbreviates
        // them (tsc prints `... 27091 more ...` of a union in whatever order it met the members).
        static LONG: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let long = LONG.get_or_init(|| regex::Regex::new(r#"'[^']{48,}'|"[^"]{48,}"|`[^`]{48,}`"#).unwrap());
        let msg = long.replace_all(&self.message, "<…>");
        let msg: String = msg.chars().map(|c| if c.is_ascii_digit() { '#' } else { c }).collect();
        format!("{}\0{}\0{}\0{}\0{}", self.tool, self.code, self.path, msg, self.text)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToolRun {
    pub tool: String,
    pub job: String,
    pub lang: String,
    /// Repo-relative folder it ran in.
    pub unit: String,
    /// ran | missing (no executable) | failed (crashed, no parsable output) | skipped (no files) |
    /// stopped (a background check, see `background`)
    pub status: String,
    pub ms: u64,
    pub errors: usize,
    pub warnings: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

/// Set by the hub: tools that compile write to a folder of their own, so a check never holds the
/// lock a person's `cargo build` waits for, nor replaces files their `dotnet build` or `dotnet
/// test` reads.
pub static SEPARATE_OUTPUT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Imported by every project of a `dotnet build` before its own settings. The intermediate folder
/// (`obj/`) is in no commit and no build reads what is below `gittem-check`. The restored packages
/// (`obj/project.assets.json`) stay shared.
const DOTNET_PROPS: &str = r#"<Project>
  <PropertyGroup>
    <IntermediateOutputPath>$(BaseIntermediateOutputPath)gittem-check/</IntermediateOutputPath>
    <OutputPath>$(BaseIntermediateOutputPath)gittem-check/bin/</OutputPath>
    <CopyLocalLockFileAssemblies>false</CopyLocalLockFileAssemblies>
    <UseAppHost>false</UseAppHost>
  </PropertyGroup>
</Project>
"#;

/// Give a tool that compiles its own output folder.
fn separate_output(cmd: &mut Command, tool: &str, unit_dir: &Path) {
    match tool {
        "cargo-check" | "clippy" => {
            cmd.env("CARGO_TARGET_DIR", unit_dir.join("target/gittem-check"));
        }
        "dotnet-build" => {
            let file = crate::sysdetect::gittem_dir().join("run/dotnet-check.props");
            let there = std::fs::read(&file).is_ok_and(|t| t == DOTNET_PROPS.as_bytes());
            let write = || {
                std::fs::create_dir_all(file.parent()?).ok()?;
                let new = file.with_extension(format!("{}.new", uuid::Uuid::new_v4().simple()));
                std::fs::write(&new, DOTNET_PROPS).and_then(|()| std::fs::rename(&new, &file)).ok()
            };
            if there || write().is_some() {
                cmd.arg(format!("-p:CustomAfterMicrosoftCommonProps={}", file.display()));
            }
        }
        _ => {}
    }
}

/// Run one tool in one unit. `files`: repo-relative files to check (scoped tools only; `None`
/// checks the whole unit).
pub fn run(root: &Path, r: &Resolved, unit: &str, files: Option<&[String]>, how: How) -> (ToolRun, Vec<Diag>) {
    let def = crate::toolchain::def(r.tool).expect("resolved tool is known");
    let mut tr = ToolRun {
        tool: r.tool.into(),
        job: r.job.clone(),
        lang: r.lang.clone(),
        unit: unit.into(),
        status: "ran".into(),
        ms: 0,
        errors: 0,
        warnings: 0,
        detail: None,
    };
    let Some(bin) = crate::toolchain::locate(root, unit, def.bin) else {
        tr.status = "missing".into();
        tr.detail = Some(format!("`{}` isn't installed: {}", def.bin, r.install));
        return (tr, Vec::new());
    };
    let unit_dir = root.join(unit);
    let mut args: Vec<String> = Vec::new();
    for a in def.args {
        if *a == "{files}" {
            match files {
                Some(fs) => {
                    let mine: Vec<String> = fs
                        .iter()
                        .filter(|f| unit.is_empty() || f.starts_with(&format!("{unit}/")))
                        .filter(|f| file_lang(f) == Some(r.lang.as_str()))
                        .filter(|f| root.join(f).is_file())
                        .map(|f| if unit.is_empty() { f.clone() } else { f[unit.len() + 1..].to_string() })
                        .collect();
                    if mine.is_empty() {
                        tr.status = "skipped".into();
                        return (tr, Vec::new());
                    }
                    args.extend(mine);
                }
                None => args.push(".".into()),
            }
        } else {
            args.push(a.to_string());
        }
    }
    let start = Instant::now();
    let runs = if def.name == "tsc" {
        let with = |c: String| args.iter().map(|a| if a == "tsconfig.json" { c.clone() } else { a.clone() }).collect();
        crate::tsconfigs::of(&unit_dir).into_iter().map(with).collect()
    } else {
        vec![args]
    };
    if runs.is_empty() {
        tr.status = "skipped".into();
        return (tr, Vec::new());
    }
    let (mut text, mut success) = (String::new(), true);
    for args in &runs {
        let mut cmd = Command::new(&bin);
        cmd.env("PATH", crate::toolchain::path_env());
        cmd.args(args).current_dir(&unit_dir).envs(def.env.iter().copied());
        if SEPARATE_OUTPUT.load(std::sync::atomic::Ordering::Relaxed) {
            separate_output(&mut cmd, def.name, &unit_dir);
        }
        if !matches!(how, How::Full) {
            crate::background::bound(&mut cmd, def.name);
        }
        let out = how.output(&mut cmd);
        tr.ms = start.elapsed().as_millis() as u64;
        let out = match out {
            Ok(Some(o)) => o,
            Ok(None) => {
                tr.status = "stopped".into();
                return (tr, Vec::new());
            }
            Err(e) => {
                tr.status = "failed".into();
                tr.detail = Some(e.to_string());
                return (tr, Vec::new());
            }
        };
        if out.status.code().is_none() {
            // Ended from outside, by the system or `hub::helpers`: what it said so far isn't all.
            tr.status = "failed".into();
            tr.detail = Some(format!("`{}` was ended before it finished (memory ran short?)", def.bin));
            return (tr, Vec::new());
        }
        text.push_str(&String::from_utf8_lossy(&out.stdout));
        text.push_str(&String::from_utf8_lossy(&out.stderr));
        success &= out.status.success();
    }
    let mut diags = parse(def, &text, root, unit);
    fill_text(root, &mut diags);
    tr.errors = diags.iter().filter(|d| d.severity == "error").count();
    tr.warnings = diags.len() - tr.errors;
    if !success && diags.is_empty() && def.output != Output::ExitCode {
        tr.status = "failed".into();
        tr.detail = Some(last_lines(&text, 6));
    }
    (tr, diags)
}

pub fn file_lang(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next()?;
    Some(match ext {
        "py" | "pyi" => "python",
        "ts" | "tsx" | "mts" | "cts" | "js" | "jsx" | "mjs" | "cjs" => "typescript",
        "rs" => "rust",
        "cs" => "csharp",
        _ => return None,
    })
}

fn last_lines(s: &str, n: usize) -> String {
    let l: Vec<&str> = s.lines().filter(|l| !l.trim().is_empty()).collect();
    l[l.len().saturating_sub(n)..].join("\n")
}

/// Paths as tools print them (relative to the unit, or absolute) → repo-relative.
fn rel(root: &Path, unit: &str, p: &str) -> String {
    let p = p.trim();
    let pb = Path::new(p);
    let abs = if pb.is_absolute() { pb.to_path_buf() } else { root.join(unit).join(pb) };
    let canon_root = root.canonicalize().unwrap_or(root.to_path_buf());
    let abs = abs.canonicalize().unwrap_or(abs);
    abs.strip_prefix(&canon_root)
        .or_else(|_| abs.strip_prefix(root))
        .map(|x| x.to_string_lossy().to_string())
        .unwrap_or_else(|_| p.to_string())
}

fn sev(s: &str) -> String {
    match s.to_ascii_lowercase().as_str() {
        "warning" | "warn" | "info" | "information" | "note" | "hint" => "warning".into(),
        _ => "error".into(),
    }
}

/// Remove terminal control sequences (colors, and the clear-screen a watch mode prints before
/// each pass even into a pipe).
pub fn strip_ansi(s: &str) -> std::borrow::Cow<'_, str> {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r"\x1b(?:\[[0-9;?]*[ -/]*[@-~]|\][^\x07\x1b]*(?:\x07|\x1b\\)|[@-Z\\-_])").unwrap()
    })
    .replace_all(s, "")
}

pub fn parse(def: &ToolDef, text: &str, root: &Path, unit: &str) -> Vec<Diag> {
    let text = &*strip_ansi(text);
    let mut out = Vec::new();
    let tool = def.name.to_string();
    match def.output {
        Output::Concise => {
            // ruff:  path:1:8: F401 [*] `os` imported but unused
            // ty:    path:3:8: error[unresolved-import] Cannot resolve imported module `x`
            // mypy:  path:3:8: error: Incompatible types  [assignment]
            // pyright: /abs/path:3:8 - error: Message (reportX)
            let re = regex::Regex::new(
                r"^\s*(?P<path>[^\s:][^:]*?):(?P<line>\d+):(?:(?P<col>\d+))?:?\s*(?:-\s*)?(?P<rest>.+)$",
            )
            .unwrap();
            let sev_code = regex::Regex::new(
                r"^(?P<sev>error|warning|info|note|information)(?:\[(?P<code>[\w-]+)\])?:?\s*(?P<msg>.*)$",
            )
            .unwrap();
            let ruff_code = regex::Regex::new(r"^(?P<code>[A-Z]+[0-9]+)\s+(?:\[\*\]\s+)?(?P<msg>.*)$").unwrap();
            let tail_code = regex::Regex::new(r"\s+\[(?P<code>[\w-]+)\]$|\s+\((?P<pcode>report\w+)\)$").unwrap();
            for l in text.lines() {
                let Some(c) = re.captures(l) else { continue };
                let path = &c["path"];
                if path.contains(' ') && !Path::new(path).exists() && !root.join(unit).join(path).exists() {
                    continue;
                }
                let rest = c["rest"].trim();
                let (mut severity, mut code, mut msg) = ("error".to_string(), String::new(), rest.to_string());
                if let Some(s) = sev_code.captures(rest) {
                    severity = sev(&s["sev"]);
                    code = s.name("code").map(|m| m.as_str().to_string()).unwrap_or_default();
                    msg = s["msg"].to_string();
                } else if let Some(s) = ruff_code.captures(rest) {
                    code = s["code"].to_string();
                    msg = s["msg"].to_string();
                } else if !matches!(def.name, "ruff" | "oxlint") {
                    continue;
                }
                // oxlint: `debugger` statement is not allowed [Error/eslint(no-debugger)]
                static OXLINT_RULE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
                    regex::Regex::new(r"\s+\[(?P<sev>Error|Warning)/(?P<code>[^\]]+)\]$").unwrap()
                });
                if let Some(t) = OXLINT_RULE.captures(&msg.clone()) {
                    severity = sev(&t["sev"]);
                    code = t["code"].to_string();
                    msg = msg[..t.get(0).unwrap().start()].to_string();
                }
                if code.is_empty()
                    && let Some(t) = tail_code.captures(&msg.clone())
                {
                    code = t.name("code").or(t.name("pcode")).map(|m| m.as_str().to_string()).unwrap_or_default();
                    msg = msg[..t.get(0).unwrap().start()].to_string();
                }
                if severity == "warning" && msg.starts_with("note") {
                    continue;
                }
                out.push(Diag {
                    tool: tool.clone(),
                    path: rel(root, unit, path),
                    line: c["line"].parse().unwrap_or(0),
                    col: c.name("col").and_then(|m| m.as_str().parse().ok()).unwrap_or(0),
                    severity,
                    code,
                    message: msg.trim().to_string(),
                    text: String::new(),
                });
            }
        }
        Output::Paren => {
            // tsc:    src/a.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.
            // dotnet: /abs/A.cs(10,13): error CS0103: The name 'x' does not exist [/abs/A.csproj]
            let re = regex::Regex::new(r"^\s*(?P<path>[^\s(][^(]*)\((?P<line>\d+),(?P<col>\d+)\):\s*(?P<sev>error|warning)\s+(?P<code>\w+):\s*(?P<msg>.*?)(?:\s+\[[^\]]+\])?\s*$").unwrap();
            for l in text.lines() {
                let Some(c) = re.captures(l) else { continue };
                out.push(Diag {
                    tool: tool.clone(),
                    path: rel(root, unit, &c["path"]),
                    line: c["line"].parse().unwrap_or(0),
                    col: c["col"].parse().unwrap_or(0),
                    severity: sev(&c["sev"]),
                    code: c["code"].to_string(),
                    message: c["msg"].to_string(),
                    text: String::new(),
                });
            }
            // msbuild prints each problem twice (per project and in the summary).
            // tsc: what another project of the repository hasn't built yet isn't a mistake here.
            let mut seen = std::collections::HashSet::new();
            out.retain(|d| !matches!(d.code.as_str(), "TS6305" | "TS6306" | "TS6310"));
            out.retain(|d| seen.insert((d.path.clone(), d.line, d.col, d.code.clone())));
        }
        Output::CargoJson => {
            for l in text.lines() {
                let Ok(v) = serde_json::from_str::<serde_json::Value>(l) else { continue };
                if v["reason"] != "compiler-message" {
                    continue;
                }
                let m = &v["message"];
                let level = m["level"].as_str().unwrap_or("");
                if !matches!(level, "error" | "warning") {
                    continue;
                }
                let Some(span) = m["spans"].as_array().and_then(|s| s.iter().find(|x| x["is_primary"] == true)) else {
                    continue;
                };
                // Spans are relative to the workspace root, which is the unit.
                out.push(Diag {
                    tool: tool.clone(),
                    path: rel(root, unit, span["file_name"].as_str().unwrap_or("")),
                    line: span["line_start"].as_u64().unwrap_or(0) as usize,
                    col: span["column_start"].as_u64().unwrap_or(0) as usize,
                    severity: sev(level),
                    code: m["code"]["code"].as_str().unwrap_or("").to_string(),
                    message: m["message"].as_str().unwrap_or("").to_string(),
                    text: String::new(),
                });
            }
            let mut seen = std::collections::HashSet::new();
            out.retain(|d| seen.insert((d.path.clone(), d.line, d.col, d.message.clone())));
        }
        Output::EslintJson => {
            let start = text.find('[').unwrap_or(0);
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&text[start..]) {
                for f in v.as_array().into_iter().flatten() {
                    let path = rel(root, unit, f["filePath"].as_str().unwrap_or(""));
                    for m in f["messages"].as_array().into_iter().flatten() {
                        out.push(Diag {
                            tool: tool.clone(),
                            path: path.clone(),
                            line: m["line"].as_u64().unwrap_or(0) as usize,
                            col: m["column"].as_u64().unwrap_or(0) as usize,
                            severity: if m["severity"].as_u64() == Some(2) { "error".into() } else { "warning".into() },
                            code: m["ruleId"].as_str().unwrap_or("").to_string(),
                            message: m["message"].as_str().unwrap_or("").to_string(),
                            text: String::new(),
                        });
                    }
                }
            }
        }
        Output::Github => {
            // ::error title=lint/style/noVar,file=src/a.ts,line=3,endLine=3,col=1,endColumn=4::Use let or const
            let re = regex::Regex::new(r"^::(?P<sev>error|warning|notice)\s+(?P<props>[^:]*)::(?P<msg>.*)$").unwrap();
            for l in text.lines() {
                let Some(c) = re.captures(l) else { continue };
                let props: HashMap<&str, &str> =
                    c.name("props").unwrap().as_str().split(',').filter_map(|kv| kv.split_once('=')).collect();
                let Some(file) = props.get("file") else { continue };
                out.push(Diag {
                    tool: tool.clone(),
                    path: rel(root, unit, file),
                    line: props.get("line").and_then(|x| x.parse().ok()).unwrap_or(0),
                    col: props.get("col").and_then(|x| x.parse().ok()).unwrap_or(0),
                    severity: sev(&c["sev"]),
                    code: props.get("title").unwrap_or(&"").to_string(),
                    message: c["msg"].to_string(),
                    text: String::new(),
                });
            }
        }
        Output::ExitCode => {}
    }
    out
}

/// Fill each diagnostic's source line, reading each file once.
pub fn fill_text(root: &Path, diags: &mut [Diag]) {
    let mut cache: HashMap<String, Vec<String>> = HashMap::new();
    for d in diags.iter_mut() {
        let lines = cache.entry(d.path.clone()).or_insert_with(|| {
            std::fs::read_to_string(root.join(&d.path))
                .map(|s| s.lines().map(|l| l.trim().to_string()).collect())
                .unwrap_or_default()
        });
        d.text = lines.get(d.line.wrapping_sub(1)).cloned().unwrap_or_default();
    }
}

/// Diagnostics in `cur` that `base` doesn't have (as a multiset of fingerprints).
pub fn introduced(base: &[Diag], cur: &[Diag]) -> Vec<Diag> {
    let mut left: HashMap<String, usize> = HashMap::new();
    for d in base {
        *left.entry(d.fingerprint()).or_default() += 1;
    }
    cur.iter()
        .filter(|d| match left.get_mut(&d.fingerprint()) {
            Some(n) if *n > 0 => {
                *n -= 1;
                false
            }
            _ => true,
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn d(tool: &str, path: &str, line: usize, text: &str, msg: &str) -> Diag {
        Diag {
            tool: tool.into(),
            path: path.into(),
            line,
            col: 1,
            severity: "error".into(),
            code: "X".into(),
            message: msg.into(),
            text: text.into(),
        }
    }

    #[test]
    fn introduced_ignores_moved_lines() {
        let base = vec![
            d("tsc", "a.ts", 10, "let x: number = 'a'", "Type 'string' is not assignable"),
            d("tsc", "a.ts", 20, "foo()", "Expected 1 arguments, but got 0."),
        ];
        let cur = vec![
            d("tsc", "a.ts", 14, "let x: number = 'a'", "Type 'string' is not assignable"),
            d("tsc", "a.ts", 24, "foo()", "Expected 1 arguments, but got 0."),
            d("tsc", "a.ts", 30, "foo()", "Expected 1 arguments, but got 0."),
        ];
        let new = introduced(&base, &cur);
        assert_eq!(new.len(), 1, "a second identical call is new; moved ones aren't");
        assert_eq!(new[0].line, 30);
    }

    #[test]
    fn strips_screen_clears() {
        let ty = crate::toolchain::def("ty").unwrap();
        let v = parse(
            ty,
            "\x1b[H\x1b[2J\x1b[3Jsrc/a.py:21:31: error[invalid-return-type] Return type does not match\nFound 1 diagnostic\n",
            Path::new("/r"),
            "",
        );
        assert_eq!((v.len(), v[0].path.as_str(), v[0].line), (1, "src/a.py", 21));
    }

    #[test]
    fn parses_each_format() {
        let root = Path::new("/r");
        let concise = crate::toolchain::def("ty").unwrap();
        let v = parse(
            concise,
            "src/a.py:3:8: error[unresolved-import] Cannot resolve imported module `x`\nFound 1 diagnostic\n",
            root,
            "",
        );
        assert_eq!(
            (v[0].path.as_str(), v[0].line, v[0].code.as_str(), v[0].severity.as_str()),
            ("src/a.py", 3, "unresolved-import", "error")
        );
        let ruff = crate::toolchain::def("ruff").unwrap();
        let v = parse(ruff, "pkg/b.py:1:8: F401 [*] `os` imported but unused\n", root, "svc");
        assert_eq!(
            (v[0].path.as_str(), v[0].code.as_str(), v[0].message.as_str()),
            ("svc/pkg/b.py", "F401", "`os` imported but unused")
        );
        let mypy = crate::toolchain::def("mypy").unwrap();
        let v = parse(mypy, "a.py:4:5: error: Incompatible types in assignment  [assignment]\n", root, "");
        assert_eq!((v[0].code.as_str(), v[0].message.as_str()), ("assignment", "Incompatible types in assignment"));
        let tsc = crate::toolchain::def("tsc").unwrap();
        let v = parse(
            tsc,
            "src/a.ts(12,5): error TS2322: Type 'string' is not assignable to type 'number'.\n",
            root,
            "web",
        );
        assert_eq!((v[0].path.as_str(), v[0].line, v[0].col, v[0].code.as_str()), ("web/src/a.ts", 12, 5, "TS2322"));
        let dn = crate::toolchain::def("dotnet-build").unwrap();
        let v = parse(
            dn,
            "/r/api/A.cs(10,13): error CS0103: The name 'x' does not exist in the current context [/r/api/A.csproj]\n/r/api/A.cs(10,13): error CS0103: The name 'x' does not exist in the current context [/r/api/A.csproj]\n",
            root,
            "api",
        );
        assert_eq!(v.len(), 1);
        assert_eq!(
            (v[0].path.as_str(), v[0].message.as_str()),
            ("api/A.cs", "The name 'x' does not exist in the current context")
        );
        let cargo = crate::toolchain::def("clippy").unwrap();
        let line = r#"{"reason":"compiler-message","message":{"level":"warning","message":"unused variable: `x`","code":{"code":"unused_variables"},"spans":[{"is_primary":true,"file_name":"src/main.rs","line_start":3,"column_start":9}]}}"#;
        let v = parse(cargo, line, root, "");
        assert_eq!(
            (v[0].path.as_str(), v[0].severity.as_str(), v[0].code.as_str()),
            ("src/main.rs", "warning", "unused_variables")
        );
        let ox = crate::toolchain::def("oxlint").unwrap();
        let v =
            parse(ox, "src/a.ts:1:1: `debugger` statement is not allowed [Error/eslint(no-debugger)]\n", root, "web");
        assert_eq!(
            (v[0].path.as_str(), v[0].code.as_str(), v[0].severity.as_str(), v[0].message.as_str()),
            ("web/src/a.ts", "eslint(no-debugger)", "error", "`debugger` statement is not allowed")
        );
        let biome = crate::toolchain::def("biome").unwrap();
        let v = parse(
            biome,
            "::error title=lint/style/noVar,file=src/a.ts,line=3,endLine=3,col=1,endColumn=4::Use let or const instead of var.\n",
            root,
            "web",
        );
        assert_eq!((v[0].path.as_str(), v[0].code.as_str()), ("web/src/a.ts", "lint/style/noVar"));
    }
}

// ---- The base: a snapshot of the base commit, checked by the same tools, cached per commit ----

/// Files a type checker or linter reads: code and configuration, not data.
const SNAPSHOT_GLOBS: &[&str] = &[
    "*.py",
    "*.pyi",
    "py.typed",
    "*.ts",
    "*.tsx",
    "*.mts",
    "*.cts",
    "*.js",
    "*.jsx",
    "*.mjs",
    "*.cjs",
    "*.d.ts",
    "*.rs",
    "*.cs",
    "*.csproj",
    "*.props",
    "*.targets",
    "*.sln",
    "*.json",
    "*.jsonc",
    "*.toml",
    "*.yaml",
    "*.yml",
    "*.cfg",
    "*.ini",
    "*.lock",
    ".editorconfig",
    ".python-version",
    ".nvmrc",
];

fn snapshot_matcher() -> globset::GlobSet {
    let mut b = globset::GlobSetBuilder::new();
    for g in SNAPSHOT_GLOBS {
        b.add(globset::Glob::new(&format!("**/{g}")).unwrap());
    }
    b.build().unwrap()
}

/// Unpack `commit`'s files (or just `paths`) into `dir`: with `code_only`, its code and config.
fn extract(root: &Path, commit: &str, dir: &Path, paths: &[String], code_only: bool) -> anyhow::Result<()> {
    let mut cmd = Command::new(crate::sysdetect::git());
    cmd.arg("-C")
        .arg(root)
        .args(["-c", "core.fsmonitor=false", "archive", "--format=tar", commit])
        .env("GIT_OPTIONAL_LOCKS", "0");
    if !paths.is_empty() {
        cmd.arg("--").args(paths);
    }
    let mut archive = cmd.stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
    let m = snapshot_matcher();
    let mut tar = tar::Archive::new(archive.stdout.take().unwrap());
    for e in tar.entries()? {
        let mut e = e?;
        let keep = match e.header().entry_type() {
            tar::EntryType::Regular | tar::EntryType::Symlink => {
                !code_only || e.path().map(|p| m.is_match(&p)).unwrap_or(false)
            }
            _ => false,
        };
        if keep {
            e.set_preserve_mtime(true);
            e.unpack_in(dir)?;
        }
    }
    let out = archive.wait_with_output()?;
    anyhow::ensure!(out.status.success(), "git archive: {}", String::from_utf8_lossy(&out.stderr).trim());
    Ok(())
}

/// A checkout of `commit`'s code and config under ~/.gittem/base, kept between runs and moved to a
/// new commit by its diff (so tools with incremental state recheck only what changed).
/// Dependency folders (node_modules, .venv) are linked from the project's checkout.
pub fn snapshot(root: &Path, commit: &str) -> anyhow::Result<std::path::PathBuf> {
    snapshot_in(root, commit, "tree", true)
}

/// [`snapshot`] into `~/.gittem/base/<repo>/<name>`: with `code_only`, code and config only; else
/// every file of the commit (tests read data files and fixtures).
pub fn snapshot_in(root: &Path, commit: &str, name: &str, code_only: bool) -> anyhow::Result<std::path::PathBuf> {
    let dir = base_dir(root).join(name);
    let marker = dir.join(crate::disk::SNAPSHOT_MARKER);
    let at = std::fs::read_to_string(&marker).ok().map(|s| s.trim().to_string());
    match at {
        Some(c) if c == commit => {}
        Some(c) if git::try_read(root, &["cat-file", "-e", &format!("{c}^{{commit}}")]).is_ok() => {
            let diff = git::try_read(root, &["diff", "--name-status", "--no-renames", &c, commit])?;
            let matcher = snapshot_matcher();
            let mut changed = Vec::new();
            for l in diff.lines() {
                let (st, p) = l.split_once('\t').unwrap_or(("", l));
                if st.starts_with('D') {
                    let _ = std::fs::remove_file(dir.join(p));
                } else if !code_only || matcher.is_match(p) {
                    changed.push(p.to_string());
                }
            }
            for chunk in changed.chunks(500) {
                extract(root, commit, &dir, chunk, code_only)?;
            }
        }
        _ => {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir)?;
            extract(root, commit, &dir, &[], code_only)?;
        }
    }
    // Dependencies: link every node_modules and .venv the checkout has (outside dependency folders).
    let walker = ignore::WalkBuilder::new(root)
        .hidden(false)
        .git_ignore(false)
        .max_depth(Some(4))
        .filter_entry(|e| {
            !matches!(e.file_name().to_str(), Some("node_modules" | ".venv" | ".git" | "target" | "bin" | "obj"))
        })
        .build();
    for e in walker.flatten() {
        if !e.file_type().is_some_and(|t| t.is_dir()) {
            continue;
        }
        for dep in ["node_modules", ".venv"] {
            let src = e.path().join(dep);
            if src.is_dir()
                && let Ok(relp) = e.path().strip_prefix(root)
            {
                let dst = dir.join(relp).join(dep);
                if dst.symlink_metadata().is_err() && dst.parent().is_some_and(|p| p.is_dir()) {
                    #[cfg(unix)]
                    let _ = std::os::unix::fs::symlink(&src, &dst);
                }
            }
        }
    }
    std::fs::write(&marker, commit)?;
    Ok(dir)
}

/// Where this repository's base snapshots and their build output live: `~/.gittem/base/<repo>`.
pub fn base_dir(root: &Path) -> std::path::PathBuf {
    let repo = crate::parse_cache::repo_id(root);
    crate::sysdetect::gittem_dir().join("base").join(&blake3::hash(repo.as_bytes()).to_hex()[..20])
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Baseline {
    pub commit: String,
    pub runs: Vec<ToolRun>,
    pub diags: Vec<Diag>,
}

/// Where base results are shared beyond this machine (the hub's team cache): `get(key)` and
/// `put(key, bytes)`. A base result depends only on the commit, the tool and its version, and the
/// unit, so a teammate's is as good as one's own.
pub struct SharedStore {
    pub get: SharedGet,
    pub put: SharedPut,
}
pub type SharedGet = Box<dyn Fn(&str) -> Option<Vec<u8>> + Send + Sync>;
pub type SharedPut = Box<dyn Fn(&str, &[u8]) + Send + Sync>;
pub static SHARED: std::sync::OnceLock<SharedStore> = std::sync::OnceLock::new();

/// A tool's version line (cached per executable).
fn tool_version(root: &Path, unit: &str, def: &ToolDef) -> String {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<std::path::PathBuf, String>>> =
        std::sync::OnceLock::new();
    let Some(bin) = crate::toolchain::locate(root, unit, def.bin) else { return String::new() };
    let mut c = CACHE.get_or_init(Default::default).lock().unwrap();
    c.entry(bin.clone())
        .or_insert_with(|| {
            let out = Command::new(&bin)
                .env("PATH", crate::toolchain::path_env())
                .arg("--version")
                .current_dir(root.join(unit))
                .stdin(Stdio::null())
                .output();
            out.map(|o| String::from_utf8_lossy(&o.stdout).lines().next().unwrap_or("").trim().to_string())
                .unwrap_or_default()
        })
        .clone()
}

/// What names a result of a tool in `unit`: the folder, and the configs it checks there when it
/// isn't the usual one.
fn checks(root: &Path, t: &Resolved, unit: &str) -> String {
    match t.tool {
        "tsc" => match crate::tsconfigs::of(&root.join(unit)) {
            c if c == ["tsconfig.json"] => unit.to_string(),
            c => format!("{unit}\0{}", c.join("\0")),
        },
        _ => unit.to_string(),
    }
}

fn shared_key(commit: &str, t: &Resolved, unit: &str, version: &str) -> String {
    blake3::hash(format!("gittem-diag-base-v2\0{commit}\0{}\0{unit}\0{version}", t.tool).as_bytes())
        .to_hex()
        .to_string()
}

/// The base commit's diagnostics for these (tool, unit) pairs: each from the cache, or by running
/// it on a snapshot of the commit. Different tools run at once; one tool's units one at a time
/// (a type checker can take gigabytes).
pub fn baseline(root: &Path, commit: &str, pairs: &[(&Resolved, String)], how: How) -> anyhow::Result<Baseline> {
    let repo = crate::parse_cache::repo_id(root);
    let dir = crate::sysdetect::gittem_dir().join("cache/diag").join(&blake3::hash(repo.as_bytes()).to_hex()[..20]);
    let file = |t: &Resolved, u: &str| {
        dir.join(format!("{commit}-{}-{}.json", t.tool, &blake3::hash(checks(root, t, u).as_bytes()).to_hex()[..10]))
    };
    let mut b = Baseline { commit: commit.into(), ..Default::default() };
    let mut todo: Vec<(&Resolved, String)> = Vec::new();
    for (t, u) in pairs {
        let local = std::fs::read(file(t, u)).ok().inspect(|_| crate::disk::touch(&file(t, u)));
        // Not here: a teammate may have checked this commit already.
        let from_team = || {
            let shared = SHARED.get()?;
            let def = crate::toolchain::def(t.tool)?;
            let x = (shared.get)(&shared_key(commit, t, &checks(root, t, u), &tool_version(root, u, def)))?;
            let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(file(t, u), &x));
            tracing::info!(
                "diagnostics: base for {} in {} from the team cache",
                t.tool,
                if u.is_empty() { "." } else { u }
            );
            Some(x)
        };
        match local
            .or_else(from_team)
            .and_then(crate::disk::unpack)
            .and_then(|x| serde_json::from_slice::<(ToolRun, Vec<Diag>)>(&x).ok())
        {
            Some((mut r, d)) => {
                r.status = "ran".into();
                b.runs.push(r);
                b.diags.extend(d);
            }
            None => todo.push((t, u.clone())),
        }
    }
    if todo.is_empty() {
        return Ok(b);
    }
    let snap = snapshot(root, commit)?;
    std::fs::create_dir_all(&dir)?;
    let mut by_tool: std::collections::BTreeMap<&str, Vec<(&Resolved, String)>> = Default::default();
    for (t, u) in todo {
        by_tool.entry(t.tool).or_default().push((t, u));
    }
    let results: Vec<(ToolRun, Vec<Diag>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = by_tool
            .values()
            .map(|list| {
                let (snap, file) = (&snap, &file);
                sc.spawn(move || {
                    list.iter()
                        .map(|(t, u)| {
                            let r = run(snap, t, u, None, how.on_a_commit());
                            // A tool that couldn't run says nothing about the base: don't cache that.
                            if r.0.status == "ran" {
                                let bytes = crate::disk::pack(&serde_json::to_vec(&r).unwrap_or_default());
                                let _ = std::fs::write(file(t, u), &bytes);
                                if let (Some(shared), Some(def)) = (SHARED.get(), crate::toolchain::def(t.tool)) {
                                    (shared.put)(
                                        &shared_key(commit, t, &checks(root, t, u), &tool_version(root, u, def)),
                                        &bytes,
                                    );
                                }
                            }
                            r
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    for (r, d) in results {
        b.runs.push(r);
        b.diags.extend(d);
    }
    Ok(b)
}

/// The commit a checkout's change is measured against: its merge-base with `base`, else with
/// the branch [`crate::branches::base`] picks.
pub fn merge_base(root: &Path, base: Option<&str>) -> anyhow::Result<String> {
    let base = match base {
        Some(b) => b.to_string(),
        None => crate::branches::base(root)
            .map(|b| b.name)
            .ok_or_else(|| anyhow::anyhow!("no base branch found: pass --base"))?,
    };
    git::try_read(root, &["merge-base", "HEAD", &base]).map(|mb| mb.trim().to_string())
}

/// Files changed in the checkout vs `base` (committed, staged, unstaged, untracked).
pub fn changed_files(root: &Path, base: &str) -> Vec<String> {
    let mut v: Vec<String> =
        git::try_read(root, &["diff", "--name-only", base]).unwrap_or_default().lines().map(String::from).collect();
    v.extend(
        git::try_read(root, &["ls-files", "--others", "--exclude-standard"])
            .unwrap_or_default()
            .lines()
            .map(String::from),
    );
    v.sort();
    v.dedup();
    v
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct Report {
    pub base: Option<String>,
    pub runs: Vec<ToolRun>,
    /// Problems the change introduced (all of them without a base).
    pub new: Vec<Diag>,
    /// How many problems the base already had in the same tools.
    pub existing: usize,
    pub changed_files: usize,
    pub ms: u64,
}

/// Check a checkout with the project's type checkers and linters; with a base, report only what
/// the change introduced. Scoped tools check only changed files; the rest check their units.
pub fn check(
    root: &Path,
    tc: &crate::toolchain::Toolchain,
    base: Option<&str>,
    jobs: &[&str],
) -> anyhow::Result<Report> {
    check_with(root, tc, base, jobs, &|_, _| None, How::Full)
}

/// A (tool, unit) result from elsewhere (a resident checker's pass), or None to run the tool.
pub type Known<'a> = &'a (dyn Fn(&str, &str) -> Option<Vec<Diag>> + Sync);

/// `check`, with some results coming from resident checkers. Every (tool, unit) runs at once.
pub fn check_with(
    root: &Path,
    tc: &crate::toolchain::Toolchain,
    base: Option<&str>,
    jobs: &[&str],
    known: Known,
    how: How,
) -> anyhow::Result<Report> {
    let start = Instant::now();
    let tools: Vec<&Resolved> = tc.tools.iter().filter(|t| jobs.contains(&t.job.as_str())).collect();
    let base_commit = match base {
        Some("none") => None,
        b => Some(merge_base(root, b)?),
    };
    let changed = base_commit.as_deref().map(|b| changed_files(root, b));
    let mut report = Report {
        base: base_commit.clone(),
        changed_files: changed.as_ref().map(|c| c.len()).unwrap_or(0),
        ..Default::default()
    };
    // Units with no changed file of their language are skipped: their problems are the base's.
    let pairs: Vec<(&Resolved, String)> = tools
        .iter()
        .flat_map(|t| t.units.iter().map(move |u| (*t, u.clone())))
        .filter(|(t, u)| {
            changed.as_ref().is_none_or(|c| {
                c.iter()
                    .any(|f| (u.is_empty() || f.starts_with(&format!("{u}/"))) && file_lang(f) == Some(t.lang.as_str()))
            })
        })
        .collect();
    let results: Vec<(ToolRun, Vec<Diag>)> = std::thread::scope(|sc| {
        let hs: Vec<_> = pairs
            .iter()
            .map(|(t, u)| {
                let changed = changed.as_deref();
                sc.spawn(move || {
                    let t0 = Instant::now();
                    if let Some(d) = known(t.tool, u) {
                        let errors = d.iter().filter(|x| x.severity == "error").count();
                        return (
                            ToolRun {
                                tool: t.tool.into(),
                                job: t.job.clone(),
                                lang: t.lang.clone(),
                                unit: u.clone(),
                                status: "warm".into(),
                                ms: t0.elapsed().as_millis() as u64,
                                errors,
                                warnings: d.len() - errors,
                                detail: None,
                            },
                            d,
                        );
                    }
                    let def = crate::toolchain::def(t.tool).unwrap();
                    run(root, t, u, if def.scoped { changed } else { None }, how)
                })
            })
            .collect();
        hs.into_iter().filter_map(|h| h.join().ok()).collect()
    });
    let mut cur = Vec::new();
    for (r, d) in results {
        report.runs.push(r);
        cur.extend(d);
    }
    let ran: Vec<(&Resolved, String)> = pairs
        .into_iter()
        .filter(|(t, u)| {
            report.runs.iter().any(|r| r.tool == t.tool && r.unit == *u && matches!(r.status.as_str(), "ran" | "warm"))
        })
        .collect();
    match base_commit {
        Some(b) if !ran.is_empty() => {
            let mut bl = baseline(root, &b, &ran, how)?;
            // Scoped tools ran only on changed files: compare with the base's problems in those files.
            let scoped: std::collections::HashSet<&str> = ran
                .iter()
                .filter(|(t, _)| crate::toolchain::def(t.tool).unwrap().scoped)
                .map(|(t, _)| t.tool)
                .collect();
            if let Some(c) = &changed {
                bl.diags.retain(|d| !scoped.contains(d.tool.as_str()) || c.contains(&d.path));
            }
            report.new = introduced(&bl.diags, &cur);
            report.existing = cur.len() - report.new.len();
        }
        _ => report.new = cur,
    }
    report.new.sort_by(|a, b| (a.severity != "error", &a.path, a.line).cmp(&(b.severity != "error", &b.path, b.line)));
    report.ms = start.elapsed().as_millis() as u64;
    Ok(report)
}
